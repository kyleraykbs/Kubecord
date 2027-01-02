//! The message list: rows, grouping, scroll-back, reactions and message
//! actions.

use std::rc::Rc;

use gtk::prelude::*;
use libadwaita as adw;
use libadwaita::prelude::*;

use kc_core::Snowflake;
use kc_http::cdn;
use kc_state::{Message, Reaction, SendState, State, permissions};

use crate::name_extras::NameLook;
use crate::content::{clock_time, day_key, format_time, long_date};
use crate::rich;
use crate::shell::AppState;
use crate::widgets::{clear_box, clear_list, empty_state, icon_button, label, snippet};

/// Consecutive messages from one author within this window share a header.
const GROUP_WINDOW_MS: u64 = 7 * 60 * 1000;
/// Rows built when a channel is opened; older ones load on scroll.
const INITIAL_ROWS: usize = 60;
/// Rows built at a time from messages already loaded; also the page for a
/// jump to a message (the messages around it).
const PAGE: u8 = 50;

pub(crate) use kc_app::pages::initial_page;
use kc_app::pages::scroll_page;

/// How many rows a channel opens with: enough to fill the window.
fn first_rows(window_height: i32) -> usize {
    (usize::from(initial_page(window_height)) * 3 / 2).min(INITIAL_ROWS)
}

pub(crate) struct RowEntry {
    pub id: Snowflake,
    pub(crate) row: gtk::ListBoxRow,
    /// The message itself, without the day divider above it.
    pub(crate) body: gtk::Box,
}

/// Which message the floating toolbar belongs to.
#[derive(Default)]
pub(crate) struct Hover {
    message: Option<Snowflake>,
    anchor: Option<glib::WeakRef<gtk::Box>>,
    /// The pointer is over the toolbar itself.
    in_toolbar: bool,
    /// A menu or emoji chooser from the toolbar is open.
    menu_open: bool,
    /// Bumped by every hover event; a pending hide only runs if unchanged.
    generation: u64,
}

/// How long the toolbar outlives the pointer leaving its message, so the
/// pointer can travel onto it.
const TOOLBAR_GRACE: std::time::Duration = std::time::Duration::from_millis(150);

/// The rows currently in the message list, oldest first.
/// Views of messages above the one shown that are enough for a scroll under
/// way. More is asked for at three ([`prefetch_distance`]).
const ENOUGH_ABOVE: f64 = 1.5;
/// How long the rows of a channel just opened may take more of each frame.
const FILLING_AT_MOST: std::time::Duration = std::time::Duration::from_millis(300);

/// How many messages stay loaded below the place a channel is opened at.
const ROWS_BELOW_PLACE: usize = 20;

#[derive(Default)]
pub(crate) struct ChatView {
    pub channel: Option<Snowflake>,
    pub rows: Vec<RowEntry>,
    /// The view follows new messages while the user is at the bottom.
    pub at_bottom: bool,
    /// When fingers on a touchpad (or a wheel) last scrolled up, with no
    /// scroll down since: see `gliding_up`.
    pub(crate) scrolled_up: Option<std::time::Instant>,
    /// The message being read and where it sits, kept in place whenever
    /// the content's height changes (see `scroll_anchor`). Its own cell:
    /// moving the view to keep it runs the scroll handlers, which borrow
    /// this view.
    pub(crate) keeper: Rc<std::cell::RefCell<crate::scroll_anchor::Keeper>>,
    /// A scroll-back fetch is scheduled for the next idle.
    older_queued: bool,
    /// Rows of older messages are being built, a few each frame.
    pub(crate) building_older: bool,
    /// The view was scrolled up near the top while they were built.
    older_wanted: bool,
    /// A page was loaded ahead of any scrolling ([`AppState::look_ahead`]):
    /// one is enough until there is some.
    pub(crate) ahead: bool,
    /// Messages of the open channel are on their way (the spinner).
    history_loading: bool,
    /// Since when a channel just opened has less than a view of rows. More of
    /// them are built in a frame meanwhile. They are seen as they come: hidden
    /// behind a spinner they came no sooner.
    filling: Option<std::time::Instant>,
    /// Bumped whenever the list is rebuilt: a build of older rows under
    /// way for the list before stops.
    list_epoch: u64,
    /// [`AppState::queue_scroll_settle`] is scheduled for the next idle.
    settle_queued: bool,
    /// Drafts of messages shown optimistically, by nonce, kept so a failed
    /// send can be retried.
    pub(crate) pending_sends: std::collections::HashMap<String, crate::composer::OutgoingDraft>,
    /// A page of newer messages is being fetched for a window that stops
    /// short of the present.
    newer_loading: bool,
    /// "Jump to Present", shown while the window stops short of the present.
    pub(crate) present: Option<gtk::Button>,
    /// A message to jump to once this channel's first page of history is in
    /// (set when a notification opens a channel that is still loading).
    pending_jump: Option<(Snowflake, Snowflake)>,
    /// The message just jumped to, held in the middle of the view until
    /// this time while the rows around it are still taking their heights
    /// (images, embeds, wrapped text) and older messages load above it, or
    /// until the user scrolls. By id: its row can be rebuilt meanwhile.
    pin: Option<(Snowflake, std::time::Instant)>,
    /// Where each channel was left scrolled up: the message at the top of
    /// the view, and how far below its top. Only while Kubecord runs. It is
    /// all that is kept of a channel unloaded (`Session::visit`).
    places: std::collections::HashMap<Snowflake, (Snowflake, f64)>,
    /// The place to go back to once its row is laid out.
    back_to: Option<(Snowflake, f64)>,
    /// The message jumped to and when its highlight began; a row rebuilt for
    /// it meanwhile takes the highlight up where it was.
    flash: Option<(Snowflake, std::time::Instant)>,
}

/// What rows cost a frame in all, for each part of it spent building them:
/// styling and laying them out comes on top, in the same frame, and depends
/// on the messages and the computer. So it is measured ([`Self::learn`]).
#[derive(Clone, Copy, Debug)]
struct RowCost(f64);

impl RowCost {
    const NEW: Self = Self(6.0);

    /// How long a frame (`interval_us`, 60 Hz when unknown) may spend
    /// building rows, so that all they cost stays within a third of it. The
    /// scroll under way must not miss the frame.
    fn budget(self, interval_us: i64) -> std::time::Duration {
        let interval = if interval_us > 0 { interval_us } else { 16_667 } as f64;
        std::time::Duration::from_micros((interval / 3.0 / self.0).clamp(200.0, 2_000.0) as u64)
    }

    /// The same for a channel being opened, and for each frame until its rows
    /// fill the view: nothing scrolls yet, so they may have more of it. Half
    /// is left for the rest of the window, which changes as well.
    fn opening(self) -> std::time::Duration {
        let interval = crate::frame_share::interval().as_micros() as f64;
        std::time::Duration::from_micros((interval * 0.5 / self.0).clamp(500.0, 5_000.0) as u64)
    }

    /// The same until they fill the view ([`ChatView::filling`]): nothing
    /// scrolls yet, so frames of 60 Hz will do on any screen, and the view is
    /// full sooner.
    fn filling(self) -> std::time::Duration {
        std::time::Duration::from_micros((16_667.0 * 0.6 / self.0).clamp(1_000.0, 6_000.0) as u64)
    }

    /// Rows that took `built` to build cost `whole` once laid out. Dearer
    /// than thought counts at once, cheaper little by little.
    fn learn(self, built: std::time::Duration, whole: std::time::Duration) -> Self {
        if built.as_micros() < 20 {
            return self;
        }
        let seen = (whole.as_secs_f64() / built.as_secs_f64()).clamp(1.5, 15.0);
        Self(if seen > self.0 { (self.0 + seen) / 2.0 } else { self.0 * 0.85 + seen * 0.15 })
    }
}

thread_local! {
    static ROW_COST: std::cell::Cell<RowCost> = const { std::cell::Cell::new(RowCost::NEW) };
    /// What the last frame with rows built in it took, to the end of its layout.
    static ROW_FRAME: std::cell::Cell<std::time::Duration> = const { std::cell::Cell::new(std::time::Duration::ZERO) };
}

/// Rows built together, whatever they are thought to cost, as long as
/// building them stays within a time of its own.
///
/// On some computers most of a frame is the window's own layout and drawing:
/// one row more took 67 ms on one with Windows, and five 59. One a frame, as
/// their cost seemed to ask, was the slowest there is.
#[derive(Clone, Copy)]
struct Together {
    rows: usize,
    within: std::time::Duration,
}

impl Together {
    /// While the view is not full.
    const FILLING: Self = Self { rows: 5, within: std::time::Duration::from_millis(10) };
    /// Once it is, where the frame is late with a single row as well.
    const LATE: Self = Self { rows: 3, within: std::time::Duration::from_millis(5) };
    const ONE: Self = Self { rows: 1, within: std::time::Duration::ZERO };

    /// Whether what a frame with rows built in it takes shows in a scroll.
    fn shows() -> bool {
        ROW_FRAME.get() > crate::frame_share::interval().mul_f64(0.6)
    }

    /// `still`: nothing moves, so a late frame is not seen.
    fn now(full: bool, still: bool) -> Self {
        if !full || (still && Self::shows()) {
            Self::FILLING
        } else if ROW_FRAME.get() > std::time::Duration::from_micros(16_667) {
            Self::LATE
        } else {
            Self::ONE
        }
    }

    /// Whether another goes with the `count` that took `took`.
    fn another(self, took: std::time::Duration, count: usize) -> bool {
        count < self.rows && !another_is_too_much(took, count, self.within)
    }
}

/// Learns what the rows built from `started`, in `built`, cost this frame.
fn learn_row_cost(clock: &gtk::gdk::FrameClock, started: std::time::Instant, built: std::time::Duration) {
    let handler = Rc::new(std::cell::Cell::new(None::<glib::SignalHandlerId>));
    let own = handler.clone();
    // After GTK's own layout, which was connected first.
    let id = clock.connect_layout(move |clock| {
        let Some(id) = own.take() else { return };
        clock.disconnect(id);
        let whole = started.elapsed();
        let cost = ROW_COST.get().learn(built, whole);
        ROW_COST.set(cost);
        ROW_FRAME.set(whole);
        if std::env::var_os("KC_TIMING").is_some() {
            eprintln!("timing: rows {:.2} ms built, {:.2} ms in all; now {:.1}", built.as_secs_f64() * 1000.0, whole.as_secs_f64() * 1000.0, cost.0);
        }
    });
    handler.set(Some(id));
}

/// Whether a row more, after `count` that took `took`, would go over
/// `budget`: one with embeds takes longer than all a frame has.
fn another_is_too_much(took: std::time::Duration, count: usize, budget: std::time::Duration) -> bool {
    took + took / count.max(1) as u32 > budget
}

/// A list for message rows: the chat's own, and each page of older ones.
pub(crate) fn new_message_list() -> gtk::ListBox {
    let list = gtk::ListBox::new();
    list.set_selection_mode(gtk::SelectionMode::None);
    list.add_css_class("kc-messages");
    list
}

/// How long a message jumped to is held in the middle of the view.
const PIN_TIME: std::time::Duration = std::time::Duration::from_secs(4);
/// A message jumped to within this many rows of the oldest one loaded has
/// too little above it to be centred: older messages are fetched at once.
const NEAR_TOP_ROWS: usize = 12;
/// How long the highlight on a message jumped to stays full, before it fades
/// (over the time in `.kc-flash-out`'s transition).
const FLASH_HOLD: std::time::Duration = std::time::Duration::from_millis(1200);
const FLASH_FADE: std::time::Duration = std::time::Duration::from_millis(2000);

/// Highlights a message jumped to (or a setting searched for), where it is in its course since
/// `started`: full for a moment, then fading out. A row rebuilt mid-way picks
/// it up where it was.
pub(crate) fn show_flash(body: &impl IsA<gtk::Widget>, started: std::time::Instant) {
    let body = body.as_ref();
    let elapsed = started.elapsed();
    body.remove_css_class("kc-flash");
    body.remove_css_class("kc-flash-out");
    if elapsed >= FLASH_HOLD + FLASH_FADE {
        return;
    }
    let target = body.downgrade();
    let clear_after = |body: &gtk::Widget, left: std::time::Duration| {
        let target = body.downgrade();
        glib::timeout_add_local_once(left, move || {
            if let Some(body) = target.upgrade()
                && !body.has_css_class("kc-flash")
            {
                body.remove_css_class("kc-flash-out");
            }
        });
    };
    if elapsed < FLASH_HOLD {
        body.add_css_class("kc-flash");
        glib::timeout_add_local_once(FLASH_HOLD - elapsed, move || {
            let Some(body) = target.upgrade() else { return };
            // `.kc-flash-out` carries the transition back to the normal colour.
            body.add_css_class("kc-flash-out");
            body.remove_css_class("kc-flash");
            clear_after(&body, FLASH_FADE);
        });
    } else {
        // Rebuilt during the fade: shown as already faded.
        body.add_css_class("kc-flash-out");
        clear_after(body, FLASH_HOLD + FLASH_FADE - elapsed);
    }
}

/// What an open channel without messages to show says.
fn empty_channel(state: &State, channel_id: Snowflake) -> (&'static str, &'static str) {
    let channel = state.channels.get(&channel_id);
    match channel.map(|channel| channel.kind) {
        Some(kind) if !kind.holds_messages() => ("Nothing to Show Here", "Kubecord does not know this kind of channel."),
        // Discord answers with no messages at all.
        Some(_) if state.permissions_in(channel_id) & permissions::READ_MESSAGE_HISTORY == 0 => (
            "No Message History",
            "You are not allowed to see what was written here before.",
        ),
        Some(_) if !state.can_send(channel_id) => ("No Messages Yet", "Nothing was written here so far."),
        _ => ("No Messages Yet", "Say something to start the conversation."),
    }
}

/// A small flat text button used for inline actions like Retry / Delete.
fn link_button(text: &str) -> gtk::Button {
    let button = gtk::Button::with_label(text);
    button.add_css_class("flat");
    button.add_css_class("kc-link-button");
    button.set_focus_on_click(false);
    button
}

/// Whether `message` continues the group started by `previous`.
/// The first widget under `widget` (itself included) with `class`.
pub(crate) fn find_class(widget: &gtk::Widget, class: &str) -> Option<gtk::Widget> {
    if widget.has_css_class(class) {
        return Some(widget.clone());
    }
    let mut child = widget.first_child();
    while let Some(next) = child {
        if let Some(found) = find_class(&next, class) {
            return Some(found);
        }
        child = next.next_sibling();
    }
    None
}

/// The label text of a menu item (for the demo).
fn menu_item_text(button: &gtk::Button) -> Option<String> {
    let mut stack = vec![button.clone().upcast::<gtk::Widget>()];
    while let Some(widget) = stack.pop() {
        if let Some(label) = widget.downcast_ref::<gtk::Label>() {
            return Some(label.text().to_string());
        }
        let mut child = widget.first_child();
        while let Some(next) = child {
            child = next.next_sibling();
            stack.push(next);
        }
    }
    None
}

/// What the logger's right-click menu offers for one message.
struct LoggedMenu {
    channel_id: Snowflake,
    message_id: Snowflake,
    /// A deleted message's text, to copy (empty: no Copy Text).
    content: String,
    deleted: bool,
    edits: bool,
}

/// Where a right click on a message landed, and what was there.
struct MessageClick {
    at: (f64, f64),
    /// The link under the pointer.
    link: Option<String>,
    /// The text selected in the chat.
    selected: Option<String>,
}

/// Whether the part of `body` at `(x, y)` has a right-click menu of its own
/// (an avatar, a name, a player's page), which a menu on the whole message
/// should leave to it. So has a picture or a video, unless `media` is the
/// menu's own.
fn has_own_menu(body: &gtk::Widget, x: f64, y: f64, media: bool) -> bool {
    let mut widget = body.pick(x, y, gtk::PickFlags::DEFAULT);
    while let Some(current) = widget {
        if current == *body || media && crate::media_menu::is_media(&current) {
            break;
        }
        if current.type_().name().starts_with("WebKit") {
            return true;
        }
        let controllers = current.observe_controllers();
        let secondary = (0..controllers.n_items()).any(|index| {
            controllers
                .item(index)
                .and_downcast::<gtk::GestureClick>()
                .is_some_and(|click| click.button() == gtk::gdk::BUTTON_SECONDARY)
        });
        if secondary {
            return true;
        }
        widget = current.parent();
    }
    false
}

pub(crate) fn continues(previous: &Message, message: &Message) -> bool {
    previous.author.id == message.author.id
        && previous.webhook_id == message.webhook_id
        && !previous.is_system()
        && !message.is_system()
        && message.kind == Message::DEFAULT
        && message.message_reference.is_none()
        && message
            .id
            .timestamp()
            .saturating_sub(previous.id.timestamp())
            < GROUP_WINDOW_MS
        && day_key(&previous.timestamp) == day_key(&message.timestamp)
}

/// Takes a message's row out of the list it is in.
fn remove_row(row: &gtk::ListBoxRow) {
    if let Some(list) = row.parent().and_downcast::<gtk::ListBox>() {
        list.remove(row);
    }
}

/// A reaction as [`NEW_REACTIONS`] tells them apart.
type SeenReaction = (Option<Snowflake>, Option<String>);

/// Which of a message's reactions just came, to pop them in.
fn new_reactions(message: &Message) -> Vec<bool> {
    let reactions =
        message.reactions.iter().map(|reaction| (reaction.emoji.id, reaction.emoji.name.clone())).collect();
    NEW_REACTIONS.with_borrow_mut(|lists| lists.seen(message.id, reactions, std::time::Instant::now()))
}

/// How a reaction is named to Discord, and which chip shows it: `name:id`
/// for a server's emoji, the character otherwise.
fn reaction_key(reaction: &Reaction) -> String {
    let name = reaction.emoji.name.as_deref().unwrap_or_default();
    match reaction.emoji.id {
        Some(id) => format!("{name}:{id}"),
        None => name.to_owned(),
    }
}

thread_local! {
    /// Each message's reactions when last drawn, to pop in the new ones.
    static NEW_REACTIONS: std::cell::RefCell<crate::motion::Newcomers<Snowflake, SeenReaction>> =
        std::cell::RefCell::new(crate::motion::Newcomers::new());
}

/// Whether a call's message is about one that ended without us.
fn missed_call(message: &Message, me: Option<Snowflake>) -> bool {
    message.call.as_ref().is_some_and(|call| {
        call.ended_timestamp.is_some() && me.is_some_and(|me| !call.participants.contains(&me) && message.author.id != me)
    })
}

