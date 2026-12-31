//! The player: the cover on its field of colour on the left, words, controls and chapters on
//! the right.
//! In a narrow window the chapters move to a sheet at the bottom.

use crate::library_page::left;
use crate::playback::{Playback, Sleep};
use crate::text::{clock, length, speed, when};
use crate::{app, dialogs};
use adw::prelude::*;
use audo_core::{Book, Bookmark, Session};
use gtk::{gdk, gio, glib};
use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::time::Duration;

pub struct PlayerPage {
    pub page: adw::NavigationPage,
    pub layouts: adw::MultiLayoutView,
    pub play: gtk::Button,
    cover: gtk::Picture,
    /// In place of a cover, where there is none.
    disc: gtk::Box,
    title: gtk::Label,
    byline: gtk::Label,
    chapter: gtk::Label,
    slider: gtk::Scale,
    elapsed: gtk::Label,
    remaining: gtk::Label,
    total: gtk::Label,
    pub skips: [gtk::Button; 2],
    pub volume: Volume,
    speed: gtk::MenuButton,
    speed_now: gtk::Label,
    sleep: gtk::MenuButton,
    menu: gtk::MenuButton,
    model: gtk::StringList,
    selected: gtk::SingleSelection,
    chapter_view: gtk::ListView,
    book: Rc<RefCell<Option<Book>>>,
    marks: gtk::ListBox,
    places: gtk::ListBox,
    /// Where the slider was let go, until the jump happens.
    wanted: Rc<Cell<Option<u64>>>,
}

pub fn play_button() -> gtk::Button {
    let button = gtk::Button::builder().icon_name("media-playback-start-symbolic").action_name("app.play").tooltip_text("Play");
    button.css_classes(["play"]).build()
}

/// A button that mutes, and a slider that comes out next to it under the pointer (see the
/// theme). The mouse wheel works on both.
pub struct Volume {
    pub all: gtk::Box,
    peeks: Rc<Cell<u32>>,
    mute: gtk::Button,
    slider: gtk::Scale,
}

impl Volume {
    pub fn new() -> Self {
        let mute = gtk::Button::builder().action_name("app.mute").css_classes(["flat"]).build();
        let slider = gtk::Scale::with_range(gtk::Orientation::Horizontal, 0.0, 100.0, 5.0);
        slider.set_draw_value(false);
        slider.add_css_class("level");
        slider.update_property(&[gtk::accessible::Property::Label("Volume")]);
        slider.connect_change_value(|_, _, value| {
            app().set_volume(value);
            glib::Propagation::Stop
        });
        let all = gtk::Box::builder().spacing(4).valign(gtk::Align::Center).css_classes(["volume"]).build();
        all.append(&slider);
        all.append(&mute);
        let wheel = gtk::EventControllerScroll::new(gtk::EventControllerScrollFlags::VERTICAL);
        wheel.set_propagation_phase(gtk::PropagationPhase::Capture); // the slider would go the other way
        wheel.connect_scroll(|wheel, _, down| {
            // A wheel counts notches, a touchpad counts pixels.
            let step = if wheel.unit() == gdk::ScrollUnit::Surface { 0.25 } else { 5.0 };
            app().change_volume(-step * down);
            glib::Propagation::Stop
        });
        all.add_controller(wheel);
        Volume { all, peeks: Rc::default(), mute, slider }
    }

    /// Shows the slider for a moment, because something other than the pointer moved it.
    pub fn peek(&self) {
        self.all.add_css_class("open");
        self.peeks.set(self.peeks.get() + 1);
        let (all, peeks, this) = (self.all.clone(), self.peeks.clone(), self.peeks.get());
        glib::timeout_add_local_once(Duration::from_millis(1200), move || {
            if peeks.get() == this {
                all.remove_css_class("open");
            }
        });
    }

    #[cfg(test)]
    pub fn shown(&self) -> f64 {
        self.slider.value()
    }

