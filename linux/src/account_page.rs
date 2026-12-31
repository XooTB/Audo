//! The sync part of the settings: signing in, a new account or password, devices, and leaving.

use crate::account::{SERVER, away};
use crate::library_page::left;
use crate::{app, text};
use adw::prelude::*;
use audo_core::{Account, Problem, Server, SignedIn};
use gtk::{gio, glib};
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::time::Duration;

fn device() -> String {
    glib::host_name().into()
}

/// The group in the settings.
pub fn group(dialog: &adw::PreferencesDialog) -> adw::PreferencesGroup {
    let group = adw::PreferencesGroup::builder().title("Sync").build();
    let dialog = dialog.downgrade();
    let row = adw::ActionRow::builder().activatable(true).use_markup(false).build();
    row.add_suffix(&gtk::Image::from_icon_name("go-next-symbolic"));
    let account = app().account();
    match &account {
        None => {
            group.set_description(Some("Keep your place, bookmarks and shelves in step on all your devices."));
            row.set_title("Sign In or Create Account");
        }
        Some(_) => {
            row.set_title(&app().lib.owner().unwrap_or_default());
            row.set_subtitle(&state());
        }
    }
    row.connect_activated(move |_| {
        let Some(dialog) = dialog.upgrade() else { return };
        match app().account() {
            None => sign_in(&dialog),
            Some(account) => manage(&dialog, account),
        }
    });
    group.add(&row);
    group
}

fn state() -> String {
    match &*app().cloud.last.borrow() {
        None => "Not synced yet".into(),
        Some((when, Ok(()))) if when.elapsed() < Duration::from_secs(90) => "In step".into(),
        Some((when, Ok(()))) => format!("In step {} ago", text::length(when.elapsed().as_millis() as u64)),
        Some((_, Err(e))) => e.to_string(),
    }
}

/// A page with a form, and a line below it for what goes wrong.
struct Form {
    page: adw::NavigationPage,
    all: adw::PreferencesPage,
    group: adw::PreferencesGroup,
    problem: gtk::Label,
}

impl Form {
    fn new(title: &str, text: &str) -> Form {
        let group = adw::PreferencesGroup::builder().title(title).description(text).build();
        let problem = left("", &["error"]);
        problem.set_wrap(true);
        problem.set_visible(false);
        problem.set_accessible_role(gtk::AccessibleRole::Alert);
        let all = adw::PreferencesPage::new();
        all.add(&group);
        let last = adw::PreferencesGroup::new();
        last.add(&problem);
        all.add(&last);
        let view = adw::ToolbarView::builder().content(&all).build();
        view.add_top_bar(&adw::HeaderBar::builder().show_title(false).build());
        let page = adw::NavigationPage::builder().title(title).child(&view).build();
        Form { page, all, group, problem }
    }

    fn button(&self, title: &str, classes: &[&str], run: impl Fn(&adw::ButtonRow) + 'static) -> adw::ButtonRow {
        let button = adw::ButtonRow::builder().title(title).build();
        for class in classes {
            button.add_css_class(class);
        }
        button.connect_activated(run);
        self.group.add(&button);
        button
    }

    /// Runs something slow. Meanwhile the form can't be used, and afterwards it says what went wrong.
    async fn wait<T>(&self, work: impl Future<Output = Result<T, Problem>>) -> Option<T> {
        self.group.set_sensitive(false);
        self.problem.set_visible(false);
        let result = work.await;
        self.group.set_sensitive(true);
        match result {
            Ok(value) => Some(value),
            Err(e) => {
                self.problem.set_label(&e.to_string());
                self.problem.set_visible(true);
                None
            }
        }
    }
}

fn server_row() -> adw::EntryRow {
    let row = adw::EntryRow::builder().title("Server address").input_purpose(gtk::InputPurpose::Url).build();
    row.set_text(&app().lib.setting("last_server").or(SERVER.map(Into::into)).unwrap_or_default());
    row
}

async fn enter(dialog: &adw::PreferencesDialog, server: Server, who: SignedIn) {
    let app = app();
    let _ = app.lib.set_setting("last_server", Some(server.address()));
    dialog.close();
    let text = format!("Signed in as {}", who.email);
    app.signed_in(server, who).await;
    app.toast(&text);
}