impl AppState {
    /// Wires the scroll behaviour of the message list. Called once.
    pub(crate) fn connect_chat(self: &Rc<Self>) {
        let adjustment = self.messages_scroll.vadjustment();

        // Content that grows or arrives (a new message, an embed filling in)
        // moves what is on screen without a scroll: re-check which looping
        // GIFs are visible then too.
        let app = self.clone();
        adjustment.connect_changed(move |adjustment| {
            app.queue_players_update();
            // Too few messages to scroll: a scroll will never reach the top,
            // so fetch older ones now (once per page; stops at the top).
            if adjustment.upper() <= adjustment.page_size() + 1.0 && app.chat.borrow().channel.is_some() {
                app.queue_load_older();
            }
        });
        let app = Rc::downgrade(self);
        self.new_messages.bar.connect_visible_notify(move |_| {
            if let Some(app) = app.upgrade() {
                app.sync_history_spinner();
            }
        });
        let app = self.clone();
crate::scroll_watch::watch(&self.messages_scroll);
        adjustment.connect_value_changed(move |_| {
            app.queue_players_update();
            app.sync_history_spinner();
            // The hovered row moves away from the toolbar; it comes back
            // with the next pointer motion. Not when the view only moved
            // to keep what is shown in place (older messages going in):
            // nothing moved on screen.
            let holding = app.chat.borrow().keeper.borrow().holding();
            if !holding {
                app.hide_toolbar();
            }
        });
        // The anchor follows the view: a scroll by the user moves the
        // message being read by as much (until the next frame painted
        // picks the message then at the top).
        let keeper = self.chat.borrow().keeper.clone();
        adjustment.connect_value_changed(move |adjustment| {
            keeper.borrow_mut().value_changed(adjustment.value());
        });
        let app = self.clone();
        let take_anchor = move || {
            let chat = app.chat.borrow();
            let keeper = chat.keeper.clone();
            keeper
                .borrow_mut()
                .painted(chat.rows.len(), &|index| chat.rows[index].row.clone(), &app.messages_scroll);
        };
        let take_anchor = Rc::new(take_anchor);
        // After each layout (GTK's own runs first: its handler was there
        // before this one), before the paint: the view is put where the
        // bottom or the message being read stays in place, and GTK lays
        // out again before painting.
        let settle = {
            let app = Rc::downgrade(self);
            move || {
                if let Some(app) = app.upgrade() {
                    app.settle_scroll_after_layout();
                }
            }
        };
        let settle = Rc::new(settle);
        let watch_frames = move |window: &adw::ApplicationWindow| {
            if let Some(clock) = window.frame_clock() {
                // How long a frame's update and layout (styling, text, the
                // tick callbacks) and its paint take, for the hitch record
                // when one is long.
                const NOTED: std::time::Duration = std::time::Duration::from_millis(4);
                let phase = Rc::new(std::cell::Cell::new(None::<std::time::Instant>));
                let started = phase.clone();
                clock.connect_before_paint(move |_| {
                    crate::stalls::phase(Some("update, style and layout"));
                    started.set(Some(std::time::Instant::now()));
                });
                let take_anchor = take_anchor.clone();
                let painted = phase.clone();
                clock.connect_after_paint(move |_| {
                    crate::stalls::phase(None);
                    if let Some(since) = painted.take()
                        && since.elapsed() >= NOTED
                    {
                        crate::stalls::mark("paint", Some(since.elapsed()));
                    }
                    take_anchor();
                });
                let settle = settle.clone();
                let laid_out = phase.clone();
                let timing = std::env::var_os("KC_TIMING").is_some();
                clock.connect_layout(move |_| {
                    if let Some(since) = laid_out.get()
                        && since.elapsed() >= NOTED
                    {
                        crate::stalls::mark("update, style and layout", Some(since.elapsed()));
                    }
                    if timing && let Some(since) = laid_out.get() && since.elapsed().as_millis() >= 2 {
                        eprintln!("timing: layout {:.1} ms", since.elapsed().as_secs_f64() * 1000.0);
                    }
                    laid_out.set(Some(std::time::Instant::now()));
                    settle();
                    crate::stalls::phase(Some("paint"));
                });
            }
        };
        // A window realized again has a new frame clock.
        if self.window.is_realized() {
            watch_frames(&self.window);
        }
        self.window.connect_realize(watch_frames);
        let app = self.clone();
        adjustment.connect_value_changed(move |adjustment| {
            let distance = adjustment.upper() - adjustment.page_size() - adjustment.value();
            let at_bottom = distance < 48.0;
            let was = app.chat.borrow().at_bottom;
            app.chat.borrow_mut().at_bottom = at_bottom;
            if at_bottom && !was {
                let channel = app.chat.borrow().channel;
                if let Some(channel) = channel {
                    app.ack_channel(channel);
                }
            }
            // Refresh the jump-to-latest button every scroll, so it hides the
            // moment the bottom is reached (not only when `at_bottom` toggles,
            // which `scroll_to_bottom` pre-sets).
            app.update_present();
            // Older messages are asked for well before the top comes into
            // view, so a quick scroll up rarely has to wait at the top.
            let unscrolled = {
                let mut chat = app.chat.borrow_mut();
                // Moved only to keep what is shown where it is.
                let kept = at_bottom || chat.keeper.borrow().holding();
                chat.ahead &= kept;
                chat.ahead
            };
            if !unscrolled && adjustment.value() < prefetch_distance(adjustment.page_size()) {
                app.queue_load_older();
            }
            if distance < 400.0 {
                app.load_newer();
            }
        });

        // A round "jump to the latest" button, shown whenever the view is
        // scrolled up. It scrolls to the bottom, or reloads the newest page
        // when the window has slid away from the present.
        let present = gtk::Button::from_icon_name("go-down-symbolic");
        present.set_tooltip_text(Some("Jump to the latest messages"));
        present.add_css_class("circular");
        present.add_css_class("suggested-action");
        present.set_halign(gtk::Align::End);
        present.set_valign(gtk::Align::End);
        present.set_margin_bottom(12);
        present.set_margin_end(16);
        present.add_css_class("kc-present");
        present.add_css_class("kc-away");
        present.set_visible(false);
        let app = self.clone();
        present.connect_clicked(move |_| {
            let detached = app
                .chat
                .borrow()
                .channel
                .is_some_and(|channel| app.detached(channel));
            let glides = crate::smooth_scroll::glide_to_end(&app.messages_scroll);
            if detached {
                // The newest page takes the place of these as it comes.
                app.jump_to_present();
            } else if !glides {
                app.scroll_to_bottom();
            }
            app.update_present();
        });
        self.message_overlay.add_overlay(&present);
        self.chat.borrow_mut().present = Some(present);

        self.connect_toolbar();
        self.connect_cross_select();

        // The content height changes when rows are added and when images
        // finish loading. The view is not moved here: GTK emits this at the
        // end of the viewport's allocation and would leave the list drawn
        // for the old value. It is noted, and put right after the layout
        // (`settle_scroll_after_layout`), before the frame is painted.
        let app = self.clone();
        adjustment.connect_changed(move |_| {
            let keeper = app.chat.borrow().keeper.clone();
            keeper.borrow_mut().resized();
            app.queue_scroll_settle();
        });

        // Scrolling by hand (wheel, touchpad, dragging the scrollbar, the
        // keyboard) lets go of a message jumped to.
        let release = {
            let app = Rc::downgrade(self);
            move || {
                if let Some(app) = app.upgrade() {
                    app.chat.borrow_mut().pin = None;
                }
            }
        };
        let wheel = gtk::EventControllerScroll::new(gtk::EventControllerScrollFlags::BOTH_AXES);
        wheel.set_propagation_phase(gtk::PropagationPhase::Capture);
        let let_go = release.clone();
        let app = Rc::downgrade(self);
        let scrolled = Rc::new(move |up: bool| {
            let_go();
            if let Some(app) = app.upgrade() {
                app.chat.borrow_mut().scrolled_up = up.then(std::time::Instant::now);
            }
            // At the very top a scroll up moves nothing, so nothing else
            // would ask again after a page that did not come.
            if up
                && let Some(app) = app.upgrade()
            {
                app.chat.borrow_mut().ahead = false;
                let adjustment = app.messages_scroll.vadjustment();
                if adjustment.value() < prefetch_distance(adjustment.page_size()) {
                    let building = app.chat.borrow().building_older;
                    app.chat.borrow_mut().older_wanted = building;
                    app.queue_load_older();
                }
            }
        });
        crate::autoscroll::connect_scrolled(&self.messages_scroll, scrolled.clone());
        wheel.connect_scroll(move |_, _, down| {
            scrolled(down < 0.0);
            glib::Propagation::Proceed
        });
        self.messages_scroll.add_controller(wheel);
        let press = gtk::GestureClick::new();
        press.set_propagation_phase(gtk::PropagationPhase::Capture);
        let let_go = release.clone();
        press.connect_pressed(move |_, _, _, _| let_go());
        self.messages_scroll.vscrollbar().add_controller(press);
        let keys = gtk::EventControllerKey::new();
        keys.set_propagation_phase(gtk::PropagationPhase::Capture);
        keys.connect_key_pressed(move |_, _, _, _| {
            release();
            glib::Propagation::Proceed
        });
        self.messages_scroll.add_controller(keys);
    }

    /// Puts the list back where it belongs after its content changed
    /// height: at the bottom while following, or at the same message after
    /// older rows went in above.
    ///
    /// Never done inside the adjustment's `changed` signal: the viewport
    /// emits it at the end of its size allocation, after placing the list,
    /// and the reallocation a new value asks for is dropped there. The
    /// adjustment then claimed the bottom while the list was still drawn
    /// at the old offset, so a message just sent sat below the window and
    /// scrolling down could not reach it (it was "at the bottom" already)
    /// until scrolling up moved the list again.
    fn queue_scroll_settle(self: &Rc<Self>) {
        if std::mem::replace(&mut self.chat.borrow_mut().settle_queued, true) {
            return;
        }
        let app = self.clone();
        glib::idle_add_local_once(move || {
            app.chat.borrow_mut().settle_queued = false;
            // A message jumped to stays in the middle while heights settle
            // (its row found again by id: it may have been rebuilt).
            let pinned = {
                let chat = app.chat.borrow();
                chat.pin
                    .filter(|(_, until)| std::time::Instant::now() < *until)
                    .and_then(|(id, _)| chat.rows.iter().find(|entry| entry.id == id).map(|entry| entry.row.clone()))
            };
            if let Some(row) = pinned {
                app.scroll_row_to_centre(&row);
                return;
            }
            app.chat.borrow_mut().pin = None;
            let adjustment = app.messages_scroll.vadjustment();
            if app.chat.borrow().at_bottom
                && !app.gliding_up()
                && !crate::smooth_scroll::gliding_to_end(&app.messages_scroll)
            {
                adjustment.set_value(adjustment.upper() - adjustment.page_size());
            }
        });
    }

    /// A scroll up is under way. Its first frames are still near enough to
    /// the bottom to count as there; following the bottom then (rows going
    /// in above, a picture arriving) pulled the view back.
    fn gliding_up(&self) -> bool {
        crate::smooth_scroll::glide_state(&self.messages_scroll)
            .is_some_and(|(target, _)| target < self.messages_scroll.vadjustment().value() - 1.0)
            || crate::autoscroll::going_up(&self.messages_scroll)
            // A touchpad's, which GTK moves by itself.
            || self.chat.borrow().scrolled_up.is_some_and(|at| at.elapsed() < std::time::Duration::from_millis(300))
    }

    /// Keeps what is on screen in place while the chat's width changes (a
    /// side panel opening or closing rewraps every message): at the bottom
    /// it stays at the bottom, otherwise the message at the top of the view
    /// keeps its place, for the frames the new layout takes to settle.
    pub(crate) fn hold_scroll_through_resize(self: &Rc<Self>) {
        const FRAMES: u32 = 30;
        let adjustment = self.messages_scroll.vadjustment();
        let at_bottom = self.chat.borrow().at_bottom;
        let anchor = (!at_bottom)
            .then(|| {
                let top = adjustment.value();
                self.chat.borrow().rows.iter().find_map(|entry| {
                    let bounds = entry.row.compute_bounds(&self.messages_column)?;
                    let y = f64::from(bounds.y());
                    (y + f64::from(bounds.height()) > top).then(|| (entry.row.downgrade(), y - top))
                })
            })
            .flatten();
        let left = std::cell::Cell::new(FRAMES);
        let list = self.chat.borrow().list_epoch;
        let app = Rc::downgrade(self);
        self.messages_scroll.add_tick_callback(move |_, _| {
            let Some(app) = app.upgrade() else {
                return glib::ControlFlow::Break;
            };
            // Scrolled up meanwhile, or another channel: not to be undone.
            {
                let chat = app.chat.borrow();
                if chat.list_epoch != list || (at_bottom && !chat.at_bottom) {
                    return glib::ControlFlow::Break;
                }
            }
            let adjustment = app.messages_scroll.vadjustment();
            match &anchor {
                Some((row, offset)) => {
                    if let Some(bounds) = row.upgrade().and_then(|row| row.compute_bounds(&app.messages_column)) {
                        let value = f64::from(bounds.y()) - offset;
                        if (adjustment.value() - value).abs() > 0.5 {
                            adjustment.set_value(value);
                        }
                    }
                }
                None if at_bottom => {
                    adjustment.set_value(adjustment.upper() - adjustment.page_size());
                }
                None => {}
            }
            left.set(left.get() - 1);
            if left.get() == 0 { glib::ControlFlow::Break } else { glib::ControlFlow::Continue }
        });
    }

    fn scroll_to_bottom(self: &Rc<Self>) {
        self.chat.borrow_mut().at_bottom = true;
        let adjustment = self.messages_scroll.vadjustment();
        adjustment.set_value(adjustment.upper() - adjustment.page_size());
        // Layout has not run for rows added this cycle; go again after it.
        self.queue_scroll_settle();
        // Hide the jump button now (setting the same value fires no scroll
        // event, so it would otherwise linger).
        self.update_present();
    }

    /// Shows the selected channel, or the right placeholder. Rebuilds the
    /// list only when the channel changed.
    pub(crate) fn render_messages(self: &Rc<Self>) {
        self.check_call_window();
        let Some((dm_mode, selected)) =
            self.with_session(|session| (session.dm_mode, session.selected_channel))
        else {
            return;
        };

        let Some(channel_id) = selected else {
            if let Some((account, ..)) = self.active() {
                crate::logger::set_viewed(account, None);
            }
            self.note_place();
            self.chat.borrow_mut().channel = None;
            if dm_mode {
                crate::stalls::step("friends page", || self.content_stack.set_visible_child_name("friends"));
                crate::stalls::step("friends", || self.render_friends());
            } else {
                self.content_stack.set_visible_child_name("chat");
                self.show_placeholder(
                    crate::widgets::first_icon(&["chat-bubbles-empty-symbolic", "user-available-symbolic"]),
                    "No Channel Selected",
                    "Pick a channel from the sidebar.",
                );
            }
            return;
        };
        self.content_stack.set_visible_child_name("chat");

        // Voice channels show the call alone; a DM with a call up shows it
        // above its chat.
        match self.call_layout(channel_id) {
            crate::voice::CallLayout::Only => {
                self.note_place();
                self.chat.borrow_mut().channel = None;
                self.render_voice_view(channel_id);
                return;
            }
            crate::voice::CallLayout::WithChat | crate::voice::CallLayout::Beside => {
                self.render_voice_view(channel_id)
            }
            crate::voice::CallLayout::Hidden => {
                self.set_call_layout(crate::voice::CallLayout::Hidden);
            }
        }

        if self.chat.borrow().channel == Some(channel_id) {
            return;
        }
        self.rebuild_messages(channel_id);
    }

    /// Redraws the open channel's messages, so their times follow a
    /// changed clock setting.
    pub(crate) fn redraw_times(self: &Rc<Self>) {
        if self.chat.borrow().channel.is_some() {
            self.chat.borrow_mut().channel = None;
            self.render_messages();
        }
    }

    fn show_placeholder(&self, icon: &str, title: &str, description: &str) {
        clear_box(&self.chat_placeholder);
        self.chat_placeholder
            .append(&empty_state(icon, title, description));
        self.message_stack.set_visible_child_name("placeholder");
    }

    /// How many messages the chat has rows for.
    pub(crate) fn messages_shown(&self) -> usize {
        self.chat.borrow().rows.len()
    }

    /// Nothing in place of another channel's messages, until
    /// [`Self::render_messages`] shows those of the one selected now.
    pub(crate) fn clear_messages(&self) {
        let selected = self.with_session(|session| session.selected_channel).flatten();
        if selected.is_some() && self.chat.borrow().channel != selected {
            self.content_stack.set_visible_child_name("chat");
            self.message_stack.set_visible_child_name("blank");
        }
    }

    fn show_message_list(&self) {
        self.message_stack.set_visible_child_name("messages");
    }

    /// For demos: at the newest message, as if it had been scrolled there.
    pub(crate) fn jump_to_end_for_test(self: &Rc<Self>) {
        {
            let mut chat = self.chat.borrow_mut();
            if let Some(channel) = chat.channel {
                chat.places.remove(&channel);
            }
        }
        self.scroll_to_bottom();
    }

    /// Remembers where the channel shown is scrolled to, before it is left.
    fn note_place(&self) {
        let mut chat = self.chat.borrow_mut();
        let Some(channel) = chat.channel else { return };
        // Left again before it was back there: that still stands.
        if chat.back_to.is_some() || chat.rows.is_empty() {
            return;
        }
        let place = {
            let keeper = chat.keeper.borrow();
            keeper.anchor().and_then(|anchor| {
                let row = anchor.row.upgrade()?;
                let entry = chat.rows.iter().find(|entry| entry.row == row)?;
                Some((entry.id, anchor.offset))
            })
        };
        match place.filter(|_| !chat.at_bottom) {
            Some(place) => chat.places.insert(channel, place),
            None => chat.places.remove(&channel),
        };
    }

    /// The message a channel was left at, if it was scrolled up.
    pub(crate) fn left_at(&self, channel: Snowflake) -> Option<Snowflake> {
        self.chat.borrow().places.get(&channel).map(|(message, _)| *message)
    }

    fn rebuild_messages(self: &Rc<Self>, channel_id: Snowflake) {
        if self.chat.borrow().channel != Some(channel_id) {
            self.note_place();
        }
        self.share_channel_changed(channel_id);
        crate::autoscroll::stop();
        crate::smooth_scroll::stop(&self.messages_scroll);
        if let Some((account, ..)) = self.active() {
            crate::logger::set_viewed(account, Some(channel_id));
            // Off the main thread: the log is big, and a click must not wait
            // for it. What it adds comes a moment after.
            self.merge_logged_later(account, channel_id);
        }
        self.hide_toolbar();
        crate::stalls::step("old rows", || {
            // A page of older rows leaves whole; its rows are let go of one
            // by one, and it after them.
            let pages = self.messages_history.clear();
            let rows = std::mem::take(&mut self.chat.borrow_mut().rows);
            clear_list(&self.messages_list);
            let rows = rows.into_iter().map(|entry| entry.row.upcast());
            crate::widgets::drop_later(pages.into_iter().chain(rows).collect());
        });
        {
            let mut chat = self.chat.borrow_mut();
            chat.channel = Some(channel_id);
            chat.building_older = false;
            chat.older_wanted = false;
            chat.ahead = false;
            chat.list_epoch += 1;
            chat.keeper.borrow_mut().clear();
            chat.at_bottom = true;
            chat.back_to = None;
        }
        let Some((_, _, store)) = self.active() else {
            return;
        };
        let place = self.chat.borrow().places.get(&channel_id).copied().and_then(|(message, offset)| {
            // What is far below goes, rather than all of it being built now.
            let found = store.write(|state| state.messages.get_mut(&channel_id)?.end_near(message, ROWS_BELOW_PLACE));
            Some((found?, offset))
        });
        let (loading, failed) = self
            .with_session(|session| {
                session
                    .history
                    .get(&channel_id)
                    .map_or((false, false), |history| (history.loading, history.failed))
            })
            .unwrap_or_default();

        // What fills the window now; the rest a few each frame after it.
        let first = first_rows(self.window.height());
        let mut unbuilt = false;
        let entries = store.read(|state| {
            let messages = state
                .messages
                .get(&channel_id)
                .map(|buffer| buffer.messages())
                .unwrap_or(&[]);
            let started = std::time::Instant::now();
            let budget = ROW_COST.get().opening();
            let mut entries = Vec::with_capacity(first.min(messages.len()));
            // The newest first: those are at the bottom, where it opens.
            for index in (messages.len().saturating_sub(first)..messages.len()).rev() {
                let previous = (index > 0).then(|| &messages[index - 1]);
                entries.push(self.build_entry(&messages[index], previous, state));
                let took = started.elapsed();
                if another_is_too_much(took, entries.len(), budget) && !Together::FILLING.another(took, entries.len()) {
                    break;
                }
            }
            crate::stalls::mark(format!("{} rows", entries.len()), Some(started.elapsed()));
            crate::frame_share::spend(started.elapsed());
            unbuilt = entries.len() < messages.len();
            entries.reverse();
            entries
        });

        if entries.is_empty() && failed {
            self.show_history_failed(channel_id);
        } else if store.read(|state| state.channels.get(&channel_id).is_some_and(|channel| channel.kind.is_forum())) {
            self.show_posts(channel_id);
        } else if entries.is_empty() && !loading {
            let (title, description) = store.read(|state| empty_channel(state, channel_id));
            self.show_placeholder(
                crate::widgets::first_icon(&["chat-bubbles-empty-symbolic", "user-available-symbolic"]),
                title,
                description,
            );
        } else {
            self.show_message_list();
        }
        for entry in &entries {
            self.messages_list.append(&entry.row);
        }
        let built = entries.len();
        self.chat.borrow_mut().rows = entries;
        self.set_history_loading(loading);
        self.scroll_to_bottom();
        if let Some((message, _)) = place {
            self.build_down_to(message);
            let mut chat = self.chat.borrow_mut();
            chat.at_bottom = false;
            chat.back_to = place;
        }
        self.update_present();
        self.sync_new_bar();
        self.fill_sooner(unbuilt);
        self.sync_channel_start();
        if unbuilt {
            self.build_older(channel_id, INITIAL_ROWS.saturating_sub(built), false);
        } else {
            self.fill_view(channel_id);
        }
    }

    /// Has the rows of a channel just opened built with more of each frame,
    /// until they fill the view or [`FILLING_AT_MOST`] is over.
    fn fill_sooner(self: &Rc<Self>, unbuilt: bool) {
        let since = unbuilt.then(std::time::Instant::now);
        self.chat.borrow_mut().filling = since;
        if !unbuilt {
            return;
        }
        let app = Rc::downgrade(self);
        glib::timeout_add_local_once(FILLING_AT_MOST, move || {
            if let Some(app) = app.upgrade()
                && app.chat.borrow().filling == since
            {
                app.view_is_full();
            }
        });
    }

