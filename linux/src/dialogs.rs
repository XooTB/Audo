//! Settings, shelves, notes, "same book?" and other small windows.

use crate::app;
use crate::library_page::left;
use crate::text::length;
use adw::prelude::*;
use audo_core::{Bookmark, Copy};
use gtk::{gio, glib};

pub fn choose_folder() {
    let app = app();
    let dialog = gtk::FileDialog::builder().title("Choose the folder with your audiobooks").modal(true).build();
    dialog.select_folder(Some(&app.window.clone()), gio::Cancellable::NONE, move |chosen| {
        let Ok(folder) = chosen else { return }; // closed without choosing
        if let Some(path) = folder.path() {
            app.check(app.lib.add_folder(&path));
            app.rescan();
        }
    });
}

pub fn preferences() {
    let app = app();
    let dialog = adw::PreferencesDialog::builder().title("Settings").build();
    let page = adw::PreferencesPage::new();
    let folders = adw::PreferencesGroup::builder()
        .title("Folders")
        .description("Books are found by themselves. Your files are never changed.")
        .build();
    for path in app.lib.folders().unwrap_or_default() {
        let row = adw::ActionRow::builder().title(path.display().to_string()).use_markup(false).build();
        let remove = gtk::Button::builder()
            .icon_name("list-remove-symbolic")
            .tooltip_text("Stop using this folder")
            .valign(gtk::Align::Center);
        let remove = remove.css_classes(["flat"]).build();
        let (group, this) = (folders.downgrade(), row.downgrade());
        remove.connect_clicked(move |_| {
            let app = crate::app();
            app.check(app.lib.remove_folder(&path));
            app.refresh();
            app.rescan();
            if let (Some(group), Some(row)) = (group.upgrade(), this.upgrade()) {
                group.remove(&row);
            }
        });
        row.add_suffix(&remove);
        folders.add(&row);
    }
    let add = adw::ButtonRow::builder().title("Add Folder…").start_icon_name("list-add-symbolic").build();
    let this = dialog.downgrade();
    add.connect_activated(move |_| {
        if let Some(dialog) = this.upgrade() {
            dialog.close();
        }
        choose_folder();
    });
    folders.add(&add);
    page.add(&folders);

    let unreadable = app.unreadable.borrow();
    if !unreadable.is_empty() {
        let group = adw::PreferencesGroup::new();
        let list = adw::ExpanderRow::builder().title("Files that can't be played").subtitle(unreadable.len().to_string()).build();
        for (path, why) in unreadable.iter() {
            let name = path.file_name().unwrap_or(path.as_os_str()).to_string_lossy();
            list.add_row(&adw::ActionRow::builder().title(name).subtitle(why).use_markup(false).build());
        }
        group.add(&list);
        page.add(&group);
    }

    let playing = adw::PreferencesGroup::builder().title("Playing").build();
    let (back, forward) = app.skips();
    for (title, key, now) in [("Skip back", "skip_back", back), ("Skip forward", "skip_forward", forward)] {
        let row = adw::SpinRow::builder().title(title).subtitle("Seconds").build();
        row.set_adjustment(Some(&gtk::Adjustment::new(now as f64, 5.0, 120.0, 5.0, 10.0, 0.0)));
        row.connect_value_notify(move |row| {
            let app = crate::app();
            app.check(app.lib.set_setting(key, Some(&(row.value() as i64).to_string())));
            app.show_skips();
        });
        playing.add(&row);
    }
    page.add(&playing);
    let missing = adw::PreferencesGroup::builder().title("Missing details").build();
    let lookup = adw::SwitchRow::builder().title("Look up missing authors and covers").active(app.lookup_allowed());
    let lookup = lookup.subtitle("When you open such a book, its title and author are sent to Open Library").build();
    lookup.connect_active_notify(|row| crate::app().allow_lookup(row.is_active()));
    missing.add(&lookup);
    page.add(&missing);
    page.add(&crate::account_page::group(&dialog));
    dialog.add(&page);
    dialog.present(Some(&app.window));
}

/// Cuts off long names for buttons.
pub fn shorten(text: &str, length: usize) -> String {
    match text.char_indices().nth(length) {
        Some((end, _)) => format!("{}…", text[..end].trim_end()),
        None => text.into(),
    }
}

