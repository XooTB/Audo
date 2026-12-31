//! Drives the real window through a list of steps, on a display nobody sees.
//! With AUDO_SHOTS set to a folder, it leaves a picture of every screen there.

use crate::common::{Folder, Make};
use crate::{App, app, application, dialogs};
use adw::prelude::*;
use gtk::{gdk, gio, glib, gsk};
use std::process::Command;
use std::rc::Rc;
use std::time::{Duration, Instant};

/// Runs one step function in a process of its own, with a display, a message bus and folders of its own.
fn in_window(name: &str, dir: &Folder, steps: impl AsyncFnOnce(Rc<App>) + 'static) {
    in_window_as(name, "", dir, steps);
}

/// `role` tells apart several windows of one test.
fn in_window_as(name: &str, role: &str, dir: &Folder, steps: impl AsyncFnOnce(Rc<App>) + 'static) {
    if std::env::var("AUDO_UI_TEST").as_deref() == Ok(name) {
        // GTK would carry on after a failed step.
        std::panic::set_hook(Box::new(|panic| {
            eprintln!("{panic}\n{}", std::backtrace::Backtrace::capture());
            std::process::exit(1);
        }));
        let gtk = application();
        let failed = Rc::new(std::cell::Cell::new(true));
        let steps = std::cell::Cell::new(Some(steps));
        let ok = failed.clone();
        gtk.connect_activate(move |_| {
            let (steps, ok) = (steps.take().unwrap(), ok.clone());
            // They stand still on a display nobody looks at, half-way through a fade.
            gtk::Settings::default().unwrap().set_gtk_enable_animations(false);
            glib::spawn_future_local(async move {
                steps(app()).await;
                ok.set(false);
                app().window.close(); // the last thing it does
            });
        });
        glib::timeout_add_seconds_local_once(30, || panic!("the steps never finished"));
        gtk.run_with_args::<&str>(&[]);
        assert!(!failed.get());
        return;
    }
    let display = format!(":{}{}", std::process::id(), role.len());
    let socket = dir.0.join("display");
    let mut server =
        Command::new("gtk4-broadwayd").arg("--unixsocket").arg(&socket).arg(&display).spawn().expect("GTK's test display");
    std::thread::sleep(Duration::from_millis(300));
    let mut test = Command::new("dbus-run-session");
    test.arg("--").arg(std::env::current_exe().unwrap()).args([name, "--nocapture", "--include-ignored"]);
    test.envs([
        ("AUDO_UI_TEST", name),
        ("AUDO_ROLE", role),
        ("GDK_BACKEND", "broadway"),
        ("BROADWAY_DISPLAY", &display),
        ("AUDO_AO", "null"),
        ("AUDO_KEYCHAIN", "file"),
    ]);
    test.envs([
        ("ADW_DISABLE_PORTAL", "1"),
        ("GDK_DEBUG", "no-portals"),
        ("GIO_USE_VFS", "local"),
        ("GSETTINGS_BACKEND", "memory"),
        ("G_DEBUG", "fatal-criticals"),
    ]);
    if std::env::var_os("ADW_DEBUG_COLOR_SCHEME").is_none() {
        test.env("ADW_DEBUG_COLOR_SCHEME", "prefer-light");
    }
    for (key, sub) in [("XDG_DATA_HOME", "data"), ("XDG_CACHE_HOME", "cache"), ("XDG_CONFIG_HOME", "config")] {
        test.env(key, dir.0.join(sub));
    }
    let ok = test.env_remove("WAYLAND_DISPLAY").env_remove("DISPLAY").status().unwrap().success();
    let _ = server.kill();
    let _ = server.wait();
    assert!(ok, "{name} failed, see above");
}

async fn wait(ms: u64) {
    glib::timeout_future(Duration::from_millis(ms)).await;
}

async fn until(what: &str, done: impl Fn() -> bool) {
    let start = Instant::now();
    while !done() {
        assert!(start.elapsed() < Duration::from_secs(10), "waited for: {what}");
        wait(20).await;
    }
}

