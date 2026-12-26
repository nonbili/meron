package meron

import "testing"

func TestTheCoreSaysWhereThePasswordsAre(t *testing.T) {
	app := &App{}
	for _, detail := range []struct {
		ready any
		want  bool
	}{
		{map[string]any{"protocol": 1.0, "localKeyring": true}, true},
		{map[string]any{"protocol": 1.0, "localKeyring": false}, false},
		{map[string]any{"protocol": 1.0}, false},
		{nil, false},
	} {
		app.notePasswordStore(detail.ready)
		if got := app.passwordsInKeyFile.Load(); got != (detail.want && !serverMode) {
			t.Errorf("%v: %v, want %v", detail.ready, got, detail.want)
		}
	}
}