    pub fn show(&self, volume: f64) {
        self.slider.set_value(volume);
        self.slider.update_property(&[gtk::accessible::Property::ValueText(&format!("{volume:.0}%"))]);
        let level = match volume {
            0.0 => "muted",
            ..34.0 => "low",
            ..67.0 => "medium",
            _ => "high",
        };
        self.mute.set_icon_name(&format!("audio-volume-{level}-symbolic"));
        self.mute.set_tooltip_text(Some(if volume == 0.0 { "Unmute" } else { "Mute" }));
    }
}

/// The buttons that skip back and forward.
pub fn skip_buttons() -> [gtk::Button; 2] {
    [text_button("Skip back", "app.back"), text_button("Skip forward", "app.forward")]
}

fn text_button(tooltip: &str, action: &str) -> gtk::Button {
    gtk::Button::builder().tooltip_text(tooltip).action_name(action).css_classes(["flat", "skip"]).build()
}

fn icon_button(icon: &str, tooltip: &str, action: &str) -> gtk::Button {
    gtk::Button::builder().icon_name(icon).tooltip_text(tooltip).action_name(action).css_classes(["flat", "skip"]).build()
}

impl PlayerPage {
    pub fn new() -> Self {
        let cover = gtk::Picture::new();
        let disc = gtk::Box::builder().css_classes(["disc"]).halign(gtk::Align::Center).valign(gtk::Align::Center);
        let disc = disc.width_request(200).height_request(200).build();
        let art = gtk::Box::builder().orientation(gtk::Orientation::Vertical).valign(gtk::Align::Center).build();
        art.append(&cover);
        art.append(&disc);
        let title = left("", &["book-title"]);
        title.set_wrap(true);
        title.set_wrap_mode(pango::WrapMode::WordChar);
        title.set_lines(4);
        title.set_ellipsize(pango::EllipsizeMode::End);
        let byline = left("", &["byline"]);
        byline.set_wrap(true);
        let chapter = left("", &["chapter"]);
        chapter.set_ellipsize(pango::EllipsizeMode::End);
        chapter.set_margin_top(28);

        let slider = gtk::Scale::with_range(gtk::Orientation::Horizontal, 0.0, 1.0, 1000.0);
        slider.set_draw_value(false);
        slider.add_css_class("place");
        slider.update_property(&[gtk::accessible::Property::Label("Place in the chapter")]);
        let wanted: Rc<Cell<Option<u64>>> = Rc::default();
        let book: Rc<RefCell<Option<Book>>> = Rc::default();
        let (w, b) = (wanted.clone(), book.clone());
        slider.connect_change_value(move |slider, _, value| {
            let app = app();
            let start = b.borrow().as_ref().map_or(0, |b| b.chapters[b.chapter_at(app.playback.borrow().position())].start_ms);
            let to = start + value.clamp(0.0, slider.adjustment().upper()) as u64;
            w.set(Some(to));
            let w = w.clone();
            // Dragging asks many times a second. Jump once it rests.
            glib::timeout_add_local_once(Duration::from_millis(120), move || {
                if w.get() == Some(to) {
                    w.set(None);
                    app.with(|p, lib| p.seek(lib, to));
                }
            });
            glib::Propagation::Proceed
        });
        let elapsed = left("", &["dim", "numbers"]);
        elapsed.set_hexpand(true);
        let remaining = gtk::Label::builder().css_classes(["dim", "numbers"]).build();
        let times = gtk::Box::new(gtk::Orientation::Horizontal, 0);
        times.append(&elapsed);
        times.append(&remaining);

        let play = play_button();
        let skips = skip_buttons();
        let controls = gtk::Box::builder().spacing(8).margin_top(12).halign(gtk::Align::Center).build();
        controls.append(&icon_button("media-skip-backward-symbolic", "Previous chapter", "app.previous-chapter"));
        controls.append(&skips[0]);
        controls.append(&play);
        controls.append(&skips[1]);
        controls.append(&icon_button("media-skip-forward-symbolic", "Next chapter", "app.next-chapter"));

        let speed_now = gtk::Label::builder().width_chars(5).css_classes(["chapter", "numbers"]).build();
        let speed =
            gtk::MenuButton::builder().popover(&speed_popover(&speed_now)).tooltip_text("Speed").css_classes(["flat"]).build();
        let sleep =
            gtk::MenuButton::builder().popover(&sleep_popover()).tooltip_text("Sleep timer").css_classes(["flat"]).build();
        let mark = gtk::Button::builder().label("Bookmark").action_name("app.bookmark").css_classes(["flat"]).build();
        let tools = gtk::Box::builder().spacing(24).margin_top(8).halign(gtk::Align::Center);
        let tools = tools.css_classes(["tools", "beside", "numbers"]).build();
        tools.append(&speed);
        tools.append(&sleep);
        tools.append(&mark);
        let total = left("", &["dim", "numbers"]);
        total.set_ellipsize(pango::EllipsizeMode::End);
        total.set_hexpand(true);
        let volume = Volume::new();
        let below = gtk::Box::builder().spacing(12).margin_top(4).build();
        below.append(&total);
        below.append(&volume.all);

        let info = gtk::Box::builder().orientation(gtk::Orientation::Vertical).spacing(6).build();
        for widget in [title.upcast_ref::<gtk::Widget>(), byline.upcast_ref(), chapter.upcast_ref(), slider.upcast_ref()] {
            info.append(widget);
        }
        info.append(&times);
        info.append(&controls);
        info.append(&tools);
        info.append(&below);

        let model = gtk::StringList::new(&[]);
        let selected = gtk::SingleSelection::builder().model(&model).autoselect(false).can_unselect(true).build();
        let chapter_view =
            gtk::ListView::builder().model(&selected).factory(&chapter_factory(book.clone())).single_click_activate(true);
        let chapter_view = chapter_view.css_classes(["chapters"]).build();
        let b = book.clone();
        chapter_view.connect_activate(move |_, position| {
            let start = b.borrow().as_ref().and_then(|b| b.chapters.get(position as usize).map(|c| c.start_ms));
            if let Some(start) = start {
                app().with(|p, lib| p.seek(lib, start));
            }
        });
        let marks = rows();
        marks.set_placeholder(Some(&note("Press B while listening to keep a spot.")));
        let places = rows();
        places.set_placeholder(Some(&note("Every place you stopped at, to go back to.")));
        let stack = adw::ViewStack::new();
        let scrolled =
            |child: &gtk::Widget| gtk::ScrolledWindow::builder().hscrollbar_policy(gtk::PolicyType::Never).child(child).build();
        stack.add_titled(&scrolled(chapter_view.upcast_ref()), Some("chapters"), "Chapters");
        stack.add_titled(&scrolled(marks.upcast_ref()), Some("bookmarks"), "Bookmarks");
        stack.add_titled(&scrolled(places.upcast_ref()), Some("history"), "History");
        stack.set_vexpand(true);
        let switcher = adw::InlineViewSwitcher::builder().stack(&stack).display_mode(adw::InlineViewSwitcherDisplayMode::Labels);
        let switcher = switcher.css_classes(["flat", "words"]).halign(gtk::Align::Start).margin_bottom(10).build();
        let lists = gtk::Box::builder().orientation(gtk::Orientation::Vertical).vexpand(true).css_classes(["lists"]).build();
        lists.append(&switcher);
        lists.append(&stack);

        let layouts = adw::MultiLayoutView::new();
        layouts.add_layout(wide());
        layouts.add_layout(narrow());
        layouts.set_child("cover", &art);
        layouts.set_child("info", &info);
        layouts.set_child("lists", &lists);

        let menu = gtk::MenuButton::builder().icon_name("view-more-symbolic").tooltip_text("This book").build();
        let header = adw::HeaderBar::builder().show_title(false).build();
        header.pack_end(&menu);
        let view = adw::ToolbarView::builder().content(&layouts).extend_content_to_top_edge(true).css_classes(["player"]).build();
        view.add_top_bar(&header);
        let page = adw::NavigationPage::builder().child(&view).title("Player").tag("player").build();
        PlayerPage {
            page,
            layouts,
            play,
            cover,
            disc,
            title,
            byline,
            chapter,
            slider,
            elapsed,
            remaining,
            total,
            skips,
            volume,
            speed,
            speed_now,
            sleep,
            menu,
            model,
            selected,
            chapter_view,
            book,
            marks,
            places,
            wanted,
        }
    }

