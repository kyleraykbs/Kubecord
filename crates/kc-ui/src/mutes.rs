//! Muting servers, channels, categories and DMs, for a while or until it is
//! turned back on: the same choices wherever it is offered.

use std::cell::RefCell;
use std::rc::Rc;
use std::time::Duration;

use gtk::glib;
use gtk::prelude::*;
use kc_core::Snowflake;
use serde_json::Value;

use crate::shell::AppState;
use crate::video_setup::spawn_local;

/// What is muted.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Muted {
    Server(Snowflake),
    /// A channel or category of a server, or a DM (`None`).
    Channel(Option<Snowflake>, Snowflake),
}

impl Muted {
    fn guild(self) -> Option<Snowflake> {
        match self {
            Self::Server(guild) => Some(guild),
            Self::Channel(guild, _) => guild,
        }
    }

    fn payload(self, entry: Value) -> Value {
        match self {
            Self::Server(_) => entry,
            Self::Channel(_, channel) => kc_http::client::channel_override(channel, entry),
        }
    }
}

thread_local! {
    /// Wakes when the next mute ends.
    static NEXT_END: RefCell<Option<(u64, glib::SourceId)>> = const { RefCell::new(None) };
}

/// "For 1 Hour", "Until I Turn It Back On".
fn time_name(seconds: i64) -> String {
    match seconds {
        ..=0 => "Until I Turn It Back On".to_owned(),
        3600 => "For 1 Hour".to_owned(),
        1..3600 => format!("For {} Minutes", seconds / 60),
        _ => format!("For {} Hours", seconds / 3600),
    }
}

impl AppState {
    /// The mute in force there: `Some(None)` without an end, else when it
    /// ends, as it is written on screen.
    pub(crate) fn mute_of(&self, what: Muted) -> Option<Option<String>> {
        let channel = match what {
            Muted::Server(_) => None,
            Muted::Channel(_, channel) => Some(channel),
        };
        let mute = self
            .with_session(|session| session.store.read(|state| state.mute_of(what.guild(), channel)))
            .flatten()?;
        Some(mute.end_time.as_deref().map(crate::content::format_time).filter(|end| !end.is_empty()))
    }

    /// Mutes for `seconds` (-1: until it is turned back on), or with `None`
    /// unmutes; `then` runs once Discord has it.
    pub(crate) fn mute(self: &Rc<Self>, what: Muted, seconds: Option<i64>, then: impl FnOnce(&Rc<AppState>) + 'static) {
        let Some((_, http, store)) = self.active() else { return };
        let entry = match seconds {
            Some(seconds) => kc_http::client::mute_for_payload(seconds, kc_state::time::unix_millis_now()),
            None => kc_http::client::guild_mute_payload(false),
        };
        let (guild, payload) = (what.guild(), what.payload(entry));
        let made_up = crate::demo::fake_rest().then(|| {
            // Folded into what there is, as Discord's own answer has it.
            let mut settings = crate::new_server::store_settings_json(&store, guild);
            for (key, value) in payload.as_object().into_iter().flatten() {
                settings[key] = value.clone();
            }
            settings
        });
        spawn_local(
            self,
            async move {
                match made_up {
                    Some(settings) => Ok(settings),
                    None => http.patch_guild_settings(guild, payload).await,
                }
            },
            move |app, result| match result {
                Ok(settings) => {
                    if settings.is_object() {
                        store.apply("USER_GUILD_SETTINGS_UPDATE", &settings);
                    }
                    app.queue_sidebar();
                    app.set_status(match seconds {
                        Some(..=0) => "Muted".to_owned(),
                        Some(seconds) => format!("Muted {}", time_name(seconds).to_lowercase()),
                        None => "Unmuted".to_owned(),
                    }
                    .as_str());
                    then(app);
                }
                Err(error) => app.set_status(&format!("Could not change the mute: {}", error.describe())),
            },
        );
    }

