package meron

import (
	"reflect"
	"testing"
)

func TestImapUIDsFromPayload(t *testing.T) {
	tid := formatImapThreadID("acc", "INBOX", "k1#Topic")
	payload := map[string]any{
		"message_ids": []any{
			tid + "#42",   // prefixed UID
			"77",          // bare UID
			tid,           // full thread id resolving to no UID -> dropped
			"acc#INBOX#7", // standalone thread id with UID
			"acc#Sent#9",  // cross-folder member: UID parsed, folder dropped here
			"not-a-uid",   // garbage -> dropped
		},
	}
	got := imapUIDsFromPayload(tid, payload)
	want := []uint32{42, 77, 7, 9}
	if !reflect.DeepEqual(got, want) {
		t.Fatalf("imapUIDsFromPayload = %v, want %v", got, want)
	}
}

func TestRSSItemKeysFromPayload(t *testing.T) {
	tid := "acc#rss#sub1"
	payload := map[string]any{
		"message_ids": []any{
			tid + "#item-a",
			tid + "#item-b",
			"other#rss#sub#item-c", // wrong prefix -> dropped
			tid + "#",              // empty key -> dropped
		},
	}
	got := rssItemKeysFromPayload(tid, payload)
	want := []string{"item-a", "item-b"}
	if !reflect.DeepEqual(got, want) {
		t.Fatalf("rssItemKeysFromPayload = %v, want %v", got, want)
	}
}

func TestParseRSSThreadID(t *testing.T) {
	cases := []struct {
		in      string
		account string
		sub     string
		ok      bool
	}{
		{"acc#rss#sub1#item", "acc", "sub1", true},
		{"acc#rss#sub1", "acc", "sub1", true},
		{"acc#rss#", "", "", false},  // empty rest
		{"#rss#sub1", "", "", false}, // empty account
		{"acc#sub1", "", "", false},  // not an rss id
		{"acc#rss#sub1#", "acc", "sub1", true},
	}
	for _, c := range cases {
		acc, sub, ok := parseRSSThreadID(c.in)
		if acc != c.account || sub != c.sub || ok != c.ok {
			t.Errorf("parseRSSThreadID(%q) = (%q,%q,%v), want (%q,%q,%v)", c.in, acc, sub, ok, c.account, c.sub, c.ok)
		}
	}
}