async fn shot(name: &str) {
    let Some(folder) = std::env::var_os("AUDO_SHOTS") else { return };
    wait(400).await;
    let window = &app().window;
    let (width, height) = (window.width(), window.height());
    let picture = gtk::WidgetPaintable::new(Some(window));
    let start = Instant::now();
    let node = loop {
        let snapshot = gtk::Snapshot::new();
        picture.snapshot(&snapshot, width as f64, height as f64);
        if let Some(node) = snapshot.to_node() {
            break node;
        }
        assert!(start.elapsed() < Duration::from_secs(5), "nothing is drawn, {width}x{height}");
        window.queue_draw();
        wait(50).await;
    };
    let renderer = gsk::CairoRenderer::new();
    renderer.realize_for_display(&gdk::Display::default().unwrap()).unwrap();
    std::fs::create_dir_all(&folder).unwrap();
    renderer.render_texture(node, None).save_to_png(std::path::Path::new(&folder).join(format!("{name}.png"))).unwrap();
    renderer.unrealize();
}

fn act(action: &str) {
    WidgetExt::activate_action(&app().window, &format!("app.{action}"), None).unwrap();
}

fn act_on(action: &str, book: &str) {
    WidgetExt::activate_action(&app().window, &format!("app.{action}"), Some(&book.to_variant())).unwrap();
}

/// Whether the widget itself wants this key.
fn press(widget: &impl IsA<gtk::Widget>, key: gdk::Key) -> bool {
    use glib::translate::IntoGlib;
    let controllers = widget.observe_controllers();
    let mut keys = controllers.iter::<glib::Object>().flatten().filter_map(|c| c.downcast::<gtk::EventControllerKey>().ok());
    keys.any(|c| c.emit_by_name::<bool>("key-pressed", &[&key.into_glib(), &0u32, &gdk::ModifierType::empty()]))
}

/// The first visible label with this text.
fn find(text: &str) -> Option<gtk::Widget> {
    find_in(app().window.upcast_ref(), text)
}

fn find_in(widget: &gtk::Widget, text: &str) -> Option<gtk::Widget> {
    fn look(widget: &gtk::Widget, text: &str) -> Option<gtk::Widget> {
        if !widget.is_mapped() {
            return None;
        }
        if widget.downcast_ref::<gtk::Label>().is_some_and(|l| l.label() == text) {
            return Some(widget.clone());
        }
        let mut child = widget.first_child();
        while let Some(c) = child {
            if let Some(found) = look(&c, text) {
                return Some(found);
            }
            child = c.next_sibling();
        }
        None
    }
    look(widget, text)
}

fn see(text: &str) {
    assert!(find(text).is_some(), "“{text}” is not on the screen");
}

