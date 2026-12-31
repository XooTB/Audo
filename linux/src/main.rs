mod account;
mod account_page;
mod book_cell;
#[cfg(test)]
#[path = "../../core/tests/common/cloud.rs"]
mod cloud;
#[cfg(test)]
#[path = "../../core/tests/common/mod.rs"]
mod common;
mod covers;
mod dialogs;
mod library_page;
mod mpris;
mod mpv;
mod playback;
mod player_page;
mod stats_page;
#[cfg(test)]
mod tests;
mod text;
mod theme;
#[cfg(test)]
mod ui_test;

use adw::prelude::*;
use audo_core::{Bookmark, Entry, Library, Result};
use gtk::{gdk, gio, glib};
use library_page::LibraryPage;
use playback::Playback;
use player_page::{PlayerPage, menu_item};
use std::cell::{Cell, OnceCell, RefCell};
use std::collections::HashSet;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering::Relaxed};
use std::time::{Duration, Instant};

const APP_ID: &str = "dev.audo.Audo";

pub struct App {
    pub window: adw::ApplicationWindow,
    pub library: LibraryPage,
    pub player: PlayerPage,
    pub lib: Library,
    pub playback: RefCell<Playback>,
    pub entries: RefCell<Vec<Entry>>,
    pub unreadable: RefCell<Vec<(PathBuf, String)>>,
    /// Pairs of shelf and book.
    shelved: RefCell<HashSet<(String, String)>>,
    nav: adw::NavigationView,
    toasts: adw::ToastOverlay,
    pub cloud: account::Cloud,
    scanning: Cell<bool>,
    /// The folders were changed during the scan.
    scan_again: Cell<bool>,
    scanned: Cell<Option<Instant>>,
    /// Keeps the computer from going to sleep in the middle of a sentence.
    awake: Cell<Option<u32>>,
    /// The second and state last drawn, to not draw them again.
    drawn: Cell<(u64, bool)>,
}

thread_local! {
    static APP: OnceCell<Rc<App>> = const { OnceCell::new() };
}

/// The one window. Only for the UI thread, and only once it is built.
pub fn app() -> Rc<App> {
    APP.with(|app| app.get().expect("the window exists").clone())
}

fn main() -> glib::ExitCode {
    application().run()
}

fn application() -> adw::Application {
    let gtk = adw::Application::builder().application_id(APP_ID).build();
    gtk.connect_activate(|gtk| {
        if let Some(app) = APP.with(|app| app.get().cloned()) {
            app.cloud.leaving.set(false);
            return app.window.present();
        }
        match App::new(gtk) {
            Ok(app) => {
                APP.with(|a| a.set(app.clone()).ok());
                app.start(gtk);
            }
            Err(e) => {
                let why = format!("{e}\n\nIt is in {}", covers::db_path().display());
                let page =
                    adw::StatusPage::builder().title("Your library can't be opened").description(glib::markup_escape_text(&why));
                let view = adw::ToolbarView::builder().content(&page.build()).build();
                view.add_top_bar(&adw::HeaderBar::new());
                adw::ApplicationWindow::builder().application(gtk).default_width(560).content(&view).build().present();
            }
        }
    });
    gtk.connect_shutdown(|_| {
        if let Some(app) = APP.with(|app| app.get().cloned()) {
            let _ = app.playback.borrow_mut().pause(&app.lib); // keeps your place
            std::mem::forget(app); // the process ends here, and taking the window apart would call into it
        }
    });
    gtk
}

impl App {
    fn new(gtk: &adw::Application) -> Result<Rc<Self>> {
        let db = covers::db_path();
        std::fs::create_dir_all(db.parent().unwrap())?;
        let lib = Library::open(&db)?;
        // For running it where nobody should hear it.
        let ao = std::env::var("AUDO_AO").ok();
        let mut playback = Playback::new(ao.as_deref(), &[])?;
        playback.set_volume(lib.setting("volume").and_then(|v| v.parse().ok()).unwrap_or(100.0));

        theme::start();
        let (library, player) = (LibraryPage::new(), PlayerPage::new());
        let nav = adw::NavigationView::new();
        nav.add(&library.page);
        nav.add(&player.page);
        let toasts = adw::ToastOverlay::new();
        toasts.set_child(Some(&nav));
        let size =
            lib.setting("window").and_then(|s| s.split_once('x').and_then(|(w, h)| Some((w.parse().ok()?, h.parse().ok()?))));
        let (width, height) = size.unwrap_or((1120, 760));
        let window = adw::ApplicationWindow::builder().application(gtk).title("Audo").content(&toasts);
        let window = window.default_width(width).default_height(height).width_request(360).height_request(300).build();
        Ok(Rc::new(App {
            window,
            library,
            player,
            lib,
            playback: RefCell::new(playback),
            entries: RefCell::default(),
            unreadable: RefCell::default(),
            shelved: RefCell::default(),
            nav,
            toasts,
            cloud: account::Cloud::default(),
            scanning: Cell::new(false),
            scan_again: Cell::new(false),
            scanned: Cell::new(None),
            awake: Cell::new(None),
            drawn: Cell::new((0, false)),
        }))
    }