    pub fn show_cover(&self, cover: Option<&gdk::Texture>) {
        self.cover.set_paintable(cover);
        self.cover.set_visible(cover.is_some());
        self.disc.set_visible(cover.is_none());
    }

    pub fn show_book(&self, book: &Book) {
        self.title.set_label(&book.title);
        self.title.set_css_classes(if book.title.chars().count() > 32 { &["book-title", "long"] } else { &["book-title"] });
        let by = [book.author.clone(), book.narrator.as_ref().map(|n| format!("read by {n}"))];
        self.byline.set_label(&by.into_iter().flatten().collect::<Vec<_>>().join(", "));
        self.menu.set_menu_model(Some(&app().book_menu(&book.audio_id)));
        self.book.replace(Some(book.clone()));
        let titles: Vec<&str> = book.chapters.iter().map(|c| c.title.as_str()).collect();
        self.model.splice(0, self.model.n_items(), &titles);
    }

    pub fn show_place(&self, p: &Playback) {
        let Some(book) = p.book() else { return };
        let position = self.wanted.get().unwrap_or(p.position());
        let chapter = book.chapter_at(position);
        let (start, end) = (book.chapters[chapter].start_ms, book.chapter_end(chapter));
        self.chapter.set_label(&book.chapters[chapter].title);
        if self.wanted.get().is_none() {
            self.slider.adjustment().configure((position - start) as f64, 0.0, (end - start) as f64, 5000.0, 60_000.0, 0.0);
        }
        let spoken = format!("{} of {}", clock(position - start), clock(end - start));
        self.slider.update_property(&[gtk::accessible::Property::ValueText(&spoken)]);
        self.elapsed.set_label(&clock(position - start));
        self.remaining.set_label(&format!("−{}", clock(end - position)));
        let left_ms = (book.duration_ms - position) as f64 / p.speed();
        let mut total =
            format!("{:.0}%, {} left", position as f64 / book.duration_ms.max(1) as f64 * 100.0, length(left_ms as u64));
        if p.speed() != 1.0 {
            total += &format!(" at {}", speed(p.speed()));
        }
        self.total.set_label(&total);
        self.speed.set_label(&speed(p.speed()));
        self.speed_now.set_label(&speed(p.speed()));
        self.sleep.set_label(&match p.sleep() {
            None => "Sleep".into(),
            Some(Sleep::Time(left)) => format!("Sleep in {}", clock(left as u64)),
            Some(Sleep::Chapter(_)) => "Sleep after chapter".into(),
        });
        if self.selected.selected() != chapter as u32 {
            self.selected.set_selected(chapter as u32);
            self.chapter_view.scroll_to(chapter as u32, gtk::ListScrollFlags::NONE, None);
        }
    }