#[test]
fn walkthrough() {
    let dir = Folder::new();
    if std::env::var_os("AUDO_UI_TEST").is_none() {
        let chapters = [(0.0, "Opening"), (60.0, "The Middle"), (150.0, "The End")];
        for (i, (title, author, reader)) in [
            ("Emma", "Jane Austen", "Juliet Stevenson"),
            ("Dune", "Frank Herbert", "Simon Vance"),
            ("The Hobbit", "J.R.R. Tolkien", "Rob Inglis"),
        ]
        .into_iter()
        .enumerate()
        {
            let tags = [("title", title), ("artist", author), ("composer", reader)];
            let make = Make {
                seconds: 240.0,
                tags: &tags,
                chapters: &chapters,
                cover: i != 1,
                args: &["-c:a", "aac", "-b:a", "32k"],
                tone: i as u32,
            };
            make.to(&dir.path(&format!("books/{title}.m4b")));
        }
    }
    // The inner process has folders of its own, so it is told where the books are.
    let books = std::env::var("AUDO_MADE_BOOKS").unwrap_or_else(|_| dir.0.join("books").to_str().unwrap().into());
    unsafe { std::env::set_var("AUDO_MADE_BOOKS", &books) }; // only read by the process started next
    in_window("walkthrough", &dir, async move |app| {
        until("the welcome", || find("Your audiobooks, on every device").is_some()).await;
        assert!(app.lookup_allowed());
        let lookup = find("Look up missing authors and covers at Open Library. It then sees which books those are.");
        let lookup = lookup.unwrap().ancestor(gtk::CheckButton::static_type()).and_downcast::<gtk::CheckButton>().unwrap();
        assert!(lookup.is_active());
        lookup.set_active(false);
        assert!(!app.lookup_allowed());
        lookup.set_active(true);
        assert!(app.lookup_allowed());
        shot("1-welcome").await;

        app.lib.add_folder(books.as_ref()).unwrap();
        app.rescan();
        until("the books", || app.entries.borrow().len() == 3 && !app.scanning()).await;
        until("the grid", || find("The Hobbit").is_some()).await;
        see("Frank Herbert");
        shot("2-library").await;

        app.library.search.set_text("tolk");
        until("the search", || find("Emma").is_none() && find("The Hobbit").is_some()).await;
        app.library.search.set_text("nobody");
        until("no match", || find("Nothing found").is_some()).await;
        shot("3-no-match").await;
        app.library.search.set_text("");

        // The menu of a book, without a mouse.
        app.library.focus_books();
        assert!(press(&app.library.grid, gdk::Key::Menu));
        until("the menu", || find("Mark as Finished").is_some()).await;
        assert!(!press(&app.library.grid, gdk::Key::F10));
        let menu = find("Mark as Finished").unwrap().ancestor(gtk::PopoverMenu::static_type()).unwrap();
        menu.downcast::<gtk::PopoverMenu>().unwrap().popdown();

        let emma = app.entries.borrow().iter().find(|e| e.title == "Emma").unwrap().clone();
        app.open(&emma, true);
        until("the player", || find("Jane Austen, read by Juliet Stevenson").is_some()).await;
        act("play");
        until("playing", || app.playback.borrow().position() > 300).await;
        act("next-chapter");
        until("the next chapter", || app.playback.borrow().position() > 60_300).await;
        for _ in 0..5 {
            act("faster");
        }
        act("bookmark");
        see("1.25×");
        shot("4-player").await;
        act("forward");
        act("play");
        assert!(!app.playback.borrow().playing());
        let place = app.playback.borrow().position();
        assert!((90_000..100_000).contains(&place), "{place}");
        let book = app.lib.book(&emma.audio_id).unwrap();
        assert_eq!(app.lib.bookmarks(&book).unwrap().len(), 1);

        // Back in the library, everything knows about it.
        act("search");
        app.refresh();
        until("the section", || find("Listening").is_some()).await;
        until("the bar", || find("The Middle, 2 min left").is_some()).await;
        shot("5-listening").await;

        app.lib.add_shelf("Classics").unwrap();
        app.lib.put_on_shelf(&emma.audio_id, &app.lib.shelves().unwrap()[0].id, true).unwrap();
        act_on("finished", &emma.audio_id);
        until("finished", || find("Finished").is_some() && find("Classics").is_some()).await;
        shot("6-shelves").await;
        assert!(app.lib.is_finished(&emma.audio_id).unwrap());

        // The way media keys and the desktop's own controls do it.
        let bus = gio::bus_get_future(gio::BusType::Session).await.unwrap();
        let call = async |interface: &str, method: &str, arguments: Option<glib::Variant>| {
            let name = "org.mpris.MediaPlayer2.audo";
            let flags = gio::DBusCallFlags::NONE;
            bus.call_future(Some(name), "/org/mpris/MediaPlayer2", interface, method, arguments.as_ref(), None, flags, 3000)
                .await
                .unwrap()
        };
        const PLAYER: &str = "org.mpris.MediaPlayer2.Player";
        call(PLAYER, "PlayPause", None).await;
        assert!(app.playback.borrow().playing());
        let all = call("org.freedesktop.DBus.Properties", "GetAll", Some((PLAYER,).to_variant())).await.print(true);
        for part in ["'Playing'", "'Emma'", "'Jane Austen'", "'The Middle'", "'Rate': <1.25>", "playing-"] {
            assert!(all.contains(part), "{part} is missing in {all}");
        }
        call(PLAYER, "Seek", Some((-10_000_000i64,).to_variant())).await;
        call(PLAYER, "Pause", None).await;
        let place = app.playback.borrow().position();
        assert!(!app.playback.borrow().playing() && (80_000..88_000).contains(&place), "{place}");

        assert!(press(&app.library.grid, gdk::Key::space));
        assert!(app.playback.borrow().playing());
        assert!(press(&app.library.grid, gdk::Key::space));
        assert!(!app.playback.borrow().playing());

        // Volume: keys, the desktop's controls, and both sliders show the same.
        let volume = || app.playback.borrow().volume();
        assert!(press(&app.window, gdk::Key::minus) && press(&app.window, gdk::Key::minus));
        assert_eq!(volume(), 90.0);
        let slider = &app.library.bar.volume.all;
        until("the slider after a key", || slider.width() > 120).await;
        shot("6-volume").await;
        until("the slider to close", || slider.width() < 70).await;
        slider.set_state_flags(gtk::StateFlags::PRELIGHT, false);
        until("the slider under the pointer", || slider.width() > 120).await;
        slider.unset_state_flags(gtk::StateFlags::PRELIGHT);
        until("the slider to close again", || slider.width() < 70).await;
        assert!(press(&app.window, gdk::Key::m));
        assert_eq!(volume(), 0.0);
        assert!(press(&app.window, gdk::Key::m));
        assert!(!press(&app.window, gdk::Key::Down), "arrows walk through the library");
        act("show-player");
        assert!(press(&app.window, gdk::Key::Down));
        assert_eq!(volume(), 85.0);
        let half = Some((PLAYER, "Volume", 0.5.to_variant()).to_variant());
        call("org.freedesktop.DBus.Properties", "Set", half).await;
        assert_eq!((volume(), app.player.volume.shown(), app.library.bar.volume.shown()), (50.0, 50.0, 50.0));
        act("search");

        act("stats");
        until("the statistics", || find("The last 30 days").is_some()).await;
        shot("7-statistics").await;
        act("search");

        dialogs::preferences();
        until("settings", || find(&books).is_some()).await;
        shot("8-settings").await;
        assert!(!press(&app.window, gdk::Key::n), "keys do nothing behind a dialog");
        app.window.visible_dialog().unwrap().force_close();

        // As narrow as a phone.
        app.window.unmaximize();
        app.window.set_default_size(400, 780);
        until("narrow", || app.window.has_css_class("narrow")).await;
        wait(1000).await;
        shot("9-narrow-library").await;
        act("show-player");
        shot("10-narrow-player").await;
    });
}

