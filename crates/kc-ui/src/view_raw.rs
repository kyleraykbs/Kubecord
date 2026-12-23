//! View Raw (Settings → Features): "View Raw" in the menus of messages,
//! channels, servers and people opens what Kubecord holds for it as
//! pretty-printed JSON (the store's own copy, serialized again), to read
//! or copy; a message also shows its text as typed (the raw markdown).
//! Nothing secret is shown: contact details and anything token-like are
//! taken out first (see [`scrub`]).

use std::rc::Rc;

use gtk::prelude::*;
use libadwaita as adw;
use libadwaita::prelude::*;
use serde_json::Value;

use kc_core::Snowflake;

use crate::shell::AppState;

/// What a View Raw item shows.
#[derive(Clone, Copy, Debug)]
pub(crate) enum RawTarget {
    Message { channel_id: Snowflake, message_id: Snowflake },
    Channel(Snowflake),
    Guild(Snowflake),
    /// A person, with their membership of `guild` when there is one.
    User { user_id: Snowflake, guild: Option<Snowflake> },
}

/// Keys whose values are never shown: what could sign in as someone, and
/// the account's own contact details.
const SECRET_KEYS: &[&str] = &[
    "token",
    "access_token",
    "refresh_token",
    "authorization",
    "password",
    "cookie",
    "ticket",
    "email",
    "phone",
];

/// `value` without any of [`SECRET_KEYS`], at any depth.
pub(crate) fn scrub(value: &mut Value) {
    match value {
        Value::Object(map) => {
            map.retain(|key, _| !SECRET_KEYS.contains(&key.to_ascii_lowercase().as_str()));
            map.values_mut().for_each(scrub);
        }
        Value::Array(items) => items.iter_mut().for_each(scrub),
        _ => {}
    }
}

fn pretty(mut value: Value) -> String {
    scrub(&mut value);
    serde_json::to_string_pretty(&value).unwrap_or_default()
}

impl AppState {
    /// Whether View Raw items are offered.
    pub(crate) fn view_raw_on(&self) -> bool {
        self.capture.borrow().view_raw
    }

    /// Opens the View Raw dialog for `target`, or says it is not loaded.
    pub(crate) fn show_raw(self: &Rc<Self>, target: RawTarget) {
        let found = self
            .with_session(|session| {
                session.store.read(|state| -> Option<(String, Value, Option<String>)> {
                    match target {
                        RawTarget::Message { channel_id, message_id } => {
                            let message = state.messages.get(&channel_id)?.get(message_id)?;
                            Some(("Message".to_owned(), serde_json::to_value(message).ok()?, Some(message.content.clone())))
                        }
                        RawTarget::Channel(id) => {
                            let channel = state.channels.get(&id)?;
                            Some((channel.display_name(), serde_json::to_value(channel).ok()?, None))
                        }
                        RawTarget::Guild(id) => {
                            let guild = state.guilds.get(&id)?;
                            Some((guild.name.clone(), serde_json::to_value(guild).ok()?, None))
                        }
                        RawTarget::User { user_id, guild } => {
                            let user = state.users.get(&user_id).or_else(|| {
                                state.me.as_ref().filter(|me| me.id == user_id)
                            })?;
                            let name = state.display_name(guild, user);
                            let member = guild.and_then(|guild| state.member(guild, user_id));
                            let value = match member {
                                Some(member) => serde_json::json!({ "user": serde_json::to_value(user).ok()?, "member": serde_json::to_value(member).ok()? }),
                                None => serde_json::to_value(user).ok()?,
                            };
                            Some((name, value, None))
                        }
                    }
                })
            })
            .flatten();
        match found {
            Some((title, value, content)) => self.raw_dialog(&title, &pretty(value), content.as_deref()),
            None => self.set_status("That isn't loaded."),
        }
    }

    fn raw_dialog(self: &Rc<Self>, title: &str, json: &str, content: Option<&str>) {
        let dialog = adw::Dialog::new();
        dialog.set_title(&format!("Raw: {title}"));
        dialog.set_content_width(640);
        dialog.set_content_height(560);

        let stack = gtk::Stack::new();
        stack.set_vexpand(true);
        stack.add_titled(&source_view(json), Some("json"), "JSON");
        if let Some(content) = content {
            stack.add_titled(&source_view(content), Some("content"), "Content");
        }

        let header = adw::HeaderBar::new();
        if content.is_some() {
            let switcher = gtk::StackSwitcher::new();
            switcher.set_stack(Some(&stack));
            header.set_title_widget(Some(&switcher));
        }
        let copy = gtk::Button::with_label("Copy");
        copy.set_tooltip_text(Some("Copy what is shown"));
        let texts = [
            ("content", content.unwrap_or_default().to_owned()),
            ("json", json.to_owned()),
        ];
        let shown = stack.clone();
        let app = self.clone();
        copy.connect_clicked(move |button| {
            let page = shown.visible_child_name().unwrap_or_default();
            if let Some((_, text)) = texts.iter().find(|(name, _)| *name == page.as_str()) {
                button.clipboard().set_text(text);
                app.set_status("Copied");
            }
        });
        header.pack_start(&copy);

        let view = adw::ToolbarView::new();
        view.add_top_bar(&header);
        view.set_content(Some(&stack));
        dialog.set_child(Some(&view));
        dialog.present(Some(&self.window));
    }
}

/// Read-only, selectable monospace text in a scrolled window.
fn source_view(text: &str) -> gtk::ScrolledWindow {
    let view = gtk::TextView::new();
    view.set_editable(false);
    view.set_cursor_visible(false);
    view.set_monospace(true);
    view.set_wrap_mode(gtk::WrapMode::WordChar);
    view.set_top_margin(12);
    view.set_bottom_margin(12);
    view.set_left_margin(12);
    view.set_right_margin(12);
    view.buffer().set_text(text);
    let scroll = gtk::ScrolledWindow::new();
    crate::smooth_scroll::attach(&scroll);
    scroll.set_policy(gtk::PolicyType::Never, gtk::PolicyType::Automatic);
    scroll.set_child(Some(&view));
    scroll
}

#[cfg(test)]
mod tests {
    use super::scrub;
    use serde_json::json;

    #[test]
    fn secrets_are_taken_out_at_any_depth() {
        let mut value = json!({
            "id": "1",
            "email": "a@example.com",
            "Phone": "+1",
            "nested": [{"token": "x", "name": "kept"}],
            "user": {"username": "ada", "password": "p"}
        });
        scrub(&mut value);
        assert_eq!(
            value,
            json!({"id": "1", "nested": [{"name": "kept"}], "user": {"username": "ada"}})
        );
    }
}