    /// The end of what [`Self::fill_sooner`] began.
    fn view_is_full(self: &Rc<Self>) {
        let Some(since) = self.chat.borrow_mut().filling.take() else {
            return;
        };
        tracing::info!(took = ?since.elapsed(), rows = self.messages_shown(), "a view of messages was filled");
    }

    /// Asks for older messages at once when those there leave a part of the
    /// view empty (a tall window, short messages). Its scroll adjustment does
    /// not change then, whatever goes in, so nothing else would ask.
    fn fill_view(self: &Rc<Self>, channel_id: Snowflake) {
        let epoch = self.chat.borrow().list_epoch;
        let app = Rc::downgrade(self);
        // The rows just added have their heights after the next layout.
        let frames = std::cell::Cell::new(2);
        self.messages_scroll.add_tick_callback(move |scroll, _| {
            let Some(app) = app.upgrade() else {
                return glib::ControlFlow::Break;
            };
            {
                let chat = app.chat.borrow();
                if chat.list_epoch != epoch || chat.channel != Some(channel_id) {
                    return glib::ControlFlow::Break;
                }
            }
            if frames.get() > 0 {
                frames.set(frames.get() - 1);
                return glib::ControlFlow::Continue;
            }
            let adjustment = scroll.vadjustment();
            if adjustment.page_size() > 1.0 && adjustment.upper() <= adjustment.page_size() + 1.0 {
                app.queue_load_older();
            }
            glib::ControlFlow::Break
        });
    }

    /// Whether the open channel's window stops short of the present.
    pub(crate) fn detached(&self, channel_id: Snowflake) -> bool {
        self.active().is_some_and(|(_, _, store)| {
            store.read(|state| {
                state
                    .messages
                    .get(&channel_id)
                    .is_some_and(|buffer| buffer.is_detached())
            })
        })
    }

    fn update_present(&self) {
        let (channel, at_bottom) = {
            let chat = self.chat.borrow();
            (chat.channel, chat.at_bottom)
        };
        // Shown whenever scrolled up at all, or when the window has slid away
        // from the present (so the latest is one click away either way).
        let show = channel.is_some_and(|channel| !at_bottom || self.detached(channel))
            && !crate::smooth_scroll::gliding_to_end(&self.messages_scroll);
        let Some(button) = self.chat.borrow().present.clone() else {
            return;
        };
        if show == button.can_target() && show == !button.has_css_class("kc-away") {
            return;
        }
        // It comes up and drops away (style.rs), and takes no click then.
        button.set_can_target(show);
        if show {
            button.set_visible(true);
            // Once it has been styled as away, or there is no way to go.
            button.add_tick_callback(|button, _| {
                if button.can_target() {
                    button.remove_css_class("kc-away");
                }
                glib::ControlFlow::Break
            });
        } else {
            button.add_css_class("kc-away");
            let button = button.downgrade();
            glib::timeout_add_local_once(std::time::Duration::from_millis(400), move || {
                if let Some(button) = button.upgrade()
                    && !button.can_target()
                {
                    button.set_visible(false);
                }
            });
        }
    }

    /// Fetches the page after the newest message shown, for a window loaded
    /// around an older message.
    fn load_newer(self: &Rc<Self>) {
        let Some(channel_id) = self.chat.borrow().channel else {
            return;
        };
        if self.chat.borrow().newer_loading
            || !self.detached(channel_id)
            // On the way to the newest page itself.
            || crate::smooth_scroll::gliding_to_end(&self.messages_scroll)
        {
            return;
        }
        let Some(newest_shown) = self.chat.borrow().rows.last().map(|entry| entry.id) else {
            return;
        };
        let Some((_, http, store)) = self.active() else {
            return;
        };
        self.chat.borrow_mut().newer_loading = true;
        let page = scroll_page(self.window.height());
        self.spawn(
            async move { http.messages_after(channel_id, page, newest_shown).await },
            move |app, result| {
                app.chat.borrow_mut().newer_loading = false;
                match result {
                    Ok(messages) => {
                        let full_page = messages.len() >= page as usize;
                        let mut ids: Vec<_> = messages.iter().map(|message| message.id).collect();
                        ids.sort();
                        store.write(|state| state.load_newer(channel_id, messages, full_page));
                        // Rows go in below the reading position, which stays
                        // put; scrolling on fetches the next page.
                        app.chat.borrow_mut().at_bottom = false;
                        for id in ids {
                            app.message_added(channel_id, id);
                        }
                        app.update_present();
                    }
                    Err(error) => {
                        app.set_status(&format!("Could not load newer messages: {error}"))
                    }
                }
            },
        );
    }

    /// A message is being sent to `channel_id`: if the view is on older
    /// messages, go to the present, where it will appear.
    pub(crate) fn follow_sent_message(self: &Rc<Self>, channel_id: Snowflake) {
        if self.chat.borrow().channel == Some(channel_id) && self.detached(channel_id) {
            self.jump_to_present();
        }
    }

    /// Leaves a window of older messages for the channel's newest ones.
    pub(crate) fn jump_to_present(self: &Rc<Self>) {
        let Some(channel_id) = self.chat.borrow().channel else {
            return;
        };
        let Some((_, http, store)) = self.active() else {
            return;
        };
        if let Some(button) = &self.chat.borrow().present {
            button.set_sensitive(false);
        }
        // Drop the old window now, so messages arriving meanwhile (one just
        // sent, say) are kept and merge with the page fetched below. The rows
        // on screen stay until that page is in.
        store.write(|state| state.messages.remove(&channel_id));
        {
            let mut chat = self.chat.borrow_mut();
            chat.channel = None;
            chat.back_to = None;
            chat.places.remove(&channel_id);
        }
        self.with_session_mut(|session| {
            session.history.insert(channel_id, Default::default());
        });
        let first_page = initial_page(self.window.height());
        self.spawn(
            async move { http.messages(channel_id, first_page, None).await },
            move |app, result| {
                if let Some(button) = &app.chat.borrow().present {
                    button.set_sensitive(true);
                }
                match result {
                    Ok(messages) => {
                        store.write(|state| state.load_history(channel_id, messages));
                        app.render_messages();
                    }
                    Err(error) => {
                        app.set_status(&format!("Could not load the newest messages: {error}"));
                        app.render_messages();
                    }
                }
            },
        );
    }

    pub(crate) fn build_entry(
        self: &Rc<Self>,
        message: &Message,
        previous: Option<&Message>,
        state: &State,
    ) -> RowEntry {
        let new = self.new_messages.line_above(message, previous);
        let headed = new || !previous.is_some_and(|previous| continues(previous, message));
        // A message still being sent has no time yet (day 0): it is today's,
        // not the start of a nameless day.
        let day = day_key(&message.timestamp);
        let divider = previous
            .map(|previous| day_key(&previous.timestamp))
            .is_some_and(|before| before != 0 && day != 0 && before != day);
        let (row, body) = self.message_row(message, headed, (divider, new), state);
        self.mark_share_row(&body, message.id);
        // Rebuilt while highlighted after a jump: keep the highlight.
        if let Some((id, started)) = self.chat.borrow().flash
            && id == message.id
        {
            show_flash(&body, started);
        }
        RowEntry {
            id: message.id,
            row,
            body,
        }
    }

    /// A message arrived in the open channel.
    pub(crate) fn message_added(self: &Rc<Self>, channel_id: Snowflake, message_id: Snowflake) {
        if self.chat.borrow().channel != Some(channel_id) {
            return;
        }
        let Some((_, _, store)) = self.active() else {
            return;
        };
        let position = self
            .chat
            .borrow()
            .rows
            .partition_point(|entry| entry.id < message_id);
        if self
            .chat
            .borrow()
            .rows
            .get(position)
            .is_some_and(|entry| entry.id == message_id)
        {
            self.message_updated(channel_id, message_id);
            return;
        }
        // A message older than everything shown belongs to scroll-back.
        if position == 0 && !self.chat.borrow().rows.is_empty() {
            return;
        }

        // Answered: all before it was read. Else, out of sight, it is new.
        let own = store.read(|state| {
            let messages = state.messages.get(&channel_id)?.messages();
            let at = messages.binary_search_by_key(&message_id, |message| message.id).ok()?;
            Some(Some(messages[at].author.id) == state.my_id())
        });
        match own {
            Some(true) => self.forget_unread(),
            Some(false) => self.note_arrival(channel_id, message_id),
            _ => {}
        }

        let entry = store.read(|state| {
            let buffer = state.messages.get(&channel_id)?;
            let messages = buffer.messages();
            let index = messages
                .binary_search_by_key(&message_id, |message| message.id)
                .ok()?;
            let previous = (index > 0).then(|| &messages[index - 1]);
            Some(self.build_entry(&messages[index], previous, state))
        });
        let Some(entry) = entry else {
            return;
        };
        self.show_message_list();
        // Only fades: a message moving into place would fight the scrolling.
        crate::motion::arrive(&entry.row, "kc-arrive-message");
        self.place_row(position, &entry.row);
        self.chat.borrow_mut().rows.insert(position, entry);
        self.refresh_grouping(channel_id, position + 1);

        let at_bottom = self.chat.borrow().at_bottom;
        if at_bottom {
            self.scroll_to_bottom();
            if self.window.is_active() {
                self.ack_channel(channel_id);
            }
        }
    }

    /// Rebuilds the row of an edited message (content, embeds, reactions).
    pub(crate) fn message_updated(self: &Rc<Self>, channel_id: Snowflake, message_id: Snowflake) {
        if self.chat.borrow().channel != Some(channel_id) {
            return;
        }
        let Some(position) = self
            .chat
            .borrow()
            .rows
            .iter()
            .position(|entry| entry.id == message_id)
        else {
            return;
        };
        self.rebuild_row(channel_id, position);
    }

    /// A message's reactions changed, and nothing else of it. The ones shown
    /// stay where they are and change their number: made anew, the one just
    /// clicked shrank, sprang back and lost the pointer for a moment.
    pub(crate) fn reactions_updated(self: &Rc<Self>, channel_id: Snowflake, message_id: Snowflake) {
        if self.chat.borrow().channel != Some(channel_id) {
            return;
        }
        let body = self.chat.borrow().rows.iter().find(|entry| entry.id == message_id).map(|entry| entry.body.clone());
        let Some(body) = body else {
            return;
        };
        let message = self.active().and_then(|(_, _, store)| {
            store.read(|state| {
                let messages = state.messages.get(&channel_id)?.messages();
                let index = messages.binary_search_by_key(&message_id, |message| message.id).ok()?;
                Some(messages[index].clone())
            })
        });
        let wrap = find_class(body.upcast_ref(), "kc-reactions").and_downcast::<adw::WrapBox>();
        // The first one, or none left: the row as a whole.
        let (Some(message), Some(wrap)) = (message.filter(|message| !message.reactions.is_empty()), wrap) else {
            self.message_updated(channel_id, message_id);
            return;
        };
        let new = new_reactions(&message);
        // They may go onto another line: the view holds, as for an edit.
        self.take_anchor_now();
        let mut old: Vec<gtk::ToggleButton> = Vec::new();
        let mut child = wrap.first_child();
        while let Some(widget) = child {
            child = widget.next_sibling();
            old.extend(widget.downcast::<gtk::ToggleButton>().ok());
        }
        let mut before: Option<gtk::ToggleButton> = None;
        for (reaction, new) in message.reactions.iter().zip(new) {
            let key = reaction_key(reaction);
            let kept = old.iter().position(|chip| {
                chip.widget_name() == key.as_str() && chip.has_css_class("kc-only-super") == reaction.burst_only()
            });
            let chip = match kept {
                Some(at) => {
                    let chip = old.remove(at);
                    self.update_chip(&chip, &message, reaction, &key);
                    chip
                }
                None => {
                    let chip = self.reaction_chip(&message, reaction);
                    if new {
                        crate::motion::arrive(&chip, "kc-arrive-chip");
                    }
                    wrap.insert_child_after(&chip, before.as_ref());
                    chip
                }
            };
            before = Some(chip);
        }
        for chip in old {
            // Not to a neighbour, which the list would scroll to.
            if chip.has_focus() {
                gtk::prelude::GtkWindowExt::set_focus(&self.window, None::<&gtk::Widget>);
            }
            wrap.remove(&chip);
        }
    }

    /// A reaction's new number, and whether it is ours too.
    fn update_chip(self: &Rc<Self>, chip: &gtk::ToggleButton, message: &Message, reaction: &Reaction, key: &str) {
        if chip.is_active() != reaction.me {
            chip.set_active(reaction.me);
        }
        let count = find_class(chip.upcast_ref(), "kc-reaction-count").and_downcast::<gtk::Label>();
        let text = reaction.count.to_string();
        if let Some(count) = count.filter(|count| count.text() != text.as_str()) {
            count.set_text(&text);
            let faces = find_class(chip.upcast_ref(), "kc-reaction-faces").and_downcast::<gtk::Box>();
            self.refresh_faces(chip, faces.as_ref(), message, reaction, key);
        }
    }

    pub(crate) fn message_deleted(self: &Rc<Self>, channel_id: Snowflake, message_id: Snowflake) {
        if self.chat.borrow().channel != Some(channel_id) {
            return;
        }
        let removed = {
            let mut chat = self.chat.borrow_mut();
            chat.rows
                .iter()
                .position(|entry| entry.id == message_id)
                .map(|position| (position, chat.rows.remove(position)))
        };
        if let Some((position, entry)) = removed {
            remove_row(&entry.row);
            // The next row may now start a group or lose its day divider.
            self.refresh_grouping(channel_id, position);
        }
    }

    /// Rebuilds the row at `position` if its header or divider state no
    /// longer matches its neighbours.
    fn refresh_grouping(self: &Rc<Self>, channel_id: Snowflake, position: usize) {
        if position < self.chat.borrow().rows.len() {
            self.rebuild_row(channel_id, position);
        }
    }

    fn rebuild_row(self: &Rc<Self>, channel_id: Snowflake, position: usize) {
        let Some((_, _, store)) = self.active() else {
            return;
        };
        let Some(message_id) = self.chat.borrow().rows.get(position).map(|entry| entry.id) else {
            return;
        };
        let entry = store.read(|state| {
            let messages = state.messages.get(&channel_id)?.messages();
            let index = messages
                .binary_search_by_key(&message_id, |message| message.id)
                .ok()?;
            let previous = (index > 0).then(|| &messages[index - 1]);
            Some(self.build_entry(&messages[index], previous, state))
        });
        let Some(entry) = entry else {
            return;
        };
        // Whether the row holds the focus (a poll answer just clicked, say):
        // its content going away sends the focus elsewhere, which scrolls
        // to it.
        let adjustment = self.messages_scroll.vadjustment();
        let value = adjustment.value();
        let row = self.chat.borrow().rows[position].row.clone();
        let had_focus = gtk::prelude::GtkWindowExt::focus(&self.window)
            .is_some_and(|focus| focus == row || focus.is_ancestor(&row));
        // "At the bottom" allows a little slack, so new messages keep the
        // view down; but when it is your own click that changed the row (a
        // poll vote), only a view right at the bottom follows it there.
        if had_focus && adjustment.upper() - adjustment.page_size() - value > 2.0 {
            self.chat.borrow_mut().at_bottom = false;
        }
        // The message being read, from the list as it is now. The view then
        // holds through the new content's layout (`scroll_anchor`).
        self.take_anchor_now();
        // Let go of the focus first: taken from under it, it goes to a
        // neighbour, and the list scrolls that into view (for a tall poll,
        // away from where you were).
        if had_focus {
            gtk::prelude::GtkWindowExt::set_focus(&self.window, None::<&gtk::Widget>);
        }
        // The row stays and takes the new content. A new row put in its
        // place would have GTK style every row after it afresh (see
        // `history_stack`): an edit or a reaction far up a long
        // conversation held the window for as long as a page loading did.
        let content = entry.row.child();
        entry.row.set_child(gtk::Widget::NONE);
        // A website's video playing in it carries on in the new content.
        let video = crate::web_video::leave(row.upcast_ref());
        let files = crate::video_player::leave(row.upcast_ref());
        row.set_child(content.as_ref());
        if let Some(video) = video {
            crate::web_video::enter(video, row.upcast_ref());
        }
        self.enter_inline(files, row.upcast_ref());
        // Its toolbar stays with it.
        {
            let mut hover = self.hover.borrow_mut();
            if hover.message == Some(message_id) {
                entry.body.add_css_class("kc-hovered");
                hover.anchor = Some(entry.body.downgrade());
            }
        }
        self.chat.borrow_mut().rows[position].body = entry.body;
    }

    /// The index of the row shown at `y` in the message column, if any.
    pub(crate) fn row_at_y(&self, y: f64) -> Option<usize> {
        let chat = self.chat.borrow();
        let span = |index: usize| {
            let bounds = chat.rows[index].row.compute_bounds(&self.messages_column)?;
            Some((f64::from(bounds.y()), f64::from(bounds.y() + bounds.height())))
        };
        span_at(chat.rows.len(), y, span)
    }

    /// Puts `row` in the lists as the one at `position` of the rows shown
    /// (before it is added to them): ahead of the row now there, in that
    /// row's list, or at the end of the newest list.
    fn place_row(&self, position: usize, row: &gtk::ListBoxRow) {
        let next = self.chat.borrow().rows.get(position).map(|entry| entry.row.clone());
        let place = next.and_then(|next| Some((next.parent().and_downcast::<gtk::ListBox>()?, next.index())));
        match place {
            Some((list, index)) => list.insert(row, index),
            None => self.messages_list.append(row),
        }
    }

    /// After each layout, before the paint: keeps the bottom or the message
    /// being read where it was, from the places just laid out (see
    /// [`crate::scroll_anchor::settle`]).
    fn settle_scroll_after_layout(&self) {
        use crate::scroll_anchor::{hold, settle};
        // Before the chat is borrowed: it looks there too.
        let gliding_up = self.gliding_up();
        let (how, keeper) = {
            let mut chat = self.chat.borrow_mut();
            let pinned = chat.pin.is_some_and(|(_, until)| std::time::Instant::now() < until);
            let back = chat.back_to.and_then(|(id, offset)| {
                let row = chat.rows.iter().find(|entry| entry.id == id)?.row.clone();
                (row.is_mapped() && row.height() > 1).then_some((row, offset))
            });
            if let Some((row, offset)) = back {
                chat.keeper.borrow_mut().hold_row(&row, offset, self.messages_scroll.vadjustment().value());
                chat.back_to = None;
                chat.at_bottom = false;
            }
            let anchored = chat.keeper.borrow().anchor().is_some();
            (hold(pinned, chat.at_bottom && !gliding_up, anchored), chat.keeper.clone())
        };
        if how == crate::scroll_anchor::Hold::Pinned {
            // Here and not a moment later: older messages going in above
            // would show for a frame with the one jumped to pushed away.
            let row = {
                let chat = self.chat.borrow();
                chat.pin.and_then(|(id, _)| chat.rows.iter().find(|entry| entry.id == id).map(|entry| entry.row.clone()))
            };
            if let Some(value) = row.filter(|row| row.is_mapped() && row.height() > 1).and_then(|row| self.centring(&row)) {
                let adjustment = self.messages_scroll.vadjustment();
                if (adjustment.value() - value).abs() > 0.5 {
                    adjustment.set_value(value);
                }
            }
        }
        let moved = settle(&keeper, &self.messages_scroll, how);
        if moved != 0.0 {
            // A glide under way goes on from the moved view.
            crate::smooth_scroll::shift(&self.messages_scroll, moved);
        }
    }

    /// Makes sure there is a message being read before rows change (see
    /// [`crate::scroll_anchor::Keeper::ensure`]).
    pub(crate) fn take_anchor_now(&self) {
        let chat = self.chat.borrow();
        let keeper = chat.keeper.clone();
        keeper
            .borrow_mut()
            .ensure(chat.rows.len(), &|index| chat.rows[index].row.clone(), &self.messages_scroll);
    }

    /// The first messages of `channel_id` could not be fetched, after
    /// several tries. It counts as not opened yet, so opening it again asks
    /// again; if it is open, it says so and offers to.
    pub(crate) fn history_failed(self: &Rc<Self>, account: crate::session::AccountId, channel_id: Snowflake, refused: bool) {
        self.with_account_session_mut(account, |session| {
            session.fetched.remove(&channel_id);
            let history = session.history.entry(channel_id).or_default();
            history.loading = false;
            history.failed = true;
            history.refused = refused;
        });
        let open = self.active().is_some_and(|(active, ..)| active == account)
            && self.chat.borrow().channel == Some(channel_id);
        if !open {
            return;
        }
        self.set_history_loading(false);
        if self.chat.borrow().rows.is_empty() {
            self.show_history_failed(channel_id);
        }
    }

