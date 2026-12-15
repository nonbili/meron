package meron

import (
	"bytes"
	"context"
	"encoding/json"
	"os"
	"path/filepath"
	"reflect"
	"testing"
)

// The frontend command contracts in testdata/commands: each case is a
// command the React frontend sends (params) and what it receives (result).
// The core answers them itself (meron-core/src/commands, whose contract tests
// check each result and record them with UPDATE_COMMAND_FIXTURES=1); the
// bridge must pass both ways unchanged.

type commandContractCase struct {
	Name   string         `json:"name"`
	Params map[string]any `json:"params"`
	Result any            `json:"result"`
}

type commandContract struct {
	Command string                `json:"command"`
	Cases   []commandContractCase `json:"cases"`
}

func readCommandContract(t *testing.T, command string) commandContract {
	t.Helper()
	data, err := os.ReadFile(filepath.Join("testdata", "commands", command+".json"))
	if err != nil {
		t.Fatal(err)
	}
	var contract commandContract
	if err := json.Unmarshal(data, &contract); err != nil {
		t.Fatal(err)
	}
	if contract.Command != command || len(contract.Cases) == 0 {
		t.Fatalf("fixture for %q = %#v", command, contract)
	}
	return contract
}

// asJSON is a value as the frontend would decode it.
func asJSON(t *testing.T, value any) any {
	t.Helper()
	data, err := json.Marshal(value)
	if err != nil {
		t.Fatal(err)
	}
	var out any
	if err := json.Unmarshal(data, &out); err != nil {
		t.Fatal(err)
	}
	return out
}

func TestCommandContracts(t *testing.T) {
	for command := range coreCommands {
		contract := readCommandContract(t, command)
		for _, tc := range contract.Cases {
			t.Run(command+"/"+tc.Name, func(t *testing.T) {
				app, writer := newMailHandlerTestApp(t, sidecarResponsePlan{Result: asJSON(t, tc.Result)})
				params := tc.Params
				if params == nil {
					params = map[string]any{}
				}
				got, err := app.InvokeContext(context.Background(), command, params)
				if err != nil {
					t.Fatal(err)
				}
				if len(writer.calls) != 1 {
					t.Fatalf("core calls = %#v, want one", writer.calls)
				}
				assertCall(t, writer.calls[0], command, params)
				if want := asJSON(t, tc.Result); !reflect.DeepEqual(asJSON(t, got), want) {
					gotJSON, _ := json.MarshalIndent(got, "", "  ")
					t.Fatalf("result =\n%s", gotJSON)
				}
			})
		}
	}
}

// Before the core is up (or after it failed), the frontend still gets an
// answer of the right shape.
func TestCoreCommandsWithoutCore(t *testing.T) {
	want := map[string]any{
		"account.list":    map[string]any{"accounts": []any{}},
		"mail.folderList": map[string]any{"folders": []any{}},
		"mail.threadList": map[string]any{"threads": []any{}},
		"mail.search":     map[string]any{"threads": []any{}},
		"mail.threadRead": map[string]any{"messages": []any{}},
	}
	if len(want) != len(coreCommands) {
		t.Fatalf("core commands = %d, want an answer for each of %d", len(coreCommands), len(want))
	}
	for _, app := range []*App{{}, {sidecar: &Sidecar{}}} {
		for command, result := range want {
			got, err := app.InvokeContext(context.Background(), command, map[string]any{"account_id": "ada@example.com"})
			if err != nil {
				t.Fatal(err)
			}
			if !reflect.DeepEqual(asJSON(t, got), result) {
				t.Fatalf("%s = %#v, want %#v", command, got, result)
			}
		}
	}
}

// The commands the bridge still translates into core methods. Their cases
// also record the core call (core_method, core_params; none when the bridge
// answers alone) and the core's answer (core_result, checked by the core's
// sidecar contract tests). UPDATE_COMMAND_FIXTURES=1 records them: run it
// here, then in meron-core (cargo test sidecar::dispatch::contract_tests),
// then here again.
var bridgedCommands = []string{"mail.markRead", "mail.markStarred"}