    pub fn show_lists(&self, book: &Book, marks: Vec<Bookmark>, sessions: Vec<Session>, device: &str) {
        self.marks.remove_all();
        for mark in marks {
            let at = book.find(&mark.place).0;
            let place = format!("{}, {}", clock(at), book.chapters[book.chapter_at(at)].title);
            let (title, subtitle) = if mark.note.is_empty() { (place, String::new()) } else { (mark.note.clone(), place) };
            let row = jump_row(&title, &subtitle, at);
            for (icon, tooltip, delete) in
                [("document-edit-symbolic", "Edit note", false), ("user-trash-symbolic", "Delete", true)]
            {
                let button = gtk::Button::builder()
                    .icon_name(icon)
                    .tooltip_text(tooltip)
                    .valign(gtk::Align::Center)
                    .css_classes(["flat"])
                    .build();
                let mark = mark.clone();
                button.connect_clicked(move |_| if delete { app().delete_bookmark(&mark) } else { dialogs::edit_note(&mark) });
                row.add_suffix(&button);
            }
            self.marks.append(&row);
        }
        self.places.remove_all();
        for s in sessions.iter().filter(|s| s.listened_ms > 0 || s.device != device).take(100) {
            let at = book.find(&s.place).0;
            let mut about = vec![when(s.ended_at), format!("{} listened", length(s.listened_ms))];
            if s.device != device {
                about.push("another device".into());
            }
            self.places.append(&jump_row(
                &format!("{}, {}", clock(at), book.chapters[book.chapter_at(at)].title),
                &about.join(", "),
                at,
            ));
        }
    }
}

