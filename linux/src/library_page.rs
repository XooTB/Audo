//! The library: sections as big words on the left, covers on the right.

use crate::app;
use crate::book_cell::BookCell;
use crate::text::length;
use adw::prelude::*;
use audo_core::{Entry, Shelf, search};
use gtk::{gdk, gio, glib};
use std::cell::{Cell, RefCell};
use std::cmp::Reverse;

#[derive(Clone, Debug, PartialEq)]
pub enum Section {
    Listening,
    All,
    Finished,
    Elsewhere,
    Shelf(String),
}

pub struct LibraryPage {
    pub page: adw::NavigationPage,
    pub split: adw::NavigationSplitView,
    pub search: gtk::SearchEntry,
    pub bar: Bar,
    sections: gtk::ListBox,
    /// What the rows of `sections` stand for: section, name and number of books.
    rows: RefCell<Vec<(Section, String, usize)>>,
    section: RefCell<Option<Section>>,
    sort: gtk::DropDown,
    content: adw::NavigationPage,
    stack: gtk::Stack,
    status: gtk::Label,
    banner: adw::Banner,
    pub grid: gtk::GridView,
    model: gio::ListStore,
    shown: RefCell<Vec<Entry>>,
    refreshing: Cell<bool>,
}

/// The open book, at the bottom of the library.
pub struct Bar {
    pub revealer: gtk::Revealer,
    pub cover: gtk::Image,
    pub title: gtk::Label,
    pub place: gtk::Label,
    pub progress: gtk::ProgressBar,
    pub play: gtk::Button,
}

const SORTS: [&str; 4] = ["Title", "Author", "Recent", "Length"];

pub fn left(text: &str, classes: &[&str]) -> gtk::Label {
    gtk::Label::builder().label(text).xalign(0.0).css_classes(classes.to_vec()).build()
}

/// Big words, a line of explanation and maybe a button, on the left as everything is.
fn message(title: &str, text: &str, button: Option<(&str, &str)>) -> gtk::Box {
    let page = gtk::Box::builder().orientation(gtk::Orientation::Vertical).spacing(18).valign(gtk::Align::Center);
    let page = page.margin_start(32).margin_end(32).margin_top(32).margin_bottom(32).build();
    let title = left(title, &["hero"]);
    title.set_wrap(true);
    let text = left(text, &["dim"]);
    text.set_wrap(true);
    text.set_max_width_chars(52);
    page.append(&title);
    page.append(&text);
    if let Some((label, action)) = button {
        let button = gtk::Button::builder().label(label).action_name(action).halign(gtk::Align::Start);
        page.append(&button.css_classes(["suggested-action"]).build());
    }
    page
}

impl Bar {
    fn new() -> Self {
        let cover = gtk::Image::builder().pixel_size(48).css_classes(["art"]).build();
        let title = left("", &["cell-title"]);
        let place = left("", &["dim", "numbers"]);
        for label in [&title, &place] {
            label.set_ellipsize(pango::EllipsizeMode::End);
        }
        let words = gtk::Box::builder().orientation(gtk::Orientation::Vertical).valign(gtk::Align::Center).hexpand(true).build();
        words.append(&title);
        words.append(&place);
        let inside = gtk::Box::builder().spacing(14).build();
        inside.append(&cover);
        inside.append(&words);
        let open =
            gtk::Button::builder().child(&inside).hexpand(true).action_name("app.show-player").css_classes(["flat", "open"]);
        let play = crate::player_page::play_button();
        play.set_valign(gtk::Align::Center);
        play.set_margin_end(16);
        let row = gtk::Box::builder().build();
        row.append(&open.tooltip_text("Open the player").build());
        row.append(&play);
        let progress = gtk::ProgressBar::builder().css_classes(["line"]).build();
        let all = gtk::Box::builder().orientation(gtk::Orientation::Vertical).css_classes(["bar"]).build();
        all.append(&progress);
        all.append(&row);
        let revealer = gtk::Revealer::builder().child(&all).transition_type(gtk::RevealerTransitionType::SlideUp).build();
        Bar { revealer, cover, title, place, progress, play }
    }
}

