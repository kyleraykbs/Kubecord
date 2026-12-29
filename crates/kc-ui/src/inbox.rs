//! The inbox, with Discord's two tabs.
//!
//! Unreads: the channels with messages you haven't read, newest first, each
//! with Jump and Mark as Read. Their unread messages show when Kubecord has
//! them already; otherwise Show Messages fetches the channel's first page,
//! the same request as opening the channel.
//!
//! Mentions: recent messages that mention you, filtered by server, by
//! whether that server notifies you, and by kind of mention. As the web
//! client asks for them: `GET /users/@me/mentions` 25 at a time (`before`,
//! `guild_id`, `roles`, `everyone`); `DELETE /users/@me/mentions/{id}` takes
//! one out. Only fetched when the tab is shown or its filters change.
//!
//! "Mark All as Read" reads every server and DM and clears the mentions.
//! Discord has no way to clear them all (its own clients take them out one by
//! one), so those up to then are left out here, on this computer only.
//!
//! The tab in use is kept in the settings proto (`InboxSettings`), saved a
//! few seconds after a switch as the web client does (capture `07-search`),
//! and the inbox opens on it.

use std::cell::{Cell, RefCell};
use std::collections::HashSet;
use std::rc::Rc;
use std::time::Duration;

use gtk::prelude::*;

use kc_core::Snowflake;
use kc_state::settings_proto::InboxTab;
use kc_state::{Message, State};

use crate::mutes::Muted;
use crate::shell::AppState;
use crate::video_setup::spawn_local;
use crate::widgets::{clear_box, empty_state, label, paragraph};

/// At most this many pages are fetched to fill one view when a filter
/// that Discord can't apply (notifications) hides most of a page.
const MAX_PAGES: usize = 4;
/// Enough mentions shown to stop fetching more pages.
const ENOUGH: usize = 10;
/// Unread channels listed at most.
const MAX_UNREAD_CHANNELS: usize = 30;
/// Unread messages shown at most in one channel's card.
const MAX_UNREAD_MESSAGES: usize = 5;
/// How long after a tab switch the tab is saved. The web client saved it
/// about 6 s after switching (capture `07-search`).
const SAVE_TAB_AFTER: Duration = Duration::from_secs(5);

/// Which servers' mentions are shown, by whether they notify you.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum Notified {
    #[default]
    Any,
    /// Servers that notify you: not muted, not set to Nothing.
    On,
    /// Muted servers, or ones set to Nothing.
    Off,
}

/// The inbox's filters.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Filters {
    /// One server, or all of them (and DMs).
    pub guild: Option<Snowflake>,
    pub notified: Notified,
    pub roles: bool,
    pub everyone: bool,
}

impl Default for Filters {
    fn default() -> Self {
        Self {
            guild: None,
            notified: Notified::Any,
            roles: true,
            everyone: true,
        }
    }
}

thread_local! {
    /// The filters, kept between openings.
    static FILTERS: RefCell<Filters> = RefCell::new(Filters::default());
    /// A tab save waiting out [`SAVE_TAB_AFTER`]; a newer switch replaces it.
    static PENDING_TAB_SAVE: RefCell<Option<gtk::glib::SourceId>> = const { RefCell::new(None) };
    /// The tab last saved this session (the settings proto's until then).
    static SAVED_TAB: Cell<Option<InboxTab>> = const { Cell::new(None) };
}

/// A section's heading in the filter popover.
fn heading(text: &str) -> gtk::Label {
    let heading = label(text, &["caption-heading", "dim-label"]);
    heading.set_xalign(0.0);
    heading
}

/// Whether a server notifies you: not muted, and not set to Nothing (its
/// own default when you haven't chosen).
pub(crate) fn guild_notifies(state: &State, guild_id: Snowflake) -> bool {
    if state.guild_muted(guild_id) {
        return false;
    }
    let level = state
        .guild_settings
        .get(&Some(guild_id))
        .map_or(3, |settings| settings.message_notifications);
    let level = if level == 3 {
        state
            .guilds
            .get(&guild_id)
            .and_then(|guild| guild.default_message_notifications)
            .unwrap_or(0)
    } else {
        level
    };
    level != 2
}

/// Whether a mention passes the filters Discord can't apply.
fn shown(state: &State, filters: &Filters, message: &Message) -> bool {
    let guild = message
        .guild_id
        .or_else(|| state.channels.get(&message.channel_id).and_then(|channel| channel.guild_id));
    match (filters.notified, guild) {
        (Notified::Any, _) => true,
        // DMs always notify.
        (Notified::On, None) => true,
        (Notified::Off, None) => false,
        (Notified::On, Some(guild)) => guild_notifies(state, guild),
        (Notified::Off, Some(guild)) => !guild_notifies(state, guild),
    }
}

/// Makes one card, when its turn comes. None: it is not wanted any more.
type Card = Box<dyn FnOnce(&Rc<Inbox>) -> Option<Made>>;

/// A card, and what goes into it when its turn comes: its messages, each of
/// which may be as large as a frame allows.
struct Made {
    card: gtk::Widget,
    rest: Vec<Box<dyn FnOnce()>>,
}

fn caught_up() -> impl IsA<gtk::Widget> {
    empty_state("mail-inbox-symbolic", "All Caught Up", "Nothing unread.")
}

/// Nothing to show: there is nothing (`done`), or not in what was fetched.
fn no_mentions(done: bool) -> impl IsA<gtk::Widget> {
    empty_state(
        "mail-inbox-symbolic",
        if done { "No Mentions" } else { "None Here Yet" },
        if done { "Nothing mentions you with these filters." } else { "Load more to look further back." },
    )
}

/// An unread channel's card is named this and the channel's id.
const CARD: &str = "inbox-";

/// Up to where each account's mentions were cleared, in `inbox.json`.
mod cleared {
    use std::cell::RefCell;
    use std::collections::HashMap;

    use kc_app::session::AccountId;
    use kc_core::Snowflake;
    use kc_core::paths::{config_dir, ensure_dir};

    const FILE: &str = "inbox.json";

    #[derive(Default, serde::Serialize, serde::Deserialize)]
    #[serde(default)]
    struct Kept {
        mentions_cleared: HashMap<AccountId, u64>,
    }

