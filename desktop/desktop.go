package meron

import (
	"crypto/sha256"
	"fmt"
	"net/url"
	"os"
	"os/exec"
	"path/filepath"
	"runtime"
	"strconv"
	"strings"

	"github.com/wailsapp/wails/v3/pkg/application"
	wailsRuntime "meron/internal/desktopruntime"
)

// installDesktopEntry writes a .desktop file and icon into the user's
// XDG data dir so GNOME/KDE/etc. show the app's logo in the dock and
// switcher, and registers Meron as the user's mailto: handler. Safe to
// call on every startup: it only rewrites files when their content has changed.
//
// alternative is the app icon the user chose in place of the shipped one, as
// PNG data filed under name; nil keeps the shipped icon.
func installDesktopEntry(name string, alternative []byte) {
	if runtime.GOOS != "linux" {
		return
	}

	exe, err := os.Executable()
	if err != nil {
		return
	}
	exe, err = filepath.EvalSymlinks(exe)
	if err != nil {
		return
	}

	dataHome := os.Getenv("XDG_DATA_HOME")
	if dataHome == "" {
		home, err := os.UserHomeDir()
		if err != nil {
			return
		}
		dataHome = filepath.Join(home, ".local", "share")
	}

	iconPath := filepath.Join(dataHome, "icons", "meron.png")
	desktopPath := filepath.Join(dataHome, "applications", "meron.desktop")

	writeIfChanged(iconPath, appIconPNG)

	// An alternative is referenced by path under a name of its own. Shells
	// cache icons by name, so swapping the bytes behind "meron" would keep
	// showing the old one until the next login.
	icon := "meron"
	iconsDir := filepath.Join(dataHome, "icons")
	if len(alternative) > 0 {
		icon = filepath.Join(iconsDir, alternativeIconPrefix+strings.TrimPrefix(name, "#")+".png")
		writeIfChanged(icon, alternative)
	}
	// Each colour tried leaves a file behind; only the one in use is kept.
	if stale, err := filepath.Glob(filepath.Join(iconsDir, alternativeIconPrefix+"*.png")); err == nil {
		for _, path := range stale {
			if path != icon {
				_ = os.Remove(path)
			}
		}
	}

	desktop := desktopEntry(desktopLaunchTarget(exe, os.Getenv), icon)
	writeIfChanged(desktopPath, []byte(desktop))

	// Refresh the MIME associations database so the mailto: handler takes
	// effect without a re-login. No-op on hosts without the utility.
	if bin, err := exec.LookPath("update-desktop-database"); err == nil {
		appsDir := filepath.Join(dataHome, "applications")
		go func() { _ = exec.Command(bin, appsDir).Run() }()
	}
}

// alternativeIconPrefix starts the file name of a recoloured launcher icon.
const alternativeIconPrefix = "meron-icon-"

// desktopEntry renders the .desktop file launching target with icon, an icon
// theme name or an absolute path.
func desktopEntry(target, icon string) string {
	return fmt.Sprintf(`[Desktop Entry]
Type=Application
Name=Meron
Comment=Messages that spark joy
Exec=%s %%U
Icon=%s
Terminal=false
Categories=Office;Network;Email;
StartupWMClass=%s
MimeType=x-scheme-handler/mailto;message/rfc822;
`, desktopExecArg(target), icon, desktopProgramName)
}

// writeIfChanged makes path hold data, leaving a file that already does alone.
//
// The file is replaced rather than written into. AppImage integrators (Gear
// Lever, AppImageLauncher) install their own meron.desktop at this path, some
// of them read-only, and writing into a read-only file fails even for its
// owner: the entry then kept the integrator's icon and window class, and the
// app icon setting did nothing. Renaming a new file over it only needs the
// directory to be writable. A failure is logged, since nothing else would show
// why the launcher is stale.
func writeIfChanged(path string, data []byte) {
	if existing, err := os.ReadFile(path); err == nil {
		if sha256.Sum256(existing) == sha256.Sum256(data) {
			return
		}
	}
	if err := writeFileAtomic(path, data, 0o644, 0o755); err != nil && globalApp != nil {
		globalApp.logf("desktop entry: cannot write %s: %v", path, err)
	}
}

