//! The friends page shown on the home view.

use std::rc::Rc;

use gtk::prelude::*;
use libadwaita as adw;
use libadwaita::prelude::*;

use kc_core::Snowflake;
use kc_http::cdn;
use kc_state::Relationship;

use crate::session::FriendsTab;
use crate::shell::AppState;
use crate::widgets::{
    avatar_with_status, clear_box, empty_state, icon_button, label, status_label,
};

#[derive(Hash)]
struct FriendRow {
    id: Snowflake,
    name: String,
    username: String,
    /// The name they gave themselves (`name` may be one given to them).
    global_name: String,
    avatar: String,
    status: String,
    summary: Option<String>,
    /// When they were last seen, while they are offline.
    seen: Option<String>,
    kind: u8,
}

/// The friends list on screen, so a change redraws the rows it changed.
struct Shown {
    tab: FriendsTab,
    /// The account it is of.
    account: Option<crate::session::AccountId>,
    /// The Removals button is there.
    removals: bool,
    count: gtk::Label,
    list: gtk::ListBox,
    search: gtk::SearchEntry,
    /// Stands in place of the list if nobody matches.
    no_match: gtk::Label,
    /// How many have rows (more as it is scrolled), and how many there are.
    limit: usize,
    total: usize,
    /// The rows, in order: whose, a hash of what each shows, and the row.
    rows: Vec<(Snowflake, u64, adw::ActionRow)>,
}

thread_local! {
    static SHOWN: std::cell::RefCell<Option<Shown>> = const { std::cell::RefCell::new(None) };
}

fn looks(row: &FriendRow) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    row.hash(&mut hasher);
    hasher.finish()
}

/// The friends in the list, and their rows (for the `long-lists` demo).
pub(crate) fn shown_friends() -> Vec<u64> {
    SHOWN.with_borrow(|shown| shown.iter().flat_map(|shown| &shown.rows).map(|(id, _, _)| id.get()).collect())
}

pub(crate) fn shown_rows() -> Vec<adw::ActionRow> {
    SHOWN.with_borrow(|shown| shown.iter().flat_map(|shown| &shown.rows).map(|(_, _, row)| row.clone()).collect())
}

/// The search box over the list.
pub(crate) fn search() -> Option<gtk::SearchEntry> {
    SHOWN.with_borrow(|shown| shown.as_ref().map(|shown| shown.search.clone()))
}

fn heading(tab: FriendsTab, count: usize) -> String {
    let name = match tab {
        FriendsTab::Online => "ONLINE",
        FriendsTab::All => "ALL FRIENDS",
        FriendsTab::Pending => "PENDING",
        FriendsTab::Blocked => "BLOCKED",
    };
    format!("{name} — {count}")
}

impl AppState {
    /// Redraws the Friends page shortly, once for however many changes
    /// arrive meanwhile. Discord sends every friend's presence one by one
    /// as an account comes in; redrawn for each, a few hundred friends held
    /// the window still for half a minute.
    pub(crate) fn queue_friends(self: &Rc<Self>) {
        if !crate::widgets::ask_once(&self.friends_redraw_queued) {
            return;
        }
        let app = self.clone();
        gtk::glib::timeout_add_local_once(std::time::Duration::from_millis(80), move || {
            if crate::widgets::run_queued(&app.friends_redraw_queued) {
                let started = std::time::Instant::now();
                app.render_friends();
                let millis = started.elapsed().as_millis() as u64;
                if millis >= 16 && crate::logging::diagnostics() {
                    tracing::warn!(millis, "rebuilding the Friends page blocked the main thread");
                }
            }
        });
    }

