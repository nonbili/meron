//go:build linux && !bindings && !server

package meron

/*
#cgo pkg-config: gtk4

#include <stdlib.h>
#include <gtk/gtk.h>

static gboolean applyPreferDarkTheme(gpointer data) {
	GtkSettings *settings = gtk_settings_get_default();
	if (settings != NULL) {
		gboolean dark = data != NULL;
		GParamSpec *pspec = g_object_class_find_property(G_OBJECT_GET_CLASS(settings), "gtk-interface-color-scheme");
		if (pspec != NULL && G_IS_PARAM_SPEC_ENUM(pspec)) {
			GEnumValue *val = g_enum_get_value_by_nick(G_PARAM_SPEC_ENUM(pspec)->enum_class, dark ? "dark" : "light");
			if (val != NULL) {
				g_object_set(settings, "gtk-interface-color-scheme", val->value, NULL);
				return G_SOURCE_REMOVE;
			}
		}
		g_object_set(settings, "gtk-application-prefer-dark-theme", dark, NULL);
	}
	return G_SOURCE_REMOVE;
}

static void setPreferDarkTheme(int dark) {
	g_idle_add(applyPreferDarkTheme, dark ? GINT_TO_POINTER(1) : NULL);
}

static GtkCssProvider *titlebarProvider = NULL;
static GtkCssProvider *tooltipProvider = NULL;

// Native WebKitGTK tooltips (e.g. on disabled buttons or inside email iframes,
// where HoverTips does not intercept) inherit their colors from the user's
// GTK 4 theme and ~/.config/gtk-4.0/gtk.css. Some themes (e.g. KDE/SonicDE
// setups) override tooltip text to a dark color when Meron switches GTK to its
// light variant while leaving GTK's dark tooltip background intact, making
// tooltips unreadable. Registering at USER + 1 intentionally overrides user
// gtk.css for these remaining native tooltips to guarantee readability.
static const char *tooltipCss =
	"tooltip, tooltip.background {\n"
	"\tbackground-color: rgba(38, 38, 38, 0.95);\n"
	"\tbackground-image: none;\n"
	"\tborder: 1px solid rgba(255, 255, 255, 0.1);\n"
	"\tborder-radius: 6px;\n"
	"\tcolor: #ffffff;\n"
	"}\n"
	"tooltip * {\n"
	"\tcolor: #ffffff;\n"
	"}\n";

// Takes ownership of css (a g_strdup'd string).
static gboolean applyTitlebarCss(gpointer data) {
	gchar *css = data;
	GdkDisplay *display = gdk_display_get_default();
	if (display != NULL) {
		if (titlebarProvider == NULL) {
			titlebarProvider = gtk_css_provider_new();
			gtk_style_context_add_provider_for_display(display, GTK_STYLE_PROVIDER(titlebarProvider),
				GTK_STYLE_PROVIDER_PRIORITY_APPLICATION);
		}
		if (tooltipProvider == NULL) {
			tooltipProvider = gtk_css_provider_new();
			gtk_css_provider_load_from_string(tooltipProvider, tooltipCss);
			gtk_style_context_add_provider_for_display(display, GTK_STYLE_PROVIDER(tooltipProvider),
				GTK_STYLE_PROVIDER_PRIORITY_USER + 1);
		}
		gtk_css_provider_load_from_string(titlebarProvider, css);
	}
	g_free(css);
	return G_SOURCE_REMOVE;
}

static void setTitlebarCss(const char *css) {
	g_idle_add(applyTitlebarCss, g_strdup(css));
}

static GtkCssProvider *popupProvider = NULL;

// Takes ownership of css (a g_strdup'd string).
static gboolean applyPopupCss(gpointer data) {
	gchar *css = data;
	GdkDisplay *display = gdk_display_get_default();
	if (display != NULL) {
		if (popupProvider == NULL) {
			popupProvider = gtk_css_provider_new();
			gtk_style_context_add_provider_for_display(display, GTK_STYLE_PROVIDER(popupProvider),
				GTK_STYLE_PROVIDER_PRIORITY_USER + 1);
		}
		gtk_css_provider_load_from_string(popupProvider, css);
	}
	g_free(css);
	return G_SOURCE_REMOVE;
}

static void setPopupCss(const char *css) {
	g_idle_add(applyPopupCss, g_strdup(css));
}
*/
import "C"

import (
	"fmt"
	"sync"
	"unsafe"
)

// setNativeWindowDark switches GTK to the dark variant of the current theme.
//
// That is what decorates the title bar: with client-side decorations GTK draws
// the header bar itself, and under a window manager GTK reflects the preference
// onto the toplevel's _GTK_THEME_VARIANT so the WM picks its dark frame.
//
// The property is set from a GTK idle callback because invoke() runs on a
// request goroutine, not the thread owning the GTK main loop.
func setNativeWindowDark(dark bool) {
	value := C.int(0)
	if dark {
		value = 1
	}
	C.setPreferDarkTheme(value)
}

// floatingDecoration selects the frame GTK draws around a floating window;
// maximised, fullscreen and tiled windows keep GTK's square frame.
const floatingDecoration = `window.csd:not(.message):not(.maximized):not(.fullscreen):not(.tiled):not(.tiled-top):not(.tiled-bottom):not(.tiled-left):not(.tiled-right)`