// desktopProgramName is the name the windows announce themselves under (the
// Wayland app_id and the X11 WM_CLASS), and so what StartupWMClass has to say
// for the shell to tie a window to the launcher. GTK 4 takes the Wayland app_id
// from the GtkApplication id, which Wails would otherwise derive from the app
// name ("org.wails.Meron"), and X11 takes WM_CLASS from the program name, which
// GTK would otherwise take from argv[0] (inside an AppImage, the image's file
// name). Both are set to this, so it has to be a valid GApplication id.
//
// It is not the Flathub id: a launcher named after a window's id wins over
// StartupWMClass in docks such as Waybar's, and GNOME checks StartupWMClass
// before the sandbox, so with one id for both editions installed side by side
// each edition's windows could land on the other's launcher.
const desktopProgramName = "jp.nonbili.meron.standalone"

// snapProgramName is desktopProgramName for the snap, whose launcher the
// release workflow gives this StartupWMClass, keeping it apart from the
// standalone launcher in the same way.
const snapProgramName = "jp.nonbili.meron.snap"

// linuxOptions names the app for release builds: inside Flatpak after the
// Flatpak id, which its exported launcher is named after, inside the snap
// snapProgramName, and elsewhere desktopProgramName. Dev launches keep the
// names Wails and GTK derive, so they stay apart from an installed copy in the
// dock.
//
// A sandbox's variables leak into what is started from a shell inside another
// app's sandbox, so they only count when they are Meron's own: SNAP_NAME has to
// be this snap's name, and FLATPAK_ID needs /.flatpak-info, which only exists
// within a Flatpak sandbox.
func linuxOptions(getenv func(string) string, exists func(string) bool) application.LinuxOptions {
	if isWailsDevLaunch() {
		return application.LinuxOptions{}
	}
	id := desktopProgramName
	if flatpak := getenv("FLATPAK_ID"); flatpak != "" && exists("/.flatpak-info") {
		id = flatpak
	} else if getenv("SNAP_NAME") == "meron" {
		id = snapProgramName
	}
	return application.LinuxOptions{ApplicationID: id, ProgramName: id}
}

// desktopLaunchTarget returns the path the launcher should execute. That is
// the executable, except inside an AppImage: there exe sits in the image's
// temporary mount, which is gone once the app quits, and the image itself is
// what has to be started.
func desktopLaunchTarget(exe string, getenv func(string) string) string {
	if image := appImagePath(exe, getenv); image != "" {
		return image
	}
	return exe
}

// appImagePath returns the path of the AppImage exe runs from, or "" when it
// is not running from one. The runtime exports the image's path as APPIMAGE
// and its mount as APPDIR.
//
// Both are inherited by child processes, so a copy merely started from
// another AppImage sees them too; they only count when exe is inside APPDIR.
func appImagePath(exe string, getenv func(string) string) string {
	image, appDir := getenv("APPIMAGE"), getenv("APPDIR")
	if image == "" || appDir == "" || !filepath.IsAbs(image) {
		return ""
	}
	if resolved, err := filepath.EvalSymlinks(appDir); err == nil {
		appDir = resolved
	}
	rel, err := filepath.Rel(appDir, exe)
	if err != nil || rel == ".." || strings.HasPrefix(rel, ".."+string(filepath.Separator)) {
		return ""
	}
	return image
}

func desktopExecArg(path string) string {
	if strings.ContainsAny(path, " \t\n\"'\\") {
		return strconv.Quote(path)
	}
	return path
}

func (a *App) queueStartupMailtoURLs(args []string) {
	urls := mailtoURLs(args)
	if len(urls) == 0 {
		return
	}
	a.mailtoMu.Lock()
	a.pendingMailto = append(a.pendingMailto, urls...)
	a.mailtoMu.Unlock()
}

func (a *App) consumePendingMailto() []string {
	a.mailtoMu.Lock()
	defer a.mailtoMu.Unlock()
	urls := append([]string(nil), a.pendingMailto...)
	a.pendingMailto = nil
	if urls == nil {
		return []string{}
	}
	return urls
}

func (a *App) openMailtoURL(raw string) {
	if !isMailtoURL(raw) {
		return
	}
	if a.ctx == nil {
		a.queueStartupMailtoURLs([]string{raw})
		return
	}
	a.showMainWindow()
	wailsRuntime.EventsEmit(a.ctx, "mailto.open", raw)
}

func mailtoURLs(args []string) []string {
	urls := make([]string, 0, len(args))
	for _, arg := range args {
		if isMailtoURL(arg) {
			urls = append(urls, arg)
		}
	}
	return urls
}

func isMailtoURL(raw string) bool {
	u, err := url.Parse(strings.TrimSpace(raw))
	return err == nil && strings.EqualFold(u.Scheme, "mailto")
}
