//! The look: ink on paper, big type on a strict grid, and one calm field of colour, which
//! belongs to the open book.

use adw::prelude::*;
use audo_core::{Rgb, words_on};
use gtk::{gdk, glib};
use std::cell::{Cell, OnceCell};

const FONT: &[u8] = include_bytes!("../assets/AdwaitaSans-Regular.ttf");

const RULES: &str = r#"
window, popover, dialog { font-family: "Adwaita Sans", sans-serif; }
.dim { color: var(--dim); }
.numbers { font-feature-settings: "tnum"; }

/* The one field of colour. Inside it, ink and paper change places. */
.field { background: var(--field); color: var(--on-field);
         --ink: var(--on-field); --paper: var(--field); --dim: color-mix(in srgb, var(--on-field) 84%, var(--field));
         --rule: color-mix(in srgb, var(--on-field) 45%, var(--field)); }

/* Words that are chosen from, without boxes around them. */
.words button, .words toggle { background: none; box-shadow: none; border-radius: 0; padding: 0; min-height: 0; min-width: 0; color: var(--dim); }
.words button:hover, .words toggle:hover, .words button:checked, .words toggle:checked { color: var(--ink); }
.masthead { padding: 26px 24px 18px 32px; }
.masthead .words label.name { font-size: 34px; font-weight: 700; letter-spacing: -0.035em; }
.masthead .words label.count { font-size: 12px; font-weight: 600; margin-top: 6px; }
.narrow .masthead { padding: 18px 20px 10px 20px; }
.narrow .masthead .words label.name { font-size: 26px; }
.masthead entry { background: none; box-shadow: none; border-radius: 0; border-bottom: 2px solid var(--ink); padding: 0 2px; min-height: 32px; }
.masthead entry:focus-within { outline: none; border-bottom-color: var(--ink); }
.masthead dropdown > button, .masthead menubutton > button { background: none; box-shadow: none; font-weight: 600; }
.controls { margin-left: -20px; }
.narrow .notice { margin: 0 12px 4px 12px; }
.notice { margin: 0 24px 6px 24px; padding: 4px 8px; border-radius: 0; font-weight: 500; }
.notice label { text-decoration: underline; text-decoration-color: var(--dim); }

gridview { background: none; padding: 4px 18px 24px 18px; }
gridview child { background: none; padding: 14px; border-radius: 0; }
gridview child:hover .art { opacity: 0.88; }
.narrow gridview { padding: 4px 10px 20px 10px; }
.narrow gridview child { padding: 10px; }
.art { background: var(--faint); }
.stand-in { font-size: 20px; font-weight: 700; letter-spacing: -0.025em; padding: 14px; }
.cell-title { font-weight: 700; letter-spacing: -0.01em; margin-top: 10px; }
.line trough, .line progress { min-height: 5px; border-radius: 0; border: none; }
.line trough { background: color-mix(in srgb, var(--ink) 30%, var(--paper)); }
.line progress { background: var(--ink); }

/* Heard is solid, the rest are ticks. */
.ticks trough, scale.place trough { min-height: 12px; border: none; border-radius: 0; box-shadow: none; background: none;
  background-image: repeating-linear-gradient(to right, var(--ink) 0px, var(--ink) 1px, transparent 1px, transparent 4px); }
.ticks progress, scale.place highlight { min-height: 12px; border: none; border-radius: 0; background: var(--ink); }
scale.place { padding: 8px 0; }
scale.place highlight { transition: none; }
scale.place slider { min-width: 4px; min-height: 24px; border-radius: 0; margin: -6px 0; background: var(--ink); box-shadow: none; }

/* Closes late, so that the pointer may slip off for a moment. */
scale.level { padding: 8px 0; min-width: 0; opacity: 0; transition: min-width 200ms ease 400ms, opacity 200ms ease 400ms; }
.volume:hover scale.level, .volume.open scale.level, scale.level:focus-visible { min-width: 96px; opacity: 1; transition-delay: 0s; }
scale.level trough { min-height: 4px; border: none; border-radius: 0; box-shadow: none; background: color-mix(in srgb, var(--ink) 30%, transparent); }
scale.level highlight { min-height: 4px; border: none; border-radius: 0; background: var(--ink); }
scale.level slider { min-width: 4px; min-height: 16px; border-radius: 0; margin: -6px 0; background: var(--ink); box-shadow: none; }

button.play { min-width: 76px; min-height: 76px; padding: 0; border-radius: 999px; background: var(--ink); color: var(--paper); }
button.play:hover { background: color-mix(in srgb, var(--ink) 86%, var(--paper)); }
button.play image { -gtk-icon-size: 30px; }
button.skip { min-width: 56px; min-height: 56px; padding: 0; border-radius: 999px; font-size: 18px; font-weight: 700; letter-spacing: -0.02em; font-feature-settings: "tnum"; }

.bar .cell-title { margin-top: 0; font-size: 19px; letter-spacing: -0.02em; }
.bar button.open { border-radius: 0; padding: 0; font-weight: inherit; background: none; }
.bar .art { background: none; }
.bar button.play { min-width: 52px; min-height: 52px; }
.bar button.play image { -gtk-icon-size: 22px; }
.bar button.skip { min-width: 48px; min-height: 48px; font-size: 16px; }
.bar .volume { padding-left: 16px; background: var(--field); }
.player .volume { margin-right: -9px; }
.bar button.skip:last-child { margin-right: 20px; }
.narrow .bar button.play { margin-right: 24px; }

