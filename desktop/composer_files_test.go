package meron

import (
	"os"
	"path/filepath"
	"testing"
	"time"
)

// useTempComposerFiles points the composer's folders and its record of who
// holds which file at temporary ones, as a fresh run would find them.
func useTempComposerFiles(t *testing.T) {
	t.Helper()
	useTempMediaDirs(t)
	saved := composerFiles
	composerFiles = &composerFileOwners{path: saved.path}
	t.Cleanup(func() { composerFiles = saved })
}

// restartComposerFiles forgets what is in memory, as a new run would.
func restartComposerFiles() {
	composerFiles = &composerFileOwners{path: composerFiles.path}
}

func stageText(t *testing.T, content string) string {
	t.Helper()
	src := filepath.Join(t.TempDir(), "note.txt")
	if err := os.WriteFile(src, []byte(content), 0o600); err != nil {
		t.Fatal(err)
	}
	file, err := stageComposerFile(src, "note.txt", false)
	if err != nil {
		t.Fatal(err)
	}
	return file["key"].(string)
}

func composerFileExists(t *testing.T, key string) bool {
	t.Helper()
	path, err := mediaFilePath(key)
	if err != nil {
		t.Fatal(err)
	}
	return isRegularFile(path)
}

func TestDraftKeepsItsFilesUntilDiscarded(t *testing.T) {
	useTempComposerFiles(t)
	kept, removed := stageText(t, "kept"), stageText(t, "removed")
	composerFiles.claim("local-draft-1", "", []string{kept, removed})
	// The first save on the server gives the draft its real id.
	composerFiles.claim("<draft@example.com>", "local-draft-1", []string{kept})

	restartComposerFiles()
	composerFiles.release([]string{kept, removed})
	if !composerFileExists(t, kept) || !composerFileExists(t, removed) {
		t.Fatal("a draft's file went while the draft still exists")
	}

	// However the page spells the draft's Message-ID.
	composerFiles.finish("<DRAFT@example.com>")
	if composerFileExists(t, kept) || composerFileExists(t, removed) {
		t.Fatal("a discarded draft's files are still there")
	}
	if _, err := os.Stat(composerFiles.path()); !os.IsNotExist(err) {
		t.Fatalf("record left behind with nothing in it: %v", err)
	}
}

func TestFileTakenOutBeforeSavingGoesAtOnce(t *testing.T) {
	useTempComposerFiles(t)
	key := stageText(t, "never saved")
	composerFiles.release([]string{key, "avatars/acct/photo.png", "outgoing/../meron.db", "outgoing/drafts.json"})
	if composerFileExists(t, key) {
		t.Fatal("file still there")
	}
}

func TestSentMessageKeepsFilesForItsPreview(t *testing.T) {
	useTempComposerFiles(t)
	key := stageText(t, "sent")
	composerFiles.claim("<draft@example.com>", "", []string{key})
	composerFiles.sent("sent-1", []string{key})
	composerFiles.finish("<draft@example.com>")
	if !composerFileExists(t, key) {
		t.Fatal("the preview's file went with the draft")
	}
	composerFiles.finish(sentFilesOwner + "sent-1")
	if composerFileExists(t, key) {
		t.Fatal("file still there once the preview was replaced")
	}

	// Without a preview, a sent file no draft holds goes right away.
	other := stageText(t, "other")
	composerFiles.sent("", []string{other})
	if composerFileExists(t, other) {
		t.Fatal("sent file without a preview still there")
	}
}

func TestPreviewsDontOutliveTheRun(t *testing.T) {
	useTempComposerFiles(t)
	key := stageText(t, "sent")
	composerFiles.sent("sent-1", []string{key})
	restartComposerFiles()
	composerFiles.release(nil)
	if composerFileExists(t, key) {
		t.Fatal("a preview from an earlier run kept its file")
	}
}

func TestReopenedDraftUsesItsFileAgain(t *testing.T) {
	useTempComposerFiles(t)
	received := filepath.Join(mediaDir(), "acct", "report.txt")
	if err := os.MkdirAll(filepath.Dir(received), 0o755); err != nil {
		t.Fatal(err)
	}
	if err := os.WriteFile(received, []byte("report"), 0o600); err != nil {
		t.Fatal(err)
	}
	app := &App{}
	stage := func(draftID string) string {
		t.Helper()
		file, err := app.stageAttachment(map[string]any{"key": "acct/report.txt", "filename": "report.txt", "draft_id": draftID})
		if err != nil {
			t.Fatal(err)
		}
		return file.(map[string]any)["key"].(string)
	}
	first := stage("<draft@example.com>")
	composerFiles.claim("<draft@example.com>", "", []string{first})
	if again := stage("<draft@example.com>"); again != first {
		t.Fatalf("reopening copied the file again: %q, want %q", again, first)
	}
	if other := stage("<other@example.com>"); other == first {
		t.Fatal("another draft got this draft's file")
	}
}

func TestSweepTakesWhatEarlierRunsLeftUnheld(t *testing.T) {
	useTempComposerFiles(t)
	held, kept, loose, fresh := stageText(t, "held"), stageText(t, "kept"), stageText(t, "loose"), stageText(t, "fresh")
	composerFiles.claim("<draft@example.com>", "", []string{held})
	earlier := time.Now().Add(-time.Hour)
	for _, key := range []string{held, kept, loose} {
		path, _ := mediaFilePath(key)
		if err := os.Chtimes(path, earlier, earlier); err != nil {
			t.Fatal(err)
		}
	}
	restartComposerFiles()
	if removed := composerFiles.sweep([]string{kept}, time.Now().Add(-time.Minute)); removed != 1 {
		t.Fatalf("removed %d files, want 1", removed)
	}
	if composerFileExists(t, loose) {
		t.Fatal("a file nothing holds or refers to is still there")
	}
	for _, key := range []string{held, kept, fresh} {
		if !composerFileExists(t, key) {
			t.Fatalf("%s went: a draft holds it, a tab refers to it, or this run staged it", key)
		}
	}
	if _, err := os.Stat(composerFiles.path()); err != nil {
		t.Fatalf("the record went with the sweep: %v", err)
	}
}

func TestRecordIsNoComposerFile(t *testing.T) {
	useTempComposerFiles(t)
	key := stageText(t, "held")
	composerFiles.claim("<draft@example.com>", "", []string{key})
	if filepath.Dir(composerFiles.path()) == outgoingMediaDir() {
		t.Fatal("the record sits in the folder /media/ serves")
	}
	for _, name := range []string{"drafts.json", "x.txt", "../outgoing-drafts.json"} {
		if isComposerFileKey(outgoingMediaPrefix + name) {
			t.Errorf("%q taken for a composer file", name)
		}
	}
	if !isComposerFileKey(key) {
		t.Errorf("%q not taken for a composer file", key)
	}
}
