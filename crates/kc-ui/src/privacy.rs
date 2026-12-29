//! Who may write to you, see what you play and send you friend requests:
//! Settings → Privacy for the defaults, and "Privacy Settings" in a server's
//! menu for that server. These are Discord's own settings, the same in its
//! apps; `kc_state::privacy` tells how they are kept.

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::Rc;

use gtk::glib;
use gtk::prelude::*;
use kc_app::session::AccountId;
use kc_core::Snowflake;
use kc_state::privacy::{InServer, PrivacySettings, ShareActivity, friend_source};
use libadwaita as adw;
use libadwaita::prelude::*;

use crate::settings_panel::{page_box, section_title};
use crate::shell::AppState;
use crate::video_setup::spawn_local;

type Refresh = Rc<dyn Fn(&PrivacySettings)>;

/// What goes to Discord of one account: one change at a time, so that the
/// last one made is the last to arrive. The store has it once Discord does.
struct Saving {
    sending: PrivacySettings,
    /// Changed again since.
    next: Option<PrivacySettings>,
}

thread_local! {
    static SAVING: RefCell<HashMap<AccountId, Saving>> = RefCell::default();
    /// The switches on screen, each with what puts it as it is now.
    static SHOWN: RefCell<Vec<(glib::WeakRef<gtk::Widget>, Refresh)>> = const { RefCell::new(Vec::new()) };
    /// Set while the switches are put as the settings are.
    static QUIET: Cell<bool> = const { Cell::new(false) };
}

/// Keeps `row` as the settings are for as long as it lives.
fn follow(row: &impl IsA<gtk::Widget>, now: &PrivacySettings, refresh: Refresh) {
    QUIET.set(true);
    refresh(now);
    QUIET.set(false);
    SHOWN.with_borrow_mut(|shown| {
        shown.retain(|(row, _)| row.upgrade().is_some());
        shown.push((row.as_ref().downgrade(), refresh));
    });
}

impl AppState {
    /// The settings as last chosen here, or else as Discord sent them.
    fn privacy(&self) -> Option<PrivacySettings> {
        let account = self.model.borrow().active?;
        let chosen = SAVING.with_borrow(|saving| {
            saving.get(&account).map(|saving| saving.next.as_ref().unwrap_or(&saving.sending).clone())
        });
        chosen.or_else(|| self.with_session(|session| session.store.read(|state| state.privacy.clone())).flatten())
    }

    /// Puts every switch on screen as the settings are now.
    pub(crate) fn show_privacy_changes(&self) {
        let rows: Vec<Refresh> = SHOWN.with_borrow(|shown| {
            shown.iter().filter(|(row, _)| row.upgrade().is_some()).map(|(_, refresh)| refresh.clone()).collect()
        });
        if rows.is_empty() {
            return;
        }
        if let Some(now) = self.privacy() {
            QUIET.set(true);
            rows.iter().for_each(|refresh| refresh(&now));
            QUIET.set(false);
        }
    }

    /// Changes the settings here at once, and at Discord.
    fn change_privacy(self: &Rc<Self>, change: impl FnOnce(&mut PrivacySettings)) {
        let (Some((account, _, _)), Some(before)) = (self.active(), self.privacy()) else { return };
        let mut chosen = before.clone();
        change(&mut chosen);
        if chosen == before {
            return;
        }
        let first = SAVING.with_borrow_mut(|saving| {
            if let Some(saving) = saving.get_mut(&account) {
                saving.next = Some(chosen);
                return false;
            }
            saving.insert(account, Saving { sending: chosen, next: None });
            true
        });
        self.show_privacy_changes();
        if first {
            self.save_privacy(account);
        }
    }

