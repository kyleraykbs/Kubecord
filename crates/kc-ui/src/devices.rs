//! Where the account is logged in (Settings → My Account → Devices, and
//! Settings → Features → New Device Alerts → Logged-In Devices), and alerts
//! for devices not seen before.
//!
//! The list is Discord's web Settings → Devices: `GET /auth/sessions` when
//! it opens, `POST /auth/sessions/logout` to log devices out (Discord may
//! ask for two-factor first). This connection's own login is the one READY
//! named in `auth_session_id_hash`.
//!
//! Alerts never ask Discord for anything: the gateway's SESSIONS_REPLACE
//! (and READY's `sessions`) lists the account's connected sessions with
//! their `client_info` (os, client). A kind of device (os + client) not
//! seen on this account before raises a notification; the first time, the
//! kinds there are only learned. Kinds seen are kept in the account's
//! [`crate::account_watch`] file.

use std::rc::Rc;

use gtk::glib;
use gtk::prelude::*;
use libadwaita as adw;
use libadwaita::prelude::*;

use kc_http::AuthSession;

use crate::account_watch::{DeviceKind, auth_session_hash, with_saved, write_saved};
use crate::removals::DEVICES_ACTION;
use crate::session::AccountId;
use crate::shell::AppState;

/// An operating system as people call it.
fn os_name(os: &str) -> String {
    match os.to_ascii_lowercase().as_str() {
        "windows" => "Windows".to_owned(),
        "osx" | "mac os x" | "macos" => "macOS".to_owned(),
        "linux" => "Linux".to_owned(),
        "android" => "Android".to_owned(),
        "ios" => "iOS".to_owned(),
        "playstation" => "PlayStation".to_owned(),
        "xbox" => "Xbox".to_owned(),
        "" | "unknown" => "an unknown system".to_owned(),
        _ => capitalised(os),
    }
}

/// A gateway session's `client` as people call it.
fn client_name(client: &str) -> String {
    match client {
        "desktop" => "the Discord app".to_owned(),
        "web" => "a web browser".to_owned(),
        "mobile" => "the Discord mobile app".to_owned(),
        "vr" => "a VR headset".to_owned(),
        "embedded" => "a console".to_owned(),
        "" | "unknown" => "an unknown client".to_owned(),
        _ => capitalised(client),
    }
}

fn capitalised(text: &str) -> String {
    let mut chars = text.chars();
    chars
        .next()
        .map(|first| first.to_uppercase().chain(chars).collect())
        .unwrap_or_default()
}

/// The alert's text for a new kind of device.
fn alert_text(account: &str, kind: &DeviceKind) -> String {
    format!(
        "New login to {account}: {} on {}",
        capitalised(&client_name(&kind.client)),
        os_name(&kind.os)
    )
}

/// The device kinds not in `known`, and `known` with them added. `None`
/// (nothing learned yet) learns them all and reports none.
fn new_kinds(known: Option<&std::collections::BTreeSet<String>>, kinds: &[DeviceKind]) -> (Vec<DeviceKind>, std::collections::BTreeSet<String>) {
    let mut all = known.cloned().unwrap_or_default();
    let fresh: Vec<DeviceKind> = kinds.iter().filter(|kind| all.insert(kind.key())).cloned().collect();
    (if known.is_some() { fresh } else { Vec::new() }, all)
}

/// A session's title: system and browser or app.
fn session_title(session: &AuthSession) -> String {
    let info = &session.client_info;
    let os = info.os.as_deref().filter(|os| !os.is_empty()).map(os_name);
    let platform = info.platform.as_deref().filter(|platform| !platform.is_empty());
    match (os, platform) {
        (Some(os), Some(platform)) => format!("{os} · {platform}"),
        (Some(os), None) => os,
        (None, Some(platform)) => platform.to_owned(),
        (None, None) => "Unknown Device".to_owned(),
    }
}