    pub(crate) fn render_friends(self: &Rc<Self>) {
        // Drawn now: a queued redraw has nothing left to do.
        self.friends_redraw_queued.set(false);
        let Some(tab) = self.with_session(|session| session.friends_tab) else {
            clear_box(&self.friends_box);
            return;
        };

        let rows: Vec<FriendRow> = self
            .with_session(|session| {
                session.store.read(|state| {
                    let kinds: &[u8] = match tab {
                        FriendsTab::Online | FriendsTab::All => &[Relationship::FRIEND],
                        FriendsTab::Pending => &[
                            Relationship::INCOMING_REQUEST,
                            Relationship::OUTGOING_REQUEST,
                        ],
                        FriendsTab::Blocked => &[Relationship::BLOCKED],
                    };
                    kinds
                        .iter()
                        .flat_map(|kind| state.relationships_of(*kind))
                        .map(|(relationship, user)| FriendRow {
                            id: user.id,
                            name: state.display_name(None, user),
                            username: user.username.clone(),
                            global_name: user.global_name.clone().unwrap_or_default(),
                            avatar: cdn::user_avatar(user.id, user.avatar.as_deref(), 80),
                            status: state.dot_status(user.id),
                            summary: state
                                .presence(user.id)
                                .and_then(|presence| presence.summary()),
                            seen: crate::last_seen::seen(state, user.id),
                            kind: relationship.kind,
                        })
                        .filter(|row| tab != FriendsTab::Online || row.status != "offline")
                        .collect()
                })
            })
            .unwrap_or_default();

        // The tab on screen keeps its rows, but for those that changed: built
        // again whole at every friend's status, it held the window (and lost
        // what was typed above it).
        if self.update_friends(tab, &rows) {
            return;
        }
        // What is searched for is searched for in each tab.
        let account = self.model.borrow().active;
        let query = SHOWN.take().filter(|shown| shown.account == account).map(|shown| shown.search.text());
        clear_box(&self.friends_box);

        // Tabs.
        let tabs = gtk::Box::new(gtk::Orientation::Horizontal, 0);
        tabs.add_css_class("linked");
        tabs.set_halign(gtk::Align::Start);
        let mut group: Option<gtk::ToggleButton> = None;
        for (value, text) in [
            (FriendsTab::Online, "Online"),
            (FriendsTab::All, "All"),
            (FriendsTab::Pending, "Pending"),
            (FriendsTab::Blocked, "Blocked"),
        ] {
            let button = gtk::ToggleButton::with_label(text);
            button.set_active(tab == value);
            match &group {
                Some(first) => button.set_group(Some(first)),
                None => group = Some(button.clone()),
            }
            let app = self.clone();
            button.connect_toggled(move |button| {
                if button.is_active() {
                    app.with_session_mut(|session| session.friends_tab = value);
                    app.render_friends();
                }
            });
            tabs.append(&button);
        }

        // Add friend.
        let add_entry = gtk::Entry::new();
        add_entry.set_placeholder_text(Some("Add a friend by username"));
        add_entry.set_hexpand(true);
        let add_button = gtk::Button::with_label("Send Request");
        add_button.add_css_class("suggested-action");
        let submit = {
            let app = self.clone();
            let entry = add_entry.clone();
            move || {
                let username = entry.text().trim().trim_start_matches('@').to_owned();
                if username.is_empty() {
                    return;
                }
                entry.set_text("");
                app.send_friend_request(username);
            }
        };
        let on_activate = submit.clone();
        add_entry.connect_activate(move |_| on_activate());
        add_button.connect_clicked(move |_| submit());
        let add_row = gtk::Box::new(gtk::Orientation::Horizontal, 8);
        add_row.append(&add_entry);
        add_row.append(&add_button);

        let top = gtk::Box::new(gtk::Orientation::Vertical, 12);
        top.set_margin_top(16);
        top.set_margin_start(16);
        top.set_margin_end(16);
        top.set_margin_bottom(12);
        // With Removal Notices on: who dropped you, beside the tabs.
        let tab_row = gtk::Box::new(gtk::Orientation::Horizontal, 8);
        tabs.set_hexpand(true);
        tab_row.append(&tabs);
        if self.capture.borrow().relationship_notifier {
            let removals = gtk::Button::with_label("Removals");
            removals.add_css_class("flat");
            removals.set_tooltip_text(Some("Friends, group DMs and servers that dropped you"));
            let app = self.clone();
            removals.connect_clicked(move |_| app.show_removals());
            tab_row.append(&removals);
        }
        top.append(&tab_row);
        top.append(&add_row);
        self.friends_box.append(&top);

        // Not logged in yet: the friends list has not arrived, so an empty
        // one would say nobody is there.
        let loading = self
            .with_session(|session| !matches!(session.connection, crate::session::ConnState::Ready))
            .unwrap_or(false);
        if rows.is_empty() && loading {
            let spinner = crate::widgets::loader(40);
            let page = adw::StatusPage::new();
            page.set_title("Logging In…");
            page.set_description(Some("Your friends show up once Discord has sent your account."));
            page.set_child(Some(&spinner));
            page.set_vexpand(true);
            self.friends_box.append(&page);
            return;
        }
        if rows.is_empty() {
            let (title, description) = match tab {
                FriendsTab::Online => ("No One Is Online", "Friends who are online appear here."),
                FriendsTab::All => ("No Friends Yet", "Send a request with the box above."),
                FriendsTab::Pending => ("No Pending Requests", ""),
                FriendsTab::Blocked => ("No Blocked Users", ""),
            };
            self.friends_box
                .append(&empty_state("system-users-symbolic", title, description));
            return;
        }

        let (now, later) = (Rc::downgrade(self), Rc::downgrade(self));
        let hint = match tab {
            FriendsTab::Online | FriendsTab::All => "Search friends",
            FriendsTab::Pending => "Search requests",
            FriendsTab::Blocked => "Search blocked users",
        };
        let search = crate::find::search_box(
            hint,
            move || {
                if let Some(app) = now.upgrade() {
                    app.render_friends();
                }
            },
            move || {
                if let Some(app) = later.upgrade() {
                    app.queue_friends();
                }
            },
        );
        let app = Rc::downgrade(self);
        search.connect_activate(move |search| {
            let first = SHOWN.with_borrow(|shown| shown.as_ref()?.rows.first().map(|(id, _, _)| *id));
            if let (Some(app), Some(id)) = (app.upgrade(), first)
                && !search.text().trim().is_empty()
                && matches!(tab, FriendsTab::Online | FriendsTab::All)
            {
                app.open_dm_with(id);
            }
        });
        top.append(&search);

        let count = label(&heading(tab, rows.len()), &["kc-category"]);
        count.set_margin_start(20);
        count.set_margin_bottom(6);
        self.friends_box.append(&count);

        let list = crate::widgets::card_list();
        list.set_margin_start(16);
        list.set_margin_end(16);
        list.set_margin_bottom(16);
        self.friends_box.append(&list);
        let no_match = label("", &["dim-label"]);
        no_match.set_margin_top(24);
        no_match.set_wrap(true);
        no_match.set_visible(false);
        self.friends_box.append(&no_match);
        SHOWN.set(Some(Shown {
            tab,
            account: self.model.borrow().active,
            removals: self.capture.borrow().relationship_notifier,
            count,
            list,
            search: search.clone(),
            no_match,
            limit: crate::widgets::list_step(),
            total: 0,
            rows: Vec::new(),
        }));
        // Not before it is known to `SHOWN`: this draws the list too.
        match query.filter(|query| !query.trim().is_empty()) {
            Some(query) => search.set_text(&query),
            None => _ = self.update_friends(tab, &rows),
        }
    }

