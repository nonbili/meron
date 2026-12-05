//go:build linux && !bindings && !server

package meron

/*
#cgo pkg-config: gtk4

#include <stdlib.h>
#include <gtk/gtk.h>
#ifdef GDK_WINDOWING_WAYLAND
#include <gdk/wayland/gdkwayland.h>
#endif

static GtkWindow *mainWindow = NULL;
static gboolean wantIntegrated = FALSE;
static gboolean waitStartupMaximise = FALSE;
static gboolean startupReady = FALSE;
static gboolean startupRevealed = FALSE;

static void revealStartupIfReady(void) {
	if (mainWindow == NULL || startupRevealed || !startupReady || waitStartupMaximise) return;
	gtk_widget_set_opacity(GTK_WIDGET(mainWindow), 1.0);
	startupRevealed = TRUE;
}

static GMutex chromeMu;
static gchar *decorationLayout = NULL;
static gchar *doubleClickAction = NULL;

// GtkSettings mirrors GNOME's org.gnome.desktop.wm.preferences button-layout
// and action-double-click-titlebar; keep a copy the Go side can read from any
// thread.
static void readChromeSettings(void) {
	GtkSettings *settings = gtk_settings_get_default();
	if (settings == NULL) return;
	gchar *layout = NULL, *doubleClick = NULL;
	g_object_get(settings, "gtk-decoration-layout", &layout, "gtk-titlebar-double-click", &doubleClick, NULL);
	g_mutex_lock(&chromeMu);
	g_free(decorationLayout);
	decorationLayout = layout;
	g_free(doubleClickAction);
	doubleClickAction = doubleClick;
	g_mutex_unlock(&chromeMu);
}

static void onChromeSettingChanged(GObject *object, GParamSpec *pspec, gpointer data) {
	readChromeSettings();
}

// An empty custom titlebar that is never shown: GTK keeps its client-side
// decorations (shadow, resize edges outside the window, tiling) but draws no
// title bar, so the page's own title bar (TitleBar.tsx) takes its place.
//
// Switching back sets a title bar built the way GTK builds its default one
// (gtkwindow.c, create_titlebar): unsetting the custom one instead could leave
// the webview unrefreshed until restart.

// Whether the window is tiled (snapped to a screen edge), which Wails doesn't
// report: its IsNormal() is true for a half-screen window. Written on the GTK
// thread, read from Go.
static volatile gint tiled = 0;

static const GdkToplevelState TILED_STATES = GDK_TOPLEVEL_STATE_TILED | GDK_TOPLEVEL_STATE_TOP_TILED |
	GDK_TOPLEVEL_STATE_RIGHT_TILED | GDK_TOPLEVEL_STATE_BOTTOM_TILED | GDK_TOPLEVEL_STATE_LEFT_TILED;

static int isTiled(void) {
	return g_atomic_int_get(&tiled);
}

// Defined in Go (window_chrome_linux_export.go).
extern void goWindowStateChanged(void);
extern void goWindowTitlebarUnavailable(void);

// Tiling can land after the page's resize event, so the page is told to ask
// again (window.stateChanged) once GTK has the new state.
static void onWindowState(GObject *object, GParamSpec *pspec, gpointer data) {
	GdkToplevelState state = gdk_toplevel_get_state(GDK_TOPLEVEL(object));
	g_atomic_int_set(&tiled, (state & TILED_STATES) != 0);
	if (state & GDK_TOPLEVEL_STATE_MAXIMIZED) {
		waitStartupMaximise = FALSE;
		revealStartupIfReady();
	}
	goWindowStateChanged();
}

static gboolean maximiseAfterConfigure = FALSE;

static void onBackgroundConfigure(GdkSurface *surface, int width, int height, gpointer data) {
	if (maximiseAfterConfigure && mainWindow != NULL && gtk_widget_get_mapped(GTK_WIDGET(mainWindow))) {
		// The window manager has now configured the normal window and can
		// retain its restore geometry before accepting maximisation.
		maximiseAfterConfigure = FALSE;
		gtk_window_maximize(mainWindow);
	}
}

static void maximiseOnNextConfigure(void) {
	maximiseAfterConfigure = TRUE;
}

// Whether the current GTK frame has transparent client-side decorations.
// Re-read after installing a custom titlebar: on X11, windows default to
// server-side decorations, and a custom titlebar asks GTK to take ownership
// of the frame. Without compositing GTK uses solid-csd, which must keep
// square corners.
static volatile gint gtkFrame = 0;
static volatile gint liveTitlebar = 0;

static void updateFrame(void) {
	g_atomic_int_set(&gtkFrame,
		gtk_widget_has_css_class(GTK_WIDGET(mainWindow), "csd") &&
		!gtk_widget_has_css_class(GTK_WIDGET(mainWindow), "solid-csd"));
}

static int drawsFrame(void) {
	return g_atomic_int_get(&gtkFrame);
}

static int switchesTitlebarLive(void) {
	// Without transparent CSD, GTK may not have an internal titlebar to
	// swap. Keep that transition at startup too.
	return g_atomic_int_get(&liveTitlebar) && drawsFrame();
}

static void applyTitlebar(void) {
	if (mainWindow == NULL) return;
	if (wantIntegrated) {
		GtkWidget *current = gtk_window_get_titlebar(mainWindow);
		// If preparation missed this window, adding its first titlebar now
		// would unrealize it inside the realize signal. Keep the native bar.
		// A preinstalled solid-csd titlebar is safe even without compositing.
		if (gtk_widget_get_realized(GTK_WIDGET(mainWindow)) && current == NULL &&
			!gtk_widget_has_css_class(GTK_WIDGET(mainWindow), "csd") &&
			!gtk_widget_has_css_class(GTK_WIDGET(mainWindow), "solid-csd")) {
			wantIntegrated = FALSE;
			goWindowTitlebarUnavailable();
			updateFrame();
			return;
		}
		if (current != NULL && !gtk_widget_get_visible(current)) {
			updateFrame();
			return;
		}
		GtkWidget *bar = gtk_box_new(GTK_ORIENTATION_HORIZONTAL, 0);
		gtk_widget_set_visible(bar, FALSE);
		gtk_window_set_titlebar(mainWindow, bar);
	} else if (gtk_window_get_titlebar(mainWindow) != NULL) {
		// As create_titlebar sets it up in gtkwindow.c.
		GtkWidget *bar = gtk_header_bar_new();
		gtk_header_bar_set_show_title_buttons(GTK_HEADER_BAR(bar), TRUE);
		gtk_widget_add_css_class(bar, "default-decoration");
		gtk_window_set_titlebar(mainWindow, bar);
	}
	updateFrame();
}

// Wails has no callback between creating and showing its GtkWindow. Hooking
// GtkApplication::window-added lets us install the custom titlebar as soon as
// Wails constructs the GtkApplicationWindow, before the GdkSurface and WebKit
// child are realized. Installing the first titlebar from realize is too late:
// GTK unrealizes the window while other realize handlers expect a valid surface.
static void prepareTitlebar(GtkWidget *widget) {
	static gboolean prepared = FALSE;
	if (prepared) return;
	prepared = TRUE;
	GdkDisplay *display = gtk_widget_get_display(widget);
	gboolean defaultCsd = g_strcmp0(g_getenv("GTK_CSD"), "1") == 0;
#ifdef GDK_WINDOWING_WAYLAND
	if (GDK_IS_WAYLAND_DISPLAY(display)) defaultCsd = TRUE;
#endif
	// Default X11 windows need a restart to return to the desktop's native
	// frame. Wayland and GTK_CSD=1 windows use GTK titlebars and can swap live.
	g_atomic_int_set(&liveTitlebar, defaultCsd);
	if (wantIntegrated) {
		GtkWidget *bar = gtk_box_new(GTK_ORIENTATION_HORIZONTAL, 0);
		gtk_widget_set_visible(bar, FALSE);
		gtk_window_set_titlebar(GTK_WINDOW(widget), bar);
	}
}

static gboolean onWindowAdded(GSignalInvocationHint *hint, guint n, const GValue *params, gpointer data) {
	GObject *object = g_value_get_object(&params[1]);
	if (!GTK_IS_WINDOW(object)) return TRUE;
	prepareTitlebar(GTK_WIDGET(object));
	return FALSE;
}

// The realized window owns the native state callbacks and startup reveal.
static gboolean onRealize(GSignalInvocationHint *hint, guint n, const GValue *params, gpointer data) {
	GObject *object = g_value_get_object(&params[0]);
	if (!GTK_IS_WINDOW(object)) {
		return TRUE;
	}
	mainWindow = GTK_WINDOW(object);
	// Conceal the initial normal-size window without unmapping it: maximising
	// an unmapped window loses the restore geometry on GNOME. React reveals
	// it after its first frame, while WebKit continues rendering underneath.
	gtk_widget_set_opacity(GTK_WIDGET(object), 0.0);
	g_object_add_weak_pointer(object, (gpointer *)&mainWindow);
	GdkSurface *surface = gtk_native_get_surface(GTK_NATIVE(object));
	if (surface != NULL && GDK_IS_TOPLEVEL(surface)) {
		GdkToplevelState state = gdk_toplevel_get_state(GDK_TOPLEVEL(surface));
		g_atomic_int_set(&tiled, (state & TILED_STATES) != 0);
		g_signal_connect(surface, "notify::state", G_CALLBACK(onWindowState), NULL);
		g_signal_connect(surface, "layout", G_CALLBACK(onBackgroundConfigure), NULL);
	}
	readChromeSettings();
	GtkSettings *settings = gtk_settings_get_default();
	if (settings != NULL) {
		g_signal_connect(settings, "notify::gtk-decoration-layout", G_CALLBACK(onChromeSettingChanged), NULL);
		g_signal_connect(settings, "notify::gtk-titlebar-double-click", G_CALLBACK(onChromeSettingChanged), NULL);
	}
	applyTitlebar();
	revealStartupIfReady();
	return FALSE;
}

static gulong installWindowChrome(int integrated) {
	wantIntegrated = integrated ? TRUE : FALSE;
	// Before gtk_init the widget classes aren't loaded and the lookup fails.
	g_type_class_unref(g_type_class_ref(GTK_TYPE_APPLICATION));
	g_type_class_unref(g_type_class_ref(GTK_TYPE_WINDOW));
	guint windowAddedId = g_signal_lookup("window-added", GTK_TYPE_APPLICATION);
	gulong windowAddedHook = g_signal_add_emission_hook(windowAddedId, 0, onWindowAdded, NULL, NULL);
	guint id = g_signal_lookup("realize", GTK_TYPE_WIDGET);
	g_signal_add_emission_hook(id, 0, onRealize, NULL, NULL);
	return windowAddedHook;
}

static void prepareBackgroundWindow(GtkWidget *window) {
	// Ensure the titlebar is prepared before realize if the window-added hook
	// has not run for this window yet.
	prepareTitlebar(window);
	gtk_widget_realize(window);
}

static gboolean setIntegratedIdle(gpointer data) {
	wantIntegrated = data != NULL;
	applyTitlebar();
	return G_SOURCE_REMOVE;
}

static void setIntegrated(int integrated) {
	g_idle_add(setIntegratedIdle, integrated ? GINT_TO_POINTER(1) : NULL);
}

static gboolean revealStartupIdle(gpointer data) {
	startupReady = TRUE;
	if (data != NULL) waitStartupMaximise = FALSE;
	revealStartupIfReady();
	return G_SOURCE_REMOVE;
}

static void revealStartupWindow(int force) {
	g_idle_add(revealStartupIdle, force ? GINT_TO_POINTER(1) : NULL);
}

// Called before wails.Run, before any GTK callbacks can read this flag.
static void expectStartupMaximise(int maximised) {
	waitStartupMaximise = maximised ? TRUE : FALSE;
}

// The window's own close, so it runs through close-request and Wails'
// OnBeforeClose exactly like the title bar's close button.
static gboolean closeIdle(gpointer data) {
	if (mainWindow != NULL) gtk_window_close(mainWindow);
	return G_SOURCE_REMOVE;
}

static void closeMainWindow(void) {
	g_idle_add(closeIdle, NULL);
}

// Presents the main window with an activation token from the notification
// server. On Wayland GTK hands the token to xdg_activation_v1 when focusing;
// on X11 it carries the startup id (and its _TIME stamp) mutter checks. Either
// way mutter treats this as a genuine activation and switches to the window's
// workspace, unlike a remap, which brings it to the current one.
static gboolean activateWithTokenIdle(gpointer data) {
	gchar *token = data;
	if (mainWindow != NULL) {
		gtk_window_set_startup_id(mainWindow, token);
		gtk_window_present(mainWindow);
	}
	g_free(token);
	return G_SOURCE_REMOVE;
}

static void activateWithToken(const char *token) {
	g_idle_add(activateWithTokenIdle, g_strdup(token));
}

// Caller frees.
static char *copyChromeSetting(int doubleClick) {
	g_mutex_lock(&chromeMu);
	char *value = g_strdup(doubleClick ? doubleClickAction : decorationLayout);
	g_mutex_unlock(&chromeMu);
	return value;
}
*/
import "C"