impl LibraryPage {
    pub fn new() -> Self {
        let sections = gtk::ListBox::builder().css_classes(["sections"]).build();
        sections.connect_row_selected(|_, row| {
            let (app, Some(row)) = (app(), row) else { return };
            if !app.library.refreshing.get() {
                app.library.select(row.index() as usize);
            }
        });
        sections.connect_row_activated(|_, _| app().library.split.set_show_content(true));
        let tools = gtk::Box::builder().orientation(gtk::Orientation::Vertical).build();
        tools.append(&sections);
        let menu = gio::Menu::new();
        let part = gio::Menu::new();
        part.append(Some("New Shelf…"), Some("app.new-shelf"));
        part.append(Some("Statistics"), Some("app.stats"));
        menu.append_section(None, &part);
        let part = gio::Menu::new();
        part.append(Some("Folders and Settings"), Some("app.preferences"));
        part.append(Some("Keyboard Shortcuts"), Some("app.shortcuts"));
        part.append(Some("About"), Some("app.about"));
        menu.append_section(None, &part);
        let menu = gtk::MenuButton::builder()
            .icon_name("open-menu-symbolic")
            .menu_model(&menu)
            .primary(true)
            .tooltip_text("Menu")
            .build();
        let header = adw::HeaderBar::builder().show_title(false).build();
        header.pack_start(&menu);
        let side = adw::ToolbarView::new();
        side.add_top_bar(&header);
        side.set_content(Some(&gtk::ScrolledWindow::builder().hscrollbar_policy(gtk::PolicyType::Never).child(&tools).build()));
        let side = adw::NavigationPage::builder().child(&side).title("Library").tag("sections").build();

        let model = gio::ListStore::new::<glib::BoxedAnyObject>();
        let grid = gtk::GridView::builder()
            .model(&gtk::NoSelection::new(Some(model.clone())))
            .factory(&factory())
            .min_columns(2)
            .max_columns(6)
            .single_click_activate(true)
            // The cells' natural height is a square cover and its words.
            .vscroll_policy(gtk::ScrollablePolicy::Natural)
            .build();
        grid.add_controller(keys());
        grid.connect_activate(|_, position| {
            let app = app();
            let entry = app.library.shown.borrow().get(position as usize).cloned();
            if let Some(entry) = entry {
                app.open(&entry, true);
            }
        });
        let search = gtk::SearchEntry::builder().placeholder_text("Title, author or narrator").hexpand(true).build();
        search.connect_search_changed(|_| app().library.fill());
        search.set_search_delay(0);
        search.connect_activate(|_| {
            let app = app();
            let first = app.library.shown.borrow().first().cloned();
            if let Some(entry) = first {
                app.open(&entry, true);
            }
        });
        let sort = gtk::DropDown::from_strings(&SORTS);
        sort.set_tooltip_text(Some("Sort by"));
        sort.connect_selected_notify(|sort| {
            let app = app();
            let _ = app.lib.set_setting("sort", Some(SORTS[sort.selected() as usize]));
            app.library.fill();
        });
        let header =
            adw::HeaderBar::builder().title_widget(&adw::Clamp::builder().maximum_size(420).child(&search).build()).build();
        header.pack_end(&sort);

        let status = left("", &["dim", "numbers"]);
        let reading = message("Reading your books", "This takes a while only the first time.", None);
        reading.append(&status);
        let stack = gtk::Stack::builder().vexpand(true).build();
        stack.add_named(
            &gtk::ScrolledWindow::builder().hscrollbar_policy(gtk::PolicyType::Never).child(&grid).build(),
            Some("grid"),
        );
        let welcome = message(
            "Your audiobooks, on every device",
            "Choose the folder they are in. The files stay where they are and are never changed.",
            Some(("Choose Folder…", "app.add-folder")),
        );
        let label = left("Look up missing authors and covers at Open Library. It then sees which books those are.", &["dim"]);
        label.set_wrap(true);
        label.set_max_width_chars(48);
        let lookup = gtk::CheckButton::builder().child(&label).build();
        lookup.connect_map(|b| b.set_active(app().lookup_allowed()));
        lookup.connect_toggled(|b| app().allow_lookup(b.is_active()));
        welcome.append(&lookup);
        stack.add_named(&welcome, Some("welcome"));
        stack.add_named(&reading, Some("reading"));
        stack.add_named(
            &message(
                "No books here",
                "Nothing in this folder can be played. Choose another one in the settings.",
                Some(("Settings", "app.preferences")),
            ),
            Some("none"),
        );
        stack.add_named(&message("Nothing found", "No title, author or narrator matches.", None), Some("no-match"));
        stack.add_named(&message("Nothing here yet", "Books turn up here by themselves.", None), Some("empty"));
        let banner = adw::Banner::builder().button_label("Compare").action_name("app.questions").build();
        let body = gtk::Box::builder().orientation(gtk::Orientation::Vertical).build();
        body.append(&banner);
        body.append(&stack);
        let main = adw::ToolbarView::new();
        main.add_top_bar(&header);
        main.set_content(Some(&body));
        let content = adw::NavigationPage::builder().child(&main).title("Books").tag("books").build();

        let split = adw::NavigationSplitView::builder().sidebar(&side).content(&content).show_content(true);
        let split = split.min_sidebar_width(210.0).max_sidebar_width(270.0).sidebar_width_fraction(0.23).build();
        let bar = Bar::new();
        let all = adw::ToolbarView::builder().content(&split).build();
        all.add_bottom_bar(&bar.revealer);
        let page = adw::NavigationPage::builder().child(&all).title("Library").tag("library").build();
        LibraryPage {
            page,
            split,
            search,
            bar,
            sections,
            rows: RefCell::default(),
            section: RefCell::default(),
            sort,
            content,
            stack,
            status,
            banner,
            grid,
            model,
            shown: RefCell::default(),
            refreshing: Cell::new(false),
        }
    }

