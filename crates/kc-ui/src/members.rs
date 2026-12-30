//! The member list, the channel header, the user bar and profile popovers.

use std::cell::Cell;
use std::rc::Rc;

use gtk::prelude::*;
use libadwaita as adw;
use libadwaita::prelude::*;

use kc_core::Snowflake;
use kc_http::cdn;
use kc_state::{ChannelType, MemberListItem, StatusEmoji};

use crate::name_extras::NameLook;
use crate::session;
use crate::shell::AppState;
use crate::video_setup::spawn_local;
use crate::widgets::{avatar_with_status, clear_box, label, status_dot, status_label};

/// Rows drawn before the list is cut off; they come as it is scrolled.
const MAX_MEMBER_ROWS: usize = 3000;

#[derive(Clone, PartialEq)]
enum MemberRow {
    Header(String),
    /// A heading that folds the members under it.
    Section { guild: Snowflake, group: String, text: String, folded: bool },
    Member {
        id: Snowflake,
        name: String,
        avatar: String,
        color: Option<u32>,
        status: String,
        summary: Option<kc_state::StatusLine>,
        bot: bool,
        look: NameLook,
        around: Option<kc_state::Decoration>,
        tag: Option<kc_state::ServerTag>,
    },
}

/// Rows made at once; the others follow a few a frame.
const FIRST_ROWS: usize = 8;
/// How long making more of them may hold up a frame.
const ROWS_BUDGET: std::time::Duration = std::time::Duration::from_millis(2);

/// The rows the member panel shows, and those still to be made.
#[derive(Default)]
pub(crate) struct MembersShown {
    rows: Vec<(MemberRow, gtk::Widget)>,
    /// The last still to come first.
    waiting: Vec<MemberRow>,
    /// With sections folded: where each of the rows, those waiting too, is in
    /// the whole list. Empty with none folded.
    places: Vec<usize>,
    /// Counts up with each new list, so that an older one stops.
    list: u64,
    queued: bool,
    asking: bool,
}

impl MembersShown {
    /// Takes the rows shown apart for `rows`: for each of these the widget
    /// it has already, and the widgets nothing uses now.
    fn keep(&mut self, rows: &[MemberRow]) -> (Vec<Option<gtk::Widget>>, Vec<gtk::Widget>) {
        let mut old: Vec<Option<(MemberRow, gtk::Widget)>> = std::mem::take(&mut self.rows).into_iter().map(Some).collect();
        let mut by_id: std::collections::HashMap<Snowflake, usize> = std::collections::HashMap::new();
        for (index, row) in old.iter().enumerate() {
            if let Some((MemberRow::Member { id, .. }, _)) = row {
                by_id.insert(*id, index);
            }
        }
        let kept = rows
            .iter()
            .map(|row| {
                let index = match row {
                    MemberRow::Member { id, .. } => *by_id.get(id)?,
                    MemberRow::Header(_) | MemberRow::Section { .. } => old.iter().position(|old| old.as_ref().is_some_and(|(old, _)| old == row))?,
                };
                old[index].take_if(|(old, _)| old == row).map(|(_, widget)| widget)
            })
            .collect();
        (kept, old.into_iter().flatten().map(|(_, widget)| widget).collect())
    }
}

impl AppState {
    /// Fills the chat header from the selected channel.
    pub(crate) fn render_channel_header(self: &Rc<Self>) {
        let info = self.with_session(|session| {
            let channel_id = session.selected_channel?;
            session.store.read(|state| {
                let channel = state.channels.get(&channel_id)?;
                let title = state.channel_title(channel);
                let guild = channel
                    .guild_id
                    .and_then(|id| state.guilds.get(&id))
                    .map(|guild| guild.name.clone());
                // A thread has no topic: it says where it is.
                let parent = channel.parent_id.filter(|_| channel.kind.is_thread()).and_then(|id| state.channels.get(&id));
                let topic = match parent {
                    Some(parent) if parent.kind.is_forum() => format!("in {}", parent.display_name()),
                    Some(parent) => format!("in #{}", parent.display_name()),
                    None => channel.topic.clone().unwrap_or_default(),
                };
                Some((channel.kind, title, topic, guild))
            })
        });
        let dm_mode = self.with_session(|session| session.dm_mode).unwrap_or(true);

        match info.flatten() {
            Some((kind, title, topic, guild)) => {
                let icon = match kind {
                    ChannelType::Dm => "avatar-default-symbolic",
                    ChannelType::GroupDm => "system-users-symbolic",
                    ChannelType::GuildVoice | ChannelType::GuildStageVoice => {
                        "audio-volume-high-symbolic"
                    }
                    kind if kind.is_thread() => "mail-reply-sender-symbolic",
                    _ => "",
                };
                self.header_icon.set_visible(!icon.is_empty());
                self.header_icon.set_icon_name(Some(icon));
                let prefix = if icon.is_empty() { "# " } else { "" };
                self.channel_title_label
                    .set_label(&format!("{prefix}{title}"));
                let first_line = topic.lines().next().unwrap_or("");
                self.channel_topic_label.set_label(first_line);
                self.channel_topic_label
                    .set_tooltip_text((!topic.is_empty()).then_some(topic.as_str()));
                if kind == ChannelType::Dm {
                    self.render_dm_status();
                }
                let voice_channel = kind.is_voice() && !kind.is_text();
                self.side_chat_toggle.set_visible(voice_channel);
                let text_channel = kind.is_text() || (voice_channel && self.side_chat.get());
                self.search_entry.set_visible(text_channel && self.room_for_search());
                self.search_button.set_visible(text_channel);
                self.pins_button.set_visible(text_channel && !kind.is_forum());
                // A channel's threads; in a thread, what can be done with it.
                let has_threads = matches!(kind, ChannelType::GuildText | ChannelType::GuildAnnouncement);
                self.threads_button.set_visible(has_threads || kind.is_thread());
                self.threads_button.set_tooltip_text(Some(if has_threads { "Threads" } else { "Thread Options" }));
                self.threads_button.set_icon_name(crate::widgets::first_icon(if has_threads {
                    &["kc-threads-symbolic", "chat-bubbles-text-symbolic"]
                } else {
                    &["view-more-symbolic"]
                }));
                self.share_button.set_visible(text_channel && !kind.is_forum());
                // A call button for DMs and group DMs; reflects whether a
                // call in this channel is already up.
                let is_dm = matches!(kind, ChannelType::Dm | ChannelType::GroupDm);
                self.dm_call_button.set_visible(is_dm);
                self.dm_add_button.set_visible(is_dm);
                self.dm_add_button.set_tooltip_text(Some(if kind == ChannelType::GroupDm {
                    "Add Friends to Group"
                } else {
                    "Add Friends to DM"
                }));
                if is_dm {
                    let in_call = self
                        .with_session(|session| {
                            let channel = session.selected_channel;
                            session
                                .voice
                                .as_ref()
                                .map(|voice| Some(voice.channel_id) == channel)
                        })
                        .flatten()
                        .unwrap_or(false);
                    self.dm_call_button.set_tooltip_text(Some(if in_call {
                        "Disconnect"
                    } else {
                        "Start Voice Call"
                    }));
                    self.dm_call_button.set_icon_name(if in_call {
                        "call-stop-symbolic"
                    } else {
                        "call-start-symbolic"
                    });
                }
                self.search_entry.set_placeholder_text(Some(&match &guild {
                    Some(guild) => format!("Search {guild}"),
                    None => "Search".to_owned(),
                }));
                self.set_window_title(&match guild {
                    Some(guild) => format!("{title} — {guild}"),
                    None => title,
                });
            }
            None => {
                self.header_icon.set_visible(dm_mode);
                self.header_icon
                    .set_icon_name(Some("system-users-symbolic"));
                self.channel_title_label
                    .set_label(if dm_mode { "Friends" } else { "" });
                self.channel_topic_label.set_label("");
                self.search_entry.set_visible(false);
                self.search_button.set_visible(false);
                self.pins_button.set_visible(false);
                self.threads_button.set_visible(false);
                self.share_button.set_visible(false);
                self.dm_call_button.set_visible(false);
                self.dm_add_button.set_visible(false);
                self.side_chat_toggle.set_visible(false);
                self.set_window_title("Kubecord");
            }
        }
    }

