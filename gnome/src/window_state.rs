//! The main window's size, carried from one launch to the next as the desktop
//! app does. Only the unmaximised size and whether the window was maximised
//! are kept: GTK 4 leaves the position to the compositor.

use adw::prelude::*;
use gtk::glib;
use serde_json::{Value, json};
use std::cell::{Cell, RefCell};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::time::Duration;

pub const DEFAULT_WIDTH: i32 = 1240;
pub const DEFAULT_HEIGHT: i32 = 800;
/// The smallest the window may be made, and so the smallest size taken back.
pub const MIN_WIDTH: i32 = 360;
pub const MIN_HEIGHT: i32 = 294;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct WindowState {
    pub width: i32,
    pub height: i32,
    pub maximised: bool,
}

impl Default for WindowState {
    fn default() -> Self {
        WindowState {
            width: DEFAULT_WIDTH,
            height: DEFAULT_HEIGHT,
            maximised: false,
        }
    }
}

impl WindowState {
    /// The saved state, or the default on first launch or when the file is
    /// unusable. A size below the minimum is dropped for the default.
    pub fn load(path: &Path) -> WindowState {
        std::fs::read_to_string(path)
            .ok()
            .and_then(|text| serde_json::from_str::<Value>(&text).ok())
            .map(|saved| WindowState::from_json(&saved))
            .unwrap_or_default()
    }

    fn from_json(saved: &Value) -> WindowState {
        let mut state = WindowState {
            maximised: saved["maximised"].as_bool().unwrap_or(false),
            ..WindowState::default()
        };
        let dimension = |key: &str| saved[key].as_i64().and_then(|n| i32::try_from(n).ok());
        if let (Some(width), Some(height)) = (dimension("width"), dimension("height"))
            && width >= MIN_WIDTH
            && height >= MIN_HEIGHT
        {
            (state.width, state.height) = (width, height);
        }
        state
    }

    /// Writes the state through a temporary file, so a crash midway leaves
    /// the previous one rather than half of this.
    pub fn save(&self, path: &Path) -> std::io::Result<()> {
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir)?;
        }
        let data = json!({
            "width": self.width,
            "height": self.height,
            "maximised": self.maximised,
        });
        // Named for this process, so a debug and a release build on the same
        // profile never write into one temporary file.
        let tmp = path.with_extension(format!("json.{}.tmp", std::process::id()));
        std::fs::write(&tmp, data.to_string())?;
        std::fs::rename(&tmp, path)
    }
}

/// How long a resize-driven save waits for the window to stop changing, so
/// dragging an edge does not write the file every frame.
const SAVE_DELAY: Duration = Duration::from_millis(500);

// The same numbers on Linux, the BSDs and macOS.
const SIGINT: i32 = 2;
const SIGTERM: i32 = 15;

/// Keeps `path` up to date with the window's size, starting from `loaded`
/// (what the window was built with). Saves once a resize settles, so a crash
/// or a kill keeps the last size, and again when the window closes. SIGINT
/// (Ctrl+C in a terminal) and SIGTERM (logging out) save and end the app
/// the orderly way, instead of on the spot.
pub fn track(window: &adw::ApplicationWindow, loaded: WindowState, path: PathBuf) {
    let saved = Rc::new(Cell::new(loaded));
    let pending: Rc<RefCell<Option<glib::SourceId>>> = Rc::default();
    let flush = {
        let (window, saved, pending) = (window.downgrade(), saved.clone(), pending.clone());
        Rc::new(move || {
            if let Some(source) = pending.take() {
                source.remove();
            }
            let Some(window) = window.upgrade() else {
                return;
            };
            let state = current(&window);
            if state == saved.get() {
                return;
            }
            match state.save(&path) {
                Ok(()) => saved.set(state),
                Err(err) => eprintln!("meron-gnome: cannot save the window size: {err}"),
            }
        })
    };
    for property in ["default-width", "default-height", "maximized"] {
        let (flush, pending) = (flush.clone(), pending.clone());
        window.connect_notify_local(Some(property), move |_, _| {
            if let Some(source) = pending.take() {
                source.remove();
            }
            let (flush, slot) = (flush.clone(), pending.clone());
            let source = glib::timeout_add_local_once(SAVE_DELAY, move || {
                // Fired, so there is nothing left to remove.
                slot.take();
                flush();
            });
            pending.replace(Some(source));
        });
    }
    let on_close = flush.clone();
    window.connect_close_request(move |_| {
        on_close();
        glib::Propagation::Proceed
    });
    for signal in [SIGINT, SIGTERM] {
        let (window, flush) = (window.downgrade(), flush.clone());
        glib_unix::unix_signal_add_local(signal, move || {
            // Destroyed rather than closed: with a dialog open, closing only
            // dismisses the dialog. Going, the window takes the core with it,
            // and the app ends with its last window.
            flush();
            if let Some(window) = window.upgrade() {
                window.destroy();
            }
            glib::ControlFlow::Continue
        });
    }
}

/// The window's size to come back to. GTK keeps the default size at the
/// unmaximised one while the window is maximised.
fn current(window: &adw::ApplicationWindow) -> WindowState {
    let (width, height) = window.default_size();
    WindowState {
        width,
        height,
        maximised: window.is_maximized(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn saved_state_comes_back() {
        let dir = std::env::temp_dir().join(format!("meron-gnome-window-{}", std::process::id()));
        let path = dir.join("gnome-window.json");
        let state = WindowState {
            width: 900,
            height: 700,
            maximised: true,
        };
        state.save(&path).unwrap();
        assert_eq!(WindowState::load(&path), state);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn missing_or_broken_file_gives_default() {
        let path = std::env::temp_dir().join("meron-gnome-window-missing/none.json");
        assert_eq!(WindowState::load(&path), WindowState::default());
        assert_eq!(
            WindowState::from_json(&json!("not an object")),
            WindowState::default()
        );
    }

    #[test]
    fn too_small_or_odd_sizes_are_dropped() {
        for saved in [
            json!({"width": 100, "height": 700, "maximised": true}),
            json!({"width": 900, "height": 10, "maximised": true}),
            json!({"width": "900", "height": 700, "maximised": true}),
            json!({"width": 1u64 << 40, "height": 700, "maximised": true}),
        ] {
            assert_eq!(
                WindowState::from_json(&saved),
                WindowState {
                    maximised: true,
                    ..WindowState::default()
                },
                "{saved}"
            );
        }
    }
}
