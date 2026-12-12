package meron

import (
	"reflect"
	"testing"
)

func TestThreadsJSONKeepsTags(t *testing.T) {
	raw := map[string]any{"threads": []any{map[string]any{"id": "a#INBOX#t", "tags": []any{"todo", "work"}}}}
	threads := threadsJSON(raw).(map[string]any)["threads"].([]ThreadCard)
	if !reflect.DeepEqual(threads[0].Tags, []string{"todo", "work"}) {
		t.Fatalf("tags lost on the bridge: %v", threads[0].Tags)
	}
}
