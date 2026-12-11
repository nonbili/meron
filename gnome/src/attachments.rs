//! Files going out with a message: picked in a file dialog or dropped on the
//! message, shown as chips to take out again, and handed to the core's
//! `send` by path, so the core reads them itself as it sends.

use adw::prelude::*;
use gtk::{gdk, gio, glib};
use serde_json::{Value, json};
use std::cell::{Cell, RefCell};
use std::rc::{Rc, Weak};

/// What a message can carry, as in Meron's other apps: past these, the app
/// stalls on the file and no mail server takes it.
pub const MAX_FILE_BYTES: u64 = 100 * 1024 * 1024;
pub const MAX_TOTAL_BYTES: u64 = 150 * 1024 * 1024;

/// The tallest the chips get before they scroll, so many files never push
/// the message's own controls off the screen.
const STRIP_MAX_HEIGHT: i32 = 96;

/// How long a file may take to look at before it counts as unreadable, so
/// one on a mount that stopped answering never holds the message up.
const LOOK_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(10);

const ATTRIBUTES: &str =
    "standard::type,standard::size,standard::content-type,standard::display-name,access::can-read";

/// One file attached.
#[derive(Clone, Debug, PartialEq)]
pub struct Attached {
    /// Where the core reads it, as text: the core takes paths as JSON
    /// strings, so a file whose path isn't UTF-8 isn't attached.
    pub path: String,
    pub name: String,
    pub mime: String,
    pub size: u64,
}

impl Attached {
    /// What the core's `send` takes for it.
    pub fn param(&self) -> Value {
        json!({ "filename": self.name, "mime": self.mime, "path": self.path })
    }
}

/// Which of `sizes` still fit a message already carrying `attached` bytes,
/// taken in order: each must fit by itself and with those before it.
pub fn within_limits(sizes: &[u64], attached: u64) -> Vec<bool> {
    let mut total = attached;
    sizes
        .iter()
        .map(|&size| {
            let fits = size <= MAX_FILE_BYTES && total + size <= MAX_TOTAL_BYTES;
            if fits {
                total += size;
            }
            fits
        })
        .collect()
}

/// A file as it is on disk now, if it can be attached: a regular file that
/// can be read, at a local path the core can be given.
async fn look_at(file: &gio::File) -> Option<Attached> {
    // Checked before anything is read: a location with no local path (a
    // remote one) never is.
    let path = file.path()?.to_str()?.to_string();
    // Given up on, the query is dropped, which cancels it.
    let query = file.query_info_future(
        ATTRIBUTES,
        gio::FileQueryInfoFlags::NONE,
        glib::Priority::DEFAULT,
    );
    let info = glib::future_with_timeout(LOOK_TIMEOUT, query)
        .await
        .ok()?
        .ok()?;
    let readable = !info.has_attribute("access::can-read") || info.boolean("access::can-read");
    if info.file_type() != gio::FileType::Regular || !readable {
        return None;
    }
    let mime = info
        .content_type()
        .and_then(|kind| gio::content_type_get_mime_type(&kind))
        .map(|mime| mime.to_string())
        .unwrap_or_else(|| "application/octet-stream".to_string());
    Some(Attached {
        name: info.display_name().to_string(),
        path,
        mime,
        size: info.size().max(0) as u64,
    })
}

struct Inner {
    files: RefCell<Vec<Attached>>,
    strip: adw::WrapBox,
    view: gtk::ScrolledWindow,
    /// Told whenever files come or go.
    changed: RefCell<Option<Box<dyn Fn()>>>,
    /// While the message is sending, its files can't change.
    locked: Cell<bool>,
    /// Files being looked at before they are attached.
    pending: Cell<usize>,
}

/// A message's attachments and the chips that show them, wrapping onto more
/// lines as needed. Hidden while there are none.
#[derive(Clone)]
pub struct Attachments(Rc<Inner>);

/// Attachments held by what they own themselves (their chips, their change
/// callback), so neither keeps the other alive.
#[derive(Clone)]
pub struct WeakAttachments(Weak<Inner>);

impl WeakAttachments {
    pub fn upgrade(&self) -> Option<Attachments> {
        self.0.upgrade().map(Attachments)
    }
}