    /// The account's own name, avatar and status in the sidebar.
    pub(crate) fn render_user_bar(self: &Rc<Self>) {
        let info = self.with_session(|session| {
            let connection = session.connection.label();
            let ready = matches!(session.connection, session::ConnState::Ready);
            let fallback = self.account_name(&session.account);
            session.store.read(|state| {
                let user = state.me.clone().or_else(|| session.user.clone());
                let status = state.status.clone().unwrap_or_else(|| "online".to_owned());
                let custom = state
                    .custom_status
                    .as_ref()
                    .map(kc_state::CustomStatus::line)
                    .filter(|line| line.emoji.is_some() || !line.text.is_empty());
                (user, status, custom, connection, ready, fallback)
            })
        });
        // Until the account is in: a spinning arc where the talking ring
        // goes, and the bar's text says so.
        let connecting = info.as_ref().is_some_and(|(_, _, _, _, ready, _)| !ready);
        if connecting {
            self.user_avatar_slot.add_css_class("kc-connecting");
        } else {
            self.user_avatar_slot.remove_css_class("kc-connecting");
        }
        clear_box(&self.user_status_emoji);
        self.user_status_emoji.set_visible(false);
        let Some((user, status, custom, connection, ready, fallback)) = info else {
            self.user_name_label.set_label("Not signed in");
            self.user_status_label.set_label("");
            return;
        };

        // Rebuild the avatar overlay so the status dot reflects the present.
        let mut child = self.user_avatar_slot.first_child();
        while let Some(widget) = child {
            child = widget.next_sibling();
            if widget != *self.user_avatar.upcast_ref::<gtk::Widget>()
                && !widget.has_css_class("kc-user-ring")
            {
                self.user_avatar_slot.remove_overlay(&widget);
            }
        }

        match user {
            Some(user) => {
                let name = user.display_name().to_owned();
                self.user_avatar.set_text(Some(&name));
                self.images.set_avatar(
                    &self.user_avatar,
                    &cdn::user_avatar(user.id, user.avatar.as_deref(), 128),
                );
                self.user_name_label.set_label(&name);
                // On the picture, not on the room around it for the ring.
                let picture = cdn::user_avatar(user.id, user.avatar.as_deref(), 128);
                if let Some(scene) = self.worn(self.user_avatar.size(), Some(&picture), user.avatar_decoration_data, false) {
                    scene.lie_over(&self.user_avatar);
                    scene.set_margin_top(3);
                    scene.set_margin_bottom(3);
                    scene.set_margin_start(3);
                    scene.set_margin_end(3);
                    self.user_avatar_slot.add_overlay(&scene);
                    self.user_avatar_slot.set_clip_overlay(&scene, false);
                    crate::nitro::plays_over(&scene, &self.user_avatar);
                }
            }
            // Not heard from Discord yet (or never will: signed out).
            None => self.user_name_label.set_label(&fallback),
        }
        if ready {
            let shown = if status == "invisible" {
                "offline"
            } else {
                &status
            };
            let dot = status_dot(shown);
            // On the picture, not on the room around it for the talking ring.
            dot.set_margin_end(4);
            dot.set_margin_bottom(4);
            self.user_avatar_slot.add_overlay(&dot);
            // The custom status (its emoji drawn ahead of the text, so a
            // server emoji shows too), else the status itself.
            let text = match &custom {
                Some(line) => {
                    if let Some(emoji) = &line.emoji {
                        self.user_status_emoji.append(&crate::widgets::status_emoji_widget(
                            &self.images,
                            emoji,
                            14,
                        ));
                        self.user_status_emoji.set_visible(true);
                    }
                    if line.text.is_empty() {
                        status_label(&status).to_owned()
                    } else {
                        line.text.clone()
                    }
                }
                None => status_label(&status).to_owned(),
            };
            self.user_status_label.set_label(&text);
        } else {
            self.user_status_label.set_label(&connection);
        }
    }

    /// Changes the account's status here and for its other sessions.
    pub(crate) fn set_own_status(self: &Rc<Self>, status: &'static str) {
        let Some((account, http, store)) = self.active() else {
            return;
        };
        let custom = store.read(|state| state.custom_status.clone());
        if let Some(gateway) = session::gateway(account) {
            gateway.update_presence(status, custom.as_ref().map(presence_custom), false);
        }
        // The whole StatusSettings goes back with the new status, as the
        // web client sends it; kept at once so a quick second change builds
        // on this one.
        let now = kc_state::time::unix_millis_now();
        let settings = store.write(|state| {
            state.status = Some(status.to_owned());
            state.status_settings = state.status_settings.with_status(status, None, now);
            state.status_settings.clone()
        });
        self.render_user_bar();
        self.spawn(
            async move { http.set_status_settings(&settings).await },
            |app, result| {
                if let Err(error) = result {
                    app.set_status(&format!("Could not save status: {error}"));
                }
            },
        );
    }

    /// Sets the custom status -- its text and emoji -- or clears it when both
    /// are empty.
    pub(crate) fn set_custom_status(self: &Rc<Self>, text: String, emoji: Option<StatusEmoji>) {
        let Some((account, http, store)) = self.active() else {
            return;
        };
        let text = text.trim().to_owned();
        let (emoji_name, emoji_id) = match &emoji {
            Some(StatusEmoji::Unicode(name)) => (Some(name.clone()), None),
            Some(StatusEmoji::Custom { id, name, .. }) => (Some(name.clone()), Some(*id)),
            None => (None, None),
        };
        let custom = (!text.is_empty() || emoji.is_some()).then(|| kc_state::CustomStatus {
            text: (!text.is_empty()).then(|| text.clone()),
            emoji_name: emoji_name.clone(),
            emoji_id,
        });
        let status =
            store.read(|state| state.status.clone().unwrap_or_else(|| "online".to_owned()));
        if let Some(gateway) = session::gateway(account) {
            gateway.update_presence(&status, custom.as_ref().map(presence_custom), false);
        }
        let proto = custom.as_ref().map(|custom| kc_state::settings_proto::CustomStatusProto {
            text: custom.text.clone().unwrap_or_default(),
            emoji_id: custom.emoji_id.map(|id| id.get()).unwrap_or(0),
            emoji_name: custom.emoji_name.clone().unwrap_or_default(),
            ..Default::default()
        });
        let now = kc_state::time::unix_millis_now();
        let settings = store.write(|state| {
            state.custom_status = custom.clone();
            state.status_settings = state.status_settings.with_custom_status(proto, now);
            state.status_settings.clone()
        });
        self.render_user_bar();
        self.spawn(
            async move { http.set_status_settings(&settings).await },
            |app, result| {
                if let Err(error) = result {
                    app.set_status(&format!("Could not save custom status: {error}"));
                }
            },
        );
    }

    /// Renders the member panel for the selected guild channel, or the
    /// recipients of a group DM.
    pub(crate) fn render_members(self: &Rc<Self>) {
        crate::stalls::step("member list", || self.render_members_inner());
    }

    /// Renders the member panel a moment later, once for the many updates a
    /// busy server sends.
    pub(crate) fn queue_members(self: &Rc<Self>) {
        if std::mem::replace(&mut self.members_shown.borrow_mut().queued, true) {
            return;
        }
        let app = Rc::downgrade(self);
        glib::timeout_add_local_once(std::time::Duration::from_millis(150), move || {
            if let Some(app) = app.upgrade() {
                app.members_shown.borrow_mut().queued = false;
                app.render_members();
            }
        });
    }

    /// Makes every row anew (they look different now).
    pub(crate) fn remake_members(self: &Rc<Self>) {
        self.clear_members();
        self.render_members();
    }

    fn clear_members(&self) {
        let mut gone = Vec::new();
        while let Some(row) = self.members_box.first_child() {
            self.members_box.remove(&row);
            gone.push(row);
        }
        let mut shown = self.members_shown.borrow_mut();
        shown.rows.clear();
        shown.waiting.clear();
        shown.places.clear();
        shown.list += 1;
        drop(shown);
        // Hundreds let go of at once held a frame.
        crate::widgets::drop_later(gone);
    }