    fn start(self: &Rc<Self>, gtk: &adw::Application) {
        self.actions(gtk);
        self.keys();
        let narrow = adw::Breakpoint::new(adw::BreakpointCondition::parse("max-width: 760sp").unwrap());
        narrow.add_setter(&self.library.top, "orientation", Some(&gtk::Orientation::Vertical.to_value()));
        let bar = &self.library.bar;
        for hidden in [bar.progress.upcast_ref::<gtk::Widget>(), bar.skips[0].upcast_ref(), bar.skips[1].upcast_ref()] {
            narrow.add_setter(hidden, "visible", Some(&false.to_value()));
        }
        narrow.add_setter(&bar.volume.all, "visible", Some(&false.to_value()));
        narrow.add_setter(&self.player.layouts, "layout-name", Some(&"narrow".to_value()));
        let window = self.window.downgrade();
        narrow.connect_apply(move |_| window.upgrade().unwrap().add_css_class("narrow"));
        let window = self.window.downgrade();
        narrow.connect_unapply(move |_| window.upgrade().unwrap().remove_css_class("narrow"));
        self.window.add_breakpoint(narrow);

        // mpv calls from its own thread. Take what it says to this one, once at a time.
        static WAITING: AtomicBool = AtomicBool::new(false);
        self.playback.borrow_mut().on_event(|| {
            if !WAITING.swap(true, Relaxed) {
                glib::idle_add_full(glib::Priority::DEFAULT, || {
                    WAITING.store(false, Relaxed);
                    app().update();
                    glib::ControlFlow::Break
                });
            }
        });

        mpris::start();
        self.show_skips();
        self.show_volume();
        self.refresh();
        let last = self.entries.borrow().iter().filter(|e| !e.missing && !e.finished).max_by_key(|e| e.last_played).cloned();
        if let Some(entry) = last.filter(|e| e.last_played.is_some()) {
            self.open(&entry, false);
        }
        self.window.connect_close_request(|window| {
            let app = app();
            let size = format!("{}x{}", window.default_width(), window.default_height());
            let _ = app.lib.set_setting("window", Some(&size));
            let _ = app.lib.set_setting("volume", Some(&format!("{:.0}", app.playback.borrow().volume_to_keep())));
            if app.account().is_none() || app.cloud.leaving.replace(true) {
                return glib::Propagation::Proceed;
            }
            window.set_visible(false);
            glib::spawn_future_local(async move {
                app.send_the_rest().await;
                if app.cloud.leaving.get() {
                    app.window.close();
                }
            });
            glib::Propagation::Stop
        });
        // shortcut: new files show up when the window is looked at again, watch the folders if that annoys
        self.window.connect_is_active_notify(|window| {
            let app = app();
            if window.is_active() {
                app.sync();
            }
            if window.is_active() && app.scanned.get().is_none_or(|t| t.elapsed() > Duration::from_secs(10)) {
                app.rescan();
            }
        });
        self.window.present();
        self.library.focus_books();
        self.rescan();
        self.restore_account();
    }