impl Attachments {
    pub fn new(files: Vec<Attached>) -> Attachments {
        let strip = adw::WrapBox::new();
        strip.set_child_spacing(6);
        strip.set_line_spacing(6);
        let view = gtk::ScrolledWindow::builder()
            .hscrollbar_policy(gtk::PolicyType::Never)
            .propagate_natural_height(true)
            .max_content_height(STRIP_MAX_HEIGHT)
            .child(&strip)
            .visible(false)
            .build();
        view.add_css_class("attaching");
        let this = Attachments(Rc::new(Inner {
            files: RefCell::new(files),
            strip,
            view,
            changed: RefCell::default(),
            locked: Cell::new(false),
            pending: Cell::new(0),
        }));
        this.redraw();
        this
    }

    /// The chips, to place in the message.
    pub fn widget(&self) -> &gtk::ScrolledWindow {
        &self.0.view
    }

    pub fn downgrade(&self) -> WeakAttachments {
        WeakAttachments(Rc::downgrade(&self.0))
    }

    pub fn files(&self) -> Vec<Attached> {
        self.0.files.borrow().clone()
    }

    pub fn is_empty(&self) -> bool {
        self.0.files.borrow().is_empty()
    }

    /// Files are still being looked at: the message mustn't go out or move
    /// without them.
    pub fn is_pending(&self) -> bool {
        self.0.pending.get() > 0
    }

    /// Tell the user why the message waits, if it does.
    pub fn wait_for_pending(&self, toasts: &adw::ToastOverlay) -> bool {
        if self.is_pending() {
            toasts.add_toast(adw::Toast::new("Still adding files"));
        }
        self.is_pending()
    }

    /// Run `then` as files come or go. It mustn't hold these attachments
    /// strongly (see `downgrade`).
    pub fn connect_changed(&self, then: impl Fn() + 'static) {
        self.0.changed.replace(Some(Box::new(then)));
    }

    /// Keep the files as they are while the message sends.
    pub fn set_locked(&self, locked: bool) {
        self.0.locked.set(locked);
        self.0.view.set_sensitive(!locked);
    }

    /// Take everything out, as the message is sent or moved elsewhere.
    pub fn clear(&self) {
        self.0.files.borrow_mut().clear();
        self.redraw();
    }

    /// The files as they are on disk now, with sizes read again: one changed
    /// since it was attached must still fit, and one gone can't be sent.
    pub async fn checked(&self) -> Result<Vec<Attached>, String> {
        let mut now = Vec::new();
        for file in self.files() {
            let Some(current) = look_at(&gio::File::for_path(&file.path)).await else {
                return Err(format!("{} can't be read anymore", file.name));
            };
            now.push(Attached {
                name: file.name,
                ..current
            });
        }
        let sizes: Vec<u64> = now.iter().map(|file| file.size).collect();
        if let Some(at) = within_limits(&sizes, 0).iter().position(|fits| !fits) {
            return Err(format!(
                "{} has grown past the limit: files up to 100 MB each, 150 MB in all",
                now[at].name
            ));
        }
        Ok(now)
    }

    /// Let the user pick files to attach.
    pub fn pick(&self, parent: &impl IsA<gtk::Window>, toasts: &adw::ToastOverlay) {
        if self.0.locked.get() {
            return;
        }
        let dialog = gtk::FileDialog::builder()
            .title("Attach Files")
            .accept_label("Attach")
            .modal(true)
            .build();
        let (this, toasts) = (self.downgrade(), toasts.clone());
        dialog.open_multiple(Some(parent), None::<&gio::Cancellable>, move |chosen| {
            // Nothing chosen: the dialog was canceled.
            let (Ok(chosen), Some(this)) = (chosen, this.upgrade()) else {
                return;
            };
            let files: Vec<gio::File> = (0..chosen.n_items())
                .filter_map(|at| chosen.item(at).and_downcast::<gio::File>())
                .collect();
            this.add(files, toasts);
        });
    }

    /// Take files dropped on `target` as attachments.
    pub fn accept_drops(&self, target: &impl IsA<gtk::Widget>, toasts: &adw::ToastOverlay) {
        let drop = gtk::DropTarget::new(gdk::FileList::static_type(), gdk::DragAction::COPY);
        let (this, toasts) = (self.downgrade(), toasts.clone());
        drop.connect_drop(move |_, value, _, _| {
            let (Ok(list), Some(this)) = (value.get::<gdk::FileList>(), this.upgrade()) else {
                return false;
            };
            if this.0.locked.get() {
                return false;
            }
            this.add(list.files(), toasts.clone());
            true
        });
        target.add_controller(drop);
    }

