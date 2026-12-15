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

func TestStarredPagePreservesMailAndFeedFields(t *testing.T) {
	raw := map[string]any{
		"items": []any{
			coreCard("mail"),
			map[string]any{"id": "feed", "body_html": "<p>article</p>", "attachments": []any{}, "crypto": nil},
		},
		"next_cursor": "starred:next",
	}
	page := decodeProtocol[StarredPage](raw)
	if page == nil || len(page.Items) != 2 {
		t.Fatalf("invalid page: %#v", page)
	}
	want, _ := json.Marshal(raw)
	got, err := json.Marshal(page)
	var a, b any
	if err != nil || json.Unmarshal(want, &a) != nil || json.Unmarshal(got, &b) != nil || !reflect.DeepEqual(a, b) {
		t.Fatalf("starred page changed: %s => %s (%v)", want, got, err)
	}
}
