package meron

import (
	"reflect"
	"testing"
)

// A feed account's folders come as the core lists every folder: the id is
// the name every command uses, display_name what the sidebar shows.
func TestFoldersJSONShowsAFeedInboxByItsOwnName(t *testing.T) {
	raw := map[string]any{"folders": []any{map[string]any{
		"id": "inbox", "account_id": "rss-1", "name": "inbox", "display_name": "Reading",
		"role": "inbox", "delimiter": "", "unread": float64(4), "notify": false,
	}}}
	got := foldersJSON("rss-1", raw).(map[string]any)["folders"]
	want := []Folder{{ID: "inbox", AccountID: "rss-1", Name: "Reading", Role: "inbox", Unread: 4}}
	if !reflect.DeepEqual(got, want) {
		t.Fatalf("folders = %#v, want %#v", got, want)
	}
}

// A folder change answers with the store's rows, nulls and all.
func TestFoldersJSONReadsTheRowsAFolderChangeReturns(t *testing.T) {
	raw := map[string]any{"folders": []any{map[string]any{
		"name": "&ZeVnLIqe-", "display_name": "日本語", "delimiter": nil,
		"special_use": nil, "role": "", "unread": float64(0), "notify": true,
	}}}
	got := foldersJSON("me@example.com", raw).(map[string]any)["folders"]
	want := []Folder{{ID: "&ZeVnLIqe-", AccountID: "me@example.com", Name: "日本語", Role: "folder", Notify: true}}
	if !reflect.DeepEqual(got, want) {
		t.Fatalf("folders = %#v, want %#v", got, want)
	}
}