import (
	"unsafe"

	"meron/internal/desktopruntime"

	"github.com/wailsapp/wails/v3/pkg/application"
)

const integratedTitlebarSupported = true

// GTK keeps its frame without a title bar (an empty custom one), so the window
// isn't frameless.
const framelessTitlebar = false

// Only windows that originally had a GTK titlebar can switch live without
// recreating the WebKit window. A var lets the command tests stub this query.
var titlebarSwitchesLive = func() bool { return C.switchesTitlebarLive() != 0 }

func installWindowChrome(integrated bool) {
	C.installWindowChrome(cBool(integrated))
}

func prepareBackgroundWindow() {
	// Claim the main window's one-shot realize hook before a composer or
	// document window opens, without mapping or focusing the main window.
	application.InvokeSync(func() {
		if window := desktopruntime.Window.NativeWindow(); window != nil {
			C.prepareBackgroundWindow((*C.GtkWidget)(window))
		}
	})
}

func nativeMaximiseOnNextConfigure() {
	application.InvokeSync(func() { C.maximiseOnNextConfigure() })
}

func setNativeTitlebarIntegrated(integrated bool) {
	C.setIntegrated(cBool(integrated))
}

func nativeRevealStartupWindow(force bool) {
	C.revealStartupWindow(cBool(force))
}