/// Where and when: `Berlin, Germany · 3 hours ago`.
fn session_subtitle(session: &AuthSession) -> String {
    let mut parts = Vec::new();
    if let Some(location) = session.client_info.location.as_deref().filter(|location| !location.is_empty()) {
        parts.push(location.to_owned());
    }
    if let Some(millis) = session
        .approx_last_used_time
        .as_deref()
        .and_then(kc_state::time::iso_to_unix_millis)
    {
        parts.push(format!("Last used {}", crate::removals::ago(millis)));
    }
    parts.join(" · ")
}

fn session_icon(session: &AuthSession) -> &'static str {
    let os = session.client_info.os.as_deref().unwrap_or("").to_ascii_lowercase();
    if os == "android" || os == "ios" {
        "phone-symbolic"
    } else {
        "computer-symbolic"
    }
}

impl AppState {
    /// The account's gateway sessions now: learn their device kinds, and
    /// alert on any not seen before.
    pub(crate) fn sessions_seen(self: &Rc<Self>, account: AccountId, kinds: &[DeviceKind]) {
        let Some((user_id, _)) = self.account_owner(account) else {
            return;
        };
        let (fresh, changed) = with_saved(user_id, |saved| {
            let (fresh, all) = new_kinds(saved.devices.as_ref(), kinds);
            let changed = saved.devices.as_ref() != Some(&all);
            saved.devices = Some(all);
            (fresh, changed)
        });
        if changed {
            write_saved(user_id);
        }
        // Learned even while the alerts are off, so turning them on later
        // does not report every device at once.
        if !self.capture.borrow().new_device_alerts {
            return;
        }
        for kind in fresh {
            self.new_device_alert(account, &kind);
        }
    }

    fn new_device_alert(self: &Rc<Self>, account: AccountId, kind: &DeviceKind) {
        let text = alert_text(&self.account_label(account), kind);
        tracing::info!(device = %kind.key(), "a new kind of device logged in to an account");
        let app = self.clone();
        self.notify(
            &text,
            Some((
                "Show Devices",
                Box::new(move || {
                    if app.model.borrow().active != Some(account) {
                        app.switch_account(account);
                    }
                    app.show_devices();
                }),
            )),
            60,
        );
        if self.capture.borrow().notify_desktop {
            self.count_unseen();
            self.send_desktop_action(
                &format!("device-{account}-{}", kind.key()),
                &text,
                "If this wasn't you, log it out under Devices and change your password.",
                DEVICES_ACTION,
                &account.to_string(),
                None,
                true,
            );
        }
    }

    /// The list of logged-in devices of the active account.
    pub(crate) fn show_devices(self: &Rc<Self>) {
        let Some((account, http, _)) = self.active() else {
            self.set_status("Log in to see your devices");
            return;
        };
        let dialog = adw::Dialog::new();
        dialog.set_title("Devices");
        dialog.set_content_width(560);
        dialog.set_content_height(620);
        let header = adw::HeaderBar::new();
        let view = adw::ToolbarView::new();
        view.add_top_bar(&header);
        let stack = gtk::Stack::new();
        let spinner = gtk::Spinner::new();
        spinner.set_spinning(true);
        spinner.set_size_request(32, 32);
        spinner.set_halign(gtk::Align::Center);
        spinner.set_valign(gtk::Align::Center);
        stack.add_named(&spinner, Some("loading"));
        view.set_content(Some(&stack));
        dialog.set_child(Some(&view));
        dialog.present(Some(&self.window));
        self.load_devices(account, http, stack);
    }

