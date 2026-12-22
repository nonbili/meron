package main

import (
	"errors"
	"fmt"
	"io/fs"
	"os"
	"path/filepath"
	"strconv"
	"strings"
)

// dataFormat is the version of what the gateway itself keeps in the data
// folder (user records, the sign-in index, vaults, sessions, background
// secrets, push registrations), written in its `format` file. Users' stores
// are the core's, with a schema version of their own.
//
// Raise it for a change an older gateway must not run on: one it would
// misread, or whose new fields it would lose as it writes a file back. The
// gateway then upgrades an older folder in openFormat, under the data
// folder's lock, and testdata gets a folder of the new format beside the
// ones before it (TestReadsEarlierFormats).
const dataFormat = 1

func formatPath(data string) string { return filepath.Join(data, "format") }

// checkFormat refuses a data folder a newer gateway wrote: this one would
// drop, as unreadable, what it doesn't know. It reports whether the folder
// says its format; one from before the file was kept is of format 1.
func checkFormat(data string) (bool, error) {
	raw, err := os.ReadFile(formatPath(data))
	if errors.Is(err, fs.ErrNotExist) {
		return false, nil
	}
	if err != nil {
		return false, fmt.Errorf("data format: %w", err)
	}
	format, err := strconv.Atoi(strings.TrimSpace(string(raw)))
	if err != nil || format < 1 {
		return false, fmt.Errorf("data format: %s doesn't hold a version", formatPath(data))
	}
	if format > dataFormat {
		return false, fmt.Errorf("%s was written by a newer meron-server (format %d, this one knows up to %d): run that version, or restore a backup from before the upgrade", data, format, dataFormat)
	}
	return true, nil
}

// openFormat checks the data folder's format before anything in it is
// opened, and has a folder without one say it.
func openFormat(data string) error {
	said, err := checkFormat(data)
	if err != nil || said {
		return err
	}
	if err := writeFileAtomic(formatPath(data), []byte(strconv.Itoa(dataFormat)+"\n")); err != nil {
		return fmt.Errorf("data format: %w", err)
	}
	return nil
}
