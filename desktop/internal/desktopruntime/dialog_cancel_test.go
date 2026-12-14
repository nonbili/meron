package desktopruntime

import (
	"errors"
	"fmt"
	"reflect"
	"testing"
)

func TestIgnoreCancel(t *testing.T) {
	cancelled := errors.New("cancelled by user")
	denied := errors.New("access denied")
	other := errors.New("copy cancelled by user: disk unavailable")
	joined := errors.Join(cancelled, denied)
	for _, tc := range []struct {
		name      string
		paths     []string
		err       error
		wantPaths []string
		wantErr   error
	}{
		{name: "empty selection"},
		{name: "single file", paths: []string{"image.png"}, wantPaths: []string{"image.png"}},
		{name: "multiple files", paths: []string{"a.png", "b.png"}, wantPaths: []string{"a.png", "b.png"}},
		{name: "user cancellation", err: cancelled},
		{name: "wrapped cancellation", err: fmt.Errorf("open dialog: %w", cancelled)},
		{name: "cancelled selection with paths", paths: []string{"a.png"}, err: cancelled},
		{name: "real failure", err: denied, wantErr: denied},
		{name: "similar message is not cancellation", err: other, wantErr: other},
		{name: "joined error includes real failure", err: joined, wantErr: joined},
	} {
		t.Run(tc.name, func(t *testing.T) {
			paths, err := ignoreCancel(tc.paths, tc.err)
			if !reflect.DeepEqual(paths, tc.wantPaths) || err != tc.wantErr {
				t.Fatalf("got (%v, %v), want (%v, %v)", paths, err, tc.wantPaths, tc.wantErr)
			}
		})
	}
}

func TestIgnoreCancelSinglePath(t *testing.T) {
	if path, err := ignoreCancel("a.png", errors.New(cancelledMessage)); path != "" || err != nil {
		t.Fatalf("cancelled: got (%q, %v), want an empty path and no error", path, err)
	}
	if path, err := ignoreCancel("a.png", nil); path != "a.png" || err != nil {
		t.Fatalf("selected: got (%q, %v), want the chosen path", path, err)
	}
}