    fn actions(&self, gtk: &adw::Application) {
        let add = |name: &str, run: fn(&Rc<App>)| {
            let action = gio::SimpleAction::new(name, None);
            action.connect_activate(move |_, _| run(&app()));
            gtk.add_action(&action);
        };
        add("play", |a| a.toggle());
        add("back", |a| a.with(|p, lib| p.skip(lib, -a.skips().0 * 1000)));
        add("forward", |a| a.with(|p, lib| p.skip(lib, a.skips().1 * 1000)));
        add("previous-chapter", |a| a.with(|p, lib| p.skip_chapter(lib, false)));
        add("next-chapter", |a| a.with(|p, lib| p.skip_chapter(lib, true)));
        add("slower", |a| a.with(|p, lib| p.set_speed(lib, p.speed() - 0.05)));
        add("faster", |a| a.with(|p, lib| p.set_speed(lib, p.speed() + 0.05)));
        add("quieter", |a| a.change_volume(-5.0));
        add("louder", |a| a.change_volume(5.0));
        add("mute", |a| {
            a.playback.borrow_mut().toggle_mute();
            a.show_volume();
        });
        add("bookmark", |a| a.add_bookmark());
        add("show-player", |a| a.show_player());
        add("search", |a| {
            a.nav.pop_to_tag("library");
            a.library.search.grab_focus();
        });
        add("add-folder", |_| dialogs::choose_folder());
        add("stats", |a| match stats_page::page() {
            Ok(page) => a.nav.push(&page),
            Err(e) => a.check(Err(e)),
        });
        add("new-shelf", |_| dialogs::new_shelf(None));
        add("preferences", |_| dialogs::preferences());
        add("shortcuts", |_| dialogs::shortcuts());
        add("about", |_| dialogs::about());
        add("questions", |_| dialogs::next_question());
        add("quit", |a| a.window.close());
        let about_book = |name: &str, run: fn(&App, &str)| {
            let action = gio::SimpleAction::new(name, Some(glib::VariantTy::STRING));
            action.connect_activate(move |_, book| run(&app(), book.and_then(|b| b.str()).unwrap_or("")));
            gtk.add_action(&action);
        };
        about_book("finished", |a, book| a.set_finished(book, true));
        about_book("not-finished", |a, book| a.set_finished(book, false));
        about_book("shelves", |_, book| dialogs::shelves(book));
        about_book("details", |_, book| dialogs::edit_details(book));
        about_book("separate", |a, book| {
            a.check(a.lib.separate(book));
            a.refresh();
        });
        gtk.set_accels_for_action("app.search", &["<Ctrl>f"]);
        gtk.set_accels_for_action("app.preferences", &["<Ctrl>comma"]);
        gtk.set_accels_for_action("app.shortcuts", &["<Ctrl>question"]);
        gtk.set_accels_for_action("app.quit", &["<Ctrl>q"]);
    }

    /// Single keys, which work wherever nothing else wants them, such as a text field.
    fn keys(&self) {
        let keys = gtk::EventControllerKey::new();
        keys.connect_key_pressed(|keys, key, _, modifiers| {
            if app().window.visible_dialog().is_some() {
                return glib::Propagation::Proceed;
            }
            if modifiers.intersects(gdk::ModifierType::CONTROL_MASK | gdk::ModifierType::ALT_MASK | gdk::ModifierType::SUPER_MASK)
            {
                return glib::Propagation::Proceed;
            }
            let in_player = app().nav.visible_page_tag().as_deref() == Some("player"); // elsewhere, arrows walk around
            let action = match key.to_lower() {
                gdk::Key::Up if in_player => "app.louder",
                gdk::Key::Down if in_player => "app.quieter",
                gdk::Key::plus | gdk::Key::equal | gdk::Key::KP_Add => "app.louder",
                gdk::Key::minus | gdk::Key::KP_Subtract => "app.quieter",
                gdk::Key::m => "app.mute",
                gdk::Key::space => "app.play",
                gdk::Key::Left => "app.back",
                gdk::Key::Right => "app.forward",
                gdk::Key::p => "app.previous-chapter",
                gdk::Key::n => "app.next-chapter",
                gdk::Key::bracketleft => "app.slower",
                gdk::Key::bracketright => "app.faster",
                gdk::Key::b => "app.bookmark",
                _ => return glib::Propagation::Proceed,
            };
            let _ = keys.widget().unwrap().activate_action(action, None);
            glib::Propagation::Stop
        });
        self.window.add_controller(keys);
    }

    pub fn toast(&self, text: &str) {
        self.show_toast(adw::Toast::builder().title(text).use_markup(false).build());
    }

    pub fn show_toast(&self, toast: adw::Toast) {
        self.toasts.add_toast(toast);
    }

    pub fn check(&self, result: Result<()>) {
        if let Err(e) = result {
            self.toast(&format!("That didn't work: {e}"));
        }
    }

