//! Settings for New Servers (Settings → Features → Account): when the
//! account joins a server, the chosen notification settings are saved for
//! it on Discord, the way the web client's Notification Settings saves
//! them; then, if wanted, a dialog says what was set. Also the server's
//! own Notification Settings dialog (the server menu, and that dialog's
//! "Change for This Server").
//!
//! Each setting goes as its own `PATCH /users/@me/guilds/settings
//! {"guilds": {"<id>": {<one setting>}}}`, a moment apart, as toggling them
//! one by one in the web client's dialog sends them (its
//! `updateGuildNotificationSettings(guild, {suppress_everyone: …})`, and
//! `toggleCollapseGuild` → `{hide_muted_channels: …}`).

use std::rc::Rc;
use std::time::Duration;

use gtk::glib;
use gtk::prelude::*;
use libadwaita as adw;
use libadwaita::prelude::*;
use serde_json::{Value, json};

use kc_core::Snowflake;
use kc_state::GuildSettings;

use crate::session::AccountId;
use crate::settings::CapturePreferences;
use crate::shell::AppState;

/// From joining to the first setting: about when someone opening the
/// server's settings would.
const FIRST_AFTER: Duration = Duration::from_secs(2);
/// Between one setting and the next.
const BETWEEN: Duration = Duration::from_millis(800);

/// One setting to save: what the dialog lists, and the change sent.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Step {
    pub said: &'static str,
    pub payload: Value,
}

/// The settings to save for a server just joined: those chosen that it
/// does not have already.
pub(crate) fn steps(prefs: &CapturePreferences, current: Option<&GuildSettings>) -> Vec<Step> {
    let now = |read: fn(&GuildSettings) -> bool| current.is_some_and(read);
    let mut steps = Vec::new();
    let mut add = |wanted: bool, already: bool, said: &'static str, payload: Value| {
        if wanted && !already {
            steps.push(Step { said, payload });
        }
    };
    add(prefs.new_server_mute, now(|s| s.mute.muted), "Muted the server", kc_http::client::guild_mute_payload(true));
    add(
        prefs.new_server_suppress_everyone,
        now(|s| s.suppress_everyone),
        "Suppressed @everyone and @here",
        json!({"suppress_everyone": true}),
    );
    add(
        prefs.new_server_suppress_roles,
        now(|s| s.suppress_roles),
        "Suppressed all role @mentions",
        json!({"suppress_roles": true}),
    );
    add(
        prefs.new_server_mute_events,
        now(|s| s.mute_scheduled_events),
        "Muted new events",
        json!({"mute_scheduled_events": true}),
    );
    add(
        prefs.new_server_hide_muted_channels,
        now(|s| s.hide_muted_channels),
        "Hid muted channels",
        json!({"hide_muted_channels": true}),
    );
    // On is Discord's own default: only turning it off is a change.
    add(
        !prefs.new_server_mobile_push,
        !GuildSettings::mobile_push_of(current),
        "Turned off mobile push notifications",
        json!({"mobile_push": false}),
    );
    steps
}

