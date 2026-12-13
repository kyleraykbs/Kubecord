//! Settings → Features → Permissions Viewer: what a member may do in a
//! server, or in one channel, permission by permission, and which roles and
//! channel overwrites decide each. Everything comes from the store (the
//! roles and overwrites Discord sent); nothing is asked of Discord.

use std::rc::Rc;

use gtk::glib;
use gtk::prelude::*;
use libadwaita as adw;
use libadwaita::prelude::*;

use kc_core::Snowflake;
use kc_state::permissions::{self, Decision, Override, Reason, Source};
use kc_state::{Channel, State};

use crate::shell::AppState;

/// One permission's row.
struct Row {
    name: &'static str,
    description: &'static str,
    allowed: bool,
    why: String,
}

/// What the dialog shows, read from the store at once.
struct View {
    who: String,
    place: String,
    /// The owner or an administrator: every permission, whatever else.
    note: Option<String>,
    groups: Vec<(&'static str, Vec<Row>)>,
}

impl AppState {
    /// Whether Settings → Features → Permissions Viewer is on.
    pub(crate) fn permissions_viewer(&self) -> bool {
        self.capture.borrow().permissions_viewer
    }

    /// Shows what `user` may do in `guild`, or in `channel` (one of its
    /// channels or categories) when given.
    pub(crate) fn show_permissions(
        self: &Rc<Self>,
        guild: Snowflake,
        user: Snowflake,
        channel: Option<Snowflake>,
    ) {
        let view = self
            .with_session(|session| session.store.read(|state| build(state, guild, user, channel)))
            .flatten();
        let Some(view) = view else {
            self.set_status("Nothing is known yet of their roles here");
            return;
        };

        let page = adw::PreferencesPage::new();
        if let Some(note) = &view.note {
            let group = adw::PreferencesGroup::new();
            let label = gtk::Label::new(Some(note));
            label.set_wrap(true);
            label.set_xalign(0.0);
            label.add_css_class("kc-permissions-note");
            group.add(&label);
            page.add(&group);
        }
        for (title, rows) in &view.groups {
            let group = adw::PreferencesGroup::new();
            group.set_title(title);
            for row in rows {
                group.add(&permission_row(row));
            }
            page.add(&group);
        }

        let header = adw::HeaderBar::new();
        header.set_title_widget(Some(&adw::WindowTitle::new(
            &view.who,
            &format!("in {}", view.place),
        )));
        let toolbar = adw::ToolbarView::new();
        toolbar.add_top_bar(&header);
        toolbar.set_content(Some(&page));
        let dialog = adw::Dialog::new();
        dialog.set_title("Permissions");
        dialog.set_content_width(560);
        dialog.set_content_height(680);
        dialog.set_child(Some(&toolbar));
        dialog.present(Some(&self.window));
    }
}

fn permission_row(row: &Row) -> adw::ActionRow {
    let item = adw::ActionRow::new();
    item.set_title(row.name);
    item.set_subtitle(&glib::markup_escape_text(&row.why));
    item.set_tooltip_text(Some(row.description));
    let (icon, class, said) = if row.allowed {
        ("object-select-symbolic", "success", "Allowed")
    } else {
        ("window-close-symbolic", "error", "Denied")
    };
    let mark = gtk::Image::from_icon_name(icon);
    mark.add_css_class(class);
    mark.set_tooltip_text(Some(said));
    mark.update_property(&[gtk::accessible::Property::Label(said)]);
    item.add_prefix(&mark);
    item
}

/// Reads everything the dialog shows. `None` when the server is unknown.
fn build(state: &State, guild_id: Snowflake, user: Snowflake, channel: Option<Snowflake>) -> Option<View> {
    let guild = state.guilds.get(&guild_id)?;
    let channel: Option<&Channel> = channel.and_then(|id| state.channels.get(&id));
    // A thread has its parent's overwrites.
    let source = channel.map(|channel| {
        if channel.kind.is_thread() {
            channel
                .parent_id
                .and_then(|parent| state.channels.get(&parent))
                .unwrap_or(channel)
        } else {
            channel
        }
    });
    let roles: Vec<Snowflake> = state
        .member(guild_id, user)
        .map(|member| member.roles.clone())
        .unwrap_or_default();
    let who = state
        .users
        .get(&user)
        .map(|person| state.display_name(Some(guild_id), person))
        .unwrap_or_else(|| user.to_string());
    let place = match channel {
        Some(channel) if channel.kind.is_category() => {
            format!("the {} category", channel.display_name())
        }
        // Discord withholds the names of channels you can't view.
        Some(channel) if channel.name_withheld() => "a hidden channel".to_owned(),
        Some(channel) => format!("#{}", channel.display_name()),
        None => guild.name.clone(),
    };
    let names = Names { state, guild_id, who: &who };
    let note = permissions::override_of(guild, user, &roles).map(|reason| match reason {
        Override::Owner => format!("{who} owns the server, so has every permission."),
        Override::Administrator(from) => format!(
            "{who} is an administrator (from {}), so has every permission, whatever the channels' overwrites say.",
            from.iter().map(|role| names.role(*role)).collect::<Vec<_>>().join(", ")
        ),
    });
    let overwrites = source.map(|source| source.permission_overwrites.as_slice());
    let mut groups = Vec::new();
    for (title, list) in permissions::GROUPS {
        let rows: Vec<Row> = list
            .iter()
            .filter(|info| channel.is_none() || info.in_channels)
            .map(|info| {
                let decision = permissions::explain(guild, overwrites, user, &roles, info.bit);
                Row {
                    name: info.name,
                    description: info.description,
                    allowed: decision.allowed,
                    why: if note.is_some() {
                        String::new()
                    } else {
                        names.why(&decision)
                    },
                }
            })
            .collect();
        if !rows.is_empty() {
            groups.push((*title, rows));
        }
    }
    // Without View Channel nothing else here can be used.
    let note = match (&note, channel) {
        (None, Some(_)) if !permissions::explain(guild, overwrites, user, &roles, permissions::VIEW_CHANNEL).allowed => {
            Some(format!("{who} can't view this channel, so none of the rest can be used here."))
        }
        // Discord has not sent their membership: only @everyone counts.
        (None, _) if state.member(guild_id, user).is_none() => Some(format!(
            "{who}'s roles here are not known yet, so this counts only what @everyone may do."
        )),
        _ => note,
    };
    Some(View { who, place, note, groups })
}

/// Why `user` has, or lacks, one permission, in words (see [`Names::why`]).
pub(crate) fn why(state: &State, guild_id: Snowflake, who: &str, decision: &Decision) -> String {
    Names { state, guild_id, who }.why(decision)
}

/// Names the roles and overwrites in the reasons.
struct Names<'a> {
    state: &'a State,
    guild_id: Snowflake,
    who: &'a str,
}