    /// Makes the list on screen show `rows`. False when it is not a list of
    /// this tab, or there is nobody to list.
    fn update_friends(self: &Rc<Self>, tab: FriendsTab, rows: &[FriendRow]) -> bool {
        let account = self.model.borrow().active;
        let removals = self.capture.borrow().relationship_notifier;
        SHOWN.with_borrow_mut(|shown| {
            let Some(shown) = shown.as_mut().filter(|shown| {
                (shown.tab, shown.account, shown.removals) == (tab, account, removals)
                    && shown.list.parent().is_some()
                    && !rows.is_empty()
            }) else {
                return false;
            };
            let query = shown.search.text();
            let searching = !query.trim().is_empty();
            let rows: Vec<&FriendRow> = rows
                .iter()
                .filter(|row| !searching || crate::find::matches(&query, &[&row.name, &row.username, &row.global_name]))
                .collect();
            shown.no_match.set_label(&format!("Nobody here matches “{}”", query.trim()));
            shown.no_match.set_visible(rows.is_empty());
            shown.list.set_visible(!rows.is_empty());
            shown.total = rows.len();
            shown.count.set_label(&heading(tab, rows.len()));
            let rows = &rows[..rows.len().min(shown.limit)];
            let wanted: std::collections::HashSet<Snowflake> = rows.iter().map(|row| row.id).collect();
            let gone = shown.rows.extract_if(.., |(id, _, _)| !wanted.contains(id)).map(|(_, _, row)| row);
            let gone: Vec<gtk::Widget> = gone.inspect(|row| shown.list.remove(row)).map(|row| row.upcast()).collect();
            crate::widgets::drop_later(gone);
            // A few new or changed ones a frame; the others keep how they
            // looked, or wait, until the next.
            let (mut at, mut made, mut left) = (0, 0, false);
            for friend in rows {
                let looks = looks(friend);
                let old = shown.rows.iter().position(|(id, _, _)| *id == friend.id);
                if made >= crate::widgets::list_step() && old.is_none_or(|old| shown.rows[old].1 != looks) {
                    left = true;
                    if old.is_none() {
                        continue;
                    }
                }
                let old_looks = old.map(|old| shown.rows[old].1);
                let looks = if left { old_looks.unwrap_or(looks) } else { looks };
                if old == Some(at) && old_looks == Some(looks) {
                    at += 1;
                    continue;
                }
                let kept = old.map(|old| {
                    let (_, before, row) = shown.rows.remove(old);
                    shown.list.remove(&row);
                    (before, row)
                });
                let row = match kept {
                    Some((before, row)) if before == looks => row,
                    _ => {
                        made += 1;
                        let row = self.friend_row(friend);
                        // What a search finds is there at once.
                        if old.is_none() && !searching {
                            crate::motion::arrive(&row, "kc-arrive-row");
                        }
                        row
                    }
                };
                shown.list.insert(&row, at as i32);
                shown.rows.insert(at, (friend.id, looks, row));
                at += 1;
            }
            if left && !self.friends_redraw_queued.replace(true) {
                let app = Rc::downgrade(self);
                crate::widgets::after_next_paint(&shown.list, move || {
                    if let Some(app) = app.upgrade()
                        && app.friends_redraw_queued.replace(false)
                    {
                        app.render_friends();
                    }
                });
            }
            let row = shown.rows.last().map(|(_, _, row)| row.clone().upcast());
            crate::widgets::leave_room(&self.friends_box, row.as_ref(), shown.total.saturating_sub(shown.rows.len()));
            if shown.limit < shown.total {
                crate::widgets::has_more_rows(&shown.list);
            }
            true
        })
    }

