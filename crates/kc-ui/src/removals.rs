//! Removal Notices (Settings → Features → Account): a desktop notification
//! when a friend removes you, you are taken out of a group DM, or a server
//! drops you (kick, ban, or deleted), live or found at login for while
//! Kubecord was closed; and the Removals list, per account.
//!
//! The gateway side is [`crate::account_watch`]; this is what the user sees.

use std::collections::HashSet;
use std::rc::Rc;

use gtk::gio;
use gtk::glib;
use gtk::prelude::*;
use libadwaita as adw;
use libadwaita::prelude::*;

use kc_core::Snowflake;

use crate::account_watch::{Removal, RemovalKind, Snapshot, with_saved, write_saved};
use crate::session::AccountId;
use crate::settings::CapturePreferences;
use crate::shell::AppState;

/// The application action that opens the Removals list (target: account).
pub(crate) const REMOVALS_ACTION: &str = "open-removals";
/// The application action that opens the devices list (target: account).
pub(crate) const DEVICES_ACTION: &str = "open-devices";
/// More removals than this at one login make one notification, not one each.
const SEPARATE_AT_MOST: usize = 3;

/// How long ago a time (Unix milliseconds) was: `just now`, `3 hours ago`.
pub(crate) fn ago(millis: u64) -> String {
    if kc_state::time::unix_millis_now().saturating_sub(millis) < 60_000 {
        "just now".to_owned()
    } else {
        crate::content::relative_time((millis / 1000) as i64)
    }
}

/// Whether removals of this kind are to be told.
fn wanted(prefs: &CapturePreferences, kind: RemovalKind) -> bool {
    prefs.relationship_notifier
        && match kind {
            RemovalKind::Friend => prefs.notify_friend_removed,
            RemovalKind::Group => prefs.notify_group_removed,
            RemovalKind::Server => prefs.notify_server_removed,
        }
}

/// What happened, as a notification's title.
fn headline(removal: &Removal) -> String {
    match removal.kind {
        RemovalKind::Friend => format!("{} removed you as a friend", removal.name),
        RemovalKind::Group => format!("You were removed from {}", removal.name),
        RemovalKind::Server => format!("You're no longer in {}", removal.name),
    }
}

/// What happened, as the list says it under the name.
fn what(removal: &Removal) -> &'static str {
    match removal.kind {
        RemovalKind::Friend => "Removed you as a friend",
        RemovalKind::Group => "Removed you from the group",
        RemovalKind::Server => "Kicked or banned you, or was deleted",
    }
}

/// The notification for several removals found at once.
fn summary(removals: &[Removal]) -> (String, String) {
    let count = |kind| removals.iter().filter(|removal| removal.kind == kind).count();
    let mut parts = Vec::new();
    for (kind, one, many) in [
        (RemovalKind::Friend, "friend", "friends"),
        (RemovalKind::Group, "group DM", "group DMs"),
        (RemovalKind::Server, "server", "servers"),
    ] {
        match count(kind) {
            0 => {}
            1 => parts.push(format!("1 {one}")),
            n => parts.push(format!("{n} {many}")),
        }
    }
    let title = format!("Dropped by {} while Kubecord was closed", parts.join(", "));
    let mut names: Vec<&str> = removals.iter().map(|removal| removal.name.as_str()).take(5).collect();
    if removals.len() > names.len() {
        names.push("…");
    }
    (title, names.join(", "))
}

impl AppState {
    /// Registers the click actions of the account notifications. Called
    /// once, at start, with the message notifications' own.
    pub(crate) fn install_account_actions(self: &Rc<Self>, app: &impl IsA<gio::ActionMap>) {
        for (name, open) in [
            (REMOVALS_ACTION, AppState::show_removals as fn(&Rc<AppState>)),
            (DEVICES_ACTION, AppState::show_devices as fn(&Rc<AppState>)),
        ] {
            let action = gio::SimpleAction::new(name, Some(glib::VariantTy::STRING));
            let state = Rc::downgrade(self);
            action.connect_activate(move |_, parameter| {
                let Some(state) = state.upgrade() else {
                    return;
                };
                state.window.present();
                let account = parameter
                    .and_then(|parameter| parameter.get::<String>())
                    .and_then(|target| target.parse::<AccountId>().ok());
                if let Some(account) = account
                    && state.model.borrow().active != Some(account)
                    && state.model.borrow().sessions.contains_key(&account)
                {
                    state.switch_account(account);
                }
                open(&state);
            });
            app.add_action(&action);
        }
    }