    fn render_members_inner(self: &Rc<Self>) {
        let data = self.with_session(|session| {
            let channel_id = session.selected_channel?;
            session.store.read(|state| {
                let channel = state.channels.get(&channel_id)?;
                let member = |id: Snowflake, guild: Option<Snowflake>| -> Option<MemberRow> {
                    let user = state.users.get(&id)?;
                    Some(MemberRow::Member {
                        id,
                        name: state.display_name(guild, user),
                        avatar: cdn::user_avatar(id, user.avatar.as_deref(), 64),
                        color: guild.and_then(|guild| state.member_color(guild, id)),
                        status: state.dot_status(id),
                        summary: state.presence(id).and_then(|presence| presence.status_line()),
                        bot: user.bot == Some(true),
                        look: NameLook::of(state, guild, user),
                        around: state.decoration(guild, user),
                        tag: user.server_tag(),
                    })
                };

                if channel.kind == ChannelType::GroupDm {
                    let mut rows = vec![MemberRow::Header("MEMBERS".to_owned())];
                    let mut ids: Vec<Snowflake> = channel
                        .recipients
                        .iter()
                        .flatten()
                        .map(|user| user.id)
                        .collect();
                    ids.extend(state.my_id());
                    rows.extend(ids.into_iter().filter_map(|id| member(id, None)));
                    return Some((rows, None, Vec::new()));
                }
                let guild_id = channel.guild_id?;
                let Some(list) = state.member_list_for(guild_id, channel.id) else {
                    // Nothing synced yet: show the members we happen to know.
                    let mut rows = vec![MemberRow::Header("MEMBERS".to_owned())];
                    rows.extend(
                        state
                            .guild_member_users(guild_id)
                            .into_iter()
                            .take(MAX_MEMBER_ROWS)
                            .filter_map(|user| member(user.id, Some(guild_id))),
                    );
                    return Some((rows, None, Vec::new()));
                };
                let folded = crate::member_sections::folded(guild_id);
                let mut places = Vec::new();
                let items: Vec<(usize, MemberListItem)> = if folded.is_empty() {
                    list.rows().take(MAX_MEMBER_ROWS).cloned().enumerate().collect()
                } else {
                    list.unfolded(&folded).filter_map(|(place, row)| Some((place, row?))).take(MAX_MEMBER_ROWS).collect()
                };
                // Someone who moved may still be known at the old place too,
                // in rows not subscribed to now.
                let mut seen = std::collections::HashSet::new();
                let rows = items
                    .into_iter()
                    .filter(|(_, item)| !matches!(item, MemberListItem::Member { user_id } if !seen.insert(*user_id)))
                    .filter_map(|(place, item)| Some((place, match item {
                        MemberListItem::Group { id, count } => {
                            let count = list.group_counts.get(&id).copied().unwrap_or(count);
                            let name = match id.as_str() {
                                "online" => "Online".to_owned(),
                                "offline" => "Offline".to_owned(),
                                role => role
                                    .parse()
                                    .ok()
                                    .and_then(|role| state.role(guild_id, role))
                                    .map_or_else(|| "Members".to_owned(), |role| role.name.clone()),
                            };
                            MemberRow::Section {
                                guild: guild_id,
                                text: format!("{} — {count}", name.to_uppercase()),
                                folded: folded.contains(&id),
                                group: id,
                            }
                        }
                        MemberListItem::Member { user_id } => member(user_id, Some(guild_id))?,
                    })))
                    .map(|(place, row)| {
                        if !folded.is_empty() {
                            places.push(place);
                        }
                        row
                    })
                    .collect();
                Some((rows, Some((list.member_count, list.online_count)), places))
            })
        });

        let Some((rows, counts, places)) = data.flatten() else {
            self.clear_members();
            self.members_toggle.set_visible(false);
            self.show_member_side(false);
            return;
        };
        self.members_toggle.set_visible(true);
        self.members_guard.set(true);
        self.members_toggle.set_active(self.show_members.get());
        self.members_guard.set(false);
        self.show_member_side(self.show_members.get());
        if !self.show_members.get() {
            self.clear_members();
            return;
        }

        match counts {
            Some((members, online)) => {
                self.member_counts.show(online.into(), members.into());
            }
            None => self.member_counts.tiles.set_visible(false),
        }

        let group = self
            .with_session(|session| {
                let id = session.selected_channel?;
                session.store.read(|state| {
                    state
                        .channels
                        .get(&id)
                        .filter(|channel| channel.kind == ChannelType::GroupDm)
                        .map(|_| id)
                })
            })
            .flatten();
        let had_add = self.members_box.first_child().is_some_and(|first| first.has_css_class("pill"));
        if group.is_some() || had_add {
            // Belongs to one group; the list is short.
            self.clear_members();
        }
        if let Some(group) = group {
            let add = gtk::Button::with_label("Add Friends to Group");
            add.add_css_class("pill");
            add.set_margin_top(8);
            add.set_margin_start(6);
            add.set_margin_end(6);
            let app = self.clone();
            add.connect_clicked(move |_| app.group_dm_dialog(Some(group)));
            self.members_box.append(&add);
        }

        // What stays as it is keeps its row, in its place where it can.
        let (mut kept, gone) = self.members_shown.borrow_mut().keep(&rows);
        for widget in &gone {
            self.members_box.remove(widget);
        }
        crate::widgets::drop_later(gone);
        // Those from the first that has to wait on wait too.
        let make = kept
            .iter()
            .enumerate()
            .filter(|(_, kept)| kept.is_none())
            .nth(FIRST_ROWS)
            .map_or(rows.len(), |(index, _)| index);
        let mut shown = Vec::with_capacity(rows.len());
        let mut rows = rows.into_iter();
        let mut before: Option<gtk::Widget> = None;
        for (row, kept) in rows.by_ref().take(make).zip(&mut kept) {
            let widget = kept.take().unwrap_or_else(|| self.member_row(&row));
            let first = self.members_box.first_child().filter(|_| group.is_none());
            let next = before.as_ref().map_or(first, |before: &gtk::Widget| before.next_sibling());
            if next.as_ref() != Some(&widget) {
                if widget.parent().is_some() {
                    self.members_box.reorder_child_after(&widget, before.as_ref());
                } else if group.is_some() {
                    self.members_box.append(&widget);
                } else {
                    self.members_box.insert_child_after(&widget, before.as_ref());
                }
            }
            before = Some(widget.clone());
            shown.push((row, widget));
        }
        // Those behind them come again, after the ones that wait.
        for widget in kept.into_iter().flatten() {
            self.members_box.remove(&widget);
        }
        let list = {
            let mut own = self.members_shown.borrow_mut();
            own.rows = shown;
            own.waiting = rows.rev().collect();
            own.places = places;
            own.list += 1;
            own.list
        };
        self.leave_room_for_members();
        self.make_waiting_members(list);
        self.queue_member_ranges();
    }

    /// Room for the next of the members Discord has not told us yet: it sends
    /// them by the hundred, as the list is scrolled, and until then a flick
    /// ran into the end.
    fn leave_room_for_members(&self) {
        let total = self
            .with_session(|session| {
                let channel = session.selected_channel?;
                session.store.read(|state| {
                    let guild = state.channels.get(&channel)?.guild_id?;
                    let list = state.member_list_for(guild, channel)?;
                    let folded = crate::member_sections::folded(guild);
                    let total = if folded.is_empty() { list.total() } else { list.unfolded_total(&folded) };
                    Some(total.min(MAX_MEMBER_ROWS))
                })
            })
            .flatten()
            .unwrap_or(0);
        let own = self.members_shown.borrow();
        // As high as a person, not a heading.
        let row = own.rows.iter().rev().find(|(row, _)| matches!(row, MemberRow::Member { .. }));
        // Those that wait to be made have no height yet either.
        let missing = total.max(own.rows.len() + own.waiting.len()) - own.rows.len();
        crate::widgets::leave_room(&self.members_box, row.map(|(_, widget)| widget), missing);
    }

    /// More members come as the list is scrolled.
    pub(crate) fn connect_member_scroll(self: &Rc<Self>) {
        if let Some(scroll) = self.members_scroll() {
            let app = Rc::downgrade(self);
            scroll.vadjustment().connect_value_changed(move |_| {
                if let Some(app) = app.upgrade() {
                    app.queue_member_ranges();
                }
            });
        }
    }

    fn members_scroll(&self) -> Option<gtk::ScrolledWindow> {
        self.members_box.ancestor(gtk::ScrolledWindow::static_type()).and_downcast()
    }

    /// Asks for the members around those that show, a moment after the list
    /// was scrolled or changed.
    pub(crate) fn queue_member_ranges(self: &Rc<Self>) {
        if std::mem::replace(&mut self.members_shown.borrow_mut().asking, true) {
            return;
        }
        let app = Rc::downgrade(self);
        glib::timeout_add_local_once(std::time::Duration::from_millis(150), move || {
            if let Some(app) = app.upgrade() {
                app.members_shown.borrow_mut().asking = false;
                app.ask_member_ranges();
            }
        });
    }

