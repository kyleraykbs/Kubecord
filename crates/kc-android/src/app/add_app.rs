//! Adding a bot's app to a server or to the account, from its profile.

use kc_app::add_app::{self, GUILD_INSTALL, Install, USER_INSTALL};

use super::*;

impl Shared {
    /// Asks Discord where the app of the open profile can go, and then the
    /// user, as an `addApp` event.
    pub(super) fn add_app(self: &Arc<Self>) {
        let found = {
            let inner = self.lock();
            let Some(session) = &inner.session else { return };
            let found = inner.people.app(&session.store);
            found.map(|(install, name)| (install, name, session.http.clone(), inner.account))
        };
        let Some((install, name, http, account)) = found else { return };
        let shared = self.clone();
        self.runtime.spawn(async move {
            // As the web client: the app's page and its disclosures, then
            // the preview (capture `15-oauth`). Only the last is used.
            let id = install.application_id;
            let _ = tokio::join!(http.application_public(id), http.application_disclosures(id));
            let servers = match &install.guild {
                None => Vec::new(),
                Some(params) => match http.oauth2_authorize_preview(&install.query(GUILD_INSTALL, params, true)).await {
                    Ok(preview) => add_app::targets(&preview),
                    Err(error) => return shared.notice(format!("Could not add {name}: {error}")),
                },
            };
            let mut inner = shared.lock();
            if inner.account != account {
                return;
            }
            let here = inner.session.as_ref().and_then(|session| session.selected_guild);
            let told = json!({
                "type": "addApp",
                "name": name,
                "text": add_app::where_to_add(&install, &servers),
                "servers": servers.iter().map(|server| json!({"id": server.id.to_string(), "name": server.name})).collect::<Vec<_>>(),
                "at": servers.iter().position(|server| Some(server.id) == here).unwrap_or(0),
                "toAccount": install.user.is_some(),
            });
            inner.people.adding = Some((install, name));
            drop(inner);
            shared.say(told);
        });
    }

    /// Adds the app asked about to `server`, or to the account.
    pub(super) fn install_app(self: &Arc<Self>, server: Option<Snowflake>) {
        let (install, name, http, attempt, here, server_name) = {
            let mut inner = self.lock();
            let Some((install, name)) = inner.people.adding.take() else { return };
            let Some(session) = &inner.session else { return };
            // Where the account is looking, which the web client sends along.
            let (here, server_name) = session.store.read(|state| {
                let here = session.selected_channel.and_then(|channel| {
                    let known = state.channels.get(&channel)?;
                    Some((known.guild_id, channel, known.kind.as_u8()))
                });
                (here, server.and_then(|server| state.guilds.get(&server)).map(|guild| guild.name.clone()))
            });
            (install, name, session.http.clone(), inner.sign_in.attempt, here, server_name)
        };
        let (kind, params) = match server {
            Some(_) => (GUILD_INSTALL, install.guild.clone().unwrap_or_default()),
            None => (USER_INSTALL, install.user.clone().unwrap_or_default()),
        };
        let query = install.query(kind, &params, false);
        let body = match server {
            Some(server) => add_app::server_install_body(server, params.permissions.as_deref().unwrap_or("0"), here),
            None => add_app::user_install_body(),
        };
        let shared = self.clone();
        self.runtime.spawn(async move {
            let added = shared
                .with_captcha(attempt, |captcha| {
                    let (http, query, body) = (&http, &query, &body);
                    async move { http.install_application(query, body, captcha.as_ref()).await }
                })
                .await;
            match added {
                Ok(_) => {
                    let place = if server.is_some() { server_name.unwrap_or("the server".to_owned()) } else { "your apps".to_owned() };
                    shared.notice(format!("Added {name} to {place}"));
                    // Its commands, now: Discord's own update can trail.
                    shared.chat_store_event(&StoreEvent::CommandsChanged(server));
                    if server.is_some() {
                        // The web client then marks the disclosures as seen.
                        let _ = http.ack_application_disclosures(install.application_id).await;
                    }
                }
                Err(error) if error.is_captcha() => shared.notice("Not added: Discord wants its captcha solved first"),
                Err(error) => shared.notice(format!("Could not add {name}: {error}")),
            }
        });
    }
}

impl people::People {
    /// How the app of the profile on screen is added, and its name.
    fn app(&self, store: &kc_state::Store) -> Option<(Install, String)> {
        let model = store.read(|state| self.model(state))?;
        Some((Install::from_profile(model.application.as_ref()?)?, model.global_name))
    }
}
