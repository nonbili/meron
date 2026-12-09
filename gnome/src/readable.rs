//! A readable column kept on the left, as in Meron. It works like a clamp
//! (content no wider than reads well, as wide as the pane below that), but
//! libadwaita's clamp always centers what it holds, and a conversation that
//! starts in the middle of a wide pane reads oddly next to the list.

use gtk::glib;
use gtk::prelude::*;
use gtk::subclass::prelude::*;

mod imp {
    use super::*;
    use std::cell::Cell;

    #[derive(Default)]
    pub struct Readable {
        pub maximum: Cell<i32>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for Readable {
        const NAME: &'static str = "MeronReadable";
        type Type = super::Readable;
        type ParentType = gtk::Widget;
    }

    impl ObjectImpl for Readable {
        fn dispose(&self) {
            while let Some(child) = self.obj().first_child() {
                child.unparent();
            }
        }
    }

    impl WidgetImpl for Readable {
        fn request_mode(&self) -> gtk::SizeRequestMode {
            gtk::SizeRequestMode::HeightForWidth
        }

        fn measure(&self, orientation: gtk::Orientation, for_size: i32) -> (i32, i32, i32, i32) {
            let Some(child) = self.obj().first_child() else {
                return (0, 0, -1, -1);
            };
            let maximum = self.maximum.get();
            match orientation {
                gtk::Orientation::Horizontal => {
                    let (min, nat, _, _) = child.measure(orientation, for_size);
                    (min, nat.min(maximum).max(min), -1, -1)
                }
                _ => {
                    let width = if for_size < 0 {
                        for_size
                    } else {
                        self.child_width(&child, for_size)
                    };
                    child.measure(orientation, width)
                }
            }
        }

        fn size_allocate(&self, width: i32, height: i32, baseline: i32) {
            if let Some(child) = self.obj().first_child() {
                child.allocate(self.child_width(&child, width), height, baseline, None);
            }
        }
    }

    impl Readable {
        /// As wide as the space allows, up to the maximum, starting on the left.
        fn child_width(&self, child: &gtk::Widget, width: i32) -> i32 {
            let (min, _, _, _) = child.measure(gtk::Orientation::Horizontal, -1);
            width.min(self.maximum.get()).max(min)
        }
    }
}

glib::wrapper! {
    pub struct Readable(ObjectSubclass<imp::Readable>)
        @extends gtk::Widget,
        @implements gtk::Accessible, gtk::Buildable, gtk::ConstraintTarget;
}

impl Readable {
    pub fn new(child: &impl IsA<gtk::Widget>, maximum: i32) -> Self {
        let this: Self = glib::Object::new();
        this.imp().maximum.set(maximum);
        child.set_parent(&this);
        this
    }
}