    fn save_privacy(self: &Rc<Self>, account: AccountId) {
        let session = self.model.borrow().sessions.get(&account).map(|session| (session.http.clone(), session.store.clone()));
        let sending = SAVING.with_borrow(|saving| saving.get(&account).map(|saving| saving.sending.clone()));
        let (Some((http, store)), Some(sending)) = (session, sending) else {
            SAVING.with_borrow_mut(|saving| saving.remove(&account));
            return;
        };
        let fake = crate::demo::fake_rest();
        let sent = sending.clone();
        spawn_local(
            self,
            async move { if fake { Ok(()) } else { http.set_privacy(&sending).await } },
            move |app, result| {
                let next = SAVING.with_borrow_mut(|saving| saving.remove(&account)).and_then(|saving| saving.next);
                match result {
                    Ok(()) => {
                        store.write(|state| state.privacy = Some(sent));
                        if let Some(sending) = next {
                            SAVING.with_borrow_mut(|saving| saving.insert(account, Saving { sending, next: None }));
                            app.save_privacy(account);
                        } else {
                            app.set_status("Privacy settings saved");
                        }
                    }
                    Err(error) => {
                        // Back to what Discord has.
                        app.show_privacy_changes();
                        app.set_status(&format!("Could not save the privacy settings: {}", error.describe()));
                    }
                }
            },
        );
    }

    /// A switch for one of the settings.
    fn privacy_switch(
        self: &Rc<Self>,
        group: &adw::PreferencesGroup,
        (title, subtitle): (&str, &str),
        get: impl Fn(&PrivacySettings) -> bool + 'static,
        set: impl Fn(&Rc<AppState>, bool) + 'static,
    ) -> adw::SwitchRow {
        let row = adw::SwitchRow::new();
        row.set_title(title);
        row.set_subtitle(subtitle);
        row.set_subtitle_lines(0);
        let weak = row.downgrade();
        let refresh: Refresh = Rc::new(move |now| {
            if let Some(row) = weak.upgrade() {
                row.set_active(get(now));
            }
        });
        follow(&row, &self.privacy().unwrap_or_default(), refresh);
        let app = self.clone();
        row.connect_active_notify(move |row| {
            if !QUIET.get() {
                set(&app, row.is_active());
            }
        });
        group.add(&row);
        row
    }

    /// Who may do what in one server.
    pub(crate) fn show_server_privacy(self: &Rc<Self>, guild: Snowflake) {
        let name = self
            .with_session(|session| session.store.read(|state| state.guilds.get(&guild).map(|guild| guild.name.clone())))
            .flatten()
            .unwrap_or_default();
        let dialog = adw::Dialog::new();
        dialog.set_title("Privacy Settings");
        dialog.set_content_width(480);
        let header = adw::HeaderBar::new();
        header.set_title_widget(Some(&adw::WindowTitle::new("Privacy Settings", &name)));
        let view = adw::ToolbarView::new();
        view.add_top_bar(&header);
        let page = adw::PreferencesPage::new();
        view.set_content(Some(&page));
        dialog.set_child(Some(&view));
        if self.privacy().is_none() {
            let group = adw::PreferencesGroup::new();
            group.set_description(Some("Discord has not sent your privacy settings yet. Try again in a moment."));
            page.add(&group);
            dialog.present(Some(&self.window));
            return;
        }
        for (heading, rows) in [
            (
                "Messages",
                [
                    (InServer::Messages, "Direct Messages", "Other members of this server may send you direct messages."),
                    (
                        InServer::FilterRequests,
                        "Message Requests",
                        "Messages from members you may not know wait in Message Requests first.",
                    ),
                ],
            ),
            (
                "Activity",
                [
                    (InServer::Activity, "Share My Activity", "Members of this server see what you play."),
                    (InServer::Joining, "Activity Joining", "Members of this server may join what you play."),
                ],
            ),
        ] {
            let group = adw::PreferencesGroup::new();
            group.set_title(heading);
            for (what, title, subtitle) in rows {
                // No direct messages, no requests either: as Discord has it.
                let needs = (what == InServer::FilterRequests).then_some(InServer::Messages);
                let row = self.privacy_switch(
                    &group,
                    (title, subtitle),
                    move |now| now.allows(what, guild) && needs.is_none_or(|needs| now.allows(needs, guild)),
                    move |app, on| app.change_privacy(|privacy| privacy.allow(what, guild, on)),
                );
                if let Some(needs) = needs {
                    self.privacy_needs(&row, move |now| now.allows(needs, guild));
                }
            }
            page.add(&group);
        }
        let defaults = adw::PreferencesGroup::new();
        let row = adw::ActionRow::new();
        row.set_title("Defaults for New Servers");
        row.set_subtitle("And who may send you friend requests.");
        row.set_activatable(true);
        row.add_suffix(&gtk::Image::from_icon_name(crate::widgets::first_icon(&["go-next-symbolic", "pan-end-symbolic"])));
        let (app, open) = (self.clone(), dialog.downgrade());
        row.connect_activated(move |_| {
            if let Some(dialog) = open.upgrade() {
                dialog.close();
            }
            app.show_settings_page("privacy");
        });
        defaults.add(&row);
        page.add(&defaults);
        dialog.present(Some(&self.window));
    }