    /// Does something with the player, and shows the outcome.
    pub fn with(&self, run: impl FnOnce(&mut Playback, &Library) -> Result<()>) {
        let before = self.playback.borrow().position();
        let result = run(&mut self.playback.borrow_mut(), &self.lib);
        self.check(result);
        self.tell_problem();
        let after = self.playback.borrow().position();
        if before != after {
            mpris::jumped(after);
        }
        self.drawn.set((u64::MAX, false));
        self.show_place();
        self.sync_soon();
    }

    fn tell_problem(&self) {
        let problem = self.playback.borrow_mut().problem();
        if let Some(e) = problem {
            self.toast(&format!("Your place can't be saved: {e}"));
        }
    }

    fn update(self: &Rc<Self>) {
        let result = self.playback.borrow_mut().update(&self.lib);
        match result {
            Ok(update) => {
                if let Some(e) = update.error {
                    self.toast(&format!("A file can't be played: {e}"));
                }
                if update.stopped {
                    self.refresh();
                    self.show_lists();
                }
            }
            Err(e) => self.check(Err(e)),
        }
        self.tell_problem();
        if self.playback.borrow().playing() {
            self.sync_while_playing();
        }
        self.show_place();
    }

    fn show_place(&self) {
        let playback = self.playback.borrow();
        let Some(book) = playback.book() else { return };
        let (position, playing) = (playback.position(), playback.playing());
        if self.drawn.replace((position / 1000, playing)) == (position / 1000, playing) {
            return;
        }
        self.player.show_place(&playback);
        let bar = &self.library.bar;
        let chapter = &book.chapters[book.chapter_at(position)].title;
        let left = (book.duration_ms - position) as f64 / playback.speed();
        bar.place.set_label(&format!("{chapter}, {} left", text::length(left as u64)));
        bar.progress.set_fraction(position as f64 / book.duration_ms.max(1) as f64);
        for button in [&bar.play, &self.player.play] {
            button.set_icon_name(if playing { "media-playback-pause-symbolic" } else { "media-playback-start-symbolic" });
            button.set_tooltip_text(Some(if playing { "Pause" } else { "Play" }));
        }
        drop(playback);
        if playing != self.awake.get().is_some() {
            let Some(gtk) = self.window.application() else { return }; // it was just closed
            match self.awake.take() {
                Some(0) => {} // this desktop has no such thing
                Some(cookie) => gtk.uninhibit(cookie),
                None => self.awake.set(Some(gtk.inhibit(
                    Some(&self.window),
                    gtk::ApplicationInhibitFlags::SUSPEND,
                    Some("Playing a book"),
                ))),
            }
        }
        mpris::changed();
    }

    pub fn skips(&self) -> (i64, i64) {
        let seconds = |key, or| self.lib.setting(key).and_then(|s| s.parse().ok()).unwrap_or(or);
        (seconds("skip_back", 15), seconds("skip_forward", 30))
    }

    pub fn show_skips(&self) {
        let (back_s, forward_s) = self.skips();
        for [back, forward] in [&self.player.skips, &self.library.bar.skips] {
            back.set_label(&format!("−{back_s}"));
            forward.set_label(&format!("+{forward_s}"));
            back.update_property(&[gtk::accessible::Property::Label(&format!("Back {back_s} seconds"))]);
            forward.update_property(&[gtk::accessible::Property::Label(&format!("Forward {forward_s} seconds"))]);
        }
    }

    /// From 0 to 100.
    pub fn set_volume(&self, to: f64) {
        self.playback.borrow_mut().set_volume(to);
        self.show_volume();
        self.player.volume.peek();
        self.library.bar.volume.peek();
    }

    pub fn change_volume(&self, by: f64) {
        let now = self.playback.borrow().volume();
        self.set_volume(now + by);
    }

    fn show_volume(&self) {
        let volume = self.playback.borrow().volume();
        self.player.volume.show(volume);
        self.library.bar.volume.show(volume);
        mpris::changed();
    }

    fn show_player(&self) {
        if self.nav.visible_page_tag().as_deref() != Some("player") {
            self.show_lists();
            self.nav.push(&self.player.page);
            self.player.play.grab_focus();
        }
    }

