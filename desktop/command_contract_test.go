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

// The frontend command contracts in testdata/commands, shared with the core: each case
// is a command the React frontend sends, what the bridge asks the core for it
// (core_method, core_params), what the core answers (core_result, checked by
// the core's own contract tests) and what the frontend receives (result).
// UPDATE_COMMAND_FIXTURES=1 records the results instead of checking them.

type commandContractCase struct {
	Name       string         `json:"name"`
	Params     map[string]any `json:"params"`
	CoreMethod string         `json:"core_method"`
	CoreParams map[string]any `json:"core_params"`
	CoreResult any            `json:"core_result"`
	Result     any            `json:"result"`
}

type commandContract struct {
	Command string                `json:"command"`
	Cases   []commandContractCase `json:"cases"`
}

func commandContractPath(command string) string {
	return filepath.Join("testdata", "commands", command+".json")
}

func readCommandContract(t *testing.T, command string) commandContract {
	t.Helper()
	data, err := os.ReadFile(commandContractPath(command))
	if err != nil {
		t.Fatal(err)
	}
	var contract commandContract
	if err := json.Unmarshal(data, &contract); err != nil {
		t.Fatal(err)
	}
	if contract.Command != command {
		t.Fatalf("fixture command = %q, want %q", contract.Command, command)
	}
	return contract
}

func writeCommandContract(t *testing.T, contract commandContract) {
	t.Helper()
	var buf bytes.Buffer
	enc := json.NewEncoder(&buf)
	enc.SetEscapeHTML(false)
	enc.SetIndent("", "  ")
	// Through a map so the keys come out sorted, as the core writes them.
	var sorted any
	data, _ := json.Marshal(contract)
	_ = json.Unmarshal(data, &sorted)
	if err := enc.Encode(sorted); err != nil {
		t.Fatal(err)
	}
	if err := os.WriteFile(commandContractPath(contract.Command), buf.Bytes(), 0o644); err != nil {
		t.Fatal(err)
	}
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
	update := os.Getenv("UPDATE_COMMAND_FIXTURES") == "1"
	for _, command := range []string{"account.list", "mail.folderList"} {
		contract := readCommandContract(t, command)
		for i, tc := range contract.Cases {
			t.Run(command+"/"+tc.Name, func(t *testing.T) {
				app, writer := newMailHandlerTestApp(t, sidecarResponsePlan{Result: asJSON(t, tc.CoreResult)})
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
				assertCall(t, writer.calls[0], tc.CoreMethod, tc.CoreParams)
				if update {
					contract.Cases[i].Result = asJSON(t, got)
					return
				}
				if want := asJSON(t, tc.Result); !reflect.DeepEqual(asJSON(t, got), want) {
					gotJSON, _ := json.MarshalIndent(got, "", "  ")
					t.Fatalf("result =\n%s", gotJSON)
				}
			})
		}
		if update {
			writeCommandContract(t, contract)
		}
	}
}
