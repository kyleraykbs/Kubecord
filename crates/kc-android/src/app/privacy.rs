//! Who may write to you, see what you play and send you friend requests, as
//! the desktop's `privacy.rs`: Discord's own settings, by default and in each
//! server. All of them are sent with each change (`kc_state::privacy`).

use kc_state::privacy::{InServer, PrivacySettings, ShareActivity, friend_source};
use serde::Deserialize;

use super::*;

#[derive(Deserialize)]
#[serde(tag = "do", rename_all = "camelCase", rename_all_fields = "camelCase")]
pub(super) enum Request {
    /// The defaults; none until Discord has sent them. `privacyChanged` says
    /// when they, or a server's, are different.
    Privacy,
    SetPrivacy { what: What, on: bool },
    /// Who of the servers joined from now on sees what is played.
    ShareActivity { with: Share },
    /// A new default is for the servers there are, too.
    PrivacyEverywhere { what: Everywhere },
    ServerPrivacy { server: Snowflake },
    SetServerPrivacy { server: Snowflake, what: Here, on: bool },
}

#[derive(Clone, Copy, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) enum What {
    Messages,
    FilterRequests,
    FriendsJoin,
    VoiceChannelJoins,
    FromAnyone,
    FromFriendsOfFriends,
    FromServerMembers,
}

#[derive(Clone, Copy, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) enum Share {
    Everywhere,
    SmallServers,
    Nowhere,
}

/// The default whose choice is put on every server.
#[derive(Clone, Copy, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) enum Everywhere {
    Messages,
    FilterRequests,
    Activity,
}

#[derive(Clone, Copy, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) enum Here {
    Messages,
    FilterRequests,
    Activity,
    Joining,
}

impl Here {
    fn field(self) -> InServer {
        match self {
            Self::Messages => InServer::Messages,
            Self::FilterRequests => InServer::FilterRequests,
            Self::Activity => InServer::Activity,
            Self::Joining => InServer::Joining,
        }
    }
}

/// What goes to Discord of one account: one change at a time, so that the
/// last one made is the last to arrive. The store has it once Discord does.
pub(super) struct Saving {
    sending: PrivacySettings,
    /// Changed again since.
    next: Option<PrivacySettings>,
}

/// The settings as last chosen here, or else as Discord sent them.
fn now(inner: &Inner) -> Option<PrivacySettings> {
    if let Some(saving) = inner.privacy.get(&inner.account?) {
        return Some(saving.next.as_ref().unwrap_or(&saving.sending).clone());
    }
    inner.session.as_ref()?.store.read(|state| state.privacy.clone())
}

impl Shared {
    pub(super) fn privacy_request(self: &Arc<Self>, request: Request) -> Value {
        match request {
            Request::Privacy => {
                let Some(now) = now(&self.lock()) else { return Value::Null };
                return json!({
                    "messages": now.messages_by_default(),
                    "filterRequests": now.filter_requests_by_default(),
                    "activity": match now.activity_by_default() {
                        ShareActivity::Unset => "unset",
                        ShareActivity::Everywhere => "everywhere",
                        ShareActivity::SmallServers => "smallServers",
                        ShareActivity::Nowhere => "nowhere",
                    },
                    "friendsJoin": now.friends_may_join(),
                    "voiceChannelJoins": now.voice_channel_may_join(),
                    "fromAnyone": now.friend_requests_from(friend_source::ANYONE),
                    "fromFriendsOfFriends": now.friend_requests_from(friend_source::FRIENDS_OF_FRIENDS),
                    "fromServerMembers": now.friend_requests_from(friend_source::SERVER_MEMBERS),
                });
            }
            Request::SetPrivacy { what, on } => self.change_privacy(|privacy| match what {
                What::Messages => privacy.set_messages_by_default(on),
                What::FilterRequests => privacy.set_filter_requests_by_default(on),
                What::FriendsJoin => privacy.set_friends_may_join(on),
                What::VoiceChannelJoins => privacy.set_voice_channel_may_join(on),
                What::FromAnyone => privacy.set_friend_requests_from(friend_source::ANYONE, on),
                What::FromFriendsOfFriends => privacy.set_friend_requests_from(friend_source::FRIENDS_OF_FRIENDS, on),
                What::FromServerMembers => privacy.set_friend_requests_from(friend_source::SERVER_MEMBERS, on),
            }),
            Request::ShareActivity { with } => self.change_privacy(|privacy| {
                privacy.set_activity_by_default(match with {
                    Share::Everywhere => ShareActivity::Everywhere,
                    Share::SmallServers => ShareActivity::SmallServers,
                    Share::Nowhere => ShareActivity::Nowhere,
                });
            }),
            Request::PrivacyEverywhere { what } => self.privacy_everywhere(what),
            Request::ServerPrivacy { server } => {
                let inner = self.lock();
                let name = inner.session.as_ref().and_then(|session| session.store.read(|state| Some(state.guild(server)?.name.clone())));
                let Some(name) = name else { return Value::Null };
                let Some(now) = now(&inner) else { return json!({"name": name, "known": false}) };
                return json!({
                    "name": name,
                    "known": true,
                    "messages": now.allows(InServer::Messages, server),
                    "filterRequests": now.allows(InServer::FilterRequests, server),
                    "activity": now.allows(InServer::Activity, server),
                    "joining": now.allows(InServer::Joining, server),
                });
            }
            Request::SetServerPrivacy { server, what, on } => self.change_privacy(|privacy| privacy.allow(what.field(), server, on)),
        }
        Value::Null
    }