    /// Shows what the library holds now.
    pub fn refresh(&self, shelves: Vec<Shelf>, questions: usize) {
        let app = app();
        if let Some(sort) = app.lib.setting("sort").and_then(|s| SORTS.iter().position(|n| *n == s)) {
            self.sort.set_selected(sort as u32);
        }
        let entries = app.entries.borrow();
        let count = |s: &Section| entries.iter().filter(|e| belongs(e, s)).count();
        let mut rows = vec![];
        for (section, name) in [
            (Section::Listening, "Listening"),
            (Section::All, "All books"),
            (Section::Finished, "Finished"),
            (Section::Elsewhere, "Elsewhere"),
        ] {
            let n = count(&section);
            if n > 0 || section == Section::All {
                rows.push((section, name.to_string(), n));
            }
        }
        for shelf in shelves {
            let section = Section::Shelf(shelf.id);
            let n = count(&section);
            rows.push((section, shelf.name, n));
        }
        drop(entries);
        // Start with what is being listened to, and leave a section only when it is gone.
        let mut section = self.section.borrow_mut();
        let selected = section.as_ref().and_then(|s| rows.iter().position(|r| r.0 == *s)).unwrap_or(0);
        *section = Some(rows[selected].0.clone());
        drop(section);
        if *self.rows.borrow() != rows {
            self.refreshing.set(true);
            self.sections.remove_all();
            for (i, (section, name, count)) in rows.iter().enumerate() {
                let shelf = matches!(section, Section::Shelf(_));
                let words = gtk::Box::builder().spacing(6).build();
                let name = left(name, &["name"]);
                name.set_ellipsize(pango::EllipsizeMode::End);
                words.append(&name);
                words.append(
                    &gtk::Label::builder()
                        .label(count.to_string())
                        .valign(gtk::Align::Start)
                        .css_classes(["count", "numbers"])
                        .build(),
                );
                let row = gtk::ListBoxRow::builder().child(&words).build();
                if shelf {
                    row.add_css_class("shelf");
                    if i > 0 && !matches!(rows[i - 1].0, Section::Shelf(_)) {
                        row.set_margin_top(18);
                    }
                }
                self.sections.append(&row);
            }
            self.rows.replace(rows);
            self.sections.select_row(self.sections.row_at_index(selected as i32).as_ref());
            self.refreshing.set(false);
        }
        self.banner.set_revealed(questions > 0);
        self.banner.set_title(if questions == 1 {
            "Two of your books may be the same"
        } else {
            "Some of your books may be the same"
        });
        self.fill();
    }

    fn select(&self, row: usize) {
        let section = self.rows.borrow().get(row).map(|r| r.0.clone());
        self.section.replace(section);
        self.search.set_text("");
        self.fill();
    }

    /// How far the first scan is.
    pub fn progress(&self, done: usize, all: usize) {
        self.status.set_label(&if all == 0 { String::new() } else { format!("{done} of {all} files") });
    }