/// The entry with this title, on a page that can be seen.
fn field(title: &str) -> adw::EntryRow {
    let label = find(title).unwrap_or_else(|| panic!("no field “{title}”"));
    label.ancestor(adw::EntryRow::static_type()).unwrap().downcast().unwrap()
}

/// Clicks what has this text on it.
fn click(text: &str) {
    let label = find(text).unwrap_or_else(|| panic!("“{text}” is not on the screen"));
    if let Some(row) = label.ancestor(gtk::ListBoxRow::static_type()) {
        row.downcast::<gtk::ListBoxRow>().unwrap().emit_activate();
    } else {
        label.ancestor(gtk::Button::static_type()).unwrap().downcast::<gtk::Button>().unwrap().emit_clicked();
    }
}

/// Stands in for Open Library, which knows one Emma.
fn open_library() -> String {
    use std::io::{Read, Write};
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let address = format!("http://{}", listener.local_addr().unwrap());
    let pixels = glib::Bytes::from_owned([30u8, 90, 200].repeat(80 * 80));
    let cover = gdk::MemoryTexture::new(80, 80, gdk::MemoryFormat::R8g8b8, &pixels, 240).save_to_png_bytes();
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            let (mut stream, mut start) = (stream.unwrap(), [0; 2048]);
            let n = stream.read(&mut start).unwrap();
            let body: &[u8] = match String::from_utf8_lossy(&start[..n]) {
                s if s.starts_with("GET /search.json?title=Emma&") => {
                    br#"{"docs":[{"title":"Emma","author_name":["Jane Austen"],"cover_i":7}]}"#
                }
                s if s.starts_with("GET /b/id/7-L.jpg") => &cover,
                _ => br#"{"docs":[]}"#,
            };
            let head = format!("HTTP/1.1 200 OK\r\ncontent-length: {}\r\nconnection: close\r\n\r\n", body.len());
            stream.write_all(&[head.as_bytes(), body].concat()).unwrap();
        }
    });
    address
}