    fn privacy_everywhere(self: &Arc<Self>, what: Everywhere) {
        let (all, large) = {
            let inner = self.lock();
            let Some(session) = &inner.session else { return };
            session.store.read(|state| {
                let all: Vec<Snowflake> = state.guilds.keys().copied().collect();
                let large = |guild: &&kc_state::Guild| guild.member_count.is_some_and(|count| count > ShareActivity::SMALL);
                (all, state.guilds.values().filter(large).map(|guild| guild.id).collect::<Vec<_>>())
            })
        };
        self.change_privacy(|privacy| {
            let (field, deny): (_, &[Snowflake]) = match what {
                Everywhere::Messages => (InServer::Messages, if privacy.messages_by_default() { &[] } else { &all }),
                Everywhere::FilterRequests => (InServer::FilterRequests, if privacy.filter_requests_by_default() { &[] } else { &all }),
                Everywhere::Activity => (InServer::Activity, match privacy.activity_by_default() {
                    ShareActivity::Unset => return,
                    ShareActivity::Everywhere => &[],
                    ShareActivity::SmallServers => &large,
                    ShareActivity::Nowhere => &all,
                }),
            };
            privacy.deny_in(field, deny);
        });
    }

    /// Changes the settings here at once, and at Discord.
    fn change_privacy(self: &Arc<Self>, change: impl FnOnce(&mut PrivacySettings)) {
        let (account, http, store, mut sending) = {
            let mut inner = self.lock();
            let (Some(account), Some(before)) = (inner.account, now(&inner)) else { return };
            let mut chosen = before.clone();
            change(&mut chosen);
            if chosen == before {
                return;
            }
            if let Some(saving) = inner.privacy.get_mut(&account) {
                saving.next = Some(chosen);
                drop(inner);
                return self.say(json!({"type": "privacyChanged"}));
            }
            let Some((http, store)) = inner.session.as_ref().map(|session| (session.http.clone(), session.store.clone())) else { return };
            inner.privacy.insert(account, Saving { sending: chosen.clone(), next: None });
            (account, http, store, chosen)
        };
        self.say(json!({"type": "privacyChanged"}));
        let shared = self.clone();
        self.runtime.spawn(async move {
            loop {
                let result = http.set_privacy(&sending).await;
                let next = {
                    let mut inner = shared.lock();
                    let next = inner.privacy.remove(&account).and_then(|saving| saving.next).filter(|_| result.is_ok());
                    if result.is_ok() {
                        store.write(|state| state.privacy = Some(sending));
                    }
                    if let Some(next) = &next {
                        inner.privacy.insert(account, Saving { sending: next.clone(), next: None });
                    }
                    next
                };
                if let Some(next) = next {
                    sending = next;
                    continue;
                }
                match result {
                    Ok(()) => shared.notice("Privacy settings saved"),
                    // Back to what Discord has.
                    Err(error) => shared.notice(format!("Could not save the privacy settings: {}", error.describe())),
                }
                return shared.say(json!({"type": "privacyChanged"}));
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::super::people_tests::Phone;
    use super::*;

    fn known(phone: &Phone) {
        phone.store().write(|state| state.privacy = Some(PrivacySettings::default()));
    }

    #[test]
    fn the_privacy_settings_are_saved_whole_one_after_another() {
        let phone = Phone::new(1401, vec![("PATCH /users/@me/settings-proto/1", json!({"settings": ""}))]);
        assert_eq!(phone.ask(json!({"do": "privacy"})), Value::Null);
        assert_eq!(phone.ask(json!({"do": "serverPrivacy", "server": "5"}))["known"], false);
        known(&phone);
        let now = || phone.ask(json!({"do": "privacy"}));
        assert_eq!((&now()["messages"], &now()["activity"], &now()["fromAnyone"]), (&json!(true), &json!("unset"), &json!(true)));
        phone.ask(json!({"do": "setPrivacy", "what": "messages", "on": false}));
        assert_eq!(now()["messages"], false, "shown at once");
        phone.ask(json!({"do": "privacyEverywhere", "what": "messages"}));
        phone.ask(json!({"do": "setServerPrivacy", "server": "5", "what": "activity", "on": false}));
        phone.ask(json!({"do": "shareActivity", "with": "smallServers"}));
        phone.ask(json!({"do": "setPrivacy", "what": "fromServerMembers", "on": false}));
        let saved = || phone.store().read(|state| state.privacy.clone().unwrap());
        Phone::wait("the last change", || !saved().friend_requests_from(friend_source::SERVER_MEMBERS));
        let saved = saved();
        assert!(!saved.messages_by_default() && !saved.allows(InServer::Messages, Snowflake(5)) && !saved.allows(InServer::Activity, Snowflake(5)));
        assert_eq!((saved.activity_by_default(), saved.friend_requests_from(friend_source::ANYONE)), (ShareActivity::SmallServers, false));
        let here = phone.ask(json!({"do": "serverPrivacy", "server": "5"}));
        assert_eq!((&here["name"], &here["messages"], &here["joining"]), (&json!("Garden"), &json!(false), &json!(true)));
        // The last thing sent is all there is.
        let asked = phone.asked.lock().unwrap().clone();
        let last = asked.iter().rfind(|asked| asked.starts_with("PATCH")).unwrap();
        assert!(last.contains(&saved.to_settings_base64()), "{last}");
    }

    #[test]
    fn what_discord_refuses_goes_back() {
        let phone = Phone::new(1402, vec![("PATCH /users/@me/settings-proto/1", json!({"refused": 400, "message": "No"}))]);
        known(&phone);
        phone.ask(json!({"do": "setPrivacy", "what": "friendsJoin", "on": false}));
        assert!(phone.told("notice")["text"].as_str().unwrap().starts_with("Could not save the privacy settings"));
        assert_eq!(phone.ask(json!({"do": "privacy"}))["friendsJoin"], true);
    }
}