    fn show_history_failed(self: &Rc<Self>, channel_id: Snowflake) {
        let refused = self.with_session(|session| session.history.get(&channel_id).is_some_and(|history| history.refused));
        if refused.unwrap_or(false) {
            self.show_placeholder(
                crate::widgets::first_icon(&["channel-secure-symbolic", "dialog-warning-symbolic"]),
                "You Can't Read This Channel",
                "Discord did not allow its messages to be read.",
            );
            return;
        }
        self.show_placeholder(
            crate::widgets::first_icon(&["network-error-symbolic", "dialog-warning-symbolic"]),
            "Messages Did Not Load",
            "Discord did not answer.",
        );
        let again = gtk::Button::with_label("Try Again");
        again.add_css_class("pill");
        again.set_halign(gtk::Align::Center);
        let app = Rc::downgrade(self);
        again.connect_clicked(move |_| {
            let Some(app) = app.upgrade() else { return };
            let channel = app
                .with_session(|session| session.store.read(|state| state.channels.get(&channel_id).cloned()))
                .flatten();
            if let Some(channel) = channel {
                app.chat.borrow_mut().channel = None;
                app.open_channel(channel);
            }
        });
        self.chat_placeholder.append(&again);
    }

    /// History for the open channel arrived: build what is not shown yet.
    pub(crate) fn history_loaded(self: &Rc<Self>, channel_id: Snowflake) {
        self.with_session_mut(|session| {
            let history = session.history.entry(channel_id).or_default();
            history.loading = false;
            history.failed = false;
        });
        if self.chat.borrow().channel != Some(channel_id) {
            return;
        }
        self.set_history_loading(false);

        if self.chat.borrow().rows.is_empty() {
            // First page for this channel.
            self.chat.borrow_mut().channel = None;
            self.render_messages();
            self.take_pending_jump(channel_id);
            self.look_ahead(channel_id);
            return;
        }
        // Scrolling far back may have unloaded the distant (newest) messages
        // from the store; drop the matching rows first (they are below the
        // viewport, so this frees memory without moving the view).
        self.trim_to_store(channel_id);
        self.sync_new_bar();
        self.build_older(channel_id, PAGE as usize, true);
    }

    /// A second after a chat was opened, and once only, loads the page above
    /// it: the first is about as high as the window (as many as the web client
    /// asks for), so that the first scroll up always had to wait. Channels
    /// only clicked through ask for nothing more.
    pub(crate) fn look_ahead(self: &Rc<Self>, channel_id: Snowflake) {
        let app = Rc::downgrade(self);
        glib::timeout_add_local_once(std::time::Duration::from_secs(1), move || {
            let Some(app) = app.upgrade() else { return };
            let adjustment = app.messages_scroll.vadjustment();
            {
                let mut chat = app.chat.borrow_mut();
                let still = chat.channel == Some(channel_id) && !chat.rows.is_empty() && !chat.ahead;
                if !still || !chat.at_bottom || adjustment.value() >= prefetch_distance(adjustment.page_size()) {
                    return;
                }
                chat.ahead = true;
                // Rows of the first page still being built: after those.
                chat.older_wanted = chat.building_older;
            }
            app.queue_load_older();
        });
    }

    /// Builds the rows of up to `most` of the messages the store has from
    /// before the oldest one shown, a few each frame: all at once, a page
    /// held the window for several frames in the middle of a scroll. The
    /// view holds its place through each (`scroll_anchor`). With `go_on`,
    /// more is asked for if the view is near the top when done; a channel
    /// just opened asks Discord for nothing until it is scrolled.
    fn build_older(self: &Rc<Self>, channel_id: Snowflake, most: usize, go_on: bool) {
        let epoch = {
            let mut chat = self.chat.borrow_mut();
            if std::mem::replace(&mut chat.building_older, true) {
                return;
            }
            chat.list_epoch
        };
        let left = std::cell::Cell::new(most);
        let first = std::cell::Cell::new(true);
        // Whether any rows went in: the last slice is nearly always empty,
        // as a page is smaller than `most`.
        let any = std::cell::Cell::new(false);
        let app = Rc::downgrade(self);
        // The frame that shows a channel just opened has enough to lay out.
        let opening = std::cell::Cell::new(!go_on);
        let was_at = std::cell::Cell::new(f64::NAN);
        self.messages_scroll.add_tick_callback(move |_, clock| {
            let Some(app) = app.upgrade() else {
                return glib::ControlFlow::Break;
            };
            if opening.replace(false) {
                return glib::ControlFlow::Continue;
            }
            // Another list is shown now (it cleared the flag itself).
            if app.chat.borrow().list_epoch != epoch {
                return glib::ControlFlow::Break;
            }
            // Parts of the messages before are made in this frame.
            if crate::widgets::filling_later() {
                return glib::ControlFlow::Continue;
            }
            // Nothing to scroll yet: what is missing is missing on screen.
            let adjustment = app.messages_scroll.vadjustment();
            let full = adjustment.page_size() > 1.0 && adjustment.upper() > adjustment.page_size() + 1.0;
            if full {
                app.view_is_full();
            }
            // Where rows make a frame late, they go in while the view stands
            // still (between two turns of the wheel, too), not in the middle
            // of a movement, as long as there is enough above to scroll into.
            // Told by what is below: rows going in above change the rest.
            let below = adjustment.upper() - adjustment.value();
            let still = crate::scroll_watch::still(was_at.replace(below), below);
            if full && !still && Together::shows() && adjustment.value() > ENOUGH_ABOVE * adjustment.page_size() {
                return glib::ControlFlow::Continue;
            }
            let budget = if app.chat.borrow().filling.is_some() {
                ROW_COST.get().filling()
            } else if !full {
                ROW_COST.get().opening()
            } else {
                ROW_COST.get().budget(clock.refresh_info(clock.frame_time()).0)
            };
            let timing = std::time::Instant::now();
            let built = app.build_older_slice(channel_id, left.get(), budget, Together::now(full, still), first.replace(false));
            if built > 0 {
                learn_row_cost(clock, timing, timing.elapsed());
                crate::scroll_watch::rows_built(built);
            }
            crate::stalls::mark(format!("{built} older rows"), Some(timing.elapsed()));
            if std::env::var_os("KC_TIMING").is_some() {
                eprintln!("timing: slice of {built} rows {:.1} ms", timing.elapsed().as_secs_f64() * 1000.0);
            }
            left.set(left.get().saturating_sub(built));
            // Enough to scroll into: the rest is built when that begins.
            if !go_on && adjustment.upper() > 3.0 * adjustment.page_size() {
                left.set(0);
            }
            any.set(any.get() || built > 0);
            if built > 0 && left.get() > 0 {
                return glib::ControlFlow::Continue;
            }
            app.chat.borrow_mut().building_older = false;
            // All there are, though they may not fill it.
            app.view_is_full();
            app.sync_channel_start();
            app.update_present();
            // A quick scroll may be near the top again already; nothing
            // else would ask (only when rows did go in: an empty page asks
            // for nothing more).
            let adjustment = app.messages_scroll.vadjustment();
            let wanted = std::mem::take(&mut app.chat.borrow_mut().older_wanted);
            let unscrolled = app.chat.borrow().ahead;
            if (wanted || (go_on && any.get() && !unscrolled)) && adjustment.value() < prefetch_distance(adjustment.page_size()) {
                app.queue_load_older();
            } else if any.get() || !go_on {
                app.fill_view(channel_id);
            }
            glib::ControlFlow::Break
        });
    }

    /// Builds the rows of the messages just before the oldest one shown, as
    /// many as fit in `budget` (one at least, `most` at most), and adds
    /// them above the rest as a page of their own. Returns how many.
    fn build_older_slice(
        self: &Rc<Self>,
        channel_id: Snowflake,
        most: usize,
        budget: std::time::Duration,
        together: Together,
        first: bool,
    ) -> usize {
        let Some(oldest_shown) = self.chat.borrow().rows.first().map(|entry| entry.id) else {
            return 0;
        };
        let Some((_, _, store)) = self.active() else {
            return 0;
        };
        let started = std::time::Instant::now();
        let mut slice = store.read(|state| {
            let Some(buffer) = state.messages.get(&channel_id) else {
                return Vec::new();
            };
            let messages = buffer.messages();
            let end = messages.partition_point(|message| message.id < oldest_shown);
            let mut built = Vec::new();
            // The newest first: next to what is shown.
            for index in (end.saturating_sub(most)..end).rev() {
                let previous = (index > 0).then(|| &messages[index - 1]);
                built.push(self.build_entry(&messages[index], previous, state));
                let took = started.elapsed();
                if another_is_too_much(took, built.len(), budget) && !together.another(took, built.len()) {
                    break;
                }
            }
            built
        });
        crate::frame_share::spend(started.elapsed());
        if slice.is_empty() {
            return 0;
        }
        slice.reverse();
        // The message being read, taken from the lists as they are now: the
        // rows going in above then move the view by their height as they
        // are laid out, with no frame between.
        self.take_anchor_now();
        let page = new_message_list();
        for entry in &slice {
            page.append(&entry.row);
        }
        self.messages_history.add_above(&page);
        let count = slice.len();
        self.chat.borrow_mut().rows.splice(0..0, slice);
        // The row that was first now has one before it. (Those of this
        // build's later slices were built knowing theirs.)
        if first {
            self.refresh_grouping(channel_id, count);
        }
        count
    }

    /// Builds the rows down to `message_id` at once when it is loaded but
    /// not shown yet (a jump to it cannot wait for the frames after).
    fn build_down_to(self: &Rc<Self>, message_id: Snowflake) {
        let (Some(channel_id), Some(oldest_shown), Some((_, _, store))) = (
            self.chat.borrow().channel,
            self.chat.borrow().rows.first().map(|entry| entry.id),
            self.active(),
        ) else {
            return;
        };
        let missing = store.read(|state| {
            let messages = state.messages.get(&channel_id)?.messages();
            let target = messages.binary_search_by_key(&message_id, |message| message.id).ok()?;
            let shown = messages.partition_point(|message| message.id < oldest_shown);
            (target < shown).then(|| shown - target)
        });
        if let Some(missing) = missing {
            // A few above it too, to centre it by.
            self.build_older_slice(channel_id, missing + NEAR_TOP_ROWS, std::time::Duration::MAX, Together::ONE, true);
        }
    }

    /// Removes rows newer than the store keeps, after a slide unloaded the
    /// distant end. A no-op while the window still reaches the present.
    fn trim_to_store(self: &Rc<Self>, channel_id: Snowflake) {
        if self.chat.borrow().channel != Some(channel_id) {
            return;
        }
        let Some((_, _, store)) = self.active() else {
            return;
        };
        let newest = store.read(|state| {
            state
                .messages
                .get(&channel_id)
                .and_then(|buffer| buffer.messages().last().map(|message| message.id))
        });
        let Some(newest) = newest else {
            return;
        };
        while self
            .chat
            .borrow()
            .rows
            .last()
            .is_some_and(|row| row.id > newest)
        {
            if let Some(entry) = self.chat.borrow_mut().rows.pop() {
                remove_row(&entry.row);
            }
        }
    }

    /// Whether messages of the open channel are on their way.
    fn set_history_loading(&self, loading: bool) {
        self.chat.borrow_mut().history_loading = loading;
        self.sync_history_spinner();
    }

    /// Shows the loading spinner while older messages load and the view is at
    /// the top, with nothing more to see (loading starts sooner, unseen).
    pub(crate) fn sync_history_spinner(&self) {
        let adjustment = self.messages_scroll.vadjustment();
        let at_top = adjustment.value() < 60.0 && !self.chat.borrow().ahead;
        let (loading, over_messages) = {
            let chat = self.chat.borrow();
            (chat.history_loading, !chat.rows.is_empty())
        };
        // An empty chat may have no size yet, to be near the top of.
        let show = loading && (at_top || !over_messages);
        // Older messages come in at the top, so it is there, below the bar of
        // what is new, on a disc of its own as messages are behind it. In the
        // middle only where there is nothing else to see.
        let (place, room) = if over_messages {
            self.history_spinner.add_css_class("kc-loader-over");
            let bar = &self.new_messages.bar;
            let bar = if bar.is_visible() { bar.measure(gtk::Orientation::Vertical, -1).1 } else { 0 };
            (gtk::Align::Start, bar + 12)
        } else {
            self.history_spinner.remove_css_class("kc-loader-over");
            (gtk::Align::Center, 0)
        };
        self.history_spinner.set_valign(place);
        self.history_spinner.set_margin_top(room);
        if self.history_spinner.is_visible() != show {
            self.history_spinner.set_visible(show);
        }
    }

    /// Fetches the page of messages before the oldest one shown.
    fn load_older(self: &Rc<Self>) {
        let Some(channel_id) = self.chat.borrow().channel else {
            return;
        };
        let Some(oldest_shown) = self.chat.borrow().rows.first().map(|entry| entry.id) else {
            return;
        };
        let Some((_, http, store)) = self.active() else {
            return;
        };
        // Rows of the last page are still being built: it asks again itself.
        if self.chat.borrow().building_older {
            return;
        }
        // Rows already in the store but not built yet come first.
        let cached = store.read(|state| {
            state.messages.get(&channel_id).is_some_and(|buffer| {
                buffer
                    .messages()
                    .first()
                    .is_some_and(|message| message.id < oldest_shown)
            })
        });
        if cached {
            self.history_loaded(channel_id);
            return;
        }

        let start = self
            .with_session_mut(|session| {
                let history = session.history.entry(channel_id).or_default();
                let at_top = history.reached_top && history.top.is_none_or(|top| oldest_shown <= top);
                if history.loading || at_top {
                    return false;
                }
                history.loading = true;
                true
            })
            .unwrap_or(false);
        if !start {
            return;
        }
        self.set_history_loading(true);
        let page = scroll_page(self.window.height());
        // Tests and demos: older pages from a stand-in, after its delay.
        if let Some(source) = HISTORY_SOURCE.with_borrow(|source| source.clone()) {
            let (messages, delay) = source(channel_id, oldest_shown, u32::from(page));
            let app = Rc::downgrade(self);
            glib::timeout_add_local_once(std::time::Duration::from_millis(delay), move || {
                let Some(app) = app.upgrade() else { return };
                let reached_top = messages.len() < page as usize;
                let top = messages.iter().map(|message| message.id).min().unwrap_or(oldest_shown);
                app.with_session_mut(|session| {
                    let history = session.history.entry(channel_id).or_default();
                    history.reached_top = reached_top;
                    history.top = Some(top);
                });
                store.load_history(channel_id, messages);
            });
            return;
        }
        self.spawn(
            async move { kc_app::pages::messages(&http, channel_id, page, Some(oldest_shown)).await },
            move |app, result| match result {
                Ok(messages) => {
                    let reached_top = messages.len() < page as usize;
                    let top = messages.iter().map(|message| message.id).min().unwrap_or(oldest_shown);
                    app.with_session_mut(|session| {
                        let history = session.history.entry(channel_id).or_default();
                        history.reached_top = reached_top;
                        history.top = Some(top);
                    });
                    // Emits HistoryLoaded, which prepends the rows.
                    store.load_history(channel_id, messages);
                }
                Err(error) => {
                    app.with_session_mut(|session| {
                        session.history.entry(channel_id).or_default().loading = false;
                    });
                    app.set_history_loading(false);
                    app.set_status(&format!("Could not load older messages: {error}"));
                }
            },
        );
    }

    /// Scrolls to a message that is already shown, centring it, and flashes
    /// it. Returns false when the message is not loaded.
    pub(crate) fn jump_to_message(self: &Rc<Self>, message_id: Snowflake) -> bool {
        self.build_down_to(message_id);
        let found = self
            .chat
            .borrow()
            .rows
            .iter()
            .find(|entry| entry.id == message_id)
            .map(|entry| (entry.row.clone(), entry.body.clone()));
        let Some((row, body)) = found else {
            return false;
        };
        let now = std::time::Instant::now();
        let near_top = {
            let mut chat = self.chat.borrow_mut();
            chat.back_to = None;
            chat.at_bottom = false;
            // Held in the middle while the rows around it settle.
            chat.pin = Some((message_id, now + PIN_TIME));
            chat.flash = Some((message_id, now));
            chat.rows.iter().position(|entry| entry.id == message_id).is_some_and(|index| index < NEAR_TOP_ROWS)
        };
        self.centre_row(&row);
        self.update_present();
        show_flash(&body, now);
        // Too few messages above it to centre it: fetch older ones now (the
        // pin keeps it centred as they go in), rather than when a scroll
        // happens to reach the top.
        if near_top {
            self.queue_load_older();
        }
        true
    }

    /// Scrolls so `row` sits in the middle of the viewport. The row may have
    /// just been built and not laid out yet (its height is still 0), so retry
    /// on idle until it has an allocation, giving up after a bounded number of
    /// frames so a never-mapped row cannot spin.
    fn centre_row(self: &Rc<Self>, row: &gtk::ListBoxRow) {
        let app = self.clone();
        let row = row.clone();
        let mut tries = 0u8;
        glib::idle_add_local(move || {
            tries += 1;
            if row.height() > 1 || tries >= 30 {
                app.scroll_row_to_centre(&row);
                return glib::ControlFlow::Break;
            }
            glib::ControlFlow::Continue
        });
    }

    /// Positions the message scroll so `row`'s centre aligns with the
    /// viewport's centre, clamped to the scrollable range.
    fn scroll_row_to_centre(&self, row: &gtk::ListBoxRow) {
        if let Some(value) = self.centring(row) {
            self.messages_scroll.vadjustment().set_value(value);
        }
    }

    /// The scroll value that puts `row` in the middle, as laid out now.
    fn centring(&self, row: &gtk::ListBoxRow) -> Option<f64> {
        let adjustment = self.messages_scroll.vadjustment();
        // Measured within the scrolled content (the message column inside
        // the viewport), whose top is position 0 of the adjustment. Not
        // against the viewport itself: it moves with the scroll, so a row's
        // place in it is relative to where the view happened to be (and lags
        // a frame behind a new value), which sent jumps far off target.
        let content = self
            .messages_scroll
            .child()
            .and_then(|viewport| match viewport.downcast_ref::<gtk::Viewport>() {
                Some(viewport) => viewport.child(),
                None => Some(viewport),
            });
        let bounds = content.and_then(|content| row.compute_bounds(&content))?;
        let page = adjustment.page_size();
        let target = f64::from(bounds.y()) + f64::from(bounds.height()) / 2.0 - page / 2.0;
        let max = (adjustment.upper() - page).max(adjustment.lower());
        Some(target.clamp(adjustment.lower(), max))
    }

    // -- rows ------------------------------------------------------------

    pub(crate) fn message_row(
        self: &Rc<Self>,
        message: &Message,
        headed: bool,
        (divider, new): (bool, bool),
        state: &State,
    ) -> (gtk::ListBoxRow, gtk::Box) {
        // First in a thread stands the message it was started from.
        let starter = message.referenced_message.as_ref().filter(|_| message.kind == Message::THREAD_STARTER).map(|first| {
            let mut first = (**first).clone();
            (first.id, first.channel_id, first.guild_id) = (message.id, message.channel_id, message.guild_id);
            first
        });
        let message = starter.as_ref().unwrap_or(message);
        let guild = message.guild_id.or_else(|| {
            state
                .channels
                .get(&message.channel_id)
                .and_then(|channel| channel.guild_id)
        });
        let me = state.my_id();
        let mentioned = me.is_some_and(|me| {
            message.mentions.iter().any(|user| user.id == me)
                || (message.mention_everyone && message.author.id != me)
        });

        let outer = gtk::Box::new(gtk::Orientation::Vertical, 0);
        if divider || new {
            let day = divider.then(|| long_date(&message.timestamp));
            outer.append(&self.line_above(day.as_deref(), new));
        }

        let body = if message.is_system() {
            self.system_body(message, guild, state)
        } else {
            self.message_body(message, headed, guild, state)
        };
        body.add_css_class("kc-message");
        if headed || message.is_system() {
            body.add_css_class("kc-first");
        }
        if mentioned {
            body.add_css_class("kc-mentioned");
        }

        if !message.is_system() {
            let motion = gtk::EventControllerMotion::new();
            let app = Rc::downgrade(self);
            let message_id = message.id;
            let anchor = body.downgrade();
            motion.connect_motion(move |_, _, _| {
                if let (Some(app), Some(anchor)) = (app.upgrade(), anchor.upgrade()) {
                    app.hover_message(message_id, &anchor);
                }
            });
            let app = Rc::downgrade(self);
            motion.connect_leave(move |_| {
                if let Some(app) = app.upgrade() {
                    app.schedule_toolbar_hide();
                }
            });
            body.add_controller(motion);
            // (A deleted one has the logger's.)
            if !message.deleted {
                self.attach_message_menu(&body, message.channel_id, message.id);
            }
        }
        outer.append(&body);

        let row = gtk::ListBoxRow::new();
        row.set_activatable(false);
        row.set_selectable(false);
        row.set_child(Some(&outer));
        (row, body)
    }

