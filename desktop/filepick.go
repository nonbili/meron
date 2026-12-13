package meron

import (
	"context"
	"encoding/base64"
	"errors"
	"fmt"
	"os"
	"os/exec"
	"path/filepath"
	"runtime"
	"strings"

	"github.com/wailsapp/wails/v3/pkg/application"
	wailsRuntime "meron/internal/desktopruntime"
)

type pickerWindowKey struct{}

func (a *App) pickImageFile(ctx context.Context, payload map[string]any) (any, error) {
	res, err := a.pickFiles(ctx, payload, true, false)
	if err != nil {
		return nil, err
	}
	resMap, _ := res.(map[string]any)
	if cancelled, _ := resMap["cancelled"].(bool); cancelled {
		return resMap, nil
	}
	files, _ := resMap["files"].([]any)
	if len(files) == 0 {
		return map[string]any{"cancelled": true}, nil
	}
	return files[0], nil
}

func (a *App) pickFiles(ctx context.Context, payload map[string]any, imagesOnly, multiple bool) (any, error) {
	title, _ := payload["title"].(string)
	if title == "" {
		if imagesOnly {
			title = "Choose image"
		} else {
			title = "Choose files"
		}
	}

	a.filePickerMu.Lock()
	defaultDir := a.lastFileDir
	lastDirPath := lastFileDirPath()
	if imagesOnly {
		defaultDir = a.lastImageDir
		lastDirPath = lastImageDirPath()
	}
	if defaultDir == "" {
		if data, err := os.ReadFile(lastDirPath); err == nil {
			defaultDir = strings.TrimSpace(string(data))
			if imagesOnly {
				a.lastImageDir = defaultDir
			} else {
				a.lastFileDir = defaultDir
			}
		}
	}
	a.filePickerMu.Unlock()

	defaultDir = filePickerDefaultDir(defaultDir)

	if standalone, _ := payload["compose_window"].(bool); standalone {
		a.composeMu.Lock()
		if a.composeWindow != nil {
			if window, ok := a.composeWindow.window.(*application.WebviewWindow); ok {
				ctx = context.WithValue(ctx, pickerWindowKey{}, window)
			}
		}
		a.composeMu.Unlock()
	}
	if session, _ := payload["thread_window"].(string); session != "" {
		a.composeMu.Lock()
		for _, reader := range a.threadWindows {
			if reader.session == session {
				if window, ok := reader.window.(*application.WebviewWindow); ok {
					ctx = context.WithValue(ctx, pickerWindowKey{}, window)
				}
				break
			}
		}
		a.composeMu.Unlock()
	}
	paths, usedPortal, err := openFilePicker(ctx, title, defaultDir, imagesOnly, multiple)
	if err != nil {
		return nil, err
	}
	if len(paths) == 0 {
		return map[string]any{"cancelled": true}, nil
	}

	// Files to attach go into the media folder, and only their keys come back.
	stage, _ := payload["stage"].(bool)
	files := make([]any, 0, len(paths))
	// A pick that fails as a whole takes back the files it already staged:
	// the page never learns their keys, so nothing else would.
	fail := func(err error) (any, error) {
		if stage {
			removeStagedFiles(files)
		}
		return nil, err
	}
	for _, path := range paths {
		read := readPickedFile
		if stage {
			read = func(path string) (map[string]any, error) { return stageComposerFile(path, filepath.Base(path), false) }
		}
		file, err := read(path)
		if err != nil {
			return fail(err)
		}
		files = append(files, file)
		if mime, _ := file["mime"].(string); imagesOnly && !strings.HasPrefix(mime, "image/") {
			return fail(errors.New("selected file is not an image"))
		}
	}

	if !usedPortal {
		a.filePickerMu.Lock()
		nextDir := filepath.Dir(paths[0])
		if imagesOnly {
			a.lastImageDir = nextDir
		} else {
			a.lastFileDir = nextDir
		}
		if err := os.MkdirAll(filepath.Dir(lastDirPath), 0o755); err == nil {
			_ = os.WriteFile(lastDirPath, []byte(nextDir), 0o600)
		}
		a.filePickerMu.Unlock()
	}

	return map[string]any{"files": files}, nil
}