fn wide() -> adw::Layout {
    let cover = adw::Clamp::builder().maximum_size(620).tightening_threshold(620).child(&adw::LayoutSlot::new("cover"));
    let cover = cover.margin_start(48).margin_end(48).margin_top(48).margin_bottom(48).build();
    let field = gtk::Box::builder().css_classes(["field"]).build();
    cover.set_hexpand(true);
    field.append(&cover);
    let right = gtk::Box::builder().orientation(gtk::Orientation::Vertical).spacing(30).build();
    right.append(&adw::LayoutSlot::new("info"));
    right.append(&adw::LayoutSlot::new("lists"));
    let right = adw::Clamp::builder().maximum_size(640).tightening_threshold(640).child(&right);
    let both = gtk::Box::builder().homogeneous(true).build();
    both.append(&field);
    both.append(&right.margin_start(48).margin_end(48).margin_top(64).build());
    let layout = adw::Layout::new(&both);
    layout.set_name(Some("wide"));
    layout
}

fn narrow() -> adw::Layout {
    let column = gtk::Box::builder().orientation(gtk::Orientation::Vertical).build();
    let cover = adw::Clamp::builder().maximum_size(260).tightening_threshold(260).child(&adw::LayoutSlot::new("cover"));
    let field = gtk::Box::builder().css_classes(["field"]).build();
    field.append(&cover.margin_top(56).margin_bottom(32).hexpand(true).build());
    column.append(&field);
    let info = gtk::Box::builder().margin_start(20).margin_end(20).margin_top(20).margin_bottom(24).build();
    let slot = adw::LayoutSlot::new("info");
    slot.set_hexpand(true);
    info.append(&slot);
    column.append(&info);
    let lists = gtk::Box::builder().margin_start(20).margin_end(20).height_request(420).build();
    let slot = adw::LayoutSlot::new("lists");
    slot.set_hexpand(true);
    lists.append(&slot);
    let bar = left("Chapters, bookmarks, history", &["cell-title"]);
    bar.set_margin_top(14);
    bar.set_margin_bottom(14);
    bar.set_margin_start(20);
    let sheet = adw::BottomSheet::builder().sheet(&lists).bottom_bar(&bar);
    let content = gtk::ScrolledWindow::builder().hscrollbar_policy(gtk::PolicyType::Never).child(&column).build();
    let sheet = sheet.content(&content).build();
    let layout = adw::Layout::new(&sheet);
    layout.set_name(Some("narrow"));
    layout
}

fn rows() -> gtk::ListBox {
    gtk::ListBox::builder().selection_mode(gtk::SelectionMode::None).css_classes(["rows"]).build()
}

fn note(text: &str) -> gtk::Label {
    let note = left(text, &["dim"]);
    note.set_wrap(true);
    note.set_margin_top(12);
    note.set_margin_start(12);
    note
}

fn jump_row(title: &str, subtitle: &str, to: u64) -> adw::ActionRow {
    let row = adw::ActionRow::builder().title(title).subtitle(subtitle).use_markup(false).activatable(true).build();
    row.connect_activated(move |_| app().with(|p, lib| p.seek(lib, to)));
    row
}