    /// The icon and sentence (Pango markup) for a message Discord writes
    /// itself (joins, pins, calls...).
    pub(crate) fn system_text(
        &self,
        message: &Message,
        guild: Option<Snowflake>,
        state: &State,
    ) -> (&'static str, String) {
        let name = glib::markup_escape_text(&state.display_name(guild, &message.author));
        match message.kind {
            1 | 2 => {
                let target = recipient_change_target(message)
                    .map(|user| glib::markup_escape_text(&state.display_name(guild, user)).to_string());
                (
                    if message.kind == 1 { "list-add-symbolic" } else { "list-remove-symbolic" },
                    recipient_change_text(message.kind, &name, target.as_deref()),
                )
            }
            3 => (
                if missed_call(message, state.my_id()) { "call-stop-symbolic" } else { "call-start-symbolic" },
                match message.call.as_ref().and_then(|call| {
                    let ended = call.ended_timestamp.as_deref()?;
                    crate::content::minutes_between(&message.timestamp, ended)
                }) {
                    Some(minutes) => format!(
                        "<b>{name}</b> started a call that lasted {}.",
                        crate::content::call_length(minutes)
                    ),
                    None => format!("<b>{name}</b> started a call."),
                },
            ),
            4 => (
                "document-edit-symbolic",
                format!(
                    "<b>{name}</b> changed the channel name: <b>{}</b>",
                    glib::markup_escape_text(&message.content)
                ),
            ),
            5 => (
                "image-x-generic-symbolic",
                format!("<b>{name}</b> changed the channel icon."),
            ),
            6 => (
                "view-pin-symbolic",
                format!("<b>{name}</b> pinned a message to this channel."),
            ),
            7 => (
                "go-next-symbolic",
                format!("<b>{name}</b> joined the server."),
            ),
            8..=11 => (
                "starred-symbolic",
                format!("<b>{name}</b> boosted the server!"),
            ),
            12 => (
                "list-add-symbolic",
                format!(
                    "<b>{name}</b> added <b>{}</b> to this channel.",
                    glib::markup_escape_text(&message.content)
                ),
            ),
            18 => (
                "mail-reply-sender-symbolic",
                format!(
                    "<b>{name}</b> started a thread: <b>{}</b>",
                    glib::markup_escape_text(&message.content)
                ),
            ),
            46 => ("view-list-symbolic", "A poll has ended.".to_owned()),
            _ => (
                "dialog-information-symbolic",
                if message.content.is_empty() {
                    format!("<b>{name}</b> did something this client cannot show yet.")
                } else {
                    glib::markup_escape_text(&message.content).to_string()
                },
            ),
        }
    }

    /// An embed with an × in its corner (shown on hover) that removes the
    /// message's embeds.
    fn with_remove_embeds(self: &Rc<Self>, widget: &gtk::Widget, message: &Message) -> gtk::Widget {
        let overlay = gtk::Overlay::new();
        overlay.add_css_class("kc-embed-removable");
        overlay.set_halign(widget.halign());
        overlay.set_margin_top(widget.margin_top());
        widget.set_margin_top(0);
        overlay.set_child(Some(widget));
        let remove = gtk::Button::from_icon_name("window-close-symbolic");
        remove.add_css_class("circular");
        remove.add_css_class("osd");
        remove.add_css_class("kc-embed-remove");
        remove.set_tooltip_text(Some("Remove Embeds"));
        remove.set_halign(gtk::Align::End);
        remove.set_valign(gtk::Align::Start);
        remove.set_margin_top(4);
        remove.set_margin_end(4);
        let (app, channel_id, message_id, flags) = (self.clone(), message.channel_id, message.id, message.flags);
        remove.connect_clicked(move |_| app.confirm_remove_embeds(channel_id, message_id, flags));
        overlay.add_overlay(&remove);
        overlay.upcast()
    }

    pub(crate) fn confirm_remove_embeds(self: &Rc<Self>, channel_id: Snowflake, message_id: Snowflake, flags: u64) {
        let dialog = adw::AlertDialog::new(
            Some("Remove All Embeds?"),
            Some("The link previews on this message go away for everyone. The links stay."),
        );
        dialog.add_responses(&[("cancel", "Cancel"), ("remove", "Remove Embeds")]);
        dialog.set_response_appearance("remove", adw::ResponseAppearance::Destructive);
        dialog.set_default_response(Some("remove"));
        dialog.set_close_response("cancel");
        let app = self.clone();
        dialog.connect_response(Some("remove"), move |_, _| {
            let Some((_, http, _)) = app.active() else {
                return;
            };
            app.spawn(
                async move { http.suppress_embeds(channel_id, message_id, flags).await },
                |app, result| {
                    if let Err(error) = result {
                        app.set_status(&format!("Could not remove the embeds: {error}"));
                    }
                },
            );
        });
        dialog.present(Some(&self.window));
    }

    /// Joins, pins, calls and the other messages Discord writes itself.
    fn system_body(
        self: &Rc<Self>,
        message: &Message,
        guild: Option<Snowflake>,
        state: &State,
    ) -> gtk::Box {
        let (icon, text) = self.system_text(message, guild, state);
        // Whoever did it: a click on the name shows their profile.
        let name = format!("<b>{}</b>", glib::markup_escape_text(&state.display_name(guild, &message.author)));
        let text = text.replacen(&name, &format!("<a href=\"kubecord://user/{}\">{name}</a>", message.author.id), 1);
        let row = gtk::Box::new(gtk::Orientation::Horizontal, 16);
        row.add_css_class("kc-system");
        let image = gtk::Image::from_icon_name(icon);
        if message.kind == 3 {
            image.add_css_class(if missed_call(message, state.my_id()) { "dim-label" } else { "success" });
        }
        image.set_pixel_size(16);
        image.set_width_request(40);
        image.set_valign(gtk::Align::Start);
        image.set_margin_top(3);
        row.append(&image);
        // The time follows the sentence in the same label so the two wrap
        // together.
        let text_label = gtk::Label::new(None);
        text_label.set_markup(&format!(
            "{text}  <span size=\"small\" alpha=\"60%\">{}</span>",
            glib::markup_escape_text(&format_time(&message.timestamp))
        ));
        text_label.set_xalign(0.0);
        text_label.set_wrap(true);
        text_label.set_hexpand(true);
        let app = self.clone();
        text_label.connect_activate_link(move |text, uri| {
            app.activate_link(uri, text.upcast_ref());
            glib::Propagation::Stop
        });
        // Someone else joined: a button to greet them with a wave, where
        // the web client shows one - in a server that prompts for it, for
        // people (not bots), when this account may write here. Discord
        // turns a wave down ("Unknown message") where the server has
        // switched the prompt off.
        if message.kind == 7
            && let Some(guild_id) = guild
            && state.my_id() != Some(message.author.id)
            && message.author.bot != Some(true)
            && state.guild(guild_id).is_some_and(|guild| guild.join_replies_allowed())
            && state.can_send(message.channel_id)
        {
            let column = gtk::Box::new(gtk::Orientation::Vertical, 6);
            column.set_hexpand(true);
            column.append(&text_label);
            column.append(&self.wave_button(message, Some(guild_id), state.my_id()));
            row.append(&column);
            return row;
        }
        if let Some(thread) = self.thread_chip(message, state) {
            let column = gtk::Box::new(gtk::Orientation::Vertical, 6);
            column.append(&text_label);
            column.append(&thread);
            row.append(&column);
            return row;
        }
        row.append(&text_label);
        row
    }

    pub(crate) fn message_body(
        self: &Rc<Self>,
        message: &Message,
        headed: bool,
        guild: Option<Snowflake>,
        state: &State,
    ) -> gtk::Box {
        let body = gtk::Box::new(gtk::Orientation::Vertical, 2);
        // Whose media this message's are, for the in-window viewer.
        crate::media_overlay::mark_owner(
            &body,
            crate::media_overlay::MediaOwner {
                author: message.author.clone(),
                guild,
                timestamp: message.timestamp.clone(),
            },
        );

        // An app's answer to a command says who used which.
        if let Some((command, user)) = message.command_used() {
            body.append(&self.command_preview(&command, user, guild, state));
        }
        if let Some(reference) = &message.message_reference
            && message.message_snapshots.is_empty()
        {
            body.append(&self.reply_preview(message, reference.message_id, guild, state));
        }

        let row = gtk::Box::new(gtk::Orientation::Horizontal, 16);
        let column = gtk::Box::new(gtk::Orientation::Vertical, 2);
        column.set_hexpand(true);

        if headed {
            let name = state.display_name(guild, &message.author);
            let avatar_url = guild
                .and_then(|guild| {
                    let hash = state.member(guild, message.author.id)?.avatar.clone()?;
                    Some(cdn::member_avatar(guild, message.author.id, &hash, 80))
                })
                .unwrap_or_else(|| {
                    cdn::user_avatar(message.author.id, message.author.avatar.as_deref(), 80)
                });
            // As known now: a message keeps its author as they were.
            let known = state.users.get(&message.author.id).unwrap_or(&message.author);
            let avatar = self.images.avatar(40, &name, Some(&avatar_url));
            let avatar = self.wear(&avatar, Some(&avatar_url), state.decoration(guild, known), false);
            crate::nitro::plays_over(&avatar, &body);
            avatar.set_valign(gtk::Align::Start);
            avatar.set_margin_top(2);
            let user_id = message.author.id;
            self.opens_profile(&avatar, user_id);
            self.attach_user_menu(&avatar, user_id);
            row.append(&avatar);

            let header = gtk::Box::new(gtk::Orientation::Horizontal, 8);
            let author = gtk::Label::new(None);
            author.add_css_class("kc-author");
            let color = guild.and_then(|guild| state.member_color(guild, user_id));
            author.set_markup(&self.name_markup(&name, &NameLook::of(state, guild, known), color, ""));
            author.add_css_class("kc-name-link");
            self.opens_profile(&author, user_id);
            self.attach_user_menu(&author, user_id);
            header.append(&author);
            if message.author.bot == Some(true) || message.webhook_id.is_some() {
                let tag = gtk::Label::new(Some(
                    if message.webhook_id.is_some() && message.author.bot != Some(true) {
                        "WEBHOOK"
                    } else {
                        "APP"
                    },
                ));
                tag.add_css_class("kc-tag");
                tag.set_valign(gtk::Align::Center);
                header.append(&tag);
            }
            if let Some(tag) = known.server_tag().and_then(|tag| self.server_tag(&tag, true)) {
                header.append(&tag);
            }
            if let Some(icon) = guild.and_then(|guild| state.icon_role(guild, user_id)).and_then(|role| self.role_icon(role)) {
                header.append(&icon);
            }
            header.append(&label(
                &format_time(&message.timestamp),
                &["caption", "dim-label", "kc-time"],
            ));
            column.append(&header);
        } else {
            // Grouped rows keep the avatar gutter; the time shows on hover.
            let time = gtk::Label::new(Some(&clock_time(&message.timestamp)));
            time.set_tooltip_text(Some(&format_time(&message.timestamp)));
            time.add_css_class("kc-gutter-time");
            time.set_halign(gtk::Align::Center);
            time.set_valign(gtk::Align::Start);
            time.set_margin_top(3);
            // Exactly the avatar's width: the time floats over the slot, so
            // a wide time (or font) cannot push this row's text right of
            // the text under the avatar.
            let slot = gtk::Box::new(gtk::Orientation::Horizontal, 0);
            slot.set_size_request(40, -1);
            let gutter = gtk::Overlay::new();
            gutter.set_child(Some(&slot));
            gutter.add_overlay(&time);
            gutter.set_clip_overlay(&time, false);
            gutter.set_overflow(gtk::Overflow::Visible);
            row.append(&gutter);
        }

        // The app is still working on its answer.
        if message.flags & Message::FLAG_LOADING != 0 && message.content.is_empty() {
            let thinking = gtk::Box::new(gtk::Orientation::Horizontal, 6);
            let spinner = crate::widgets::loader(16);
            thinking.append(&spinner);
            thinking.append(&label(
                &format!("{} is thinking…", state.display_name(guild, &message.author)),
                &["dim-label"],
            ));
            column.append(&thinking);
        }
        // Earlier versions (kept by the message logger), oldest first,
        // dimmed above the current text.
        if !message.edits.is_empty() {
            let history = gtk::Box::new(gtk::Orientation::Vertical, 2);
            history.add_css_class("kc-edit-history");
            for edit in &message.edits {
                if let Some(old) = self.text_widget(&edit.content, guild, state) {
                    old.add_css_class("kc-old-version");
                    old.set_tooltip_text(Some(&format!("Before an edit (written {})", format_time(&edit.at))));
                    history.append(&old);
                }
            }
            // Right-click the earlier versions to drop them from the log (a
            // deleted message's menu, on all of it, offers it too).
            if !message.deleted {
                self.attach_logged_menu(&history, message, false);
            }
            column.append(&history);
        }
        if let Some(text) = self.text_widget(&message.content, guild, state) {
            // A message that is just a link to its own media embed shows only
            // the media, as the official client does.
            // Discord's embed carries the link without its signature query, so
            // compare the two with the query left off.
            let bare_video = |embed: &kc_state::message::Embed| {
                embed.kind.as_deref() == Some("video")
                    && embed.title.is_none()
                    && embed.thumbnail.is_none()
                    && embed.image.is_none()
                    && embed.video.is_some()
            };
            let lone_media_link = (message.embeds.len() == 1
                && (matches!(message.embeds[0].kind.as_deref(), Some("image" | "gifv"))
                    || bare_video(&message.embeds[0]))
                && message.embeds[0].url.as_deref().is_some_and(|url| {
                    crate::content::same_link(url, message.content.trim())
                }))
                // A bare Discord media link Discord did not unfurl: the client
                // shows the media itself (below), so the link text goes too.
                || (message.embeds.is_empty()
                    && crate::content::discord_media_links(&message.content)
                        .first()
                        .is_some_and(|link| link == message.content.trim()));
            if !lone_media_link {
                column.append(&text);
            }
        }
        if message.edited_timestamp.is_some() {
            let edited = label("(edited)", &["caption", "dim-label"]);
            if let Some(time) = message.edited_timestamp.as_deref() {
                edited.set_tooltip_text(Some(&format_time(time)));
            }
            column.append(&edited);
        }

        for snapshot in &message.message_snapshots {
            let forwarded = gtk::Box::new(gtk::Orientation::Vertical, 2);
            forwarded.add_css_class("kc-embed");
            forwarded.append(&label("Forwarded", &["caption", "dim-label"]));
            if let Some(text) = self.text_widget(&snapshot.message.content, guild, state) {
                forwarded.append(&text);
            }
            for widget in self.attachment_widgets(&snapshot.message.attachments) {
                forwarded.append(&widget);
            }
            for embed in &snapshot.message.embeds {
                if let Some(widget) = self.embed_widget(embed, &snapshot.message.content, guild, state) {
                    forwarded.append(&widget);
                }
            }
            column.append(&forwarded);
        }

        for widget in self.attachment_widgets(&message.attachments) {
            widget.set_margin_top(2);
            column.append(&widget);
        }
        if message.flags & Message::FLAG_SUPPRESS_EMBEDS == 0 {
            // The author (or someone who manages messages) can take the
            // previews off, for everyone.
            let removable = !message.embeds.is_empty()
                && (state.my_id() == Some(message.author.id)
                    || state.permissions_in(message.channel_id) & permissions::MANAGE_MESSAGES != 0);
            for (index, embed) in message.embeds.iter().enumerate() {
                let put = move |app: &Rc<Self>, into: &gtk::Box, embed: &_, message: &Message, state: &State| {
                    let Some(widget) = app.embed_widget(embed, &message.content, guild, state) else { return };
                    widget.set_margin_top(2);
                    if removable {
                        into.append(&app.with_remove_embeds(&widget, message));
                    } else {
                        into.append(&widget);
                    }
                };
                if index == 0 {
                    put(self, &column, embed, message, state);
                    continue;
                }
                let (app, message) = (Rc::downgrade(self), message.clone());
                crate::widgets::fill_later(&self.window, &column, move |place| {
                    let Some(app) = app.upgrade() else { return };
                    if let Some((_, _, store)) = app.active() {
                        store.read(|state| put(&app, place, &message.embeds[index], &message, state));
                    }
                });
            }
            // Invite links resolve into their own card (Discord does not embed
            // them server-side for user clients).
            let place = state.channels.get(&message.channel_id).map(|channel| {
                kc_http::client::InviteFrom::Embed {
                    guild_id: channel.guild_id,
                    channel_id: message.channel_id,
                    channel_type: channel.kind.as_u8(),
                    message_id: message.id,
                }
            });
            for card in self.invite_cards(&message.content, place) {
                card.set_margin_top(2);
                column.append(&card);
            }
            // Links to Discord messages show those messages.
            for card in self.message_link_cards(message, state) {
                column.append(&card);
            }
            // Links to Discord-hosted media that no embed already shows.
            for link in crate::content::discord_media_links(&message.content) {
                let same = |url: &Option<String>| {
                    url.as_deref()
                        .is_some_and(|url| crate::content::same_link(url, &link))
                };
                let covered = message.embeds.iter().any(|embed| {
                    same(&embed.url)
                        || [&embed.thumbnail, &embed.image, &embed.video]
                            .into_iter()
                            .flatten()
                            .any(|media| same(&media.url) || same(&media.proxy_url))
                });
                if !covered && let Some(widget) = self.link_media_widget(&link) {
                    widget.set_margin_top(2);
                    column.append(&widget);
                }
            }
        }
        if let Some(components) = self.components_widget(message, guild, state) {
            column.append(&components);
        }
        if let Some(poll) = &message.poll {
            column.append(&self.poll_widget(message, poll, state));
        }
        if let Some(card) = self.activity_invite_card(message, guild, state) {
            column.append(&card);
        }
        for sticker in &message.sticker_items {
            column.append(&self.sticker_widget(sticker));
        }
        // Asked even with none, so that a message's first one is new.
        let new = new_reactions(message);
        if !message.reactions.is_empty() {
            column.append(&self.reactions_row(message, new));
        }
        if let Some(thread) = self.thread_chip(message, state) {
            thread.set_margin_top(4);
            column.append(&thread);
        }
        // Deleted on Discord, kept by the message logger: says so, and a
        // right-click can take it out of the log.
        if message.deleted {
            body.add_css_class("kc-deleted");
            let footer = gtk::Box::new(gtk::Orientation::Horizontal, 6);
            let bin = gtk::Image::from_icon_name("user-trash-symbolic");
            bin.set_pixel_size(12);
            bin.add_css_class("kc-deleted-note");
            footer.append(&bin);
            let note = gtk::Label::new(Some("Deleted"));
            note.add_css_class("caption");
            note.add_css_class("kc-deleted-note");
            footer.append(&note);
            column.append(&footer);
            self.attach_logged_menu(&body, message, true);
        }
        // Only this user sees it (Discord keeps no copy): it can be put away.
        if message.flags & Message::FLAG_EPHEMERAL != 0 {
            let footer = gtk::Box::new(gtk::Orientation::Horizontal, 6);
            let eye = gtk::Image::from_icon_name("view-reveal-symbolic");
            eye.set_pixel_size(12);
            footer.append(&eye);
            let only_you = gtk::Label::new(Some("Only you can see this ·"));
            only_you.add_css_class("caption");
            only_you.add_css_class("dim-label");
            footer.append(&only_you);
            let dismiss = link_button("Dismiss message");
            dismiss.add_css_class("caption");
            let app = self.clone();
            let (channel_id, message_id) = (message.channel_id, message.id);
            dismiss.connect_clicked(move |_| {
                app.with_session(|session| {
                    session.store.apply(
                        "MESSAGE_DELETE",
                        &serde_json::json!({"id": message_id, "channel_id": channel_id}),
                    );
                });
            });
            footer.append(&dismiss);
            column.append(&footer);
        }

        // A message shown before Discord confirms it: greyed while sending,
        // or offering Retry / Delete if it failed.
        match message.send_state {
            SendState::Sending => {
                body.add_css_class("kc-sending");
                let footer = gtk::Box::new(gtk::Orientation::Horizontal, 6);
                let spinner = crate::widgets::loader(14);
                footer.append(&spinner);
                footer.append(&label("Sending…", &["caption", "dim-label"]));
                column.append(&footer);
            }
            SendState::Failed => {
                let nonce = message.nonce.as_ref().and_then(|value| value.as_str());
                let footer = gtk::Box::new(gtk::Orientation::Horizontal, 8);
                footer.append(&label("Couldn't send.", &["caption", "kc-send-failed"]));
                if let Some(nonce) = nonce {
                    let channel = message.channel_id;
                    let retry = link_button("Retry");
                    let app = self.clone();
                    let key = nonce.to_owned();
                    retry.connect_clicked(move |_| app.retry_send(channel, &key));
                    footer.append(&retry);
                    let delete = link_button("Delete");
                    let app = self.clone();
                    let key = nonce.to_owned();
                    delete.connect_clicked(move |_| app.discard_send(channel, &key));
                    footer.append(&delete);
                }
                column.append(&footer);
            }
            SendState::Sent => {}
        }

        row.append(&column);
        body.append(&row);
        body
    }

