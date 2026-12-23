//! "Add App" on a bot's profile: installs its app to a server or to the
//! account, through the in-app authorization Discord's own button uses
//! (`/oauth2/authorize` with no redirect), not a browser.

use std::rc::Rc;

use gtk::prelude::*;
use libadwaita as adw;
use libadwaita::prelude::*;
use kc_app::add_app::{
    GUILD_INSTALL, Install, Target, USER_INSTALL, server_install_body, targets, user_install_body, where_to_add,
};
use kc_core::Snowflake;

use crate::shell::AppState;
use crate::video_setup::spawn_local;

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
        let body = where_to_add(&install, &servers);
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
            None => user_install_body(),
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
