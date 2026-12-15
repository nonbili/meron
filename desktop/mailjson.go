package meron

import (
	"encoding/base64"
	"encoding/json"
	"fmt"
	"strconv"
	"strings"
)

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