    /// A right-click menu for what the message logger kept of `message`
    /// on `widget`: the whole of a deleted message (`deleted`), or an
    /// edited one's earlier versions.
    fn attach_logged_menu(self: &Rc<Self>, widget: &impl IsA<gtk::Widget>, message: &Message, deleted: bool) {
        let menu = gtk::GestureClick::new();
        menu.set_button(gtk::gdk::BUTTON_SECONDARY);
        let app = self.clone();
        let logged = LoggedMenu {
            channel_id: message.channel_id,
            message_id: message.id,
            content: if deleted { message.content.clone() } else { String::new() },
            deleted,
            edits: !message.edits.is_empty(),
        };
        let anchor = widget.clone().upcast::<gtk::Widget>().downgrade();
        // Ahead of the text, which would show its own Cut/Copy/Paste
        // menu; media and avatars keep their own menus.
        menu.set_propagation_phase(gtk::PropagationPhase::Capture);
        menu.connect_pressed(move |gesture, _, x, y| {
            let Some(anchor) = anchor.upgrade() else {
                return;
            };
            if has_own_menu(&anchor, x, y, false) {
                gesture.set_state(gtk::EventSequenceState::Denied);
                return;
            }
            gesture.set_state(gtk::EventSequenceState::Claimed);
            app.show_logged_menu(&logged, &anchor, x, y);
        });
        widget.add_controller(menu);
    }

    /// Gives a message its menu on a right-click anywhere on `body`: what
    /// the toolbar over it offers, and what its text does.
    pub(crate) fn attach_message_menu(self: &Rc<Self>, body: &gtk::Box, channel_id: Snowflake, message_id: Snowflake) {
        let click = gtk::GestureClick::new();
        click.set_button(gtk::gdk::BUTTON_SECONDARY);
        // Ahead of the text, which would show its own Cut/Copy/Paste menu.
        click.set_propagation_phase(gtk::PropagationPhase::Capture);
        let app = Rc::downgrade(self);
        click.connect_pressed(move |click, _, x, y| {
            let (Some(app), Some(body)) = (app.upgrade(), click.widget()) else { return };
            // Choosing messages to share: no message actions.
            if crate::share::active()
                || has_own_menu(&body, x, y, true)
                || app.show_message_menu(&body, channel_id, message_id, (x, y)).is_none()
            {
                click.set_state(gtk::EventSequenceState::Denied);
                return;
            }
            click.set_state(gtk::EventSequenceState::Claimed);
        });
        body.add_controller(click);
    }

    /// Opens the right-click menu of a message at `(x, y)` of its `body`.
    fn show_message_menu(
        self: &Rc<Self>,
        body: &gtk::Widget,
        channel_id: Snowflake,
        message_id: Snowflake,
        (x, y): (f64, f64),
    ) -> Option<gtk::Popover> {
        let (_, _, store) = self.active()?;
        let click = MessageClick { at: (x, y), link: crate::chat_select::web_link_at(body, x, y), selected: self.selected_across() };
        let popover = gtk::Popover::new();
        self.anchor_popover(&popover, body, x, y);
        let menu = store.read(|state| {
            let message = state.messages.get(&channel_id)?.get(message_id)?;
            Some(self.message_items(&popover, message, state, Some(body), Some(click)))
        });
        let Some(menu) = menu else {
            popover.unparent();
            return None;
        };
        menu.add_css_class("kc-menu");
        menu.set_width_request(200);
        popover.set_child(Some(&menu));
        self.holds_toolbar(&popover);
        popover.popup();
        Some(popover)
    }

    /// The menu of what the logger kept of a message: copy a deleted
    /// message's text, drop its earlier versions, or take it out of the log
    /// altogether (it then goes, as deleted messages do).
    fn show_logged_menu(self: &Rc<Self>, logged: &LoggedMenu, anchor: &gtk::Widget, x: f64, y: f64) -> gtk::Popover {
        let LoggedMenu { channel_id, message_id, .. } = *logged;
        let popover = gtk::Popover::new();
        self.anchor_popover(&popover, anchor, x, y);
        let menu = gtk::Box::new(gtk::Orientation::Vertical, 2);
        menu.add_css_class("kc-menu");
        menu.set_width_request(180);
        if !logged.content.is_empty() {
            let copy = crate::menu::menu_item("Copy Text", false);
            let inner = popover.clone();
            let content = logged.content.clone();
            copy.connect_clicked(move |button| {
                button.clipboard().set_text(&content);
                inner.popdown();
            });
            menu.append(&copy);
        }
        if logged.edits {
            let drop = crate::menu::menu_item("Remove Edit History", true);
            let app = self.clone();
            let inner = popover.clone();
            drop.connect_clicked(move |_| {
                inner.popdown();
                crate::logger::forget_edits(message_id);
                app.with_session(|session| {
                    session.store.write(|state| {
                        if let Some(buffer) = state.messages.get_mut(&channel_id) {
                            buffer.update_with(message_id, |message| message.edits.clear());
                        }
                    })
                });
                app.message_updated(channel_id, message_id);
            });
            menu.append(&drop);
        }
        if logged.deleted {
            let remove = crate::menu::menu_item("Remove from Log", true);
            let app = self.clone();
            let inner = popover.clone();
            remove.connect_clicked(move |_| {
                inner.popdown();
                crate::logger::forget(message_id);
                app.with_session(|session| {
                    session.store.write(|state| {
                        if let Some(buffer) = state.messages.get_mut(&channel_id) {
                            buffer.remove(message_id);
                        }
                    })
                });
                app.message_deleted(channel_id, message_id);
            });
            menu.append(&remove);
        }
        popover.set_child(Some(&menu));
        popover.popup();
        popover
    }

    /// The demo: a deleted message right-clicked on its text and on its
    /// avatar; the text gets the message's menu, the avatar keeps its own.
    pub(crate) fn demo_deleted_menu(self: &Rc<Self>) {
        let body = self
            .chat
            .borrow()
            .rows
            .iter()
            .rev()
            .map(|entry| entry.body.clone())
            .find(|body| body.has_css_class("kc-deleted"));
        let Some(body) = body else {
            eprintln!("demo: no deleted message shown");
            return;
        };
        let centre_of = |kind: glib::Type| -> Option<(f64, f64)> {
            let mut stack = vec![body.clone().upcast::<gtk::Widget>()];
            while let Some(widget) = stack.pop() {
                if widget.type_().is_a(kind) && widget != *body.upcast_ref::<gtk::Widget>() {
                    let bounds = widget.compute_bounds(&body)?;
                    return Some((
                        f64::from(bounds.x() + bounds.width() / 2.0),
                        f64::from(bounds.y() + bounds.height() / 2.0),
                    ));
                }
                let mut child = widget.first_child();
                while let Some(next) = child {
                    child = next.next_sibling();
                    stack.push(next);
                }
            }
            None
        };
        let text = centre_of(gtk::TextView::static_type()).or_else(|| centre_of(gtk::Label::static_type()));
        let avatar = centre_of(libadwaita::Avatar::static_type());
        if let Some((x, y)) = avatar {
            eprintln!("demo: avatar has its own menu: {}", has_own_menu(body.upcast_ref(), x, y, false));
        }
        if let Some((x, y)) = text {
            let picked = body.pick(x, y, gtk::PickFlags::DEFAULT).map(|widget| widget.type_().name());
            let own = has_own_menu(body.upcast_ref(), x, y, false);
            eprintln!("demo: text ({picked:?}) has its own menu: {own}");
            if !own {
                let logged = LoggedMenu {
                    channel_id: Snowflake::new(1),
                    message_id: Snowflake::new(1),
                    content: "text".to_owned(),
                    deleted: true,
                    edits: false,
                };
                self.show_logged_menu(&logged, body.upcast_ref(), x, y);
            }
        }
        // An edited message: its earlier versions dropped from the menu.
        let edited = self.chat.borrow().rows.iter().find_map(|entry| {
            let history = find_class(entry.body.upcast_ref(), "kc-edit-history")?;
            Some((entry.id, history))
        });
        let Some((message_id, history)) = edited else {
            eprintln!("demo: no edit history shown");
            return;
        };
        let Some(channel_id) = self.chat.borrow().channel else {
            return;
        };
        let logged = LoggedMenu {
            channel_id,
            message_id,
            content: String::new(),
            deleted: false,
            edits: true,
        };
        let popover = self.show_logged_menu(&logged, &history, 4.0, 4.0);
        let button = popover
            .child()
            .and_then(|menu| menu.first_child())
            .and_downcast::<gtk::Button>();
        eprintln!("demo: history menu offers {:?}", button.as_ref().and_then(menu_item_text));
        if let Some(button) = button {
            button.emit_clicked();
        }
        let left = crate::logger::edits(message_id).len();
        let rebuilt = self
            .chat
            .borrow()
            .rows
            .iter()
            .find(|entry| entry.id == message_id)
            .is_some_and(|entry| find_class(entry.body.upcast_ref(), "kc-edit-history").is_none());
        eprintln!("demo: after Remove Edit History: {left} logged, history gone from the row: {rebuilt}");
    }

    /// A message as the chat draws it, for a shared picture.
    pub(crate) fn share_body(
        self: &Rc<Self>,
        message: &Message,
        headed: bool,
        guild: Option<Snowflake>,
        state: &State,
    ) -> gtk::Box {
        if message.is_system() {
            return self.system_body(message, guild, state);
        }
        self.message_body(message, headed, guild, state)
    }

    /// The line above an app's answer: who used which command.
    fn command_preview(
        self: &Rc<Self>,
        command: &str,
        user: Option<&kc_state::User>,
        guild: Option<Snowflake>,
        state: &State,
    ) -> gtk::Box {
        let row = gtk::Box::new(gtk::Orientation::Horizontal, 6);
        row.add_css_class("kc-reply");
        row.set_margin_start(56);
        let text = gtk::Label::new(None);
        match user {
            Some(user) => {
                let name = state.display_name(guild, user);
                row.append(&self.images.avatar(
                    16,
                    &name,
                    Some(&cdn::user_avatar(user.id, user.avatar.as_deref(), 32)),
                ));
                text.set_markup(&format!(
                    "<b>{}</b> used <span foreground=\"#00a8fc\">/{}</span>",
                    glib::markup_escape_text(&name),
                    glib::markup_escape_text(command)
                ));
            }
            None => text.set_markup(&format!(
                "Used <span foreground=\"#00a8fc\">/{}</span>",
                glib::markup_escape_text(command)
            )),
        }
        text.set_ellipsize(gtk::pango::EllipsizeMode::End);
        row.append(&text);
        row
    }

    /// The one-line quote above a reply.
    /// A click on `widget` shows the profile of `user_id`.
    fn opens_profile(self: &Rc<Self>, widget: &impl IsA<gtk::Widget>, user_id: Snowflake) {
        let click = gtk::GestureClick::new();
        let app = self.clone();
        click.connect_released(move |gesture, _, _, _| {
            // Not also what is around it: a reply leads to its message.
            gesture.set_state(gtk::EventSequenceState::Claimed);
            if let Some(widget) = gesture.widget() {
                app.show_profile(user_id, &widget);
            }
        });
        widget.add_controller(click);
        widget.set_cursor_from_name(Some("pointer"));
    }

    fn reply_preview(
        self: &Rc<Self>,
        message: &Message,
        target: Option<Snowflake>,
        guild: Option<Snowflake>,
        state: &State,
    ) -> gtk::Box {
        let row = gtk::Box::new(gtk::Orientation::Horizontal, 6);
        row.add_css_class("kc-reply");
        row.set_margin_start(56);
        let arrow = gtk::Image::from_icon_name("mail-reply-sender-symbolic");
        arrow.set_pixel_size(12);
        row.append(&arrow);

        match message.referenced_message.as_deref() {
            Some(referenced) => {
                let name = state.display_name(guild, &referenced.author);
                row.append(&self.images.avatar(
                    16,
                    &name,
                    Some(&cdn::user_avatar(
                        referenced.author.id,
                        referenced.author.avatar.as_deref(),
                        32,
                    )),
                ));
                let author = gtk::Label::new(None);
                let known = state.users.get(&referenced.author.id).unwrap_or(&referenced.author);
                let color = guild.and_then(|guild| state.member_color(guild, known.id));
                author.set_markup(&self.name_markup(&name, &NameLook::of(state, guild, known), color, "bold"));
                author.add_css_class("kc-name-link");
                self.opens_profile(&author, referenced.author.id);
                row.append(&author);
                let pieces = rich::parse(&referenced.content);
                let resolver = crate::content::StateResolver { state, guild };
                let mut preview = snippet(&rich::to_plain(&pieces, &resolver, false), 120);
                if preview.is_empty() {
                    preview = if referenced.attachments.is_empty() {
                        "Click to see message".to_owned()
                    } else {
                        "Click to see attachment".to_owned()
                    };
                }
                let text = label(&preview, &[]);
                text.set_hexpand(true);
                row.append(&text);
            }
            None => {
                row.append(&label("Original message was deleted or is not loaded", &[]));
            }
        }

        if let Some(target) = target {
            let channel_id = message.channel_id;
            let click = gtk::GestureClick::new();
            let app = self.clone();
            click.connect_released(move |_, _, _, _| {
                app.jump_or_fetch(channel_id, target);
            });
            row.add_controller(click);
            row.set_cursor_from_name(Some("pointer"));
        }
        row
    }

    fn reactions_row(self: &Rc<Self>, message: &Message, new: Vec<bool>) -> adw::WrapBox {
        let wrap = adw::WrapBox::new();
        wrap.add_css_class("kc-reactions");
        wrap.set_child_spacing(4);
        wrap.set_line_spacing(4);
        wrap.set_margin_top(4);
        for (reaction, new) in message.reactions.iter().zip(new) {
            let chip = self.reaction_chip(message, reaction);
            if new {
                crate::motion::arrive(&chip, "kc-arrive-chip");
            }
            wrap.append(&chip);
        }
        wrap
    }

    fn reaction_chip(self: &Rc<Self>, message: &Message, reaction: &Reaction) -> gtk::ToggleButton {
        let chip = gtk::ToggleButton::new();
        chip.add_css_class("kc-reaction");
        chip.add_css_class("flat");
        chip.set_active(reaction.me);
        let key = reaction_key(reaction);
        chip.set_widget_name(&key);
        if reaction.burst_only() {
            chip.add_css_class("kc-only-super");
        }
        let content = gtk::Box::new(gtk::Orientation::Horizontal, 5);
        let name = reaction.emoji.name.clone().unwrap_or_default();
        match reaction.emoji.id {
            Some(id) => {
                let image = gtk::Image::new();
                image.set_pixel_size(18);
                self.images.set_image(&image, &cdn::emoji(id, false, 48));
                content.append(&image);
            }
            None => match crate::discord_emoji::image(&name, 18) {
                Some(image) => content.append(&image),
                None => content.append(&gtk::Label::new(Some(&name))),
            },
        }
        content.append(&label(&reaction.count.to_string(), &["kc-reaction-count"]));
        chip.set_child(Some(&content));
        chip.set_tooltip_text(Some(&format!(":{name}:")));
        self.attach_who_reacted(&chip, &content, message, reaction, &key);

        let app = self.clone();
        let (channel_id, message_id) = (message.channel_id, message.id);
        chip.connect_clicked(move |chip| {
            // The click has already switched it.
            app.toggle_reaction(channel_id, message_id, key.clone(), chip.is_active(), "Message Inline Button");
        });
        chip
    }

    pub(crate) fn toggle_reaction(
        self: &Rc<Self>,
        channel_id: Snowflake,
        message_id: Snowflake,
        emoji: String,
        add: bool,
        location: &'static str,
    ) {
        let Some((_, http, _)) = self.active() else {
            return;
        };
        if add {
            crate::emoji_usage::record_reaction(&emoji);
        }
        self.spawn(
            async move {
                if add {
                    http.add_reaction(channel_id, message_id, &emoji, location).await
                } else {
                    http.remove_reaction(channel_id, message_id, &emoji, location).await
                }
            },
            move |app, result| {
                if let Err(error) = result {
                    app.set_status(&format!("Reaction failed: {error}"));
                    // Put the chip back the way the server has it.
                    app.message_updated(channel_id, message_id);
                }
            },
        );
    }

    /// The emoji picker the toolbar's Add Reaction opens, built once (the
    /// Standard page is large) and moved to whichever message asked; it
    /// reacts to the message in [`REACTION_TARGET`].
    pub(crate) fn reaction_picker(self: &Rc<Self>) -> gtk::Popover {
        if let Some(picker) = REACTION_PICKER.with_borrow(Clone::clone) {
            return picker;
        }
        let popover_slot: Rc<std::cell::RefCell<Option<gtk::glib::WeakRef<gtk::Popover>>>> = Rc::default();
        let react = {
            let app = self.clone();
            let slot = popover_slot.clone();
            Rc::new(move |emoji: String| {
                if let Some((channel_id, message_id)) = REACTION_TARGET.get() {
                    app.toggle_reaction(channel_id, message_id, emoji, true, "Message Reaction Picker");
                }
                if let Some(popover) = slot.borrow().as_ref().and_then(|weak| weak.upgrade()) {
                    popover.popdown();
                }
            })
        };
        let standard = react.clone();
        let popover = self.emoji_picker(
            Rc::new(move |emoji: &str| standard(emoji.to_owned())),
            Rc::new(move |id, name: &str, _animated| react(format!("{name}:{id}"))),
        );
        *popover_slot.borrow_mut() = Some(popover.downgrade());
        let app = self.clone();
        popover.connect_closed(move |popover| {
            popover.unparent();
            REACTION_TARGET.set(None);
            app.hover.borrow_mut().menu_open = false;
            app.schedule_toolbar_hide();
        });
        crate::leaks::keep(&popover);
        REACTION_PICKER.with_borrow_mut(|slot| *slot = Some(popover.clone()));
        popover
    }

    /// Fills the floating toolbar with the actions for `message`.
    fn fill_toolbar(self: &Rc<Self>, message: &Message, state: &State) {
        let toolbar = &self.toolbar;
        clear_box(toolbar);

        let (channel_id, message_id) = (message.channel_id, message.id);
        let own = state.my_id() == Some(message.author.id);
        let granted = state.permissions_in(channel_id);
        let can_send = state.can_send(channel_id);

        if granted & permissions::ADD_REACTIONS != 0 {
            let react = icon_button("face-smile-symbolic", "Add Reaction");
            let app = self.clone();
            react.connect_clicked(move |button| {
                let chooser = app.reaction_picker();
                REACTION_TARGET.set(Some((channel_id, message_id)));
                if chooser.parent().is_some() {
                    chooser.unparent();
                }
                chooser.set_pointing_to(None);
                chooser.set_parent(button);
                app.hover.borrow_mut().menu_open = true;
                chooser.popup();
            });
            toolbar.append(&react);
        }

        if can_send {
            let reply = icon_button("mail-reply-sender-symbolic", "Reply");
            let app = self.clone();
            reply.connect_clicked(move |_| app.start_reply(message_id));
            toolbar.append(&reply);
        }
        if own {
            let edit = icon_button("document-edit-symbolic", "Edit");
            let app = self.clone();
            edit.connect_clicked(move |_| app.start_edit(message_id));
            toolbar.append(&edit);
        }

        let more = gtk::MenuButton::new();
        more.add_css_class("flat");
        more.set_icon_name("view-more-symbolic");
        more.set_tooltip_text(Some("More"));
        // Made when it is opened, not for every message the pointer passes.
        let app = Rc::downgrade(self);
        crate::leaks::menu_when_opened(&more, move || {
            let app = app.upgrade()?;
            let (_, _, store) = app.active()?;
            store.read(|state| {
                let message = state.messages.get(&channel_id)?.get(message_id)?;
                Some(app.more_menu_for(message, state))
            })
        });
        toolbar.append(&more);
    }

    /// The menu of what else can be done with `message`.
    fn more_menu_for(self: &Rc<Self>, message: &Message, state: &State) -> gtk::Popover {
        let popover = gtk::Popover::new();
        let body = self.hover.borrow().anchor.as_ref().and_then(|anchor| anchor.upgrade());
        let menu = self.message_items(&popover, message, state, body.as_ref().map(|body| body.upcast_ref()), None);
        popover.set_child(Some(&menu));
        self.holds_toolbar(&popover);
        popover
    }