    thread_local! {
        static KEPT: RefCell<Option<Kept>> = const { RefCell::new(None) };
    }

    fn with<T>(use_it: impl FnOnce(&mut Kept) -> T) -> T {
        KEPT.with_borrow_mut(|kept| {
            use_it(kept.get_or_insert_with(|| {
                let text = config_dir().ok().and_then(|dir| std::fs::read_to_string(dir.join(FILE)).ok());
                text.and_then(|text| serde_json::from_str(&text).ok()).unwrap_or_default()
            }))
        })
    }

    pub(super) fn get(account: AccountId) -> Option<Snowflake> {
        with(|kept| kept.mentions_cleared.get(&account).copied().map(Snowflake))
    }

    pub(super) fn set(account: AccountId, up_to: Option<Snowflake>) {
        let text = with(|kept| {
            match up_to {
                Some(up_to) => kept.mentions_cleared.insert(account, up_to.get()),
                None => kept.mentions_cleared.remove(&account),
            };
            serde_json::to_string(kept)
        });
        let saved = text.map_err(|error| error.to_string()).and_then(|text| {
            let dir = config_dir().map_err(|error| error.to_string())?;
            ensure_dir(&dir).map_err(|error| error.to_string())?;
            std::fs::write(dir.join(FILE), text).map_err(|error| error.to_string())
        });
        if let Err(error) = saved {
            tracing::warn!(error, "could not keep where mentions were cleared");
        }
    }
}

/// Its size inside with text of the usual size, and what making cards may take of a frame.
const SIZE: (i32, i32) = (468, 568);
const CARDS_BUDGET: std::time::Duration = std::time::Duration::from_millis(5);

/// The inbox while open.
struct Inbox {
    /// The Unreads tab's cards.
    unreads: gtk::Box,
    /// Channels marked read here, gone from the list before the store knows.
    marked_read: RefCell<HashSet<Snowflake>>,
    /// Mentions have been asked for since opening.
    mentions_loaded: Cell<bool>,
    list: gtk::Box,
    more: gtk::Button,
    popover: gtk::Popover,
    /// What has been fetched for the filters in force, newest first.
    fetched: RefCell<Vec<Message>>,
    /// Discord has no older ones.
    done: RefCell<bool>,
    /// Counts the times a tab was drawn: cards still to come of one before
    /// are dropped.
    filling: Cell<u64>,
    /// Bumped when the filters change, so a late answer is dropped.
    generation: RefCell<u64>,
}