    /// Gets a book ready to play.
    pub fn open(self: &Rc<Self>, entry: &Entry, show: bool) {
        if entry.missing {
            return dialogs::not_here(&entry.title, entry.progress);
        }
        let open = self.playback.borrow().book().is_some_and(|b| b.audio_id == entry.audio_id);
        if !open {
            let book = match self.lib.book(&entry.audio_id) {
                Ok(book) => book,
                Err(e) => return self.check(Err(e)),
            };
            self.player.show_book(&book);
            self.library.bar.title.set_label(&book.title);
            self.library.bar.revealer.set_reveal_child(true);
            self.show_art(&book);
            self.with(|p, lib| p.open(lib, book));
            self.look_up(&entry.audio_id);
        }
        if show {
            self.show_player();
        }
    }

    pub fn lookup_allowed(&self) -> bool {
        self.lib.setting("lookup").as_deref() != Some("off")
    }

    pub fn allow_lookup(&self, yes: bool) {
        self.check(self.lib.set_setting("lookup", (!yes).then_some("off")));
    }

    fn look_up(self: &Rc<Self>, audio_id: &str) {
        if !self.lookup_allowed() {
            return;
        }
        let (app, id) = (self.clone(), audio_id.to_string());
        glib::spawn_future_local(async move {
            if covers::look_up(id.clone()).await {
                app.details_changed(&id);
            }
        });
    }

    pub fn set_details(self: &Rc<Self>, audio_id: &str, title: &str, author: &str) {
        self.check(self.lib.set_details(audio_id, title, author));
        self.details_changed(audio_id);
        self.look_up(audio_id);
    }

    /// Shows a book's new title, author or cover everywhere.
    fn details_changed(self: &Rc<Self>, audio_id: &str) {
        covers::forget();
        self.refresh();
        let open = self.playback.borrow().book().is_some_and(|b| b.audio_id == audio_id);
        if let (true, Ok(book)) = (open, self.lib.book(audio_id)) {
            self.playback.borrow_mut().show_as(&book);
            self.player.show_book(&book);
            self.library.bar.title.set_label(&book.title);
            self.show_lists();
            self.show_art(&book);
            mpris::changed();
        }
    }

    /// The small cover first, with its colour, and then the large one.
    fn show_art(self: &Rc<Self>, book: &audo_core::Book) {
        let (app, book) = (self.clone(), book.clone());
        glib::spawn_future_local(async move {
            let still = |app: &App| app.playback.borrow().book().is_some_and(|b| b.audio_id == book.audio_id);
            // Never leave the last book's cover up while this one loads.
            if covers::known(&book.audio_id).is_none() {
                app.library.bar.cover.set_paintable(None::<&gdk::Texture>);
                app.player.show_cover(None);
            }
            let small = covers::small(book.audio_id.clone()).await;
            if still(&app) {
                theme::set_field(small.as_ref().and_then(|s| s.1));
                let cover = small.map(|s| s.0);
                app.library.bar.cover.set_paintable(cover.as_ref());
                app.player.show_cover(cover.as_ref());
                if let Some(cover) = cover {
                    mpris::save_art(&book.audio_id, &cover);
                }
            }
            if let Some(large) = covers::large(book.clone()).await
                && still(&app)
            {
                app.player.show_cover(Some(&large));
            }
        });
    }

    /// Reads everything again that lists show.
    pub fn refresh(&self) {
        let read = || -> Result<_> {
            let shelves = self.lib.shelves()?;
            let mut shelved = HashSet::new();
            let entries = self.lib.entries()?;
            if !shelves.is_empty() {
                for e in &entries {
                    shelved.extend(self.lib.shelves_of(&e.audio_id)?.into_iter().map(|s| (s, e.audio_id.clone())));
                }
            }
            Ok((entries, shelves, shelved, self.lib.questions()?.len()))
        };
        match read() {
            Ok((entries, shelves, shelved, questions)) => {
                self.entries.replace(entries);
                self.shelved.replace(shelved);
                self.library.refresh(shelves, questions);
            }
            Err(e) => self.check(Err(e)),
        }
        self.sync_soon();
    }

    pub fn on_shelf(&self, audio_id: &str, shelf: &str) -> bool {
        self.shelved.borrow().contains(&(shelf.to_string(), audio_id.to_string()))
    }

    pub fn scanning(&self) -> bool {
        self.scanning.get()
    }