    fn ask_member_ranges(self: &Rc<Self>) {
        let Some(scroll) = self.members_scroll() else { return };
        if !self.show_members.get() || !scroll.is_mapped() {
            return;
        }
        let Some((account, _, _)) = self.active() else { return };
        let at = scroll.vadjustment();
        let made = self.members_shown.borrow().rows.len();
        // Rows are about equally high.
        let row_at = |y: f64| ((y / (at.upper() - crate::widgets::room_left(&self.members_box)).max(1.0)).clamp(0.0, 1.0) * made as f64) as usize;
        let (first, last) = (row_at(at.value()), row_at(at.value() + at.page_size()));
        // Of the whole list, with some of it folded away.
        let place = {
            let own = self.members_shown.borrow();
            own.places.get(first).or(own.places.last()).copied()
        };
        let asked = self.with_session_mut(|session| {
            let channel = session.selected_channel?;
            // Not before the list is subscribed to at all.
            if !session.subscribed.contains(&channel) {
                return None;
            }
            let (guild, ranges) = session.store.read(|state| {
                let guild = state.channels.get(&channel)?.guild_id?;
                let list = state.member_list_for(guild, channel)?;
                let ranges = match place {
                    Some(place) => list.unfolded_ranges(&crate::member_sections::folded(guild), place, last - first + 1),
                    None => kc_state::member_list::ranges(first, last, list.total().min(MAX_MEMBER_ROWS)),
                };
                Some((guild, ranges))
            })?;
            let before = session.member_ranges.insert(channel, ranges.clone());
            let same = before.map_or(ranges.len() == 1, |before| before == ranges);
            (!same).then_some((guild, channel, ranges))
        });
        if let Some((guild, channel, ranges)) = asked.flatten()
            && let Some(gateway) = crate::session::gateway(account)
        {
            gateway.subscribe_member_ranges(guild, channel, &ranges);
        }
    }

    /// Demo `member-sections`: 229 online and 300 offline, of whom Discord
    /// told a hundred. Folding Online must show Offline at once and ask for
    /// who is in it; unfolding brings everyone back.
    pub(crate) fn demo_member_sections(self: &Rc<Self>, store: &kc_state::Store, guild: u64, channel: u64) {
        const ONLINE: u64 = 229;
        const OFFLINE: u64 = 300;
        let block = move |from: u64| {
            let groups = serde_json::json!([{"id": "online", "count": ONLINE}, {"id": "offline", "count": OFFLINE}]);
            let row = |row: u64| match row {
                0 => serde_json::json!({"group": groups[0]}),
                row if row == ONLINE + 1 => serde_json::json!({"group": groups[1]}),
                row => {
                    let id = (50_000_000 + row).to_string();
                    let status = if row <= ONLINE { "online" } else { "offline" };
                    serde_json::json!({"member": {"user": {"id": id, "username": format!("person{row:03}")}, "roles": [],
                        "presence": {"user": {"id": id}, "status": status, "activities": []}}})
                }
            };
            let items: Vec<_> = (from..(from + 100).min(ONLINE + OFFLINE + 2)).map(row).collect();
            serde_json::json!({"guild_id": guild.to_string(), "id": "everyone", "member_count": 529, "online_count": ONLINE,
                "groups": groups, "ops": [{"op": "SYNC", "range": [from, from + 99], "items": items}]})
        };
        store.apply("GUILD_MEMBER_LIST_UPDATE", &block(0));
        let (app, store, channel) = (self.clone(), store.clone(), Snowflake::new(channel));
        glib::spawn_future_local(async move {
            let wait = crate::steady::wait;
            let mut faults = 0;
            let mut check = |what: &str, good: bool| {
                faults += u32::from(!good);
                eprintln!("member-sections: {}{what}", if good { "" } else { "FAULT " });
            };
            let heading = |name: &str| {
                let own = app.members_shown.borrow();
                own.rows.iter().find_map(|(row, widget)| match row {
                    MemberRow::Section { group, .. } if group == name => widget.clone().downcast::<gtk::Button>().ok(),
                    _ => None,
                })
            };
            let counts = || {
                let own = app.members_shown.borrow();
                let people = |status: &str| own.rows.iter().filter(|(row, _)| matches!(row, MemberRow::Member { status: own, .. } if own == status)).count();
                (people("online"), people("offline"))
            };
            // Until every row is made and it is as said: on a busy computer
            // that takes a while. Only never is a fault.
            let settled = async |wanted: (usize, usize)| {
                for _ in 0..600 {
                    wait(100).await;
                    let made = app.members_shown.borrow().waiting.is_empty();
                    if made && heading("online").is_some() && heading("offline").is_some() == (wanted.0 != 99) && counts() == wanted {
                        break;
                    }
                }
            };
            app.render_members();
            settled((99, 0)).await;
            check(&format!("{:?} at first", counts()), counts() == (99, 0));
            let Some(online) = heading("online") else {
                check("no heading", false);
                std::process::exit(1);
            };
            online.emit_clicked();
            settled((0, 0)).await;
            check(&format!("folded: {:?}, Offline's heading shows", counts()), counts() == (0, 0) && heading("offline").is_some());
            let ranges = || app.with_session(|session| session.member_ranges.get(&channel).cloned()).flatten().unwrap_or_default();
            for _ in 0..600 {
                if ranges() == [[0, 99], [200, 299]] {
                    break;
                }
                wait(100).await;
            }
            let asked = ranges();
            check(&format!("asked for {asked:?}"), asked == [[0, 99], [200, 299]]);
            store.apply("GUILD_MEMBER_LIST_UPDATE", &block(200));
            app.render_members();
            settled((0, 69)).await;
            // 230 is the heading: 231 to 299.
            check(&format!("told of them: {:?}", counts()), counts() == (0, 69));
            if let Some(offline) = heading("offline") {
                offline.emit_clicked();
            }
            settled((0, 0)).await;
            check(&format!("both folded: {:?}", counts()), counts() == (0, 0));
            check("no room is left", crate::widgets::room_left(&app.members_box) == 0.0);
            for (name, wanted) in [("online", (129, 0)), ("offline", (129, 69))] {
                if let Some(heading) = heading(name) {
                    heading.emit_clicked();
                }
                settled(wanted).await;
            }
            check(&format!("unfolded: {:?}", counts()), counts() == (99 + 30, 69));
            eprintln!("member-sections: {}", if faults == 0 { "PASS" } else { "FAIL" });
            std::process::exit(i32::from(faults > 0));
        });
    }

    /// Demo `members-scroll`: a server of 229 online whose list is scrolled
    /// to its end. The blocks asked for on the way come as Discord sends
    /// them; everyone must be there at the end, and the view must not jump.
    pub(crate) fn demo_members_scroll(self: &Rc<Self>, store: &kc_state::Store, guild: u64, channel: u64) {
        const ONLINE: u64 = 229;
        let block = move |from: u64| {
            let member = |n: u64| {
                let id = (50_000_000 + n).to_string();
                serde_json::json!({"member": {"user": {"id": id, "username": format!("person{n:03}")}, "roles": [],
                    "presence": {"user": {"id": id}, "status": "online", "activities": []}}})
            };
            let header = serde_json::json!({"group": {"id": "online", "count": ONLINE}});
            let items: Vec<_> = (from..(from + 100).min(ONLINE + 1)).map(|row| if row == 0 { header.clone() } else { member(row) }).collect();
            serde_json::json!({"guild_id": guild.to_string(), "id": "everyone", "member_count": 930, "online_count": ONLINE,
                "groups": [{"id": "online", "count": ONLINE}], "ops": [{"op": "SYNC", "range": [from, from + 99], "items": items}]})
        };
        store.apply("GUILD_MEMBER_LIST_UPDATE", &block(0));
        let (app, store, channel) = (self.clone(), store.clone(), Snowflake::new(channel));
        glib::spawn_future_local(async move {
            let wait = crate::steady::wait;
            app.render_members();
            wait(1500).await;
            let at = app.members_scroll().expect("the list scrolls").vadjustment();
            let known = |app: &Rc<Self>| app.members_shown.borrow().rows.len();
            let mut faults = 0;
            let mut check = |what: &str, good: bool| {
                faults += u32::from(!good);
                eprintln!("members-scroll: {}{what}", if good { "" } else { "FAULT " });
            };
            // A busy machine makes the rows slowly.
            crate::steady::until(|| known(&app) == 100 && app.members_shown.borrow().waiting.is_empty()).await;
            check(&format!("{} rows at first", known(&app)), known(&app) == 100);
            // A flick past the hundred known goes on over the room for more.
            let scroll = app.members_scroll().expect("the list scrolls");
            let whole = at.upper() - crate::widgets::room_left(&app.members_box);
            let far = whole + 600.0 - at.page_size();
            crate::fling_audit::flick(&scroll, far * 4.0);
            wait(3000).await;
            crate::steady::at_rest(|| at.value()).await;
            check(&format!("a flick went {:.0} of {far:.0}, {whole:.0} known", at.value()), (at.value() - far).abs() < 30.0);
            at.set_value(0.0);
            wait(400).await;
            let mut given = vec![0];
            for turn in 0..1200 {
                if turn >= 12 && known(&app) as u64 == ONLINE + 1 {
                    break;
                }
                at.set_value(at.upper() - at.page_size());
                let stood = at.value();
                wait(300).await;
                let asked = app.with_session(|session| session.member_ranges.get(&channel).cloned()).flatten().unwrap_or_default();
                for [from, _] in asked {
                    if !given.contains(&from) {
                        given.push(from);
                        store.apply("GUILD_MEMBER_LIST_UPDATE", &block(from.into()));
                        // As Discord says of rows no longer subscribed to.
                        store.apply("GUILD_MEMBER_LIST_UPDATE", &serde_json::json!({"guild_id": guild.to_string(), "id": "everyone",
                            "member_count": 930, "online_count": ONLINE, "groups": [{"id": "online", "count": ONLINE}],
                            "ops": [{"op": "INVALIDATE", "range": [100, 199]}]}));
                        app.render_members();
                    }
                }
                wait(300).await;
                check(&format!("{} rows, at {} of {}", known(&app), at.value(), at.upper()), (at.value() - stood).abs() < 1.0);
            }
            check(&format!("{} rows at the end, blocks {given:?}", known(&app)), known(&app) as u64 == ONLINE + 1 && given == [0, 100, 200]);
            eprintln!("members-scroll: {}", if faults == 0 { "PASS" } else { "FAIL" });
            std::process::exit(i32::from(faults > 0));
        });
    }