    /// Opens the emoji picker at a place in what the toolbar floats over, to
    /// react to a message.
    fn react_at(self: &Rc<Self>, channel_id: Snowflake, message_id: Snowflake, place: &gtk::gdk::Rectangle) {
        let chooser = self.reaction_picker();
        REACTION_TARGET.set(Some((channel_id, message_id)));
        if chooser.parent().is_some() {
            chooser.unparent();
        }
        // Not the window: the picker grows while it fills, which only a parent
        // with a layout manager passes on. GTK closes it otherwise.
        let Some(parent) = self.toolbar.parent() else { return };
        chooser.set_parent(&parent);
        chooser.set_pointing_to(Some(place));
        self.hover.borrow_mut().menu_open = true;
        chooser.popup();
    }

    /// What can be done with `message`, as the items of the menu `popover`.
    /// For a right `click` they have pictures, and what the toolbar has
    /// buttons for and the text has a menu for comes first.
    fn message_items(
        self: &Rc<Self>,
        popover: &gtk::Popover,
        message: &Message,
        state: &State,
        body: Option<&gtk::Widget>,
        click: Option<MessageClick>,
    ) -> gtk::Box {
        let (channel_id, message_id) = (message.channel_id, message.id);
        let own = state.my_id() == Some(message.author.id);
        let granted = state.permissions_in(channel_id);
        let menu = gtk::Box::new(gtk::Orientation::Vertical, 2);
        let clicked = click.is_some();
        let item = |text: &str| {
            if clicked {
                return crate::menu::menu_item(text, text == "Delete Message");
            }
            let button = gtk::Button::new();
            button.add_css_class("flat");
            button.set_child(Some(&label(text, &[])));
            button
        };
        let line = || if clicked { crate::menu::separator() } else { gtk::Separator::new(gtk::Orientation::Horizontal) };
        let add = |text: &str, action: Box<dyn Fn(&Rc<AppState>)>| {
            let button = item(text);
            let (app, inner) = (self.clone(), popover.clone());
            button.connect_clicked(move |_| {
                inner.popdown();
                action(&app);
            });
            menu.append(&button);
        };

        // Not one only this account sees, nor one still sending.
        let there = message.flags & Message::FLAG_EPHEMERAL == 0 && message.send_state == kc_state::SendState::Sent;
        if clicked && there {
            // Where the click was. (A long menu points higher up.)
            let place = body.zip(click.as_ref()).and_then(|(body, click)| {
                let at = gtk::graphene::Point::new(click.at.0 as f32, click.at.1 as f32);
                let at = body.compute_point(&self.toolbar.parent()?, &at)?;
                Some(gtk::gdk::Rectangle::new(at.x() as i32, at.y() as i32, 1, 1))
            });
            if let Some(place) = place.filter(|_| granted & permissions::ADD_REACTIONS != 0) {
                add("Add Reaction", Box::new(move |app| {
                    // Once the menu is gone, which has the pointer till then.
                    let app = app.clone();
                    glib::idle_add_local_once(move || app.react_at(channel_id, message_id, &place));
                }));
            }
            if state.can_send(channel_id) {
                add("Reply", Box::new(move |app| app.start_reply(message_id)));
            }
            if own {
                add("Edit Message", Box::new(move |app| app.start_edit(message_id)));
            }
            if menu.first_child().is_some() {
                menu.append(&line());
            }
        }

        if let Some(text) = click.as_ref().and_then(|click| click.selected.clone()) {
            add("Copy Selection", Box::new(move |app| app.window.clipboard().set_text(&text)));
        }
        if !clicked || !message.content.is_empty() {
            let content = message.content.clone();
            add("Copy Text", Box::new(move |app| app.window.clipboard().set_text(&content)));
        }
        if clicked && body.is_some_and(crate::chat_select::has_text) {
            add("Select All", Box::new(move |app| app.select_message(message_id)));
        }
        let link = click.as_ref().and_then(|click| click.link.clone());
        if let Some(link) = link {
            let copied = link.clone();
            add("Open Link", Box::new(move |app| crate::widgets::open_uri(Some(app.window.upcast_ref()), &link)));
            add("Copy Link", Box::new(move |app| app.window.clipboard().set_text(&copied)));
        } else if let Some(body) = body {
            // What its picture or video offers.
            for (text, action) in self.media_items_in(body, click.as_ref().map(|click| click.at.1)) {
                add(&text, Box::new(move |_| action()));
            }
        }

        // Not a message only this account sees, nor one still sending.
        if message.flags & Message::FLAG_EPHEMERAL == 0 && !message.deleted && message.send_state == kc_state::SendState::Sent {
            let forward = item("Forward");
            let app = self.clone();
            let inner = popover.clone();
            forward.connect_clicked(move |_| {
                inner.popdown();
                app.show_forward(channel_id, message_id);
            });
            menu.append(&forward);
        }

        // A thread started from a message has the message's id.
        if state.channels.contains_key(&message_id) {
            let open = item("Open Thread");
            let app = self.clone();
            let inner = popover.clone();
            open.connect_clicked(move |_| {
                inner.popdown();
                app.open_thread(message_id);
            });
            menu.append(&open);
        } else if message.flags & (Message::FLAG_HAS_THREAD | Message::FLAG_EPHEMERAL) == 0
            && !message.deleted
            && message.send_state == kc_state::SendState::Sent
            && matches!(message.kind, 0 | Message::REPLY | Message::CHAT_INPUT_COMMAND | Message::CONTEXT_MENU_COMMAND)
            && state.can_start_thread(channel_id)
        {
            let start = item("Create Thread");
            let app = self.clone();
            let inner = popover.clone();
            let resolver = crate::content::StateResolver { state, guild: message.guild_id };
            let name = kc_app::threads::suggested_name(&rich::to_plain(&rich::parse(&message.content), &resolver, false));
            start.connect_clicked(move |_| {
                inner.popdown();
                let draft = crate::new_thread::ThreadDraft { name: name.clone(), from: Some(message_id), ..Default::default() };
                app.new_thread_dialog(channel_id, Some(draft));
            });
            menu.append(&start);
        }

        let link = item("Copy Message Link");
        let guild_part = message
            .guild_id
            .or_else(|| {
                state
                    .channels
                    .get(&channel_id)
                    .and_then(|channel| channel.guild_id)
            })
            .map_or_else(|| "@me".to_owned(), |guild| guild.to_string());
        let url = format!("https://discord.com/channels/{guild_part}/{channel_id}/{message_id}");
        let inner = popover.clone();
        link.connect_clicked(move |button| {
            button.clipboard().set_text(&url);
            inner.popdown();
        });
        menu.append(&link);

        let id = item("Copy Message ID");
        let inner = popover.clone();
        id.connect_clicked(move |button| {
            button.clipboard().set_text(&message_id.to_string());
            inner.popdown();
        });
        menu.append(&id);

        if self.view_raw_on() {
            let raw = item("View Raw");
            let app = self.clone();
            let inner = popover.clone();
            raw.connect_clicked(move |_| {
                inner.popdown();
                app.show_raw(crate::view_raw::RawTarget::Message { channel_id, message_id });
            });
            menu.append(&raw);
        }

        // The message commands apps offer here.
        let apps = self.context_commands(kc_http::Command::MESSAGE);
        if !apps.is_empty() {
            menu.append(&line());
            let heading = label("Apps", &["caption", "dim-label"]);
            heading.set_xalign(0.0);
            heading.set_margin_start(8);
            menu.append(&heading);
            for (command, app_name) in apps {
                let run = item(&command.name);
                run.set_tooltip_text((!app_name.is_empty()).then_some(app_name.as_str()));
                let app = self.clone();
                let inner = popover.clone();
                run.connect_clicked(move |_| {
                    inner.popdown();
                    app.run_context_command(&command, message_id);
                });
                menu.append(&run);
            }
            menu.append(&line());
        }

        let can_pin = state
            .channels
            .get(&channel_id)
            .is_some_and(|channel| channel.is_private())
            || granted & (permissions::PIN_MESSAGES | permissions::MANAGE_MESSAGES) != 0;
        if can_pin {
            let pinned = message.pinned;
            let pin = item(if pinned {
                "Unpin Message"
            } else {
                "Pin Message"
            });
            let app = self.clone();
            let inner = popover.clone();
            pin.connect_clicked(move |_| {
                inner.popdown();
                app.set_pinned(channel_id, message_id, !pinned);
            });
            menu.append(&pin);
        }

        if own || granted & permissions::MANAGE_MESSAGES != 0 {
            let delete = item("Delete Message");
            if !clicked {
                delete.add_css_class("error");
            }
            let app = self.clone();
            let inner = popover.clone();
            delete.connect_clicked(move |_| {
                inner.popdown();
                app.confirm_delete(channel_id, message_id);
            });
            menu.append(&delete);
        }
        menu
    }

    /// The toolbar and its message stay as they are while `popover` is open.
    fn holds_toolbar(self: &Rc<Self>, popover: &gtk::Popover) {
        let app = Rc::downgrade(self);
        popover.connect_show(move |_| {
            if let Some(app) = app.upgrade() {
                app.hover.borrow_mut().menu_open = true;
            }
        });
        let app = Rc::downgrade(self);
        popover.connect_closed(move |_| {
            if let Some(app) = app.upgrade() {
                app.hover.borrow_mut().menu_open = false;
                app.schedule_toolbar_hide();
            }
        });
    }

    /// Places the toolbar over the hovered message and keeps it alive while
    /// the pointer is on it. Called once.
    fn connect_toolbar(self: &Rc<Self>) {
        let app = Rc::downgrade(self);
        let toolbar = self.toolbar.clone();
        let last = std::cell::Cell::new(None::<gtk::gdk::Rectangle>);
        self.message_overlay
            .connect_get_child_position(move |overlay, child| {
                if child != toolbar.upcast_ref::<gtk::Widget>() {
                    return None;
                }
                let (width, height) = toolbar_size(&toolbar);
                let app = app.upgrade();
                // Its open menu hangs on it, and goes wherever it goes: both
                // stay put, whatever happens to the message meanwhile.
                if let Some(place) = last.get()
                    && app.as_ref().is_some_and(|app| app.hover.borrow().menu_open)
                {
                    return Some(place);
                }
                // Never over the bar of what is new, which has buttons there.
                let top = app.as_ref().map(|app| &app.new_messages.bar).filter(|bar| bar.is_visible()).map_or(0, |bar| bar.height());
                let anchor = app.and_then(|app| app.hover.borrow().anchor.as_ref()?.upgrade());
                let Some(bounds) = anchor.and_then(|anchor| anchor.compute_bounds(overlay)) else {
                    // The row went away (rebuilt or scrolled out): park it.
                    return Some(gtk::gdk::Rectangle::new(-width, -height, width, height));
                };
                // Straddle the top edge of the message, like the official client.
                let x = (bounds.x() + bounds.width()) as i32 - width - 20;
                let y = bounds.y() as i32 - height / 2;
                let max_y = (overlay.height() - height).max(0);
                let place = gtk::gdk::Rectangle::new(x.max(0), y.clamp(top.min(max_y), max_y), width, height);
                last.set(Some(place));
                Some(place)
            });

        let motion = gtk::EventControllerMotion::new();
        let app = Rc::downgrade(self);
        motion.connect_enter(move |_, _, _| {
            if let Some(app) = app.upgrade() {
                let mut hover = app.hover.borrow_mut();
                hover.in_toolbar = true;
                hover.generation += 1;
            }
        });
        let app = Rc::downgrade(self);
        motion.connect_leave(move |_| {
            if let Some(app) = app.upgrade() {
                app.hover.borrow_mut().in_toolbar = false;
                app.schedule_toolbar_hide();
            }
        });
        self.toolbar.add_controller(motion);
    }

    /// The pointer is over a message: show its toolbar.
    /// Puts the pointer over the `turn`th message with a row (demos).
    pub(crate) fn demo_hover(self: &Rc<Self>, turn: usize) {
        let row = {
            let chat = self.chat.borrow();
            let Some(entry) = chat.rows.get(turn % chat.rows.len().max(1)) else { return };
            (entry.id, entry.row.child())
        };
        if let (id, Some(anchor)) = row
            && let Some(anchor) = anchor.downcast::<gtk::Box>().ok()
        {
            self.hover_message(id, &anchor);
        }
    }

    /// Demo `menu-holds`: opens the menu of a message, draws that message
    /// anew under it, and says where the menu went, frame by frame.
    pub(crate) fn demo_menu_holds(self: &Rc<Self>, channel: Snowflake) {
        let app = self.clone();
        glib::spawn_future_local(async move {
            let wait = |ms| glib::timeout_future(std::time::Duration::from_millis(ms));
            wait(3000).await;
            for turn in 0..5 {
                let last = app.chat.borrow().rows.len().saturating_sub(1);
                app.demo_hover(last);
                wait(400).await;
                let Some(button) = app.toolbar.last_child().and_downcast::<gtk::MenuButton>() else {
                    return eprintln!("menu-holds: FAULT: no toolbar");
                };
                button.popup();
                let Some(popover) = button.popover() else { return eprintln!("menu-holds: FAULT: no menu") };
                let places = Rc::new(std::cell::RefCell::new(Vec::new()));
                let (seen, watched) = (places.clone(), popover.clone());
                let tick = app.window.add_tick_callback(move |_, _| {
                    if let Some(popup) = watched.surface().and_downcast::<gtk::gdk::Popup>() {
                        let place = (popup.position_x(), popup.position_y());
                        // Not placed yet: 0, 0.
                        if popup.is_mapped() && place != (0, 0) && seen.borrow().last() != Some(&place) {
                            seen.borrow_mut().push(place);
                        }
                    }
                    glib::ControlFlow::Continue
                });
                let id = app.chat.borrow().rows[last].id;
                // Right as it opens, and while it is open.
                wait(turn * 8).await;
                for _ in 0..3 {
                    app.message_updated(channel, id);
                    app.message_overlay.queue_allocate();
                    wait(250).await;
                }
                let fault = if places.borrow().len() == 1 { "ok" } else { "FAULT" };
                eprintln!("menu-holds: {fault} {:?}", places.borrow());
                tick.remove();
                popover.popdown();
                wait(400).await;
            }
            eprintln!("menu-holds: done");
            app.window.close();
        });
    }

    /// Demo `text-menu`: opens the menu of a message's text (Copy, Select
    /// All) again and again while messages change and the window grows and
    /// shrinks. On Windows `KUBECORD_POPUP_TRACE=1` tells each move of it.
    pub(crate) fn demo_text_menu(self: &Rc<Self>, channel: Snowflake) {
        // Plain text is a label, text with emoji a text view.
        fn text_in(widget: &gtk::Widget) -> Option<gtk::Widget> {
            let text = widget.is::<gtk::TextView>() || widget.downcast_ref::<gtk::Label>().is_some_and(|label| label.is_selectable());
            if text && widget.is_mapped() {
                return Some(widget.clone());
            }
            let mut child = widget.first_child();
            while let Some(at) = child {
                if let Some(view) = text_in(&at) {
                    return Some(view);
                }
                child = at.next_sibling();
            }
            None
        }
        let app = self.clone();
        glib::spawn_future_local(async move {
            let wait = |ms| glib::timeout_future(std::time::Duration::from_millis(ms));
            let find = || {
                let chat = app.chat.borrow();
                chat.rows.iter().rev().find_map(|entry| text_in(entry.row.upcast_ref()).map(|view| (entry.id, view)))
            };
            for _ in 0..60 {
                if find().is_some() {
                    break;
                }
                wait(250).await;
            }
            wait(1500).await;
            for turn in 0..6 {
                let found = find();
                if found.is_none() {
                    eprintln!("text-menu: {} rows", app.chat.borrow().rows.len());
                }
                let Some((id, view)) = found else { return eprintln!("text-menu: FAULT: no text") };
                eprintln!("text-menu: opening {turn}");
                if view.activate_action("menu.popup", None).is_err() {
                    return eprintln!("text-menu: FAULT: no menu");
                }
                wait(300).await;
                eprintln!("text-menu: window {turn}");
                if turn % 2 == 0 { app.window.maximize() } else { app.window.unmaximize() }
                for _ in 0..3 {
                    wait(200).await;
                    app.message_overlay.queue_allocate();
                }
                app.message_updated(channel, id);
                wait(400).await;
            }
            // Another kind of popup, in a window that is maximized, and one
            // that fills the screen.
            for full in [false, true] {
                if full { app.window.fullscreen() } else { app.window.maximize() }
                wait(1000).await;
                let last = app.chat.borrow().rows.len().saturating_sub(1);
                app.demo_hover(last);
                wait(400).await;
                eprintln!("text-menu: toolbar {}", if full { "fullscreen" } else { "maximized" });
                let Some(button) = app.toolbar.last_child().and_downcast::<gtk::MenuButton>() else {
                    return eprintln!("text-menu: FAULT: no toolbar");
                };
                button.popup();
                wait(700).await;
                button.popdown();
                wait(300).await;
            }
            eprintln!("text-menu: done");
            app.window.close();
        });
    }

    fn hover_message(self: &Rc<Self>, message_id: Snowflake, anchor: &gtk::Box) {
        // Choosing messages to share: no message actions; a deleted
        // message has its own (right-click) menu.
        let deleted = self
            .with_session(|session| {
                let channel = session.selected_channel?;
                session.store.read(|state| {
                    state.messages.get(&channel)?.get(message_id).map(|message| message.deleted)
                })
            })
            .flatten()
            .unwrap_or(false);
        if crate::share::active() || deleted {
            return;
        }
        {
            let mut hover = self.hover.borrow_mut();
            // Any motion cancels a pending hide.
            hover.generation += 1;
            if hover.menu_open || (hover.message == Some(message_id) && self.toolbar.is_visible()) {
                return;
            }
        }
        let Some(channel_id) = self.chat.borrow().channel else {
            return;
        };
        let Some((_, _, store)) = self.active() else {
            return;
        };
        // Shown before it is refilled: buttons changed while it is hidden
        // leave GTK measuring it at its old width, so moving from your own
        // message (with Edit) to someone else's left an empty gap.
        let was_visible = self.toolbar.is_visible();
        self.toolbar.set_visible(true);
        let filled = store.read(|state| {
            let message = state.messages.get(&channel_id)?.get(message_id)?;
            self.fill_toolbar(message, state);
            Some(())
        });
        if filled.is_none() {
            self.toolbar.set_visible(was_visible);
            return;
        }
        let previous = {
            let mut hover = self.hover.borrow_mut();
            hover.message = Some(message_id);
            hover.anchor.replace(anchor.downgrade())
        };
        if let Some(previous) = previous.and_then(|previous| previous.upgrade()) {
            previous.remove_css_class("kc-hovered");
        }
        anchor.add_css_class("kc-hovered");
        self.message_overlay.queue_allocate();
    }

    /// Hides the toolbar after a short grace period, unless the pointer
    /// reached it or another message in the meantime.
    fn schedule_toolbar_hide(self: &Rc<Self>) {
        let generation = {
            let mut hover = self.hover.borrow_mut();
            hover.generation += 1;
            hover.generation
        };
        let app = Rc::downgrade(self);
        glib::timeout_add_local_once(TOOLBAR_GRACE, move || {
            let Some(app) = app.upgrade() else {
                return;
            };
            let idle = {
                let hover = app.hover.borrow();
                hover.generation == generation && !hover.in_toolbar && !hover.menu_open
            };
            if idle {
                app.hide_toolbar();
            }
        });
    }

    pub(crate) fn hide_toolbar(&self) {
        if self.hover.borrow().menu_open {
            return;
        }
        let anchor = {
            let mut hover = self.hover.borrow_mut();
            hover.message = None;
            hover.in_toolbar = false;
            hover.anchor.take()
        };
        if let Some(anchor) = anchor.and_then(|anchor| anchor.upgrade()) {
            anchor.remove_css_class("kc-hovered");
        }
        self.toolbar.set_visible(false);
    }

    /// Defers fetching older history to an idle: the scroll position changes
    /// during layout, and showing the history spinner then would resize the
    /// list in the middle of allocating it.
    fn queue_load_older(self: &Rc<Self>) {
        if std::mem::replace(&mut self.chat.borrow_mut().older_queued, true) {
            return;
        }
        let app = Rc::downgrade(self);
        // Before the next frame: an ordinary idle may wait as long as
        // frames keep the window busy (a stream, a GIF, the scroll itself).
        glib::idle_add_local_full(glib::Priority::HIGH_IDLE, move || {
            if let Some(app) = app.upgrade() {
                app.chat.borrow_mut().older_queued = false;
                app.load_older();
            }
            glib::ControlFlow::Break
        });
    }

    fn set_pinned(self: &Rc<Self>, channel_id: Snowflake, message_id: Snowflake, pinned: bool) {
        let Some((_, http, _)) = self.active() else {
            return;
        };
        self.spawn(
            async move {
                if pinned {
                    http.pin_message(channel_id, message_id).await
                } else {
                    http.unpin_message(channel_id, message_id).await
                }
            },
            move |app, result| match result {
                Ok(()) => app.set_status(if pinned {
                    "Message pinned"
                } else {
                    "Message unpinned"
                }),
                Err(error) => app.report_failure("Could not change the pin", &error),
            },
        );
    }

