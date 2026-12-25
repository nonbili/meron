package meron

import (
	"net/http/httptest"
	"os"
	"path/filepath"
	"reflect"
	"testing"
)

const testChatAccount = "8d3c2f5e-0000-4000-8000-000000000001"

func TestChatFilesAreServedAndNothingElseOfTheAccount(t *testing.T) {
	useTempMediaDirs(t)
	account := filepath.Join(appConfigDir(), "chat", testChatAccount)
	writeTestFile(t, filepath.Join(account, "files", "7.0a1b.png"), "a tree")
	writeTestFile(t, filepath.Join(account, "chat.db"), "secrets")
	handler := mediaHandler()
	for path, want := range map[string]int{
		"/media/chats/" + testChatAccount + "/7.0a1b.png":    200,
		"/media/chats/" + testChatAccount + "/8.0a1b.png":    404,
		"/media/chats/" + testChatAccount + "/../chat.db":    404,
		"/media/chats/" + testChatAccount + "/..%2Fchat.db":  404,
		"/media/chats/" + testChatAccount + "/files/chat.db": 404,
		"/media/chats/" + testChatAccount + "/":              404,
		"/media/chats/../meron.db":                           404,
	} {
		response := httptest.NewRecorder()
		handler.ServeHTTP(response, httptest.NewRequest("GET", path, nil))
		if response.Code != want {
			t.Errorf("GET %s = %d, want %d", path, response.Code, want)
		}
		if want == 200 && (response.Body.String() != "a tree" || response.Header().Get("Content-Security-Policy") == "") {
			t.Errorf("GET %s = %q, %v", path, response.Body, response.Header())
		}
	}
	file, err := mediaFilePath("chats/" + testChatAccount + "/7.0a1b.png")
	if err != nil || file != filepath.Join(account, "files", "7.0a1b.png") {
		t.Fatalf("path = %q, %v", file, err)
	}
	if file, _ := mediaFilePath("chats/" + testChatAccount + "/../chat.db"); file == filepath.Join(account, "chat.db") {
		t.Fatal("the database can be asked for")
	}
}

func TestChatSendTakesFilesByKey(t *testing.T) {
	useTempComposerFiles(t)
	picked := filepath.Join(t.TempDir(), "notes.txt")
	if err := os.WriteFile(picked, []byte("hello"), 0o600); err != nil {
		t.Fatal(err)
	}
	staged, err := stageComposerFile(picked, "notes.txt", false)
	if err != nil {
		t.Fatal(err)
	}
	key := staged["key"].(string)
	path, _ := mediaFilePath(key)
	payload := map[string]any{"text": "hi", "files": []any{map[string]any{"key": key, "name": "notes.txt", "mime": "text/plain", "width": 30.0, "height": 20.0, "voice": true, "duration_ms": 1500.0}}}
	call, keys, err := withChatFiles(payload)
	if err != nil {
		t.Fatal(err)
	}
	want := []any{map[string]any{"path": path, "name": "notes.txt", "mime": "text/plain", "width": 30, "height": 20, "voice": true, "duration_ms": int64(1500)}}
	if !reflect.DeepEqual(call["files"], want) || call["text"] != "hi" || !reflect.DeepEqual(keys, []string{key}) {
		t.Fatalf("call = %v, keys = %v", call, keys)
	}
	for _, file := range []map[string]any{{"path": picked}, {"key": "accounts/1/0.png"}, {"key": "outgoing/../../meron.db"}} {
		if _, _, err := withChatFiles(map[string]any{"files": []any{file}}); err == nil {
			t.Errorf("%v was taken", file)
		}
	}
}