fn sign_in(dialog: &adw::PreferencesDialog) {
    let form = Rc::new(Form::new("Sign in", "Your places, bookmarks and shelves go to the server. Your books never do."));
    let email = adw::EntryRow::builder().title("Email address").input_purpose(gtk::InputPurpose::Email).build();
    email.set_text(&app().lib.owner().unwrap_or_default());
    let password = adw::PasswordEntryRow::builder().title("Password").activates_default(false).build();
    let server = server_row();
    form.group.add(&email);
    form.group.add(&password);

    let go = {
        let (form, email, password, server) = (form.clone(), email.clone(), password.clone(), server.clone());
        let dialog = dialog.clone();
        Rc::new(move || {
            let (form, dialog) = (form.clone(), dialog.clone());
            let (email, password, address) = (email.text(), password.text(), server.text());
            glib::spawn_future_local(async move {
                let work = away(move || {
                    let server = Server::new(&address)?;
                    Ok((server.sign_in(&email, &password, &device())?, server))
                });
                if let Some((who, server)) = form.wait(work).await {
                    enter(&dialog, server, who).await;
                }
            });
        })
    };
    let run = go.clone();
    password.connect_entry_activated(move |_| run());
    form.button("Sign In", &["suggested-action"], move |_| go());
    let (this, address, typed) = (dialog.clone(), server.clone(), email.clone());
    form.button("Create Account or Reset Password…", &[], move |_| new_password(&this, &address.text(), &typed.text()));
    let (this, address) = (dialog.clone(), server.clone());
    let of_google = form.clone();
    form.button("Continue With Google…", &[], move |_| google(&of_google, &this, &address.text()));

    let advanced = adw::PreferencesGroup::new();
    match SERVER {
        Some(_) => {
            let own = adw::ExpanderRow::builder().title("Use another server").build();
            own.add_row(&server);
            advanced.add(&own);
        }
        None => advanced.add(&server),
    }
    form.all.add(&advanced);
    dialog.push_subpage(&form.page);
}

/// A code shows that the address is theirs. That makes a new account, or a new password for an old one.
fn new_password(dialog: &adw::PreferencesDialog, address: &str, email: &str) {
    let form = Rc::new(Form::new("New account or password", "A code comes by email. With it you choose your password."));
    let (address, dialog) = (address.to_string(), dialog.clone());
    let mail = adw::EntryRow::builder().title("Email address").input_purpose(gtk::InputPurpose::Email).text(email).build();
    form.group.add(&mail);
    let code = adw::EntryRow::builder().title("Code from the email").input_purpose(gtk::InputPurpose::Digits).build();
    let password = adw::PasswordEntryRow::builder().title("New password, at least 8 characters").build();

    let second = {
        let (form, address, mail) = (form.clone(), address.clone(), mail.clone());
        let (code, password, dialog) = (code.clone(), password.clone(), dialog.clone());
        move |_: &adw::ButtonRow| {
            let (form, dialog, address) = (form.clone(), dialog.clone(), address.clone());
            let (email, code, password) = (mail.text(), code.text(), password.text());
            glib::spawn_future_local(async move {
                let work = away(move || {
                    let server = Server::new(&address)?;
                    Ok((server.set_password(&email, &code, &password, &device())?, server))
                });
                if let Some((who, server)) = form.wait(work).await {
                    enter(&dialog, server, who).await;
                }
            });
        }
    };
    let this = form.clone();
    let send = move |button: &adw::ButtonRow| {
        let (form, button, address, email) = (this.clone(), button.clone(), address.clone(), mail.text());
        let (code, password, second) = (code.clone(), password.clone(), second.clone());
        glib::spawn_future_local(async move {
            if form.wait(away(move || Server::new(&address)?.send_code(&email))).await.is_none() {
                return;
            }
            button.set_title("Send Another Code");
            if code.parent().is_none() {
                button.remove_css_class("suggested-action");
                form.group.remove(&button);
                form.group.add(&code);
                form.group.add(&password);
                form.button("Continue", &["suggested-action"], second);
                form.group.add(&button);
            }
            code.grab_focus();
        });
    };
    form.button("Send Code", &["suggested-action"], send);
    dialog.push_subpage(&form.page);
}