    /// The Friends page was scrolled near its end: more rows, if it has any.
    pub(crate) fn more_friends(self: &Rc<Self>) {
        let more = SHOWN.with_borrow_mut(|shown| {
            shown.as_mut().is_some_and(|shown| {
                let more = shown.limit < shown.total && shown.list.is_mapped();
                if more {
                    shown.limit += crate::widgets::list_step();
                }
                more
            })
        });
        if more {
            self.render_friends();
        }
    }

    fn friend_row(self: &Rc<Self>, friend: &FriendRow) -> adw::ActionRow {
        let row = adw::ActionRow::new();
        row.set_title(&glib::markup_escape_text(&friend.name));
        let subtitle = match friend.kind {
            Relationship::INCOMING_REQUEST => "Incoming friend request".to_owned(),
            Relationship::OUTGOING_REQUEST => "Outgoing friend request".to_owned(),
            Relationship::BLOCKED => friend.username.clone(),
            _ => friend
                .summary
                .clone()
                .or_else(|| friend.seen.clone())
                .unwrap_or_else(|| status_label(&friend.status).to_owned()),
        };
        row.set_subtitle(&glib::markup_escape_text(&subtitle));
        // One line, so that all are equally high; the pointer shows the rest.
        row.set_subtitle_lines(1);
        row.set_title_lines(1);
        row.set_tooltip_text(Some(&subtitle));

        let avatar = self.images.avatar(40, &friend.name, Some(&friend.avatar));
        let avatar = self.wear(&avatar, Some(&friend.avatar), self.decoration_of(None, friend.id), false);
        crate::nitro::plays_over(&avatar, &row);
        if friend.kind == Relationship::FRIEND {
            row.add_prefix(&avatar_with_status(&avatar, &friend.status));
        } else {
            row.add_prefix(&avatar);
        }

        let id = friend.id;
        let action = |icon: &str, tooltip: &str| {
            let button = icon_button(icon, tooltip);
            button.set_valign(gtk::Align::Center);
            button
        };
        match friend.kind {
            Relationship::FRIEND => {
                let message = action("mail-send-symbolic", "Message");
                let app = self.clone();
                message.connect_clicked(move |_| app.open_dm_with(id));
                row.add_suffix(&message);
                let remove = action("user-trash-symbolic", "Remove Friend");
                let app = self.clone();
                let name = friend.name.clone();
                remove.connect_clicked(move |_| {
                    app.confirm_relationship_removal(id, &format!("Remove {name} as a friend?"));
                });
                row.add_suffix(&remove);
                row.set_activatable(true);
                let app = self.clone();
                row.connect_activated(move |_| app.open_dm_with(id));
            }
            Relationship::INCOMING_REQUEST => {
                let accept = action("object-select-symbolic", "Accept");
                accept.add_css_class("success");
                let app = self.clone();
                accept.connect_clicked(move |_| {
                    let Some((_, http, _)) = app.active() else {
                        return;
                    };
                    app.with_captcha(
                        "Discord wants to make sure you're human before it accepts this friend request.",
                        move |captcha| {
                            let http = http.clone();
                            async move { http.accept_friend(id, "Friends", captcha.as_ref()).await }
                        },
                        move |app, result| match result {
                            Ok(()) => {}
                            Err(error) if error.is_captcha() => app.captcha_needed(
                                "Discord wants a captcha solved to accept this friend request.",
                                &format!("https://discord.com/users/{id}"),
                            ),
                            Err(error) => app.set_status(&format!("Could not accept: {error}")),
                        },
                    );
                });
                row.add_suffix(&accept);
                let decline = action("window-close-symbolic", "Decline");
                let app = self.clone();
                decline.connect_clicked(move |_| app.remove_relationship(id, "Friends"));
                row.add_suffix(&decline);
            }
            Relationship::OUTGOING_REQUEST => {
                let cancel = action("window-close-symbolic", "Cancel Request");
                let app = self.clone();
                cancel.connect_clicked(move |_| app.remove_relationship(id, "Friends"));
                row.add_suffix(&cancel);
            }
            _ => {
                let unblock = gtk::Button::with_label("Unblock");
                unblock.set_valign(gtk::Align::Center);
                let app = self.clone();
                unblock.connect_clicked(move |_| app.remove_relationship(id, "Friends"));
                row.add_suffix(&unblock);
            }
        }
        row
    }