#[test]
fn missing_details() {
    let dir = Folder::new();
    if std::env::var_os("AUDO_UI_TEST").is_none() {
        let books = dir.0.join("books");
        for (n, title) in ["Emma", "Track 01"].into_iter().enumerate() {
            let make =
                Make { seconds: 30.0, tone: n as u32, tags: &[("title", title)], args: &["-c:a", "aac"], ..Default::default() };
            make.to(&dir.path(&format!("books/{title}.m4b")));
        }
        unsafe { std::env::set_var("AUDO_MADE_BOOKS", &books) }; // only read by the process started next
    } else {
        unsafe { std::env::set_var("AUDO_LOOKUP", open_library()) }; // nothing else runs yet
    }
    let books = std::env::var("AUDO_MADE_BOOKS").unwrap();
    in_window("missing_details", &dir, async move |app| {
        app.lib.add_folder(books.as_ref()).unwrap();
        app.rescan();
        until("the books", || app.entries.borrow().len() == 2 && !app.scanning()).await;
        let entry = |title: &str| app.entries.borrow().iter().find(|e| e.title == title).cloned();

        app.allow_lookup(false);
        app.open(&entry("Emma").unwrap(), true);
        wait(500).await;
        assert!(find("Jane Austen").is_none(), "it wasn't allowed");
        app.open(&entry("Track 01").unwrap(), true);
        app.allow_lookup(true);
        app.open(&entry("Emma").unwrap(), true);
        app.play();
        until("the author", || find("Jane Austen").is_some()).await;
        until("the cover", || crate::covers::known(&entry("Emma").unwrap().audio_id).flatten().is_some()).await;
        assert!(app.playback.borrow().playing());
        shot("1-found").await;

        // What is wrong or can't be found is written by hand, while it plays.
        let track = entry("Track 01").unwrap();
        app.open(&track, true);
        app.play();
        dialogs::edit_details(&track.audio_id);
        until("the dialog", || find("Edit details").is_some()).await;
        assert_eq!(field("Title").text(), "Track 01");
        field("Title").set_text("The Hobbit");
        field("Author").set_text("J.R.R. Tolkien");
        shot("2-edit").await;
        click("Save");
        until("the new title", || find("The Hobbit").is_some() && find("J.R.R. Tolkien").is_some()).await;
        assert!(app.playback.borrow().playing());
        assert!(entry("The Hobbit").is_some() && entry("Track 01").is_none());
    });
}