/// Asks for one line of text.
fn ask(title: &str, text: &str, button: &str, done: impl Fn(&str) + 'static) {
    let entry = gtk::Entry::builder().text(text).activates_default(true).build();
    let dialog =
        adw::AlertDialog::builder().heading(title).extra_child(&entry).default_response("ok").close_response("cancel").build();
    dialog.add_responses(&[("cancel", "Cancel"), ("ok", button)]);
    dialog.set_response_appearance("ok", adw::ResponseAppearance::Suggested);
    dialog.connect_response(Some("ok"), move |_, _| done(entry.text().trim()));
    dialog.present(Some(&app().window));
}

pub fn edit_note(mark: &Bookmark) {
    let mark = mark.clone();
    ask("Note", &mark.note.clone(), "Save", move |text| {
        let app = app();
        app.check(app.lib.set_note(&mark, text));
        app.show_lists();
    });
}

pub fn edit_details(audio_id: &str) {
    let app = app();
    let book = match app.lib.book(audio_id) {
        Ok(book) => book,
        Err(e) => return app.check(Err(e)),
    };
    let field = |title: &str, text: &str| adw::EntryRow::builder().title(title).text(text).activates_default(true).build();
    let (title, author) = (field("Title", &book.title), field("Author", book.author.as_deref().unwrap_or("")));
    let list = gtk::ListBox::builder().selection_mode(gtk::SelectionMode::None).css_classes(["boxed-list"]).build();
    list.append(&title);
    list.append(&author);
    let dialog = adw::AlertDialog::builder().heading("Edit details").extra_child(&list).default_response("ok");
    let dialog = dialog.body("Your files stay as they are. An empty field shows what they say.").close_response("cancel").build();
    dialog.add_responses(&[("cancel", "Cancel"), ("ok", "Save")]);
    dialog.set_response_appearance("ok", adw::ResponseAppearance::Suggested);
    dialog.connect_response(Some("ok"), move |_, _| {
        crate::app().set_details(&book.audio_id, &title.text(), &author.text());
    });
    dialog.present(Some(&app.window));
}

pub fn new_shelf(then_add: Option<String>) {
    ask("New shelf", "", "Create", move |name| {
        if name.is_empty() {
            return;
        }
        let app = app();
        let made = app.lib.add_shelf(name).and_then(|shelf| match &then_add {
            Some(book) => app.lib.put_on_shelf(book, &shelf, true),
            None => Ok(()),
        });
        app.check(made);
        app.refresh();
    });
}

pub fn shelves(audio_id: &str) {
    let app = app();
    let shelves = app.lib.shelves().unwrap_or_default();
    if shelves.is_empty() {
        return new_shelf(Some(audio_id.into()));
    }
    let on = app.lib.shelves_of(audio_id).unwrap_or_default();
    let list = gtk::ListBox::builder().selection_mode(gtk::SelectionMode::None).css_classes(["boxed-list"]).build();
    let dialog =
        adw::AlertDialog::builder().heading("Shelves").extra_child(&list).close_response("done").default_response("done").build();
    for shelf in shelves {
        let row = adw::SwitchRow::builder().title(&shelf.name).use_markup(false).active(on.contains(&shelf.id)).build();
        let id = audio_id.to_string();
        let shelf_id = shelf.id.clone();
        row.connect_active_notify(move |row| {
            let app = crate::app();
            app.check(app.lib.put_on_shelf(&id, &shelf_id, row.is_active()));
            app.refresh();
        });
        let remove =
            gtk::Button::builder().icon_name("user-trash-symbolic").tooltip_text("Delete shelf").valign(gtk::Align::Center);
        let remove = remove.css_classes(["flat"]).build();
        let this = dialog.downgrade();
        remove.connect_clicked(move |_| {
            if let Some(dialog) = this.upgrade() {
                dialog.close();
            }
            delete_shelf(&shelf.id, &shelf.name);
        });
        row.add_suffix(&remove);
        list.append(&row);
    }
    dialog.add_responses(&[("new", "New Shelf…"), ("done", "Done")]);
    let id = audio_id.to_string();
    dialog.connect_response(Some("new"), move |_, _| new_shelf(Some(id.clone())));
    dialog.present(Some(&app.window));
}

