package meron

import (
	"context"
	"embed"
	"fmt"
	"io/fs"
	"log"
	"net/http"
	"os"
	"runtime"
	"strings"

	"meron/internal/desktopruntime"

	"github.com/wailsapp/wails/v3/pkg/application"
	"github.com/wailsapp/wails/v3/pkg/events"
)

//go:embed all:frontend/dist
var assets embed.FS

//go:embed build/tray-color.png
var trayIconPNG []byte

//go:embed build/tray-color-unread.png
var trayIconUnreadPNG []byte

//go:embed build/trayicon-mono.png
var trayIconMonoPNG []byte

//go:embed build/trayicon.ico
var trayIconICO []byte

//go:embed build/trayicon-unread.ico
var trayIconUnreadICO []byte

var globalApp *App

// Run starts Meron: a desktop window, or with the server build tag, a web server.
func Run() {
	if cliOptionRequested(os.Args[1:], "-h", "--help") {
		attachHelpConsole()
		if serverMode {
			fmt.Print(webCommandLineHelp)
		} else {
			fmt.Print(commandLineHelp)
		}
		return
	}
	serverOptions := webServerOptions(os.Getenv)
	readWebDemoPassword()
	if serverMode {
		if cliOptionRequested(os.Args[1:], "--set-password") {
			if err := setWebPassword(os.Stdin, os.Stdout); err != nil {
				log.Fatal(err)
			}
			return
		}
		if err := startWebFront(&serverOptions); err != nil {
			log.Fatal(err)
		}
	}
	setupNativeSpellChecking()

	app := NewApp()
	app.startInBackground = backgroundRequested(os.Args[1:])
	app.windowHidden.Store(app.startInBackground)
	globalApp = app
	startMaximised := app.window.Maximised
	integrated := integratedTitlebarSupported && app.window.Titlebar != titlebarSystem
	integratedTitlebar.Store(integrated)
	installWindowChrome(integrated)

	native := application.New(application.Options{
		Name:                        appTitle(),
		Icon:                        appIconPNG,
		Windows:                     application.WindowsOptions{WndClass: "wailsWindow"},
		Linux:                       linuxOptions(os.Getenv, fileExists),
		Mac:                         application.MacOptions{ApplicationShouldTerminateAfterLastWindowClosed: false},
		Services:                    []application.Service{application.NewService(&desktopService{app: app})},
		Server:                      serverOptions,
		DisableDefaultSignalHandler: true,
		ShouldQuit:                  app.shouldQuit,
		Assets: application.AssetOptions{
			Handler:    desktopAssetHandler(),
			Middleware: application.ChainMiddleware(runtimeGuard, cspMiddleware),
		},
		SingleInstance: &application.SingleInstanceOptions{
			UniqueID: appUniqueID(),
			OnSecondInstanceLaunch: func(data application.SecondInstanceData) {
				go app.HandleSecondInstanceLaunch(emlArgumentsAt(data.Args, data.WorkingDir))
			},
		},
		OnShutdown: func() { app.Shutdown(app.ctx) },
	})
	desktopruntime.App = native
	// The chosen app icon is drawn once the app has started: Wails sets
	// Options.Icon after the services start, which on macOS would replace a
	// custom Dock icon drawn any earlier. Recolouring takes a moment, so it runs
	// off the event loop.
	native.Event.OnApplicationEvent(events.Common.ApplicationStarted, func(*application.ApplicationEvent) {
		go app.applyAppIcon()
	})
	native.Event.OnApplicationEvent(events.Common.ApplicationLaunchedWithUrl, func(event *application.ApplicationEvent) {
		app.openMailtoURL(event.Context().URL())
	})
	native.Event.OnApplicationEvent(events.Common.ApplicationOpenedWithFile, func(event *application.ApplicationEvent) {
		path := event.Context().Filename()
		go app.openEmlArguments([]string{path})
	})
	options := application.WebviewWindowOptions{
		Title: appTitle(), Width: app.window.Width, Height: app.window.Height,
		StartState: startWindowState(startMaximised), Hidden: startWindowHidden || app.startInBackground,
		Frameless: framelessTitlebar && integrated, EnableFileDrop: nativeFileDrop || runtime.GOOS == "windows",
		Mac:         application.MacWindow{TitleBar: application.MacTitleBarHidden},
		Permissions: chatPermissions,
	}
	if roundedWindowCorners {
		options.BackgroundType = application.BackgroundTypeTransparent
	}
	// Every window, the main one included, starts with the shipped icon.
	native.Window.OnCreate(func(window application.Window) {
		window.OnWindowEvent(events.Common.WindowRuntimeReady, func(_ *application.WindowEvent) { refreshWindowIcons() })
	})
	desktopruntime.Window = native.Window.NewWithOptions(options)
	if runtime.GOOS == "darwin" {
		desktopruntime.Window.OnWindowEvent(events.Mac.WindowShow, func(_ *application.WindowEvent) {
			// Wails shows the window directly when reopening from the Dock.
			app.windowHidden.Store(false)
		})
	}
	desktopruntime.Window.OnWindowEvent(events.Common.WindowRuntimeReady, func(_ *application.WindowEvent) {
		if app.startInBackground {
			prepareBackgroundWindow()
		}
		alignNativeTitlebar()
		if !app.startInBackground {
			maximiseOnDomReady(app.ctx, startMaximised)
		}
		app.emlStartOnce.Do(app.startEmlReaders)
	})
	desktopruntime.Window.RegisterHook(events.Common.WindowClosing, func(event *application.WindowEvent) {
		// Keep the main window alive until the whole application exits. A
		// document window must never leave a destroyed main window behind.
		event.Cancel()
		app.mainWindowCloseRequested()
	})
	setupNotificationDelegateEarly()
	if err := native.Run(); err != nil {
		log.Fatal(err)
	}
}