.player headerbar { background: none; box-shadow: none; }
.player headerbar button.back, .narrow .player headerbar { color: var(--on-field); }
.narrow .player headerbar { background: var(--field); }
.disc { background: var(--ink); border-radius: 9999px; }
.book-title { font-size: 48px; font-weight: 700; letter-spacing: -0.04em; line-height: 1.02; }
.book-title.long { font-size: 34px; letter-spacing: -0.035em; line-height: 1.06; }
.narrow .book-title { font-size: 32px; }
.narrow .book-title.long { font-size: 25px; }
.byline { font-size: 16px; font-weight: 600; }
.chapter { font-size: 20px; font-weight: 700; letter-spacing: -0.02em; }
.tools button { background: none; box-shadow: none; border-radius: 0; font-weight: 600; }
.beside button { padding-left: 0; padding-right: 0; }

.lists .words { margin-left: -17px; }
.lists .words toggle { font-size: 17px; font-weight: 700; letter-spacing: -0.02em; }
.lists .words separator { background: none; min-width: 0; margin: 0; }
listview.chapters, .rows { background: none; }
.lists scrolledwindow { margin-right: -18px; }
.lists listview.chapters, .lists .rows { padding-right: 18px; }
listview.chapters row { padding: 7px 0; border-radius: 0; background: none; color: var(--dim); }
listview.chapters row:hover, listview.chapters row:selected { color: var(--ink); }
listview.chapters row:selected { font-weight: 700; }
listview.chapters row:selected .dim { color: inherit; }
.rows row { padding: 0; }
.rows row > box.header { margin-left: 0; margin-right: 0; }

.hero { font-size: 48px; font-weight: 700; letter-spacing: -0.04em; line-height: 1.02; }
.narrow .hero { font-size: 32px; }
.tile { padding: 0; }
.days { border-bottom: 1px solid var(--ink); }
.day { background: var(--ink); }
.big-number { font-size: 64px; font-weight: 700; letter-spacing: -0.045em; font-feature-settings: "tnum"; }
"#;

thread_local! {
    static PROVIDER: OnceCell<gtk::CssProvider> = const { OnceCell::new() };
    static FIELD: Cell<Option<Rgb>> = const { Cell::new(None) };
}

pub fn start() {
    let Some(display) = gdk::Display::default() else { return };
    let provider = gtk::CssProvider::new();
    gtk::style_context_add_provider_for_display(&display, &provider, gtk::STYLE_PROVIDER_PRIORITY_APPLICATION);
    PROVIDER.with(|p| p.set(provider).unwrap());
    load_font();
    adw::StyleManager::default().connect_dark_notify(|_| apply());
    apply();
}

/// Uses the shipped typeface even where it isn't installed. Pango only takes fonts as files.
fn load_font() {
    let path = glib::user_cache_dir().join(crate::APP_ID).join("AdwaitaSans-Regular.ttf");
    if std::fs::metadata(&path).is_ok_and(|m| m.len() == FONT.len() as u64) || write_font(&path).is_ok() {
        let _ = pangocairo_map().add_font_file(&path); // without it, the system's own font is used
    }
}

fn write_font(path: &std::path::Path) -> std::io::Result<()> {
    std::fs::create_dir_all(path.parent().unwrap())?;
    std::fs::write(path, FONT)
}

fn pangocairo_map() -> pango::FontMap {
    gtk::Label::new(None).pango_context().font_map().expect("a label always has fonts")
}

/// The colour of the open book. None for a grey one.
pub fn set_field(color: Option<Rgb>) {
    if FIELD.replace(color) != color {
        apply();
    }
}

fn apply() {
    let dark = adw::StyleManager::default().is_dark();
    let [paper, ink, dim, rule, faint, card] = match dark {
        true => ["#161616", "#e6e5e3", "#9f9e9b", "#303030", "#242424", "#212121"],
        false => ["#e7e7e5", "#2a2929", "#5c5b5a", "#cfcfcc", "#d9d9d6", "#f1f1ef"],
    };
    let hex = |[r, g, b]: Rgb| format!("#{r:02x}{g:02x}{b:02x}");
    let mut css = String::from(":root {");
    for name in ["window", "view", "headerbar", "sidebar", "secondary-sidebar", "dialog"] {
        css += &format!("--{name}-bg-color: {paper}; --{name}-fg-color: {ink}; --{name}-backdrop-color: {paper};");
    }
    for (name, color) in [("paper", paper), ("ink", ink), ("dim", dim), ("rule", rule), ("faint", faint)] {
        css += &format!("--{name}: {color};");
    }
    css += &format!("--card-bg-color: {card}; --card-fg-color: {ink}; --popover-bg-color: {card}; --popover-fg-color: {ink};");
    css += &format!("--accent-bg-color: {ink}; --accent-color: {ink}; --accent-fg-color: {paper};");
    let field = FIELD.get().unwrap_or([74, 74, 73]);
    css += &format!("--field: {}; --on-field: {}; }}", hex(field), hex(words_on(field)));
    css += RULES;
    PROVIDER.with(|p| {
        if let Some(provider) = p.get() {
            provider.load_from_string(&css);
        }
    });
}
