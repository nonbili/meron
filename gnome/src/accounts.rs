//! Adding a mail account that signs in with a password. Meron's core looks
//! the servers up from the address; they can be set by hand when it guesses
//! wrong.

use super::{Window, open_uri};
use crate::sign_in::{Loopback, challenge, random_token};
use adw::prelude::*;
use base64::Engine as _;
use gtk::glib;
use serde_json::{Value, json};
use std::cell::{Cell, RefCell};
use std::rc::Rc;

/// A provider whose accounts sign in in the browser: the core's name for
/// it, and the one people know it by.
struct Provider {
    id: &'static str,
    name: &'static str,
}

static PROVIDERS: [Provider; 2] = [
    Provider {
        id: "gmail",
        name: "Google",
    },
    Provider {
        id: "outlook",
        name: "Microsoft",
    },
];

/// An account's id: its address, as Meron's other apps make it.
fn account_id(email: &str) -> String {
    email.trim().to_lowercase()
}

/// Implicit TLS or STARTTLS for a port, as the desktop app picks them: the
/// server's own settings say STARTTLS where it uses that on this very port,
/// otherwise the port's usual one decides. Local test ports stay unencrypted.
fn security(port: u16, starttls_port: Option<u16>) -> (bool, bool) {
    match port {
        3143 | 3587 => (false, false),
        143 | 25 | 587 => (false, true),
        _ if starttls_port == Some(port) => (false, true),
        _ => (true, false),
    }
}

/// One server, as the form shows it.
struct Server {
    host: adw::EntryRow,
    port: adw::SpinRow,
    /// The port the lookup said this server uses STARTTLS on. Once the port
    /// is changed by hand, that port's usual security applies instead.
    starttls_port: Cell<Option<u16>>,
}

impl Server {
    fn new(title: &str, port: u16) -> Server {
        Server {
            host: adw::EntryRow::builder().title(title).build(),
            port: adw::SpinRow::builder()
                .title("Port")
                .adjustment(&gtk::Adjustment::new(
                    port.into(),
                    1.0,
                    65535.0,
                    1.0,
                    10.0,
                    0.0,
                ))
                .build(),
            starttls_port: Cell::new(None),
        }
    }

    fn fill(&self, host: &Value, port: &Value, security: &Value) {
        self.host.set_text(host.as_str().unwrap_or_default());
        if let Some(port) = port.as_u64() {
            self.port.set_value(port as f64);
        }
        let starttls = security.as_str() == Some("starttls");
        self.starttls_port
            .set(starttls.then(|| self.port.value() as u16));
    }

    /// Host, port, implicit TLS and STARTTLS.
    fn settings(&self) -> (String, u16, bool, bool) {
        let port = self.port.value() as u16;
        let (tls, starttls) = security(port, self.starttls_port.get());
        (self.host.text().trim().to_string(), port, tls, starttls)
    }
}