/// Two copies of the app, each with its own files, account settings and window, and a real server.
#[test]
fn two_copies_stay_in_step() {
    let role = std::env::var("AUDO_ROLE").unwrap_or_default();
    if role.is_empty() {
        let dir = Folder::new();
        let chapters = [(0.0, "Opening"), (60.0, "The Middle"), (150.0, "The End")];
        let tags = [("title", "Emma"), ("artist", "Jane Austen"), ("composer", "Juliet Stevenson")];
        for (name, codec) in [("first/books/emma.m4b", "aac"), ("second/books/emma/all.mp3", "libmp3lame")] {
            let args = ["-c:a", codec, "-b:a", "32k"];
            Make { seconds: 240.0, tags: &tags, chapters: &chapters, args: &args, ..Default::default() }.to(&dir.path(name));
        }
        let cloud = crate::cloud::cloud(&dir.path("server.db"), "127.0.0.1:0", false);
        std::fs::write(dir.path("address"), cloud.server.address()).unwrap();
        std::thread::scope(|s| {
            for role in ["first", "second"] {
                let own = Folder(dir.0.join(role));
                s.spawn(move || in_window_as("two_copies_stay_in_step", role, &own, async |_| ()));
            }
            // Passes on the code from the mail.
            for _ in 0..200 {
                std::thread::sleep(Duration::from_millis(100));
                if let Some(mail) = cloud.mails.lock().unwrap().first() {
                    std::fs::write(dir.path("code.new"), &mail["Your code is ".len()..][..9]).unwrap();
                    std::fs::rename(dir.path("code.new"), dir.path("code")).unwrap();
                    break;
                }
            }
        });
        let who = cloud.server.sign_in("ann@example.org", "correct horse", "a check").unwrap();
        let account = audo_core::Account { server: cloud.server.clone(), token: who.token, person: who.account };
        let all = account.export().unwrap().replace(' ', "");
        assert!((200..=202).any(|s| all.contains(&format!("\"position_ms\":{s}"))), "{all}");
        return;
    }
    // The folder both share is above the one of this copy.
    let own = std::path::PathBuf::from(std::env::var("XDG_DATA_HOME").unwrap()).parent().unwrap().to_path_buf();
    let both = own.parent().unwrap().to_path_buf();
    let nothing = Folder(own.join("unused"));
    let first = role == "first";
    in_window_as("two_copies_stay_in_step", &role, &nothing, async move |app| {
        let say = |what: &str| std::fs::write(both.join(what), "").unwrap();
        let hear = async |what: &str| until(what, || both.join(what).exists()).await;
        let position = || app.playback.borrow().position();
        let playing = || app.playback.borrow().playing();
        app.lib.add_folder(&own.join("books")).unwrap();
        app.rescan();
        until("the book", || app.entries.borrow().len() == 1 && !app.scanning()).await;
        let emma = app.entries.borrow()[0].clone();
        app.open(&emma, true);
        dialogs::preferences();
        until("settings", || find("Sign In or Create Account").is_some()).await;
        click("Sign In or Create Account");
        until("the form", || find("Password").is_some()).await;
        let address = std::fs::read_to_string(both.join("address")).unwrap();
        field("Server address").set_text(&address);
        field("Email address").set_text("ann@example.org");

        if first {
            shot("sync-1-sign-in").await;
            click("Create Account or Reset Password…");
            until("the second form", || find("Send Code").is_some()).await;
            wait(200).await;
            click("Send Code");
            hear("code").await;
            until("the code field", || find("Code from the email").is_some()).await;
            field("Code from the email").set_text(&std::fs::read_to_string(both.join("code")).unwrap());
            field("New password, at least 8 characters").set_text("short");
            click("Continue");
            until("the refusal", || find("The password needs at least 8 characters").is_some()).await;
            shot("sync-2-code").await;
            field("New password, at least 8 characters").set_text("correct horse");
            click("Continue");
            until("the account", || app.account().is_some()).await;
            app.play();
            until("sound", || position() > 0).await;
            act("next-chapter");
            act("bookmark");
            until("the next chapter", || position() > 60_500).await;
            app.sync();
            until("the server", || !app.lib.has_unsent().unwrap()).await;
            say("first-plays");

            // Play is pressed on the other one. This one stops by itself, long before its next turn.
            hear("second-plays").await;
            let start = Instant::now();
            until("silence", || !playing()).await;
            assert!(start.elapsed() < Duration::from_secs(2), "{:?}", start.elapsed());
            until("the message", || find("Playing on another device").is_some()).await;
            say("first-stopped");

            // Nothing plays here, so the place follows.
            hear("second-stopped").await;
            app.sync();
            until("the place", || position().abs_diff(160_000) < 3000).await;
            shot("sync-3-followed").await;

            // A place picked by hand isn't taken away. There is a button instead.
            app.with(|p, lib| p.seek(lib, 10_000));
            say("first-picked");
            hear("second-went-on").await;
            app.sync();
            until("the offer", || find("Jump to The End").is_some()).await;
            assert!(position().abs_diff(10_000) < 1500);
            shot("sync-4-offer").await;
            click("Jump to The End");
            until("the jump", || position() > 160_000).await;
            say("first-jumped");
            hear("removed").await;
            app.sync();
            until("being signed out", || app.account().is_none()).await;
            assert!(!app.lib.sessions(&emma.audio_id).unwrap().is_empty());
            assert!(!own.join("data/dev.audo.Audo/token").exists());
        } else {
            hear("first-plays").await;
            field("Password").set_text("wrong horse");
            click("Sign In");
            until("the refusal", || find("The email address or the password is wrong").is_some()).await;
            field("Password").set_text("correct horse");
            click("Sign In");
            until("the account", || app.account().is_some()).await;
            assert_eq!(
                std::os::unix::fs::PermissionsExt::mode(&own.join("data/dev.audo.Audo/token").metadata().unwrap().permissions())
                    & 0o777,
                0o600
            );
            // It opened at the start, and now goes to where the first one is by now.
            until("the place", || (60_500..80_000).contains(&position())).await;
            let bookmarks = || app.lib.bookmarks(app.playback.borrow().book().unwrap()).unwrap().len();
            assert_eq!(bookmarks(), 1);
            let start = Instant::now();
            act("play");
            until("playing", playing).await;
            assert!(start.elapsed() < Duration::from_millis(500), "{:?}", start.elapsed());
            say("second-plays");
            hear("first-stopped").await;
            app.with(|p, lib| p.seek(lib, 160_000));
            wait(300).await;
            act("play");
            assert!(!playing());
            app.sync();
            until("the server", || !app.lib.has_unsent().unwrap()).await;
            say("second-stopped");
            hear("first-picked").await;
            app.play();
            until("playing", playing).await;
            app.with(|p, lib| p.seek(lib, 165_000)); // it had gone to the picked place
            wait(500).await;
            app.toggle();
            app.sync();
            until("the server", || !app.lib.has_unsent().unwrap()).await;
            say("second-went-on");
            hear("first-jumped").await;

            dialogs::preferences();
            until("settings", || find("ann@example.org").is_some()).await;
            shot("sync-5-settings").await;
            click("ann@example.org");
            until("the devices", || find("This device").is_some() && find("Devices").is_some()).await;
            shot("sync-6-account").await;
            // The first of the two buttons with this name is the one that signs out this device.
            let other = find("Devices").unwrap().ancestor(adw::PreferencesGroup::static_type()).unwrap();
            let button = find_in(&other, "Sign Out").unwrap().ancestor(gtk::Button::static_type()).unwrap();
            button.downcast::<gtk::Button>().unwrap().emit_clicked();
            until("one device", || find_in(&other, "Sign Out").is_none()).await;
            say("removed");
            // Closing the window while it plays still tells the server where it was.
            until("no dialog", || app.window.visible_dialog().is_none() || app.window.visible_dialog().unwrap().close()).await;
            app.play();
            until("playing", playing).await;
            app.with(|p, lib| p.seek(lib, 200_000));
        }
    });
    std::mem::forget(nothing);
}