impl AppState {
    /// Opens the inbox under its header button, on the tab last used.
    pub(crate) fn show_inbox(self: &Rc<Self>) {
        let popover = gtk::Popover::new();
        popover.set_parent(&self.inbox_button);
        popover.set_position(gtk::PositionType::Bottom);
        // The arrow's height would be empty above it.
        popover.set_has_arrow(false);
        popover.add_css_class("kc-inbox");
        let content = gtk::Box::new(gtk::Orientation::Vertical, 6);

        // One row: the tabs, and what can be done.
        let header = gtk::Box::new(gtk::Orientation::Horizontal, 2);
        let stack = gtk::Stack::new();
        stack.set_vexpand(true);
        let switcher = gtk::StackSwitcher::new();
        switcher.set_stack(Some(&stack));
        switcher.set_hexpand(true);
        switcher.set_halign(gtk::Align::Start);
        switcher.add_css_class("kc-inbox-tabs");
        header.append(&switcher);
        let read_all = gtk::Button::new();
        let row = gtk::Box::new(gtk::Orientation::Horizontal, 6);
        row.append(&gtk::Image::from_icon_name(crate::widgets::first_icon(&["kc-read-all-symbolic", "object-select-symbolic"])));
        row.append(&gtk::Label::new(Some("Mark All as Read")));
        read_all.set_child(Some(&row));
        read_all.add_css_class("flat");
        read_all.set_tooltip_text(Some("Marks every server and DM read, and clears your mentions"));
        header.append(&read_all);
        let filter = gtk::MenuButton::new();
        filter.set_icon_name(crate::widgets::first_icon(&["funnel-symbolic", "filter-symbolic", "view-more-symbolic"]));
        filter.set_tooltip_text(Some("Filter"));
        filter.set_has_frame(false);
        header.append(&filter);
        // As high without the button, which only Mentions has.
        header.set_height_request(34);
        content.append(&header);

        // Unreads.
        let unreads = gtk::Box::new(gtk::Orientation::Vertical, 8);
        let unreads_scroll = gtk::ScrolledWindow::new();
        crate::smooth_scroll::attach(&unreads_scroll);
        unreads_scroll.set_hscrollbar_policy(gtk::PolicyType::External);
        unreads_scroll.set_vexpand(true);
        unreads_scroll.set_child(Some(&unreads));
        stack.add_titled(&unreads_scroll, Some("unreads"), "Unreads");

        // Mentions.
        let mentions = gtk::Box::new(gtk::Orientation::Vertical, 8);
        let summary = label("", &["caption", "dim-label"]);
        summary.set_xalign(0.0);
        mentions.append(&summary);
        let list = gtk::Box::new(gtk::Orientation::Vertical, 8);
        let more = gtk::Button::with_label("Load More");
        more.add_css_class("flat");
        more.set_visible(false);
        let column = gtk::Box::new(gtk::Orientation::Vertical, 8);
        column.append(&list);
        column.append(&more);
        let scroll = gtk::ScrolledWindow::new();
        crate::smooth_scroll::attach(&scroll);
        scroll.set_hscrollbar_policy(gtk::PolicyType::External);
        scroll.set_vexpand(true);
        scroll.set_child(Some(&column));
        mentions.append(&scroll);
        stack.add_titled(&mentions, Some("mentions"), "Mentions");

        content.append(&stack);
        // As large as this whatever comes into it: when it grew with its
        // cards its window moved, seen on Windows as a jump.
        let room = gtk::Box::new(gtk::Orientation::Vertical, 0);
        let fixed = gtk::Overlay::new();
        fixed.set_child(Some(&room));
        fixed.add_overlay(&content);
        popover.set_child(Some(&fixed));
        // Larger with larger text, and never too narrow for its first row
        // (with the filter, which only Mentions has).
        let larger = crate::interface_size::text_scale();
        let (_, row, _, _) = header.measure(gtk::Orientation::Horizontal, -1);
        let wide = ((f64::from(SIZE.0) * larger) as i32).max(row);
        let tall = ((f64::from(SIZE.1) * larger) as i32).min(self.window.height() - 100).max(SIZE.1);
        room.set_size_request(wide, tall);

        let inbox = Rc::new(Inbox {
            filling: Cell::new(0),
            unreads,
            marked_read: RefCell::default(),
            mentions_loaded: Cell::new(false),
            list,
            more: more.clone(),
            popover: popover.clone(),
            fetched: RefCell::default(),
            done: RefCell::new(false),
            generation: RefCell::new(0),
        });
        // Its cards are let go of a few each frame: together they held the
        // window as it closed.
        let kept = Rc::downgrade(&inbox);
        popover.connect_closed(move |popover| {
            if let Some(inbox) = kept.upgrade() {
                let mut cards = Vec::new();
                for list in [&inbox.unreads, &inbox.list] {
                    while let Some(card) = list.first_child() {
                        list.remove(&card);
                        cards.push(card);
                    }
                }
                crate::widgets::drop_later(cards);
            }
            popover.unparent();
        });
        // Weakly, as the cards' buttons do: what is in the inbox must not keep
        // it. Its tabs do, as long as it is open.
        let app = self.clone();
        let target = Rc::downgrade(&inbox);
        more.connect_clicked(move |_| {
            if let Some(inbox) = target.upgrade() {
                app.load_mentions(&inbox, false);
            }
        });

        let (app, target) = (self.clone(), Rc::downgrade(&inbox));
        read_all.connect_clicked(move |_| {
            let Some(inbox) = target.upgrade() else { return };
            app.mark_everything_read();
            if let Some((account, ..)) = app.active() {
                let now = Snowflake::from_unix_millis(kc_state::time::unix_millis_now(), 0);
                cleared::set(account, Some(now));
            }
            // Whatever was still coming into either list is dropped.
            inbox.filling.set(inbox.filling.get() + 1);
            *inbox.generation.borrow_mut() += 1;
            inbox.fetched.borrow_mut().clear();
            *inbox.done.borrow_mut() = true;
            inbox.mentions_loaded.set(true);
            clear_box(&inbox.unreads);
            inbox.unreads.append(&caught_up());
            clear_box(&inbox.list);
            app.show_no_mentions(&inbox);
            inbox.more.set_visible(false);
        });

        // The filters, in a popover of their own (Mentions only).
        let refresh: Rc<dyn Fn()> = {
            let (app, inbox, summary) = (self.clone(), inbox.clone(), summary.clone());
            Rc::new(move || {
                summary.set_text(&app.inbox_summary());
                inbox.mentions_loaded.set(true);
                app.load_mentions(&inbox, true);
            })
        };
        let app = Rc::downgrade(self);
        crate::leaks::menu_when_opened(&filter, move || Some(app.upgrade()?.inbox_filters(refresh.clone())));
        summary.set_text(&self.inbox_summary());

        // Open on the tab last used: Mentions when that's what was saved,
        // Unreads otherwise (Discord's own tabs Kubecord lacks included).
        let saved = self.saved_inbox_tab();
        let start = if saved == Some(InboxTab::Mentions) { "mentions" } else { "unreads" };
        let show = {
            let (app, inbox, filter) = (self.clone(), inbox.clone(), filter.clone());
            move |page: &str| {
                let on_mentions = page == "mentions";
                filter.set_visible(on_mentions);
                if on_mentions {
                    if !inbox.mentions_loaded.replace(true) {
                        app.load_mentions(&inbox, true);
                    }
                } else {
                    app.render_unreads(&inbox);
                }
            }
        };
        stack.set_visible_child_name(start);
        if std::env::var_os("KUBECORD_DEMO").is_some() {
            popover.set_autohide(false);
        }
        // Open first, with a spinner; what is in it comes after.
        popover.popup();
        show(start);
        {
            let app = self.clone();
            stack.connect_visible_child_name_notify(move |stack| {
                let page = stack.visible_child_name().map(|name| name.to_string()).unwrap_or_default();
                show(&page);
                app.save_inbox_tab_soon(if page == "mentions" { InboxTab::Mentions } else { InboxTab::Unreads });
            });
        }

    }

    /// The tab saved this session, else the one the settings proto holds.
    fn saved_inbox_tab(&self) -> Option<InboxTab> {
        SAVED_TAB.get().or_else(|| {
            self.with_session(|session| session.store.read(|state| state.inbox_tab)).flatten()
        })
    }

    /// Saves `tab` after [`SAVE_TAB_AFTER`], if it is still the tab then and
    /// isn't the one saved already.
    fn save_inbox_tab_soon(self: &Rc<Self>, tab: InboxTab) {
        if let Some(pending) = PENDING_TAB_SAVE.with_borrow_mut(Option::take) {
            pending.remove();
        }
        let app = self.clone();
        let source = gtk::glib::timeout_add_local_once(SAVE_TAB_AFTER, move || {
            PENDING_TAB_SAVE.with_borrow_mut(|pending| *pending = None);
            if app.saved_inbox_tab() == Some(tab) {
                return;
            }
            let Some((_, http, _)) = app.active() else {
                return;
            };
            SAVED_TAB.set(Some(tab));
            spawn_local(&app, async move { http.set_inbox_tab(tab).await }, |_, result| {
                if let Err(error) = result {
                    tracing::debug!(%error, "could not save the inbox tab");
                }
            });
        });
        PENDING_TAB_SAVE.with_borrow_mut(|pending| *pending = Some(source));
    }

    /// The unread channels, newest first: unread and not muted (nor their
    /// server), or with a mention, minus any marked read here.
    fn unread_channels(&self, inbox: &Inbox, state: &State) -> Vec<Snowflake> {
        let marked = inbox.marked_read.borrow();
        let mut channels: Vec<(Snowflake, Snowflake)> = state
            .channels
            .values()
            .filter(|channel| !marked.contains(&channel.id) && state.unread_in_inbox(channel.id))
            .filter_map(|channel| Some((state.last_message_id(channel.id)?, channel.id)))
            .collect();
        channels.sort_unstable_by(|a, b| b.cmp(a));
        channels.into_iter().take(MAX_UNREAD_CHANNELS).map(|(_, id)| id).collect()
    }