fn chapter_factory(book: Rc<RefCell<Option<Book>>>) -> gtk::SignalListItemFactory {
    let factory = gtk::SignalListItemFactory::new();
    factory.connect_setup(|_, item| {
        let row = gtk::Box::builder().spacing(12).build();
        let title = left("", &[]);
        title.set_hexpand(true);
        title.set_ellipsize(pango::EllipsizeMode::End);
        row.append(&title);
        row.append(&gtk::Label::builder().css_classes(["dim", "numbers"]).build());
        item.downcast_ref::<gtk::ListItem>().unwrap().set_child(Some(&row));
    });
    factory.connect_bind(move |_, item| {
        let item = item.downcast_ref::<gtk::ListItem>().unwrap();
        let row = item.child().unwrap();
        let (book, i) = (book.borrow(), item.position() as usize);
        let Some((book, chapter)) = book.as_ref().and_then(|b| Some((b, b.chapters.get(i)?))) else { return };
        let label = |w: Option<gtk::Widget>| w.and_downcast::<gtk::Label>().unwrap();
        label(row.first_child()).set_label(&chapter.title);
        label(row.last_child()).set_label(&clock(book.chapter_end(i) - chapter.start_ms));
    });
    factory
}

fn speed_popover(now: &gtk::Label) -> gtk::Popover {
    let steps = gtk::Box::builder().spacing(6).halign(gtk::Align::Center).build();
    steps.append(
        &gtk::Button::builder().icon_name("list-remove-symbolic").tooltip_text("Slower").action_name("app.slower").build(),
    );
    steps.append(now);
    steps.append(&gtk::Button::builder().icon_name("list-add-symbolic").tooltip_text("Faster").action_name("app.faster").build());
    let presets = gtk::Grid::builder().row_spacing(4).column_spacing(4).column_homogeneous(true).build();
    for (i, s) in [0.75, 1.0, 1.25, 1.5, 1.75, 2.0, 2.5, 3.0].into_iter().enumerate() {
        let button = gtk::Button::builder().label(speed(s)).css_classes(["flat"]).build();
        button.connect_clicked(move |_| app().with(|p, lib| p.set_speed(lib, s)));
        presets.attach(&button, i as i32 % 4, i as i32 / 4, 1, 1);
    }
    let all = gtk::Box::builder().orientation(gtk::Orientation::Vertical).spacing(10).css_classes(["tools", "numbers"]).build();
    all.append(&steps);
    all.append(&presets);
    gtk::Popover::builder().child(&all).build()
}

fn sleep_popover() -> gtk::Popover {
    let all = gtk::Box::builder().orientation(gtk::Orientation::Vertical).css_classes(["tools", "numbers"]).build();
    let popover = gtk::Popover::builder().child(&all).build();
    let add = |label: &str, choose: Box<dyn Fn(&mut Playback)>| {
        let button = gtk::Button::builder().css_classes(["flat"]).child(&left(label, &[])).build();
        let popover = popover.downgrade();
        button.connect_clicked(move |_| {
            if let Some(popover) = popover.upgrade() {
                popover.popdown();
            }
            app().with(|p, _| {
                choose(p);
                Ok(())
            });
        });
        all.append(&button);
    };
    for minutes in [10, 15, 30, 45, 60] {
        add(&format!("{minutes} minutes"), Box::new(move |p| p.set_sleep(Some(Sleep::Time(minutes as f64 * 60_000.0)))));
    }
    add("End of chapter", Box::new(|p| p.sleep_at_chapter_end()));
    add("Off", Box::new(|p| p.set_sleep(None)));
    popover
}

pub fn menu_item(label: &str, action: &str, audio_id: &str) -> gio::MenuItem {
    let item = gio::MenuItem::new(Some(label), None);
    item.set_action_and_target_value(Some(action), Some(&audio_id.to_variant()));
    item
}
