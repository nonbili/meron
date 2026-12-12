package meron

import (
	"encoding/json"
	"reflect"
	"testing"
)

// coreCard is a thread card as meron-core's thread_cards_json writes it.
func coreCard(id string) map[string]any {
	return map[string]any{
		"id":                 id,
		"account_id":         "acc",
		"folder_id":          "INBOX",
		"folder_role":        "inbox",
		"thread_id":          id,
		"original_thread_id": "acc#INBOX#k1#Quarterly report",
		"from_name":          "Ann",
		"from_addr":          "ann@example.com",
		"to":                 "",
		"subject":            "Quarterly report",
		"preview":            "See the attached plan",
		"body":               "",
		"date":               float64(200),
		"unread":             true,
		"unread_count":       float64(2),
		"message_count":      float64(3),
		"starred":            true,
		"tags":               []any{"todo"},
		"has_draft":          true,
		"has_attachments":    true,
		"files":              []any{map[string]any{"filename": "plan.pdf", "mime": "application/pdf"}},
		"encrypted":          "known",
		"recipient_overflow": float64(1),
		"senders": []any{
			map[string]any{"name": "Ann", "me": false},
			map[string]any{"name": "", "me": true},
		},
		"senders_truncated": true,
	}
}

// Grouping, ids and every card field are the core's (thread_cards_json); the
// bridge hands the cards on exactly as they came.
func TestThreadsJSONPassesCoreCardsThroughUnchanged(t *testing.T) {
	feed := map[string]any{
		"id": "rss#rss#all", "account_id": "rss", "folder_id": "rss", "thread_id": "rss#rss#all",
		"from_name": "All", "from_addr": "", "to": "", "subject": "All",
		"preview": "", "body": "", "date": float64(5), "unread": false, "unread_count": float64(0),
		"starred": false, "tags": []any{}, "has_draft": false, "has_attachments": false, "files": []any{},
		"encrypted": nil, "recipient_overflow": float64(0), "senders": []any{}, "senders_truncated": false,
		"feed_url": "", "feed_icon": "", "has_starred_items": true, "all_feeds": true,
	}
	cards := []any{coreCard("acc#INBOX#k1#Budget split"), feed}
	out := threadsJSON(map[string]any{"threads": cards}).(map[string]any)

	encoded, err := json.Marshal(out["threads"])
	if err != nil {
		t.Fatal(err)
	}
	var got []any
	if err := json.Unmarshal(encoded, &got); err != nil {
		t.Fatal(err)
	}
	if !reflect.DeepEqual(got, cards) {
		t.Fatalf("cards changed on the bridge:\n got %#v\nwant %#v", got, cards)
	}
}

func TestThreadsJSONCopiesThePageFields(t *testing.T) {
	raw := map[string]any{
		"threads":           []any{coreCard("acc#INBOX#k2")},
		"next_cursor":       "cursor-token",
		"folder_unread":     float64(3),
		"folder_synced":     true,
		"search_incomplete": true,
		"folder_unreads":    map[string]any{"first@example.com": float64(1)},
		"failures":          []any{map[string]any{"account_id": "offline@example.com", "message": "offline"}},
	}
	out := threadsJSON(raw).(map[string]any)
	if len(out["threads"].([]ThreadCard)) != 1 {
		t.Fatalf("threads = %#v", out["threads"])
	}
	if out["next_cursor"] != "cursor-token" || out["folder_unread"] != uint32(3) ||
		out["folder_synced"] != true || out["search_incomplete"] != true {
		t.Errorf("page fields lost: %#v", out)
	}
	if out["folder_unreads"] == nil || out["failures"] == nil {
		t.Errorf("unified fields lost: %#v", out)
	}
}

func TestThreadsJSONOmitsAnEmptyCursorAndSendsAnEmptyList(t *testing.T) {
	out := threadsJSON(map[string]any{"next_cursor": ""}).(map[string]any)
	if _, present := out["next_cursor"]; present {
		t.Errorf("next_cursor should be omitted when empty, got %#v", out["next_cursor"])
	}
	encoded, _ := json.Marshal(out["threads"])
	if string(encoded) != "[]" {
		t.Errorf("threads = %s, want []", encoded)
	}
}
