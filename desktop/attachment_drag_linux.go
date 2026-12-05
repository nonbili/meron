//go:build linux && !bindings && !server

package meron

/*
#cgo pkg-config: gtk4
#include <gtk/gtk.h>
#include <stdlib.h>

static void finishAttachmentDrag(GdkDrag *drag, gboolean success) {
	g_signal_handlers_disconnect_by_data(drag, drag);
	gdk_drag_drop_done(drag, success);
	g_object_unref(drag);
}

static void attachmentDragFinished(GdkDrag *drag, gpointer unused) {
	finishAttachmentDrag(drag, TRUE);
}

static void attachmentDragCancelled(GdkDrag *drag, GdkDragCancelReason reason, gpointer unused) {
	finishAttachmentDrag(drag, FALSE);
}

static gboolean startAttachmentDrag(const char *path) {
	GtkWidget *source = NULL;
	GList *windows = gtk_window_list_toplevels();
	for (GList *entry = windows; entry; entry = entry->next) {
		if (gtk_window_is_active(GTK_WINDOW(entry->data))) {
			source = GTK_WIDGET(entry->data);
			break;
		}
	}
	g_list_free(windows);
	if (!source || !gtk_widget_get_realized(source)) return FALSE;

	GtkNative *native = gtk_widget_get_native(source);
	GdkSurface *surface = native ? gtk_native_get_surface(native) : NULL;
	GdkDisplay *display = gtk_widget_get_display(source);
	GdkSeat *seat = display ? gdk_display_get_default_seat(display) : NULL;
	GdkDevice *pointer = seat ? gdk_seat_get_pointer(seat) : NULL;
	if (!surface || !pointer) return FALSE;
	GdkModifierType state = 0;
	if (!gdk_surface_get_device_position(surface, pointer, NULL, NULL, &state)) return FALSE;
	if (!(state & GDK_BUTTON1_MASK)) return FALSE;

	GFile *file = g_file_new_for_path(path);
	GdkFileList *files = gdk_file_list_new_from_array(&file, 1);
	GdkContentProvider *content = gdk_content_provider_new_typed(GDK_TYPE_FILE_LIST, files);
	g_boxed_free(GDK_TYPE_FILE_LIST, files);
	g_object_unref(file);
	if (!content) return FALSE;

	GdkDrag *drag = gdk_drag_begin(surface, pointer, content, GDK_ACTION_COPY, 0, 0);
	g_object_unref(content);
	if (!drag) return FALSE;

	GtkWidget *icon = gtk_drag_icon_get_for_drag(drag);
	GtkWidget *image = gtk_image_new_from_icon_name("text-x-generic");
	gtk_image_set_icon_size(GTK_IMAGE(image), GTK_ICON_SIZE_LARGE);
	gtk_drag_icon_set_child(GTK_DRAG_ICON(icon), image);

	g_signal_connect(drag, "dnd-finished", G_CALLBACK(attachmentDragFinished), drag);
	g_signal_connect(drag, "cancel", G_CALLBACK(attachmentDragCancelled), drag);
	return TRUE;
}
*/
import "C"

import (
	"unsafe"

	"github.com/wailsapp/wails/v3/pkg/application"
)

func startNativeAttachmentDrag(path string) (bool, error) {
	name := C.CString(path)
	defer C.free(unsafe.Pointer(name))
	var started bool
	application.InvokeSync(func() { started = C.startAttachmentDrag(name) != 0 })
	return started, nil
}