impl AppState {
    /// The account joined a server: save the chosen settings for it.
    pub(crate) fn joined_server(self: &Rc<Self>, account: AccountId, guild_id: Snowflake, name: String) {
        let prefs = self.capture.borrow().clone();
        if !prefs.new_server_settings {
            return;
        }
        let Some((http, store)) = self
            .model
            .borrow()
            .sessions
            .get(&account)
            .map(|session| (session.http.clone(), session.store.clone()))
        else {
            return;
        };
        let current = store.read(|state| state.guild_settings.get(&Some(guild_id)).cloned());
        let steps = steps(&prefs, current.as_ref());
        if steps.is_empty() {
            return;
        }
        let said: Vec<&'static str> = steps.iter().map(|step| step.said).collect();
        let payloads: Vec<Value> = steps.into_iter().map(|step| step.payload).collect();
        let fake = crate::demo::fake_rest();
        self.spawn(
            async move {
                tokio::time::sleep(FIRST_AFTER).await;
                let mut answers = Vec::new();
                for (index, payload) in payloads.into_iter().enumerate() {
                    if index > 0 {
                        tokio::time::sleep(BETWEEN).await;
                    }
                    if fake {
                        // The demo: Discord's answer, made up.
                        let mut answer = payload;
                        answer["guild_id"] = json!(guild_id.to_string());
                        answers.push(answer);
                        continue;
                    }
                    match http.patch_guild_settings(Some(guild_id), payload).await {
                        Ok(answer) => answers.push(answer),
                        Err(error) => return (answers, Some(error)),
                    }
                }
                (answers, None)
            },
            move |app, (answers, error)| {
                let applied = answers.len();
                for answer in answers.into_iter().filter(Value::is_object) {
                    if fake {
                        // A made-up answer holds only its own change: fold it
                        // into what the store has, as a whole one would be.
                        let mut whole = store_settings_json(&store, Some(guild_id));
                        if let (Some(whole), Some(change)) = (whole.as_object_mut(), answer.as_object()) {
                            whole.extend(change.clone());
                        }
                        store.apply("USER_GUILD_SETTINGS_UPDATE", &whole);
                    } else {
                        store.apply("USER_GUILD_SETTINGS_UPDATE", &answer);
                    }
                }
                if let Some(error) = error {
                    app.set_status(&format!(
                        "Could not give {name} your new-server settings: {}",
                        error.describe()
                    ));
                }
                if applied > 0 && app.capture.borrow().new_server_popup {
                    app.new_server_dialog(account, guild_id, &name, &said[..applied]);
                }
            },
        );
    }

    /// Says which settings a server just joined was given.
    fn new_server_dialog(self: &Rc<Self>, account: AccountId, guild_id: Snowflake, name: &str, said: &[&str]) {
        let mut body = "These were saved for it:".to_owned();
        if self.several_accounts() {
            body = format!("On {}. {body}", self.account_label(account));
        }
        let dialog = adw::AlertDialog::new(Some(&format!("{name} joined with your new-server settings")), Some(&body));
        let extra = gtk::Box::new(gtk::Orientation::Vertical, 12);
        let list = gtk::Label::new(Some(&said.iter().map(|line| format!("• {line}")).collect::<Vec<_>>().join("\n")));
        list.set_xalign(0.0);
        list.set_wrap(true);
        list.set_halign(gtk::Align::Start);
        extra.append(&list);
        let note = gtk::Label::new(Some("You can choose these for every server you join in Settings → Features."));
        note.set_wrap(true);
        note.add_css_class("dim-label");
        note.add_css_class("caption");
        extra.append(&note);
        let again = gtk::CheckButton::with_label("Don't show this again");
        extra.append(&again);
        dialog.set_extra_child(Some(&extra));
        dialog.add_responses(&[("change", "Change for This Server"), ("ok", "OK")]);
        dialog.set_response_appearance("ok", adw::ResponseAppearance::Suggested);
        dialog.set_default_response(Some("ok"));
        dialog.set_close_response("ok");
        let app = self.clone();
        dialog.connect_response(None, move |_, response| {
            if again.is_active() {
                app.update_prefs(|prefs| prefs.new_server_popup = false);
            }
            if response == "change" {
                if app.model.borrow().active != Some(account) {
                    app.switch_account(account);
                }
                app.show_server_notifications(guild_id);
            }
        });
        dialog.present(Some(&self.window));
    }