    /// Asks Discord for the sessions and shows them in `stack`.
    fn load_devices(self: &Rc<Self>, account: AccountId, http: kc_http::HttpClient, stack: gtk::Stack) {
        stack.set_visible_child_name("loading");
        let fake = crate::demo::fake_auth_sessions();
        let request = http.clone();
        crate::video_setup::spawn_local(
            self,
            async move {
                match fake {
                    Some(sessions) => Ok(sessions),
                    None => request.auth_sessions().await,
                }
            },
            move |app, result| {
                if let Some(old) = stack.child_by_name("list") {
                    stack.remove(&old);
                }
                let page = match result {
                    Ok(sessions) => app.devices_page(account, &http, &stack, sessions),
                    Err(error) => {
                        let page = adw::StatusPage::new();
                        page.set_icon_name(Some("dialog-warning-symbolic"));
                        page.set_title("Couldn't Load Your Devices");
                        page.set_description(Some(&error.describe()));
                        let retry = gtk::Button::with_label("Try Again");
                        retry.set_halign(gtk::Align::Center);
                        retry.add_css_class("pill");
                        let (app, http, stack) = (app.clone(), http.clone(), stack.clone());
                        retry.connect_clicked(move |_| app.load_devices(account, http.clone(), stack.clone()));
                        page.set_child(Some(&retry));
                        page.upcast()
                    }
                };
                stack.add_named(&page, Some("list"));
                stack.set_visible_child_name("list");
            },
        );
    }

    fn devices_page(
        self: &Rc<Self>,
        account: AccountId,
        http: &kc_http::HttpClient,
        stack: &gtk::Stack,
        mut sessions: Vec<AuthSession>,
    ) -> gtk::Widget {
        let current_hash = auth_session_hash(account);
        // Most recently used first.
        sessions.sort_by(|a, b| b.approx_last_used_time.cmp(&a.approx_last_used_time));
        let (current, others): (Vec<_>, Vec<_>) = sessions
            .into_iter()
            .partition(|session| current_hash.as_deref() == Some(session.id_hash.as_str()));

        let page = adw::PreferencesPage::new();
        let intro = adw::PreferencesGroup::new();
        intro.set_description(Some(
            "These are the devices logged in to your Discord account. Log out any you don't recognize.",
        ));
        page.add(&intro);

        let this = adw::PreferencesGroup::new();
        this.set_title("This Device");
        page.add(&this);
        match current.first() {
            Some(session) => {
                let row = self.session_row(session);
                let mark = gtk::Label::new(Some("Kubecord"));
                mark.add_css_class("dim-label");
                row.add_suffix(&mark);
                this.add(&row);
            }
            None => {
                let row = adw::ActionRow::new();
                row.set_title("Kubecord");
                row.set_subtitle("This login isn't in Discord's list yet.");
                this.add(&row);
            }
        }

        let other = adw::PreferencesGroup::new();
        other.set_title("Other Devices");
        page.add(&other);
        if others.is_empty() {
            let row = adw::ActionRow::new();
            row.set_title("No other devices are logged in.");
            other.add(&row);
        }
        for session in &others {
            let row = self.session_row(session);
            let log_out = gtk::Button::with_label("Log Out");
            log_out.set_valign(gtk::Align::Center);
            log_out.add_css_class("flat");
            let (app, http, stack) = (self.clone(), http.clone(), stack.clone());
            let (hash, title) = (session.id_hash.clone(), session_title(session));
            log_out.connect_clicked(move |_| {
                app.confirm_device_log_out(
                    account,
                    &http,
                    &stack,
                    vec![hash.clone()],
                    "Log Out This Device?",
                    &format!("{title} will be logged out of your Discord account."),
                );
            });
            row.add_suffix(&log_out);
            other.add(&row);
        }

        if !others.is_empty() {
            let all = adw::PreferencesGroup::new();
            all.set_title("Log Out All Known Devices");
            all.set_description(Some("You'll have to log back in on every device logged out. This one stays logged in."));
            let button = gtk::Button::with_label("Log Out All Known Devices");
            button.add_css_class("destructive-action");
            button.set_halign(gtk::Align::Start);
            let hashes: Vec<String> = others.iter().map(|session| session.id_hash.clone()).collect();
            let (app, http, stack) = (self.clone(), http.clone(), stack.clone());
            let count = hashes.len();
            button.connect_clicked(move |_| {
                app.confirm_device_log_out(
                    account,
                    &http,
                    &stack,
                    hashes.clone(),
                    "Log Out All Known Devices?",
                    &format!(
                        "{count} {} will be logged out of your Discord account. Kubecord stays logged in.",
                        if count == 1 { "device" } else { "devices" }
                    ),
                );
            });
            all.add(&button);
            page.add(&all);
        }
        page.upcast()
    }