    /// Draws the Unreads tab: its cards come a few each frame.
    fn render_unreads(self: &Rc<Self>, inbox: &Rc<Inbox>) {
        let app = self.clone();
        self.fill(inbox, &inbox.unreads.clone(), move |inbox| {
            let Some((_, _, store)) = app.active() else { return Vec::new() };
            let channels = store.read(|state| app.unread_channels(inbox, state));
            if channels.is_empty() {
                inbox.unreads.append(&caught_up());
            }
            let make = |channel: Snowflake| -> Card {
                let (app, store) = (app.clone(), store.clone());
                // Its server may have been muted, or it was read, since.
                Box::new(move |inbox| {
                    store.read(|state| state.unread_in_inbox(channel).then(|| app.unread_card(inbox, channel, state)))
                })
            };
            channels.into_iter().map(make).collect()
        });
    }

    /// Puts a spinner into `list`, and once that is on the screen the cards
    /// `cards` tells of in its place, a few each frame, and only as far as the
    /// reader is: each card made has the whole inbox laid out again.
    fn fill(self: &Rc<Self>, inbox: &Rc<Inbox>, list: &gtk::Box, cards: impl FnOnce(&Rc<Inbox>) -> Vec<Card> + 'static) {
        clear_box(list);
        let loader = crate::widgets::list_loader();
        list.append(&loader);
        let number = inbox.filling.get() + 1;
        inbox.filling.set(number);
        let (inbox, list) = (Rc::downgrade(inbox), list.clone());
        // Another drawing took over, or it was closed.
        let still = move || inbox.upgrade().filter(|inbox| inbox.filling.get() == number && inbox.popover.is_visible());
        let Some(popover) = still().map(|inbox| inbox.popover.clone()) else { return };
        crate::widgets::after_next_paint(&popover, move || {
            gtk::glib::spawn_future_local(async move {
                let Some(mut cards) = still().map(|inbox| cards(&inbox).into_iter()) else { return };
                let mut rest: std::vec::IntoIter<Box<dyn FnOnce()>> = Vec::new().into_iter();
                loop {
                    {
                        let Some(inbox) = still() else { return };
                        let turn = crate::frame_share::turn(CARDS_BUDGET);
                        while !turn.is_over() {
                            if let Some(more) = rest.next() {
                                more();
                                continue;
                            }
                            let Some(make) = cards.next() else {
                                list.remove(&loader);
                                return;
                            };
                            let Some(made) = make(&inbox) else { continue };
                            made.card.insert_before(&list, Some(&loader));
                            rest = made.rest.into_iter();
                        }
                    }
                    crate::widgets::next_paint(&list).await;
                    let scroll = list.ancestor(gtk::ScrolledWindow::static_type()).and_downcast::<gtk::ScrolledWindow>();
                    if let Some(scroll) = scroll {
                        // Not turning meanwhile, out of sight: that has every
                        // frame drawn.
                        loader.set_visible(false);
                        crate::widgets::end_is_near(&scroll).await;
                        loader.set_visible(true);
                    }
                }
            });
        });
    }

    /// One unread channel: where it is, Jump and Mark as Read, and its
    /// unread messages (or Show Messages when Kubecord has none of them).
    fn unread_card(self: &Rc<Self>, inbox: &Rc<Inbox>, channel_id: Snowflake, state: &State) -> Made {
        let mut rest: Vec<Box<dyn FnOnce()>> = Vec::new();
        let channel = state.channels.get(&channel_id);
        let guild = channel.and_then(|channel| channel.guild_id);
        let card = gtk::Box::new(gtk::Orientation::Vertical, 0);
        card.add_css_class("card");
        card.set_widget_name(&format!("{CARD}{channel_id}"));
        let top = gtk::Box::new(gtk::Orientation::Horizontal, 6);
        top.set_margin_top(2);
        top.set_margin_start(10);
        top.set_margin_end(2);
        let place = match (channel, guild.and_then(|guild| state.guilds.get(&guild))) {
            (Some(channel), Some(guild)) => format!("#{} · {}", state.channel_title(channel), guild.name),
            (Some(channel), None) => state.channel_title(channel),
            _ => "Unknown channel".to_owned(),
        };
        let heading = label(&place, &["caption-heading"]);
        heading.set_xalign(0.0);
        heading.set_hexpand(true);
        heading.set_ellipsize(gtk::pango::EllipsizeMode::End);
        top.append(&heading);
        let mentions = state.mention_count(channel_id);
        if mentions > 0 {
            let badge = label(&mentions.to_string(), &["kc-badge"]);
            badge.set_valign(gtk::Align::Center);
            top.append(&badge);
        }

        let read_up_to = state.read_states.get(&channel_id).and_then(|read| read.last_message_id);
        let unread: Vec<Message> = state
            .messages(channel_id)
            .into_iter()
            .filter(|message| read_up_to.is_none_or(|read| message.id > read))
            .collect();
        let first_unread = unread.first().map(|message| message.id);

        let jump = gtk::Button::with_label("Jump");
        jump.add_css_class("flat");
        {
            let (app, popover) = (self.clone(), inbox.popover.clone());
            jump.connect_clicked(move |_| {
                popover.popdown();
                match first_unread {
                    Some(message) => app.jump_to_result(channel_id, message),
                    None => {
                        let channel = app
                            .active()
                            .and_then(|(_, _, store)| store.read(|state| state.channels.get(&channel_id).cloned()));
                        if let Some(channel) = channel {
                            app.open_channel(channel);
                        }
                    }
                }
            });
        }
        top.append(&jump);
        let owner = match guild.and_then(|guild| state.guilds.get(&guild)) {
            Some(guild) => guild.name.clone(),
            None => place.clone(),
        };
        top.append(&self.card_mute(inbox, channel_id, guild, &owner));
        let read = gtk::Button::from_icon_name("object-select-symbolic");
        read.add_css_class("flat");
        read.set_tooltip_text(Some("Mark as Read"));
        {
            let (app, target, gone) = (self.clone(), Rc::downgrade(inbox), card.downgrade());
            read.connect_clicked(move |_| {
                let Some(target) = target.upgrade() else { return };
                app.ack_channel_now(channel_id);
                target.marked_read.borrow_mut().insert(channel_id);
                // Only this card goes: the others stay where they are.
                if let Some(card) = gone.upgrade() {
                    target.unreads.remove(&card);
                }
                if target.unreads.first_child().is_none() {
                    target.unreads.append(&caught_up());
                }
            });
        }
        top.append(&read);
        card.append(&top);

        let body = gtk::Box::new(gtk::Orientation::Vertical, 4);
        body.set_margin_bottom(8);
        body.set_margin_start(10);
        body.set_margin_end(10);
        if unread.is_empty() {
            let show = gtk::Button::with_label("Show Messages");
            show.add_css_class("flat");
            show.set_halign(gtk::Align::Start);
            let (app, target, place) = (self.clone(), Rc::downgrade(inbox), card.downgrade());
            show.connect_clicked(move |button| {
                let Some(target) = target.upgrade() else { return };
                button.set_sensitive(false);
                app.fetch_unread_messages(&target, channel_id, place.clone());
            });
            body.append(&show);
        } else {
            let skip = unread.len().saturating_sub(MAX_UNREAD_MESSAGES);
            if skip > 0 {
                let older = label(&format!("{skip} earlier unread messages"), &["caption", "dim-label"]);
                older.set_xalign(0.0);
                body.append(&older);
            }
            let mut before: Option<Message> = None;
            for message in unread.into_iter().skip(skip) {
                // As in the chat: one name and picture for a few in a row.
                let headed = before.as_ref().is_none_or(|before| !crate::chat::continues(before, &message));
                before = Some(message.clone());
                let (app, body) = (self.clone(), body.clone());
                rest.push(Box::new(move || {
                    if let Some((_, _, store)) = app.active() {
                        store.read(|state| body.append(&app.message_body(&message, headed, guild, state)));
                    }
                }));
            }
        }
        card.append(&body);
        Made { card: card.upcast(), rest }
    }

