//! The server (guild) header dropdown and the actions behind it.

use std::rc::Rc;

use gtk::prelude::*;
use libadwaita as adw;
use libadwaita::prelude::*;

use kc_core::Snowflake;
use kc_state::settings::{GuildSettings, level};
use kc_state::{GuildEntry, permissions};
use serde_json::json;

use crate::mutes::Muted;
use crate::rail_drag::{RailDrop, RailItem, plan_rail_move};
use crate::shell::AppState;
use crate::widgets::label;

/// What a server-menu item does when chosen.
type MenuAction = Box<dyn Fn(&Rc<AppState>)>;

/// What the server menu needs to decide which items to show.
struct ServerInfo {
    name: String,
    owner: bool,
    manage_channels: bool,
    /// Any Server Settings page is open to the account.
    can_edit: bool,
    unread: bool,
    icon: Option<String>,
    /// What notifies you, the server's own default where you chose nothing.
    level: u8,
    /// A channel to make invites against (the open one, or the first).
    invite_channel: Option<Snowflake>,
}

fn level_name(value: u8) -> &'static str {
    match value {
        level::ALL_MESSAGES => "All Messages",
        level::ONLY_MENTIONS => "Only @mentions",
        _ => "Nothing",
    }
}

impl AppState {
    fn server_info(&self, guild_id: Snowflake) -> Option<ServerInfo> {
        self.with_session(|session| {
            let selected = session.selected_channel;
            session.store.read(|state| {
                let guild = state.guilds.get(&guild_id)?;
                let me = state.my_id()?;
                let owner = guild.owner_id == Some(me);
                let perms = state.guild_permissions(guild_id);
                // A channel invites can be made for: the open one, else any.
                let invitable = |id: &Snowflake| {
                    state
                        .channels
                        .get(id)
                        .is_some_and(|c| c.guild_id == Some(guild_id) && !c.kind.is_category())
                        && state.can(*id, permissions::CREATE_INSTANT_INVITE)
                        && state.can(*id, permissions::VIEW_CHANNEL)
                };
                let invite_channel = selected.filter(invitable).or_else(|| {
                    let mut channels: Vec<&kc_state::Channel> = state
                        .channels
                        .values()
                        .filter(|c| invitable(&c.id))
                        .collect();
                    channels.sort_by_key(|c| c.sort_key());
                    channels.first().map(|c| c.id)
                });
                Some(ServerInfo {
                    name: guild.name.clone(),
                    owner,
                    manage_channels: perms & permissions::MANAGE_CHANNELS != 0,
                    can_edit: perms & crate::server_settings::settings_permissions() != 0,
                    unread: state.unread_guilds().contains(&guild_id),
                    icon: guild.icon.clone(),
                    level: match state.guild_settings.get(&Some(guild_id)).map(|settings| settings.message_notifications) {
                        Some(chosen) if chosen < level::INHERIT => chosen,
                        _ => guild.default_message_notifications.map_or(level::ALL_MESSAGES, |level| level as u8),
                    },
                    invite_channel,
                })
            })
        })
        .flatten()
    }

    /// Builds the dropdown shown by the server-name button.
    pub(crate) fn build_server_menu(self: &Rc<Self>, guild_id: Snowflake) -> gtk::Popover {
        self.server_menu(guild_id, false)
    }