impl Names<'_> {
    fn role(&self, id: Snowflake) -> String {
        role_name(self.state, self.guild_id, id)
    }

    fn source(&self, source: Source) -> String {
        match source {
            Source::Role(id) => self.role(id),
            Source::EveryoneOverwrite => "the channel's setting for @everyone".to_owned(),
            Source::RoleOverwrite(id) => format!("the channel's setting for {}", self.role(id)),
            Source::MemberOverwrite => format!("the channel's setting for {}", self.who),
        }
    }

    /// "Granted by @Mod, @everyone", "Denied by the channel's setting for
    /// @everyone; over @Member", "No role grants it".
    fn why(&self, decision: &Decision) -> String {
        let (decisive, overruled): (Vec<&Reason>, Vec<&Reason>) =
            decision.reasons.iter().partition(|reason| reason.decisive);
        if decisive.is_empty() {
            return "No role grants it".to_owned();
        }
        let verb = if decision.allowed {
            if decisive.iter().all(|reason| matches!(reason.source, Source::Role(_))) {
                "Granted by"
            } else {
                "Allowed by"
            }
        } else {
            "Denied by"
        };
        let list = |reasons: &[&Reason]| {
            reasons
                .iter()
                .map(|reason| match reason.source {
                    // Beside a channel's settings, say which is the role.
                    Source::Role(id) if !overruled.is_empty() => format!("the {} role", self.role(id)),
                    source => self.source(source),
                })
                .collect::<Vec<_>>()
                .join(", ")
        };
        let mut text = format!("{verb} {}", list(&decisive));
        if !overruled.is_empty() {
            text.push_str(&format!("; overrides {}", list(&overruled)));
        }
        text
    }
}

/// A role's name with its `@`, `@everyone` for the server's own.
pub(crate) fn role_name(state: &State, guild_id: Snowflake, id: Snowflake) -> String {
    if id == guild_id {
        return "@everyone".to_owned();
    }
    state
        .guilds
        .get(&guild_id)
        .and_then(|guild| guild.roles.iter().find(|role| role.id == id))
        .map(|role| format!("@{}", role.name))
        .unwrap_or_else(|| "a deleted role".to_owned())
}