    /// Fetches a channel's first page, as opening the channel does, so its
    /// card can show the unread messages, then makes that card anew.
    fn fetch_unread_messages(self: &Rc<Self>, inbox: &Rc<Inbox>, channel_id: Snowflake, old: gtk::glib::WeakRef<gtk::Box>) {
        let Some((_, http, store)) = self.active() else {
            return;
        };
        let inbox = inbox.clone();
        spawn_local(
            self,
            async move { http.messages(channel_id, 10, None).await },
            move |app, result| match result {
                Ok(messages) => {
                    store.load_history(channel_id, messages);
                    let Some(old) = old.upgrade().filter(|old| old.parent().as_ref() == Some(inbox.unreads.upcast_ref())) else {
                        return;
                    };
                    let made = store.read(|state| app.unread_card(&inbox, channel_id, state));
                    made.rest.into_iter().for_each(|more| more());
                    made.card.insert_after(&inbox.unreads, Some(&old));
                    inbox.unreads.remove(&old);
                }
                Err(error) => app.set_status(&format!("Could not load the messages: {error}")),
            },
        );
    }

    /// "All servers · notified only · no @everyone".
    fn inbox_summary(&self) -> String {
        let filters = FILTERS.with_borrow(Clone::clone);
        let mut parts = vec![match filters.guild {
            None => "All servers".to_owned(),
            Some(guild) => self
                .with_session(|session| session.store.read(|state| state.guilds.get(&guild).map(|guild| guild.name.clone())))
                .flatten()
                .unwrap_or_else(|| "One server".to_owned()),
        }];
        match filters.notified {
            Notified::Any => {}
            Notified::On => parts.push("servers that notify you".to_owned()),
            Notified::Off => parts.push("muted or silenced servers".to_owned()),
        }
        if !filters.everyone {
            parts.push("no @everyone".to_owned());
        }
        if !filters.roles {
            parts.push("no role mentions".to_owned());
        }
        parts.join(" · ")
    }