    /// The menu of a server: at its name over the channels, or (`listed`) by
    /// a right-click on it in the server list.
    pub(crate) fn server_menu(self: &Rc<Self>, guild_id: Snowflake, listed: bool) -> gtk::Popover {
        let popover = gtk::Popover::new();
        let menu = gtk::Box::new(gtk::Orientation::Vertical, 2);
        menu.add_css_class("kc-menu");
        menu.set_width_request(230);
        popover.set_child(Some(&menu));

        let Some(info) = self.server_info(guild_id) else {
            menu.append(&label("Server unavailable", &["dim-label"]));
            return popover;
        };

        let add = {
            let (menu, app) = (menu.clone(), self.clone());
            move |text: &str, danger: bool, action: MenuAction| {
                let button = crate::menu::menu_item(text, danger);
                let app = app.clone();
                button.connect_clicked(move |button| {
                    crate::flyout::close_menu(button);
                    action(&app);
                });
                menu.append(&button);
                button
            }
        };
        let separator = || menu.append(&crate::menu::separator());

        let read = add("Mark As Read", false, Box::new(move |app| app.mark_guild_read(guild_id)));
        read.set_sensitive(info.unread);
        separator();
        if info.invite_channel.is_some() {
            add("Invite People", false, Box::new(move |app| app.invite_dialog(guild_id)));
        }
        self.add_mute_item(&menu, Muted::Server(guild_id), "Server");
        let settings = self
            .with_session(|session| session.store.read(|state| state.guild_settings.get(&Some(guild_id)).cloned()))
            .flatten()
            .unwrap_or_default();
        let item = crate::menu::menu_item("Notification Settings", false);
        crate::flyout::note(&item, level_name(info.level));
        menu.append(&item);
        let app = self.clone();
        crate::flyout::attach(&item, move |items| app.fill_server_notifications(items, guild_id));
        // A change of one of the server's settings, and what is said of it.
        let setting = |text: &str, on: bool, payload: serde_json::Value, said: &'static str| {
            let item = add(
                text,
                false,
                Box::new(move |app| app.change_notification_settings(Some(guild_id), payload.clone(), said)),
            );
            crate::flyout::check(&item, on);
        };
        let hides = settings.hide_muted_channels;
        setting(
            "Hide Muted Channels",
            hides,
            json!({"hide_muted_channels": !hides}),
            if hides { "Muted channels show" } else { "Muted channels are hidden" },
        );
        let chooses = settings.flags & GuildSettings::CHOOSES_CHANNELS != 0;
        setting(
            "Show All Channels",
            !chooses,
            json!({"flags": settings.flags ^ GuildSettings::CHOOSES_CHANNELS}),
            if chooses { "All channels show" } else { "Only channels you picked show" },
        );

        if info.manage_channels || info.can_edit {
            separator();
        }
        if info.can_edit {
            add("Server Settings", false, Box::new(move |app| {
                app.show_server_settings(guild_id, None);
            }));
        }
        if info.manage_channels {
            add("Create Channel", false, Box::new(move |app| app.create_channel_dialog(guild_id, None, false)));
            add("Create Category", false, Box::new(move |app| app.create_channel_dialog(guild_id, None, true)));
        }

        separator();
        add("Privacy Settings", false, Box::new(move |app| app.show_server_privacy(guild_id)));
        add("Edit Server Profile", false, Box::new(move |app| app.edit_profile_in(Some(guild_id))));
        if listed {
            let item = crate::menu::menu_item("Move To", false);
            menu.append(&item);
            let app = self.clone();
            crate::flyout::attach(&item, move |items| app.fill_server_moves(items, guild_id));
        }

