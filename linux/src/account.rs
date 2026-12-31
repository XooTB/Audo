//! The account: signing in and out, the keychain, and when to exchange news with the server.
//! The network is only ever waited for on other threads.

use crate::playback::News;
use crate::{App, app, covers, dialogs};
use audo_core::{Account, Library, Problem, Server, SignedIn};
use gtk::{gio, glib};
use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::os::unix::fs::OpenOptionsExt;
use std::rc::Rc;
use std::time::{Duration, Instant};

/// Where people get an account, unless they name a server of their own.
// shortcut: set when building, until the public server has an address.
pub const SERVER: Option<&str> = option_env!("AUDO_SERVER");

/// How long pressing play waits for news at most.
const PATIENCE: Duration = Duration::from_millis(300);
const WHILE_PLAYING: Duration = Duration::from_secs(30);

#[derive(Default)]
pub struct Cloud {
    account: RefCell<Option<Account>>,
    syncing: Cell<bool>,
    again: Cell<bool>,
    soon: Cell<bool>,
    listening: Cell<bool>,
    /// Play was pressed and waits for news.
    starting: Cell<bool>,
    /// The window is closed, and only the last place is still being sent.
    pub leaving: Cell<bool>,
    /// When the server was last asked, and how that went.
    pub last: RefCell<Option<(Instant, Result<(), Problem>)>>,
}

/// Runs something that waits for the network on another thread.
pub async fn away<T: Send + 'static>(work: impl FnOnce() -> Result<T, Problem> + Send + 'static) -> Result<T, Problem> {
    gio::spawn_blocking(work).await.unwrap_or(Err(Problem::Offline))
}

fn library() -> Result<Library, Problem> {
    Ok(Library::open(&covers::db_path())?)
}

impl App {
    pub fn account(&self) -> Option<Account> {
        self.cloud.account.borrow().clone()
    }

    /// Gets the token of last time.
    pub fn restore_account(self: &Rc<Self>) {
        let Some(server) = self.lib.setting("server").and_then(|s| Server::new(&s).ok()) else { return };
        let app = self.clone();
        glib::spawn_future_local(async move {
            match gio::spawn_blocking(keychain::load).await.ok().flatten() {
                Some(token) => {
                    app.cloud.account.replace(app.lib.account(server, token));
                    app.sync();
                }
                None => app.toast("Sign in again to stay in step with your other devices"),
            }
        });
    }

    pub async fn signed_in(self: &Rc<Self>, server: Server, who: SignedIn) {
        // The open book belongs to whoever was signed in before.
        self.with(|p, lib| p.pause(lib));
        if let Err(e) = self.lib.signed_in(&who) {
            return self.check(Err(e));
        }
        let token = who.token.clone();
        let _ = gio::spawn_blocking(move || keychain::save(&token)).await;
        self.check(self.lib.set_setting("server", Some(server.address())));
        self.cloud.account.replace(Some(Account { server, token: who.token, person: who.account }));
        self.reopen();
        self.refresh();
        self.sync();
    }

    /// Forgets the token. What was listened to stays on this device.
    pub fn forget_account(&self) {
        self.cloud.account.replace(None);
        self.check(self.lib.set_setting("server", None));
        drop(gio::spawn_blocking(keychain::forget));
    }

    pub fn toggle(self: &Rc<Self>) {
        if self.cloud.starting.replace(false) {
            return; // changed their mind
        }
        let playing = self.playback.borrow().playing();
        match playing {
            true => self.with(|p, lib| p.pause(lib)),
            false => self.play(),
        }
    }

    /// Looks for a newer place first, but not for long.
    pub fn play(self: &Rc<Self>) {
        let useful = match &*self.cloud.last.borrow() {
            Some((when, Ok(()))) => when.elapsed() > Duration::from_secs(3),
            Some((when, Err(_))) => when.elapsed() > Duration::from_secs(60),
            None => true,
        };
        if self.playback.borrow().playing() || self.cloud.starting.get() {
            return;
        }
        if self.account().is_none() || !useful {
            self.with(|p, lib| p.play(lib));
            return self.sync();
        }
        self.cloud.starting.set(true);
        self.sync();
        let app = self.clone();
        glib::spawn_future_local(async move {
            let start = Instant::now();
            while app.cloud.syncing.get() && start.elapsed() < PATIENCE {
                glib::timeout_future(Duration::from_millis(5)).await;
            }
            if app.cloud.starting.replace(false) {
                app.with(|p, lib| p.play(lib));
                app.sync(); // so that the others stop
            }
        });
    }

    /// Exchanges news now, or right after the exchange that is going on.
    pub fn sync(self: &Rc<Self>) {
        if self.account().is_none() {
            return;
        }
        if self.cloud.syncing.replace(true) {
            return self.cloud.again.set(true);
        }
        let app = self.clone();
        glib::spawn_future_local(async move {
            while let Some(account) = app.account() {
                app.cloud.again.set(false);
                let of = account.clone();
                app.synced(&account, &away(move || library()?.sync(&of)).await);
                if !app.cloud.again.get() {
                    break;
                }
            }
            app.cloud.syncing.set(false);
        });
    }