    /// The filter popover; `changed` runs after each change.
    fn inbox_filters(self: &Rc<Self>, changed: Rc<dyn Fn()>) -> gtk::Popover {
        let filters = FILTERS.with_borrow(Clone::clone);
        let popover = gtk::Popover::new();
        let content = gtk::Box::new(gtk::Orientation::Vertical, 6);
        content.set_margin_top(6);
        content.set_margin_bottom(6);
        content.set_margin_start(6);
        content.set_margin_end(6);
        content.set_width_request(260);

        content.append(&heading("Server"));
        let guilds: Vec<(Snowflake, String)> = self
            .with_session(|session| {
                session
                    .store
                    .read(|state| state.ordered_guilds().into_iter().map(|guild| (guild.id, guild.name.clone())).collect())
            })
            .unwrap_or_default();
        let open_guild = self
            .with_session(|session| {
                let channel = session.selected_channel?;
                session.store.read(|state| state.channels.get(&channel).and_then(|channel| channel.guild_id))
            })
            .flatten();
        // The servers in the popover itself, with a search box: a drop-down
        // here would be a third popover deep, which GTK lets go of badly
        // (clicking outside stopped closing the inbox).
        let search = gtk::SearchEntry::new();
        search.set_placeholder_text(Some("Search servers"));
        content.append(&search);
        let servers = gtk::ListBox::new();
        servers.add_css_class("navigation-sidebar");
        servers.set_selection_mode(gtk::SelectionMode::Single);
        let mut rows = vec![(None, "All Servers".to_owned())];
        rows.extend(guilds.iter().map(|(id, name)| (Some(*id), name.clone())));
        for (_, name) in &rows {
            let row = label(name, &[]);
            row.set_xalign(0.0);
            row.set_ellipsize(gtk::pango::EllipsizeMode::End);
            row.set_margin_top(4);
            row.set_margin_bottom(4);
            row.set_margin_start(6);
            servers.append(&row);
        }
        let chosen = rows.iter().position(|(id, _)| *id == filters.guild).unwrap_or(0);
        if let Some(row) = servers.row_at_index(chosen as i32) {
            servers.select_row(Some(&row));
        }
        {
            let (search, names) = (search.clone(), rows.iter().map(|(_, name)| name.to_lowercase()).collect::<Vec<_>>());
            servers.set_filter_func(move |row| {
                let query = search.text().to_lowercase();
                query.is_empty() || names.get(row.index() as usize).is_some_and(|name| name.contains(&query))
            });
        }
        {
            let servers = servers.clone();
            search.connect_search_changed(move |_| servers.invalidate_filter());
        }
        let list_scroll = gtk::ScrolledWindow::new();
        crate::smooth_scroll::attach(&list_scroll);
        list_scroll.set_hscrollbar_policy(gtk::PolicyType::Never);
        list_scroll.set_max_content_height(200);
        list_scroll.set_propagate_natural_height(true);
        list_scroll.set_child(Some(&servers));
        content.append(&list_scroll);
        if let Some(open) = open_guild {
            let this = gtk::Button::with_label("This Server");
            this.add_css_class("flat");
            let (servers, rows) = (servers.clone(), rows.clone());
            this.connect_clicked(move |_| {
                if let Some(index) = rows.iter().position(|(id, _)| *id == Some(open))
                    && let Some(row) = servers.row_at_index(index as i32)
                {
                    servers.select_row(Some(&row));
                }
            });
            content.append(&this);
        }
        {
            let changed = changed.clone();
            servers.connect_row_selected(move |_, row| {
                let Some(row) = row else {
                    return;
                };
                let guild = rows.get(row.index() as usize).and_then(|(id, _)| *id);
                if FILTERS.with_borrow(|filters| filters.guild) == guild {
                    return;
                }
                FILTERS.with_borrow_mut(|filters| filters.guild = guild);
                changed();
            });
        }

        content.append(&gtk::Separator::new(gtk::Orientation::Horizontal));
        content.append(&heading("Notifications"));
        let any = gtk::CheckButton::with_label("Every server");
        let on = gtk::CheckButton::with_label("Servers that notify me");
        let off = gtk::CheckButton::with_label("Muted or silenced servers");
        on.set_group(Some(&any));
        off.set_group(Some(&any));
        match filters.notified {
            Notified::Any => any.set_active(true),
            Notified::On => on.set_active(true),
            Notified::Off => off.set_active(true),
        }
        for (button, value) in [(&any, Notified::Any), (&on, Notified::On), (&off, Notified::Off)] {
            let changed = changed.clone();
            button.connect_toggled(move |button| {
                if button.is_active() {
                    FILTERS.with_borrow_mut(|filters| filters.notified = value);
                    changed();
                }
            });
            content.append(button);
        }

        content.append(&gtk::Separator::new(gtk::Orientation::Horizontal));
        content.append(&heading("Include"));
        let everyone = gtk::CheckButton::with_label("@everyone and @here");
        everyone.set_active(filters.everyone);
        let roles = gtk::CheckButton::with_label("Role mentions");
        roles.set_active(filters.roles);
        {
            let changed = changed.clone();
            everyone.connect_toggled(move |button| {
                FILTERS.with_borrow_mut(|filters| filters.everyone = button.is_active());
                changed();
            });
        }
        roles.connect_toggled(move |button| {
            FILTERS.with_borrow_mut(|filters| filters.roles = button.is_active());
            changed();
        });
        content.append(&everyone);
        content.append(&roles);
        popover.set_child(Some(&content));
        popover
    }

    /// Fetches mentions: afresh (`reset`, the filters changed), or the page
    /// after those shown. Keeps fetching (a few pages at most) while the
    /// notification filter hides most of what comes.
    fn load_mentions(self: &Rc<Self>, inbox: &Rc<Inbox>, reset: bool) {
        if reset {
            *inbox.generation.borrow_mut() += 1;
            inbox.fetched.borrow_mut().clear();
            *inbox.done.borrow_mut() = false;
            clear_box(&inbox.list);
            inbox.list.append(&crate::widgets::list_loader());
        }
        self.fetch_mention_pages(inbox, *inbox.generation.borrow(), MAX_PAGES);
    }

    fn fetch_mention_pages(self: &Rc<Self>, inbox: &Rc<Inbox>, generation: u64, pages_left: usize) {
        let Some((_, http, _)) = self.active() else {
            return;
        };
        let filters = FILTERS.with_borrow(Clone::clone);
        let before = inbox.fetched.borrow().last().map(|message| message.id);
        if let Some(mentions) = crate::demo::fake_mentions() {
            *inbox.done.borrow_mut() = true;
            *inbox.fetched.borrow_mut() = mentions;
            self.render_inbox(inbox);
            return;
        }
        inbox.more.set_sensitive(false);
        let inbox = inbox.clone();
        spawn_local(
            self,
            async move { http.mentions(before, filters.guild, filters.roles, filters.everyone).await },
            move |app, result| {
                if *inbox.generation.borrow() != generation {
                    return;
                }
                inbox.more.set_sensitive(true);
                match result {
                    Ok(page) => {
                        let end = app.mentions_cleared().is_some_and(|cleared| page.last().is_some_and(|last| last.id <= cleared));
                        *inbox.done.borrow_mut() = page.len() < 25 || end;
                        inbox.fetched.borrow_mut().extend(page);
                        let visible = app.render_inbox(&inbox);
                        if visible < ENOUGH && !*inbox.done.borrow() && pages_left > 1 {
                            app.fetch_mention_pages(&inbox, generation, pages_left - 1);
                        }
                    }
                    Err(error) => {
                        clear_box(&inbox.list);
                        let failed = paragraph(&format!("Could not load mentions: {error}"), &["dim-label"]);
                        inbox.list.append(&failed);
                    }
                }
            },
        );
    }

