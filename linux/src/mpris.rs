//! Media keys, headset buttons and the desktop's own player controls, through MPRIS.

use crate::{app, covers};
use gtk::glib::{self, Variant, VariantDict};
use gtk::prelude::*;
use gtk::{gdk, gio};
use std::cell::RefCell;

const PATH: &str = "/org/mpris/MediaPlayer2";
const PLAYER: &str = "org.mpris.MediaPlayer2.Player";
const INTERFACES: &str = r#"<node>
<interface name="org.mpris.MediaPlayer2">
  <method name="Raise"/><method name="Quit"/>
  <property name="CanQuit" type="b" access="read"/><property name="CanRaise" type="b" access="read"/>
  <property name="HasTrackList" type="b" access="read"/><property name="Identity" type="s" access="read"/>
  <property name="DesktopEntry" type="s" access="read"/>
  <property name="SupportedUriSchemes" type="as" access="read"/><property name="SupportedMimeTypes" type="as" access="read"/>
</interface>
<interface name="org.mpris.MediaPlayer2.Player">
  <method name="Next"/><method name="Previous"/><method name="Pause"/><method name="PlayPause"/><method name="Stop"/><method name="Play"/>
  <method name="Seek"><arg name="Offset" type="x" direction="in"/></method>
  <method name="SetPosition"><arg name="TrackId" type="o" direction="in"/><arg name="Position" type="x" direction="in"/></method>
  <method name="OpenUri"><arg name="Uri" type="s" direction="in"/></method>
  <signal name="Seeked"><arg name="Position" type="x"/></signal>
  <property name="PlaybackStatus" type="s" access="read"/><property name="Rate" type="d" access="readwrite"/>
  <property name="Metadata" type="a{sv}" access="read"/><property name="Volume" type="d" access="readwrite"/>
  <property name="Position" type="x" access="read"/>
  <property name="MinimumRate" type="d" access="read"/><property name="MaximumRate" type="d" access="read"/>
  <property name="CanGoNext" type="b" access="read"/><property name="CanGoPrevious" type="b" access="read"/>
  <property name="CanPlay" type="b" access="read"/><property name="CanPause" type="b" access="read"/>
  <property name="CanSeek" type="b" access="read"/><property name="CanControl" type="b" access="read"/>
</interface>
</node>"#;

thread_local! {
    static BUS: RefCell<Option<gio::DBusConnection>> = const { RefCell::new(None) };
    /// What the desktop was told last.
    static TOLD: RefCell<Option<Variant>> = const { RefCell::new(None) };
}

pub fn start() {
    let info = gio::DBusNodeInfo::for_xml(INTERFACES).expect("the interfaces are valid");
    gio::bus_own_name(
        gio::BusType::Session,
        "org.mpris.MediaPlayer2.audo",
        gio::BusNameOwnerFlags::NONE,
        move |bus, _| {
            for name in ["org.mpris.MediaPlayer2", PLAYER] {
                let interface = info.lookup_interface(name).unwrap();
                let object = bus
                    .register_object(PATH, &interface)
                    .method_call(|_, _, _, _, method, arguments, call| {
                        run(method, &arguments);
                        call.return_value(None);
                    })
                    .property(|_, _, _, _, name| property(name))
                    .set_property(|_, _, _, _, name, value| {
                        match (name, value.get::<f64>()) {
                            ("Rate", Some(speed)) if speed > 0.0 => app().with(|p, lib| p.set_speed(lib, speed)),
                            ("Volume", Some(volume)) => app().set_volume((volume * 100.0).max(0.0)),
                            _ => return false,
                        }
                        true
                    });
                if let Err(e) = object.build() {
                    eprintln!("media keys: {e}");
                }
            }
            BUS.replace(Some(bus));
        },
        |_, _| {},
        |_, _| {}, // no message bus, so no media keys
    );
}

fn run(method: &str, arguments: &Variant) {
    let app = app();
    let micros = |i: usize| arguments.child_value(i).get::<i64>().unwrap_or(0);
    match method {
        "Raise" => app.window.present(),
        "Quit" => app.window.close(),
        "Next" => app.with(|p, lib| p.skip_chapter(lib, true)),
        "Previous" => app.with(|p, lib| p.skip_chapter(lib, false)),
        "Pause" | "Stop" => app.with(|p, lib| p.pause(lib)),
        "Play" => app.play(),
        "PlayPause" => app.toggle(),
        "Seek" => app.with(|p, lib| p.skip(lib, micros(0) / 1000)),
        // A place in a book that is no longer open is out of date.
        "SetPosition" if arguments.child_value(0).str() == Some(&track()) && micros(1) >= 0 => {
            app.with(|p, lib| p.seek(lib, micros(1) as u64 / 1000));
        }
        _ => {}
    }
}