    /// Before leaving, so that the other devices know the last place.
    pub async fn send_the_rest(self: &Rc<Self>) {
        self.with(|p, lib| p.pause(lib));
        self.sync();
        let start = Instant::now();
        while self.cloud.syncing.get() && start.elapsed() < Duration::from_secs(3) {
            glib::timeout_future(Duration::from_millis(20)).await;
        }
    }

    /// Call after anything that may have changed something. Waits a moment for more of it.
    pub fn sync_soon(&self) {
        if self.cloud.account.borrow().is_some() && self.lib.has_unsent().unwrap_or(false) && !self.cloud.soon.replace(true) {
            glib::timeout_add_local_once(Duration::from_millis(700), || {
                let app = app();
                app.cloud.soon.set(false);
                app.sync();
            });
        }
    }

    /// Call now and then while playing.
    pub fn sync_while_playing(self: &Rc<Self>) {
        if self.cloud.last.borrow().as_ref().is_none_or(|l| l.0.elapsed() > WHILE_PLAYING) {
            self.sync();
        }
        if self.cloud.listening.replace(true) {
            return;
        }
        let app = self.clone();
        glib::spawn_future_local(async move {
            while let Some(account) = app.account().filter(|_| app.playback.borrow().playing()) {
                let of = account.clone();
                match away(move || library()?.listen(&of)).await {
                    Err(_) => glib::timeout_future(Duration::from_secs(15)).await,
                    result => app.synced(&account, &result),
                }
            }
            app.cloud.listening.set(false);
        });
    }

    fn synced(self: &Rc<Self>, account: &Account, result: &Result<bool, Problem>) {
        if self.account().is_none_or(|now| now.token != account.token) {
            return; // signed out in the meantime, or someone else is here
        }
        let before = self.cloud.last.replace(Some((Instant::now(), result.clone().map(|_| ()))));
        match result {
            Ok(false) => {}
            Ok(true) => self.news(),
            Err(Problem::SignedOut) => {
                self.forget_account();
                self.toast("This device was signed out. Your history stays here");
            }
            Err(Problem::Offline) => {} // nothing to worry anyone with
            Err(e) if before.is_none_or(|b| b.1.as_ref() != Err(e)) => self.toast(&format!("Syncing stopped: {e}")),
            Err(_) => {}
        }
    }

    fn news(self: &Rc<Self>) {
        let mut news = News::Nothing;
        self.with(|p, lib| {
            news = p.news(lib)?;
            Ok(())
        });
        self.refresh();
        self.show_lists();
        match news {
            News::Nothing | News::Followed => {}
            News::TakenOver => self.toast("Playing on another device"),
            News::Offer(place) => {
                let playback = self.playback.borrow();
                let Some(book) = playback.book() else { return };
                let (id, chapter) = (book.audio_id.clone(), &book.chapters[book.chapter_at(place)].title);
                let toast = adw::Toast::builder().title("You listened on another device").use_markup(false).timeout(0);
                let toast = toast.button_label(format!("Jump to {}", dialogs::shorten(chapter, 24))).build();
                toast.connect_button_clicked(move |_| {
                    app().with(|p, lib| match p.book().is_some_and(|b| b.audio_id == id) {
                        true => p.seek(lib, place),
                        false => Ok(()),
                    });
                });
                self.show_toast(toast);
            }
        }
    }
}

/// The token's place: the system's keychain, or where there is none a file only this user can read.
/// It may ask the person to unlock it, so this waits, too.
mod keychain {
    use super::*;
    use libsecret::{COLLECTION_DEFAULT, Schema, SchemaAttributeType, SchemaFlags};

    const WHAT: [(&str, &str); 1] = [("for", "sync")];

    fn file() -> std::path::PathBuf {
        covers::db_path().with_file_name("token")
    }

    /// Nothing for tests, which must stay out of the real one.
    fn schema() -> Option<Schema> {
        let used = std::env::var("AUDO_KEYCHAIN").as_deref() != Ok("file");
        used.then(|| Schema::new("dev.audo.Audo", SchemaFlags::NONE, HashMap::from([("for", SchemaAttributeType::String)])))
    }

    pub fn save(token: &str) {
        let _ = std::fs::remove_file(file());
        if let Some(schema) = schema() {
            let (what, none) = (HashMap::from(WHAT), gio::Cancellable::NONE);
            match libsecret::password_store_sync(Some(&schema), what, Some(COLLECTION_DEFAULT), "Audo", token, none) {
                Ok(()) => return,
                Err(e) => eprintln!("no keychain, using a file: {e}"),
            }
        }
        let kept = std::fs::OpenOptions::new().write(true).create_new(true).mode(0o600).open(file());
        if let Err(e) = kept.and_then(|mut f| std::io::Write::write_all(&mut f, token.as_bytes())) {
            eprintln!("the token can't be kept: {e}");
        }
    }

    pub fn load() -> Option<String> {
        if let Ok(token) = std::fs::read_to_string(file()) {
            return Some(token);
        }
        let found = libsecret::password_lookup_sync(Some(&schema()?), HashMap::from(WHAT), gio::Cancellable::NONE);
        found.inspect_err(|e| eprintln!("keychain: {e}")).ok().flatten().map(Into::into)
    }

    pub fn forget() {
        let _ = std::fs::remove_file(file());
        if let Some(schema) = schema() {
            let _ = libsecret::password_clear_sync(Some(&schema), HashMap::from(WHAT), gio::Cancellable::NONE); // may be none there
        }
    }
}
