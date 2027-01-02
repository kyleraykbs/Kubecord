//! The channel sidebar: a guild's channel tree or the direct-message list,
//! plus navigation between guilds, channels and the home view.

use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::rc::Rc;
use std::time::Duration;

use gtk::glib;
use gtk::prelude::*;

use kc_core::Snowflake;
use kc_http::cdn;
use kc_state::{Channel, ChannelType};

use crate::name_extras::NameLook;
use crate::session::{AccountId, Command};
use crate::shell::AppState;
use crate::voice::is_voice_only;
use crate::widgets::{avatar_with_status, badge, first_icon, label};
use crate::channel_drag::VOICE_DRAG;

/// The least time between two acks of one channel sent to Discord while it
/// stays open and messages keep arriving. Opening a channel marks it read
/// at once, here and on Discord; the web client waits about 3 s
/// (2.8-3.3 s, Chrome captures 2026-11-23), which left channels and DMs
/// showing unread after they had been read.
const ACK_DELAY: Duration = Duration::from_secs(3);

/// The last ack of a channel sent to Discord, and the one waiting out
/// [`ACK_DELAY`] after it.
struct AckSlot {
    sent_at: std::time::Instant,
    sent: Snowflake,
    waiting: Option<glib::SourceId>,
}

thread_local! {
    /// Per account and channel.
    static ACKS: RefCell<HashMap<(AccountId, Snowflake), AckSlot>> =
        RefCell::new(HashMap::new());
}

/// One sidebar row of a guild channel.
struct ChannelRow {
    channel: Channel,
    unread: bool,
    mentions: u32,
    muted: bool,
    voice: Vec<VoiceUser>,
    /// When the call in this voice channel began, while anyone is in it.
    call: Option<kc_state::CallStart>,
    /// One the account may not view, listed by Show Hidden Channels.
    hidden: bool,
}

#[derive(Hash)]
struct VoiceUser {
    id: Snowflake,
    name: String,
    avatar: String,
    muted: bool,
    deafened: bool,
    server_muted: bool,
    server_deafened: bool,
    streaming: bool,
    video: bool,
    /// In an Activity running in this channel.
    activity: bool,
}

/// Feeds the display-relevant fields of a channel row into `hasher`, so a
/// redraw that would look the same is skipped. Deliberately excludes
/// `Channel::last_message_id` and other fields that change on every message
/// but do not change the row's appearance. Being the one open and the people
/// in it (who have rows of their own) are left to the caller.
fn hash_channel_row(row: &ChannelRow, hasher: &mut impl std::hash::Hasher) {
    use std::hash::Hash;
    row.channel.id.hash(hasher);
    row.channel.name.hash(hasher);
    row.channel.kind.hash(hasher);
    row.channel.nsfw.hash(hasher);
    // Not shown, but where a drag starts from.
    row.channel.parent_id.hash(hasher);
    row.channel.position.hash(hasher);
    row.unread.hash(hasher);
    row.call.map(|call| (call.at, call.exact)).hash(hasher);
    row.mentions.hash(hasher);
    row.muted.hash(hasher);
    row.hidden.hash(hasher);
}

fn set_class(widget: &impl IsA<gtk::Widget>, class: &str, on: bool) {
    if on {
        widget.add_css_class(class);
    } else {
        widget.remove_css_class(class);
    }
}

fn looks_of(shown: impl std::hash::Hash) -> u64 {
    use std::hash::Hasher;
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    shown.hash(&mut hasher);
    hasher.finish()
}

/// What a row of a server's channel list is for.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum GuildRow {
    Category(Snowflake),
    Channel(Snowflake),
    /// Someone in a voice channel.
    Person { channel: Snowflake, user: Snowflake },
}

struct GuildRowShown {
    /// A hash of what it shows, being the one open left out.
    looks: u64,
    item: gtk::Widget,
    /// For a channel: its button, and whether the channel is muted (told by
    /// a class only while it is not the one open).
    button: Option<(gtk::Button, bool)>,
}

/// The rows of the server's channel list on screen, by what they are for.
#[derive(Default)]
pub struct GuildList {
    guild: Option<Snowflake>,
    rows: std::collections::HashMap<GuildRow, GuildRowShown>,
}

struct DmRow {
    channel: Channel,
    title: String,
    subtitle: kc_state::StatusLine,
    icon: Option<String>,
    look: NameLook,
    /// What is around their avatar.
    around: Option<kc_state::Decoration>,
    /// The tag of the server they wear.
    tag: Option<kc_state::ServerTag>,
    status: Option<String>,
    unread: bool,
    mentions: u32,
    /// The account is in a call with them: theirs, or a server's voice
    /// channel they are in too. For a group, in the group's call.
    in_call: bool,
    /// Pinned to the top (Pin DMs).
    pinned: bool,
}

impl DmRow {
    /// A hash of all the row shows, but for being the one open.
    fn looks(&self) -> u64 {
        use std::hash::{Hash, Hasher};
        let mut hasher = std::collections::hash_map::DefaultHasher::new();
        self.channel.id.hash(&mut hasher);
        self.channel.kind.hash(&mut hasher);
        self.title.hash(&mut hasher);
        self.subtitle.hash(&mut hasher);
        self.icon.hash(&mut hasher);
        self.look.hash(&mut hasher);
        self.around.hash(&mut hasher);
        self.tag.hash(&mut hasher);
        crate::name_extras::generation().hash(&mut hasher);
        self.status.hash(&mut hasher);
        self.unread.hash(&mut hasher);
        self.mentions.hash(&mut hasher);
        self.in_call.hash(&mut hasher);
        self.pinned.hash(&mut hasher);
        hasher.finish()
    }
}

/// The DM list on screen (see `AppState::dm_rows`).
#[derive(Default)]
pub struct DmList {
    /// Hashes what is above the DMs, and how many are pinned.
    above: u64,
    /// How many of the unpinned DMs have rows (more as it is scrolled), and
    /// how many there are.
    limit: usize,
    total: usize,
    pinned_heading: Option<gtk::Widget>,
    heading: Option<gtk::Widget>,
    friends: Option<gtk::Button>,
    /// The search box over them (one for good: what is typed stays, whatever
    /// is built again around it), and what stands there if nothing matches.
    pub(crate) search: Option<gtk::SearchEntry>,
    pub(crate) no_match: Option<gtk::Label>,
    /// Each DM's row: a hash of what it shows, the row, its button.
    rows: std::collections::HashMap<Snowflake, (u64, gtk::Overlay, gtk::Button)>,
}

thread_local! {
    /// Who was in each voice channel when last drawn, to bring in those who
    /// join (or are dragged there).
    static VOICE_NEWCOMERS: std::cell::RefCell<crate::motion::Newcomers<Snowflake, Snowflake>> =
        std::cell::RefCell::new(crate::motion::Newcomers::new());
}

/// Channels made each frame while a server's list fills, however slow it
/// goes, and what making more than those may take of the frame.
const ROWS_LEAST: usize = 4;
/// And never more than this: laying them out comes on top, and they are to be
/// seen coming in, not to appear a screenful at a time.
const ROWS_MOST: usize = 8;
/// Rows are at least this high: tells which show, and come in one after
/// another.
const ROW_HEIGHT: i32 = 27;
const ROWS_BUDGET: std::time::Duration = std::time::Duration::from_millis(3);

/// The channel a server opens at: the last one looked at, or else the first
/// text channel the account can read.
fn first_channel(session: &crate::session::Session, guild: Snowflake) -> Option<Channel> {
    let remembered = session.last_channel.get(&guild).copied();
    session.store.read(|state| {
        remembered.and_then(|id| state.channels.get(&id).cloned()).filter(|channel| channel.kind.is_listed()).or_else(|| {
            state
                .channel_list(guild, &[])
                .into_iter()
                .flat_map(|section| section.channels)
                .find(|channel| matches!(channel.kind, ChannelType::GuildText | ChannelType::GuildAnnouncement))
        })
    })
}

impl AppState {
    /// Redraws the sidebar shortly after, coalescing however many events
    /// asked. A short delay (rather than the next idle) collapses the bursts
    /// of presence/read-state events a busy account streams into one rebuild.
    pub(crate) fn queue_sidebar(self: &Rc<Self>) {
        if self.sidebar_redraw_queued.replace(true) {
            return;
        }
        let app = self.clone();
        glib::timeout_add_local_once(std::time::Duration::from_millis(80), move || {
            app.sidebar_redraw_queued.set(false);
            crate::stalls::step("guilds", || app.render_guilds());
            crate::stalls::step("channels", || app.render_channels());
        });
    }

    pub(crate) fn render_channels(self: &Rc<Self>) {
        let shown = self.with_session(|session| {
            (
                session.dm_mode,
                session.selected_guild,
                session.selected_channel,
            )
        });
        // The list is rebuilt on every click, voice state and unread
        // change. Rebuilding the same list must leave it where it was
        // scrolled to; another server's or the DMs' list starts at the top.
        let list = shown.map(|(dm_mode, guild_id, _)| (dm_mode, guild_id));
        let same_list = list.is_some() && self.sidebar_shown.replace(list) == list;
        let adjustment = self
            .channel_box
            .ancestor(gtk::ScrolledWindow::static_type())
            .and_downcast::<gtk::ScrolledWindow>()
            .map(|scroll| scroll.vadjustment());
        let kept = adjustment
            .as_ref()
            .map(|adjustment| if same_list { adjustment.value() } else { 0.0 });

        // A list newly shown (the first after login, or switching to it)
        // may fill in a batch at a time. A rebuild of the list already on
        // screen (a status or unread change, often several a second) is
        // built whole: refilled in batches it shrank and grew under the
        // reader, and the view jumped.
        self.fill_channels(shown, !same_list);

        // Put the list back now, and again once the new rows have been
        // measured, since the viewport clamps the value to its old height
        // until then.
        if let (Some(adjustment), Some(value)) = (adjustment, kept) {
            adjustment.set_value(value);
            // Only where the height did cut it short: put back at any other
            // time it went against whoever scrolls meanwhile.
            let cut = Rc::new(std::cell::Cell::new(adjustment.value() < value));
            let seen = cut.clone();
            let handler = adjustment.connect_changed(move |adjustment| {
                if adjustment.upper() - adjustment.page_size() < value {
                    seen.set(true);
                }
            });
            glib::idle_add_local_once(move || {
                adjustment.disconnect(handler);
                if cut.get() && adjustment.value() < value {
                    adjustment.set_value(value);
                }
            });
        }
    }

