//! The account's own status and profile: what is sent when they change.

use kc_core::Snowflake;
use kc_gateway::session::GatewayHandle;
use kc_http::{AvatarEdit, HttpClient, ServerProfileEdit};
use kc_state::settings_proto::{CustomStatusProto, StatusSettings};
use kc_state::{CustomStatus, StatusEmoji, Store};

/// A custom status as the gateway's presence update takes it.
fn presence_custom(custom: &CustomStatus) -> (&str, Option<&str>, Option<Snowflake>) {
    (custom.text.as_deref().unwrap_or(""), custom.emoji_name.as_deref(), custom.emoji_id)
}

/// Changes the account's status (`online`, `idle`, `dnd`, `invisible`) here;
/// what is returned goes to [`HttpClient::set_status_settings`], for its
/// other sessions.
#[must_use]
pub fn set_status(store: &Store, gateway: Option<&GatewayHandle>, status: &str) -> StatusSettings {
    let custom = store.read(|state| state.custom_status.clone());
    if let Some(gateway) = gateway {
        gateway.update_presence(status, custom.as_ref().map(presence_custom), false);
    }
    // The whole StatusSettings goes back with the new status, as the web
    // client sends it; kept at once so a quick second change builds on this
    // one.
    let now = kc_state::time::unix_millis_now();
    store.write(|state| {
        state.status = Some(status.to_owned());
        state.status_settings = state.status_settings.with_status(status, None, now);
        state.status_settings.clone()
    })
}

/// Sets the custom status, its text and emoji, or clears it when both are
/// empty; what is returned goes to [`HttpClient::set_status_settings`].
#[must_use]
pub fn set_custom_status(
    store: &Store,
    gateway: Option<&GatewayHandle>,
    text: &str,
    emoji: Option<StatusEmoji>,
) -> StatusSettings {
    let text = text.trim();
    let (emoji_name, emoji_id) = match emoji {
        Some(StatusEmoji::Unicode(name)) => (Some(name), None),
        Some(StatusEmoji::Custom { id, name, .. }) => (Some(name), Some(id)),
        None => (None, None),
    };
    let custom = (!text.is_empty() || emoji_name.is_some()).then(|| CustomStatus {
        text: (!text.is_empty()).then(|| text.to_owned()),
        emoji_name,
        emoji_id,
    });
    let status = store.read(|state| state.status.clone().unwrap_or_else(|| "online".to_owned()));
    if let Some(gateway) = gateway {
        gateway.update_presence(&status, custom.as_ref().map(presence_custom), false);
    }
    let proto = custom.as_ref().map(|custom| CustomStatusProto {
        text: custom.text.clone().unwrap_or_default(),
        emoji_id: custom.emoji_id.map(|id| id.get()).unwrap_or(0),
        emoji_name: custom.emoji_name.clone().unwrap_or_default(),
        ..Default::default()
    });
    let now = kc_state::time::unix_millis_now();
    store.write(|state| {
        state.custom_status = custom;
        state.status_settings = state.status_settings.with_custom_status(proto, now);
        state.status_settings.clone()
    })
}

/// What changed in the user (global) profile. Only that is sent, as the web
/// client does (capture `08-profile-settings`: `{"pronouns"}` or `{"bio"}`
/// alone); an emptied display name clears it (`{"global_name": ""}`).
pub struct UserProfileEdit {
    pub name: Option<String>,
    pub bio: Option<String>,
    pub pronouns: Option<String>,
    pub avatar: AvatarEdit,
}

pub async fn save_user_profile(http: &HttpClient, edit: UserProfileEdit) -> kc_http::Result<()> {
    if let Some(name) = edit.name {
        http.set_global_name(&name).await?;
    }
    http.set_profile(edit.bio.as_deref(), edit.pronouns.as_deref()).await?;
    match edit.avatar {
        AvatarEdit::Keep => Ok(()),
        AvatarEdit::Remove => http.set_avatar(None).await,
        AvatarEdit::Set(bytes) => http.set_avatar(Some(&bytes)).await,
    }
}

/// Saves the profile for one server: the nickname when it changed (member
/// route: `@me` always lets the user set their own), then the rest
/// (`/guilds/{id}/profile/@me`).
pub async fn save_server_profile(
    http: &HttpClient,
    guild: Snowflake,
    me: Snowflake,
    nick: Option<String>,
    edit: ServerProfileEdit,
) -> kc_http::Result<()> {
    if let Some(nick) = nick {
        http.set_nickname(guild, me, true, &nick).await?;
    }
    if !edit.is_empty() {
        http.set_server_profile(guild, &edit).await?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_status_and_a_custom_one_are_kept_together() {
        let store = Store::new();
        let _ = set_custom_status(&store, None, "  in the garden ", Some(StatusEmoji::Unicode("\u{1f331}".to_owned())));
        let _ = set_status(&store, None, "dnd");
        store.read(|state| {
            assert_eq!(state.status.as_deref(), Some("dnd"));
            let custom = state.custom_status.as_ref().unwrap();
            assert_eq!(custom.text.as_deref(), Some("in the garden"));
            assert_eq!(custom.emoji_name.as_deref(), Some("\u{1f331}"));
        });
        // Neither text nor emoji: none.
        let _ = set_custom_status(&store, None, " ", None);
        store.read(|state| assert!(state.custom_status.is_none() && state.status.as_deref() == Some("dnd")));
    }
}
