//! How a bot's app is added to a server or to the account, through the
//! authorization Discord's own "Add App" uses (`/oauth2/authorize` with no
//! redirect).

use serde_json::{Value, json};

use kc_core::Snowflake;
use kc_state::permissions;

/// What one way of installing asks for.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Params {
    /// Empty when the app's own settings name them (Discord then fills them
    /// in itself).
    pub scopes: Vec<String>,
    /// The bot's permissions in a server, as Discord's decimal string.
    pub permissions: Option<String>,
}

/// How an app can be added, from its profile's `application`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Install {
    pub application_id: Snowflake,
    /// It can be added to a server.
    pub guild: Option<Params>,
    /// It can be added to the account, to use its commands anywhere.
    pub user: Option<Params>,
    /// It is added from its own page instead.
    pub custom_url: Option<String>,
}

/// Discord's integration types.
pub const GUILD_INSTALL: u8 = 0;
pub const USER_INSTALL: u8 = 1;

fn params(raw: &Value) -> Params {
    Params {
        scopes: raw["scopes"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|scope| scope.as_str().map(str::to_owned))
            .collect(),
        permissions: raw["permissions"].as_str().map(str::to_owned),
    }
}

impl Install {
    /// Reads a profile's `application`; `None` when the app cannot be added
    /// (Discord shows no button for it either).
    pub fn from_profile(application: &Value) -> Option<Self> {
        let application_id = application["id"].as_str()?.parse().ok()?;
        let config = application["integration_types_config"].as_object();
        let offered = |kind: u8| config.and_then(|config| config.get(&kind.to_string()));
        let legacy = application
            .get("install_params")
            .filter(|raw| !raw.is_null());
        // Each type's own install parameters, else the app's older single set
        // (which was always for servers).
        let guild = match offered(GUILD_INSTALL) {
            Some(raw) => Some(match raw["oauth2_install_params"].is_object() {
                true => params(&raw["oauth2_install_params"]),
                false => legacy.map(params).unwrap_or_default(),
            }),
            None if config.is_none() => legacy.map(params),
            None => None,
        };
        let user = offered(USER_INSTALL).map(|raw| params(&raw["oauth2_install_params"]));
        let custom_url = application["custom_install_url"]
            .as_str()
            .filter(|url| url.starts_with("https://"))
            .map(str::to_owned);
        (guild.is_some() || user.is_some() || custom_url.is_some()).then_some(Self {
            application_id,
            guild,
            user,
            custom_url,
        })
    }

    /// The authorization's query for `kind`. The web client's preview
    /// (`GET`) names the integration type; the grant (`POST`) does not, it
    /// goes in the body (capture `15-oauth`).
    pub fn query(&self, kind: u8, params: &Params, with_type: bool) -> String {
        let mut pairs = vec![("client_id", self.application_id.to_string())];
        if !params.scopes.is_empty() {
            pairs.push(("scope", params.scopes.join(" ")));
        }
        if with_type {
            pairs.push(("integration_type", kind.to_string()));
        }
        pairs
            .into_iter()
            .map(|(name, value)| {
                format!("{name}={}", escaped(&value))
            })
            .collect::<Vec<_>>()
            .join("&")
    }
}

/// The grant's body for adding a bot to `guild`, in the web client's order:
/// `{"guild_id","permissions","authorize":true,"integration_type":0,
/// "location_context":{...}}` (capture `15-oauth`). `here` is the server
/// (`None` in DMs, sent as `"10000"` as the activity grant does), channel
/// and channel type being looked at.
pub fn server_install_body(
    guild: Snowflake,
    permissions: &str,
    here: Option<(Option<Snowflake>, Snowflake, u8)>,
) -> Value {
    let mut body = json!({
        "guild_id": guild.to_string(),
        "permissions": permissions,
        "authorize": true,
        "integration_type": GUILD_INSTALL,
    });
    if let Some((viewed_guild, channel, channel_type)) = here {
        body["location_context"] = json!({
            "guild_id": viewed_guild.map_or_else(|| "10000".to_owned(), |guild| guild.to_string()),
            "channel_id": channel.to_string(),
            "channel_type": channel_type,
        });
    }
    body
}

/// A server the app can be added to.
pub struct Target {
    pub id: Snowflake,
    pub name: String,
}

/// The servers in a preview where this account may add apps: those it
/// manages (or administers).
pub fn targets(preview: &Value) -> Vec<Target> {
    preview["guilds"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|guild| {
            let granted: u64 = guild["permissions"]
                .as_str()
                .and_then(|raw| raw.parse().ok())
                .unwrap_or(0);
            granted & (permissions::MANAGE_GUILD | permissions::ADMINISTRATOR) != 0
        })
        .filter_map(|guild| {
            Some(Target {
                id: guild["id"].as_str()?.parse().ok()?,
                name: guild["name"]
                    .as_str()
                    .unwrap_or("Unnamed server")
                    .to_owned(),
            })
        })
        .collect()
}

