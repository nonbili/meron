package meron

import (
	"context"
	"errors"
	"fmt"
	"io"
	"os"
	"strings"
	"unicode/utf8"

	wailsRuntime "meron/internal/desktopruntime"
)

// maxContactsFileBytes bounds a vCard file read into memory, and an export
// written: whatever Meron exports, it can import again.
const maxContactsFileBytes = 64 * 1024 * 1024

func contactsFileFilters() []wailsRuntime.FileFilter {
	return []wailsRuntime.FileFilter{{DisplayName: "vCard (*.vcf)", Pattern: "*.vcf;*.vcard"}}
}

// importContactsFile adds the contacts in a chosen .vcf file to the address
// book on this device.
func (a *App) importContactsFile(ctx context.Context) (any, error) {
	path, err := openFileDialog(ctx, wailsRuntime.OpenDialogOptions{
		Title: "Import contacts", Filters: contactsFileFilters(),
	})
	if err != nil {
		return nil, err
	}
	if path == "" {
		return map[string]any{"cancelled": true}, nil
	}
	info, err := os.Stat(path)
	if err != nil {
		return nil, fmt.Errorf("read contacts file metadata: %w", err)
	}
	if !info.Mode().IsRegular() {
		return nil, errors.New("choose a regular contacts file")
	}
	file, err := os.Open(path)
	if err != nil {
		return nil, fmt.Errorf("open contacts file: %w", err)
	}
	defer file.Close()
	data, err := io.ReadAll(io.LimitReader(file, maxContactsFileBytes+1))
	if err != nil {
		return nil, fmt.Errorf("read contacts file: %w", err)
	}
	if len(data) > maxContactsFileBytes {
		return nil, errors.New("contacts file exceeds 64 MiB")
	}
	if !utf8.Valid(data) {
		return nil, errors.New("contacts file must use UTF-8")
	}
	return a.calendarInvoke("carddav.importLocal", map[string]any{"vcf": string(data)})
}

// exportContactsFile writes the address book on this device to a chosen
// .vcf file.
func (a *App) exportContactsFile(ctx context.Context) (any, error) {
	// A piece at a time, so one sidecar reply stays far under its line
	// limit. The digest of the first piece names the copy of the book the
	// core took then, which the later pieces come from.
	var document strings.Builder
	var count any
	offset := 0.0
	digest := ""
	for {
		request := map[string]any{"offset": offset}
		if digest != "" {
			request["digest"] = digest
		}
		res, err := a.calendarInvoke("carddav.exportLocal", request)
		if err != nil {
			return nil, err
		}
		result, _ := res.(map[string]any)
		page, _ := result["vcf"].(string)
		document.WriteString(page)
		count = result["count"]
		digest, _ = result["digest"].(string)
		if document.Len() > maxContactsFileBytes {
			return nil, errors.New("contacts exceed 64 MiB, too large to export")
		}
		next, more := result["next"].(float64)
		if !more || next <= offset {
			break
		}
		offset = next
	}
	if document.Len() == 0 {
		return nil, errors.New("nothing to export")
	}
	dest, err := saveFileDialog(ctx, wailsRuntime.SaveDialogOptions{
		Title: "Export contacts", DefaultFilename: "meron-contacts.vcf", CanCreateDirectories: true,
		Filters: contactsFileFilters(),
	})
	if err != nil {
		return nil, err
	}
	if dest == "" {
		return map[string]any{"saved": false}, nil
	}
	data := []byte(document.String())
	err = writeFileAtomic(dest, data, 0o600, 0o700)
	if errors.Is(err, os.ErrPermission) {
		// A sandboxed file chooser can grant write access only to the file.
		err = os.WriteFile(dest, data, 0o600)
	}
	if err != nil {
		return nil, fmt.Errorf("write contacts file: %w", err)
	}
	return map[string]any{"saved": true, "count": count}, nil
}
