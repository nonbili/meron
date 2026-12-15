package meron

import "testing"

func TestContactNotesRequireRunningEngine(t *testing.T) {
	app := &App{}
	for _, command := range []string{"contacts.noteGet", "contacts.noteSet"} {
		if _, err := app.Invoke(command, map[string]any{}); err == nil {
			t.Fatalf("%s must not silently succeed without an engine", command)
		}
	}
}