impl Window {
    // feature: accounts.password
    // feature: accounts.autodiscover
    /// The dialog for adding a mail account: the address and password, and
    /// the servers, found from the address as soon as it is typed.
    pub fn add_account(self: Rc<Self>) {
        let email = adw::EntryRow::builder()
            .title("Email Address")
            .input_purpose(gtk::InputPurpose::Email)
            .build();
        let password = adw::PasswordEntryRow::builder().title("Password").build();
        let name = adw::EntryRow::builder().title("Your Name").build();
        let sign_in = adw::PreferencesGroup::builder()
            .title("Or Sign In with a Password")
            .build();
        sign_in.add(&email);
        sign_in.add(&password);
        sign_in.add(&name);

        // Some providers only take a password made for apps like this one.
        let hint = adw::ActionRow::builder().visible(false).build();
        hint.add_prefix(&gtk::Image::from_icon_name("dialog-information-symbolic"));
        let hint_link = gtk::LinkButton::builder()
            .label("Create One")
            .valign(gtk::Align::Center)
            .build();
        hint.add_suffix(&hint_link);
        sign_in.add(&hint);

        let imap = Rc::new(Server::new("Incoming Server (IMAP)", 993));
        let smtp = Rc::new(Server::new("Outgoing Server (SMTP)", 465));
        let username = adw::EntryRow::builder().title("Username").build();
        let servers = adw::PreferencesGroup::builder()
            .title("Servers")
            .description("Found from your address. Change them if your provider says otherwise.")
            .build();
        for row in [
            imap.host.upcast_ref::<gtk::Widget>(),
            imap.port.upcast_ref(),
            smtp.host.upcast_ref(),
            smtp.port.upcast_ref(),
            username.upcast_ref(),
        ] {
            servers.add(row);
        }

        // feature: accounts.oauth
        let providers = adw::PreferencesGroup::new();
        let provider_rows: Vec<adw::ActionRow> = PROVIDERS
            .iter()
            .map(|provider| {
                let row = adw::ActionRow::builder()
                    .title(format!("Sign In with {}", provider.name))
                    .activatable(true)
                    .build();
                row.add_suffix(&gtk::Image::from_icon_name("adw-external-link-symbolic"));
                providers.add(&row);
                row
            })
            .collect();

        let page = adw::PreferencesPage::new();
        page.add(&providers);
        page.add(&sign_in);
        page.add(&servers);
        let banner = adw::Banner::new("");
        let add = gtk::Button::with_label("Add");
        add.add_css_class("suggested-action");
        add.set_sensitive(false);
        let cancel = gtk::Button::with_label("Cancel");
        let header = adw::HeaderBar::builder()
            .show_start_title_buttons(false)
            .show_end_title_buttons(false)
            .build();
        header.pack_start(&cancel);
        header.pack_end(&add);
        // While the sign-in goes on in the browser.
        let browser = adw::StatusPage::builder()
            .icon_name("web-browser-symbolic")
            .title("Continue in Your Browser")
            .build();
        let open_again = gtk::Button::builder()
            .label("Open Browser Again")
            .css_classes(["pill"])
            .build();
        let back = gtk::Button::builder()
            .label("Back")
            .css_classes(["pill", "flat"])
            .build();
        let browser_choices = gtk::Box::new(gtk::Orientation::Vertical, 12);
        browser_choices.set_halign(gtk::Align::Center);
        browser_choices.append(&open_again);
        browser_choices.append(&back);
        browser.set_child(Some(&browser_choices));
        let screens = gtk::Stack::builder()
            .transition_type(gtk::StackTransitionType::Crossfade)
            .build();
        screens.add_named(&page, Some("form"));
        screens.add_named(&browser, Some("browser"));

        let content = adw::ToolbarView::new();
        content.add_top_bar(&header);
        content.add_top_bar(&banner);
        content.set_content(Some(&screens));
        let dialog = adw::Dialog::builder()
            .title("Add Account")
            .content_width(460)
            .content_height(620)
            .child(&content)
            .build();
        let closing = dialog.clone();
        cancel.connect_clicked(move |_| {
            closing.close();
        });

        // The sign-in waiting in the browser, and the address it opened. It
        // ends with its answer, with Back, or with the dialog. Each sign-in
        // gets a number; once Back, the dialog or another sign-in moves it on,
        // answers that come late for the old one are dropped.
        let waiting: Rc<RefCell<Option<Loopback>>> = Rc::default();
        let sign_in_url: Rc<RefCell<String>> = Rc::default();
        let attempt: Rc<Cell<u32>> = Rc::default();
        let to_form = {
            let (screens, add, waiting, attempt) = (
                screens.clone(),
                add.clone(),
                waiting.clone(),
                attempt.clone(),
            );
            Rc::new(move || {
                attempt.set(attempt.get() + 1);
                waiting.borrow_mut().take();
                screens.set_visible_child_name("form");
                add.set_visible(true);
            })
        };
        let (ending, ended) = (waiting.clone(), attempt.clone());
        dialog.connect_closed(move |_| {
            ended.set(ended.get() + 1);
            ending.borrow_mut().take();
        });
        let going_back = to_form.clone();
        back.connect_clicked(move |_| going_back());
        let (reopen, window) = (sign_in_url.clone(), self.window.clone());
        open_again.connect_clicked(move |_| open_uri(&window, &reopen.borrow()));

        for (provider, row) in PROVIDERS.iter().zip(&provider_rows) {
            let w = self.clone();
            let (dialog, banner, browser, screens, add, email) = (
                dialog.clone(),
                banner.clone(),
                browser.clone(),
                screens.clone(),
                add.clone(),
                email.clone(),
            );
            let (waiting, sign_in_url, to_form, attempt) = (
                waiting.clone(),
                sign_in_url.clone(),
                to_form.clone(),
                attempt.clone(),
            );
            row.connect_activated(move |_| {
                banner.set_revealed(false);
                let this_attempt = attempt.get() + 1;
                attempt.set(this_attempt);
                let current = {
                    let attempt = attempt.clone();
                    move || attempt.get() == this_attempt
                };
                let failed = {
                    let (banner, to_form, current) =
                        (banner.clone(), to_form.clone(), current.clone());
                    move |message: String| {
                        if !current() {
                            return;
                        }
                        to_form();
                        banner.set_title(&message);
                        banner.set_revealed(true);
                    }
                };
                let (state, verifier) = (random_token(), random_token());
                let (loopback, answer) = match Loopback::start(state.clone()) {
                    Ok(started) => started,
                    Err(err) => return failed(format!("Couldn't start the sign-in: {err}")),
                };
                let redirect_uri = loopback.redirect_uri();
                waiting.replace(Some(loopback));
                browser.set_title("Continue in Your Browser");
                browser.set_description(Some(&format!(
                    "Sign in with {} in the browser. Meron adds the account once you're done.",
                    provider.name
                )));
                screens.set_visible_child_name("browser");
                add.set_visible(false);
                // A typed address picks the account to sign in with.
                let hint = email.text().trim().to_string();
                let hint = if hint.contains('@') {
                    hint
                } else {
                    String::new()
                };
                let (w, dialog, browser, sign_in_url, waiting) = (
                    w.clone(),
                    dialog.clone(),
                    browser.clone(),
                    sign_in_url.clone(),
                    waiting.clone(),
                );
                glib::spawn_future_local(async move {
                    let request = json!({
                        "provider": provider.id,
                        "redirect_uri": redirect_uri,
                        "state": state,
                        "code_challenge": challenge(&verifier),
                        "login_hint": hint,
                    });
                    let url = match w.core.call("oauth.authorizeUrl", request).await {
                        Ok(result) => result["url"].as_str().unwrap_or_default().to_string(),
                        Err(err) => return failed(format!("Couldn't start the sign-in: {err}")),
                    };
                    if !current() {
                        return;
                    }
                    sign_in_url.replace(url.clone());
                    open_uri(&w.window, &url);
                    // Ends without an answer when the sign-in was given up.
                    let Ok(answer) = answer.recv().await else {
                        return;
                    };
                    if !current() {
                        return;
                    }
                    waiting.borrow_mut().take();
                    let Some(code) = answer.get("code").filter(|_| !answer.contains_key("error"))
                    else {
                        return failed(format!("{} didn't sign you in. Try again.", provider.name));
                    };
                    browser.set_title("Adding Account…");
                    browser.set_description(None);
                    let exchange = json!({
                        "provider": provider.id,
                        "code": code,
                        "code_verifier": verifier,
                        "redirect_uri": redirect_uri,
                    });
                    let profile = match w.core.call("oauth.exchangeCode", exchange).await {
                        Ok(profile) => profile,
                        Err(err) => return failed(format!("Couldn't sign in: {err}")),
                    };
                    if !current() {
                        return;
                    }
                    let address = profile["email"].as_str().unwrap_or_default().to_string();
                    if w.has_account(&address) {
                        return failed("This address already has an account in Meron.".into());
                    }
                    let name = profile["display_name"].as_str().unwrap_or_default();
                    // Their photo, as the desktop app takes it; without one the
                    // initials stand in.
                    let id = account_id(&address);
                    let photo = json!({
                        "provider": provider.id,
                        "access_token": profile["access_token"],
                        "refresh_token": profile["refresh_token"],
                    });
                    let avatar_url = match w.core.call("oauth.fetchPhoto", photo).await {
                        Ok(photo) => base64::engine::general_purpose::STANDARD
                            .decode(photo["data"].as_str().unwrap_or_default())
                            .ok()
                            .filter(|bytes| !bytes.is_empty() && bytes.len() <= 5 * 1024 * 1024)
                            .and_then(|bytes| {
                                let ext = photo["ext"].as_str().unwrap_or("jpg");
                                w.core.profile.keep_avatar(&id, &bytes, ext).ok()
                            })
                            .unwrap_or_default(),
                        Err(err) => {
                            eprintln!("meron-gnome: no profile photo: {err}");
                            String::new()
                        }
                    };
                    if !current() {
                        return;
                    }
                    let expires_in = profile["expires_in"].as_i64().unwrap_or(3600);
                    // Where its mail is, as the core knows it for the provider.
                    let mut connect = match w
                        .core
                        .call("oauth.mailbox", json!({ "provider": provider.id }))
                        .await
                    {
                        Ok(mailbox) => mailbox,
                        Err(err) => return failed(format!("Couldn't add the account: {err}")),
                    };
                    if !current() {
                        return;
                    }
                    let account = json!({
                        "id": id,
                        "user": address,
                        "password": "",
                        "access_token": profile["access_token"],
                        "refresh_token": profile["refresh_token"],
                        "token_expires_at": glib::real_time() / 1_000_000 + expires_in,
                        // Checked when mail is first fetched, as on desktop.
                        "validate": false,
                        "email": address,
                        "display_name": name,
                        "sender_name": name,
                        "avatar_url": avatar_url,
                        "provider": provider.id,
                    });
                    if let (Some(connect), Some(account)) =
                        (connect.as_object_mut(), account.as_object())
                    {
                        connect.extend(account.clone());
                    }
                    match w.core.call("account.connect", connect).await {
                        Ok(_) => w.account_added(&dialog, &address),
                        Err(err) => failed(format!("Couldn't add the account: {err}")),
                    }
                });
            });
        }

        let ready = {
            let (email, password, add) = (email.clone(), password.clone(), add.clone());
            move || add.set_sensitive(email.text().contains('@') && !password.text().is_empty())
        };
        let on_email = ready.clone();
        email.connect_changed(move |_| on_email());
        password.connect_changed(move |_| ready());

        // The address the servers were looked up for, so a lookup runs once
        // per address and settings changed by hand stay.
        let found_for = Rc::new(RefCell::new(String::new()));
        let discover = {
            let w = self.clone();
            let (email, username, hint, hint_link) = (
                email.clone(),
                username.clone(),
                hint.clone(),
                hint_link.clone(),
            );
            let (imap, smtp, found_for) = (imap.clone(), smtp.clone(), found_for.clone());
            Rc::new(move || {
                let address = email.text().trim().to_string();
                let (w, username, hint, hint_link) =
                    (w.clone(), username.clone(), hint.clone(), hint_link.clone());
                let (imap, smtp, found_for) = (imap.clone(), smtp.clone(), found_for.clone());
                async move {
                    if !address.contains('@') || *found_for.borrow() == address {
                        return;
                    }
                    let Ok(found) = w
                        .core
                        .call("account.autodiscover", json!({ "email": address }))
                        .await
                    else {
                        return;
                    };
                    imap.fill(
                        &found["imap_host"],
                        &found["imap_port"],
                        &found["imap_security"],
                    );
                    smtp.fill(
                        &found["smtp_host"],
                        &found["smtp_port"],
                        &found["smtp_security"],
                    );
                    username.set_text(found["username"].as_str().unwrap_or(&address));
                    let app_password = &found["app_password_hint"];
                    if let Some(provider) = app_password["provider"].as_str() {
                        hint.set_title(&format!("{provider} needs an app password"));
                        hint_link.set_uri(app_password["url"].as_str().unwrap_or_default());
                    }
                    hint.set_visible(app_password.is_object());
                    *found_for.borrow_mut() = address;
                }
            })
        };
        // Looked up when moving on from the address.
        let focus = gtk::EventControllerFocus::new();
        let on_leave = discover.clone();
        focus.connect_leave(move |_| {
            glib::spawn_future_local(on_leave());
        });
        email.add_controller(focus);
        let on_enter = discover.clone();
        email.connect_entry_activated(move |_| {
            glib::spawn_future_local(on_enter());
        });

        let first = email.clone();
        let w = self.clone();
        let shown = dialog.clone();
        add.connect_clicked(move |add| {
            let (w, add, dialog, banner, discover) = (
                w.clone(),
                add.clone(),
                shown.clone(),
                banner.clone(),
                discover.clone(),
            );
            let (email, password, name, username) = (
                email.clone(),
                password.clone(),
                name.clone(),
                username.clone(),
            );
            let (imap, smtp) = (imap.clone(), smtp.clone());
            glib::spawn_future_local(async move {
                let address = email.text().trim().to_string();
                let id = account_id(&address);
                if w.has_account(&address) {
                    banner.set_title("This address already has an account in Meron.");
                    banner.set_revealed(true);
                    return;
                }
                add.set_sensitive(false);
                add.set_label("Adding…");
                banner.set_revealed(false);
                discover().await;
                let (host, port, tls, starttls) = imap.settings();
                let (smtp_host, smtp_port, smtp_tls, smtp_starttls) = smtp.settings();
                let user = match username.text().trim() {
                    "" => address.clone(),
                    user => user.to_string(),
                };
                let sender = name.text().trim().to_string();
                // The core signs in to both servers before it keeps anything.
                let connect = json!({
                    "id": id,
                    "host": host,
                    "port": port,
                    "user": user,
                    "password": password.text().to_string(),
                    "tls": tls,
                    "starttls": starttls,
                    "smtp_host": smtp_host,
                    "smtp_port": smtp_port,
                    "smtp_tls": smtp_tls,
                    "smtp_starttls": smtp_starttls,
                    "email": address,
                    "display_name": sender,
                    "sender_name": sender,
                    "provider": "custom",
                });
                match w.core.call("account.connect", connect).await {
                    Ok(_) => w.account_added(&dialog, &address),
                    Err(err) => {
                        add.set_label("Add");
                        add.set_sensitive(true);
                        banner.set_title(&format!("Couldn't sign in: {err}"));
                        banner.set_revealed(true);
                    }
                }
            });
        });

        dialog.present(Some(&self.window));
        first.grab_focus();
    }
}