/// Pictures of a real library: AUDO_BOOKS=folder AUDO_SHOTS=folder cargo test tour -- --ignored
#[test]
#[ignore = "needs a folder with audiobooks"]
fn tour() {
    let dir = Folder::new();
    let books = std::env::var("AUDO_BOOKS").expect("AUDO_BOOKS");
    in_window("tour", &dir, async move |app| {
        app.lib.add_folder(books.as_ref()).unwrap();
        app.rescan();
        until("the first books", || !app.entries.borrow().is_empty() && !app.scanning()).await;
        // The test display is small, but a window may ask for more: AUDO_SIZE=1900x1040
        if let Some((w, h)) = std::env::var("AUDO_SIZE").ok().as_deref().and_then(|s| s.split_once('x')) {
            app.window.set_size_request(w.parse().unwrap(), h.parse().unwrap());
        }
        wait(2500).await;
        shot("library").await;
        let pick: Vec<_> = app.entries.borrow().iter().step_by(9).take(6).cloned().collect();
        for (i, entry) in pick.iter().enumerate() {
            app.open(entry, true);
            app.with(|p, lib| {
                p.play(lib)?;
                p.seek(lib, entry.duration_ms / (i as u64 + 2))
            });
            wait(700).await;
            shot(&format!("player-{i}")).await;
        }
        act("play");
        act("search");
        app.refresh();
        app.library.focus_books();
        wait(500).await;
        shot("library-listening").await;
        app.window.set_size_request(360, 300);
        app.window.set_default_size(400, 780);
        until("narrow", || app.window.has_css_class("narrow")).await;
        wait(1000).await;
        shot("narrow-library").await;
        act("show-player");
        wait(500).await;
        shot("narrow-player").await;
    });
}