    fn send_friend_request(self: &Rc<Self>, username: String) {
        self.guard(crate::safety::Action::FriendRequest, move |app| app.request_friend(username));
    }

    /// Sends a friend request by username (after the safety limits allowed it).
    fn request_friend(self: &Rc<Self>, username: String) {
        let Some((_, http, _)) = self.active() else {
            return;
        };
        let shown = username.clone();
        self.with_captcha(
            "Discord wants to make sure you're human before it sends your friend request.",
            move |captcha| {
                let http = http.clone();
                let username = username.clone();
                async move { http.add_friend(&username, captcha.as_ref()).await }
            },
            move |app, result| match result {
                Ok(()) => app.set_status(&format!("Friend request sent to {shown}")),
                Err(error) if error.is_captcha() => app.captcha_needed(
                    "Discord wants a captcha solved to send this friend request.",
                    "https://discord.com/channels/@me",
                ),
                Err(error) => app.set_status(&format!("Could not send request: {error}")),
            },
        );
    }

    /// Removes a friend, declines or cancels a request, or unblocks.
    /// `location` is where it was done, as the web client reports it
    /// (`Friends`, `ContextMenu`, `DMUserContextMenu`).
    pub(crate) fn remove_relationship(self: &Rc<Self>, user_id: Snowflake, location: &'static str) {
        let Some((account, http, _)) = self.active() else {
            return;
        };
        // Not "removed you as a friend" when its event comes back.
        crate::account_watch::expect_removal(account, user_id);
        self.spawn(
            async move { http.remove_relationship(user_id, location).await },
            |app, result| {
                if let Err(error) = result {
                    app.set_status(&format!("Request failed: {error}"));
                }
            },
        );
    }

    fn confirm_relationship_removal(self: &Rc<Self>, user_id: Snowflake, question: &str) {
        let dialog = adw::AlertDialog::new(Some(question), None);
        dialog.add_responses(&[("cancel", "Cancel"), ("remove", "Remove")]);
        dialog.set_response_appearance("remove", adw::ResponseAppearance::Destructive);
        dialog.set_default_response(Some("cancel"));
        dialog.set_close_response("cancel");
        let app = self.clone();
        dialog.connect_response(None, move |_, response| {
            if response == "remove" {
                app.remove_relationship(user_id, "Friends");
            }
        });
        dialog.present(Some(&self.window));
    }

    /// Opens the DM with a user, creating the channel when none exists.
    pub(crate) fn open_dm_with(self: &Rc<Self>, user_id: Snowflake) {
        let Some((_, http, store)) = self.active() else {
            return;
        };
        if let Some(channel) = store.read(|state| state.dm_with(user_id).cloned()) {
            self.open_channel(channel);
            return;
        }
        self.guard(crate::safety::Action::NewDm, move |app| app.create_dm_with(http, store, user_id));
    }

    /// Opens a new DM with a user (after the safety limits allowed it).
    fn create_dm_with(self: &Rc<Self>, http: kc_http::HttpClient, store: kc_state::Store, user_id: Snowflake) {
        self.spawn(
            async move { http.create_dm(user_id).await },
            move |app, result| match result {
                Ok(channel) => {
                    // The gateway also announces the channel; storing it now
                    // lets the view open without waiting for that.
                    store.apply(
                        "CHANNEL_CREATE",
                        &serde_json::to_value(&channel).unwrap_or_default(),
                    );
                    let stored = store.read(|state| state.channels.get(&channel.id).cloned());
                    app.open_channel(stored.unwrap_or(channel));
                }
                Err(error) => app.set_status(&format!("Could not open the conversation: {error}")),
            },
        );
    }
}