fn delete_shelf(id: &str, name: &str) {
    let dialog = adw::AlertDialog::new(Some("Delete this shelf?"), Some(&format!("“{name}” goes away. The books on it stay.")));
    dialog.add_responses(&[("cancel", "Cancel"), ("delete", "Delete")]);
    dialog.set_response_appearance("delete", adw::ResponseAppearance::Destructive);
    dialog.set_close_response("cancel");
    let id = id.to_string();
    dialog.connect_response(Some("delete"), move |_, _| {
        let app = app();
        app.check(app.lib.delete_shelf(&id));
        app.refresh();
    });
    dialog.present(Some(&app().window));
}

/// "Same book?", one pair after the other.
pub fn next_question() {
    let app = app();
    let Some((a, b)) = app.lib.questions().unwrap_or_default().into_iter().next() else { return };
    let words = |c: &Copy| {
        let all = gtk::Box::builder().orientation(gtk::Orientation::Vertical).spacing(2).build();
        let mut lines = vec![(c.title.clone(), "cell-title")];
        lines.extend(c.author.iter().map(|a| (a.clone(), "dim")));
        lines.push((c.narrator.as_ref().map_or("Narrator unknown".into(), |n| format!("Read by {n}")), "dim"));
        lines.push((length(c.duration_ms), "dim"));
        for (text, class) in lines {
            let label = left(&text, &[class]);
            label.set_wrap(true);
            all.append(&label);
        }
        all
    };
    let both = gtk::Box::builder().orientation(gtk::Orientation::Vertical).spacing(18).build();
    both.append(&words(&a));
    both.append(&words(&b));
    let dialog = adw::AlertDialog::new(
        Some("Is this the same recording?"),
        Some("If it is, they share your place, bookmarks and history."),
    );
    dialog.set_extra_child(Some(&both));
    dialog.add_responses(&[("later", "Later"), ("different", "Different"), ("same", "Same")]);
    dialog.set_close_response("later");
    dialog.connect_response(None, move |_, answer| {
        if answer == "later" {
            return;
        }
        let app = crate::app();
        app.check(app.lib.answer(&a.audio_id, &b.audio_id, answer == "same"));
        app.refresh();
        next_question();
    });
    dialog.present(Some(&app.window));
}

pub fn not_here(title: &str, progress: Option<f64>) {
    let far = progress.map(|p| format!("You are {:.0}% through it. ", p * 100.0)).unwrap_or_default();
    let text = format!("{far}Put its files in one of your folders to go on listening here.");
    let dialog = adw::AlertDialog::new(Some(&format!("“{title}” isn't on this device")), Some(&text));
    dialog.add_response("ok", "OK");
    dialog.present(Some(&app().window));
}

pub fn shortcuts() {
    let list = gtk::Grid::builder().row_spacing(8).column_spacing(24).build();
    for (i, (keys, what)) in [
        ("Space", "Play or pause"),
        ("←  →", "Skip back or forward"),
        ("P  N", "Previous or next chapter"),
        ("[  ]", "Slower or faster"),
        ("B", "Bookmark"),
        ("−  +", "Quieter or louder, in the player also ↓ ↑"),
        ("M", "Mute"),
        ("Ctrl F", "Search"),
        ("Ctrl ,", "Settings"),
        ("Ctrl Q", "Quit"),
    ]
    .into_iter()
    .enumerate()
    {
        list.attach(&left(keys, &["cell-title"]), 0, i as i32, 1, 1);
        list.attach(&left(what, &[]), 1, i as i32, 1, 1);
    }
    let dialog = adw::AlertDialog::builder().heading("Keyboard").extra_child(&list).build();
    dialog.add_response("ok", "OK");
    dialog.present(Some(&app().window));
}

pub fn about() {
    let about = adw::AboutDialog::builder()
        .application_name("Audo")
        .application_icon(crate::APP_ID)
        .version(env!("CARGO_PKG_VERSION"))
        .license_type(gtk::License::Mpl20);
    let about = about.comments("Plays your audiobooks.").build();
    about.add_link("Missing authors and covers: Open Library", "https://openlibrary.org");
    about.add_legal_section(
        "Adwaita Sans",
        None,
        gtk::License::Custom,
        Some(&glib::markup_escape_text(include_str!("../assets/AdwaitaSans-LICENSE"))),
    );
    about.present(Some(&app().window));
}
