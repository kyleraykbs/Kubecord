//! Settings → Features → Show Hidden Channels: a server's channels the
//! account may not view are listed too, dimmed with a lock. Discord sends a
//! user account all of a server's channels, with their names, topics and
//! permission overwrites; the web client only leaves the hidden ones out.
//! Clicking one opens nothing (no history is fetched, nothing subscribed:
//! Discord would refuse, and the web client never asks): it shows what the
//! store knows of the channel and who may view it.

use std::rc::Rc;

use gtk::glib;
use gtk::prelude::*;
use libadwaita as adw;
use libadwaita::prelude::*;

use kc_core::Snowflake;
use kc_state::permissions::{self, VIEW_CHANNEL};
use kc_state::{Channel, ChannelType, Overwrite, State};

use crate::shell::AppState;

/// Someone, or a role, with a say in who views the channel.
struct Viewer {
    name: String,
    /// A role's colour (zero for none); `None` for a member.
    color: Option<u32>,
    avatar: Option<String>,
}

/// What the panel shows, read from the store at once.
struct Panel {
    name: String,
    /// Discord withheld its name (and topic): it says only that it exists.
    withheld: bool,
    kind: &'static str,
    category: Option<String>,
    topic: Option<String>,
    nsfw: bool,
    slowmode: u32,
    /// Why the account cannot view it.
    why: String,
    allowed: Vec<Viewer>,
    denied: Vec<Viewer>,
}

impl AppState {
    /// Whether Settings → Features → Show Hidden Channels is on.
    pub(crate) fn show_hidden_channels(&self) -> bool {
        self.capture.borrow().show_hidden_channels
    }

    /// The panel of a channel the account may not view, from the store.
    pub(crate) fn show_hidden_channel(self: &Rc<Self>, channel: Snowflake) {
        let panel = self
            .with_session(|session| {
                let me = session.user.as_ref().map(|user| user.id)?;
                session.store.read(|state| build(state, channel, me))
            })
            .flatten();
        let Some(panel) = panel else {
            return;
        };

        let page = adw::PreferencesPage::new();
        let top = adw::PreferencesGroup::new();
        let header = gtk::Box::new(gtk::Orientation::Vertical, 6);
        header.set_halign(gtk::Align::Center);
        let lock = gtk::Image::from_icon_name(lock_icon());
        lock.set_pixel_size(48);
        lock.add_css_class("dim-label");
        header.append(&lock);
        let title = gtk::Label::new(Some(&if panel.withheld {
            panel.name.clone()
        } else {
            format!("#{}", panel.name)
        }));
        title.add_css_class("title-2");
        title.set_wrap(true);
        header.append(&title);
        let blurb = gtk::Label::new(Some(if panel.withheld {
            "You can't view this channel. Discord no longer tells apps the names or topics of channels you can't view, only that they exist, where they sit and who can see them."
        } else {
            "You can't view this channel, so its messages are not shown."
        }));
        blurb.add_css_class("dim-label");
        blurb.set_wrap(true);
        blurb.set_justify(gtk::Justification::Center);
        header.append(&blurb);
        top.add(&header);
        page.add(&top);

        let about = adw::PreferencesGroup::new();
        about.set_title("About");
        let fact = |title: &str, value: &str| {
            let row = adw::ActionRow::new();
            row.set_title(title);
            row.set_subtitle(&glib::markup_escape_text(value));
            row.set_subtitle_selectable(true);
            row.add_css_class("property");
            about.add(&row);
        };
        fact("Type", panel.kind);
        if let Some(category) = &panel.category {
            fact("Category", category);
        }
        fact(
            "Topic",
            panel.topic.as_deref().filter(|topic| !topic.is_empty()).unwrap_or("No topic"),
        );
        if panel.nsfw {
            fact("Age-Restricted", "Yes");
        }
        if panel.slowmode > 0 {
            fact("Slowmode", &format!("{} s between messages", panel.slowmode));
        }
        fact("Why You Can't View It", &panel.why);
        page.add(&about);

        for (title, description, list) in [
            (
                "Who Can View It",
                "Allowed by the channel's own settings. Administrators and the owner always can.",
                &panel.allowed,
            ),
            ("Who Can't", "Denied by the channel's own settings.", &panel.denied),
        ] {
            let group = adw::PreferencesGroup::new();
            group.set_title(title);
            group.set_description(Some(description));
            if list.is_empty() {
                let row = adw::ActionRow::new();
                row.set_title("No one named");
                row.add_css_class("dim-label");
                group.add(&row);
            }
            for viewer in list {
                let row = adw::ActionRow::new();
                row.set_title(&glib::markup_escape_text(&viewer.name));
                match viewer.color {
                    Some(color) => row.add_prefix(&crate::moderation::color_dot(color)),
                    None => row.add_prefix(&self.images.avatar(28, &viewer.name, viewer.avatar.as_deref())),
                }
                group.add(&row);
            }
            page.add(&group);
        }

        let toolbar = adw::ToolbarView::new();
        toolbar.add_top_bar(&adw::HeaderBar::new());
        toolbar.set_content(Some(&page));
        let dialog = adw::Dialog::new();
        dialog.set_title("Hidden Channel");
        dialog.set_content_width(480);
        dialog.set_content_height(640);
        dialog.set_child(Some(&toolbar));
        dialog.present(Some(&self.window));
    }
}