type bridgedContractCase struct {
	Name       string         `json:"name"`
	Params     map[string]any `json:"params"`
	CoreMethod string         `json:"core_method,omitempty"`
	CoreParams map[string]any `json:"core_params,omitempty"`
	CoreResult any            `json:"core_result,omitempty"`
	CoreError  string         `json:"core_error,omitempty"`
	// The core's tests record it; the bridge does not see it.
	CoreState any    `json:"core_state,omitempty"`
	Result    any    `json:"result"`
	Error     string `json:"error,omitempty"`
}

func TestBridgedCommandContracts(t *testing.T) {
	update := os.Getenv("UPDATE_COMMAND_FIXTURES") == "1"
	for _, command := range bridgedCommands {
		path := filepath.Join("testdata", "commands", command+".json")
		data, err := os.ReadFile(path)
		if err != nil {
			t.Fatal(err)
		}
		var contract struct {
			Command string                `json:"command"`
			Cases   []bridgedContractCase `json:"cases"`
		}
		if err := json.Unmarshal(data, &contract); err != nil {
			t.Fatal(err)
		}
		if contract.Command != command || len(contract.Cases) == 0 {
			t.Fatalf("fixture for %q = %#v", command, contract)
		}
		for i, tc := range contract.Cases {
			t.Run(command+"/"+tc.Name, func(t *testing.T) {
				plan := sidecarResponsePlan{Result: asJSON(t, tc.CoreResult)}
				switch {
				case tc.CoreError != "":
					plan = sidecarResponsePlan{Error: map[string]any{"message": tc.CoreError}}
				case tc.CoreResult == nil:
					// Not recorded yet: the core's tests record it from the call.
					plan.Result = map[string]any{"ok": true}
				}
				app, writer := newMailHandlerTestApp(t, plan)
				got, err := app.InvokeContext(context.Background(), command, tc.Params)
				gotError := ""
				if err != nil {
					gotError = err.Error()
				}
				if len(writer.calls) > 1 {
					t.Fatalf("core calls = %#v, want at most one", writer.calls)
				}
				if update {
					contract.Cases[i].CoreMethod, contract.Cases[i].CoreParams = "", nil
					if len(writer.calls) == 1 {
						contract.Cases[i].CoreMethod = writer.calls[0].Method
						contract.Cases[i].CoreParams = writer.calls[0].Params
					} else {
						contract.Cases[i].CoreResult, contract.Cases[i].CoreError, contract.Cases[i].CoreState = nil, "", nil
					}
					contract.Cases[i].Result = asJSON(t, got)
					contract.Cases[i].Error = gotError
					return
				}
				if gotError != tc.Error {
					t.Fatalf("error = %q, want %q", gotError, tc.Error)
				}
				if tc.CoreMethod == "" {
					if len(writer.calls) != 0 {
						t.Fatalf("core calls = %#v, want none", writer.calls)
					}
				} else {
					if len(writer.calls) != 1 {
						t.Fatalf("core calls = %#v, want one", writer.calls)
					}
					assertCall(t, writer.calls[0], tc.CoreMethod, asJSON(t, tc.CoreParams).(map[string]any))
				}
				if want := asJSON(t, tc.Result); !reflect.DeepEqual(asJSON(t, got), want) {
					gotJSON, _ := json.MarshalIndent(got, "", "  ")
					t.Fatalf("result =\n%s", gotJSON)
				}
			})
		}
		if update {
			var buf bytes.Buffer
			enc := json.NewEncoder(&buf)
			enc.SetEscapeHTML(false)
			enc.SetIndent("", "  ")
			if err := enc.Encode(asJSON(t, contract)); err != nil {
				t.Fatal(err)
			}
			if err := os.WriteFile(path, buf.Bytes(), 0o644); err != nil {
				t.Fatal(err)
			}
		}
	}
}