    /// Makes the rows still missing, a few after each frame.
    fn make_waiting_members(self: &Rc<Self>, list: u64) {
        if self.members_shown.borrow().waiting.is_empty() {
            return;
        }
        let app = Rc::downgrade(self);
        glib::spawn_future_local(async move {
            loop {
                crate::stalls::after_a_frame().await;
                let Some(app) = app.upgrade() else { return };
                let turn = crate::frame_share::turn(ROWS_BUDGET);
                while !turn.is_over() {
                    let row = {
                        let mut own = app.members_shown.borrow_mut();
                        if own.list != list {
                            return;
                        }
                        own.waiting.pop()
                    };
                    let Some(row) = row else {
                        app.leave_room_for_members();
                        // Those asked for were told from the rows there were
                        // then: without a scroll nothing else asks for the
                        // rest of who shows.
                        app.queue_member_ranges();
                        return;
                    };
                    let widget = app.member_row(&row);
                    if app.members_shown.borrow().rows.len() < 60 {
                        crate::motion::arrive(&widget, "kc-arrive-row");
                    }
                    let last = app.members_shown.borrow().rows.last().map(|(_, widget)| widget.clone());
                    match last {
                        // The room for more stays behind it.
                        Some(last) => app.members_box.insert_child_after(&widget, Some(&last)),
                        None => app.members_box.append(&widget),
                    }
                    app.members_shown.borrow_mut().rows.push((row, widget));
                }
                app.leave_room_for_members();
            }
        });
    }

    fn member_row(self: &Rc<Self>, row: &MemberRow) -> gtk::Widget {
        match row {
            MemberRow::Header(text) => {
                let heading = label(&text, &["kc-category"]);
                heading.set_margin_top(12);
                heading.set_margin_start(6);
                heading.set_margin_bottom(2);
                heading.upcast()
            }
            MemberRow::Section { guild, group, text, folded } => self.member_section_heading(text, *guild, group, *folded).upcast(),
            MemberRow::Member {
                id,
                name,
                avatar,
                color,
                status,
                summary,
                bot,
                look,
                around,
                tag,
            } => {
                let (id, bot) = (*id, *bot);
                let button = gtk::Button::new();
                button.add_css_class("flat");
                button.add_css_class("kc-channel");
                button.add_css_class("kc-member");
                if status == "offline" {
                    button.add_css_class("kc-muted");
                }
                let content = gtk::Box::new(gtk::Orientation::Horizontal, 10);
                let picture = self.images.avatar(32, &name, Some(&avatar));
                let worn = self.wear(&picture, Some(&avatar), *around, false);
                crate::nitro::plays_over(&worn, &button);
                let face = avatar_with_status(&worn, &status);
                face.add_css_class("kc-member-face");
                content.append(&face);
                let text = gtk::Box::new(gtk::Orientation::Vertical, 0);
                text.set_valign(gtk::Align::Center);
                text.set_hexpand(true);
                let name_label = gtk::Label::new(None);
                name_label.set_xalign(0.0);
                name_label.set_ellipsize(gtk::pango::EllipsizeMode::End);
                name_label.set_markup(&self.name_markup(name, look, *color, ""));
                match tag.as_ref().and_then(|tag| self.server_tag(tag, false)) {
                    Some(tag) => {
                        let line = gtk::Box::new(gtk::Orientation::Horizontal, 6);
                        line.append(&name_label);
                        line.append(&tag);
                        text.append(&line);
                    }
                    None => text.append(&name_label),
                }
                if let Some(summary) = summary {
                    text.append(&crate::widgets::status_line_widget(
                        &self.images,
                        &summary,
                        &["caption", "dim-label"],
                    ));
                }
                content.append(&text);
                if bot {
                    let tag = gtk::Label::new(Some("APP"));
                    tag.add_css_class("kc-tag");
                    tag.set_valign(gtk::Align::Center);
                    content.append(&tag);
                }
                button.set_child(Some(&content));
                let app = self.clone();
                button.connect_clicked(move |button| app.show_profile(id, button.upcast_ref()));
                self.attach_user_menu(&button, id);
                // Looked up as the pointer rests on it: the words grow old.
                if status == "offline" {
                    let app = Rc::downgrade(self);
                    button.set_has_tooltip(true);
                    button.connect_query_tooltip(move |_, _, _, _, tooltip| {
                        let seen = app.upgrade().and_then(|app| {
                            app.with_session(|session| session.store.read(|state| crate::last_seen::seen(state, id))).flatten()
                        });
                        tooltip.set_text(seen.as_deref());
                        seen.is_some()
                    });
                }
                button.upcast()
            }
        }
    }

    /// Edits the account's own profile. A view switcher offers the user
    /// (global) profile — display name, pronouns, bio and avatar — and a
    /// per-server profile — nickname, bio, pronouns and avatar for a chosen
    /// server the user belongs to.
    pub(crate) fn edit_profile_dialog(self: &Rc<Self>) {
        self.edit_profile_in(None);
    }