func nativeExpectStartupMaximise(maximised bool) {
	C.expectStartupMaximise(cBool(maximised))
}

// nativeDrawsFrame reports whether GTK draws the window frame (see gtkFrame).
func nativeDrawsFrame() bool {
	return C.drawsFrame() != 0
}

// nativeWindowTiled reports whether the window is snapped to a screen edge.
func nativeWindowTiled() bool {
	return C.isTiled() != 0
}

func closeNativeWindow() {
	C.closeMainWindow()
}

// nativeActivateWithToken presents the main window using a notification
// server's activation token; see showAndRaiseMainWindow.
func nativeActivateWithToken(token string) {
	cToken := C.CString(token)
	defer C.free(unsafe.Pointer(cToken))
	C.activateWithToken(cToken)
}

// nativeChromeSettings returns GTK's decoration layout (e.g. "menu:close") and
// double-click action (e.g. "toggle-maximize"); empty until the window exists.
func nativeChromeSettings() (layout, doubleClick string) {
	return copyChromeSetting(0), copyChromeSetting(1)
}

func copyChromeSetting(doubleClick C.int) string {
	value := C.copyChromeSetting(doubleClick)
	if value == nil {
		return ""
	}
	defer C.g_free(C.gpointer(unsafe.Pointer(value)))
	return C.GoString(value)
}

func cBool(value bool) C.int {
	if value {
		return 1
	}
	return 0
}