fn track() -> String {
    app()
        .playback
        .borrow()
        .book()
        .map_or("/org/mpris/MediaPlayer2/TrackList/NoTrack".into(), |b| format!("/dev/audo/{}", b.audio_id))
}

fn art_path(audio_id: &str) -> std::path::PathBuf {
    glib::user_cache_dir().join(crate::APP_ID).join(format!("playing-{audio_id}.png"))
}

/// Other programs can only show a cover from a file.
pub fn save_art(audio_id: &str, cover: &gdk::Texture) {
    let path = art_path(audio_id);
    for old in path.parent().and_then(|p| p.read_dir().ok()).into_iter().flatten().flatten() {
        if old.file_name().to_string_lossy().starts_with("playing-") {
            let _ = std::fs::remove_file(old.path());
        }
    }
    let _ = cover.save_to_png(path); // only a picture is missing without it
    changed();
}

fn metadata() -> Variant {
    let app = app();
    let playback = app.playback.borrow();
    let dict = VariantDict::new(None);
    let track = glib::variant::ObjectPath::try_from(track()).expect("made of letters and digits");
    dict.insert_value("mpris:trackid", &track.to_variant());
    if let Some(book) = playback.book() {
        dict.insert("mpris:length", book.duration_ms as i64 * 1000);
        dict.insert("xesam:title", &book.title);
        dict.insert("xesam:album", &book.chapters[book.chapter_at(playback.position())].title);
        dict.insert("xesam:artist", book.author.iter().cloned().collect::<Vec<String>>());
        let art = art_path(&book.audio_id);
        if covers::known(&book.audio_id).is_some() && art.exists() {
            dict.insert("mpris:artUrl", gio::File::for_path(art).uri().as_str());
        }
    }
    dict.end()
}

fn property(name: &str) -> Variant {
    let app = app();
    if name == "Metadata" {
        return metadata();
    }
    let playback = app.playback.borrow();
    match name {
        "Identity" => "Audo".to_variant(),
        "DesktopEntry" => crate::APP_ID.to_variant(),
        "SupportedUriSchemes" | "SupportedMimeTypes" => Vec::<String>::new().to_variant(),
        "HasTrackList" => false.to_variant(),
        "PlaybackStatus" => match (playback.book(), playback.playing()) {
            (None, _) => "Stopped",
            (_, true) => "Playing",
            (_, false) => "Paused",
        }
        .to_variant(),
        "Rate" => playback.speed().to_variant(),
        "MinimumRate" => 0.5.to_variant(),
        "MaximumRate" => 3.5.to_variant(),
        "Volume" => (playback.volume() / 100.0).to_variant(),
        "Position" => (playback.position() as i64 * 1000).to_variant(),
        "CanQuit" | "CanRaise" | "CanControl" => true.to_variant(),
        _ => playback.book().is_some().to_variant(), // CanPlay and the like
    }
}

/// Tells the desktop what is different now. The position isn't included, it asks for that.
pub fn changed() {
    let Some(bus) = BUS.with_borrow(|b| b.clone()) else { return };
    let dict = VariantDict::new(None);
    for name in ["PlaybackStatus", "Rate", "Volume", "Metadata", "CanGoNext", "CanGoPrevious", "CanPlay", "CanPause", "CanSeek"] {
        dict.insert_value(name, &property(name));
    }
    let now = dict.end();
    if TOLD.replace(Some(now.clone())).as_ref() != Some(&now) {
        let body = Variant::tuple_from_iter([PLAYER.to_variant(), now, Vec::<String>::new().to_variant()]);
        let _ = bus.emit_signal(None, PATH, "org.freedesktop.DBus.Properties", "PropertiesChanged", Some(&body));
    }
}

pub fn jumped(to_ms: u64) {
    if let Some(bus) = BUS.with_borrow(|b| b.clone()) {
        let _ = bus.emit_signal(None, PATH, PLAYER, "Seeked", Some(&(to_ms as i64 * 1000,).to_variant()));
    }
}
