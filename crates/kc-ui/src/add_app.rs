//! "Add App" on a bot's profile: installs its app to a server or to the
//! account, through the in-app authorization Discord's own button uses
//! (`/oauth2/authorize` with no redirect), not a browser.

use std::rc::Rc;

use gtk::glib;
use gtk::prelude::*;
use libadwaita as adw;
use libadwaita::prelude::*;
use serde_json::{Value, json};

use kc_core::Snowflake;
use kc_state::permissions;

use crate::shell::AppState;
use crate::video_setup::spawn_local;

/// What one way of installing asks for.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct Params {
    /// Empty when the app's own settings name them (Discord then fills them
    /// in itself).
    pub scopes: Vec<String>,
    /// The bot's permissions in a server, as Discord's decimal string.
    pub permissions: Option<String>,
}

/// How an app can be added, from its profile's `application`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Install {
    pub application_id: Snowflake,
    /// It can be added to a server.
    pub guild: Option<Params>,
    /// It can be added to the account, to use its commands anywhere.
    pub user: Option<Params>,
    /// It is added from its own page instead.
    pub custom_url: Option<String>,
}

/// Discord's integration types.
const GUILD_INSTALL: u8 = 0;
const USER_INSTALL: u8 = 1;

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
    pub(crate) fn from_profile(application: &Value) -> Option<Self> {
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
    fn query(&self, kind: u8, params: &Params, with_type: bool) -> String {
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
                format!("{name}={}", glib::Uri::escape_string(&value, None, false))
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
fn server_install_body(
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
struct Target {
    id: Snowflake,
    name: String,
}

/// The servers in a preview where this account may add apps: those it
/// manages (or administers).
fn targets(preview: &Value) -> Vec<Target> {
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

impl AppState {
    /// Adds the app `name` (a bot's) to a server or to the account, after
    /// asking where.
    pub(crate) fn add_app(self: &Rc<Self>, install: Install, name: String) {
        if install.guild.is_none() && install.user.is_none() {
            if let Some(url) = &install.custom_url {
                crate::widgets::open_uri(Some(self.window.upcast_ref()), url);
            }
            return;
        }
        let Some((_, http, _)) = self.active() else {
            return;
        };
        // The servers it could join come with the server install's preview.
        let preview_query = install
            .guild
            .as_ref()
            .map(|params| install.query(GUILD_INSTALL, params, true));
        let application_id = install.application_id;
        spawn_local(
            self,
            async move {
                // As the web client's Add App: the app's public page and its
                // disclosures together, then the authorization's preview
                // (capture `15-oauth`). Only the preview's answer is used.
                let _ = tokio::join!(
                    http.application_public(application_id),
                    http.application_disclosures(application_id),
                );
                match preview_query {
                    Some(query) => http.oauth2_authorize_preview(&query).await.map(Some),
                    None => Ok(None),
                }
            },
            move |app, preview| match preview {
                Ok(preview) => {
                    let servers = preview.as_ref().map(targets).unwrap_or_default();
                    app.ask_where_to_add(install, name, servers);
                }
                Err(error) => app.set_status(&format!("Could not add {name}: {error}")),
            },
        );
    }

    fn ask_where_to_add(self: &Rc<Self>, install: Install, name: String, servers: Vec<Target>) {
        let to_server = install.guild.is_some() && !servers.is_empty();
        let body = match (to_server, install.user.is_some()) {
            (true, true) => "Add it to a server, or to your apps to use its commands anywhere.",
            (true, false) => "Choose the server to add it to.",
            (false, true) if install.guild.is_some() => {
                "You do not manage a server it could join, but you can add it to your apps to use its commands anywhere."
            }
            (false, true) => "Add it to your apps to use its commands anywhere.",
            (false, false) => "You do not manage a server it could join.",
        };
        let dialog = adw::AlertDialog::new(Some(&format!("Add {name}")), Some(body));
        dialog.add_response("cancel", "Cancel");
        dialog.set_close_response("cancel");

        let picker = gtk::DropDown::from_strings(
            &servers
                .iter()
                .map(|server| server.name.as_str())
                .collect::<Vec<_>>(),
        );
        if to_server {
            // The server being looked at, when it is one of them.
            let here = self
                .with_session(|session| session.selected_guild.filter(|_| !session.dm_mode))
                .flatten();
            if let Some(index) =
                here.and_then(|here| servers.iter().position(|server| server.id == here))
            {
                picker.set_selected(index as u32);
            }
            dialog.set_extra_child(Some(&picker));
        }
        if install.user.is_some() {
            dialog.add_response("user", "Add to My Apps");
        }
        if to_server {
            dialog.add_response("server", "Add to Server");
            dialog.set_response_appearance("server", adw::ResponseAppearance::Suggested);
            dialog.set_default_response(Some("server"));
        } else if install.user.is_some() {
            dialog.set_response_appearance("user", adw::ResponseAppearance::Suggested);
            dialog.set_default_response(Some("user"));
        }
        let app = Rc::downgrade(self);
        dialog.connect_response(None, move |_, response| {
            let Some(app) = app.upgrade() else {
                return;
            };
            match response {
                "server" => {
                    if let Some(server) = servers.get(picker.selected() as usize) {
                        app.install_app(&install, &name, Some((server.id, server.name.clone())));
                    }
                }
                "user" => app.install_app(&install, &name, None),
                _ => {}
            }
        });
        dialog.present(Some(&self.window));
    }

    /// Adds the app to `server` (id, name), or to the account when `None`.
    fn install_app(
        self: &Rc<Self>,
        install: &Install,
        name: &str,
        server: Option<(Snowflake, String)>,
    ) {
        let Some((account, http, _)) = self.active() else {
            return;
        };
        let (kind, params) = match &server {
            Some(_) => (GUILD_INSTALL, install.guild.clone().unwrap_or_default()),
            None => (USER_INSTALL, install.user.clone().unwrap_or_default()),
        };
        let query = install.query(kind, &params, false);
        // Where the browser's version of the same authorization is.
        let in_browser = format!(
            "https://discord.com/oauth2/authorize?{}",
            install.query(kind, &params, true)
        );
        // Where the account is looking, which the web client sends along.
        let here = self
            .with_session(|session| {
                let guild = session.selected_guild.filter(|_| !session.dm_mode);
                let channel = session.selected_channel?;
                let kind = session
                    .store
                    .read(|state| state.channels.get(&channel).map(|channel| channel.kind.as_u8()));
                Some((guild, channel, kind.unwrap_or(if guild.is_some() { 0 } else { 1 })))
            })
            .flatten();
        let body = match &server {
            Some((guild, _)) => server_install_body(
                *guild,
                params.permissions.as_deref().unwrap_or("0"),
                here,
            ),
            None => json!({
                "authorize": true,
                "integration_type": kind,
                "dm_settings": {"allow_mobile_push": false},
            }),
        };
        let application_id = install.application_id;
        let ack_http = http.clone();
        let name = name.to_owned();
        self.with_captcha(
            "Discord wants to make sure you're human before it adds this app.",
            move |captcha| {
                let (http, query, body) = (http.clone(), query.clone(), body.clone());
                async move {
                    http.install_application(&query, &body, captcha.as_ref())
                        .await
                }
            },
            move |app, result| match result {
                Ok(_) => {
                    match &server {
                        Some((_, server_name)) => {
                            app.set_status(&format!("Added {name} to {server_name}"));
                            // The web client then marks the app's
                            // disclosures as seen (capture `15-oauth`).
                            spawn_local(
                                app,
                                async move { ack_http.ack_application_disclosures(application_id).await },
                                |_, _| {},
                            );
                        }
                        None => app.set_status(&format!("Added {name} to your apps")),
                    }
                    // Its commands, now: Discord's own update can trail.
                    app.forget_commands(account, server.as_ref().map(|(id, _)| *id));
                }
                Err(error) if error.is_captcha() => app.captcha_needed(
                    &format!("Discord wants a captcha solved to add {name}."),
                    &in_browser,
                ),
                Err(error) => app.set_status(&format!("Could not add {name}: {error}")),
            },
        );
    }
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