fn google(form: &Rc<Form>, dialog: &adw::PreferencesDialog, address: &str) {
    let (form, dialog, address) = (form.clone(), dialog.clone(), address.to_string());
    glib::spawn_future_local(async move {
        let work = async {
            let (server, started) = away(move || {
                let server = Server::new(&address)?;
                match server.has_google()? {
                    true => Ok((server.clone(), server.google()?)),
                    false => Err(Problem::Other("This server doesn't offer Google".into())),
                }
            })
            .await?;
            let browser = gtk::UriLauncher::new(&started.url).launch_future(Some(&app().window)).await;
            browser.map_err(|e| Problem::Other(e.to_string()))?;
            // Closing the settings gives up.
            let gone = Arc::new(AtomicBool::new(false));
            let tell = gone.clone();
            dialog.connect_closed(move |_| tell.store(true, Relaxed));
            away(move || Ok((started.finish(&server, &device(), || gone.load(Relaxed))?, server))).await
        };
        if let Some((who, server)) = form.wait(work).await {
            enter(&dialog, server, who).await;
        }
    });
}

fn manage(dialog: &adw::PreferencesDialog, account: Account) {
    let form = Rc::new(Form::new(&app().lib.owner().unwrap_or_default(), &state()));
    let devices = adw::PreferencesGroup::builder().title("Devices").build();
    form.all.add(&devices);
    {
        let (form, account) = (form.clone(), account.clone());
        glib::spawn_future_local(async move {
            let ask = account.clone();
            for d in form.wait(away(move || ask.devices())).await.unwrap_or_default() {
                let seen = if d.this { "This device".into() } else { format!("Last seen: {}", text::when(d.seen_at)) };
                let row = adw::ActionRow::builder().title(&d.name).subtitle(seen).use_markup(false).build();
                if !d.this {
                    let remove =
                        gtk::Button::builder().label("Sign Out").valign(gtk::Align::Center).css_classes(["flat"]).build();
                    row.add_suffix(&remove);
                    let (form, account, row, devices) = (form.clone(), account.clone(), row.clone(), devices.clone());
                    remove.connect_clicked(move |_| {
                        let (form, account, row, devices) = (form.clone(), account.clone(), row.clone(), devices.clone());
                        glib::spawn_future_local(async move {
                            if form.wait(away(move || account.remove_device(d.id))).await.is_some() {
                                devices.remove(&row);
                            }
                        });
                    });
                }
                devices.add(&row);
            }
        });
    }
    let (this, of) = (form.clone(), account.clone());
    form.button("Save a Copy of Everything…", &[], move |_| export(&this, of.clone()));
    let (this, of) = (dialog.clone(), account.clone());
    form.button("Sign Out", &[], move |_| {
        this.close();
        let account = of.clone();
        glib::spawn_future_local(async move {
            app().forget_account();
            app().toast("Signed out. Your history stays on this device");
            let _ = away(move || account.sign_out()).await; // offline, the server forgets it later by hand
        });
    });
    let (this, on) = (form.clone(), dialog.clone());
    form.button("Delete Account…", &["destructive-action"], move |_| delete(&this, &on, account.clone()));
    dialog.push_subpage(&form.page);
}

fn export(form: &Rc<Form>, account: Account) {
    let form = form.clone();
    glib::spawn_future_local(async move {
        let Some(all) = form.wait(away(move || account.export())).await else { return };
        let ask = gtk::FileDialog::builder().title("Save a copy of everything").initial_name("audiobook-history.json").build();
        let Ok(file) = ask.save_future(Some(&app().window)).await else { return };
        let saved = file.replace_contents_future(all, None, false, gio::FileCreateFlags::NONE).await;
        if let Err((_, e)) = saved {
            app().check(Err(e.into()));
        }
    });
}

fn delete(form: &Rc<Form>, dialog: &adw::PreferencesDialog, account: Account) {
    let ask = adw::AlertDialog::new(
        Some("Delete your account?"),
        Some(
            "Everything about you is deleted from the server, and your other devices are signed out. This can't be undone. What is on this device stays.",
        ),
    );
    ask.add_responses(&[("cancel", "Cancel"), ("delete", "Delete Account")]);
    ask.set_response_appearance("delete", adw::ResponseAppearance::Destructive);
    ask.set_close_response("cancel");
    let (form, dialog) = (form.clone(), dialog.clone());
    ask.connect_response(Some("delete"), move |_, _| {
        let (form, dialog, account) = (form.clone(), dialog.clone(), account.clone());
        glib::spawn_future_local(async move {
            let work = away(move || audo_core::Library::open(&crate::covers::db_path())?.delete_account(&account));
            if form.wait(work).await.is_some() {
                dialog.close();
                app().forget_account();
                app().toast("Your account is deleted");
            }
        });
    });
    ask.present(Some(&app().window));
}
