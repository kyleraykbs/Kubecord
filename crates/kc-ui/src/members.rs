//! The member list, the channel header, the user bar and profile popovers.

use std::rc::Rc;

use gtk::prelude::*;
use libadwaita as adw;
use libadwaita::prelude::*;

use kc_core::Snowflake;
use kc_http::cdn;
use kc_state::{ChannelType, MemberListItem, StatusEmoji};

use crate::session;
use crate::shell::AppState;
use crate::video_setup::spawn_local;
use crate::widgets::{avatar_with_status, clear_box, hex_color, label, status_dot, status_label};

/// Rows drawn before the list is cut off; the server sends 200 at a time.
const MAX_MEMBER_ROWS: usize = 400;

enum MemberRow {
    Header(String),
    Member {
        id: Snowflake,
        name: String,
        avatar: String,
        color: Option<u32>,
        status: String,
        summary: Option<kc_state::StatusLine>,
        bot: bool,
    },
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
                Some((
                    channel.kind,
                    title,
                    channel.topic.clone().unwrap_or_default(),
                    guild,
                ))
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
                let voice_channel = kind.is_voice() && !kind.is_text();
                self.side_chat_toggle.set_visible(voice_channel);
                let text_channel = kind.is_text() || (voice_channel && self.side_chat.get());
                self.search_entry.set_visible(text_channel);
                self.search_button.set_visible(text_channel);
                self.pins_button.set_visible(text_channel);
                self.share_button.set_visible(text_channel);
                // A call button for DMs and group DMs; reflects whether a
                // call in this channel is already up.
                let is_dm = matches!(kind, ChannelType::Dm | ChannelType::GroupDm);
                self.dm_call_button.set_visible(is_dm);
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
                self.pins_button.set_visible(false);
                self.share_button.set_visible(false);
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
            if widget != *self.user_avatar.upcast_ref::<gtk::Widget>() {
                self.user_avatar_slot.remove_overlay(&widget);
            }
        }

        match user {
            Some(user) => {
                let name = user.display_name().to_owned();
                self.user_avatar.set_text(Some(&name));
                self.images.set_avatar(
                    &self.user_avatar,
                    &cdn::user_avatar(user.id, user.avatar.as_deref(), 64),
                );
                self.user_name_label.set_label(&name);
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
            self.user_avatar_slot.add_overlay(&status_dot(shown));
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
        let started = std::time::Instant::now();
        self.render_members_inner();
        let elapsed = started.elapsed();
        if elapsed >= std::time::Duration::from_millis(16) && crate::logging::diagnostics() {
            tracing::warn!(
                millis = elapsed.as_millis() as u64,
                "rebuilding the member list blocked the main thread"
            );
        }
    }

    fn render_members_inner(self: &Rc<Self>) {
        clear_box(&self.members_box);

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
                        status: state.status_of(id).to_owned(),
                        summary: state.presence(id).and_then(|presence| presence.status_line()),
                        bot: user.bot == Some(true),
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
                    return Some((rows, None));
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
                    return Some((rows, None));
                };
                let rows = list
                    .rows()
                    .take(MAX_MEMBER_ROWS)
                    .filter_map(|item| match item {
                        MemberListItem::Group { id, count } => {
                            let count = list.group_counts.get(id).copied().unwrap_or(*count);
                            let name = match id.as_str() {
                                "online" => "Online".to_owned(),
                                "offline" => "Offline".to_owned(),
                                role => role
                                    .parse()
                                    .ok()
                                    .and_then(|role| state.role(guild_id, role))
                                    .map_or_else(|| "Members".to_owned(), |role| role.name.clone()),
                            };
                            Some(MemberRow::Header(format!(
                                "{} — {count}",
                                name.to_uppercase()
                            )))
                        }
                        MemberListItem::Member { user_id } => member(*user_id, Some(guild_id)),
                    })
                    .collect();
                Some((rows, Some((list.member_count, list.online_count))))
            })
        });

        let Some((rows, counts)) = data.flatten() else {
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
            return;
        }

        match counts {
            Some((members, online)) => {
                self.members_count_label
                    .set_label(&format!("{members} members · {online} online"));
                self.members_count_label.set_visible(true);
            }
            None => self.members_count_label.set_visible(false),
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

        for row in rows {
            match row {
                MemberRow::Header(text) => {
                    let heading = label(&text, &["kc-category"]);
                    heading.set_margin_top(12);
                    heading.set_margin_start(6);
                    heading.set_margin_bottom(2);
                    self.members_box.append(&heading);
                }
                MemberRow::Member {
                    id,
                    name,
                    avatar,
                    color,
                    status,
                    summary,
                    bot,
                } => {
                    let button = gtk::Button::new();
                    button.add_css_class("flat");
                    button.add_css_class("kc-channel");
                    if status == "offline" {
                        button.add_css_class("kc-muted");
                    }
                    let content = gtk::Box::new(gtk::Orientation::Horizontal, 10);
                    let picture = self.images.avatar(32, &name, Some(&avatar));
                    content.append(&avatar_with_status(&picture, &status));
                    let text = gtk::Box::new(gtk::Orientation::Vertical, 0);
                    text.set_valign(gtk::Align::Center);
                    text.set_hexpand(true);
                    let name_label = gtk::Label::new(None);
                    name_label.set_xalign(0.0);
                    name_label.set_ellipsize(gtk::pango::EllipsizeMode::End);
                    let escaped = glib::markup_escape_text(&name);
                    match color {
                        Some(color) => name_label.set_markup(&format!(
                            "<span foreground=\"{}\">{escaped}</span>",
                            hex_color(color)
                        )),
                        None => name_label.set_markup(&escaped),
                    }
                    text.append(&name_label);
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
                    self.members_box.append(&button);
                }
            }
        }
    }

    /// Edits the account's own profile. A view switcher offers the user
    /// (global) profile — display name, pronouns, bio and avatar — and a
    /// per-server profile — nickname, bio, pronouns and avatar for a chosen
    /// server the user belongs to.
    pub(crate) fn edit_profile_dialog(self: &Rc<Self>) {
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
        let selected_guild = self
            .with_session(|session| session.selected_guild)
            .flatten();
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
        dialog.set_content_width(420);

        let outer = gtk::Box::new(gtk::Orientation::Vertical, 8);
        outer.set_margin_top(12);
        outer.set_margin_bottom(12);
        outer.set_margin_start(12);
        outer.set_margin_end(12);

        let stack = adw::ViewStack::new();
        let switcher = adw::InlineViewSwitcher::new();
        switcher.set_stack(Some(&stack));
        switcher.set_halign(gtk::Align::Center);
        outer.append(&switcher);
        outer.append(&stack);

        // -- User (global) profile -------------------------------------
        let user_page = gtk::Box::new(gtk::Orientation::Vertical, 6);
        let user_avatar = self.avatar_field(current_avatar.as_deref(), &current_name);
        user_page.append(&user_avatar.row);

        user_page.append(&label("DISPLAY NAME", &["kc-category"]));
        let name = gtk::Entry::new();
        name.set_text(&current_name);
        user_page.append(&name);

        user_page.append(&label("PRONOUNS", &["kc-category"]));
        let pronouns = gtk::Entry::new();
        pronouns.set_placeholder_text(Some("e.g. they/them"));
        user_page.append(&pronouns);

        user_page.append(&label("ABOUT ME", &["kc-category"]));
        let (bio_view, bio_scroll) = bio_editor();
        user_page.append(&bio_scroll);

        // Custom status: an emoji (picked from GTK's emoji chooser) and text.
        // It is the account's, not a server's, and is saved with either tab.
        user_page.append(&label("CUSTOM STATUS", &["kc-category"]));
        let status_row = gtk::Box::new(gtk::Orientation::Horizontal, 6);
        let status_emoji: Rc<std::cell::RefCell<Option<StatusEmoji>>> =
            Rc::new(std::cell::RefCell::new(current_status.emoji.clone()));
        let emoji_button = gtk::MenuButton::new();
        emoji_button.set_tooltip_text(Some("Choose an Emoji"));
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
            );
        });
        status_row.append(&emoji_button);
        let status_text = gtk::Entry::new();
        status_text.set_placeholder_text(Some("What's happening?"));
        status_text.set_text(&current_status.text);
        status_text.set_hexpand(true);
        status_row.append(&status_text);
        let clear_status = gtk::Button::from_icon_name("edit-clear-symbolic");
        clear_status.set_tooltip_text(Some("Clear Custom Status"));
        let cleared = status_emoji.clone();
        let text_field = status_text.clone();
        clear_status.connect_clicked(move |_| {
            *cleared.borrow_mut() = None;
            show_emoji(None);
            text_field.set_text("");
        });
        status_row.append(&clear_status);
        user_page.append(&status_row);
        stack.add_titled(&user_page, Some("user"), "User Profile");

        // -- Server profile --------------------------------------------
        let server_page = gtk::Box::new(gtk::Orientation::Vertical, 6);
        let server_avatar = self.avatar_field(None, &current_name);
        // Prefilled per-server fields, by guild index in `guilds`.
        let server_bio = gtk::Entry::new();
        let server_pronouns = gtk::Entry::new();
        let server_nick = gtk::Entry::new();
        // The index into `guilds` the picker is on (0 when there is one).
        let chosen = Rc::new(std::cell::Cell::new(0usize));
        // The chosen server's bio and pronouns as shown when it was picked.
        let server_initial: Rc<std::cell::RefCell<(String, String)>> = Rc::default();
        if guilds.is_empty() {
            let hint = label("Join a server to edit a server profile.", &["dim-label"]);
            hint.set_margin_top(12);
            server_page.append(&hint);
        } else {
            server_page.append(&label("SERVER", &["kc-category"]));
            let picker = gtk::DropDown::from_strings(
                &guilds
                    .iter()
                    .map(|guild| guild.1.as_str())
                    .collect::<Vec<_>>(),
            );
            server_page.append(&picker);

            server_page.append(&server_avatar.row);

            server_page.append(&label("NICKNAME", &["kc-category"]));
            server_nick.set_placeholder_text(Some(&current_name));
            server_page.append(&server_nick);

            server_page.append(&label("PRONOUNS", &["kc-category"]));
            server_pronouns.set_placeholder_text(Some("e.g. they/them"));
            server_page.append(&server_pronouns);

            server_page.append(&label("ABOUT ME", &["kc-category"]));
            server_bio.set_placeholder_text(Some("A bio just for this server"));
            server_page.append(&server_bio);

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
                    bio_ref.set_text(&bio);
                    pronouns_ref.set_text(&pronouns);
                    *initial_ref.borrow_mut() = (bio, pronouns);
                }
            };
            update(picker.selected() as usize);
            picker.connect_selected_notify(move |picker| update(picker.selected() as usize));
        }
        stack.add_titled(&server_page, Some("server"), "Server Profile");

        // -- Shared buttons --------------------------------------------
        let buttons = gtk::Box::new(gtk::Orientation::Horizontal, 6);
        buttons.set_halign(gtk::Align::End);
        buttons.set_margin_top(8);
        let cancel = gtk::Button::with_label("Cancel");
        let parent = dialog.clone();
        cancel.connect_clicked(move |_| {
            parent.close();
        });
        let save = gtk::Button::with_label("Save");
        save.add_css_class("suggested-action");
        buttons.append(&cancel);
        buttons.append(&save);
        outer.append(&buttons);

        dialog.set_child(Some(&outer));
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
        name: &gtk::Entry,
        (old_pronouns, pronouns): (&str, &gtk::Entry),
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

    /// An avatar preview with Change and Remove buttons. The pending edit is
    /// read back from `AvatarField::pending` when the dialog is saved.
    fn avatar_field(self: &Rc<Self>, url: Option<&str>, name: &str) -> AvatarField {
        let pending = Rc::new(std::cell::RefCell::new(kc_http::AvatarEdit::Keep));
        let preview = self.images.avatar(64, name, url);
        let row = gtk::Box::new(gtk::Orientation::Horizontal, 12);
        row.set_margin_bottom(4);
        row.append(&preview);
        let actions = gtk::Box::new(gtk::Orientation::Vertical, 6);
        actions.set_valign(gtk::Align::Center);
        let change = gtk::Button::with_label("Change");
        let remove = gtk::Button::with_label("Remove");
        remove.add_css_class("kc-danger");
        actions.append(&change);
        actions.append(&remove);
        row.append(&actions);

        let app = self.clone();
        let pending_pick = pending.clone();
        let preview_pick = preview.clone();
        let name_owned = name.to_owned();
        change.connect_clicked(move |_| {
            app.choose_avatar(&pending_pick, &preview_pick, &name_owned);
        });
        let pending_remove = pending.clone();
        let preview_remove = preview.clone();
        let name_remove = name.to_owned();
        remove.connect_clicked(move |_| {
            *pending_remove.borrow_mut() = kc_http::AvatarEdit::Remove;
            // Show the initials again to signal the removal.
            preview_remove.set_custom_image(gtk::gdk::Paintable::NONE);
            preview_remove.set_text(Some(&name_remove));
        });
        AvatarField { row, pending }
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
        dialog.open(
            Some(&self.window),
            gtk::gio::Cancellable::NONE,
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
        .and_then(|date| date.format("%b %e, %Y"))
        .map(|date| date.trim().replace("  ", " "))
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