    fn session_row(&self, session: &AuthSession) -> adw::ActionRow {
        let row = adw::ActionRow::new();
        row.set_title(&glib::markup_escape_text(&session_title(session)));
        row.set_subtitle(&glib::markup_escape_text(&session_subtitle(session)));
        let icon = gtk::Image::from_icon_name(session_icon(session));
        icon.set_pixel_size(24);
        row.add_prefix(&icon);
        row
    }

    /// Asks, then logs `hashes` out and shows the list again.
    fn confirm_device_log_out(
        self: &Rc<Self>,
        account: AccountId,
        http: &kc_http::HttpClient,
        stack: &gtk::Stack,
        hashes: Vec<String>,
        question: &str,
        detail: &str,
    ) {
        let dialog = adw::AlertDialog::new(Some(question), Some(detail));
        dialog.add_responses(&[("cancel", "Cancel"), ("logout", "Log Out")]);
        dialog.set_response_appearance("logout", adw::ResponseAppearance::Destructive);
        dialog.set_default_response(Some("cancel"));
        dialog.set_close_response("cancel");
        let (app, http, stack) = (self.clone(), http.clone(), stack.clone());
        dialog.connect_response(Some("logout"), move |_, _| {
            let request = http.clone();
            let hashes = hashes.clone();
            let fake = crate::demo::fake_rest();
            let (http, stack) = (http.clone(), stack.clone());
            app.with_mfa(
                "log out devices",
                move |mfa| {
                    let (request, hashes) = (request.clone(), hashes.clone());
                    async move {
                        if fake {
                            return Ok(());
                        }
                        request.logout_auth_sessions(&hashes, mfa.as_deref()).await
                    }
                },
                move |app, result| match result {
                    Ok(()) => {
                        app.set_status("Logged out");
                        app.load_devices(account, http, stack);
                    }
                    Err(error) => app.report_failure("Could not log out", &error),
                },
            );
        });
        dialog.present(Some(&self.window));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeSet;

    fn kind(os: &str, client: &str) -> DeviceKind {
        DeviceKind { os: os.into(), client: client.into() }
    }

    #[test]
    fn the_first_time_devices_are_only_learned() {
        let (fresh, all) = new_kinds(None, &[kind("linux", "web"), kind("android", "mobile")]);
        assert!(fresh.is_empty());
        assert_eq!(all.len(), 2);
        let (fresh, all) = new_kinds(Some(&all), &[kind("linux", "web"), kind("windows", "desktop")]);
        assert_eq!(fresh, [kind("windows", "desktop")]);
        assert_eq!(all.len(), 3);
        let (fresh, _) = new_kinds(Some(&all), &[kind("windows", "desktop")]);
        assert!(fresh.is_empty());
        let (fresh, _) = new_kinds(Some(&BTreeSet::new()), &[kind("ios", "mobile")]);
        assert_eq!(fresh.len(), 1);
    }

    #[test]
    fn alerts_and_rows_read_plainly() {
        assert_eq!(alert_text("kyle", &kind("windows", "desktop")), "New login to kyle: The Discord app on Windows");
        assert_eq!(alert_text("kyle", &kind("osx", "web")), "New login to kyle: A web browser on macOS");
        let session = AuthSession {
            id_hash: "x".into(),
            approx_last_used_time: None,
            client_info: kc_http::AuthClientInfo {
                os: Some("Linux".into()),
                platform: Some("Chrome".into()),
                location: Some("Berlin, Germany".into()),
            },
        };
        assert_eq!(session_title(&session), "Linux · Chrome");
        assert_eq!(session_subtitle(&session), "Berlin, Germany");
    }
}
