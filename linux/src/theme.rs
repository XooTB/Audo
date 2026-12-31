//! The look: ink on paper, big type on a strict grid, and one colour, taken from the cover.

use adw::prelude::*;
use audo_core::{Accent, NIGHT, PAPER, Rgb, contrast};
use gtk::{gdk, glib};
use std::cell::{Cell, OnceCell};

const FONT: &[u8] = include_bytes!("../assets/AdwaitaSans-Regular.ttf");

const RULES: &str = r#"
window, popover, dialog { font-family: "Adwaita Sans", sans-serif; }
.dim { color: var(--dim); }
.numbers { font-feature-settings: "tnum"; }

.sections { background: none; padding: 4px 12px; }
.sections row { background: none; padding: 5px 12px; min-height: 0; color: var(--dim); }
.sections row:hover, .sections row:selected { color: var(--ink); }
.sections row label.name { font-size: 24px; font-weight: 800; letter-spacing: -0.03em; }
.sections row label.count { font-size: 12px; font-weight: 500; margin-top: 4px; }
.sections row.shelf label.name { font-size: 17px; font-weight: 600; letter-spacing: -0.015em; }
.caption-top { font-size: 12px; font-weight: 600; color: var(--dim); padding: 24px 12px 6px 12px; }

gridview { background: none; padding: 12px 0; }
gridview child { background: none; padding: 10px 14px; border-radius: 0; }
gridview child:hover .art { opacity: 0.86; }
.art { background: var(--faint); }
.stand-in { font-size: 19px; font-weight: 800; letter-spacing: -0.02em; padding: 12px; }
.cell-title { font-weight: 700; letter-spacing: -0.01em; margin-top: 8px; }
.line trough, .line progress { min-height: 4px; border-radius: 0; border: none; }
.line trough { background: alpha(var(--ink), 0.18); }
.line progress { background: var(--accent-bg-color); }
gridview .line progress { background: var(--ink); }
gridview .line trough { background: var(--paper); }

.bar { border-top: 1px solid var(--rule); }
.bar .cell-title { margin-top: 0; }
.bar button.open { border-radius: 0; padding: 10px 16px; font-weight: inherit; }

.book-title { font-size: 44px; font-weight: 800; letter-spacing: -0.04em; line-height: 1.02; }
.book-title.long { font-size: 30px; letter-spacing: -0.03em; line-height: 1.08; }
.narrow .book-title { font-size: 28px; letter-spacing: -0.03em; }
.narrow .book-title.long { font-size: 21px; }
.byline { font-size: 15px; color: var(--dim); }
.chapter { font-size: 19px; font-weight: 700; letter-spacing: -0.015em; }

/* Everything takes a new book's colour in the same instant. */
button.play, scale.place highlight { transition: none; }
scale.place { padding: 8px 0; }
scale.place trough { min-height: 6px; border-radius: 0; background: var(--faint); }
scale.place highlight { min-height: 6px; border-radius: 0; background: var(--accent-bg-color); }
scale.place slider { min-width: 4px; min-height: 22px; border-radius: 0; margin: -8px 0; background: var(--ink); box-shadow: none; }

button.play { min-width: 76px; min-height: 76px; padding: 0; border-radius: 0; background: var(--accent-bg-color); color: var(--accent-fg-color); }
button.play:hover { background: color-mix(in srgb, var(--accent-bg-color) 88%, var(--ink)); }
button.play image { -gtk-icon-size: 32px; }
.bar button.play { min-width: 44px; min-height: 44px; }
.bar button.play image { -gtk-icon-size: 20px; }
button.skip { min-width: 60px; min-height: 76px; padding: 0; border-radius: 0; font-size: 19px; font-weight: 700; font-feature-settings: "tnum"; }

.tools button { border-radius: 0; font-weight: 600; }
.lists { border-top: 1px solid var(--rule); }
listview.chapters, .rows { background: none; }
listview.chapters row { padding: 9px 12px; border-radius: 0; border-bottom: 1px solid var(--rule); }
listview.chapters row:selected { background: var(--accent-bg-color); color: var(--accent-fg-color); }
listview.chapters row:selected .dim { color: inherit; }
.rows row { border-bottom: 1px solid var(--rule); }

.hero { font-size: 44px; font-weight: 800; letter-spacing: -0.04em; line-height: 1.02; }
.narrow .hero { font-size: 30px; }
.tile { padding: 0; }
.days { border-bottom: 1px solid var(--ink); }
.day { background: var(--ink); }
.big-number { font-size: 56px; font-weight: 800; letter-spacing: -0.04em; font-feature-settings: "tnum"; }
"#;

thread_local! {
    static PROVIDER: OnceCell<gtk::CssProvider> = const { OnceCell::new() };
    static ACCENT: Cell<Option<Accent>> = const { Cell::new(None) };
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

pub fn set_accent(accent: Option<Accent>) {
    if ACCENT.replace(accent) != accent {
        apply();
    }
}

fn apply() {
    let dark = adw::StyleManager::default().is_dark();
    let (paper, ink, dim, rule, faint) = match dark {
        true => (NIGHT, [242, 242, 242], [160, 160, 160], [44, 44, 44], [32, 32, 32]),
        false => (PAPER, [17, 17, 17], [98, 98, 98], [224, 224, 224], [238, 238, 238]),
    };
    let accent = ACCENT.get().map_or(ink, |a| if dark { a.dark } else { a.light });
    let on_accent = [PAPER, [0, 0, 0]].into_iter().max_by(|a, b| contrast(*a, accent).total_cmp(&contrast(*b, accent))).unwrap();
    let hex = |[r, g, b]: Rgb| format!("#{r:02x}{g:02x}{b:02x}");
    let mut css = String::from(":root {");
    for name in ["window", "view", "headerbar", "sidebar", "secondary-sidebar"] {
        css += &format!("--{name}-bg-color: {0}; --{name}-fg-color: {1}; --{name}-backdrop-color: {0};", hex(paper), hex(ink));
    }
    for (name, color) in [("paper", paper), ("ink", ink), ("dim", dim), ("rule", rule), ("faint", faint)] {
        css += &format!("--{name}: {};", hex(color));
    }
    css += &format!("--accent-bg-color: {0}; --accent-color: {0}; --accent-fg-color: {1}; }}", hex(accent), hex(on_accent));
    css += RULES;
    PROVIDER.with(|p| {
        if let Some(provider) = p.get() {
            provider.load_from_string(&css);
        }
    });
}