    /// Takes the focus from `row` if it is in there: a focused row that is
    /// removed hands the focus on, and the viewport scrolls to whatever takes
    /// it. Tells whether it had it.
    fn unfocus_row(&self, row: &gtk::Widget) -> bool {
        let focused = GtkWindowExt::focus(&self.window)
            .is_some_and(|focus| &focus == row || focus.is_ancestor(row));
        if focused {
            GtkWindowExt::set_focus(&self.window, None::<&gtk::Widget>);
        }
        focused
    }

    /// Empties the channel or DM list.
    fn clear_channels(&self) {
        self.guild_rows_left.set(false);
        self.guild_rows_loader.take();
        self.unfocus_row(self.channel_box.upcast_ref());
        // Let go of a few a frame: hundreds at once took half of one.
        let mut gone = Vec::new();
        while let Some(row) = self.channel_box.first_child() {
            self.channel_box.remove(&row);
            gone.push(row);
        }
        self.voice_rows.borrow_mut().clear();
        self.guild_rows.take();
        crate::widgets::drop_later(gone);
    }

    fn fill_channels(
        self: &Rc<Self>,
        shown: Option<(bool, Option<Snowflake>, Option<Snowflake>)>,
        batched: bool,
    ) {
        // The clear lives inside each builder, after its fingerprint check,
        // so a redraw that would show the same list leaves it (and its
        // scroll position and hover) untouched.
        let Some((dm_mode, guild_id, selected)) = shown else {
            self.clear_channels();
            self.channels_fingerprint.set(None);
            return;
        };

        if dm_mode || guild_id.is_none() {
            self.render_dm_list(selected, batched);
            let list = self.dm_rows.borrow();
            if list.limit < list.total {
                crate::widgets::has_more_rows(&self.channel_box);
            }
        } else if let Some(guild_id) = guild_id {
            self.render_guild_channels(guild_id, selected);
        }
    }

    fn render_dm_list(self: &Rc<Self>, selected: Option<Snowflake>, batched: bool) {
        // Only as many as were scrolled to; a list newly shown starts over.
        let limit = if batched { 0 } else { self.dm_rows.borrow().limit }.max(crate::widgets::list_step());
        let pins = self.dm_pins();
        let search = self.dm_search();
        if batched {
            // Come from elsewhere: all of them.
            search.set_text("");
        }
        let query = search.text().trim().to_owned();
        let mut total = 0;
        let mut pinned_in_all = 0;
        let rows: Vec<DmRow> = self
            .with_session(|session| {
                let own_call = session.voice.as_ref().map(|voice| voice.channel_id);
                session.store.read(|state| {
                    let in_own_call = own_call.map(|call| state.people_in_call(call)).unwrap_or_default();
                    state
                        .dm_channels()
                        .into_iter()
                        // What a row says is worked out for those shown only:
                        // for a thousand it took a frame of its own, at every
                        // change of a status.
                        .filter(|channel| {
                            let pinned = pins.contains(&channel.id);
                            pinned_in_all += usize::from(pinned);
                            if !query.is_empty() {
                                let title = state.channel_title(channel);
                                let mut names = vec![title.as_str()];
                                names.extend(channel.recipients.iter().flatten().flat_map(crate::find::names_of));
                                if !crate::find::matches(&query, &names) {
                                    return false;
                                }
                            }
                            if pinned {
                                return true;
                            }
                            total += 1;
                            total <= limit
                        })
                        .map(|channel| {
                            let recipient = channel.dm_recipient();
                            let presence = recipient.and_then(|user| state.presence(user.id));
                            let subtitle = match recipient {
                                Some(_) => presence
                                    .and_then(|presence| presence.status_line())
                                    .unwrap_or_default(),
                                None => {
                                    let count = channel.recipients.as_ref().map_or(0, Vec::len) + 1;
                                    kc_state::StatusLine {
                                        emoji: None,
                                        text: format!("{count} members"),
                                    }
                                }
                            };
                            DmRow {
                                title: state.channel_title(channel),
                                look: recipient
                                    .map(|user| NameLook::of(state, None, state.users.get(&user.id).unwrap_or(user)))
                                    .unwrap_or_default(),
                                around: recipient.and_then(|user| state.decoration(None, state.users.get(&user.id).unwrap_or(user))),
                                tag: recipient.and_then(|user| state.users.get(&user.id).unwrap_or(user).server_tag()),
                                subtitle,
                                icon: match recipient {
                                    Some(user) => {
                                        Some(cdn::user_avatar(user.id, user.avatar.as_deref(), 64))
                                    }
                                    None => channel
                                        .icon
                                        .as_deref()
                                        .map(|hash| cdn::channel_icon(channel.id, hash, 64)),
                                },
                                status: recipient.map(|user| state.dot_status(user.id)),
                                unread: state.unread(channel.id),
                                mentions: state.mention_count(channel.id),
                                in_call: match recipient {
                                    Some(user) => in_own_call.contains(&user.id),
                                    None => own_call == Some(channel.id),
                                },
                                pinned: false,
                                channel: channel.clone(),
                            }
                        })
                        .collect()
                })
            })
            .unwrap_or_default();

        // Pinned DMs (Pin DMs) first, in pin order, in a section of their own.
        let (mut pinned, mut rows): (Vec<DmRow>, Vec<DmRow>) =
            rows.into_iter().partition(|row| pins.contains(&row.channel.id));
        pinned.sort_by_key(|row| pins.iter().position(|id| *id == row.channel.id));
        for row in &mut pinned {
            row.pinned = true;
        }

        let pending = self
            .with_session(|session| {
                session.store.read(|state| {
                    state
                        .relationships_of(kc_state::Relationship::INCOMING_REQUEST)
                        .len() as u32
                })
            })
            .unwrap_or(0);

        {
            let mut list = self.dm_rows.borrow_mut();
            list.limit = limit;
            list.total = total;
        }

        // Skip the rebuild when the DM list would look the same (a message or
        // presence event that changed nothing shown here). Hashes only the
        // displayed fields, not the raw channel.
        let fingerprint = {
            use std::hash::{Hash, Hasher};
            let mut hasher = std::collections::hash_map::DefaultHasher::new();
            "dm".hash(&mut hasher);
            pending.hash(&mut hasher);
            self.message_request_counts().hash(&mut hasher);
            pins.hash(&mut hasher);
            pinned_in_all.hash(&mut hasher);
            let above = hasher.finish();
            for row in pinned.iter().chain(&rows) {
                row.looks().hash(&mut hasher);
            }
            (above, hasher.finish())
        };
        let (above, fingerprint) = fingerprint;
        let (none_pinned, none) = (pinned.is_empty(), pinned.is_empty() && rows.is_empty() && !query.is_empty());
        // Another DM opened: only the highlight moves. The list is long, and
        // building it again held the window at every click.
        if self.channels_fingerprint.get() == Some(fingerprint) {
            self.select_dm(selected);
            self.note_matches(none_pinned, none);
            return;
        }
        // Otherwise only the rows that changed (one read, a status, one new)
        // are built, and those that moved are moved.
        if self.channels_fingerprint.get().is_some() && self.update_dm_rows(above, &mut pinned, &mut rows, selected) {
            self.channels_fingerprint.set(Some(fingerprint));
            self.select_dm(selected);
            self.note_matches(none_pinned, none);
            self.leave_room_for_dms();
            return;
        }
        self.channels_fingerprint.set(Some(fingerprint));
        let typing = GtkWindowExt::focus(&self.window).filter(|focus| focus.is_ancestor(&search)).map(|_| search.position());
        let old = self.dm_rows.replace(DmList { above, limit, total, search: Some(search.clone()), ..DmList::default() });
        crate::widgets::drop_later(old.rows.into_values().map(|(_, row, _)| row.upcast()).collect());

        self.guild_name_label.set_label("Direct Messages");
        // No server menu in the DM view.
        self.guild_menu.set_create_popup_func(|_| {});
        self.guild_menu.set_popover(gtk::Popover::NONE);
        self.guild_menu.set_sensitive(false);
        self.guild_menu_arrow.set_visible(false);
        self.clear_channels();

        let friends = gtk::Button::new();
        friends.set_focus_on_click(false);
        self.dm_rows.borrow_mut().friends = Some(friends.clone());
        friends.add_css_class("flat");
        friends.add_css_class("kc-channel");
        if selected.is_none() {
            friends.add_css_class("kc-selected");
        }
        let content = gtk::Box::new(gtk::Orientation::Horizontal, 10);
        let icon = gtk::Image::from_icon_name(first_icon(&[
            "system-users-symbolic",
            "avatar-default-symbolic",
        ]));
        icon.set_pixel_size(20);
        icon.set_margin_start(6);
        icon.set_margin_end(6);
        content.append(&icon);
        let name = label("Friends", &["kc-channel-name"]);
        name.set_hexpand(true);
        content.append(&name);
        content.append(&row_badge(pending));
        friends.set_child(Some(&content));
        friends.set_height_request(40);
        friends.add_css_class("kc-place");
        let app = self.clone();
        friends.connect_clicked(move |_| {
            app.open_home();
            app.show_opened();
        });
        self.channel_box.append(&friends);

        // DMs from people not accepted yet.
        let (requests, spam) = self.message_request_counts();
        if requests + spam > 0 {
            let entry = gtk::Button::new();
            entry.set_focus_on_click(false);
            entry.add_css_class("flat");
            entry.add_css_class("kc-channel");
            let content = gtk::Box::new(gtk::Orientation::Horizontal, 10);
            let icon = gtk::Image::from_icon_name(first_icon(&["mail-unread-symbolic", "mail-message-new-symbolic"]));
            icon.set_pixel_size(20);
            icon.set_margin_start(6);
            icon.set_margin_end(6);
            content.append(&icon);
            let name = label("Message Requests", &["kc-channel-name"]);
            name.set_hexpand(true);
            content.append(&name);
            content.append(&row_badge(requests as u32));
            entry.set_child(Some(&content));
            entry.set_height_request(40);
            entry.add_css_class("kc-place");
            let app = self.clone();
            entry.connect_clicked(move |_| app.show_message_requests());
            self.channel_box.append(&entry);
        }

        self.channel_box.append(&search);
        if let Some(at) = typing {
            search.grab_focus();
            search.set_position(at);
        }
        let no_match = label("No DMs match", &["dim-label"]);
        no_match.set_margin_top(18);
        no_match.set_visible(false);
        self.channel_box.append(&no_match);
        self.dm_rows.borrow_mut().no_match = Some(no_match);

        if pinned_in_all > 0 {
            let heading = label("PINNED", &["kc-category"]);
            heading.set_margin_start(6);
            heading.set_margin_top(12);
            heading.set_margin_bottom(4);
            self.channel_box.append(&heading);
            self.dm_rows.borrow_mut().pinned_heading = Some(heading.upcast());
            for row in pinned {
                let item = self.dm_row(row, selected);
                crate::motion::arrive(&item, "kc-arrive-row");
                self.channel_box.append(&item);
            }
        }

        let heading_row = gtk::Box::new(gtk::Orientation::Horizontal, 0);
        heading_row.set_margin_top(12);
        heading_row.set_margin_bottom(4);
        let heading = label("DIRECT MESSAGES", &["kc-category"]);
        heading.set_margin_start(6);
        heading.set_hexpand(true);
        heading_row.append(&heading);
        let create = gtk::Button::from_icon_name("list-add-symbolic");
        create.set_focus_on_click(false);
        create.add_css_class("flat");
        create.add_css_class("circular");
        create.add_css_class("kc-dm-create");
        create.set_valign(gtk::Align::Center);
        create.set_tooltip_text(Some("Create DM"));
        let app = self.clone();
        create.connect_clicked(move |_| app.group_dm_dialog(None));
        heading_row.append(&create);
        self.channel_box.append(&heading_row);
        self.dm_rows.borrow_mut().heading = Some(heading_row.upcast());

        for row in rows {
            let item = self.dm_row(row, selected);
            crate::motion::arrive(&item, "kc-arrive-row");
            self.channel_box.append(&item);
        }
        self.note_matches(none_pinned, none);
        self.leave_room_for_dms();
    }

