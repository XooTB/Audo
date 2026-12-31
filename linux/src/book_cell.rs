//! One book in the grid: its cover, how far you are, title and author.

use crate::covers;
use adw::subclass::prelude::*;
use audo_core::Entry;
use gtk::prelude::*;
use gtk::{gdk, glib, pango};
use std::cell::RefCell;

mod imp {
    use super::*;

    #[derive(Default)]
    pub struct BookCell {
        pub picture: gtk::Picture,
        /// The title in big type, where there is no cover.
        pub stand_in: gtk::Label,
        pub progress: gtk::ProgressBar,
        pub title: gtk::Label,
        pub author: gtk::Label,
        pub entry: RefCell<Option<Entry>>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for BookCell {
        const NAME: &'static str = "AudoBookCell";
        type Type = super::BookCell;
        type ParentType = gtk::Box;
    }

    impl ObjectImpl for BookCell {
        fn constructed(&self) {
            self.parent_constructed();
            let cell = self.obj();
            cell.set_orientation(gtk::Orientation::Vertical);
            cell.set_valign(gtk::Align::Start);
            cell.set_width_request(156);
            self.stand_in.add_css_class("stand-in");
            self.stand_in.set_halign(gtk::Align::Start);
            self.stand_in.set_valign(gtk::Align::Start);
            self.stand_in.set_lines(5);
            self.progress.add_css_class("line");
            self.progress.set_valign(gtk::Align::End);
            self.title.add_css_class("cell-title");
            self.title.set_lines(2);
            self.author.add_css_class("dim");
            for label in [&self.stand_in, &self.title, &self.author] {
                label.set_xalign(0.0);
                label.set_ellipsize(pango::EllipsizeMode::End);
            }
            for label in [&self.stand_in, &self.title] {
                label.set_wrap(true);
                label.set_wrap_mode(pango::WrapMode::WordChar);
            }
            let art = gtk::Overlay::builder().child(&self.picture).css_classes(["art"]).build();
            art.add_overlay(&self.stand_in);
            art.add_overlay(&self.progress);
            cell.append(&art);
            cell.append(&self.title);
            cell.append(&self.author);
        }
    }

    impl WidgetImpl for BookCell {}
    impl BoxImpl for BookCell {}
}

glib::wrapper! {
    pub struct BookCell(ObjectSubclass<imp::BookCell>)
        @extends gtk::Box, gtk::Widget,
        @implements gtk::Accessible, gtk::Buildable, gtk::ConstraintTarget, gtk::Orientable;
}

impl BookCell {
    pub fn new() -> Self {
        glib::Object::new()
    }

    pub fn entry(&self) -> Option<Entry> {
        self.imp().entry.borrow().clone()
    }

    pub fn show(&self, entry: Entry) {
        let imp = self.imp();
        imp.title.set_label(&entry.title);
        imp.stand_in.set_label(&entry.title);
        imp.author.set_label(entry.author.as_deref().unwrap_or(""));
        imp.progress.set_visible(entry.progress.is_some() && !entry.finished);
        imp.progress.set_fraction(entry.progress.unwrap_or(0.0));
        let id = entry.audio_id.clone();
        imp.entry.replace(Some(entry));
        match covers::known(&id) {
            Some(small) => self.show_cover(small.map(|s| s.0)),
            None => {
                self.show_cover(None);
                let cell = self.downgrade();
                glib::spawn_future_local(async move {
                    // Scrolled past in the meantime? Then nobody needs it.
                    glib::timeout_future(std::time::Duration::from_millis(30)).await;
                    let wanted = |cell: &Self| cell.imp().entry.borrow().as_ref().is_some_and(|e| e.audio_id == id);
                    if !cell.upgrade().is_some_and(|c| wanted(&c)) {
                        return;
                    }
                    let small = covers::small(id.clone()).await;
                    if let Some(cell) = cell.upgrade().filter(wanted) {
                        cell.show_cover(small.map(|s| s.0));
                    }
                });
            }
        }
    }

    pub fn clear(&self) {
        self.imp().entry.replace(None);
    }

    fn show_cover(&self, cover: Option<gdk::Texture>) {
        let imp = self.imp();
        imp.stand_in.set_visible(cover.is_none());
        let paintable = cover.map_or_else(|| gdk::Paintable::new_empty(360, 360), |c| c.upcast());
        imp.picture.set_paintable(Some(&paintable));
    }
}