    /// Draws what was fetched that passes the filters; returns how many.
    fn render_inbox(self: &Rc<Self>, inbox: &Rc<Inbox>) -> usize {
        let filters = FILTERS.with_borrow(Clone::clone);
        let Some((_, _, store)) = self.active() else {
            return 0;
        };
        let cleared = self.mentions_cleared();
        let messages: Vec<Message> = store.read(|state| {
            let new = |message: &&Message| cleared.is_none_or(|cleared| message.id > cleared);
            inbox.fetched.borrow().iter().filter(new).filter(|message| shown(state, &filters, message)).cloned().collect()
        });
        let count = messages.len();
        if count == 0 {
            clear_box(&inbox.list);
            inbox.filling.set(inbox.filling.get() + 1);
            self.show_no_mentions(inbox);
        } else {
            let app = self.clone();
            self.fill(inbox, &inbox.list.clone(), move |_| {
                let make = |message: Message| -> Card {
                    let (app, store) = (app.clone(), store.clone());
                    Box::new(move |inbox| store.read(|state| Some(app.mention_card(inbox, &message, state))))
                };
                messages.into_iter().map(make).collect()
            });
        }
        inbox.more.set_visible(!*inbox.done.borrow());
        count
    }

    /// Up to where this account's mentions were cleared.
    fn mentions_cleared(&self) -> Option<Snowflake> {
        cleared::get(self.model.borrow().active?)
    }

    /// Says there are none, and brings those cleared back when asked to.
    fn show_no_mentions(self: &Rc<Self>, inbox: &Rc<Inbox>) {
        inbox.list.append(&no_mentions(*inbox.done.borrow()));
        if self.mentions_cleared().is_none() {
            return;
        }
        let back = gtk::Button::with_label("Show Cleared Mentions");
        back.add_css_class("flat");
        back.set_halign(gtk::Align::Center);
        let (app, target) = (self.clone(), Rc::downgrade(inbox));
        back.connect_clicked(move |_| {
            if let (Some(inbox), Some((account, ..))) = (target.upgrade(), app.active()) {
                cleared::set(account, None);
                app.load_mentions(&inbox, true);
            }
        });
        inbox.list.append(&back);
    }

    /// The button on a card that mutes its server, or its conversation.
    fn card_mute(self: &Rc<Self>, inbox: &Rc<Inbox>, channel: Snowflake, guild: Option<Snowflake>, name: &str) -> gtk::MenuButton {
        let what = guild.map_or(Muted::Channel(None, channel), Muted::Server);
        let button = gtk::MenuButton::new();
        button.set_icon_name(crate::widgets::first_icon(&["kc-deafened-symbolic", "audio-volume-muted-symbolic"]));
        button.set_has_frame(false);
        let tooltip = format!("Mute {name}");
        button.set_tooltip_text(Some(&tooltip));
        let (app, target) = (Rc::downgrade(self), Rc::downgrade(inbox));
        crate::leaks::menu_when_opened(&button, move || {
            let app = app.upgrade()?;
            let items = gtk::Box::new(gtk::Orientation::Vertical, 2);
            items.add_css_class("kc-menu");
            let title = label(&tooltip, &["caption-heading", "dim-label"]);
            title.set_xalign(0.0);
            title.set_margin_start(10);
            title.set_margin_bottom(4);
            title.set_ellipsize(gtk::pango::EllipsizeMode::End);
            title.set_max_width_chars(28);
            items.append(&title);
            let target = target.clone();
            app.add_mute_times(&items, what, move |app| {
                if let Some(inbox) = target.upgrade() {
                    app.drop_read_cards(&inbox);
                }
            });
            let popover = gtk::Popover::new();
            popover.add_css_class("kc-popmenu");
            popover.set_child(Some(&items));
            Some(popover)
        });
        button
    }

    /// Takes the cards away whose channels are not unread any more; the
    /// others stay where they are.
    fn drop_read_cards(self: &Rc<Self>, inbox: &Rc<Inbox>) {
        let Some((_, _, store)) = self.active() else { return };
        let mut next = inbox.unreads.first_child();
        let mut left = false;
        while let Some(card) = next {
            next = card.next_sibling();
            let channel = card.widget_name().strip_prefix(CARD).and_then(|id| id.parse::<Snowflake>().ok());
            if channel.is_some_and(|channel| !store.read(|state| state.unread_in_inbox(channel))) {
                inbox.unreads.remove(&card);
            } else {
                left |= channel.is_some();
            }
        }
        // Older ones there was no room for, if there are any. (The other tab
        // draws this one when it is shown.)
        if !left && inbox.unreads.is_mapped() {
            self.render_unreads(inbox);
        }
    }

    fn mention_card(self: &Rc<Self>, inbox: &Rc<Inbox>, message: &Message, state: &State) -> Made {
        let guild = message
            .guild_id
            .or_else(|| state.channels.get(&message.channel_id).and_then(|channel| channel.guild_id));
        let card = gtk::Box::new(gtk::Orientation::Vertical, 0);
        card.add_css_class("card");
        let top = gtk::Box::new(gtk::Orientation::Horizontal, 6);
        top.set_margin_top(2);
        top.set_margin_start(10);
        top.set_margin_end(2);
        let place = match (state.channels.get(&message.channel_id), guild.and_then(|guild| state.guilds.get(&guild))) {
            (Some(channel), Some(guild)) => format!("#{} · {}", state.channel_title(channel), guild.name),
            (Some(channel), None) => state.channel_title(channel),
            _ => "Unknown channel".to_owned(),
        };
        let heading = label(&place, &["caption-heading"]);
        heading.set_xalign(0.0);
        heading.set_hexpand(true);
        heading.set_ellipsize(gtk::pango::EllipsizeMode::End);
        top.append(&heading);
        let jump = gtk::Button::with_label("Jump");
        jump.add_css_class("flat");
        let (app, popover, channel, id) = (self.clone(), inbox.popover.clone(), message.channel_id, message.id);
        jump.connect_clicked(move |_| {
            popover.popdown();
            app.jump_to_result(channel, id);
        });
        top.append(&jump);
        if let Some(server) = guild.and_then(|guild| state.guilds.get(&guild)) {
            top.append(&self.card_mute(inbox, message.channel_id, guild, &server.name));
        }
        let remove = gtk::Button::from_icon_name("window-close-symbolic");
        remove.add_css_class("flat");
        remove.set_tooltip_text(Some("Remove from Inbox"));
        let (app, target, gone) = (self.clone(), Rc::downgrade(inbox), card.downgrade());
        remove.connect_clicked(move |_| {
            if let Some(inbox) = target.upgrade() {
                app.remove_mention(&inbox, id);
                if let Some(card) = gone.upgrade() {
                    inbox.list.remove(&card);
                }
                if inbox.list.first_child().is_none() {
                    app.show_no_mentions(&inbox);
                }
            }
        });
        top.append(&remove);
        card.append(&top);

        let body = self.message_body(message, true, guild, state);
        body.set_margin_bottom(8);
        body.set_margin_start(10);
        body.set_margin_end(10);
        card.append(&body);
        Made { card: card.upcast(), rest: Vec::new() }
    }