    /// [`Self::edit_profile_dialog`], at the profile in `server` when given.
    pub(crate) fn edit_profile_in(self: &Rc<Self>, server: Option<Snowflake>) {
        let Some((_, http, store)) = self.active() else {
            return;
        };
        let (my_id, current_name, current_avatar, current_status) = store.read(|state| {
            let user = state.me.clone();
            (
                user.as_ref().map(|user| user.id),
                user.as_ref()
                    .map(|user| user.display_name().to_owned())
                    .unwrap_or_default(),
                user.as_ref()
                    .map(|user| cdn::user_avatar(user.id, user.avatar.as_deref(), 160)),
                state
                    .custom_status
                    .as_ref()
                    .map(kc_state::CustomStatus::line)
                    .unwrap_or_default(),
            )
        });
        let Some(my_id) = my_id else {
            return;
        };

        // Servers the user is a member of, to choose from on the server tab.
        // The currently selected guild comes first so it is the default.
        let selected_guild = server.or_else(|| self.with_session(|session| session.selected_guild).flatten());
        let mut guilds: Vec<(Snowflake, String, Option<String>)> = store.read(|state| {
            state
                .guilds
                .values()
                .filter_map(|guild| {
                    let member = state.member(guild.id, my_id)?;
                    (!guild.unavailable)
                        .then(|| (guild.id, guild.name.clone(), member.nick.clone()))
                })
                .collect()
        });
        guilds.sort_by_key(|guild| guild.1.to_lowercase());
        if let Some(index) = selected_guild.and_then(|id| guilds.iter().position(|g| g.0 == id)) {
            guilds.swap(0, index);
        }

        let dialog = adw::Dialog::new();
        dialog.set_title("Edit Profile");
        dialog.set_content_width(560);

        // Cancel and Save in the header, the two profiles as its tabs.
        let stack = adw::ViewStack::new();
        stack.set_vhomogeneous(false);
        let switcher = adw::InlineViewSwitcher::new();
        switcher.set_stack(Some(&stack));
        let header = adw::HeaderBar::new();
        header.set_show_start_title_buttons(false);
        header.set_show_end_title_buttons(false);
        // The tabs on a row of their own, so their names fit.
        let tabs = gtk::Box::new(gtk::Orientation::Horizontal, 0);
        tabs.add_css_class("kc-profile-tabs");
        switcher.set_halign(gtk::Align::Center);
        switcher.set_hexpand(true);
        tabs.append(&switcher);
        let cancel = gtk::Button::with_label("Cancel");
        let parent = dialog.clone();
        cancel.connect_clicked(move |_| {
            parent.close();
        });
        header.pack_start(&cancel);
        let save = gtk::Button::with_label("Save");
        save.add_css_class("suggested-action");
        header.pack_end(&save);
        let toolbar = adw::ToolbarView::new();
        toolbar.add_top_bar(&header);
        toolbar.add_top_bar(&tabs);
        let scroll = gtk::ScrolledWindow::new();
        crate::smooth_scroll::attach(&scroll);
        scroll.set_policy(gtk::PolicyType::Never, gtk::PolicyType::Automatic);
        scroll.set_propagate_natural_height(true);
        scroll.set_max_content_height(640);
        scroll.set_child(Some(&stack));
        toolbar.set_content(Some(&scroll));
        let page_box = || {
            let page = gtk::Box::new(gtk::Orientation::Vertical, 18);
            page.add_css_class("kc-profile-editor");
            page.set_margin_top(18);
            page.set_margin_bottom(18);
            page.set_margin_start(18);
            page.set_margin_end(18);
            page
        };

        // -- User (global) profile -------------------------------------
        let user_page = page_box();
        let user_avatar = self.avatar_field(current_avatar.as_deref(), &current_name);
        user_avatar.title.set_label(&current_name);
        user_page.append(&user_avatar.row);

        let about = adw::PreferencesGroup::new();
        let name = adw::EntryRow::new();
        name.set_title("Display Name");
        name.set_text(&current_name);
        name.set_max_length(32);
        let shown_name = user_avatar.title.clone();
        let fallback_name = current_name.clone();
        name.connect_changed(move |row| {
            let text = row.text();
            shown_name.set_label(if text.trim().is_empty() { &fallback_name } else { text.as_str() });
        });
        about.add(&name);
        let pronouns = adw::EntryRow::new();
        pronouns.set_title("Pronouns");
        pronouns.set_max_length(40);
        let shown_pronouns = user_avatar.subtitle.clone();
        pronouns.connect_changed(move |row| {
            let text = row.text();
            shown_pronouns.set_label(&text);
            shown_pronouns.set_visible(!text.trim().is_empty());
        });
        about.add(&pronouns);
        user_page.append(&about);

        let bio_group = adw::PreferencesGroup::new();
        bio_group.set_title("About Me");
        let (bio_view, bio_scroll) = bio_editor();
        bio_scroll.add_css_class("card");
        bio_scroll.add_css_class("kc-bio-card");
        let known = self
            .with_session(|session| session.store.read(|state| state.about_limit))
            .unwrap_or_default();
        let limit = Rc::new(Cell::new(known.0));
        let count = gtk::Label::new(Some(&format!("0/{}", known.0)));
        count.add_css_class("dim-label");
        count.add_css_class("numeric");
        count.add_css_class("caption");
        count.set_valign(gtk::Align::End);
        let counted = count.clone();
        let own_limit = limit.clone();
        bio_view.buffer().connect_changed(move |buffer| {
            let used = buffer.char_count();
            counted.set_label(&format!("{used}/{}", limit.get()));
            if used as usize > limit.get() {
                counted.add_css_class("error");
            } else {
                counted.remove_css_class("error");
            }
        });
        bio_group.set_header_suffix(Some(&count));
        bio_group.add(&bio_scroll);
        user_page.append(&bio_group);

        // Custom status: an emoji (picked from kubecord's emoji picker) and
        // text. It is the account's, not a server's, and is saved with
        // either tab.
        let status_group = adw::PreferencesGroup::new();
        status_group.set_title("Custom Status");
        let status_emoji: Rc<std::cell::RefCell<Option<StatusEmoji>>> =
            Rc::new(std::cell::RefCell::new(current_status.emoji.clone()));
        let emoji_button = gtk::MenuButton::new();
        emoji_button.set_tooltip_text(Some("Choose an Emoji"));
        emoji_button.add_css_class("flat");
        emoji_button.set_valign(gtk::Align::Center);
        let show_emoji = {
            let button = emoji_button.clone();
            let images = self.images.clone();
            move |emoji: Option<&StatusEmoji>| match emoji {
                Some(emoji) => {
                    button.set_child(Some(&crate::widgets::status_emoji_widget(&images, emoji, 20)));
                }
                None => button.set_icon_name("face-smile-symbolic"),
            }
        };
        show_emoji(current_status.emoji.as_ref());
        // kubecord's own emoji picker (as in the message box), built when
        // first opened.
        let chooser = gtk::Popover::new();
        let chooser_box = gtk::Box::new(gtk::Orientation::Vertical, 6);
        chooser_box.set_margin_top(8);
        chooser_box.set_margin_bottom(8);
        chooser_box.set_margin_start(8);
        chooser_box.set_margin_end(8);
        // Text alone, no emoji.
        let no_emoji = gtk::Button::with_label("No Emoji");
        no_emoji.add_css_class("flat");
        let unpicked = status_emoji.clone();
        let show = show_emoji.clone();
        let popover = chooser.downgrade();
        no_emoji.connect_clicked(move |_| {
            *unpicked.borrow_mut() = None;
            show(None);
            if let Some(popover) = popover.upgrade() {
                popover.popdown();
            }
        });
        chooser_box.append(&no_emoji);
        let picker_page = gtk::Box::new(gtk::Orientation::Vertical, 6);
        chooser_box.append(&picker_page);
        chooser.set_child(Some(&chooser_box));
        emoji_button.set_popover(Some(&chooser));
        let built = std::cell::Cell::new(false);
        let app = self.clone();
        let picked = status_emoji.clone();
        let show = show_emoji.clone();
        chooser.connect_show(move |chooser| {
            if built.replace(true) {
                return;
            }
            let picked = picked.clone();
            let show = show.clone();
            let popover = chooser.downgrade();
            app.fill_standard_emoji(
                &picker_page,
                Rc::new(move |text: &str| {
                    let emoji = StatusEmoji::Unicode(text.to_owned());
                    show(Some(&emoji));
                    *picked.borrow_mut() = Some(emoji);
                    if let Some(popover) = popover.upgrade() {
                        popover.popdown();
                    }
                }),
                None,
            );
        });
        let status_text = adw::EntryRow::new();
        status_text.set_title("What's happening?");
        status_text.set_max_length(128);
        status_text.set_text(&current_status.text);
        status_text.add_prefix(&emoji_button);
        let clear_status = gtk::Button::from_icon_name("edit-clear-symbolic");
        clear_status.add_css_class("flat");
        clear_status.set_valign(gtk::Align::Center);
        clear_status.set_tooltip_text(Some("Clear Custom Status"));
        let cleared = status_emoji.clone();
        let text_field = status_text.clone();
        clear_status.connect_clicked(move |_| {
            *cleared.borrow_mut() = None;
            show_emoji(None);
            text_field.set_text("");
        });
        status_text.add_suffix(&clear_status);
        status_group.add(&status_text);
        user_page.append(&status_group);
        let user_tab = stack.add_titled(&user_page, Some("user"), "User Profile");
        user_tab.set_icon_name(Some("avatar-default-symbolic"));

        // -- Server profile --------------------------------------------
        let server_page = page_box();
        let server_avatar = self.avatar_field(None, &current_name);
        // Prefilled per-server fields, by guild index in `guilds`.
        let server_bio = adw::EntryRow::new();
        let server_pronouns = adw::EntryRow::new();
        let server_nick = adw::EntryRow::new();
        // The index into `guilds` the picker is on (0 when there is one).
        let chosen = Rc::new(std::cell::Cell::new(0usize));
        // The chosen server's bio and pronouns as shown when it was picked.
        let server_initial: Rc<std::cell::RefCell<(String, String)>> = Rc::default();
        if guilds.is_empty() {
            let hint = adw::StatusPage::new();
            hint.set_icon_name(Some("system-users-symbolic"));
            hint.set_title("No Servers Yet");
            hint.set_description(Some("Join a server to give yourself a profile just for it."));
            server_page.append(&hint);
        } else {
            let which = adw::PreferencesGroup::new();
            let picker = adw::ComboRow::new();
            picker.set_title("Server");
            picker.set_model(Some(&gtk::StringList::new(
                &guilds
                    .iter()
                    .map(|guild| guild.1.as_str())
                    .collect::<Vec<_>>(),
            )));
            which.add(&picker);
            server_page.append(&which);

            server_avatar.title.set_label(&current_name);
            server_page.append(&server_avatar.row);

            let fields = adw::PreferencesGroup::new();
            fields.set_description(Some("Shown in this server instead of your user profile."));
            server_nick.set_title("Nickname");
            server_nick.set_max_length(32);
            let shown_nick = server_avatar.title.clone();
            let fallback_name = current_name.clone();
            server_nick.connect_changed(move |row| {
                let text = row.text();
                shown_nick.set_label(if text.trim().is_empty() { &fallback_name } else { text.as_str() });
            });
            fields.add(&server_nick);
            server_pronouns.set_title("Pronouns");
            server_pronouns.set_max_length(40);
            let shown_server_pronouns = server_avatar.subtitle.clone();
            server_pronouns.connect_changed(move |row| {
                let text = row.text();
                shown_server_pronouns.set_label(&text);
                shown_server_pronouns.set_visible(!text.trim().is_empty());
            });
            fields.add(&server_pronouns);
            server_bio.set_title("About Me");
            server_bio.set_max_length(known.0 as i32);
            fields.add(&server_bio);
            server_page.append(&fields);

            // Keep the chosen index, the shown nickname and the server's
            // bio/pronouns in step with the picker. The web client's profile
            // settings fetch no profile (capture `08-profile-settings`), so
            // the bio and pronouns come from a profile already fetched
            // lately, else start empty; only what is then changed is sent.
            let guilds_meta = guilds.clone();
            let nick_ref = server_nick.clone();
            let bio_ref = server_bio.clone();
            let pronouns_ref = server_pronouns.clone();
            let chosen_ref = chosen.clone();
            let initial_ref = server_initial.clone();
            let http_kept = http.clone();
            let update = move |index: usize| {
                chosen_ref.set(index);
                if let Some((guild, _, nick)) = guilds_meta.get(index) {
                    nick_ref.set_text(nick.as_deref().unwrap_or(""));
                    let kept = http_kept.cached_profile(my_id, Some(*guild));
                    let field = |name: &str| {
                        kept.as_ref()
                            .and_then(|profile| profile.pointer(&format!("/guild_member_profile/{name}")))
                            .and_then(|value| value.as_str())
                            .unwrap_or("")
                            .to_owned()
                    };
                    let (bio, pronouns) = (field("bio"), field("pronouns"));
                    // One that is longer already is not to be cut.
                    bio_ref.set_max_length(known.with(&bio) as i32);
                    bio_ref.set_text(&bio);
                    pronouns_ref.set_text(&pronouns);
                    *initial_ref.borrow_mut() = (bio, pronouns);
                }
            };
            update(picker.selected() as usize);
            picker.connect_selected_notify(move |picker| update(picker.selected() as usize));
        }
        let server_tab = stack.add_titled(&server_page, Some("server"), "Server Profile");
        server_tab.set_icon_name(Some("system-users-symbolic"));
        if server.is_some() {
            stack.set_visible_child_name("server");
        }

        dialog.set_child(Some(&toolbar));
        dialog.present(Some(&self.window));

        // Prefill the user profile. The web client's profile settings fetch
        // no profile, only `GET /users/@me` (capture `08-profile-settings`),
        // which has the bio; the pronouns come from a profile fetched lately,
        // if any. What was shown is kept, so only changes are sent.
        let user_initial: Rc<std::cell::RefCell<(String, String)>> = Rc::default();
        let kept_pronouns = http
            .cached_profile(my_id, None)
            .and_then(|profile| {
                profile
                    .pointer("/user_profile/pronouns")
                    .and_then(|value| value.as_str())
                    .map(str::to_owned)
            })
            .unwrap_or_default();
        pronouns.set_text(&kept_pronouns);
        user_initial.borrow_mut().0 = kept_pronouns;
        let bio_ref = glib::SendWeakRef::from(bio_view.downgrade());
        let http_prefill = http.clone();
        let initial_bio = user_initial.clone();
        spawn_local(
            self,
            async move { http_prefill.get_raw("/users/@me").await },
            move |_, result| {
                let Ok(me) = result else {
                    return;
                };
                let bio = me["bio"].as_str().unwrap_or("").to_owned();
                if let Some(view) = bio_ref.upgrade() {
                    own_limit.set(known.with(&bio));
                    view.buffer().set_text(&bio);
                }
                initial_bio.borrow_mut().1 = bio;
            },
        );

        let app = self.clone();
        let guilds_meta = guilds;
        let user_avatar_state = user_avatar.pending.clone();
        let server_avatar_state = server_avatar.pending.clone();
        save.connect_clicked(move |_| {
            // The custom status is the account's: saved with either tab, and
            // only when it changed.
            let wanted = kc_state::StatusLine {
                emoji: status_emoji.borrow().clone(),
                text: status_text.text().trim().to_owned(),
            };
            if wanted != current_status {
                app.set_custom_status(wanted.text, wanted.emoji);
            }
            let on_server = stack.visible_child_name().as_deref() == Some("server");
            if on_server {
                let index = chosen.get();
                let Some((guild, _, old_nick)) = guilds_meta.get(index).cloned() else {
                    dialog.close();
                    return;
                };
                let (old_bio, old_pronouns) = server_initial.borrow().clone();
                app.save_server_profile(
                    &dialog,
                    ServerProfileInput {
                        guild,
                        old_nick: old_nick.unwrap_or_default(),
                        nick: server_nick.text().trim().to_string(),
                        old_bio,
                        bio: server_bio.text().trim().to_string(),
                        old_pronouns,
                        pronouns: server_pronouns.text().trim().to_string(),
                        avatar: server_avatar_state.borrow().clone(),
                    },
                );
            } else {
                let (old_pronouns, old_bio) = user_initial.borrow().clone();
                app.save_user_profile(
                    &dialog,
                    &current_name,
                    &name,
                    (&old_pronouns, &pronouns),
                    (&old_bio, &bio_view),
                    user_avatar_state.borrow().clone(),
                );
            }
        });
    }