    fn fill(&self) {
        let app = app();
        let entries = app.entries.borrow();
        let query = self.search.text();
        let section = self.section.borrow().clone().unwrap_or(Section::All);
        // Searching looks everywhere, whatever is selected.
        let mut list: Vec<Entry> = match query.trim().is_empty() {
            true => entries.iter().filter(|e| belongs(e, &section)).cloned().collect(),
            false => search(&entries, &query).into_iter().cloned().collect(),
        };
        match self.sort.selected() {
            _ if section == Section::Listening => list.sort_by_key(|e| Reverse(e.last_played)),
            1 => list.sort_by_cached_key(|e| e.author.as_deref().unwrap_or("\u{10FFFF}").to_lowercase()),
            2 => list.sort_by_key(|e| Reverse(e.last_played)),
            3 => list.sort_by_key(|e| Reverse(e.duration_ms)),
            _ => {} // they come sorted by title
        }
        let page = match list.is_empty() {
            false => "grid",
            true if !query.trim().is_empty() => "no-match",
            true if !entries.is_empty() => "empty",
            true if app.scanning() => "reading",
            true if app.lib.folders().is_ok_and(|f| f.is_empty()) => "welcome",
            true => "none",
        };
        self.stack.set_visible_child_name(page);
        let name = self.rows.borrow().iter().find(|r| r.0 == section).map(|r| r.1.clone());
        self.content.set_title(&name.unwrap_or_default());
        if *self.shown.borrow() != list {
            let items: Vec<glib::BoxedAnyObject> = list.iter().cloned().map(glib::BoxedAnyObject::new).collect();
            self.shown.replace(list);
            self.model.splice(0, self.model.n_items(), &items);
        }
    }

    pub fn focus_books(&self) {
        self.grid.grab_focus();
    }
}

fn belongs(e: &Entry, section: &Section) -> bool {
    match section {
        Section::Listening => e.progress.is_some() && !e.finished && !e.missing,
        Section::All => !e.missing,
        Section::Finished => e.finished && !e.missing,
        Section::Elsewhere => e.missing,
        Section::Shelf(id) => app().on_shelf(&e.audio_id, id),
    }
}

fn show_menu(cell: &BookCell, x: i32, y: i32) {
    let Some(entry) = cell.entry() else { return };
    let menu = gtk::PopoverMenu::from_model(Some(&app().book_menu(&entry.audio_id)));
    menu.set_parent(cell);
    menu.set_has_arrow(false);
    menu.set_halign(gtk::Align::Start);
    menu.set_pointing_to(Some(&gdk::Rectangle::new(x, y, 1, 1)));
    // Its action must still find the window, so take it out a moment later.
    menu.connect_closed(|menu| {
        let menu = menu.clone();
        glib::idle_add_local_once(move || menu.unparent());
    });
    menu.popup();
}

/// Before the books see them, which would take the space bar for a click.
fn keys() -> gtk::EventControllerKey {
    let keys = gtk::EventControllerKey::builder().propagation_phase(gtk::PropagationPhase::Capture).build();
    keys.connect_key_pressed(|keys, key, _, modifiers| {
        let grid = keys.widget().unwrap();
        match key {
            gdk::Key::space => app().toggle(),
            gdk::Key::Menu | gdk::Key::F10 if key == gdk::Key::Menu || modifiers == gdk::ModifierType::SHIFT_MASK => {
                let cell = grid.focus_child().and_then(|item| item.first_child()).and_downcast::<BookCell>();
                let Some(cell) = cell else { return glib::Propagation::Proceed };
                show_menu(&cell, 16, 16);
            }
            _ => return glib::Propagation::Proceed,
        }
        glib::Propagation::Stop
    });
    keys
}

fn factory() -> gtk::SignalListItemFactory {
    let factory = gtk::SignalListItemFactory::new();
    factory.connect_setup(|_, item| {
        let cell = BookCell::new();
        let click = gtk::GestureClick::builder().button(gdk::BUTTON_SECONDARY).build();
        click.connect_pressed(|click, _, x, y| {
            if let Some(cell) = click.widget().and_downcast::<BookCell>() {
                show_menu(&cell, x as i32, y as i32);
            }
        });
        cell.add_controller(click);
        item.downcast_ref::<gtk::ListItem>().unwrap().set_child(Some(&cell));
    });
    factory.connect_bind(|_, item| {
        let item = item.downcast_ref::<gtk::ListItem>().unwrap();
        let entry = item.item().and_downcast::<glib::BoxedAnyObject>().unwrap().borrow::<Entry>().clone();
        let mut words = vec![entry.title.clone()];
        words.extend(entry.author.iter().map(|a| format!("by {a}")));
        words.push(length(entry.duration_ms));
        words.extend(entry.progress.filter(|_| !entry.finished).map(|p| format!("{:.0}% listened", p * 100.0)));
        item.set_accessible_label(&words.join(", "));
        item.child().and_downcast::<BookCell>().unwrap().show(entry);
    });
    factory.connect_unbind(|_, item| {
        item.downcast_ref::<gtk::ListItem>().unwrap().child().and_downcast::<BookCell>().unwrap().clear();
    });
    factory
}
