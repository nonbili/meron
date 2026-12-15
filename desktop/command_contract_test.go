package meron

import (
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
