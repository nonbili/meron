// Appended to window_chrome_linux.go's C preamble by the native startup test.
// Each process owns a fresh GTK display and window, just like an app launch.
void goWindowStateChanged(void) {}
static gboolean fallbackReported = FALSE;
void goWindowTitlebarUnavailable(void) { fallbackReported = TRUE; }

typedef struct {
	gboolean integrated;
	gboolean missedHook;
	gboolean background;
} StartupTestConfig;

static void pumpEvents(void) {
	while (g_main_context_pending(NULL)) g_main_context_iteration(NULL, FALSE);
}

static void onActivate(GtkApplication *app, gpointer userData) {
	StartupTestConfig *cfg = userData;
	GtkWidget *window = gtk_application_window_new(app);
	gtk_window_set_child(GTK_WINDOW(window), gtk_label_new("Titlebar startup test"));
	if (cfg->background) {
		prepareBackgroundWindow(window);
		g_assert(mainWindow == GTK_WINDOW(window));
		g_assert(!gtk_widget_get_mapped(window));
		g_assert(!startupRevealed);
		maximiseOnNextConfigure();
		onBackgroundConfigure(NULL, 0, 0, NULL);
		g_assert(maximiseAfterConfigure);
		revealStartupWindow(TRUE);
		pumpEvents();
		g_assert(startupRevealed);
		g_assert(!gtk_widget_get_mapped(window));
	}
	gtk_window_present(GTK_WINDOW(window));
	pumpEvents();
	if (cfg->background) {
		gint64 deadline = g_get_monotonic_time() + G_TIME_SPAN_SECOND;
		while (maximiseAfterConfigure && g_get_monotonic_time() < deadline) {
			pumpEvents();
			g_usleep(1000);
		}
		g_assert(!maximiseAfterConfigure);
	}

	g_assert(mainWindow == GTK_WINDOW(window));
	g_assert(gtk_widget_get_realized(window));
	g_assert(gtk_widget_get_mapped(window));
	if (cfg->missedHook && g_strcmp0(g_getenv("GDK_BACKEND"), "x11") == 0) g_assert(fallbackReported);
	if (cfg->missedHook && fallbackReported) {
		g_assert(!wantIntegrated);
		g_assert(gtk_window_get_titlebar(mainWindow) == NULL);
		gtk_window_destroy(GTK_WINDOW(window));
		g_application_quit(G_APPLICATION(app));
		return;
	}
	g_assert(!fallbackReported);
	g_assert(wantIntegrated == cfg->integrated);
	if (g_strcmp0(g_getenv("GDK_BACKEND"), "x11") == 0) {
		g_assert(!switchesTitlebarLive());
	}
	GtkWidget *bar = gtk_window_get_titlebar(mainWindow);
	if (cfg->integrated) {
		g_assert(bar != NULL);
		g_assert(!gtk_widget_get_visible(bar));
		applyTitlebar();
		g_assert(gtk_window_get_titlebar(mainWindow) == bar);
	} else {
		// A native GTK header is internal; X11's native header is external.
		// Neither is exposed by get_titlebar as a custom titlebar.
		g_assert(bar == NULL);
	}

	if (switchesTitlebarLive()) {
		wantIntegrated = TRUE;
		applyTitlebar();
		wantIntegrated = FALSE;
		applyTitlebar();
		g_assert(GTK_IS_HEADER_BAR(gtk_window_get_titlebar(mainWindow)));
		g_assert(gtk_widget_get_visible(gtk_window_get_titlebar(mainWindow)));
		wantIntegrated = TRUE;
		applyTitlebar();
		g_assert(!gtk_widget_get_visible(gtk_window_get_titlebar(mainWindow)));
	}
	gtk_window_destroy(GTK_WINDOW(window));
	g_application_quit(G_APPLICATION(app));
}

int main(int argc, char **argv) {
	StartupTestConfig cfg = {
		.integrated = argc > 1,
		.missedHook = argc > 1 && g_strcmp0(argv[1], "missed-hook") == 0,
		.background = argc > 1 && g_strcmp0(argv[1], "background") == 0,
	};
	gulong windowAddedHook = installWindowChrome(cfg.integrated);
	if (cfg.missedHook) {
		g_signal_remove_emission_hook(g_signal_lookup("window-added", GTK_TYPE_APPLICATION), windowAddedHook);
	}
	if (!gtk_init_check()) return 77;
	GtkApplication *app = gtk_application_new("jp.nonbili.meron.test", G_APPLICATION_NON_UNIQUE);
	g_signal_connect(app, "activate", G_CALLBACK(onActivate), &cfg);
	int status = g_application_run(G_APPLICATION(app), 0, NULL);
	g_object_unref(app);
	return status;
}