    /// `row` can be changed only while `when` holds.
    fn privacy_needs(&self, row: &adw::SwitchRow, when: impl Fn(&PrivacySettings) -> bool + 'static) {
        let weak = row.downgrade();
        let refresh: Refresh = Rc::new(move |now| {
            if let Some(row) = weak.upgrade() {
                row.set_sensitive(when(now));
            }
        });
        follow(row, &self.privacy().unwrap_or_default(), refresh);
    }

    /// Settings → Privacy.
    pub(crate) fn privacy_page(self: &Rc<Self>) -> gtk::Box {
        let page = page_box();
        page.append(&section_title("Privacy"));
        let intro = gtk::Label::new(Some(
            "These are your account's settings: Discord's own apps show and use the same. \
             The first two groups are for servers you join from now on; each server has its own under Privacy Settings in its right-click menu.",
        ));
        intro.set_wrap(true);
        intro.set_xalign(0.0);
        page.append(&intro);

        let messages = adw::PreferencesGroup::new();
        messages.set_title("Messages");
        self.privacy_switch(
            &messages,
            ("Direct Messages From Server Members", "Members of servers you join may send you direct messages."),
            PrivacySettings::messages_by_default,
            |app, on| {
                app.change_privacy(|privacy| privacy.set_messages_by_default(on));
                app.ask_for_all_servers(
                    if on { "Members of every server you are in could send you direct messages." } else { "Members of the servers you are in could no longer send you direct messages. Friends still can." },
                    move |privacy, all| privacy.deny_in(InServer::Messages, if on { &[] } else { all }),
                );
            },
        );
        let filter = self.privacy_switch(
            &messages,
            ("Message Requests From Server Members", "Messages from members you may not know wait in Message Requests first."),
            |now| now.messages_by_default() && now.filter_requests_by_default(),
            |app, on| {
                app.change_privacy(|privacy| privacy.set_filter_requests_by_default(on));
                app.ask_for_all_servers(
                    if on { "Messages from people you may not know would wait in Message Requests, for every server you are in." } else { "Messages from members of the servers you are in would come straight to you." },
                    move |privacy, all| privacy.deny_in(InServer::FilterRequests, if on { &[] } else { all }),
                );
            },
        );
        self.privacy_needs(&filter, PrivacySettings::messages_by_default);
        page.append(&messages);

        let activity = adw::PreferencesGroup::new();
        activity.set_title("Activity");
        activity.add(&self.share_activity_row());
        self.privacy_switch(
            &activity,
            ("Friends May Join", "Friends may join what you play without asking."),
            PrivacySettings::friends_may_join,
            |app, on| app.change_privacy(|privacy| privacy.set_friends_may_join(on)),
        );
        self.privacy_switch(
            &activity,
            ("Voice Channel May Join", "People in the same voice channel may join what you play."),
            PrivacySettings::voice_channel_may_join,
            |app, on| app.change_privacy(|privacy| privacy.set_voice_channel_may_join(on)),
        );
        page.append(&activity);

        let friends = adw::PreferencesGroup::new();
        friends.set_title("Friend Requests");
        friends.set_description(Some("Who may send you one."));
        for (source, title) in [
            (friend_source::ANYONE, "Everyone"),
            (friend_source::FRIENDS_OF_FRIENDS, "Friends of Friends"),
            (friend_source::SERVER_MEMBERS, "Server Members"),
        ] {
            self.privacy_switch(
                &friends,
                (title, ""),
                move |now| now.friend_requests_from(source),
                move |app, on| app.change_privacy(|privacy| privacy.set_friend_requests_from(source, on)),
            );
        }
        page.append(&friends);
        page.set_sensitive(self.privacy().is_some());
        page
    }