    /// The search box over the DMs.
    pub(crate) fn dm_search(self: &Rc<Self>) -> gtk::SearchEntry {
        if let Some(search) = self.dm_rows.borrow().search.clone() {
            return search;
        }
        let (now, later) = (Rc::downgrade(self), Rc::downgrade(self));
        let search = crate::find::search_box(
            "Search DMs",
            move || {
                if let Some(app) = now.upgrade() {
                    app.render_channels();
                }
            },
            move || {
                if let Some(app) = later.upgrade() {
                    app.queue_sidebar();
                }
            },
        );
        search.add_css_class("kc-place-search");
        let app = Rc::downgrade(self);
        search.connect_activate(move |search| {
            let Some(app) = app.upgrade().filter(|_| !search.text().trim().is_empty()) else { return };
            let first = app.dms_in_order().first().copied();
            let channel = first.and_then(|id| app.with_session(|session| session.store.read(|state| state.channels.get(&id).cloned()))?);
            if let Some(channel) = channel {
                app.open_channel(channel);
            }
        });
        self.dm_rows.borrow_mut().search = Some(search.clone());
        search
    }

    /// Empties the search boxes over the DMs and on the Friends page.
    fn end_searches(&self) {
        let search = self.dm_rows.borrow().search.clone();
        for search in search.into_iter().chain(crate::friends::search()) {
            if !search.text().is_empty() {
                search.set_text("");
            }
        }
    }

    /// Shows the heading of the pinned if there are any to show, and that
    /// none of the DMs match if so.
    fn note_matches(&self, none_pinned: bool, none: bool) {
        let list = self.dm_rows.borrow();
        if let Some(heading) = &list.pinned_heading {
            heading.set_visible(!none_pinned);
        }
        if let Some(heading) = &list.heading {
            heading.set_visible(!none);
        }
        if let Some(no_match) = &list.no_match {
            no_match.set_visible(none);
        }
    }

    /// The DM list is as high from the start as with all its rows.
    fn leave_room_for_dms(&self) {
        let list = self.dm_rows.borrow();
        let row = list.rows.values().next().map(|(_, row, _)| row.clone().upcast());
        crate::widgets::leave_room(&self.channel_box, row.as_ref(), list.total.saturating_sub(list.limit));
    }

    /// The DM list was scrolled near its end: more rows, if it has more.
    pub(crate) fn more_dms(self: &Rc<Self>) {
        let dms = self.with_session(|session| session.dm_mode || session.selected_guild.is_none()).unwrap_or(false);
        {
            let mut list = self.dm_rows.borrow_mut();
            if !dms || list.heading.is_none() || list.limit >= list.total {
                return;
            }
            list.limit += crate::widgets::list_step();
        }
        // Not `render_channels`, which puts the scroll back where it was.
        let selected = self.with_session(|session| session.selected_channel).flatten();
        self.render_dm_list(selected, false);
        crate::widgets::has_more_rows(&self.channel_box);
    }

    /// One DM's row: avatar with status, name and status line, mention
    /// badge, and the × to close it laid over the end.
    fn dm_row(self: &Rc<Self>, row: DmRow, selected: Option<Snowflake>) -> gtk::Overlay {
        let (id, looks) = (row.channel.id, row.looks());
        let button = gtk::Button::new();
        button.set_focus_on_click(false);
        button.add_css_class("flat");
        button.add_css_class("kc-channel");
        if selected == Some(row.channel.id) {
            button.add_css_class("kc-selected");
        }
        if row.unread {
            button.add_css_class("kc-unread");
        }
        let content = gtk::Box::new(gtk::Orientation::Horizontal, 10);
        let avatar = self.images.avatar(40, &row.title, row.icon.as_deref());
        let avatar = self.wear(&avatar, row.icon.as_deref(), row.around, false);
        crate::nitro::plays_over(&avatar, &button);
        match &row.status {
            Some(status) => content.append(&avatar_with_status(&avatar, status)),
            None => content.append(&avatar),
        }
        let name = label(&row.title, &["kc-channel-name"]);
        if !row.look.plain() {
            name.set_markup(&self.name_markup(&row.title, &row.look, None, ""));
        }
        // The tag beside it, and only the name gives way. A click on it is
        // one on the row, as in the member list.
        let line = gtk::Box::new(gtk::Orientation::Horizontal, 6);
        line.append(&name);
        if let Some(tag) = row.tag.as_ref().and_then(|tag| self.server_tag(tag, false)) {
            line.append(&tag);
        }
        let text = if row.subtitle.emoji.is_some() || !row.subtitle.text.is_empty() {
            // A second line when the row has room for it, else "…";
            // hovering shows the full status (the widget's tooltip), its
            // emoji drawn even when it is a server's.
            crate::widgets::name_and_status(
                &self.images,
                &line,
                &row.subtitle,
                &["caption", "dim-label"],
            )
        } else {
            crate::widgets::name_alone(&line)
        };
        text.set_hexpand(true);
        content.append(&text);
        if row.in_call {
            let phone = gtk::Image::from_icon_name("call-start-symbolic");
            phone.add_css_class("kc-voice-connected");
            phone.set_tooltip_text(Some("In a call with you"));
            content.append(&phone);
        }
        // The count sits at the row's end, and moves over for the × laid
        // there, which shows with the pointer over the row.
        let end = gtk::Box::new(gtk::Orientation::Horizontal, 0);
        end.append(&row_badge(row.mentions));
        let room = gtk::Box::new(gtk::Orientation::Horizontal, 0);
        room.add_css_class("kc-dm-close-room");
        end.append(&room);
        content.append(&end);
        button.set_child(Some(&content));
        let app = self.clone();
        let channel = row.channel.clone();
        button.connect_clicked(move |button| app.open_from_row(button, channel.clone()));
        self.load_on_press(&button, &row.channel);
        // Right-click a one-to-one DM for the usual user menu.
        if let Some(recipient) = row.channel.dm_recipient().map(|user| user.id) {
            self.attach_dm_user_menu(&button, recipient, row.channel.id);
        } else if row.channel.kind == ChannelType::GroupDm {
            self.attach_group_menu(&button, row.channel.id);
        }
        // The × sits over the row rather than in it: a button takes the
        // clicks of what is inside it first, which left the × dead.
        let close = self.dm_close_button(&row.channel);
        close.set_halign(gtk::Align::End);
        close.set_margin_end(8);
        let item = gtk::Overlay::new();
        item.add_css_class("kc-dm-row");
        item.set_child(Some(&button));
        item.add_overlay(&close);
        if row.pinned {
            self.decorate_pinned_dm(&item, &button, row.channel.id, &row.title);
        }
        self.dm_rows.borrow_mut().rows.insert(id, (looks, item.clone(), button));
        item
    }

    /// Moves the highlight in the DM list to `selected` (the Friends row
    /// when none is open).
    fn select_dm(&self, selected: Option<Snowflake>) {
        let list = self.dm_rows.borrow();
        let set = |button: &gtk::Button, on: bool| {
            if on {
                button.add_css_class("kc-selected");
            } else {
                button.remove_css_class("kc-selected");
            }
        };
        if let Some(friends) = &list.friends {
            set(friends, selected.is_none());
        }
        for (id, (_, _, button)) in &list.rows {
            set(button, selected == Some(*id));
        }
    }

    /// The DMs shown highlighted in the list (for `dm-open`: one, the open).
    pub(crate) fn highlighted_dms(&self) -> Vec<Snowflake> {
        let list = self.dm_rows.borrow();
        list.rows
            .iter()
            .filter(|(_, (_, _, button))| button.has_css_class("kc-selected"))
            .map(|(id, _)| *id)
            .collect()
    }