func openWailsFilePicker(
	ctx context.Context,
	title string,
	defaultDir string,
	imagesOnly bool,
	multiple bool,
) ([]string, error) {
	window, _ := ctx.Value(pickerWindowKey{}).(*application.WebviewWindow)
	options := wailsRuntime.OpenDialogOptions{
		Window:           window,
		Title:            title,
		DefaultDirectory: defaultDir,
	}
	if imagesOnly {
		options.Filters = []wailsRuntime.FileFilter{
			{DisplayName: "Image files (*.png, *.jpg, *.jpeg, *.webp, *.gif)", Pattern: "*.png;*.jpg;*.jpeg;*.webp;*.gif"},
		}
	}

	if multiple {
		return normalizeWailsPickerResult(wailsRuntime.OpenMultipleFilesDialog(ctx, options))
	}
	path, err := wailsRuntime.OpenFileDialog(ctx, options)
	if err != nil || path == "" {
		return normalizeWailsPickerResult(nil, err)
	}
	return []string{path}, nil
}

// openComposerAttachment writes an in-memory composer attachment to the app
// cache and asks the OS to open it with the user's default handler.
func (a *App) openComposerAttachment(ctx context.Context, payload map[string]any) (any, error) {
	filename, _ := payload["filename"].(string)
	data, _ := payload["data"].(string)
	if data == "" {
		return nil, errors.New("missing attachment data")
	}
	if filename == "" {
		filename = "attachment"
	}
	if i := strings.Index(data, ","); strings.HasPrefix(data, "data:") && i >= 0 {
		data = data[i+1:]
	}
	bytes, err := base64.StdEncoding.DecodeString(data)
	if err != nil {
		return nil, fmt.Errorf("decode attachment: %w", err)
	}

	dir := filepath.Join(appCacheDir(), "composer-open")
	if err := os.MkdirAll(dir, 0o755); err != nil {
		return nil, err
	}
	path := filepath.Join(dir, randomBase64URL(8)+"-"+safeFilename(filename))
	if err := os.WriteFile(path, bytes, 0o600); err != nil {
		return nil, fmt.Errorf("write attachment: %w", err)
	}
	if err := openSystemFile(ctx, path); err != nil {
		return nil, err
	}
	return map[string]any{"opened": true, "path": path}, nil
}

func safeFilename(name string) string {
	name = filepath.Base(strings.TrimSpace(name))
	// ".." would name the folder above the one the file is meant for.
	if name == "." || name == ".." || name == string(os.PathSeparator) || name == "" {
		return "attachment"
	}
	replacer := strings.NewReplacer("/", "_", "\\", "_", "\x00", "_", ":", "_")
	return replacer.Replace(name)
}

func openSystemFile(ctx context.Context, path string) error {
	// The web version can't open anything on the server's screen; the browser
	// downloads the file instead.
	if serverMode {
		return webTransfers.offerFile(ctx, path)
	}
	// macOS goes through NSWorkspace rather than `open`, because the App Store
	// build is sandboxed and the sandbox denies exec'ing it.
	if runtime.GOOS == "darwin" {
		return openSystemFileDarwin(path)
	}
	var cmd *exec.Cmd
	switch runtime.GOOS {
	case "windows":
		cmd = exec.Command("rundll32", "url.dll,FileProtocolHandler", path)
	default:
		cmd = exec.Command("xdg-open", path)
	}
	if err := cmd.Start(); err != nil {
		return fmt.Errorf("open attachment: %w", err)
	}
	_ = cmd.Process.Release()
	return nil
}

func lastImageDirPath() string {
	return filepath.Join(appConfigDir(), "last-image-dir")
}

func lastFileDirPath() string {
	return filepath.Join(appConfigDir(), "last-file-dir")
}

func filePickerDefaultDir(candidate string) string {
	if dir, ok := usablePickerDir(candidate); ok {
		return dir
	}
	home, err := os.UserHomeDir()
	if err == nil {
		if dir, ok := usablePickerDir(home); ok {
			return dir
		}
	}
	return ""
}

func usablePickerDir(path string) (string, bool) {
	if path == "" {
		return "", false
	}
	info, err := os.Stat(path)
	if err != nil || !info.IsDir() {
		return "", false
	}
	realPath, err := filepath.EvalSymlinks(path)
	if err == nil && realPath != "" {
		return realPath, true
	}
	return path, true
}