    /// Saves the user (global) profile: display name, pronouns, bio, avatar.
    /// Only what changed is sent, as the web client does (capture
    /// `08-profile-settings`: `{"pronouns"}` or `{"bio"}` alone); an emptied
    /// display name clears it (`{"global_name": ""}`).
    fn save_user_profile(
        self: &Rc<Self>,
        dialog: &adw::Dialog,
        current_name: &str,
        name: &adw::EntryRow,
        (old_pronouns, pronouns): (&str, &adw::EntryRow),
        (old_bio, bio_view): (&str, &gtk::TextView),
        avatar: kc_http::AvatarEdit,
    ) {
        let new_name = name.text().trim().to_string();
        let new_pronouns = pronouns.text().trim().to_string();
        let buffer = bio_view.buffer();
        let new_bio = buffer
            .text(&buffer.start_iter(), &buffer.end_iter(), false)
            .trim()
            .to_string();
        dialog.close();
        let Some((_, http, _)) = self.active() else {
            return;
        };
        let rename = (new_name != current_name).then_some(new_name.clone());
        let bio = (new_bio != old_bio.trim()).then_some(new_bio);
        let pronouns = (new_pronouns != old_pronouns.trim()).then_some(new_pronouns);
        self.spawn(
            async move {
                if let Some(name) = rename {
                    http.set_global_name(&name).await?;
                }
                http.set_profile(bio.as_deref(), pronouns.as_deref()).await?;
                match avatar {
                    kc_http::AvatarEdit::Keep => Ok(()),
                    kc_http::AvatarEdit::Remove => http.set_avatar(None).await,
                    kc_http::AvatarEdit::Set(bytes) => http.set_avatar(Some(&bytes)).await,
                }
            },
            |app, result| match result {
                Ok(()) => app.set_status("Profile updated"),
                Err(error) => app.set_status(&format!("Could not update profile: {error}")),
            },
        );
    }