    pub fn rescan(self: &Rc<Self>) {
        if self.scanning.get() {
            return self.scan_again.set(true);
        }
        if self.lib.folders().is_ok_and(|f| f.is_empty()) {
            return;
        }
        self.scanning.set(true);
        self.refresh();
        let progress: Arc<[AtomicUsize; 2]> = Arc::default();
        let (app, shared) = (self.clone(), progress.clone());
        glib::timeout_add_local(Duration::from_millis(200), move || {
            app.library.progress(progress[0].load(Relaxed), progress[1].load(Relaxed));
            if app.scanning.get() { glib::ControlFlow::Continue } else { glib::ControlFlow::Break }
        });
        let app = self.clone();
        glib::spawn_future_local(async move {
            let scan = gio::spawn_blocking(move || {
                Library::open(&covers::db_path())?.rescan_with(|done, all| {
                    shared[0].store(done, Relaxed);
                    shared[1].store(all, Relaxed);
                })
            });
            let scan = scan.await.unwrap_or_else(|_| Err("reading the folders failed".into()));
            app.scanning.set(false);
            app.scanned.set(Some(Instant::now()));
            match scan {
                Ok(scan) => {
                    app.unreadable.replace(scan.unreadable);
                    if scan.changed {
                        covers::forget();
                        app.files_changed();
                    }
                }
                Err(e) => app.check(Err(e)),
            }
            app.refresh();
            if app.scan_again.replace(false) {
                app.rescan();
            }
        });
    }

    /// The open book may have moved, or gained files.
    fn files_changed(&self) {
        let mut playback = self.playback.borrow_mut();
        if playback.playing() {
            return;
        }
        let Some(open) = playback.book() else { return };
        if let Ok(book) = self.lib.book(&open.audio_id)
            && book != *open
        {
            self.player.show_book(&book);
            let result = playback.open(&self.lib, book);
            drop(playback);
            self.check(result);
        }
    }

    /// Takes the place of the open book from the library again, as for another person.
    pub fn reopen(&self) {
        let book = self.playback.borrow().book().cloned();
        if let Some(book) = book {
            self.with(|p, lib| p.open(lib, book));
            self.show_lists();
        }
    }

    pub fn show_lists(&self) {
        let playback = self.playback.borrow();
        let Some(book) = playback.book() else { return };
        let read = || -> Result<_> { Ok((self.lib.bookmarks(book)?, self.lib.sessions(&book.audio_id)?, self.lib.device()?)) };
        match read() {
            Ok((marks, sessions, device)) => self.player.show_lists(book, marks, sessions, &device),
            Err(e) => self.check(Err(e)),
        }
        self.sync_soon();
    }

    fn add_bookmark(&self) {
        let playback = self.playback.borrow();
        let Some(book) = playback.book() else { return };
        let position = playback.position();
        let mark = match self.lib.add_bookmark(book, position, "") {
            Ok(mark) => mark,
            Err(e) => return self.check(Err(e)),
        };
        let toast =
            adw::Toast::builder().title(format!("Bookmark at {}", text::clock(position))).button_label("Add Note").build();
        toast.connect_button_clicked(move |_| dialogs::edit_note(&mark));
        self.toasts.add_toast(toast);
        self.show_lists();
    }

    pub fn delete_bookmark(&self, mark: &Bookmark) {
        self.check(self.lib.delete_bookmark(&mark.id));
        self.show_lists();
        let toast = adw::Toast::builder().title("Bookmark deleted").button_label("Undo").build();
        let mark = mark.clone();
        toast.connect_button_clicked(move |_| {
            let app = app();
            app.check(app.lib.set_note(&mark, &mark.note)); // writes it again
            app.show_lists();
        });
        self.toasts.add_toast(toast);
    }

    fn set_finished(&self, audio_id: &str, finished: bool) {
        self.check(self.lib.set_finished(audio_id, finished));
        self.refresh();
        if let Some(book) = self.playback.borrow().book() {
            self.player.show_book(book);
        }
    }

    pub fn book_menu(&self, audio_id: &str) -> gio::Menu {
        let menu = gio::Menu::new();
        if self.lib.is_finished(audio_id).unwrap_or(false) {
            menu.append_item(&menu_item("Mark as Not Finished", "app.not-finished", audio_id));
        } else {
            menu.append_item(&menu_item("Mark as Finished", "app.finished", audio_id));
        }
        menu.append_item(&menu_item("Shelves…", "app.shelves", audio_id));
        if self.lib.book(audio_id).is_ok() {
            menu.append_item(&menu_item("Edit Details…", "app.details", audio_id));
        }
        if self.lib.copies_of(audio_id).is_ok_and(|c| c.len() > 1) {
            menu.append_item(&menu_item("Separate From Its Other Copies", "app.separate", audio_id));
        }
        menu
    }
}