/// How long people wait, against the targets in DESIGN.md. Only means something with --release:
/// AUDO_BOOKS=folder cargo test --release speed_targets -- --ignored --nocapture
#[test]
#[ignore = "needs a folder with 1,000 books"]
fn speed_targets() {
    let dir = Folder::new();
    let books = std::env::var("AUDO_BOOKS").expect("AUDO_BOOKS");
    if std::env::var_os("AUDO_UI_TEST").is_none() {
        // As on any day but the first: the library is there.
        std::fs::create_dir_all(dir.0.join("data/dev.audo.Audo")).unwrap();
        let mut lib = audo_core::Library::open(&dir.0.join("data/dev.audo.Audo/library.db")).unwrap();
        lib.add_folder(books.as_ref()).unwrap();
        lib.rescan().unwrap();
    }
    in_window("speed_targets", &dir, async move |app| {
        let since_start = || {
            let ticks = |stat: &str| stat.rsplit(')').next().unwrap().split(' ').nth(20).unwrap().parse::<f64>().unwrap() / 100.0;
            let up: f64 = std::fs::read_to_string("/proc/uptime").unwrap().split(' ').next().unwrap().parse().unwrap();
            up - ticks(&std::fs::read_to_string("/proc/self/stat").unwrap())
        };
        assert!(!app.entries.borrow().is_empty() && app.library.page.is_mapped());
        println!("open with {} books: {:.2} s after the process began", app.entries.borrow().len(), since_start());
        until("the rescan", || !app.scanning()).await;

        // Runs after the app's own handler, so when the results are in.
        let answered = std::rc::Rc::new(std::cell::Cell::new(false));
        let tell = answered.clone();
        app.library.search.connect_search_changed(move |_| tell.set(true));
        let mut worst = Duration::ZERO;
        for text in ["t", "ti", "titl", "title 0", "title 01", "title 012", "author 1", "", "zzz", ""] {
            let start = Instant::now();
            app.library.search.set_text(text);
            while !answered.replace(false) {
                glib::timeout_future(Duration::ZERO).await;
            }
            worst = worst.max(start.elapsed());
            wait(10).await;
        }
        println!("search, worst key: {:.1} ms", worst.as_secs_f64() * 1000.0);

        let pick: Vec<_> = app.entries.borrow().iter().step_by(150).cloned().collect();
        for entry in pick {
            let start = Instant::now();
            app.open(&entry, true);
            let opened = start.elapsed();
            app.with(|p, lib| p.play(lib));
            until("sound", || app.playback.borrow().position() > 0).await;
            println!(
                "open {:.0} ms, with sound {:.0} ms: {}",
                opened.as_secs_f64() * 1000.0,
                start.elapsed().as_secs_f64() * 1000.0,
                entry.title
            );
        }
    });
}
