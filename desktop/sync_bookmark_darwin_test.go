//go:build darwin && !server

package meron

import (
	"path/filepath"
	"testing"
)

func TestDarwinSyncBookmarkRoundTrip(t *testing.T) {
	dir := t.TempDir()
	want, err := filepath.EvalSymlinks(dir)
	if err != nil {
		want = dir
	}

	data, err := createSyncFolderBookmark(dir)
	if err != nil {
		t.Fatalf("createSyncFolderBookmark: %v", err)
	}
	if len(data) == 0 {
		t.Fatal("createSyncFolderBookmark returned empty bytes")
	}

	got, _, release, err := resolveSyncFolderBookmarkData(data)
	if err != nil {
		t.Fatalf("resolveSyncFolderBookmarkData: %v", err)
	}
	defer release()

	gotReal, err := filepath.EvalSymlinks(got)
	if err != nil {
		gotReal = got
	}
	if gotReal != want {
		t.Fatalf("resolved bookmark path = %q, want %q", gotReal, want)
	}
}