    pub(crate) fn confirm_delete(self: &Rc<Self>, channel_id: Snowflake, message_id: Snowflake) {
        let dialog = adw::AlertDialog::new(Some("Delete Message?"), Some("This cannot be undone."));
        dialog.add_responses(&[("cancel", "Cancel"), ("delete", "Delete")]);
        dialog.set_response_appearance("delete", adw::ResponseAppearance::Destructive);
        dialog.set_default_response(Some("cancel"));
        dialog.set_close_response("cancel");
        let app = self.clone();
        dialog.connect_response(None, move |_, response| {
            if response != "delete" {
                return;
            }
            let Some((_, http, _)) = app.active() else {
                return;
            };
            app.spawn(
                async move { http.delete_message(channel_id, message_id).await },
                |app, result| {
                    if let Err(error) = result {
                        app.report_failure("Could not delete the message", &error);
                    }
                },
            );
        });
        dialog.present(Some(&self.window));
    }

    /// Shows the channel's pinned messages in a dialog.
    pub(crate) fn show_pins(self: &Rc<Self>) {
        let Some(channel_id) = self.chat.borrow().channel else {
            return;
        };
        let Some((_, http, _)) = self.active() else {
            return;
        };
        let (dialog, list) = self.pins_dialog();
        crate::video_setup::spawn_local(
            self,
            async move { http.pins(channel_id).await },
            move |app, result| {
                clear_box(&list);
                match result {
                    Ok(messages) => app.list_pins(&dialog, &list, messages),
                    Err(error) => list.append(&empty_state(
                        "dialog-warning-symbolic",
                        "Could Not Load Pins",
                        &error.to_string(),
                    )),
                }
            },
        );
    }

    /// The dialog, open, and the list in it, still loading.
    fn pins_dialog(&self) -> (adw::Dialog, gtk::Box) {
        let list = gtk::Box::new(gtk::Orientation::Vertical, 8);
        list.set_margin_top(12);
        list.set_margin_bottom(12);
        list.set_margin_start(12);
        list.set_margin_end(12);
        list.append(&crate::widgets::list_loader());
        let dialog = adw::Dialog::new();
        dialog.set_title("Pinned Messages");
        dialog.set_content_width(560);
        dialog.set_content_height(520);
        let scroll = gtk::ScrolledWindow::new();
        crate::smooth_scroll::attach(&scroll);
        scroll.set_policy(gtk::PolicyType::Never, gtk::PolicyType::Automatic);
        scroll.set_child(Some(&list));
        let view = adw::ToolbarView::new();
        view.add_top_bar(&adw::HeaderBar::new());
        view.set_content(Some(&scroll));
        dialog.set_child(Some(&view));
        dialog.present(Some(&self.window));
        (dialog, list)
    }

    /// Development aid: `messages` as the channel's pinned ones.
    pub(crate) fn demo_pins(self: &Rc<Self>, messages: Vec<Message>) {
        let (dialog, list) = self.pins_dialog();
        clear_box(&list);
        self.list_pins(&dialog, &list, messages);
    }

    /// Pinned messages, each with a jump button.
    fn list_pins(self: &Rc<Self>, dialog: &adw::Dialog, list: &gtk::Box, messages: Vec<Message>) {
        if messages.is_empty() {
            list.append(&empty_state("edit-find-symbolic", "No pinned messages in this channel.", ""));
        }
        if let Some((_, _, store)) = self.active() {
            store.read(|state| {
                for message in &messages {
                    let guild = state
                        .channels
                        .get(&message.channel_id)
                        .and_then(|channel| channel.guild_id);
                    let card = gtk::Box::new(gtk::Orientation::Vertical, 0);
                    card.add_css_class("card");
                    let body = self.message_body(message, true, guild, state);
                    body.set_margin_top(8);
                    body.set_margin_bottom(8);
                    body.set_margin_start(8);
                    body.set_margin_end(8);
                    card.append(&body);
                    let jump = gtk::Button::with_label("Jump");
                    jump.add_css_class("flat");
                    jump.set_halign(gtk::Align::End);
                    let app = self.clone();
                    let target = message.id;
                    let channel = message.channel_id;
                    let parent = dialog.clone();
                    jump.connect_clicked(move |_| {
                        parent.close();
                        app.jump_or_fetch(channel, target);
                    });
                    card.append(&jump);
                    list.append(&card);
                }
            });
        }
    }

    /// Jumps to a message, loading the history around it when necessary.
    /// Jumps to `message_id` in the just-opened `channel_id`: now if its row
    /// is already shown or nothing is loading (fetching around it if needed),
    /// otherwise as soon as the channel's first page of history arrives, so
    /// that page's render cannot snap the view back to the bottom afterwards.
    pub(crate) fn jump_when_ready(self: &Rc<Self>, channel_id: Snowflake, message_id: Snowflake) {
        let loading = self
            .with_session(|session| {
                session
                    .history
                    .get(&channel_id)
                    .is_some_and(|history| history.loading)
            })
            .unwrap_or(false);
        let shown = self
            .chat
            .borrow()
            .rows
            .iter()
            .any(|row| row.id == message_id);
        if loading && !shown {
            self.chat.borrow_mut().pending_jump = Some((channel_id, message_id));
        } else {
            self.chat.borrow_mut().pending_jump = None;
            self.jump_or_fetch(channel_id, message_id);
        }
    }

    /// Runs a jump [`jump_when_ready`](Self::jump_when_ready) deferred for
    /// `channel_id`, now that its history is in.
    fn take_pending_jump(self: &Rc<Self>, channel_id: Snowflake) {
        let pending = self.chat.borrow().pending_jump;
        if let Some((channel, message)) = pending
            && channel == channel_id
        {
            self.chat.borrow_mut().pending_jump = None;
            self.jump_or_fetch(channel, message);
        }
    }

    /// Asks for the messages around where a channel was left, as for a jump.
    /// Without them, the newest are asked for.
    pub(crate) fn fetch_place(self: &Rc<Self>, channel_id: Snowflake, message_id: Snowflake) {
        let Some((_, http, store)) = self.active() else { return };
        self.spawn(
            async move { http.messages_around(channel_id, 30, message_id).await },
            move |app, result| match result {
                Ok(messages) if !messages.is_empty() => {
                    store.write(|state| state.load_around(channel_id, messages));
                    app.history_loaded(channel_id);
                }
                _ => {
                    app.chat.borrow_mut().places.remove(&channel_id);
                    app.fetch_first_page(channel_id);
                }
            },
        );
    }

    pub(crate) fn jump_or_fetch(self: &Rc<Self>, channel_id: Snowflake, message_id: Snowflake) {
        if self.jump_to_message(message_id) {
            return;
        }
        let Some((_, http, store)) = self.active() else {
            return;
        };
        // The web client asks for 30 around a message it jumps to (captures
        // of 2026-12-02).
        self.spawn(
            async move { http.messages_around(channel_id, 30, message_id).await },
            move |app, result| match result {
                Ok(messages) => {
                    // Replace the window with the page around the target, so
                    // the list stays contiguous.
                    store.write(|state| state.load_around(channel_id, messages));
                    app.with_session_mut(|session| {
                        session.history.insert(channel_id, Default::default());
                    });
                    app.chat.borrow_mut().channel = None;
                    app.render_messages();
                    // The rows exist now (built synchronously); jump_to_message
                    // waits for their layout before centring. If the target is
                    // gone (e.g. deleted), say so rather than silently nothing.
                    if !app.jump_to_message(message_id) {
                        app.set_status("Couldn't find that message.");
                    }
                    app.update_present();
                }
                Err(error) => app.set_status(&format!("Could not load that message: {error}")),
            },
        );
    }

    // -- typing ----------------------------------------------------------

    /// Someone, you included, is typing in `channel`.
    pub(crate) fn note_typing(self: &Rc<Self>, channel: Snowflake, user_id: Snowflake) {
        self.with_session_mut(|session| {
            let list = session.typing.entry(channel).or_default();
            list.retain(|(id, _)| *id != user_id);
            list.push((user_id, std::time::Instant::now()));
        });
        self.render_typing();
        let app = self.clone();
        glib::timeout_add_seconds_local_once(crate::app::TYPING_TIMEOUT_SECS + 1, move || {
            app.render_typing();
        });
    }

    /// A user stops typing once their message arrives.
    pub(crate) fn clear_typing_for(self: &Rc<Self>, channel: Snowflake, user_id: Snowflake) {
        self.with_session_mut(|session| {
            if let Some(list) = session.typing.get_mut(&channel) {
                list.retain(|(id, _)| *id != user_id);
            }
        });
        self.render_typing();
    }

    pub(crate) fn render_typing(&self) {
        let names = self
            .with_session_mut(|session| {
                let channel = session.selected_channel?;
                let me = session.user.as_ref().map(|user| user.id);
                let list = session.typing.get_mut(&channel)?;
                list.retain(|(_, seen)| {
                    seen.elapsed().as_secs() < u64::from(crate::app::TYPING_TIMEOUT_SECS)
                });
                let ids: Vec<Snowflake> = list.iter().map(|(id, _)| *id).collect();
                let guild = session.selected_guild.filter(|_| !session.dm_mode);
                Some(session.store.read(|state| {
                    // Everyone else by name, then you.
                    let mut names: Vec<String> = ids
                        .iter()
                        .filter(|id| Some(**id) != me)
                        .filter_map(|id| state.users.get(id))
                        .map(|user| state.display_name(guild, user))
                        .collect();
                    if me.is_some_and(|me| ids.contains(&me)) {
                        names.push(YOU.to_owned());
                    }
                    names
                }))
            })
            .flatten()
            .unwrap_or_default();
        self.typing_label.set_label(&typing_text(&names));
    }
}

/// Stands for the account in the typing line.
const YOU: &str = "you";

/// "A is typing…", "A and B are typing…", "A, B and you are typing…":
/// everyone by name.
fn typing_text(names: &[String]) -> String {
    let Some((last, rest)) = names.split_last() else {
        return String::new();
    };
    if rest.is_empty() {
        if last == YOU {
            return "You are typing…".to_owned();
        }
        return format!("{last} is typing…");
    }
    format!("{} and {last} are typing…", rest.join(", "))
}

/// Which of `count` spans, one below the other, `y` is in: none above the
/// first, below the last or between two.
fn span_at(count: usize, y: f64, span: impl Fn(usize) -> Option<(f64, f64)>) -> Option<usize> {
    let (mut low, mut high) = (0, count);
    while low < high {
        let middle = (low + high) / 2;
        match span(middle) {
            Some((_, bottom)) if bottom <= y => low = middle + 1,
            _ => high = middle,
        }
    }
    if low == count {
        return None;
    }
    let (top, bottom) = span(low)?;
    (top <= y && y < bottom).then_some(low)
}

#[cfg(test)]
mod call_message_tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn a_call_is_missed_when_it_ended_without_us() {
        let call = |author: &str, people: &[&str], ended: bool| -> Message {
            let mut call = json!({"participants": people});
            if ended {
                call["ended_timestamp"] = json!("2026-12-30T20:55:00+00:00");
            }
            serde_json::from_value(json!({
                "id": "9", "channel_id": "8", "type": 3, "content": "", "timestamp": "2026-12-30T20:54:00+00:00",
                "author": {"id": author, "username": "someone"}, "call": call,
            }))
            .unwrap()
        };
        let me = Some(Snowflake::new(1));
        assert!(missed_call(&call("2", &["2"], true), me));
        assert!(!missed_call(&call("2", &["2"], false), me), "going on");
        assert!(!missed_call(&call("2", &["2", "1"], true), me), "we were in it");
        assert!(!missed_call(&call("1", &[], true), me), "our own");
    }
}

#[cfg(test)]
mod span_tests {
    use super::span_at;

    /// The crash: sharing messages with the pointer below the last one.
    #[test]
    fn below_the_last_row_is_no_row() {
        let rows = [(10.0, 20.0), (20.0, 30.0), (35.0, 40.0)];
        let at = |y| span_at(rows.len(), y, |index| Some(rows[index]));
        assert_eq!(at(5.0), None);
        assert_eq!(at(10.0), Some(0));
        assert_eq!(at(20.0), Some(1));
        assert_eq!(at(32.0), None);
        assert_eq!(at(39.0), Some(2));
        assert_eq!(at(40.0), None);
        assert_eq!(at(900.0), None);
        assert_eq!(span_at(0, 5.0, |_| unreachable!()), None);
    }
}

#[cfg(test)]
mod typing_tests {
    use super::*;

    #[test]
    fn an_empty_channel_asks_for_a_message_only_where_one_can_be_sent() {
        let mut state = State::default();
        let says = |state: &mut State, kind: u8, everyone: u64| {
            state.apply(
                "READY",
                &serde_json::json!({
                    "user": {"id": "1", "username": "me"},
                    "guilds": [{"id": "5", "name": "g", "owner_id": "2",
                        "roles": [{"id": "5", "name": "@everyone", "permissions": everyone.to_string()}],
                        "channels": [{"id": "10", "type": kind, "name": "c"}]}]
                }),
            );
            empty_channel(state, Snowflake(10)).0
        };
        let (view, send, history) = (permissions::VIEW_CHANNEL, permissions::SEND_MESSAGES, permissions::READ_MESSAGE_HISTORY);
        assert_eq!(says(&mut state, 0, view | send | history), "No Messages Yet");
        assert!(empty_channel(&state, Snowflake(10)).1.starts_with("Say something"));
        assert_eq!(says(&mut state, 0, view | history), "No Messages Yet");
        assert!(!empty_channel(&state, Snowflake(10)).1.starts_with("Say something"));
        assert_eq!(says(&mut state, 0, view | send), "No Message History");
        // A server's space.
        assert_eq!(says(&mut state, 20, view | send | history), "Nothing to Show Here");
    }

    fn names(list: &[&str]) -> Vec<String> {
        list.iter().map(|name| (*name).to_owned()).collect()
    }

    #[test]
    fn everyone_typing_is_named() {
        assert_eq!(typing_text(&[]), "");
        assert_eq!(typing_text(&names(&["Ana"])), "Ana is typing…");
        assert_eq!(typing_text(&names(&["you"])), "You are typing…");
        assert_eq!(
            typing_text(&names(&["Ana", "you"])),
            "Ana and you are typing…"
        );
        assert_eq!(
            typing_text(&names(&["Ana", "Bo", "Cy", "Dee", "you"])),
            "Ana, Bo, Cy, Dee and you are typing…"
        );
    }
}

/// The hover toolbar's natural size, measured from its buttons. GTK can
/// keep the box's own cached size from before a refill (an empty gap after
/// it loses Edit, or the last button hanging past its end after it gains
/// it); the buttons are new on every refill, so theirs is always current.
fn toolbar_size(toolbar: &gtk::Box) -> (i32, i32) {
    let Some(layout) = toolbar.layout_manager() else {
        let (_, natural) = toolbar.preferred_size();
        return (natural.width(), natural.height());
    };
    let (_, width, _, _) = layout.measure(toolbar, gtk::Orientation::Horizontal, -1);
    let (_, height, _, _) = layout.measure(toolbar, gtk::Orientation::Vertical, -1);
    #[allow(deprecated)]
    let style = toolbar.style_context();
    #[allow(deprecated)]
    let edges = [style.padding(), style.border(), style.margin()];
    let across: i32 = edges
        .iter()
        .map(|edge| i32::from(edge.left()) + i32::from(edge.right()))
        .sum();
    let down: i32 = edges
        .iter()
        .map(|edge| i32::from(edge.top()) + i32::from(edge.bottom()))
        .sum();
    (width + across, height + down)
}

#[cfg(test)]
mod page_tests {
    use super::*;

    #[test]
    fn the_first_page_fills_the_window_like_the_web_client() {
        // A small window: the 400 px floor, five 91 px rows, plus 5%; at least 10.
        assert_eq!(initial_page(500), 10);
        assert_eq!(initial_page(1080), 12);
        assert_eq!(initial_page(1440), 16);
        // A very tall window stops at 30.
        assert_eq!(initial_page(4000), 30);
        assert_eq!(scroll_page(500), 20);
    }
}

thread_local! {
    /// The Add Reaction picker, once built.
    static REACTION_PICKER: std::cell::RefCell<Option<gtk::Popover>> = const { std::cell::RefCell::new(None) };
    /// The `(channel, message)` the open reaction picker reacts to.
    static REACTION_TARGET: std::cell::Cell<Option<(Snowflake, Snowflake)>> = const { std::cell::Cell::new(None) };
}

/// Who a group DM's "added"/"removed" notice is about: Discord names them in
/// the message's mentions, and its author is whoever did it, so someone
/// named who is not the author was added or removed by them; no one else
/// named, and the author added someone unknown or left.
pub(crate) fn recipient_change_target(message: &kc_state::Message) -> Option<&kc_state::User> {
    message.mentions.first().filter(|user| user.id != message.author.id)
}

/// The notice for a group DM member change (`kind` 1 added, 2 removed),
/// names already escaped for markup.
pub(crate) fn recipient_change_text(kind: u8, author: &str, target: Option<&str>) -> String {
    match (kind, target) {
        (1, Some(target)) => format!("<b>{author}</b> added <b>{target}</b> to the group."),
        (1, None) => format!("<b>{author}</b> added someone to the group."),
        (_, Some(target)) => format!("<b>{author}</b> removed <b>{target}</b> from the group."),
        (_, None) => format!("<b>{author}</b> left the group."),
    }
}

#[cfg(test)]
mod recipient_change_tests {
    /// However dear a row is thought to be, a view that is not full gets a
    /// few a frame, but not of rows that take long to build.
    #[test]
    fn a_view_is_filled_by_a_few_rows_a_frame() {
        use std::time::Duration;
        let ms = Duration::from_millis;
        let count = |together: super::Together, each: Duration| (1..=20).find(|n| !together.another(each * *n as u32, *n)).unwrap();
        assert_eq!(count(super::Together::FILLING, Duration::from_micros(500)), 5);
        assert_eq!(count(super::Together::FILLING, ms(2)), 5);
        assert_eq!(count(super::Together::FILLING, ms(8)), 1);
        assert_eq!(count(super::Together::LATE, ms(1)), 3);
        assert_eq!(count(super::Together::ONE, Duration::from_micros(10)), 1);
    }

    use super::*;

    fn notice(kind: u8, author: &str, mentioned: &[&str]) -> String {
        let id = |name: &str| match name {
            "kyle" => "1",
            "lain" => "2",
            _ => "3",
        };
        let message: kc_state::Message = serde_json::from_value(serde_json::json!({
            "id": "10", "channel_id": "20", "type": kind, "content": "",
            "timestamp": "2026-12-12T19:08:00+00:00",
            "author": {"id": id(author), "username": author},
            "mentions": mentioned.iter().map(|name| serde_json::json!({"id": id(name), "username": name})).collect::<Vec<_>>(),
        }))
        .unwrap();
        let target = recipient_change_target(&message).map(|user| user.username.clone());
        recipient_change_text(kind, author, target.as_deref())
    }

    /// The bug: removing someone said the remover left.
    #[test]
    fn removing_someone_names_who_was_removed() {
        assert_eq!(notice(2, "kyle", &["lain"]), "<b>kyle</b> removed <b>lain</b> from the group.");
    }

    #[test]
    fn leaving_says_left() {
        // Discord names the leaver in the mentions too, or no one.
        assert_eq!(notice(2, "kyle", &["kyle"]), "<b>kyle</b> left the group.");
        assert_eq!(notice(2, "kyle", &[]), "<b>kyle</b> left the group.");
    }

    #[test]
    fn adding_names_who_was_added() {
        assert_eq!(notice(1, "kyle", &["gamma"]), "<b>kyle</b> added <b>gamma</b> to the group.");
        assert_eq!(notice(1, "kyle", &[]), "<b>kyle</b> added someone to the group.");
    }
}

/// For tests and demos: pages of older messages, `(channel, before, limit)`
/// to the page and how long it takes to arrive (ms).
pub(crate) type HistorySource = Rc<dyn Fn(Snowflake, Snowflake, u32) -> (Vec<kc_state::Message>, u64)>;

thread_local! {
    static HISTORY_SOURCE: std::cell::RefCell<Option<HistorySource>> = const { std::cell::RefCell::new(None) };
}

/// Serves older pages from `source` instead of Discord (tests and demos).
pub(crate) fn set_history_source(source: Option<HistorySource>) {
    HISTORY_SOURCE.with_borrow_mut(|slot| *slot = source);
}

/// How far from the top (px) older messages start loading: three screens,
/// at least 1500 px.
pub(crate) fn prefetch_distance(page: f64) -> f64 {
    (3.0 * page).max(1500.0)
}