    /// READY is in: compares what the account has with what it had last
    /// time, tells what went meanwhile, and keeps the new snapshot.
    pub(crate) fn removals_after_login(self: &Rc<Self>, account: AccountId) {
        let Some((user_id, store)) = self.account_owner(account) else {
            return;
        };
        let (mut now, related) = store.read(|state| {
            let related: HashSet<String> = state.relationships.keys().map(Snowflake::to_string).collect();
            (Snapshot::of(state), related)
        });
        let prefs = self.capture.borrow().clone();
        let at = kc_state::time::unix_millis_now();
        let found = with_saved(user_id, |saved| {
            let found = match &saved.snapshot {
                Some(old) => {
                    now.keep_names(old);
                    // Nothing at all came: keep the old one, judge nothing.
                    if now.is_empty() {
                        return Vec::new();
                    }
                    now.gone_since(old, &related, at)
                }
                None => Vec::new(),
            };
            saved.snapshot = Some(now);
            let found: Vec<Removal> = found.into_iter().filter(|removal| wanted(&prefs, removal.kind)).collect();
            saved.add_removals(found.clone());
            found
        });
        write_saved(user_id);
        if found.len() > SEPARATE_AT_MOST {
            let (title, body) = summary(&found);
            self.removal_notice(account, &format!("removals-{account}-{at}"), &title, &body, None);
        } else {
            for removal in &found {
                self.tell_removal(account, removal);
            }
        }
    }

    /// Dropped just now.
    pub(crate) fn removed(self: &Rc<Self>, account: AccountId, removal: Removal) {
        let Some((user_id, _)) = self.account_owner(account) else {
            return;
        };
        let tell = wanted(&self.capture.borrow(), removal.kind);
        with_saved(user_id, |saved| {
            // Out of the snapshot at once, so a restart before it is redone
            // does not report it again.
            if let Some(snapshot) = &mut saved.snapshot {
                let list = match removal.kind {
                    RemovalKind::Friend => &mut snapshot.friends,
                    RemovalKind::Group => &mut snapshot.groups,
                    RemovalKind::Server => &mut snapshot.guilds,
                };
                list.remove(&removal.id);
            }
            if tell {
                saved.add_removals([removal.clone()]);
            }
        });
        write_saved(user_id);
        if tell {
            self.tell_removal(account, &removal);
        }
    }

    fn tell_removal(self: &Rc<Self>, account: AccountId, removal: &Removal) {
        let mut body = match removal.kind {
            RemovalKind::Friend | RemovalKind::Group => String::new(),
            RemovalKind::Server => "You were kicked or banned, or the server was deleted.".to_owned(),
        };
        if removal.while_closed {
            body = format!("While Kubecord was closed. {body}");
        }
        let id = format!("removal-{account}-{}", removal.id);
        self.removal_notice(account, &id, &headline(removal), body.trim(), removal.icon.clone());
    }

    /// A removal notification: on the desktop (clicking it opens the
    /// Removals list), or, with desktop notifications off, at the top of
    /// the window.
    fn removal_notice(self: &Rc<Self>, account: AccountId, id: &str, title: &str, body: &str, icon: Option<String>) {
        let mut body = body.to_owned();
        if self.several_accounts() {
            let on = format!("On {}.", self.account_label(account));
            body = if body.is_empty() { on } else { format!("{body} {on}") };
        }
        if !self.capture.borrow().notify_desktop {
            let app = self.clone();
            self.notify(title, Some(("Show All", Box::new(move || app.show_removals()))), 15);
            return;
        }
        self.count_unseen();
        let app = self.clone();
        let (id, title) = (id.to_owned(), title.to_owned());
        let send = move |icon: Option<std::path::PathBuf>| {
            app.send_desktop_action(&id, &title, &body, REMOVALS_ACTION, &account.to_string(), icon, false);
        };
        match icon {
            Some(url) if !crate::notifications::dry_run() => self.images.file(&url, "png", send),
            _ => send(None),
        }
    }

