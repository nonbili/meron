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
//
//   - 1: users who sign in with a mailbox, or with a name of the gateway's own.
//   - 2: users who sign in at a provider too, their vault's key in their
//     record: an older gateway would lose it. Only a gateway they sign in to
//     (MERON_SERVER_SIGNIN=oidc) makes a folder one of these, so the others
//     can still go back to an earlier release.
//   - 3: shared mailboxes, in records of their own (mailboxes.go): an older
//     gateway would lose which ones a user is in. Only a gateway with sharing
//     on (MERON_SERVER_SHARING) makes a folder one of these.
const (
	dataFormat    = 3
	baseFormat    = 1
	oidcFormat    = 2
	sharingFormat = 3
)

func formatPath(data string) string { return filepath.Join(data, "format") }

// checkFormat refuses a data folder a newer gateway wrote: this one would
// drop, as unreadable, what it doesn't know. It reports whether the folder
// says its format; one from before the file was kept is of format 1.
func checkFormat(data string) (bool, error) {
	format, err := readFormat(data)
	return format != 0, err
}

// readFormat is the format the folder says it is of, checked as checkFormat
// does; 0 if it says none.
func readFormat(data string) (int, error) {
	raw, err := os.ReadFile(formatPath(data))
	if errors.Is(err, fs.ErrNotExist) {
		return 0, nil
	}
	if err != nil {
		return 0, fmt.Errorf("data format: %w", err)
	}
	format, err := strconv.Atoi(strings.TrimSpace(string(raw)))
	if err != nil || format < 1 {
		return 0, fmt.Errorf("data format: %s doesn't hold a version", formatPath(data))
	}
	if format > dataFormat {
		return 0, fmt.Errorf("%s was written by a newer meron-server (format %d, this one knows up to %d): run that version, or restore a backup from before the upgrade", data, format, dataFormat)
	}
	return format, nil
}

// openFormat checks the data folder's format before anything in it is
// opened, and has a folder without one say it.
func openFormat(data string) error {
	said, err := checkFormat(data)
	if err != nil || said {
		return err
	}
	return writeFormat(data, baseFormat)
}

// openFormatFor is openFormat for a gateway run as cfg says, which may need
// a newer format than the folder's.
func openFormatFor(cfg Config) error {
	if err := openFormat(cfg.Data); err != nil {
		return err
	}
	needed := baseFormat
	if cfg.SignIn == signInOIDC {
		needed = oidcFormat
	}
	if cfg.Sharing {
		needed = sharingFormat
	}
	format, err := readFormat(cfg.Data)
	if err != nil || format >= needed {
		// Never back to an older one: what the newer one was for may be there.
		return err
	}
	return writeFormat(cfg.Data, needed)
}

func writeFormat(data string, format int) error {
	if err := writeFileAtomic(formatPath(data), []byte(strconv.Itoa(format)+"\n")); err != nil {
		return fmt.Errorf("data format: %w", err)
	}
	return nil
}