    /// Puts how long to mute for into `items`.
    pub(crate) fn add_mute_times(self: &Rc<Self>, items: &gtk::Box, what: Muted, then: impl Fn(&Rc<AppState>) + Clone + 'static) {
        for seconds in kc_http::client::MUTE_TIMES {
            if seconds < 0 {
                items.append(&crate::menu::separator());
            }
            let item = crate::menu::menu_item(&time_name(seconds), false);
            let (app, then) = (self.clone(), then.clone());
            item.connect_clicked(move |item| {
                crate::flyout::close_menu(item);
                app.mute(what, Some(seconds), then.clone());
            });
            items.append(&item);
        }
    }

    /// "Mute Server ▸" with how long, or "Unmute Server" and until when.
    pub(crate) fn add_mute_item(self: &Rc<Self>, menu: &gtk::Box, what: Muted, name: &str) {
        let muted = self.mute_of(what);
        let item = crate::menu::menu_item(&format!("{} {name}", if muted.is_some() { "Unmute" } else { "Mute" }), false);
        menu.append(&item);
        let app = self.clone();
        match muted {
            Some(end) => {
                if let Some(end) = end {
                    crate::flyout::note(&item, &format!("Muted until {end}"));
                }
                item.connect_clicked(move |item| {
                    crate::flyout::close_menu(item);
                    app.mute(what, None, |_| {});
                });
            }
            None => crate::flyout::attach(&item, move |items| app.add_mute_times(items, what, |_| {})),
        }
    }

    /// Has the lists drawn anew when the next mute ends by itself: nothing
    /// is sent for it, on any client.
    pub(crate) fn watch_mutes(self: &Rc<Self>) {
        let now = kc_state::time::unix_millis_now();
        let end = self.with_session(|session| session.store.read(|state| state.next_mute_end(now))).flatten();
        let app = self.clone();
        NEXT_END.with_borrow_mut(|next| {
            if next.as_ref().map(|(at, _)| *at) == end {
                return;
            }
            if let Some((_, source)) = next.take() {
                source.remove();
            }
            // At most a day at once: a computer that slept wakes late.
            *next = end.map(|end| {
                let wait = Duration::from_millis((end - now).min(86_400_000) + 1000);
                let source = glib::timeout_add_local_once(wait, move || {
                    NEXT_END.take();
                    app.queue_sidebar();
                });
                (end, source)
            });
        });
    }
}