    /// The DMs in the list, from the top (for `dm-open`).
    pub(crate) fn dms_in_order(&self) -> Vec<Snowflake> {
        let list = self.dm_rows.borrow();
        let mut order = Vec::new();
        let mut child = self.channel_box.first_child();
        while let Some(widget) = child {
            order.extend(list.rows.iter().find(|(_, (_, item, _))| *item == widget).map(|(id, _)| *id));
            child = widget.next_sibling();
        }
        order
    }

    /// Makes the DM list on screen show `pinned` and `rows`: builds the rows
    /// that look different or are new, takes away those gone and moves those
    /// whose place changed. Returns false, changing nothing, when that will
    /// not do: something above the DMs changed, or the list is not on screen.
    fn update_dm_rows(
        self: &Rc<Self>,
        above: u64,
        pinned: &mut Vec<DmRow>,
        rows: &mut Vec<DmRow>,
        selected: Option<Snowflake>,
    ) -> bool {
        let shown = self.channel_box.clone().upcast::<gtk::Widget>();
        let searching = !self.dm_search().text().trim().is_empty();
        let (pinned_heading, heading) = {
            let list = self.dm_rows.borrow();
            let Some(heading) = list.heading.clone().filter(|heading| heading.parent().as_ref() == Some(&shown)) else {
                return false;
            };
            if list.above != above {
                return false;
            }
            (list.pinned_heading.clone(), heading)
        };
        let ids: std::collections::HashSet<Snowflake> =
            pinned.iter().chain(rows.iter()).map(|row| row.channel.id).collect();
        self.dm_rows.borrow_mut().rows.retain(|id, (_, item, _)| {
            let stays = ids.contains(id);
            if !stays {
                self.unfocus_row(item.upcast_ref());
                self.channel_box.remove(item);
            }
            stays
        });
        for (start, section) in [(pinned_heading, std::mem::take(pinned)), (Some(heading), std::mem::take(rows))] {
            let mut before = start;
            for row in section {
                let old = self.dm_rows.borrow().rows.get(&row.channel.id).map(|(looks, item, _)| (*looks, item.clone()));
                let item = match old {
                    Some((looks, item)) if looks == row.looks() => {
                        if item.prev_sibling() != before {
                            self.channel_box.reorder_child_after(&item, before.as_ref());
                        }
                        item
                    }
                    old => {
                        let item = self.dm_row(row, selected);
                        self.channel_box.insert_child_after(&item, before.as_ref());
                        // What a search finds is there at once.
                        if old.is_none() && !searching {
                            crate::motion::arrive(&item, "kc-arrive-row");
                        }
                        if let Some((_, old)) = old {
                            let focused = self.unfocus_row(old.upcast_ref());
                            self.channel_box.remove(&old);
                            if focused {
                                item.child_focus(gtk::DirectionType::TabForward);
                            }
                        }
                        item
                    }
                };
                before = Some(item.upcast());
            }
        }
        true
    }