// desktopService exposes only the command bridge, not lifecycle methods.
type desktopService struct{ app *App }

func (s *desktopService) ServiceStartup(ctx context.Context, _ application.ServiceOptions) error {
	s.app.Startup(ctx)
	return nil
}

// Invoke takes the call's context from Wails, which names the browser tab a
// call came from in the web version.
func (s *desktopService) Invoke(ctx context.Context, command string, payload map[string]any) (any, error) {
	return s.app.InvokeContext(ctx, command, payload)
}

func desktopAssetHandler() http.Handler {
	return desktopAssetHandlerWithAssets(assets)
}

func desktopAssetHandlerWithAssets(assets fs.FS) http.Handler {
	frontend := withProfileMeta(application.AssetFileServerFS(assets))
	profilePage := profilePageHandler()
	profileStorage := profileStorageHandler()
	media := mediaHandler()
	transfers := webTransfers.handler()
	upload := composerUploadHandler()
	return http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		// The open server profile's files are its server's.
		if serveOnServer(w, r) {
			return
		}
		if strings.HasPrefix(r.URL.Path, "/media/") {
			media.ServeHTTP(w, r)
			return
		}
		if r.URL.Path == composerUploadPath {
			upload.ServeHTTP(w, r)
			return
		}
		switch r.URL.Path {
		case profilePagePath:
			profilePage.ServeHTTP(w, r)
			return
		case profileStoragePath:
			profileStorage.ServeHTTP(w, r)
			return
		}
		if serverMode && strings.HasPrefix(r.URL.Path, webTransferPath) {
			transfers.ServeHTTP(w, r)
			return
		}
		frontend.ServeHTTP(w, r)
	})
}

// contentSecurityPolicy is defined per build tag: the strict same-origin policy
// in csp_prod.go (production builds) and a relaxed policy in csp_dev.go that lets
// the Vite dev server's inline preamble and HMR websockets through. In `wails3 dev`
// the page is served from wails.localhost and proxied to Vite, so this middleware
// runs on dev responses too — hence the dev variant.
//
// The script in each mail's frame is written into the frame's document, which is
// under this policy too: it is let in by its hash.
func cspMiddleware(next http.Handler) http.Handler {
	policy := withMailFrameScript(contentSecurityPolicy, assets)
	return http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		w.Header().Set("Content-Security-Policy", policy)
		next.ServeHTTP(w, r)
	})
}

// withMailFrameScript adds the hash vite.config.js leaves beside the frontend it
// builds. A policy that allows inline scripts anyway (csp_dev.go) stays as it is:
// a hash would turn that off.
func withMailFrameScript(policy string, assets fs.FS) string {
	hash, err := fs.ReadFile(assets, "frontend/dist/mail-frame.sha256")
	if err != nil || strings.Contains(policy, "script-src 'self' 'unsafe-inline'") {
		return policy
	}
	return strings.Replace(policy, "script-src 'self'", "script-src 'self' '"+strings.TrimSpace(string(hash))+"'", 1)
}

// webServerOptions lets the web version be served under the public addresses
// a reverse proxy in front of it uses, such as https://mail.example.com, given
// comma-separated in MERON_WEB_ORIGINS. Without them, it answers only to
// localhost and IP addresses.
func webServerOptions(getenv func(string) string) application.ServerOptions {
	var origins []string
	for _, origin := range strings.Split(getenv("MERON_WEB_ORIGINS"), ",") {
		if origin = strings.TrimSpace(origin); origin != "" {
			origins = append(origins, origin)
		}
	}
	return application.ServerOptions{WebSocketOriginPatterns: origins}
}