/// Demo `server-menu` (see demo.rs): the server menu's flyouts, a mute that
/// ends and one that does not, and the privacy settings, through the widgets.
impl AppState {
    pub(crate) fn demo_server_menu(self: &Rc<Self>, store: &kc_state::Store, guild: u64) {
        use crate::rail::descendants;
        use kc_state::privacy::{InServer, PrivacySettings};
        let (app, store, id) = (self.clone(), store.clone(), Snowflake::new(guild));
        store.write(|state| state.privacy = Some(PrivacySettings::default()));
        glib::spawn_future_local(async move {
            let wait = crate::steady::wait;
            // However long a busy computer takes; only never is a fault.
            use crate::steady::until;
            let mut faults = 0;
            let mut check = |what: &str, good: bool| {
                faults += u32::from(!good);
                eprintln!("server-menu: {}{what}", if good { "" } else { "FAULT " });
            };
            let item = |under: &gtk::Widget, text: &str| {
                descendants(under)
                    .into_iter()
                    .filter_map(|widget| widget.downcast::<gtk::Label>().ok())
                    .find(|label| label.text() == text)
                    .and_then(|label| label.ancestor(gtk::Button::static_type()).and_downcast::<gtk::Button>())
            };
            let show = || {
                let menu = app.server_menu(id, true);
                // The hidden display has no pointer to hold for it, and
                // would close it at once.
                menu.set_autohide(false);
                let at = app.rail_button(guild).expect("the server is in the rail");
                app.anchor_popover(&menu, &at, 30.0, 20.0);
                menu.popup();
                menu
            };
            app.open_home();
            until(&|| app.rail_button(guild).is_some_and(|button| button.is_mapped())).await;
            let hold = std::env::var("KUBECORD_MENU_HOLD").unwrap_or_default();
            if hold == "hand" {
                return;
            }
            let menu = show();
            let whole: gtk::Widget = menu.clone().upcast();
            check("the menu opens", until(&|| menu.is_mapped()).await);
            let at = app.rail_button(guild).and_then(|button| button.compute_bounds(&app.window));
            let points = menu.pointing_to().1;
            check("where the click was", at.is_some_and(|at| (points.x() as f32 - at.x() - 30.0).abs() < 2.0 && points.width() == 1));
            // A menu beside one that is not on screen yet is more than some
            // compositors take. Nobody is that quick.
            wait(500).await;
            let mute = item(&whole, "Mute Server").expect("Mute Server is there");
            mute.emit_clicked();
            check("how long opens beside it", until(&|| item(&whole, "For 1 Hour").is_some_and(|hour| hour.is_mapped())).await);
            if hold == "mute" {
                return;
            }
            item(&whole, "Notification Settings").expect("it is there").emit_clicked();
            check("only one is open at a time", until(&|| item(&whole, "For 1 Hour").is_none() && item(&whole, "Only @mentions").is_some()).await);
            if hold == "notifications" {
                return;
            }
            mute.emit_clicked();
            until(&|| item(&whole, "For 1 Hour").is_some()).await;
            item(&whole, "For 1 Hour").expect("it opened again").emit_clicked();
            check("choosing closes it all", until(&|| !menu.is_mapped()).await);
            let muted = || store.read(|state| state.mute_of(Some(id), None));
            check("the server is muted", until(&|| muted().is_some()).await);
            let left = muted()
                .and_then(|mute| kc_state::time::iso_to_unix_millis(mute.end_time.as_deref()?))
                .map(|end| end.saturating_sub(kc_state::time::unix_millis_now()) / 60_000);
            check("for an hour", left.is_some_and(|minutes| (30..=60).contains(&minutes)));
            check("its end is waited for", until(&|| NEXT_END.with_borrow(Option::is_some)).await);
            let menu = show();
            let whole: gtk::Widget = menu.clone().upcast();
            check("the menu opens again", until(&|| menu.is_mapped()).await);
            wait(500).await;
            let labels = descendants(&whole).into_iter().filter_map(|widget| widget.downcast::<gtk::Label>().ok());
            check("it says until when", labels.map(|label| label.text()).any(|text| text.starts_with("Muted until ")));
            if hold == "muted" {
                return;
            }
            item(&whole, "Unmute Server").expect("it can be unmuted").emit_clicked();
            check("it is unmuted", until(&|| muted().is_none()).await);
            app.mute(Muted::Server(id), Some(-1), |_| {});
            check("it is muted for good", until(&|| muted().is_some_and(|mute| mute.end_time.is_none())).await);
            app.mute(Muted::Server(id), None, |_| {});

            app.show_server_privacy(id);
            let row = |title: &str| {
                descendants(app.window.upcast_ref())
                    .into_iter()
                    .filter_map(|widget| widget.downcast::<libadwaita::SwitchRow>().ok())
                    .find(|row| libadwaita::prelude::PreferencesRowExt::title(row) == title && row.is_mapped())
            };
            check("the privacy settings open", until(&|| row("Direct Messages").is_some()).await);
            if hold == "defaults" {
                app.show_settings_page("privacy");
            }
            if hold == "privacy" || hold == "defaults" {
                return;
            }
            let (dms, requests) = (row("Direct Messages").expect("shown"), row("Message Requests").expect("shown"));
            check("all is allowed at first", dms.is_active() && requests.is_active());
            dms.set_active(false);
            check("no messages, no requests", !requests.is_active() && !requests.is_sensitive());
            // Changed again while the first is on its way.
            row("Activity Joining").expect("shown").set_active(false);
            let kept = |what| store.read(|state| state.privacy.as_ref().is_some_and(|now| !now.allows(what, id)));
            check("both changes are kept", until(&|| kept(InServer::Messages) && kept(InServer::Joining)).await);
            check("and nothing else", !kept(InServer::Activity) && !kept(InServer::FilterRequests));
            eprintln!("server-menu: {}", if faults == 0 { "PASS" } else { "FAIL" });
            std::process::exit(i32::from(faults > 0));
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn times_read_plainly() {
        let names: Vec<String> = kc_http::client::MUTE_TIMES.into_iter().map(time_name).collect();
        assert_eq!(
            names,
            ["For 15 Minutes", "For 1 Hour", "For 3 Hours", "For 8 Hours", "For 24 Hours", "Until I Turn It Back On"]
        );
    }
}