    /// The Removals list of the active account: who dropped it, and when.
    pub(crate) fn show_removals(self: &Rc<Self>) {
        let Some((account, _, _)) = self.active() else {
            return;
        };
        let Some((user_id, _)) = self.account_owner(account) else {
            self.set_status("Removals show once the account is logged in");
            return;
        };
        let dialog = adw::Dialog::new();
        dialog.set_title("Removals");
        dialog.set_content_width(480);
        dialog.set_content_height(560);
        let header = adw::HeaderBar::new();
        let clear = gtk::Button::with_label("Clear");
        clear.set_tooltip_text(Some("Empty the list"));
        header.pack_start(&clear);
        let view = adw::ToolbarView::new();
        view.add_top_bar(&header);
        let body = gtk::Box::new(gtk::Orientation::Vertical, 0);
        view.set_content(Some(&body));
        dialog.set_child(Some(&view));

        let fill = {
            let app = self.clone();
            let body = body.clone();
            let clear = clear.clone();
            move || {
                while let Some(child) = body.first_child() {
                    body.remove(&child);
                }
                let removals = with_saved(user_id, |saved| saved.removals.clone());
                clear.set_sensitive(!removals.is_empty());
                if removals.is_empty() {
                    let page = adw::StatusPage::new();
                    page.set_icon_name(Some("system-users-symbolic"));
                    page.set_title("No Removals");
                    page.set_description(Some(if app.capture.borrow().relationship_notifier {
                        "When a friend, a group DM or a server drops you, it's listed here."
                    } else {
                        "Removal Notices are off. Turn them on in Settings → Features."
                    }));
                    page.set_vexpand(true);
                    body.append(&page);
                    return;
                }
                let list = gtk::ListBox::new();
                list.set_selection_mode(gtk::SelectionMode::None);
                list.add_css_class("boxed-list");
                list.set_margin_top(12);
                list.set_margin_bottom(12);
                list.set_margin_start(12);
                list.set_margin_end(12);
                list.set_valign(gtk::Align::Start);
                for removal in removals.iter().rev() {
                    list.append(&app.removal_row(removal));
                }
                let scroll = gtk::ScrolledWindow::new();
                crate::smooth_scroll::attach(&scroll);
                scroll.set_hscrollbar_policy(gtk::PolicyType::Never);
                scroll.set_vexpand(true);
                scroll.set_child(Some(&list));
                body.append(&scroll);
            }
        };
        fill();
        clear.connect_clicked(move |_| {
            with_saved(user_id, |saved| saved.removals.clear());
            write_saved(user_id);
            fill();
        });
        dialog.present(Some(&self.window));
    }

    fn removal_row(&self, removal: &Removal) -> adw::ActionRow {
        let row = adw::ActionRow::new();
        row.set_title(&glib::markup_escape_text(&removal.name));
        let when = ago(removal.at);
        let subtitle = if removal.while_closed {
            format!("{} · while Kubecord was closed (found {when})", what(removal))
        } else {
            format!("{} · {when}", what(removal))
        };
        row.set_subtitle(&subtitle);
        row.set_subtitle_lines(0);
        let avatar = adw::Avatar::new(40, Some(&removal.name), true);
        if let Some(url) = &removal.icon {
            self.images.set_avatar(&avatar, url);
        }
        row.add_prefix(&avatar);
        row
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn removal(kind: RemovalKind, name: &str) -> Removal {
        Removal { kind, id: name.into(), name: name.into(), icon: None, at: 0, while_closed: true }
    }

    #[test]
    fn notices_say_what_happened() {
        assert_eq!(headline(&removal(RemovalKind::Friend, "Ada")), "Ada removed you as a friend");
        assert_eq!(headline(&removal(RemovalKind::Server, "Rust")), "You're no longer in Rust");
        let (title, body) = summary(&[
            removal(RemovalKind::Friend, "Ada"),
            removal(RemovalKind::Friend, "Grace"),
            removal(RemovalKind::Server, "Rust"),
            removal(RemovalKind::Server, "Nix"),
            removal(RemovalKind::Group, "Pals"),
        ]);
        assert_eq!(title, "Dropped by 2 friends, 1 group DM, 2 servers while Kubecord was closed");
        assert_eq!(body, "Ada, Grace, Rust, Nix, Pals");
    }

    #[test]
    fn each_kind_has_its_own_switch() {
        let mut prefs = CapturePreferences {
            relationship_notifier: true,
            notify_group_removed: false,
            ..Default::default()
        };
        assert!(wanted(&prefs, RemovalKind::Friend));
        assert!(!wanted(&prefs, RemovalKind::Group));
        prefs.relationship_notifier = false;
        assert!(!wanted(&prefs, RemovalKind::Friend));
    }
}