    fn share_activity_row(self: &Rc<Self>) -> adw::ComboRow {
        const CHOICES: [(ShareActivity, &str); 4] = [
            (ShareActivity::Everywhere, "In Every Server"),
            (ShareActivity::SmallServers, "In Servers Up to 200"),
            (ShareActivity::Nowhere, "In None"),
            (ShareActivity::Unset, "Discord Decides"),
        ];
        let row = adw::ComboRow::new();
        row.set_title("Share My Activity");
        row.set_subtitle("Whether members of servers you join see what you play. Friends always do.");
        row.set_subtitle_lines(0);
        // Never chosen shows as that; it cannot be chosen again.
        let unset = self.privacy().is_none_or(|now| now.activity_by_default() == ShareActivity::Unset);
        let names: Vec<&str> = CHOICES.iter().take(if unset { 4 } else { 3 }).map(|(_, name)| *name).collect();
        row.set_model(Some(&gtk::StringList::new(&names)));
        let weak = row.downgrade();
        let refresh: Refresh = Rc::new(move |now| {
            let at = CHOICES.iter().position(|(share, _)| *share == now.activity_by_default());
            if let (Some(row), Some(at)) = (weak.upgrade(), at) {
                row.set_selected(at as u32);
            }
        });
        follow(&row, &self.privacy().unwrap_or_default(), refresh);
        let app = self.clone();
        row.connect_selected_notify(move |row| {
            let Some((share, _)) = CHOICES.get(row.selected() as usize) else { return };
            if QUIET.get() || *share == ShareActivity::Unset {
                return;
            }
            let share = *share;
            app.change_privacy(|privacy| privacy.set_activity_by_default(share));
            let large: Vec<Snowflake> = app
                .with_session(|session| {
                    session.store.read(|state| {
                        let large = |guild: &&kc_state::Guild| guild.member_count.is_some_and(|count| count > ShareActivity::SMALL);
                        state.guilds.values().filter(large).map(|guild| guild.id).collect()
                    })
                })
                .unwrap_or_default();
            let (text, small) = match share {
                ShareActivity::Everywhere => ("Every server you are in would see what you play.", false),
                ShareActivity::SmallServers => ("Of the servers you are in, those of up to 200 would see what you play.", true),
                _ => ("None of the servers you are in would see what you play.", false),
            };
            app.ask_for_all_servers(text, move |privacy, all| {
                let deny: &[Snowflake] = match share {
                    ShareActivity::Everywhere => &[],
                    _ if small => &large,
                    _ => all,
                };
                privacy.deny_in(InServer::Activity, deny);
            });
        });
        row
    }

    /// Asks, as the web client does, whether a new default is also for the
    /// servers there are.
    fn ask_for_all_servers(self: &Rc<Self>, text: &str, apply: impl FnOnce(&mut PrivacySettings, &[Snowflake]) + 'static) {
        let Some((account, _, store)) = self.active() else { return };
        let all: Vec<Snowflake> = store.read(|state| state.guilds.keys().copied().collect());
        if all.is_empty() {
            return;
        }
        let dialog = adw::AlertDialog::new(
            Some("Change It in Your Servers Too?"),
            Some(&format!("{text}\n\nThis replaces what you set in each of them.")),
        );
        dialog.add_responses(&[("new", "Only New Servers"), ("all", "All My Servers")]);
        dialog.set_default_response(Some("new"));
        dialog.set_close_response("new");
        let app = self.clone();
        let apply = RefCell::new(Some(apply));
        dialog.connect_response(None, move |_, response| {
            if response == "all"
                && app.active().is_some_and(|(now, ..)| now == account)
                && let Some(apply) = apply.take()
            {
                app.change_privacy(|privacy| apply(privacy, &all));
            }
        });
        dialog.present(Some(&self.window));
    }
}