    /// Attach `files`, leaving out what isn't a readable local file or would
    /// make the message too large, and say so. The files are looked at away
    /// from drawing, so a slow disk doesn't hold up the window.
    fn add(&self, files: Vec<gio::File>, toasts: adw::ToastOverlay) {
        // Chosen in a dialog that was open as sending began.
        if self.0.locked.get() {
            toasts.add_toast(adw::Toast::new(
                "Files can't be added while the message sends",
            ));
            return;
        }
        self.0.pending.set(self.0.pending.get() + 1);
        self.notify();
        let this = self.downgrade();
        glib::spawn_future_local(async move {
            let mut found = Vec::new();
            let mut left_out = 0;
            for file in &files {
                match look_at(file).await {
                    Some(attached) => found.push(attached),
                    None => left_out += 1,
                }
            }
            // The message closed meanwhile. It can't have begun sending:
            // that waits for files being looked at.
            let Some(this) = this.upgrade() else { return };
            this.0.pending.set(this.0.pending.get() - 1);
            {
                let mut files = this.0.files.borrow_mut();
                // A file already attached isn't attached twice.
                found.retain(|new| !files.iter().any(|old| old.path == new.path));
                let attached = files.iter().map(|file| file.size).sum();
                let sizes: Vec<u64> = found.iter().map(|file| file.size).collect();
                for (file, fits) in found.into_iter().zip(within_limits(&sizes, attached)) {
                    if fits {
                        files.push(file);
                    } else {
                        left_out += 1;
                    }
                }
            }
            if left_out > 0 {
                // The limits as Meron's other apps state them.
                toasts.add_toast(adw::Toast::new(&format!(
                    "{} not attached: only readable files on this computer, up to 100 MB each and 150 MB in all",
                    if left_out == 1 {
                        "1 file was".to_string()
                    } else {
                        format!("{left_out} files were")
                    },
                )));
            }
            this.redraw();
        });
    }

    fn redraw(&self) {
        let strip = &self.0.strip;
        while let Some(chip) = strip.first_child() {
            strip.remove(&chip);
        }
        for (at, file) in self.0.files.borrow().iter().enumerate() {
            let icon = gio::content_type_from_mime_type(&file.mime)
                .map(|kind| gio::content_type_get_symbolic_icon(&kind))
                .unwrap_or_else(|| gio::ThemedIcon::new("text-x-generic-symbolic").upcast());
            let chip = gtk::Box::new(gtk::Orientation::Horizontal, 6);
            chip.add_css_class("attachment-chip");
            chip.append(&gtk::Image::from_gicon(&icon));
            let name = gtk::Label::builder()
                .label(&file.name)
                .ellipsize(gtk::pango::EllipsizeMode::Middle)
                .max_width_chars(24)
                .build();
            chip.append(&name);
            let size = gtk::Label::new(Some(&glib::format_size(file.size)));
            size.add_css_class("dim-label");
            size.add_css_class("caption");
            chip.append(&size);
            let remove = gtk::Button::from_icon_name("window-close-symbolic");
            remove.set_tooltip_text(Some(&format!("Remove {}", file.name)));
            remove.add_css_class("flat");
            remove.add_css_class("circular");
            // The chip belongs to the attachments: it holds them weakly.
            let this = self.downgrade();
            remove.connect_clicked(move |_| {
                let Some(this) = this.upgrade() else { return };
                if this.0.locked.get() {
                    return;
                }
                this.0.files.borrow_mut().remove(at);
                this.redraw();
            });
            chip.append(&remove);
            chip.set_tooltip_text(Some(&file.path));
            strip.append(&chip);
        }
        self.0.view.set_visible(!self.0.files.borrow().is_empty());
        self.notify();
    }

    fn notify(&self) {
        if let Some(changed) = &*self.0.changed.borrow() {
            changed();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const MB: u64 = 1024 * 1024;

    #[test]
    fn takes_files_while_they_fit() {
        assert_eq!(within_limits(&[MB, 2 * MB], 0), [true, true]);
        // Too large by itself, yet the next one still fits.
        assert_eq!(within_limits(&[101 * MB, MB], 0), [false, true]);
        // The message already carries 100 MB: 50 more fit, then no more.
        assert_eq!(
            within_limits(&[50 * MB, MB, 0], 100 * MB),
            [true, false, true]
        );
        assert!(within_limits(&[], 0).is_empty());
    }

    #[test]
    fn hands_the_core_a_path() {
        let file = Attached {
            path: "/home/me/plan.pdf".into(),
            name: "plan.pdf".into(),
            mime: "application/pdf".into(),
            size: 10,
        };
        assert_eq!(
            file.param(),
            json!({ "filename": "plan.pdf", "mime": "application/pdf", "path": "/home/me/plan.pdf" })
        );
    }
}
