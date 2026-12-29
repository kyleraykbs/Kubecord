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

/// Makes one card, when its turn comes.
type Card = Box<dyn FnOnce(&Rc<Inbox>) -> Made>;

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

/// Its size inside, and what making cards may take of a frame.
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
        let content = gtk::Box::new(gtk::Orientation::Vertical, 8);
        content.set_margin_top(4);
        content.set_margin_bottom(4);
        content.set_margin_start(4);
        content.set_margin_end(4);

        let header = gtk::Box::new(gtk::Orientation::Horizontal, 8);
        let title = label("Inbox", &["heading"]);
        title.set_xalign(0.0);
        title.set_hexpand(true);
        header.append(&title);
        let filter = gtk::MenuButton::new();
        filter.set_icon_name(crate::widgets::first_icon(&["funnel-symbolic", "filter-symbolic", "view-more-symbolic"]));
        filter.set_tooltip_text(Some("Filter"));
        filter.add_css_class("flat");
        header.append(&filter);
        // As high without the button, which only Mentions has.
        header.set_height_request(34);
        content.append(&header);

        let stack = gtk::Stack::new();
        stack.set_vexpand(true);
        let switcher = gtk::StackSwitcher::new();
        switcher.set_stack(Some(&stack));
        switcher.set_halign(gtk::Align::Start);
        switcher.add_css_class("kc-inbox-tabs");
        content.append(&switcher);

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
        room.set_size_request(SIZE.0, SIZE.1);
        let fixed = gtk::Overlay::new();
        fixed.set_child(Some(&room));
        fixed.add_overlay(&content);
        popover.set_child(Some(&fixed));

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

    /// The unread channels, newest first: those the sidebar marks unread
    /// (unread and not muted, or with a mention), minus any marked read here.
    fn unread_channels(&self, inbox: &Inbox, state: &State) -> Vec<Snowflake> {
        let marked = inbox.marked_read.borrow();
        let mut channels: Vec<(Snowflake, Snowflake)> = state
            .channels
            .values()
            .filter(|channel| !marked.contains(&channel.id) && state.unread(channel.id))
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
                Box::new(move |inbox| store.read(|state| app.unread_card(inbox, channel, state)))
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
                            let made = make(&inbox);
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
        let top = gtk::Box::new(gtk::Orientation::Horizontal, 6);
        top.set_margin_top(6);
        top.set_margin_start(10);
        top.set_margin_end(6);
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
        body.set_margin_top(4);
        body.set_margin_bottom(8);
        body.set_margin_start(8);
        body.set_margin_end(8);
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
            for message in unread.into_iter().skip(skip) {
                let (app, body) = (self.clone(), body.clone());
                rest.push(Box::new(move || {
                    if let Some((_, _, store)) = app.active() {
                        store.read(|state| body.append(&app.message_body(&message, true, guild, state)));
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
                        *inbox.done.borrow_mut() = page.len() < 25;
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
        let messages: Vec<Message> = store.read(|state| {
            inbox.fetched.borrow().iter().filter(|message| shown(state, &filters, message)).cloned().collect()
        });
        let count = messages.len();
        if count == 0 {
            clear_box(&inbox.list);
            inbox.filling.set(inbox.filling.get() + 1);
            inbox.list.append(&no_mentions(*inbox.done.borrow()));
        } else {
            let app = self.clone();
            self.fill(inbox, &inbox.list.clone(), move |_| {
                let make = |message: Message| -> Card {
                    let (app, store) = (app.clone(), store.clone());
                    Box::new(move |inbox| store.read(|state| app.mention_card(inbox, &message, state)))
                };
                messages.into_iter().map(make).collect()
            });
        }
        inbox.more.set_visible(!*inbox.done.borrow());
        count
    }

    fn mention_card(self: &Rc<Self>, inbox: &Rc<Inbox>, message: &Message, state: &State) -> Made {
        let guild = message
            .guild_id
            .or_else(|| state.channels.get(&message.channel_id).and_then(|channel| channel.guild_id));
        let card = gtk::Box::new(gtk::Orientation::Vertical, 0);
        card.add_css_class("card");
        let top = gtk::Box::new(gtk::Orientation::Horizontal, 6);
        top.set_margin_top(6);
        top.set_margin_start(10);
        top.set_margin_end(6);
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
                    inbox.list.append(&no_mentions(*inbox.done.borrow()));
                }
            }
        });
        top.append(&remove);
        card.append(&top);

        let body = self.message_body(message, true, guild, state);
        body.set_margin_top(4);
        body.set_margin_bottom(8);
        body.set_margin_start(8);
        body.set_margin_end(8);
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
