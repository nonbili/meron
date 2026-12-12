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
	out := threadsJSON(map[string]any{"threads": cards})

	encoded, err := json.Marshal(out.Threads)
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

// Every field of a page, the unified view's included, comes back as it came.
func TestThreadsJSONPassesThePageThroughUnchanged(t *testing.T) {
	raw := map[string]any{
		"threads":           []any{coreCard("acc#INBOX#k2")},
		"next_cursor":       "cursor-token",
		"folder_unread":     float64(3),
		"folder_synced":     false,
		"search_incomplete": true,
		"folder_unreads":    map[string]any{"first@example.com": float64(1)},
		"failures":          []any{map[string]any{"account_id": "offline@example.com", "message": "offline"}},
		"unsynced_folders":  []any{map[string]any{"account_id": "first@example.com", "folder_id": "INBOX"}},
	}
	encoded, _ := json.Marshal(threadsJSON(raw))
	var got map[string]any
	if err := json.Unmarshal(encoded, &got); err != nil {
		t.Fatal(err)
	}
	if !reflect.DeepEqual(got, raw) {
		t.Fatalf("page changed on the bridge:\n got %#v\nwant %#v", got, raw)
	}
}

func TestThreadsJSONSendsAnEmptyListForNoPage(t *testing.T) {
	encoded, _ := json.Marshal(threadsJSON(nil))
	if string(encoded) != `{"threads":[],"folder_unread":0}` {
		t.Errorf("page = %s", encoded)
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