    /// Saves the per-server profile for the chosen guild: nickname (member
    /// route), plus bio, pronouns and avatar (`/guilds/{id}/profile/@me`).
    fn save_server_profile(self: &Rc<Self>, dialog: &adw::Dialog, input: ServerProfileInput) {
        dialog.close();
        let Some((_, http, store)) = self.active() else {
            return;
        };
        let Some(my_id) = store.read(|state| state.my_id()) else {
            return;
        };
        let guild = input.guild;
        let nick_changed = input.nick != input.old_nick;
        let new_nick = input.nick;
        // Only the fields that changed, as the web client sends them.
        let edit = kc_http::ServerProfileEdit {
            bio: (input.bio != input.old_bio.trim()).then_some(input.bio),
            pronouns: (input.pronouns != input.old_pronouns.trim()).then_some(input.pronouns),
            avatar: input.avatar,
            nick: None,
        };
        self.spawn(
            async move {
                if nick_changed {
                    // The member route (`@me`) always lets the user set
                    // their own nickname.
                    http.set_nickname(guild, my_id, true, &new_nick).await?;
                }
                if !edit.is_empty() {
                    http.set_server_profile(guild, &edit).await?;
                }
                Ok(())
            },
            |app, result: kc_http::Result<()>| match result {
                Ok(()) => app.set_status("Server profile updated"),
                Err(error) => app.set_status(&format!("Could not update server profile: {error}")),
            },
        );
    }

    /// The profile's face: the avatar (click it, or Change Avatar, to pick
    /// a new one) beside the name and pronouns as they will show, updated
    /// as they are typed. The pending edit is read back from
    /// `AvatarField::pending` when the dialog is saved.
    fn avatar_field(self: &Rc<Self>, url: Option<&str>, name: &str) -> AvatarField {
        let pending = Rc::new(std::cell::RefCell::new(kc_http::AvatarEdit::Keep));
        let preview = self.images.avatar(88, name, url);
        let face = gtk::Button::new();
        face.add_css_class("flat");
        face.add_css_class("kc-profile-face");
        face.set_tooltip_text(Some("Change Avatar"));
        let layers = gtk::Overlay::new();
        layers.set_child(Some(&preview));
        let pencil = gtk::Image::from_icon_name("document-edit-symbolic");
        pencil.add_css_class("kc-profile-face-edit");
        pencil.set_halign(gtk::Align::End);
        pencil.set_valign(gtk::Align::End);
        layers.add_overlay(&pencil);
        face.set_child(Some(&layers));

        let title = gtk::Label::new(None);
        title.add_css_class("title-2");
        title.set_xalign(0.0);
        title.set_ellipsize(gtk::pango::EllipsizeMode::End);
        let subtitle = gtk::Label::new(None);
        subtitle.add_css_class("dim-label");
        subtitle.set_xalign(0.0);
        subtitle.set_visible(false);
        let change = gtk::Button::with_label("Change Avatar");
        change.add_css_class("pill");
        change.add_css_class("kc-small-pill");
        let remove = gtk::Button::with_label("Remove");
        remove.add_css_class("flat");
        remove.add_css_class("kc-danger");
        let actions = gtk::Box::new(gtk::Orientation::Horizontal, 6);
        actions.set_margin_top(8);
        actions.append(&change);
        actions.append(&remove);
        let side = gtk::Box::new(gtk::Orientation::Vertical, 2);
        side.set_valign(gtk::Align::Center);
        side.set_hexpand(true);
        side.append(&title);
        side.append(&subtitle);
        side.append(&actions);

        let row = gtk::Box::new(gtk::Orientation::Horizontal, 18);
        row.add_css_class("kc-profile-identity");
        row.append(&face);
        row.append(&side);

        let app = self.clone();
        let pending_pick = pending.clone();
        let preview_pick = preview.clone();
        let name_owned = name.to_owned();
        let pick = Rc::new(move || app.choose_avatar(&pending_pick, &preview_pick, &name_owned));
        let on_face = pick.clone();
        face.connect_clicked(move |_| on_face());
        change.connect_clicked(move |_| pick());
        let pending_remove = pending.clone();
        let preview_remove = preview.clone();
        let name_remove = name.to_owned();
        remove.connect_clicked(move |_| {
            *pending_remove.borrow_mut() = kc_http::AvatarEdit::Remove;
            // Show the initials again to signal the removal.
            preview_remove.set_custom_image(gtk::gdk::Paintable::NONE);
            preview_remove.set_text(Some(&name_remove));
        });
        AvatarField {
            row,
            pending,
            title,
            subtitle,
        }
    }

    /// Picks an image file, keeps it as the pending avatar and previews it.
    fn choose_avatar(
        self: &Rc<Self>,
        pending: &Rc<std::cell::RefCell<kc_http::AvatarEdit>>,
        preview: &adw::Avatar,
        name: &str,
    ) {
        let dialog = gtk::FileDialog::new();
        dialog.set_title("Profile Picture");
        let filter = gtk::FileFilter::new();
        filter.set_name(Some("Images"));
        for mime in ["image/png", "image/jpeg", "image/gif", "image/webp"] {
            filter.add_mime_type(mime);
        }
        let filters = gtk::gio::ListStore::new::<gtk::FileFilter>();
        filters.append(&filter);
        dialog.set_filters(Some(&filters));
        let app = self.clone();
        let pending = pending.clone();
        let preview = preview.clone();
        let name = name.to_owned();
        crate::file_picker::open(&dialog, Some(&self.window),
            move |result| {
                let Some(path) = result.ok().and_then(|file| file.path()) else {
                    return;
                };
                spawn_local(
                    &app,
                    async move {
                        let bytes = tokio::fs::read(&path)
                            .await
                            .map_err(|error| error.to_string())?;
                        // Discord caps avatars around 10 MB; refuse larger.
                        if bytes.len() > 10 * 1024 * 1024 {
                            return Err("the image is larger than 10 MB".to_owned());
                        }
                        Ok(bytes)
                    },
                    move |app, result| match result {
                        Ok(bytes) => {
                            if let Some(texture) = texture_from_bytes(&bytes) {
                                preview.set_custom_image(Some(&texture));
                            } else {
                                preview.set_custom_image(gtk::gdk::Paintable::NONE);
                                preview.set_text(Some(&name));
                            }
                            *pending.borrow_mut() = kc_http::AvatarEdit::Set(bytes);
                        }
                        Err(error) => app.set_status(&format!("Could not read the image: {error}")),
                    },
                );
            },
        );
    }
}

/// An avatar preview row and the edit it will apply on save.
struct AvatarField {
    row: gtk::Box,
    pending: Rc<std::cell::RefCell<kc_http::AvatarEdit>>,
    /// The name and pronouns shown beside the avatar.
    title: gtk::Label,
    subtitle: gtk::Label,
}

/// The chosen server profile's values, read from the fields on save.
struct ServerProfileInput {
    guild: Snowflake,
    old_nick: String,
    nick: String,
    old_bio: String,
    bio: String,
    old_pronouns: String,
    pronouns: String,
    avatar: kc_http::AvatarEdit,
}

/// A multi-line About Me editor: the view and its scroller.
fn bio_editor() -> (gtk::TextView, gtk::ScrolledWindow) {
    let view = gtk::TextView::new();
    view.set_wrap_mode(gtk::WrapMode::WordChar);
    view.set_size_request(-1, 90);
    view.add_css_class("kc-bio-edit");
    let scroll = gtk::ScrolledWindow::new();
    scroll.set_policy(gtk::PolicyType::Never, gtk::PolicyType::Automatic);
    scroll.set_child(Some(&view));
    (view, scroll)
}

/// A paintable from image bytes for the avatar preview, if GDK can read it.
fn texture_from_bytes(bytes: &[u8]) -> Option<gtk::gdk::Texture> {
    gtk::gdk::Texture::from_bytes(&glib::Bytes::from(bytes)).ok()
}

/// Formats a Unix-millisecond instant like `Nov 11, 2026`.
pub(crate) fn friendly_date_ms(millis: u64) -> String {
    glib::DateTime::from_unix_utc((millis / 1000) as i64)
        .and_then(|date| date.format("%b %-d, %Y"))
        .map(|date| date.to_string())
        .unwrap_or_default()
}

/// A custom status as the gateway's presence update takes it.
fn presence_custom(custom: &kc_state::CustomStatus) -> (&str, Option<&str>, Option<Snowflake>) {
    (
        custom.text.as_deref().unwrap_or(""),
        custom.emoji_name.as_deref(),
        custom.emoji_id,
    )
}