// decorationCss rounds all four corners of that frame (outline and shadow);
// stock GTK 4 rounds only the top two. The webview rounds its own corners to
// match (html.window-rounded). With the integrated title bar the window is
// libadwaita's: 15px corners and its shadow (libadwaita 1.8 default.css,
// window.csd and window.csd:backdrop).
func decorationCss(fg string) string {
	if !integratedTitlebarActive() {
		return floatingDecoration + " {\n\tborder-radius: 8px;\n}\n"
	}
	return floatingDecoration + ` {
	border-radius: 15px;
	box-shadow: 0 0 14px 5px rgba(0, 0, 0, 0.15), 0 0 5px 2px rgba(0, 0, 0, 0.1), 0 0 0 1px rgba(0, 0, 0, 0.05);
}
` + floatingDecoration + `:backdrop {
	box-shadow: 0 0 14px 5px transparent, 0 0 10px 5px rgba(0, 0, 0, 0.08), 0 0 0 1px rgba(0, 0, 0, 0.05);
}
` + tiledDecorationCss(fg)
}

// tiledDecorationCss: a tiled window's edge is libadwaita's 1px line in the
// window's text color at 15% (window.csd.tiled, --border-opacity), where GTK's
// default theme draws a darker outline down the middle of a split screen.
func tiledDecorationCss(fg string) string {
	line := "rgba(255, 255, 255, 0.15)"
	if opaqueHexColor.MatchString(fg) {
		line = fmt.Sprintf("alpha(%s, 0.15)", fg)
	}
	return fmt.Sprintf(`window.csd.tiled, window.csd.tiled-top, window.csd.tiled-right, window.csd.tiled-bottom, window.csd.tiled-left,
window.csd.tiled:backdrop, window.csd.tiled-top:backdrop, window.csd.tiled-right:backdrop, window.csd.tiled-bottom:backdrop, window.csd.tiled-left:backdrop {
	box-shadow: 0 0 0 1px %s, 0 0 0 20px transparent;
}
`, line)
}

var (
	titlebarColorsMu sync.Mutex
	titlebarBg       string
	titlebarFg       string
)

// refreshNativeTitlebarCss re-applies the title bar CSS after the title bar
// mode changes, keeping the last colors.
func refreshNativeTitlebarCss() {
	titlebarColorsMu.Lock()
	bg, fg := titlebarBg, titlebarFg
	titlebarColorsMu.Unlock()
	setNativeTitlebarColors(bg, fg)
}

// setNativeTitlebarColors paints the title bar GTK draws itself (client-side
// decorations, e.g. GNOME on Wayland) in the side nav's colors, so the window
// top reads as one piece with the rail. Server-side frames drawn by the window
// manager ignore it and keep following setNativeWindowDark. Anything but an
// opaque #rrggbb pair clears the color override (the values are spliced into
// CSS); the rounded corners stay.
func setNativeTitlebarColors(bg, fg string) {
	titlebarColorsMu.Lock()
	titlebarBg, titlebarFg = bg, fg
	titlebarColorsMu.Unlock()
	css := decorationCss(fg)
	if opaqueHexColor.MatchString(bg) && opaqueHexColor.MatchString(fg) {
		css += fmt.Sprintf(`headerbar.default-decoration, headerbar.default-decoration:backdrop,
.titlebar.default-decoration, .titlebar.default-decoration:backdrop {
	background: %[1]s;
	color: %[2]s;
	border-color: %[1]s;
	box-shadow: none;
}
headerbar.default-decoration windowcontrols button,
headerbar.default-decoration:backdrop windowcontrols button,
.titlebar.default-decoration windowcontrols button,
.titlebar.default-decoration:backdrop windowcontrols button {
	color: %[2]s;
}`, bg, fg)
	}
	cs := C.CString(css)
	defer C.free(unsafe.Pointer(cs))
	C.setTitlebarCss(cs)
}

// popupCss colors the popovers WebKitGTK opens outside the page: the list of a
// <select> (a tree view) and the context menu of text fields.
func popupCss(bg, fg string) string {
	if !opaqueHexColor.MatchString(bg) || !opaqueHexColor.MatchString(fg) {
		return ""
	}
	return fmt.Sprintf(`popover > contents, popover > arrow {
	background-color: %[1]s;
	background-image: none;
	border-color: alpha(%[2]s, 0.15);
}
popover > contents, popover > contents * {
	color: %[2]s;
}
popover scrolledwindow, popover treeview.view {
	background-color: %[1]s;
	background-image: none;
}
popover treeview.view:selected, popover modelbutton:hover, popover modelbutton:selected {
	background-color: alpha(%[2]s, 0.1);
	background-image: none;
	color: %[2]s;
}
popover treeview.view:disabled, popover modelbutton:disabled, popover modelbutton:disabled * {
	color: alpha(%[2]s, 0.5);
}
`, bg, fg)
}

// setNativePopupColors gives those popovers the colors of Meron's own menus.
// setNativeWindowDark is not enough: a GTK theme without a light variant, or a
// user gtk.css with fixed colors, keeps them dark under a light Meron theme.
// Anything but an opaque #rrggbb pair leaves them to the GTK theme.
func setNativePopupColors(bg, fg string) {
	cs := C.CString(popupCss(bg, fg))
	defer C.free(unsafe.Pointer(cs))
	C.setPopupCss(cs)
}