    /// A server's notification settings for the active account, each saved
    /// to Discord as it is switched.
    pub(crate) fn show_server_notifications(self: &Rc<Self>, guild_id: Snowflake) {
        let Some((_, _, store)) = self.active() else {
            return;
        };
        let (name, settings) = store.read(|state| {
            (
                state.guilds.get(&guild_id).map(|guild| guild.name.clone()).unwrap_or_default(),
                state.guild_settings.get(&Some(guild_id)).cloned(),
            )
        });
        let dialog = adw::Dialog::new();
        dialog.set_title("Notification Settings");
        dialog.set_content_width(460);
        let header = adw::HeaderBar::new();
        let title = adw::WindowTitle::new("Notification Settings", &name);
        header.set_title_widget(Some(&title));
        let view = adw::ToolbarView::new();
        view.add_top_bar(&header);
        let page = adw::PreferencesPage::new();
        view.set_content(Some(&page));
        dialog.set_child(Some(&view));

        let group = adw::PreferencesGroup::new();
        page.add(&group);
        let now = |read: fn(&GuildSettings) -> bool| settings.as_ref().is_some_and(read);
        type Make = fn(bool) -> Value;
        let rows: [(String, &str, bool, Make); 6] = [
            (
                format!("Mute {name}"),
                "No unread marks or notifications unless you're mentioned.",
                now(|s| s.mute.muted),
                kc_http::client::guild_mute_payload,
            ),
            (
                "Suppress @everyone and @here".to_owned(),
                "",
                now(|s| s.suppress_everyone),
                |on| json!({"suppress_everyone": on}),
            ),
            (
                "Suppress All Role @mentions".to_owned(),
                "",
                now(|s| s.suppress_roles),
                |on| json!({"suppress_roles": on}),
            ),
            (
                "Mute New Events".to_owned(),
                "",
                now(|s| s.mute_scheduled_events),
                |on| json!({"mute_scheduled_events": on}),
            ),
            (
                "Mobile Push Notifications".to_owned(),
                "",
                GuildSettings::mobile_push_of(settings.as_ref()),
                |on| json!({"mobile_push": on}),
            ),
            (
                "Hide Muted Channels".to_owned(),
                "",
                now(|s| s.hide_muted_channels),
                |on| json!({"hide_muted_channels": on}),
            ),
        ];
        for (title, subtitle, active, make) in rows {
            let row = adw::SwitchRow::new();
            row.set_title(&glib::markup_escape_text(&title));
            if !subtitle.is_empty() {
                row.set_subtitle(subtitle);
            }
            row.set_active(active);
            let app = self.clone();
            row.connect_active_notify(move |row| {
                app.change_notification_settings(Some(guild_id), make(row.is_active()), "Notification settings saved");
            });
            group.add(&row);
        }
        let note = adw::PreferencesGroup::new();
        note.set_description(Some(
            "For every server you join: Settings → Features → Settings for New Servers.",
        ));
        page.add(&note);
        dialog.present(Some(&self.window));
    }
}

/// The store's settings for a server, in Discord's shape (for the demo's
/// made-up answers).
pub(crate) fn store_settings_json(store: &kc_state::Store, guild_id: Option<Snowflake>) -> Value {
    store.read(|state| {
        let settings = state.guild_settings.get(&guild_id).cloned().unwrap_or_default();
        json!({
            "guild_id": guild_id.map(|id| id.to_string()),
            "muted": settings.mute.muted,
            "mute_config": {"end_time": settings.mute.end_time},
            "flags": settings.flags,
            "suppress_everyone": settings.suppress_everyone,
            "suppress_roles": settings.suppress_roles,
            "mute_scheduled_events": settings.mute_scheduled_events,
            "hide_muted_channels": settings.hide_muted_channels,
            "mobile_push": GuildSettings::mobile_push_of(state.guild_settings.get(&guild_id)),
            "message_notifications": settings.message_notifications,
        })
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_settings_chosen_and_not_already_had_are_saved() {
        let mut prefs = CapturePreferences {
            new_server_settings: true,
            ..Default::default()
        };
        // The defaults: mute, both suppressions, mute events, push off.
        let said: Vec<_> = steps(&prefs, None).iter().map(|step| step.said).collect();
        assert_eq!(
            said,
            [
                "Muted the server",
                "Suppressed @everyone and @here",
                "Suppressed all role @mentions",
                "Muted new events",
                "Turned off mobile push notifications"
            ]
        );
        let first = &steps(&prefs, None)[0].payload;
        assert_eq!(first["muted"], true);
        // Already suppressed and push already off: not sent again.
        let (_, current) = GuildSettings::parse(&json!({
            "guild_id": "1", "suppress_everyone": true, "mobile_push": false
        }));
        let said: Vec<_> = steps(&prefs, Some(&current)).iter().map(|step| step.said).collect();
        assert_eq!(said, ["Muted the server", "Suppressed all role @mentions", "Muted new events"]);
        // Push left on: nothing to change for it.
        prefs.new_server_mobile_push = true;
        prefs.new_server_mute = false;
        prefs.new_server_hide_muted_channels = true;
        let sent: Vec<_> = steps(&prefs, None).into_iter().map(|step| step.payload).collect();
        assert!(sent.contains(&json!({"hide_muted_channels": true})));
        assert!(!sent.iter().any(|payload| payload.get("mobile_push").is_some() || payload.get("muted").is_some()));
    }
}
