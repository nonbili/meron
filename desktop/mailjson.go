package meron

import (
	"encoding/base64"
	"encoding/json"
	"fmt"
	"strconv"
	"strings"
)

func foldersJSON(accountID string, raw any) any {
	object, _ := raw.(map[string]any)
	list, _ := object["folders"].([]any)
	folders := make([]Folder, 0, len(list))
	for _, item := range list {
		folderObject, _ := item.(map[string]any)
		name, _ := folderObject["name"].(string)
		if name == "" {
			continue
		}
		// The core decodes modified UTF-7 for us: `name` addresses the mailbox
		// (SELECT, cached rows, saved Kanban columns), `display_name` is what the
		// user reads. Older cores omit it, so fall back to the wire name.
		label, _ := folderObject["display_name"].(string)
		if label == "" {
			label = name
		}
		delimiter, _ := folderObject["delimiter"].(string)
		role, _ := folderObject["role"].(string)
		if role == "" {
			role = "folder"
			if strings.EqualFold(name, "INBOX") {
				role = "inbox"
			} else if looksLikeArchiveFolder(name) {
				role = "archive"
			}
		}
		unread := uint32(jsonNumber(folderObject["unread"]))
		notify, _ := folderObject["notify"].(bool)
		specialUse, _ := folderObject["special_use"].(string)
		folders = append(folders, Folder{
			ID:         name,
			AccountID:  accountID,
			Name:       label,
			Role:       role,
			SpecialUse: specialUse,
			Delimiter:  delimiter,
			Unread:     unread,
			Notify:     notify,
		})
	}
	return map[string]any{"folders": folders}
}

func looksLikeArchiveFolder(name string) bool {
	switch strings.ToLower(name) {
	case "archive", "archives", "all mail", "inbox.archive", "inbox.archives", "[gmail]/all mail", "[google mail]/all mail":
		return true
	default:
		return false
	}
}

// threadsJSON maps the core's ready thread cards (grouping, subject branching,
// root titles, and unread counts all live in the sidecar, shared with mobile)
// into bridge Messages; only thread-id minting happens here.
// jsonStrings reads a JSON array of strings, skipping anything else.
// decodeProtocol reads a value the core sent, already decoded into maps, as
// one of the protocol types generated from meron-core (protocol_gen.go); nil
// when it is absent or not one.
func decodeProtocol[T any](value any) *T {
	if value == nil {
		return nil
	}
	data, err := json.Marshal(value)
	if err != nil {
		return nil
	}
	var out T
	if err := json.Unmarshal(data, &out); err != nil {
		return nil
	}
	return &out
}

// ptr points at a copy of value, for a pointer field of a generated protocol
// type.
func ptr[T any](value T) *T {
	return &value
}

// deref is the value a pointer field of a generated protocol type holds, or
// its zero value when the core left the field out.
func deref[T any](value *T) T {
	if value == nil {
		var zero T
		return zero
	}
	return *value
}

func jsonStrings(value any) []string {
	items, _ := value.([]any)
	out := make([]string, 0, len(items))
	for _, item := range items {
		if text, ok := item.(string); ok {
			out = append(out, text)
		}
	}
	return out
}

func threadsJSON(accountID, folder string, raw any) any {
	object, _ := raw.(map[string]any)
	if final, ok := object["threads"].([]any); ok {
		encoded, _ := json.Marshal(final)
		messages := make([]Message, 0, len(final))
		_ = json.Unmarshal(encoded, &messages)
		out := map[string]any{
			"threads":       messages,
			"folder_unread": uint32(jsonNumber(object["folder_unread"])),
		}
		copyPageMetadata(object, out)
		return out
	}
	list, _ := object["cards"].([]any)
	messages := make([]Message, 0, len(list))
	for _, item := range list {
		card, _ := item.(map[string]any)
		cardAccountID := jsonString(card["account_id"])
		if cardAccountID == "" {
			cardAccountID = accountID
		}
		threadKey := jsonString(card["thread_key"])
		if threadKey == "" {
			continue
		}
		msgFolder := jsonString(card["folder"])
		if msgFolder == "" {
			msgFolder = folder
		}
		threadID := formatImapThreadID(cardAccountID, msgFolder, threadKey)
		var originalThreadID string
		if original := jsonString(card["original_thread_key"]); original != "" {
			originalThreadID = formatImapThreadID(cardAccountID, msgFolder, original)
		}
		messages = append(messages, Message{
			ID:                threadID,
			AccountID:         cardAccountID,
			FolderID:          msgFolder,
			ThreadID:          threadID,
			FromName:          jsonString(card["from_name"]),
			FromAddr:          jsonString(card["from_addr"]),
			Subject:           jsonString(card["subject"]),
			Date:              jsonNumber(card["date"]),
			Unread:            jsonBool(card["unread"]),
			UnreadCount:       uint32(jsonNumber(card["unread_count"])),
			MessageCount:      uint32(jsonNumber(card["message_count"])),
			Starred:           jsonBool(card["starred"]),
			Tags:              jsonStrings(card["tags"]),
			HasDraft:          jsonBool(card["has_draft"]),
			OriginalThreadID:  originalThreadID,
			RecipientOverflow: uint32(jsonNumber(card["recipient_overflow"])),
			Senders:           threadSenders(card["senders"]),
			SendersTruncated:  jsonBool(card["senders_truncated"]),
			Encrypted:         jsonString(card["encrypted"]),
		})
	}
	out := map[string]any{
		"threads":       messages,
		"folder_unread": uint32(jsonNumber(object["folder_unread"])),
	}
	copyPageMetadata(object, out)
	return out
}