    fn render_guild_channels(self: &Rc<Self>, guild_id: Snowflake, selected: Option<Snowflake>) {
        // Another server: that it is open is seen first, with a spinner, and
        // its channels come a few each frame after that.
        if self.guild_rows.borrow().guild != Some(guild_id) {
            self.show_server_opening(guild_id);
            return;
        }
        let show_hidden = self.show_hidden_channels();
        let Some((name, sections, collapsed)) = self.with_session(|session| {
            let me = session.user.as_ref().map(|user| user.id);
            let own_flags = session.voice.as_ref();
            let open: Vec<Snowflake> = selected.into_iter().chain(own_flags.map(|voice| voice.channel_id)).collect();
            session.store.read(|state| {
                let name = state
                    .guilds
                    .get(&guild_id)
                    .map(|guild| guild.name.clone())
                    .unwrap_or_default();
                // With Show Hidden Channels, those the account left out of its
                // list (Browse Channels) too.
                let sections = if show_hidden {
                    state.channel_tree_with_hidden(guild_id, true)
                } else {
                    state.channel_list(guild_id, &open)
                };
                let sections: Vec<(Option<Channel>, Vec<ChannelRow>)> = sections
                    .into_iter()
                    .map(|section| {
                        let rows = section
                            .channels
                            .into_iter()
                            .map(|channel| {
                                let voice = if channel.kind.is_voice() {
                                    let mut users: Vec<VoiceUser> = state
                                        .guild_voice_states(guild_id)
                                        .into_iter()
                                        .filter(|voice| voice.channel_id == Some(channel.id))
                                        .filter_map(|voice| {
                                            let user = state.users.get(&voice.user_id)?;
                                            let (self_mute, self_deaf) = own_flags
                                                .filter(|_| Some(user.id) == me)
                                                .and_then(|own| own.own_flags(channel.id))
                                                .unwrap_or((voice.self_mute, voice.self_deaf));
                                            Some(VoiceUser {
                                                id: user.id,
                                                name: state.display_name(Some(guild_id), user),
                                                avatar: cdn::user_avatar(
                                                    user.id,
                                                    user.avatar.as_deref(),
                                                    48,
                                                ),
                                                muted: voice.mute || self_mute,
                                                deafened: voice.deaf || self_deaf,
                                                server_muted: voice.mute,
                                                server_deafened: voice.deaf,
                                                streaming: voice.self_stream,
                                                video: voice.self_video,
                                                activity: crate::activities::in_activity(
                                                    user.id, channel.id,
                                                ),
                                            })
                                        })
                                        .collect();
                                    users.sort_by_key(|user| user.name.to_lowercase());
                                    users
                                } else {
                                    Vec::new()
                                };
                                let hidden = show_hidden
                                    && !state.can(channel.id, kc_state::permissions::VIEW_CHANNEL);
                                ChannelRow {
                                    hidden,
                                    unread: state.unread(channel.id),
                                    mentions: if hidden { 0 } else { state.mention_count(channel.id) },
                                    muted: state.is_muted(channel.id),
                                    call: state.call_starts.get(&channel.id).copied().filter(|_| !voice.is_empty()),
                                    voice,
                                    channel,
                                }
                            })
                            .collect();
                        (section.category, rows)
                    })
                    .collect();
                (name, sections, session.collapsed.clone())
            })
        }) else {
            return;
        };

        // Skip the rebuild when it would draw the same list (a message or
        // presence event elsewhere). Hashes only what is drawn, by field.
        let fingerprint = {
            use std::hash::{Hash, Hasher};
            let mut hasher = std::collections::hash_map::DefaultHasher::new();
            "guild".hash(&mut hasher);
            guild_id.hash(&mut hasher);
            selected.hash(&mut hasher);
            name.hash(&mut hasher);
            let mut folders: Vec<Snowflake> = collapsed.iter().copied().collect();
            folders.sort_unstable();
            folders.hash(&mut hasher);
            for (category, rows) in &sections {
                category.as_ref().map(|c| (c.id, &c.name)).hash(&mut hasher);
                for row in rows {
                    hash_channel_row(row, &mut hasher);
                    row.voice.hash(&mut hasher);
                }
            }
            hasher.finish()
        };
        if self.channels_fingerprint.get() == Some(fingerprint) {
            return;
        }
        // Someone joining a voice channel, a message somewhere or a click
        // changes a row or two of what can be hundreds. Only those are made
        // again; the others stay, with the focus and the pointer on them.
        let anew = self.channels_fingerprint.replace(Some(fingerprint)).is_none();
        if sections.is_empty() {
            self.clear_channels();
        } else if anew {
            // Every row looks different (a setting): each is made again in its
            // place, a few a frame, so that the list stays where it is.
            for row in self.guild_rows.borrow_mut().rows.values_mut() {
                row.looks = !row.looks;
            }
            self.guild_rows_left.set(true);
        }

        self.guild_name_label
            .set_label(if name.is_empty() { "Server" } else { &name });

        if sections.is_empty() {
            let empty = label("No channels", &["dim-label"]);
            empty.set_halign(gtk::Align::Center);
            empty.set_margin_top(24);
            self.channel_box.append(&empty);
            self.guild_rows_left.set(false);
            self.guild_rows.replace(GuildList { guild: Some(guild_id), rows: Default::default() });
            return;
        }

        // What the list is to hold, in order.
        enum Wanted<'a> {
            Category(&'a Channel, bool),
            Channel(&'a ChannelRow),
            Person(&'a VoiceUser, &'a Channel, bool),
        }
        let mut wanted: Vec<(GuildRow, u64, Wanted)> = Vec::new();
        for (category, rows) in &sections {
            let mut hidden = false;
            if let Some(category) = category {
                hidden = collapsed.contains(&category.id);
                wanted.push((
                    GuildRow::Category(category.id),
                    looks_of((&category.name, category.position, hidden)),
                    Wanted::Category(category, hidden),
                ));
            }
            for row in rows {
                let is_selected = selected == Some(row.channel.id);
                // A collapsed category still shows what needs attention.
                if hidden && !is_selected && !row.unread && row.voice.is_empty() {
                    continue;
                }
                let mut looks = std::collections::hash_map::DefaultHasher::new();
                hash_channel_row(row, &mut looks);
                wanted.push((
                    GuildRow::Channel(row.channel.id),
                    std::hash::Hasher::finish(&looks),
                    Wanted::Channel(row),
                ));
                let ids = row.voice.iter().map(|user| user.id).collect();
                let new = VOICE_NEWCOMERS
                    .with_borrow_mut(|lists| lists.seen(row.channel.id, ids, std::time::Instant::now()));
                for (user, new) in row.voice.iter().zip(new) {
                    wanted.push((
                        GuildRow::Person { channel: row.channel.id, user: user.id },
                        looks_of(user),
                        Wanted::Person(user, &row.channel, new),
                    ));
                }
            }
        }

        let mut old = std::mem::take(&mut self.guild_rows.borrow_mut().rows);
        // Those gone go first, so what follows them stands where it should.
        let mut stays = std::collections::HashSet::new();
        wanted.retain(|(what, ..)| stays.insert(*what));
        old.retain(|what, row| {
            let stays = stays.contains(what);
            if !stays {
                self.unfocus_row(&row.item);
                self.channel_box.remove(&row.item);
            }
            stays
        });
        self.voice_rows.borrow_mut().clear();
        let mut rows = std::collections::HashMap::with_capacity(wanted.len());
        let mut before: Option<gtk::Widget> = None;
        let turn = crate::frame_share::turn(ROWS_BUDGET);
        let mut made = 0;
        let mut left_out = false;
        let on_screen = (self.window.height() / ROW_HEIGHT).max(0) as usize;
        for (at, (what, looks, wanted)) in wanted.into_iter().enumerate() {
            let known = old.remove(&what);
            let cascades = known.is_none() && self.guild_rows_left.get() && at < on_screen;
            let mut looks = looks;
            // Also in a list that is whole: a category of a hundred that
            // unfolds, or a change to every row, held the window for 300 ms.
            if known.as_ref().is_none_or(|known| known.looks != looks) {
                let most = crate::frame_share::each_frame(if cascades { ROWS_LEAST } else { ROWS_MOST });
                if made >= most || (made >= crate::frame_share::each_frame(ROWS_LEAST) && turn.is_over()) {
                    left_out = true;
                    // One that is there stays as it is until its turn comes.
                    let Some(known) = &known else { continue };
                    looks = known.looks;
                } else {
                    made += 1;
                }
            }
            let row = match known {
                Some(row) if row.looks == looks => {
                    if row.item.prev_sibling() != before {
                        self.channel_box.reorder_child_after(&row.item, before.as_ref());
                    }
                    row
                }
                known => {
                    let (item, button): (gtk::Widget, _) = match &wanted {
                        Wanted::Category(category, hidden) => {
                            (self.category_header(category, *hidden).upcast(), None)
                        }
                        Wanted::Channel(row) => {
                            let button = if row.hidden {
                                self.hidden_channel_button(row)
                            } else {
                                self.channel_button(row)
                            };
                            let item: gtk::Widget = if is_voice_only(&row.channel) && !row.hidden {
                                self.with_chat_button(&button, &row.channel).upcast()
                            } else {
                                button.clone().upcast()
                            };
                            (item, (!row.hidden).then_some((button, row.muted)))
                        }
                        Wanted::Person(user, channel, new) => {
                            let person = self.voice_user_row(user, channel);
                            if *new {
                                crate::motion::arrive(&person, "kc-arrive-person");
                            }
                            (person.upcast(), None)
                        }
                    };
                    self.channel_box.insert_child_after(&item, before.as_ref());
                    if cascades {
                        crate::motion::arrive(&item, "kc-arrive-row");
                    }
                    if let Some(known) = known {
                        let focused = self.unfocus_row(&known.item);
                        self.channel_box.remove(&known.item);
                        if focused {
                            item.child_focus(gtk::DirectionType::TabForward);
                        }
                    }
                    GuildRowShown { looks, item, button }
                }
            };
            if let GuildRow::Person { user, .. } = what {
                self.voice_rows.borrow_mut().insert(user, row.item.clone());
            }
            if let (GuildRow::Channel(id), Some((button, muted))) = (what, &row.button) {
                let open = selected == Some(id);
                set_class(button, "kc-selected", open);
                set_class(button, "kc-muted", *muted && !open);
            }
            before = Some(row.item.clone());
            rows.insert(what, row);
        }
        self.guild_rows.replace(GuildList { guild: Some(guild_id), rows });
        self.guild_rows_left.set(left_out);
        if left_out {
            // Not what it is to look like yet: the next call goes on.
            self.channels_fingerprint.set(Some(!fingerprint));
            self.queue_guild_rows();
        } else if let Some(loader) = self.guild_rows_loader.take() {
            self.channel_box.remove(&loader);
        }
    }

    /// Shows server `guild_id` as open, its channels still to come.
    fn show_server_opening(self: &Rc<Self>, guild_id: Snowflake) {
        self.clear_channels();
        let name = self
            .with_session(|session| session.store.read(|state| state.guilds.get(&guild_id).map(|guild| guild.name.clone())))
            .flatten()
            .filter(|name| !name.is_empty());
        self.guild_name_label.set_label(name.as_deref().unwrap_or("Server"));
        self.guild_menu.set_sensitive(true);
        self.guild_menu_arrow.set_visible(true);
        // Made when it is opened: it was made at every change of the list,
        // and looked up two dozen icons for nobody.
        let app = Rc::downgrade(self);
        crate::leaks::menu_when_opened(&self.guild_menu, move || Some(app.upgrade()?.build_server_menu(guild_id)));
        let loader = crate::widgets::list_loader();
        self.channel_box.append(&loader);
        self.guild_rows_loader.replace(Some(loader.upcast()));
        self.guild_rows.replace(GuildList { guild: Some(guild_id), rows: Default::default() });
        self.guild_rows_left.set(true);
        self.channels_fingerprint.set(Some(0));
        self.queue_guild_rows();
    }

    /// Goes on with a server's channels once this frame is on the screen.
    fn queue_guild_rows(self: &Rc<Self>) {
        if self.guild_rows_queued.replace(true) {
            return;
        }
        let app = Rc::downgrade(self);
        crate::widgets::after_next_paint(&self.channel_box, move || {
            let Some(app) = app.upgrade() else { return };
            app.guild_rows_queued.set(false);
            // Not `render_channels`: that puts the scroll back where it was,
            // against whoever scrolls meanwhile.
            let open = app
                .with_session(|session| Some((session.selected_guild.filter(|_| !session.dm_mode)?, session.selected_channel)))
                .flatten();
            if let Some((guild, selected)) = open.filter(|_| app.guild_rows_left.get()) {
                crate::stalls::step("channels", || app.render_guild_channels(guild, selected));
            }
        });
    }

    /// A category's heading, which folds and unfolds it.
    fn category_header(self: &Rc<Self>, category: &Channel, hidden: bool) -> gtk::Button {
        let header = gtk::Button::new();
        header.set_focus_on_click(false);
        header.add_css_class("flat");
        header.add_css_class("kc-category");
        header.set_margin_top(10);
        let content = gtk::Box::new(gtk::Orientation::Horizontal, 2);
        let arrow = gtk::Image::from_icon_name(if hidden {
            "pan-end-symbolic"
        } else {
            "pan-down-symbolic"
        });
        arrow.set_pixel_size(12);
        content.append(&arrow);
        let name = gtk::Label::new(Some(
            &category.name.clone().unwrap_or_default().to_uppercase(),
        ));
        name.set_xalign(0.0);
        name.set_hexpand(true);
        name.set_ellipsize(gtk::pango::EllipsizeMode::End);
        content.append(&name);
        header.set_child(Some(&content));
        self.attach_channel_menu(&header, category);
        self.attach_channel_drag(&header, category);
        self.attach_channel_drop(&header, category);
        let app = self.clone();
        let id = category.id;
        header.connect_clicked(move |_| {
            app.with_session_mut(|session| {
                if !session.collapsed.remove(&id) {
                    session.collapsed.insert(id);
                }
            });
            app.render_channels();
        });
        header
    }

    /// A voice channel's row with a chat button over its right end, shown
    /// while the pointer is on the row: its chat beside the call, without
    /// joining. Over the row rather than in it, so the button takes no room
    /// from the name and gets its own clicks.
    fn with_chat_button(self: &Rc<Self>, button: &gtk::Button, channel: &Channel) -> gtk::Overlay {
        let overlay = gtk::Overlay::new();
        overlay.add_css_class("kc-channel-row");
        overlay.set_child(Some(button));
        let chat = crate::widgets::icon_button(
            crate::widgets::first_icon(&["chat-bubbles-text-symbolic", "chat-symbolic", "mail-message-new-symbolic"]),
            "Open Chat",
        );
        chat.add_css_class("flat");
        chat.add_css_class("kc-channel-chat");
        chat.set_halign(gtk::Align::End);
        chat.set_valign(gtk::Align::Center);
        chat.set_margin_end(6);
        chat.set_focus_on_click(false);
        let app = self.clone();
        let target = channel.clone();
        chat.connect_clicked(move |_| {
            // Again, with this chat open: closes it.
            if app.side_chat_open(target.id) {
                app.side_chat_toggle.set_active(false);
                return;
            }
            app.open_channel(target.clone());
            if app.side_chat_toggle.is_active() {
                app.render_all();
            } else {
                app.side_chat_toggle.set_active(true);
            }
        });
        let (app, id) = (Rc::downgrade(self), channel.id);
        chat.connect_query_tooltip(move |_, _, _, _, tip| {
            let open = app.upgrade().is_some_and(|app| app.side_chat_open(id));
            tip.set_text(Some(if open { "Close Chat" } else { "Open Chat" }));
            true
        });
        overlay.add_overlay(&chat);
        overlay
    }

    /// Whether voice channel `id` is open with its chat beside it.
    fn side_chat_open(&self, id: Snowflake) -> bool {
        self.side_chat_toggle.is_active()
            && self.with_session(|session| session.selected_channel == Some(id)).unwrap_or(false)
    }

    /// A channel's row; whether it is the one open is set by who places it.
    fn channel_button(self: &Rc<Self>, row: &ChannelRow) -> gtk::Button {
        let channel = &row.channel;
        let button = gtk::Button::new();
        button.set_widget_name(&format!("channel-{}", channel.id));
        // A click must not move the focus into a list that is about to be
        // rebuilt (see `render_channels`).
        button.set_focus_on_click(false);
        button.add_css_class("flat");
        button.add_css_class("kc-channel");
        if row.unread {
            button.add_css_class("kc-unread");
        }

        let content = gtk::Box::new(gtk::Orientation::Horizontal, 8);
        if channel.kind.is_thread() {
            content.set_margin_start(18);
        }
        let glyph = channel_glyph(channel);
        glyph.add_css_class("kc-channel-glyph");
        content.append(&glyph);
        let name = label(&channel.display_name(), &["kc-channel-name", "kc-beside-glyph"]);
        name.set_hexpand(true);
        content.append(&name);
        if let Some(start) = row.call {
            content.append(&crate::call_timer::label(start));
        }
        content.append(&row_badge(row.mentions));
        button.set_child(Some(&content));

        let voice = is_voice_only(channel);
        self.load_on_press(&button, channel);
        let app = self.clone();
        let target = channel.clone();
        button.connect_clicked(move |button| {
            if voice {
                app.voice_channel_clicked(target.clone());
            } else {
                app.open_from_row(button, target.clone());
            }
        });
        if voice {
            button.set_tooltip_text(Some("Double-click to join"));
        }
        // Dragged to a new place (Manage Channels); a voice channel also
        // takes participants dragged onto it (Move Members).
        self.attach_channel_drag(&button, channel);
        self.attach_channel_drop(&button, channel);

        // Right-click: join or leave a voice channel, mark a text channel read.
        let menu = gtk::GestureClick::new();
        menu.set_button(gtk::gdk::BUTTON_SECONDARY);
        let app = self.clone();
        let target = channel.clone();
        // The row from the gesture: held here it would hold itself.
        menu.connect_pressed(move |gesture, _, x, y| {
            let Some(anchor) = gesture.widget() else { return };
            let popover = gtk::Popover::new();
            app.anchor_popover(&popover, &anchor, x, y);
            let items = gtk::Box::new(gtk::Orientation::Vertical, 2);
            items.add_css_class("kc-menu");
            items.set_width_request(200);
            let item = if voice {
                let connected = app
                    .with_session(|session| {
                        session
                            .voice
                            .as_ref()
                            .is_some_and(|voice| voice.channel_id == target.id)
                    })
                    .unwrap_or(false);
                let item = crate::menu::menu_item(
                    if connected {
                        "Disconnect"
                    } else {
                        "Join Voice"
                    },
                    false,
                );
                let app = app.clone();
                let inner = popover.clone();
                let target = target.clone();
                item.connect_clicked(move |_| {
                    inner.popdown();
                    if connected {
                        app.leave_voice();
                    } else {
                        app.join_voice_channel(&target);
                    }
                });
                item
            } else {
                let item = crate::menu::menu_item("Mark As Read", false);
                let app = app.clone();
                let inner = popover.clone();
                let id = target.id;
                item.connect_clicked(move |_| {
                    inner.popdown();
                    app.ack_channel_now(id);
                });
                item
            };
            items.append(&item);
            // As it is now: the row was made when it had this name and place.
            let target = app
                .with_session(|session| session.store.read(|state| state.channels.get(&target.id).cloned()))
                .flatten()
                .unwrap_or_else(|| target.clone());
            app.add_thread_items(&items, &popover, &target);
            app.add_channel_items(&items, &popover, &target);
            popover.set_child(Some(&items));
            popover.popup();
        });
        button.add_controller(menu);
        button
    }

    /// A channel the account may not view (Show Hidden Channels): dimmed,
    /// with a lock. A click shows what is known of it and opens nothing.
    fn hidden_channel_button(self: &Rc<Self>, row: &ChannelRow) -> gtk::Button {
        let channel = &row.channel;
        let button = gtk::Button::new();
        button.set_widget_name(&format!("channel-{}", channel.id));
        button.set_focus_on_click(false);
        button.add_css_class("flat");
        button.add_css_class("kc-channel");
        button.add_css_class("kc-hidden-channel");
        let content = gtk::Box::new(gtk::Orientation::Horizontal, 8);
        if channel.kind.is_thread() {
            content.set_margin_start(18);
        }
        content.append(&channel_glyph(channel));
        let name = label(&channel.display_name(), &["kc-channel-name"]);
        name.set_hexpand(true);
        content.append(&name);
        let lock = gtk::Image::from_icon_name(crate::hidden_channels::lock_icon());
        lock.set_pixel_size(14);
        content.append(&lock);
        button.set_child(Some(&content));
        button.set_tooltip_text(Some("You can't view this channel"));
        let app = self.clone();
        let id = channel.id;
        button.connect_clicked(move |_| app.show_hidden_channel(id));
        self.attach_hidden_channel_menu(&button, channel);
        button
    }

    /// The menu of a channel the account cannot view, at `(x, y)` on
    /// `anchor`, ready to pop up.
    pub(crate) fn show_hidden_channel_menu(
        self: &Rc<Self>,
        anchor: &gtk::Widget,
        x: f64,
        y: f64,
        guild: Snowflake,
        id: Snowflake,
    ) -> gtk::Popover {
        let app = self;
        let popover = gtk::Popover::new();
        app.anchor_popover(&popover, anchor, x, y);
        let items = gtk::Box::new(gtk::Orientation::Vertical, 2);
        items.add_css_class("kc-menu");
        items.set_width_request(200);
        let add = |text: &str, action: crate::menu::MenuAction| {
            let item = crate::menu::menu_item(text, false);
            let (popover, app) = (popover.clone(), app.clone());
            item.connect_clicked(move |_| {
                popover.popdown();
                action(&app);
            });
            items.append(&item);
        };
        if let Some(me) = app.with_session(|session| session.user.as_ref().map(|user| user.id)).flatten() {
            add("View Permissions", Box::new(move |app| app.show_permissions(guild, me, Some(id))));
        }
        add("Channel Details", Box::new(move |app| app.show_hidden_channel(id)));
        let line = gtk::Separator::new(gtk::Orientation::Horizontal);
        line.add_css_class("kc-menu-sep");
        items.append(&line);
        add(
            "Copy Channel ID",
            Box::new(move |app| {
                app.window.clipboard().set_text(&id.to_string());
                app.set_status("Channel ID copied");
            }),
        );
        if app.view_raw_on() {
            add("View Raw", Box::new(move |app| app.show_raw(crate::view_raw::RawTarget::Channel(id))));
        }
        popover.set_child(Some(&items));
        popover
    }

    /// Right-click on a channel the account cannot view: why not (the
    /// permissions there, and which role or override decides each), who
    /// can, its ID. Nothing in it reaches Discord.
    fn attach_hidden_channel_menu(self: &Rc<Self>, widget: &gtk::Button, channel: &Channel) {
        let Some(guild) = channel.guild_id else {
            return;
        };
        let id = channel.id;
        let gesture = gtk::GestureClick::new();
        gesture.set_button(gtk::gdk::BUTTON_SECONDARY);
        let app = self.clone();
        let anchor = widget.downgrade();
        gesture.connect_pressed(move |gesture, _, x, y| {
            gesture.set_state(gtk::EventSequenceState::Claimed);
            if let Some(anchor) = anchor.upgrade() {
                app.show_hidden_channel_menu(anchor.upcast_ref(), x, y, guild, id).popup();
            }
        });
        widget.add_controller(gesture);
    }

    /// Right-click on a category header: create, edit, permissions, delete.
    fn attach_channel_menu(self: &Rc<Self>, widget: &gtk::Button, channel: &Channel) {
        let gesture = gtk::GestureClick::new();
        gesture.set_button(gtk::gdk::BUTTON_SECONDARY);
        let app = self.clone();
        let target = channel.clone();
        gesture.connect_pressed(move |gesture, _, x, y| {
            let Some(anchor) = gesture.widget() else { return };
            gesture.set_state(gtk::EventSequenceState::Claimed);
            let popover = gtk::Popover::new();
            app.anchor_popover(&popover, &anchor, x, y);
            let items = gtk::Box::new(gtk::Orientation::Vertical, 2);
            items.add_css_class("kc-menu");
            items.set_width_request(200);
            app.add_channel_items(&items, &popover, &target);
            popover.set_child(Some(&items));
            popover.popup();
        });
        widget.add_controller(gesture);
    }

    /// The small × shown on a DM row while it is hovered: closes a DM, or
    /// (after asking) leaves a group. Its click does not reach the row.
    fn dm_close_button(self: &Rc<Self>, channel: &Channel) -> gtk::Button {
        let close = gtk::Button::from_icon_name("window-close-symbolic");
        close.add_css_class("flat");
        close.add_css_class("circular");
        close.add_css_class("kc-dm-close");
        close.set_valign(gtk::Align::Center);
        close.set_focus_on_click(false);
        let group = channel.kind == ChannelType::GroupDm;
        close.set_tooltip_text(Some(if group { "Leave Group" } else { "Close DM" }));
        let app = self.clone();
        let id = channel.id;
        close.connect_clicked(move |_| {
            if group {
                app.confirm_leave_group(id);
            } else {
                app.ask_to_close_dm(id);
            }
        });
        close
    }

    /// Right-click on a group DM: add friends, rename, leave.
    fn attach_group_menu(self: &Rc<Self>, widget: &gtk::Button, channel_id: Snowflake) {
        let gesture = gtk::GestureClick::new();
        gesture.set_button(gtk::gdk::BUTTON_SECONDARY);
        let app = self.clone();
        let anchor = widget.downgrade();
        gesture.connect_pressed(move |gesture, _, x, y| {
            gesture.set_state(gtk::EventSequenceState::Claimed);
            if let Some(anchor) = anchor.upgrade() {
                app.show_group_menu(channel_id, &anchor, x, y);
            }
        });
        widget.add_controller(gesture);
    }

    /// Shows a group DM's menu at `(x, y)` of `anchor`, and returns it.
    pub(crate) fn show_group_menu(
        self: &Rc<Self>,
        channel_id: Snowflake,
        anchor: &impl IsA<gtk::Widget>,
        x: f64,
        y: f64,
    ) -> gtk::Popover {
        let popover = gtk::Popover::new();
        self.anchor_popover(&popover, anchor, x, y);
        let items = gtk::Box::new(gtk::Orientation::Vertical, 2);
        items.add_css_class("kc-menu");
        items.set_width_request(200);
        self.add_group_items(&items, &popover, channel_id);
        popover.set_child(Some(&items));
        popover.popup();
        popover
    }

    fn voice_user_row(self: &Rc<Self>, user: &VoiceUser, channel: &Channel) -> gtk::Box {
        let row = gtk::Box::new(gtk::Orientation::Horizontal, 8);
        // (The rest of its room is padding, for the highlight.)
        row.set_margin_start(26);
        row.add_css_class("kc-voice-row");
        if self.speaking.borrow().contains(&user.id) {
            row.add_css_class("kc-speaking");
        }
        let avatar = self.images.avatar(22, &user.name, Some(&user.avatar));
        let avatar = self.wear(&avatar, Some(&user.avatar), self.decoration_of(channel.guild_id, user.id), false);
        crate::nitro::plays_over(&avatar, &row);
        crate::nitro::talks(&avatar, self.speaking.borrow().contains(&user.id));
        avatar.add_css_class("kc-voice-face");
        row.append(&avatar);
        let name = label(&user.name, &["caption", "kc-voice-name"]);
        name.set_hexpand(true);
        row.append(&name);
        if user.streaming {
            let live = gtk::Label::new(Some("LIVE"));
            live.add_css_class("kc-badge");
            row.append(&live);
            // Their stream's still, beside the row, without joining.
            let key = crate::session::stream_key(channel.guild_id, channel.id, user.id);
            self.attach_stream_preview(&row, key, &user.name);
        }
        for (shown, server, icon, tooltip) in [
            (
                user.activity,
                false,
                crate::widgets::first_icon(&[
                    "applications-games-symbolic",
                    "input-gaming-symbolic",
                ]),
                "In an Activity",
            ),
            (user.video, false, "camera-video-symbolic", "Camera"),
            (
                user.muted,
                user.server_muted,
                crate::widgets::mic_muted_icon(),
                "Muted",
            ),
            (
                user.deafened,
                user.server_deafened,
                crate::widgets::deafened_icon(),
                "Deafened",
            ),
        ] {
            if shown {
                let image = gtk::Image::from_icon_name(icon);
                image.set_pixel_size(12);
                if server {
                    image.add_css_class("kc-server-muted");
                    image.set_tooltip_text(Some(&format!("Server {tooltip}")));
                } else {
                    image.add_css_class("dim-label");
                    image.set_tooltip_text(Some(tooltip));
                }
                row.append(&image);
            }
        }
        // Left-click opens the profile, right-click the full user menu.
        let click = gtk::GestureClick::new();
        let app = self.clone();
        let id = user.id;
        click.connect_released(move |gesture, _, _, _| {
            if let Some(widget) = gesture.widget() {
                app.show_profile(id, &widget);
            }
        });
        row.add_controller(click);
        row.set_cursor_from_name(Some("pointer"));
        self.attach_user_menu(&row, user.id);
        // Dragging someone onto another voice channel moves them, when the
        // account may (Move Members).
        let drag = gtk::DragSource::new();
        drag.set_actions(gtk::gdk::DragAction::MOVE);
        let app = self.clone();
        drag.connect_prepare(move |_, _, _| {
            let guild = app
                .with_session(|session| session.selected_guild.filter(|_| !session.dm_mode))
                .flatten()?;
            if !app.member_actions(guild, id).move_member {
                return None;
            }
            Some(gtk::gdk::ContentProvider::for_value(
                &format!("{VOICE_DRAG}{id}").to_value(),
            ))
        });
        // The pointer carries a card of the person, not a snapshot of the row.
        let app = self.clone();
        let (name, avatar) = (user.name.clone(), user.avatar.clone());
        drag.connect_drag_begin(move |source, drag| {
            let avatar = app.images.avatar(32, &name, Some(&avatar));
            let card = crate::channel_drag::drag_card(avatar.upcast(), &name);
            crate::wobble::carry(source, drag, &card);
            if let Some(widget) = source.widget() {
                widget.add_css_class("kc-dragging");
            }
        });
        drag.connect_drag_end(|source, _, _| {
            if let Some(widget) = source.widget() {
                widget.remove_css_class("kc-dragging");
            }
        });
        row.add_controller(drag);
        row
    }

    // -- navigation ------------------------------------------------------

    /// Shows the friends page and the direct-message list.
    pub(crate) fn open_home(self: &Rc<Self>) {
        kc_core::page::show_home();
        self.with_session_mut(|session| {
            session.dm_mode = true;
            session.selected_guild = None;
            session.selected_channel = None;
            session.reply_to = None;
            session.editing = None;
        });
        self.render_all();
    }

    pub(crate) fn select_guild(self: &Rc<Self>, guild_id: Snowflake) {
        tracing::info!(guild = %guild_id, "a server opens");
        crate::autoscroll::stop();
        crate::stalls::step("noting the server", || self.note_server_opened(guild_id));
        // The web client asks for the server's voice channel statuses as it
        // opens one.
        if let Some((account, _, _)) = self.active()
            && let Some(gateway) = crate::session::gateway(account)
        {
            gateway.request_channel_info(guild_id);
        }
        let picking = std::time::Instant::now();
        let target = self.with_session_mut(|session| {
            session.dm_mode = false;
            session.selected_guild = Some(guild_id);
            session.selected_channel = None;
            first_channel(session, guild_id)
        });
        crate::stalls::mark("picking a channel", Some(picking.elapsed()));
        match target.flatten() {
            Some(channel) => self.keeping_lists(|| self.open_channel(channel)),
            None => self.render_all(),
        }
    }

    /// A channel or DM row clicked: shown selected at once, the channel
    /// opened once that has been drawn (opening a long conversation builds
    /// its messages before the window draws again).
    fn open_from_row(self: &Rc<Self>, row: &gtk::Button, channel: Channel) {
        crate::widgets::mark_selected(&self.channel_box, row);
        // Pressed, it looked open already.
        if crate::paint_watch::press_was_seen() {
            return self.open_channel(channel);
        }
        let app = self.clone();
        crate::widgets::after_next_paint(row, move || app.open_channel(channel));
    }

    /// The mouse went down on a channel's row: its messages are asked for,
    /// as the web client does (`CHANNEL_PRELOAD`), before it is let go.
    fn load_on_press(self: &Rc<Self>, row: &gtk::Button, channel: &Channel) {
        if channel.kind.is_voice() || !channel.kind.holds_messages() {
            return;
        }
        let press = gtk::GestureClick::new();
        press.set_button(gtk::gdk::BUTTON_PRIMARY);
        press.set_propagation_phase(gtk::PropagationPhase::Capture);
        let (app, id) = (Rc::downgrade(self), channel.id);
        press.connect_pressed(move |_, _, _, _| {
            if let Some(app) = app.upgrade()
                && app.with_session_mut(|session| session.fetched.insert(id)).unwrap_or(false)
            {
                app.fetch_first_page(id);
            }
        });
        row.add_controller(press);
    }

    /// Whether a server's member list can be asked for before it is opened.
    pub(crate) fn can_load_ahead(&self, guild: Snowflake) -> bool {
        self.with_session(|session| first_channel(session, guild).is_some()).unwrap_or(false)
    }

    /// Loads a server as opening it would, without opening it: the messages
    /// of the channel it opens at, and who is online. What was asked for is
    /// not asked for again when it is opened. The web client does this
    /// (`CHANNEL_PRELOAD`) for a channel the mouse is pressed on, and
    /// Vencord's MemberCount for a server the pointer is on.
    pub(crate) fn load_ahead(self: &Rc<Self>, guild: Snowflake) {
        let Some((account, _, _)) = self.active() else { return };
        let asks = self
            .with_session_mut(|session| {
                let channel = first_channel(session, guild)?;
                let fetch = channel.kind.holds_messages() && session.fetched.insert(channel.id);
                Some((channel.id, fetch, session.subscribed_guilds.insert(guild), session.subscribed.insert(channel.id)))
            })
            .flatten();
        let Some((channel, fetch, subscribe_guild, subscribe_members)) = asks else { return };
        if fetch {
            self.fetch_first_page(channel);
        }
        if let Some(gateway) = crate::session::gateway(account) {
            if subscribe_guild {
                gateway.subscribe_guild(guild);
            }
            if subscribe_members {
                gateway.subscribe_member_list(guild, channel);
            }
        }
    }

    /// Asks for the newest messages of a channel not opened before.
    pub(crate) fn fetch_first_page(self: &Rc<Self>, channel: Snowflake) {
        let Some((account, http, store)) = self.active() else { return };
        self.with_session_mut(|session| {
            let history = session.history.entry(channel).or_default();
            history.loading = true;
            history.failed = false;
        });
        if let Some(message) = self.left_at(channel) {
            return self.fetch_place(channel, message);
        }
        let limit = crate::chat::initial_page(self.window.height());
        let _ = self.cmd_tx.try_send(Command::FetchHistory { account, http, store, channel, limit });
    }

    pub(crate) fn open_channel(self: &Rc<Self>, channel: Channel) {
        if channel.guild_id.is_none() {
            // Found: the lists are whole again.
            self.end_searches();
        }
        let Some((active, http, _)) = self.active() else {
            return;
        };
        let filled = crate::paint_watch::channel_opens(&self.window, channel.id);
        crate::autoscroll::stop();
        self.withdraw_channel_notification(active, channel.id);
        // Left and come back to, it has been seen.
        if self.with_session(|session| session.selected_channel != Some(channel.id)).unwrap_or(true) {
            crate::stalls::step("what was new", || self.leave_unread());
        }
        crate::stalls::step("what is new", || self.note_unread(channel.id));
        kc_core::page::show_channel(channel.guild_id, channel.id);
        // Opening a DM, the web client asks whether a call is going on in it.
        if channel.is_private()
            && self.with_session(|session| session.selected_channel != Some(channel.id)).unwrap_or(true)
            && let Some(gateway) = crate::session::gateway(active)
        {
            if self.with_session(|session| session.store.write(|state| state.ask_for_call(channel.id))) == Some(true) {
                gateway.call_connect(channel.id);
            }
            // ...and, for a one-to-one DM, the other person's profile (twice:
            // plain, then for the DM's side panel), badges and note.
            if let Some(recipient) = channel.dm_recipient().map(|user| user.id) {
                let http = http.clone();
                self.spawn(async move { http.open_dm_profiles(recipient).await.ok() }, |_, _| {});
            }
        }
        // A voice channel's chat counts as open while it shows beside the
        // call.
        let is_voice_only =
            channel.kind.is_voice() && !channel.kind.is_text() && !self.side_chat.get();
        let no_messages = is_voice_only || !channel.kind.holds_messages();
        let (fetch, subscribe_guild, subscribe_members) = self
            .with_session_mut(|session| {
                let already_selected = session.selected_channel == Some(channel.id);
                session.selected_channel = Some(channel.id);
                session.visit(channel.id);
                if !already_selected {
                    session.last_typing = None;
                    session.reply_to = None;
                    session.editing = None;
                }
                if channel.is_private() {
                    session.dm_mode = true;
                    session.selected_guild = None;
                } else {
                    session.dm_mode = false;
                    if let Some(guild_id) = channel.guild_id {
                        session.selected_guild = Some(guild_id);
                        session.last_channel.insert(guild_id, channel.id);
                    }
                }
                let fetch = !no_messages && session.fetched.insert(channel.id);
                // A server's typing, activities and threads once per session,
                // not again for each of its channels; a member list only
                // while it shows.
                let subscribe_guild = channel
                    .guild_id
                    .is_some_and(|guild| session.subscribed_guilds.insert(guild));
                let subscribe_members = channel.guild_id.is_some()
                    && !is_voice_only
                    && self.show_members.get()
                    && session.subscribed.insert(channel.id);
                (fetch, subscribe_guild, subscribe_members)
            })
            .unwrap_or((false, false, false));

        if fetch {
            self.fetch_first_page(channel.id);
        }
        // After the messages are asked for, as the web client orders them.
        if let Some(guild_id) = channel.guild_id
            && let Some(gateway) = crate::session::gateway(active)
        {
            if subscribe_guild {
                gateway.subscribe_guild(guild_id);
            }
            if subscribe_members {
                gateway.subscribe_member_list(guild_id, channel.id);
            }
        }
        self.render_opened();
        self.show_opened();
        if !no_messages {
            // Where they are loaded already; else when they come.
            self.look_ahead(channel.id);
            // Behind a call, nothing is read.
            if !self.call_over_chat(channel.id) {
                self.ack_channel(channel.id);
            }
            self.composer.grab_focus();
        } else if channel.kind.is_forum() {
            self.ack_channel(channel.id);
        }
        filled();
    }

    /// Subscribes to the open server channel's member list, once the list
    /// shows (it was hidden when the channel opened).
    pub(crate) fn subscribe_member_list(self: &Rc<Self>) {
        if !self.show_members.get() {
            return;
        }
        let Some((account, _, _)) = self.active() else {
            return;
        };
        let target = self
            .with_session_mut(|session| {
                let channel = session.selected_channel?;
                let guild = session.store.read(|state| state.channels.get(&channel)?.guild_id)?;
                session.subscribed.insert(channel).then_some((guild, channel))
            })
            .flatten();
        if let Some((guild, channel)) = target
            && let Some(gateway) = crate::session::gateway(account)
        {
            gateway.subscribe_member_list(guild, channel);
        }
    }

    /// A new gateway session (READY, not a resume) starts with no
    /// subscriptions: the open server's comes back at once (with its member
    /// list while that shows), the others when they are opened again. The
    /// launch's first READY finds none to restore.
    pub(crate) fn resubscribe_after_ready(self: &Rc<Self>, account: AccountId) {
        let Some(gateway) = crate::session::gateway(account) else {
            return;
        };
        let members_shown = self.show_members.get()
            && self.active().is_some_and(|(active, _, _)| active == account);
        self.with_account_session_mut(account, |session| {
            let had_any = !session.subscribed_guilds.is_empty() || !session.subscribed.is_empty();
            session.subscribed_guilds.clear();
            session.subscribed.clear();
            session.member_ranges.clear();
            if !had_any || session.dm_mode {
                return;
            }
            let Some(channel) = session.selected_channel else {
                return;
            };
            let Some(guild) = session.store.read(|state| state.channels.get(&channel)?.guild_id) else {
                return;
            };
            gateway.subscribe_guild(guild);
            session.subscribed_guilds.insert(guild);
            if members_shown {
                gateway.subscribe_member_list(guild, channel);
                session.subscribed.insert(channel);
            }
        });
    }

    /// Marks the open channel read up to its newest message: at once here,
    /// and on Discord at once too, unless an ack of it went out less than
    /// [`ACK_DELAY`] ago (messages arriving while it is open), when the
    /// newest one read goes out as that time runs out.
    pub(crate) fn ack_channel(self: &Rc<Self>, channel: Snowflake) {
        let Some((account, http, store)) = self.active() else {
            return;
        };
        let newest = store.read(|state| {
            unread(state, channel)
                .then(|| state.last_message_id(channel))
                .flatten()
        });
        let Some(message_id) = newest else {
            return;
        };
        store.mark_read(channel, message_id);
        self.queue_sidebar();

        let key = (account, channel);
        let wait = ACKS.with_borrow(|acks| match acks.get(&key) {
            None => Some(Duration::ZERO),
            Some(slot) if slot.waiting.is_some() => None,
            Some(slot) => Some(ACK_DELAY.saturating_sub(slot.sent_at.elapsed())),
        });
        match wait {
            // One is already waiting; it sends what is read by then.
            None => {}
            Some(wait) if wait.is_zero() => self.send_ack(key, http, message_id),
            Some(wait) => {
                let app = Rc::downgrade(self);
                let timer = glib::timeout_add_local_once(wait, move || {
                    let sent = ACKS.with_borrow_mut(|acks| {
                        acks.get_mut(&key).map(|slot| {
                            slot.waiting = None;
                            slot.sent
                        })
                    });
                    // What was read while the channel was open, never
                    // messages that came after leaving it.
                    let read = store.read(|state| {
                        state.read_states.get(&channel).and_then(|read| read.last_message_id)
                    });
                    if let (Some(app), Some(read)) = (app.upgrade(), read)
                        && Some(read) > sent
                    {
                        app.send_ack(key, http, read);
                    }
                });
                ACKS.with_borrow_mut(|acks| {
                    if let Some(slot) = acks.get_mut(&key) {
                        slot.waiting = Some(timer);
                    }
                });
            }
        }
    }

    fn send_ack(
        &self,
        (account, channel): (AccountId, Snowflake),
        http: kc_http::HttpClient,
        message_id: Snowflake,
    ) {
        ACKS.with_borrow_mut(|acks| {
            let slot = acks.entry((account, channel)).or_insert(AckSlot {
                sent_at: std::time::Instant::now(),
                sent: message_id,
                waiting: None,
            });
            slot.sent_at = std::time::Instant::now();
            slot.sent = message_id;
        });
        let _ = self.cmd_tx.try_send(Command::Ack {
            http,
            channel,
            message_id,
        });
    }

    /// Marks a channel read up to its newest message, locally and on
    /// Discord, at once (the user asked to: "Mark As Read").
    pub(crate) fn ack_channel_now(self: &Rc<Self>, channel: Snowflake) {
        let Some((account, http, store)) = self.active() else {
            return;
        };
        let (newest, needed) =
            store.read(|state| (state.last_message_id(channel), unread(state, channel)));
        let (Some(message_id), true) = (newest, needed) else {
            return;
        };
        store.mark_read(channel, message_id);
        self.send_ack((account, channel), http, message_id);
        self.queue_sidebar();
    }

    /// Whether the active account has unread messages or mentions in
    /// `channel`.
    pub(crate) fn channel_unread(&self, channel: Snowflake) -> bool {
        self.with_session(|session| session.store.read(|state| unread(state, channel)))
            .unwrap_or(false)
    }

    /// Ids of the channels currently listed in the sidebar, in order.
    pub(crate) fn visible_channel_ids(&self) -> Vec<Snowflake> {
        let show_hidden = self.show_hidden_channels();
        self.with_session(|session| {
            session.store.read(|state| match session.selected_guild {
                Some(guild_id) if !session.dm_mode => {
                    let collapsed: &HashSet<Snowflake> = &session.collapsed;
                    let open: Vec<Snowflake> = session.selected_channel.into_iter().collect();
                    let sections = if show_hidden {
                        state.channel_tree(guild_id)
                    } else {
                        state.channel_list(guild_id, &open)
                    };
                    sections
                        .into_iter()
                        .filter(|section| {
                            section
                                .category
                                .as_ref()
                                .is_none_or(|category| !collapsed.contains(&category.id))
                        })
                        .flat_map(|section| section.channels)
                        .filter(|channel| channel.kind.is_text() && !channel.kind.is_voice())
                        .map(|channel| channel.id)
                        .collect()
                }
                _ => state
                    .dm_channels()
                    .iter()
                    .map(|channel| channel.id)
                    .collect(),
            })
        })
        .unwrap_or_default()
    }
}

/// Whether a channel has messages or mentions the account has not read.
fn unread(state: &kc_state::State, channel: Snowflake) -> bool {
    let newest = state.last_message_id(channel);
    let read = state
        .read_states
        .get(&channel)
        .and_then(|read| read.last_message_id);
    newest.is_some() && (read < newest || state.mention_count(channel) > 0)
}

/// The small symbol in front of a channel name.
pub(crate) fn channel_glyph(channel: &Channel) -> gtk::Widget {
    let icon = match channel.kind {
        ChannelType::GuildVoice => Some("audio-volume-high-symbolic"),
        ChannelType::GuildStageVoice => Some("audio-input-microphone-symbolic"),
        ChannelType::GuildForum | ChannelType::GuildMedia => Some("view-list-symbolic"),
        kind if kind.is_thread() => Some("mail-reply-sender-symbolic"),
        _ => None,
    };
    match icon {
        Some(icon) => {
            let image = gtk::Image::from_icon_name(icon);
            image.set_pixel_size(16);
            image.add_css_class("dim-label");
            image.upcast()
        }
        None => {
            let text = match channel.kind {
                ChannelType::GuildAnnouncement => "📣",
                _ => "#",
            };
            let glyph = gtk::Label::new(Some(text));
            glyph.add_css_class("dim-label");
            glyph.set_width_request(16);
            glyph.upcast()
        }
    }
}

/// A mention or request count at the end of a row, centred on it (the
/// plain badge sits in a corner, as on the server icons).
fn row_badge(count: u32) -> gtk::Label {
    let badge = badge(count);
    badge.set_valign(gtk::Align::Center);
    badge
}