impl Window {
    /// Whether Meron already has an account for this address.
    fn has_account(&self, address: &str) -> bool {
        let id = account_id(address);
        self.accounts.borrow().iter().any(|account| {
            account["id"].as_str() == Some(&id)
                || account["email"].as_str().map(account_id).as_deref() == Some(id.as_str())
        })
    }

    fn account_added(self: &Rc<Self>, dialog: &adw::Dialog, address: &str) {
        dialog.close();
        self.toasts
            .add_toast(adw::Toast::new(&format!("{address} added")));
        self.clone().load_accounts();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ports_pick_their_usual_security() {
        assert_eq!(security(993, None), (true, false));
        assert_eq!(security(465, None), (true, false));
        assert_eq!(security(587, None), (false, true));
        assert_eq!(security(143, None), (false, true));
        assert_eq!(security(3143, None), (false, false));
    }

    #[test]
    fn found_settings_can_ask_for_starttls() {
        assert_eq!(security(2525, Some(2525)), (false, true));
        assert_eq!(security(2525, None), (true, false));
    }

    #[test]
    fn edited_port_drops_found_starttls() {
        assert_eq!(security(465, Some(587)), (true, false));
        assert_eq!(security(993, Some(143)), (true, false));
        assert_eq!(security(2525, Some(587)), (true, false));
    }

    #[test]
    fn account_id_is_lowercase_address() {
        assert_eq!(account_id("  Ann@Example.COM "), "ann@example.com");
    }
}