        separator();
        let item = crate::menu::menu_item("Copy Server Info", false);
        menu.append(&item);
        let (app, name, icon) = (self.clone(), info.name.clone(), info.icon.clone());
        crate::flyout::attach(&item, move |items| {
            let mut copies = vec![("Copy Server ID", guild_id.to_string()), ("Copy Server Name", name.clone())];
            if let Some(icon) = &icon {
                copies.push(("Copy Server Icon Link", kc_http::cdn::guild_icon(guild_id, icon, 1024)));
            }
            for (text, copy) in copies {
                let item = crate::menu::menu_item(text, false);
                let app = app.clone();
                item.connect_clicked(move |item| {
                    crate::flyout::close_menu(item);
                    app.window.clipboard().set_text(&copy);
                    app.set_status("Copied");
                });
                items.append(&item);
            }
        });
        if self.view_raw_on() {
            add("View Raw", false, Box::new(move |app| app.show_raw(crate::view_raw::RawTarget::Guild(guild_id))));
        }
        if !info.owner {
            let name = info.name.clone();
            separator();
            add("Leave Server", true, Box::new(move |app| app.leave_guild_confirm(guild_id, &name)));
        }
        popover
    }

    /// What notifies you in a server, and the switches beside it.
    fn fill_server_notifications(self: &Rc<Self>, items: &gtk::Box, guild_id: Snowflake) {
        let Some(info) = self.server_info(guild_id) else { return };
        let settings = self
            .with_session(|session| session.store.read(|state| state.guild_settings.get(&Some(guild_id)).cloned()))
            .flatten();
        let add = |text: &str, payload: serde_json::Value| {
            let item = crate::menu::menu_item(text, false);
            let app = self.clone();
            item.connect_clicked(move |item| {
                crate::flyout::close_menu(item);
                app.change_notification_settings(Some(guild_id), payload.clone(), "Notification settings changed");
            });
            items.append(&item);
            item
        };
        for value in [level::ALL_MESSAGES, level::ONLY_MENTIONS, level::NO_MESSAGES] {
            let item = add(level_name(value), json!({"message_notifications": value}));
            crate::flyout::chosen(&item, info.level == value);
        }
        items.append(&crate::menu::separator());
        let now = settings.clone().unwrap_or_default();
        for (text, key, on) in [
            ("Suppress @everyone and @here", "suppress_everyone", now.suppress_everyone),
            ("Suppress All Role @mentions", "suppress_roles", now.suppress_roles),
            ("Mute New Events", "mute_scheduled_events", now.mute_scheduled_events),
            ("Mobile Push Notifications", "mobile_push", GuildSettings::mobile_push_of(settings.as_ref())),
        ] {
            let item = add(text, json!({key: !on}));
            crate::flyout::check(&item, on);
        }
        items.append(&crate::menu::separator());
        let all = crate::menu::menu_item("All Settings…", false);
        let app = self.clone();
        all.connect_clicked(move |item| {
            crate::flyout::close_menu(item);
            app.show_server_notifications(guild_id);
        });
        items.append(&all);
    }

    /// Where in the server list a server can go.
    fn fill_server_moves(self: &Rc<Self>, items: &gtk::Box, guild_id: Snowflake) {
        let entries = self.with_session(|session| session.store.read(|state| state.guild_entries())).unwrap_or_default();
        let item_of = |entry: &GuildEntry| match entry {
            GuildEntry::Guild(id) => RailItem::Guild(*id),
            GuildEntry::Folder { id, .. } => RailItem::Folder(*id),
        };
        let mut moves: Vec<(String, RailDrop)> = Vec::new();
        if let Some(first) = entries.first() {
            moves.push(("Top of the List".to_owned(), RailDrop::Before(item_of(first))));
        }
        if let Some(last) = entries.last() {
            moves.push(("End of the List".to_owned(), RailDrop::After(item_of(last))));
        }
        let mut folders = 0;
        for entry in &entries {
            let GuildEntry::Folder { id, name, guild_ids, .. } = entry else { continue };
            folders += 1;
            if guild_ids.contains(&guild_id) {
                moves.push(("Out of Its Folder".to_owned(), RailDrop::After(RailItem::Folder(*id))));
                continue;
            }
            let name = name.clone().filter(|name| !name.is_empty()).unwrap_or_else(|| format!("Folder {folders}"));
            moves.push((name, RailDrop::Join(RailItem::Folder(*id))));
        }
        for (text, to) in moves {
            // Only where it is not already.
            let Some(after) = plan_rail_move(&entries, RailItem::Guild(guild_id), to, 0) else { continue };
            let item = crate::menu::menu_item(&text, false);
            let app = self.clone();
            item.connect_clicked(move |item| {
                crate::flyout::close_menu(item);
                app.save_guild_folders(after.clone());
            });
            items.append(&item);
        }
        if items.first_child().is_none() {
            items.append(&label("Nowhere else to go", &["dim-label"]));
        }
    }

    /// Confirms before leaving a guild.
    fn leave_guild_confirm(self: &Rc<Self>, guild_id: Snowflake, name: &str) {
        let dialog = adw::AlertDialog::new(
            Some("Leave Server"),
            Some(&format!("Are you sure you want to leave {name}?")),
        );
        dialog.add_responses(&[("cancel", "Cancel"), ("leave", "Leave Server")]);
        dialog.set_response_appearance("leave", adw::ResponseAppearance::Destructive);
        dialog.set_default_response(Some("cancel"));
        dialog.set_close_response("cancel");
        let app = self.clone();
        dialog.connect_response(None, move |_, response| {
            if response != "leave" {
                return;
            }
            let Some((account, http, _)) = app.active() else {
                return;
            };
            crate::account_watch::expect_removal(account, guild_id);
            app.spawn(
                async move { http.leave_guild(guild_id).await },
                |app, result| match result {
                    Ok(()) => app.set_status("Left the server"),
                    Err(error) => app.set_status(&format!("Could not leave: {error}")),
                },
            );
        });
        dialog.present(Some(&self.window));
    }
}