func threadSenders(value any) []ThreadSender {
	list, _ := value.([]any)
	senders := make([]ThreadSender, 0, len(list))
	for _, item := range list {
		sender, _ := item.(map[string]any)
		senders = append(senders, ThreadSender{
			Name: jsonString(sender["name"]),
			Me:   jsonBool(sender["me"]),
		})
	}
	if len(senders) == 0 {
		return nil
	}
	return senders
}

func copyPageMetadata(object, out map[string]any) {
	if folderSynced, ok := object["folder_synced"].(bool); ok {
		out["folder_synced"] = folderSynced
	}
	if incomplete, ok := object["search_incomplete"].(bool); ok && incomplete {
		out["search_incomplete"] = true
	}
	if folderUnreads, ok := object["folder_unreads"].(map[string]any); ok {
		out["folder_unreads"] = folderUnreads
	}
	if failures, ok := object["failures"].([]any); ok {
		out["failures"] = failures
	}
	if cursor, _ := object["next_cursor"].(string); cursor != "" {
		out["next_cursor"] = cursor
	}
}

func messageJSON(accountID, threadID, folder string, raw any) any {
	object, _ := raw.(map[string]any)
	msg, _ := object["message"].(map[string]any)
	var attachments []Attachment
	if list := decodeProtocol[[]Attachment](msg["attachments"]); list != nil {
		attachments = *list
	}
	return map[string]any{"messages": []Message{{
		ID:             threadID,
		AccountID:      accountID,
		FolderID:       folder,
		ThreadID:       threadID,
		Outgoing:       jsonBool(object["outgoing"]),
		FromName:       jsonString(msg["from_name"]),
		FromAddr:       jsonString(msg["from_addr"]),
		To:             jsonString(msg["to"]),
		ReplyTo:        jsonString(msg["reply_to"]),
		Cc:             jsonString(msg["cc"]),
		Bcc:            jsonString(msg["bcc"]),
		MessageID:      jsonString(msg["message_id"]),
		References:     jsonString(msg["references"]),
		Subject:        jsonString(msg["subject"]),
		Preview:        jsonString(msg["preview"]),
		Body:           jsonString(msg["body"]),
		BodyHTML:       jsonString(msg["body_html"]),
		Date:           jsonNumber(msg["date"]),
		HasAttachments: len(attachments) > 0,
		Attachments:    attachments,
		Reply:          decodeProtocol[MessageReply](object["reply"]),
		Invite:         decodeProtocol[MessageInvite](object["invite"]),
		Crypto:         decodeProtocol[MessageCrypto](object["crypto"]),
	}}}
}

func parseImapThreadID(threadID string) (ImapThreadIDs, bool) {
	first := strings.Index(threadID, "#")
	last := strings.LastIndex(threadID, "#")
	if first <= 0 || last <= first {
		return ImapThreadIDs{}, false
	}
	keyPart := threadID[last+1:]
	if encoded, ok := strings.CutPrefix(keyPart, "t."); ok {
		decoded, err := base64.RawURLEncoding.DecodeString(encoded)
		if err != nil {
			return ImapThreadIDs{}, false
		}
		return ImapThreadIDs{Account: threadID[:first], Folder: threadID[first+1 : last], ThreadKey: string(decoded)}, true
	}
	uid, err := strconv.ParseUint(keyPart, 10, 32)
	if err != nil {
		return ImapThreadIDs{}, false
	}
	return ImapThreadIDs{Account: threadID[:first], Folder: threadID[first+1 : last], UID: uint32(uid)}, true
}

// canonThreadFolder mirrors the sidecar's canon_folder so a thread always gets
// the same id no matter which path mints it. Without this the inbox is spelled
// "inbox" by the thread-list builder (the UI folder id) and "INBOX" by the
// notification/cached-row paths, so a notification-opened thread's id never
// matches its list card — selection/reply-target lookups then fall back to the
// header-less card and replies go out unthreaded.
func canonThreadFolder(folder string) string {
	if strings.EqualFold(folder, "inbox") {
		return "INBOX"
	}
	return folder
}

func formatImapThreadID(accountID, folder, threadKey string) string {
	encoded := base64.RawURLEncoding.EncodeToString([]byte(threadKey))
	return fmt.Sprintf("%s#%s#t.%s", accountID, canonThreadFolder(folder), encoded)
}

func formatParsedImapThreadIDInFolder(ids ImapThreadIDs, folder string) string {
	if ids.ThreadKey == "" && ids.UID > 0 {
		return fmt.Sprintf("%s#%s#%d", ids.Account, canonThreadFolder(folder), ids.UID)
	}
	return formatImapThreadID(ids.Account, folder, ids.ThreadKey)
}

func withMovedThreadLocation(res any, ids ImapThreadIDs, folderField string) map[string]any {
	out, _ := res.(map[string]any)
	if out == nil {
		out = map[string]any{"ok": true}
	}
	folder := jsonString(out[folderField])
	if folder != "" {
		out["thread_id"] = formatParsedImapThreadIDInFolder(ids, folder)
	}
	return out
}