/// The lock on hidden channels.
pub(crate) fn lock_icon() -> &'static str {
    crate::widgets::first_icon(&["changes-prevent-symbolic", "system-lock-screen-symbolic"])
}

fn build(state: &State, channel_id: Snowflake, me: Snowflake) -> Option<Panel> {
    let channel = state.channels.get(&channel_id)?;
    let guild_id = channel.guild_id?;
    let guild = state.guilds.get(&guild_id)?;
    let roles: Vec<Snowflake> = state
        .member(guild_id, me)
        .map(|member| member.roles.clone())
        .unwrap_or_default();
    let decision = permissions::explain(guild, Some(&channel.permission_overwrites), me, &roles, VIEW_CHANNEL);
    let viewer = |overwrite: &Overwrite| -> Viewer {
        if overwrite.kind == Overwrite::MEMBER {
            let user = state.users.get(&overwrite.id);
            Viewer {
                name: user
                    .map(|user| state.display_name(Some(guild_id), user))
                    .unwrap_or_else(|| format!("Someone ({})", overwrite.id)),
                color: None,
                avatar: user.map(|user| kc_http::cdn::user_avatar(user.id, user.avatar.as_deref(), 56)),
            }
        } else {
            Viewer {
                name: crate::permissions_view::role_name(state, guild_id, overwrite.id),
                color: Some(
                    guild
                        .roles
                        .iter()
                        .find(|role| role.id == overwrite.id)
                        .map_or(0, |role| role.color),
                ),
                avatar: None,
            }
        }
    };
    let pick = |bits: fn(&Overwrite) -> u64| -> Vec<Viewer> {
        let mut list: Vec<&Overwrite> = channel
            .permission_overwrites
            .iter()
            .filter(|overwrite| bits(overwrite) & VIEW_CHANNEL != 0)
            .collect();
        // Roles first, as Discord lists them, then members.
        list.sort_by_key(|overwrite| overwrite.kind);
        list.into_iter().map(viewer).collect()
    };
    Some(Panel {
        name: channel.display_name(),
        withheld: channel.name_withheld(),
        kind: kind_name(channel),
        category: channel
            .parent_id
            .and_then(|parent| state.channels.get(&parent))
            .map(Channel::display_name),
        topic: channel.topic.clone(),
        nsfw: channel.nsfw.unwrap_or(false),
        slowmode: channel.rate_limit_per_user.unwrap_or(0),
        why: crate::permissions_view::why(state, guild_id, "you", &decision),
        allowed: pick(|overwrite| overwrite.allow),
        denied: pick(|overwrite| overwrite.deny),
    })
}

fn kind_name(channel: &Channel) -> &'static str {
    match channel.kind {
        ChannelType::GuildText => "Text channel",
        ChannelType::GuildVoice => "Voice channel",
        ChannelType::GuildAnnouncement => "Announcement channel",
        ChannelType::GuildStageVoice => "Stage channel",
        ChannelType::GuildForum => "Forum channel",
        ChannelType::GuildMedia => "Media channel",
        ChannelType::GuildDirectory => "Directory channel",
        ChannelType::GuildCategory => "Category",
        _ => "Channel",
    }
}