/// The account's grant, for its own apps.
pub fn user_install_body() -> Value {
    json!({
        "authorize": true,
        "integration_type": USER_INSTALL,
        "dm_settings": {"allow_mobile_push": false},
    })
}

/// What the question where to add an app says.
pub fn where_to_add(install: &Install, servers: &[Target]) -> &'static str {
    match (install.guild.is_some() && !servers.is_empty(), install.user.is_some()) {
        (true, true) => "Add it to a server, or to your apps to use its commands anywhere.",
        (true, false) => "Choose the server to add it to.",
        (false, true) if install.guild.is_some() => {
            "You do not manage a server it could join, but you can add it to your apps to use its commands anywhere."
        }
        (false, true) => "Add it to your apps to use its commands anywhere.",
        (false, false) => "You do not manage a server it could join.",
    }
}

/// `text` for a query: everything but letters, digits and `-._~` escaped.
fn escaped(text: &str) -> String {
    text.bytes()
        .map(|byte| match byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'.' | b'_' | b'~' => char::from(byte).to_string(),
            _ => format!("%{byte:02X}"),
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_app_with_both_install_types() {
        let install = Install::from_profile(&json!({
            "id": "5",
            "integration_types_config": {
                "0": {"oauth2_install_params": {"scopes": ["applications.commands", "bot"], "permissions": "3148800"}},
                "1": {"oauth2_install_params": {"scopes": ["applications.commands"], "permissions": "0"}},
            },
        }))
        .unwrap();
        let guild = install.guild.clone().unwrap();
        assert_eq!(guild.scopes, ["applications.commands", "bot"]);
        assert_eq!(guild.permissions.as_deref(), Some("3148800"));
        assert!(install.user.is_some());
        assert_eq!(
            install.query(GUILD_INSTALL, &guild, true),
            "client_id=5&scope=applications.commands%20bot&integration_type=0"
        );
        // The grant's query has no integration type (capture `15-oauth`).
        assert_eq!(
            install.query(GUILD_INSTALL, &guild, false),
            "client_id=5&scope=applications.commands%20bot"
        );
    }

    #[test]
    fn a_server_install_is_what_the_web_client_posts() {
        let body = server_install_body(
            Snowflake::new(1570341354997817344),
            "36702208",
            Some((
                Some(Snowflake::new(1573530897859223742)),
                Snowflake::new(1573530898559926566),
                0,
            )),
        );
        assert_eq!(
            body.to_string(),
            r#"{"guild_id":"1570341354997817344","permissions":"36702208","authorize":true,"integration_type":0,"location_context":{"guild_id":"1573530897859223742","channel_id":"1573530898559926566","channel_type":0}}"#
        );
        let in_dm = server_install_body(Snowflake::new(1), "0", Some((None, Snowflake::new(2), 1)));
        assert_eq!(in_dm["location_context"]["guild_id"], "10000");
    }

    #[test]
    fn a_server_only_app_with_the_older_install_params() {
        let install = Install::from_profile(&json!({
            "id": "5",
            "install_params": {"scopes": ["bot"], "permissions": "8"},
        }))
        .unwrap();
        assert_eq!(install.guild.unwrap().scopes, ["bot"]);
        assert!(install.user.is_none());
    }

    #[test]
    fn a_type_without_its_own_params_lets_discord_choose_the_scopes() {
        let install =
            Install::from_profile(&json!({"id": "5", "integration_types_config": {"0": {}}}))
                .unwrap();
        let guild = install.guild.clone().unwrap();
        assert!(guild.scopes.is_empty());
        assert_eq!(
            install.query(GUILD_INSTALL, &guild, true),
            "client_id=5&integration_type=0"
        );
    }

    #[test]
    fn an_app_that_cannot_be_added_gets_no_button() {
        assert!(Install::from_profile(&json!({"id": "5", "flags": 0})).is_none());
        assert!(
            Install::from_profile(&json!({"id": "5", "integration_types_config": {}})).is_none()
        );
    }

    #[test]
    fn only_servers_this_account_manages_are_offered() {
        let preview = json!({"guilds": [
            {"id": "1", "name": "Mine", "permissions": "32"},
            {"id": "2", "name": "Admin", "permissions": "8"},
            {"id": "3", "name": "Member", "permissions": "1024"},
        ]});
        let names: Vec<String> = targets(&preview)
            .into_iter()
            .map(|target| target.name)
            .collect();
        assert_eq!(names, ["Mine", "Admin"]);
    }
}