    fn remove_mention(self: &Rc<Self>, inbox: &Rc<Inbox>, message_id: Snowflake) {
        let Some((_, http, _)) = self.active() else {
            return;
        };
        inbox.fetched.borrow_mut().retain(|message| message.id != message_id);
        spawn_local(self, async move { http.delete_mention(message_id).await }, |app, result| {
            if let Err(error) = result {
                app.set_status(&format!("Could not remove the mention: {error}"));
            }
        });
    }
}

/// Demo `inbox-clear` (see demo.rs): a server muted from its card, and all
/// marked read and cleared, through the buttons.
impl AppState {
    pub(crate) fn demo_inbox_clear(self: &Rc<Self>, store: &kc_state::Store, guild: u64) {
        use crate::rail::descendants;
        let (app, store, id) = (self.clone(), store.clone(), Snowflake::new(guild));
        glib::spawn_future_local(async move {
            // However long a busy computer takes; only never is a fault.
            let until = async |what: &dyn Fn() -> bool| {
                for _ in 0..600 {
                    if what() {
                        return true;
                    }
                    glib::timeout_future(Duration::from_millis(50)).await;
                }
                false
            };
            let mut faults = 0;
            let mut check = |what: &str, good: bool| {
                faults += u32::from(!good);
                eprintln!("inbox-clear: {}{what}", if good { "" } else { "FAULT " });
            };
            let inside = || app.inbox_button.last_child().map(|inbox| descendants(&inbox)).unwrap_or_default();
            let cards = || inside().iter().filter(|widget| widget.is_mapped() && widget.widget_name().starts_with(CARD)).count();
            let says = |text: &str| {
                inside().into_iter().filter_map(|widget| widget.downcast::<gtk::Label>().ok()).find(|label| label.is_mapped() && label.text() == text)
            };
            let press = |text: &str| {
                let button = says(text).and_then(|label| label.ancestor(gtk::Button::static_type())).and_downcast::<gtk::Button>();
                if let Some(button) = &button {
                    button.emit_clicked();
                }
                button.is_some()
            };
            app.show_inbox();
            check("unread channels are listed", until(&|| cards() > 3).await);
            let mute = inside().into_iter().filter_map(|widget| widget.downcast::<gtk::MenuButton>().ok());
            let mute = mute.filter(|button| button.is_mapped()).find(|button| button.tooltip_text().is_some_and(|text| text.starts_with("Mute ")));
            let Some(mute) = mute else {
                check("a card has a mute button", false);
                std::process::exit(1);
            };
            glib::timeout_future(Duration::from_millis(500)).await;
            mute.popup();
            check("it asks for how long", until(&|| says("For 1 Hour").is_some()).await);
            check("an hour is chosen", press("For 1 Hour"));
            check("the server is muted", until(&|| store.read(|state| state.mute_of(Some(id), None)).is_some()).await);
            let gone = until(&|| cards() == 0).await;
            check("its cards are gone", gone && until(&|| says("All Caught Up").is_some()).await);
            if !gone {
                for card in inside().iter().filter(|widget| widget.widget_name().starts_with(CARD)) {
                    let channel = card.widget_name()[CARD.len()..].parse::<Snowflake>().unwrap_or(id);
                    let (unread, mentions) = store.read(|state| (state.unread_in_inbox(channel), state.mention_count(channel)));
                    eprintln!("inbox-clear: left: {channel}, unread {unread}, {mentions} mentions");
                }
            }
            app.mute(Muted::Server(id), None, |_| {});
            check("it is unmuted", until(&|| store.read(|state| !state.unread_guilds().is_empty())).await);
            check("all is marked read", press("Mark All as Read"));
            check("nothing is unread", until(&|| store.read(|state| state.unread_guilds().is_empty() && state.unread_dms().is_empty())).await);
            check("the mentions are cleared", app.mentions_cleared().is_some());
            eprintln!("inbox-clear: {}", if faults == 0 { "PASS" } else { "FAIL" });
            std::process::exit(i32::from(faults > 0));
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn the_notification_filter_follows_mutes_and_levels() {
        let store = kc_state::Store::new();
        store.apply("READY", &json!({"session_id": "s", "user": {"id": "1", "username": "me"}, "users": [],
            "guilds": [
                {"id": "10", "name": "Loud", "default_message_notifications": 0},
                {"id": "20", "name": "Muted"},
                {"id": "30", "name": "Nothing"},
                {"id": "40", "name": "Quiet by default", "default_message_notifications": 1}
            ],
            "private_channels": [], "relationships": [], "read_state": {"entries": []},
            "user_guild_settings": {"entries": [
                {"guild_id": "20", "muted": true, "message_notifications": 0},
                {"guild_id": "30", "muted": false, "message_notifications": 2}
            ]}}));
        store.read(|state| {
            assert!(guild_notifies(state, Snowflake(10)));
            assert!(!guild_notifies(state, Snowflake(20)));
            assert!(!guild_notifies(state, Snowflake(30)));
            // Only mentions still notifies of a mention.
            assert!(guild_notifies(state, Snowflake(40)));
            let mention = |guild: Option<&str>| -> Message {
                serde_json::from_value(json!({"id": "5", "channel_id": "6", "guild_id": guild,
                    "author": {"id": "2", "username": "a"}, "content": "hi"}))
                .unwrap()
            };
            let on = Filters { notified: Notified::On, ..Filters::default() };
            let off = Filters { notified: Notified::Off, ..Filters::default() };
            assert!(shown(state, &on, &mention(Some("10"))));
            assert!(!shown(state, &on, &mention(Some("20"))));
            assert!(shown(state, &off, &mention(Some("30"))));
            assert!(shown(state, &on, &mention(None)), "DMs notify");
            assert!(!shown(state, &off, &mention(None)));
            assert!(shown(state, &Filters::default(), &mention(Some("20"))));
        });
    }
}
