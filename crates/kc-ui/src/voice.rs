//! The voice channel view (who is connected, who is speaking) and joining
//! a voice channel from the sidebar.

use std::cell::Cell;
use std::rc::Rc;
use std::time::{Duration, Instant};

use gtk::prelude::*;
use libadwaita as adw;
use libadwaita::prelude::*;

use kc_core::Snowflake;
use kc_http::cdn;
use kc_state::{Channel, RingAction, StartCall};

use crate::session::{AccountId, Command};
use crate::shell::AppState;
use crate::tile_grid::{self, TileGrid};
use crate::widgets::{clear_box, empty_state, label};

const TILE_AVATAR: i32 = 80;
/// The biggest a tile's avatar gets.
const TILE_AVATAR_MOST: i32 = 160;

/// How big a tile's avatar is in a `width` × `height` tile: two thirds of
/// the height (it was a fixed 80, small in a big tile), never wider than
/// 45% of the tile, 48..=160. It sits in the tile's middle; the name lies
/// over it where they meet.
pub(crate) fn tile_avatar(width: i32, height: i32) -> i32 {
    if width <= 0 || height <= 0 {
        return TILE_AVATAR;
    }
    let by_height = (f64::from(height) * 0.66) as i32;
    let by_width = (f64::from(width) * 0.45) as i32;
    by_height.min(by_width).clamp(48, TILE_AVATAR_MOST)
}

/// The same in a small tile under an enlarged one, where the picture is all
/// there is to see: most of the height, 48 and up.
fn mini_avatar(width: i32, height: i32) -> i32 {
    let by_height = (f64::from(height) * 0.78) as i32;
    by_height.min(width / 2).clamp(48, TILE_AVATAR_MOST)
}

/// Keeps `avatar` sized to its tile (`size` of its width and height) as the
/// tile is laid out. An overlay
/// asks where each overlaid child goes on every layout, which gives the
/// tile's size without a callback every frame; the avatar is resized after
/// that layout (resizing within it would lay it out again mid-way).
fn grow_with_tile(tile: &gtk::Overlay, avatar: &libadwaita::Avatar, size: fn(i32, i32) -> i32) {
    let probe = gtk::Box::new(gtk::Orientation::Horizontal, 0);
    probe.set_can_target(false);
    tile.add_overlay(&probe);
    let avatar = avatar.downgrade();
    tile.connect_get_child_position(move |tile, child| {
        if child == probe.upcast_ref::<gtk::Widget>()
            && let Some(avatar) = avatar.upgrade()
        {
            let wanted = size(tile.width(), tile.height());
            if avatar.size() != wanted {
                glib::idle_add_local_once(move || avatar.set_size(wanted));
            }
        }
        None
    });
}

/// The biggest a picture gets in a conversation's call: as many pixels as are
/// asked for of it.
const FACE_MOST: i32 = 256;

/// How big each of `count` pictures is in a call `room` wide and high: they
/// grow with the room once it has more than they need.
fn face_size(count: usize, room: (i32, i32)) -> i32 {
    let least = match count {
        0..=2 => 112,
        3..=4 => 96,
        _ => 80,
    };
    let across = count.clamp(1, FACES_ACROSS);
    let down = count.max(1).div_ceil(FACES_ACROSS);
    let by_height = f64::from(room.1) * 0.6 / (down + 1) as f64;
    let by_width = f64::from(room.0) * 0.55 / across as f64;
    (by_height.min(by_width) as i32).clamp(least, FACE_MOST)
}

/// Gives every picture in `widget` the size `size`.
fn resize_faces(widget: &gtk::Widget, size: i32) {
    if let Some(avatar) = widget.downcast_ref::<libadwaita::Avatar>() {
        avatar.set_size(size);
        return;
    }
    let mut child = widget.first_child();
    while let Some(widget) = child {
        resize_faces(&widget, size);
        child = widget.next_sibling();
    }
}

/// The most pictures side by side.
const FACES_ACROSS: usize = 5;

/// The least and the most a tile in the row under an enlarged one is high.
const MINI_HEIGHT: (i32, i32) = (99, 240);

/// How big each of `count` tiles in the row under an enlarged one is (16:9),
/// in a call `room` wide and high: a quarter of the height, while they all
/// fit side by side. Past that they stay at the least and the row scrolls.
fn mini_tile(count: usize, room: (i32, i32)) -> (i32, i32) {
    let count = count.max(1) as i32;
    let across = (room.0 - tile_grid::SPACING * (count - 1)) / count;
    let height = (room.1 / 4).min(across * 9 / 16).clamp(MINI_HEIGHT.0, MINI_HEIGHT.1);
    (height * 16 / 9, height)
}

/// A camera or stream: account, person, and whether it is their stream.
pub(crate) type VideoKey = (AccountId, Snowflake, bool);

/// One person connected to a voice channel.
#[derive(Clone)]
pub(crate) struct Participant {
    id: Snowflake,
    name: String,
    avatar: String,
    muted: bool,
    deafened: bool,
    /// Muted or deafened by a moderator (shown red).
    server_muted: bool,
    server_deafened: bool,
    streaming: bool,
    is_self: bool,
    /// Rung, and not in the call yet.
    ringing: bool,
}

/// A made-up call for `KUBECORD_VIDEO_DEMO`.
pub(crate) struct DemoCall {
    people: Vec<Participant>,
    pub(crate) watching: Option<Snowflake>,
    /// When it began, for the modes that show how long it has lasted.
    start: Option<kc_state::CallStart>,
}

/// A video shown in a window of its own.
pub(crate) struct Popout {
    pub(crate) window: gtk::Window,
    picture: gtk::Picture,
    /// For a stream: its key, and the corner that shows who is watching.
    viewers: Option<(String, gtk::Box)>,
}

/// Someone watching a stream, as its tile shows them.
struct Viewer {
    name: String,
    avatar: String,
}

/// The most viewers shown by face; more make the last a "+N".
const MAX_VIEWER_FACES: usize = 3;

impl Popout {
    pub(crate) fn close(self) {
        self.window.close();
    }
}

/// What the tiles of one drawing of the call have in common.
struct CallContext {
    account: AccountId,
    /// We are in this call ourselves.
    joined: bool,
    /// Whose stream we are tuned into.
    watching: Option<Snowflake>,
    speaking: std::collections::HashSet<Snowflake>,
    /// The call's server (none in a DM call) and channel, which name its
    /// streams; the channel is unknown for the demo call.
    place: Option<(Option<Snowflake>, Snowflake)>,
}

/// What a tile shows.
enum Face {
    /// A camera or stream picture.
    Video(gtk::gdk::Paintable),
    /// No camera: the person's avatar.
    Avatar,
    /// A stream we asked to watch whose first picture has not arrived.
    Connecting,
    /// Someone's stream we are not watching.
    NotWatching,
    /// Our own stream, with its preview turned off.
    OwnStream,
    /// The picture is in a window of its own.
    PoppedOut,
}

/// Where a tile sits, which decides its size and controls.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Role {
    /// One of the grid, sized by it.
    Grid,
    /// Small, in the row under the enlarged tile.
    Mini,
    /// Enlarged; `true` when there are other tiles to hide or show.
    Stage(bool),
    /// Only the person's picture, this big, with no tile round it: a
    /// conversation's call with nothing to watch in it.
    Face(i32),
}

/// Whether a channel is voice-only (no text history of its own).
pub(crate) fn is_voice_only(channel: &Channel) -> bool {
    channel.kind.is_voice() && !channel.kind.is_text()
}

/// What the chat column shows for a channel.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum CallLayout {
    /// No call: the chat alone.
    Hidden,
    /// A DM call above its chat.
    WithChat,
    /// A voice channel: the call alone.
    Only,
    /// A voice channel with its text chat beside the call.
    Beside,
}

/// What decides who a call shows, and how.
#[derive(PartialEq)]
pub(crate) struct CallState {
    account: AccountId,
    channel_id: Snowflake,
    joined: bool,
    /// With whether their name and picture are known.
    people: Vec<(kc_state::VoiceState, bool)>,
    ringing: std::collections::HashSet<Snowflake>,
    started: Option<kc_state::CallStart>,
}

impl AppState {
    /// A click on a voice channel in the sidebar: the first click shows the
    /// channel, a second click within the desktop's double-click time joins
    /// it. Timed here rather than by a gesture because the sidebar is
    /// rebuilt after the first click, replacing the button that was clicked.
    pub(crate) fn voice_channel_clicked(self: &Rc<Self>, channel: Channel) {
        let window = gtk::Settings::default()
            .map(|settings| settings.gtk_double_click_time())
            .unwrap_or(400)
            .max(1) as u64;
        let now = Instant::now();
        let double = self.last_channel_click.get().is_some_and(|(id, at)| {
            id == channel.id && now.duration_since(at) <= Duration::from_millis(window)
        });
        if double {
            self.last_channel_click.set(None);
            self.join_voice_channel(&channel);
        } else {
            self.last_channel_click.set(Some((channel.id, now)));
            self.open_channel(channel);
        }
    }

    /// Connects to a voice channel and shows it. Joining the channel the
    /// account is already in does nothing.
    pub(crate) fn join_voice_channel(self: &Rc<Self>, channel: &Channel) {
        let Some((account, _, _)) = self.active() else {
            return;
        };
        let already = self
            .with_session(|session| {
                session
                    .voice
                    .as_ref()
                    .is_some_and(|voice| voice.channel_id == channel.id)
            })
            .unwrap_or(false);
        if self.with_session(|session| session.selected_channel) != Some(Some(channel.id)) {
            self.open_channel(channel.clone());
        }
        if already {
            return;
        }
        let _ = self.cmd_tx.try_send(Command::JoinVoice {
            account,
            guild_id: channel.guild_id,
            channel_id: channel.id,
            ring: false,
        });
        self.ask_about_microphone();
    }

    pub(crate) fn leave_voice(&self) {
        let Some(account) = self.model.borrow().active else {
            return;
        };
        let _ = self.cmd_tx.try_send(Command::LeaveVoice { account });
    }

    /// The DM header call button: hang up if we are in this DM's call, else
    /// start/join it.
    pub(crate) fn toggle_dm_call(self: &Rc<Self>) {
        let channel = self
            .with_session(|session| {
                let channel_id = session.selected_channel?;
                session
                    .store
                    .read(|state| state.channels.get(&channel_id).cloned())
            })
            .flatten();
        let Some(channel) = channel else {
            return;
        };
        if self.in_call_of(channel.id) {
            self.leave_voice();
        } else {
            self.join_call(&channel);
        }
    }

    /// Redraws the voice view when a voice channel — or a DM with a live
    /// call — is open.
    /// Redraws the call for the open channel, or takes it away when no one
    /// is in one any more.
    pub(crate) fn refresh_voice_view(self: &Rc<Self>) {
        crate::stalls::step("call view", || self.refresh_voice_view_now());
    }

    /// Someone's voice state changed, somewhere: in any channel of any
    /// server. Redraws the call on show if it was one of its own.
    pub(crate) fn voice_states_changed(self: &Rc<Self>) {
        self.forget_ended_calls();
        let shown = self
            .call_away()
            .or_else(|| self.with_session(|session| session.selected_channel).flatten());
        let now = shown.and_then(|channel_id| self.call_state(channel_id));
        if now.is_none() || self.voice_demo.borrow().is_some() || *self.call_drawn.borrow() != now {
            self.refresh_voice_view();
        }
    }

    fn call_state(&self, channel_id: Snowflake) -> Option<CallState> {
        let account = self.model.borrow().active?;
        self.with_session(|session| {
            let joined = session.voice.as_ref().is_some_and(|voice| voice.channel_id == channel_id);
            session.store.read(|state| {
                let mut people: Vec<_> = state
                    .voice_states
                    .values()
                    .filter(|voice| voice.channel_id == Some(channel_id))
                    .map(|voice| (voice.clone(), state.users.contains_key(&voice.user_id)))
                    .collect();
                people.sort_by_key(|(voice, _)| voice.user_id);
                CallState { account, channel_id, joined, people, ringing: state.ringing(channel_id), started: state.call_starts.get(&channel_id).copied() }
            })
        })
    }

    fn refresh_voice_view_now(self: &Rc<Self>) {
        self.check_call_window();
        let demo = self
            .voice_demo
            .borrow()
            .as_ref()
            .map(|demo| (demo.people.clone(), demo.watching));
        if let Some((people, watching)) = demo {
            let account = self.model.borrow().active.unwrap_or(0);
            self.build_call_view(account, &people, true, watching, None);
            self.show_call_room();
            return;
        }
        if let Some(channel_id) = self.call_away() {
            self.render_voice_view(channel_id);
            return;
        }
        let Some(channel_id) = self
            .with_session(|session| session.selected_channel)
            .flatten()
        else {
            return;
        };
        match self.call_layout(channel_id) {
            CallLayout::Hidden => {
                *self.call_drawn.borrow_mut() = self.call_state(channel_id);
                // The chat may have been hidden behind the call.
                if !self.chat_box.get_visible() {
                    self.render_messages();
                }
                self.set_call_layout(CallLayout::Hidden);
            }
            _ => self.render_voice_view(channel_id),
        }
    }

    /// Voice channels are the call alone; a DM shows its call above the chat
    /// while anyone, you or not, is in it.
    pub(crate) fn call_layout(&self, channel_id: Snowflake) -> CallLayout {
        self.with_session(|session| {
            let joined = session
                .voice
                .as_ref()
                .is_some_and(|voice| voice.channel_id == channel_id);
            session.store.read(|state| {
                if state.channels.get(&channel_id).is_some_and(is_voice_only) {
                    return if self.side_chat.get() { CallLayout::Beside } else { CallLayout::Only };
                }
                let active = state
                    .voice_states
                    .values()
                    .any(|voice| voice.guild_id.is_none() && voice.channel_id == Some(channel_id));
                if joined || active {
                    CallLayout::WithChat
                } else {
                    CallLayout::Hidden
                }
            })
        })
        .map_or(CallLayout::Hidden, |layout| self.call_room(channel_id, layout))
    }

    /// Gives the call above a DM's chat its share of the height: more where
    /// there is something to watch in it.
    pub(crate) fn place_call(&self) {
        let height = self.call_split.height();
        if height <= 0 || self.call_split.orientation() != gtk::Orientation::Vertical {
            return;
        }
        let share = {
            let prefs = self.capture.borrow();
            if self.call_watching.get() {
                prefs.call_share_watching.unwrap_or(crate::settings::CALL_SHARE_WATCHING)
            } else {
                prefs.call_share_faces.unwrap_or(crate::settings::CALL_SHARE_FACES)
            }
        };
        let position = ((f64::from(height) * share) as i32).max(crate::settings::CALL_HEIGHT_MIN);
        self.call_placed.set((height, position));
        self.call_split.set_position(position);
    }

    /// Keeps that share as the window changes its size, and remembers it when
    /// the line between them is dragged.
    pub(crate) fn keep_call_share(self: &Rc<Self>) {
        let app = Rc::downgrade(self);
        self.call_split.connect_max_position_notify(move |split| {
            let Some(app) = app.upgrade() else { return };
            // As high as before: what is in it wants more or less room.
            if split.height() == app.call_placed.get().0 {
                return;
            }
            let app = Rc::downgrade(&app);
            // Out of the layout this comes from.
            glib::idle_add_local_once(move || {
                if let Some(app) = app.upgrade() {
                    app.place_call();
                }
            });
        });
        let app = Rc::downgrade(self);
        self.call_split.connect_position_notify(move |split| {
            let Some(app) = app.upgrade() else { return };
            if !(app.call_area.is_visible() && app.chat_box.is_visible())
                || split.orientation() != gtk::Orientation::Vertical
            {
                return;
            }
            let (height, position) = (split.height(), split.position());
            // Moved by us, by the window, or pushed in for want of room: not
            // a choice.
            let (placed_in, placed_at) = app.call_placed.get();
            if height != placed_in || position == placed_at || (position < placed_at && position == split.max_position()) {
                return;
            }
            app.call_placed.set((height, position));
            let share = Some(f64::from(position) / f64::from(height));
            let watching = app.call_watching.get();
            app.update_prefs(|prefs| {
                if watching {
                    prefs.call_share_watching = share;
                } else {
                    prefs.call_share_faces = share;
                }
            });
        });
    }

    pub(crate) fn set_call_layout(&self, layout: CallLayout) {
        // Beside: the call on the left, the chat on the right; otherwise the
        // call sits above the chat.
        let orientation = if layout == CallLayout::Beside {
            gtk::Orientation::Horizontal
        } else {
            gtk::Orientation::Vertical
        };
        if self.call_split.orientation() != orientation {
            self.call_split.set_orientation(orientation);
            if orientation == gtk::Orientation::Horizontal {
                // The call takes a little more than half; the chat keeps
                // room for its messages.
                let width = self.call_split.width().max(self.chat_box.width() + self.call_area.width());
                self.call_split
                    .set_position((width * 11 / 20).min(width - 340).max(crate::settings::CALL_HEIGHT_MIN));
            } else {
                self.place_call();
            }
        }
        let away = self.call_window.borrow().is_some();
        self.call_area.set_visible(away || layout != CallLayout::Hidden);
        self.call_away.set_visible(away && layout != CallLayout::Hidden);
        self.chat_box.set_visible(layout != CallLayout::Only);
    }

    /// Starts (or joins) a one-to-one voice call with a user: opens the DM,
    /// connects to its call, and rings them.
    pub(crate) fn start_call_with(self: &Rc<Self>, user_id: Snowflake) {
        let Some((_, http, store)) = self.active() else {
            return;
        };
        if let Some(channel) = store.read(|state| state.dm_with(user_id).cloned()) {
            self.open_channel(channel.clone());
            self.join_call(&channel);
            return;
        }
        self.guard(crate::safety::Action::NewDm, move |app| app.call_new_dm(http, store, user_id));
    }

    /// Opens a new DM with a user and calls them (after the safety limits
    /// allowed it).
    fn call_new_dm(self: &Rc<Self>, http: kc_http::HttpClient, store: kc_state::Store, user_id: Snowflake) {
        self.spawn(
            async move { http.create_dm(user_id).await },
            move |app, result| match result {
                Ok(channel) => {
                    store.apply(
                        "CHANNEL_CREATE",
                        &serde_json::to_value(&channel).unwrap_or_default(),
                    );
                    let channel = store
                        .read(|state| state.channels.get(&channel.id).cloned())
                        .unwrap_or(channel);
                    app.open_channel(channel.clone());
                    app.join_call(&channel);
                }
                Err(error) => app.set_status(&format!("Could not start call: {error}")),
            },
        );
    }

    pub(crate) fn in_call_of(&self, channel_id: Snowflake) -> bool {
        self.with_session(|session| {
            session
                .voice
                .as_ref()
                .is_some_and(|voice| voice.channel_id == channel_id)
        })
        .unwrap_or(false)
    }

    /// Joins the call in a DM or group DM. Starting one rings the other
    /// person, or asks first in a group. In a guild voice channel, prefer
    /// [`join_voice_channel`].
    pub(crate) fn join_call(self: &Rc<Self>, channel: &Channel) {
        let Some((account, _, store)) = self.active() else {
            return;
        };
        let start = store.read(|state| state.start_call(channel.id));
        if start == StartCall::Ask && !self.in_call_of(channel.id) {
            self.ask_how_to_call(account, &store, channel);
        } else {
            self.enter_call(channel, start == StartCall::Ring);
        }
    }

    /// Asks whether starting a group's call rings everyone. Cancel has the
    /// keyboard, so an Enter or Space meant for a message starts nothing.
    fn ask_how_to_call(self: &Rc<Self>, account: AccountId, store: &kc_state::Store, channel: &Channel) {
        if self.call_question.borrow().is_some() {
            return;
        }
        let title = store.read(|state| state.channel_title(channel));
        let dialog = adw::AlertDialog::new(
            Some("Start a Call?"),
            Some(&format!("You can ring everyone in {title}, or join without ringing anyone.")),
        );
        dialog.add_responses(&[
            ("cancel", "Cancel"),
            ("silent", "Join Silently"),
            ("ring", "Call and Ring Everyone"),
        ]);
        dialog.set_response_appearance("ring", adw::ResponseAppearance::Suggested);
        dialog.set_default_response(Some("cancel"));
        dialog.set_close_response("cancel");
        let channel_id = channel.id;
        *self.call_question.borrow_mut() = Some((account, channel_id, dialog.clone()));
        let app = self.clone();
        let channel = channel.clone();
        dialog.connect_response(None, move |dialog, response| {
            app.call_question.borrow_mut().take_if(|(_, _, open)| open == dialog);
            if response == "cancel" || !app.is_open(account, channel_id) {
                return;
            }
            // Someone else may have started it this very moment.
            let starting = app
                .with_session(|session| session.store.read(|state| state.start_call(channel_id)))
                .is_some_and(|start| start != StartCall::Join);
            app.enter_call(&channel, starting && response == "ring");
        });
        dialog.present(Some(&self.window));
    }

    /// Whether that account and channel are what the window shows.
    pub(crate) fn is_open(&self, account: AccountId, channel_id: Snowflake) -> bool {
        self.model.borrow().active == Some(account)
            && self.with_session(|session| session.selected_channel).flatten() == Some(channel_id)
    }

    /// Takes the question of [`Self::ask_how_to_call`] away once it no longer
    /// is one: the call was started by someone else (the page then offers to
    /// join it), or another channel or account is open.
    pub(crate) fn review_call_question(&self) {
        let Some((account, channel_id, dialog)) = self.call_question.borrow().clone() else {
            return;
        };
        let stands = self.is_open(account, channel_id)
            && !self.in_call_of(channel_id)
            && self
                .with_session(|session| session.store.read(|state| state.start_call(channel_id)))
                == Some(StartCall::Ask);
        if !stands {
            self.call_question.borrow_mut().take();
            dialog.force_close();
        }
    }

    /// Connects to the call in a DM or group DM, ringing everyone or nobody.
    fn enter_call(self: &Rc<Self>, channel: &Channel, ring: bool) {
        let Some((account, _, _)) = self.active() else {
            return;
        };
        let channel_id = channel.id;
        if !self.in_call_of(channel_id) {
            let _ = self.cmd_tx.try_send(Command::JoinVoice {
                account,
                guild_id: None,
                channel_id,
                ring,
            });
            if ring {
                self.start_ring(channel_id, true);
                self.sounds.calling_all.set(true);
            }
            self.ask_about_microphone();
        }
        self.render_voice_view(channel_id);
    }

    /// Rings everyone in a conversation's call who is not in it, again.
    pub(crate) fn ring_everyone(self: &Rc<Self>, channel_id: Snowflake) {
        let Some((_, http, _)) = self.active().filter(|_| self.in_call_of(channel_id)) else {
            return;
        };
        self.start_ring(channel_id, true);
        self.sounds.calling_all.set(true);
        self.refresh_voice_view();
        self.spawn(
            async move { http.ring_call(channel_id).await },
            move |app, result| {
                if let Err(error) = result {
                    if app.calling_channel() == Some(channel_id) {
                        app.stop_ring(true);
                        app.refresh_voice_view();
                    }
                    app.set_status(&format!("Could not ring: {error}"));
                }
            },
        );
    }

    /// Rings one person in a conversation's call, or stops ringing them,
    /// from their menu.
    pub(crate) fn ring_person(self: &Rc<Self>, channel_id: Snowflake, user_id: Snowflake, action: RingAction) {
        let Some((_, http, store)) = self.active() else {
            return;
        };
        // They may have answered while the menu was open.
        if store.read(|state| state.ring_action(channel_id, user_id)) != Some(action) {
            return;
        }
        let (alone, others_rung) = store.read(|state| {
            (
                state.start_call(channel_id) != StartCall::Join,
                state.ringing(channel_id).iter().any(|user| *user != user_id),
            )
        });
        match action {
            RingAction::Ring => {
                // As in the web client, the ring is heard until someone is there.
                if alone && self.in_call_of(channel_id) {
                    self.start_ring(channel_id, true);
                    self.sounds.calling_all.set(false);
                }
                self.spawn(
                    async move { http.ring_person(channel_id, user_id).await },
                    move |app, result| {
                        if let Err(error) = result {
                            if !others_rung && app.calling_channel() == Some(channel_id) {
                                app.stop_ring(true);
                                app.refresh_voice_view();
                            }
                            app.set_status(&format!("Could not ring them: {error}"));
                        }
                    },
                );
            }
            RingAction::StopRinging => self.spawn(
                async move { http.stop_ringing(channel_id, Some(&[user_id])).await },
                move |app, result| match result {
                    Ok(()) => {
                        if !others_rung && app.calling_channel() == Some(channel_id) {
                            app.stop_ring(true);
                            app.refresh_voice_view();
                        }
                    }
                    Err(error) => app.set_status(&format!("Could not stop ringing them: {error}")),
                },
            ),
        }
    }

    /// Shows the call in a channel: a tile for each person and each stream.
    pub(crate) fn render_voice_view(self: &Rc<Self>, channel_id: Snowflake) {
        crate::stalls::step("call view", || self.render_voice_view_now(channel_id));
    }

    fn render_voice_view_now(self: &Rc<Self>, channel_id: Snowflake) {
        // There is one call page: another channel's call takes it back.
        if self.call_away().is_some_and(|away| away != channel_id) {
            self.put_call_back();
        }
        *self.call_drawn.borrow_mut() = self.call_state(channel_id);
        if self.call_away().is_some() {
            // What is on show here may be another channel altogether.
            if self.with_session(|session| session.selected_channel).flatten() == Some(channel_id) {
                self.set_call_layout(self.call_layout(channel_id));
            }
        } else {
            let layout = match self.call_layout(channel_id) {
                CallLayout::Only => CallLayout::Only,
                CallLayout::Beside => CallLayout::Beside,
                _ => CallLayout::WithChat,
            };
            self.set_call_layout(layout);
        }
        self.show_call_room();
        if self.is_stage(channel_id) {
            self.render_stage_view(channel_id);
            return;
        }
        let Some(account) = self.model.borrow().active else {
            return;
        };

        let Some((people, joined, watching)) = self
            .with_session(|session| {
                let here = session
                    .voice
                    .as_ref()
                    .filter(|voice| voice.channel_id == channel_id);
                let joined = here.is_some();
                let watching = here.and_then(|voice| voice.watching);
                let me = session.user.as_ref().map(|user| user.id);
                session.store.read(|state| {
                    let guild = state.channels.get(&channel_id)?.guild_id;
                    let mut people: Vec<Participant> = state
                        .voice_states
                        .values()
                        .filter(|voice| voice.channel_id == Some(channel_id))
                        .filter_map(|voice| {
                            let user = state.users.get(&voice.user_id)?;
                            let avatar = guild
                                .and_then(|guild| {
                                    let hash = state.member(guild, user.id)?.avatar.clone()?;
                                    Some(cdn::member_avatar(guild, user.id, &hash, 160))
                                })
                                .unwrap_or_else(|| {
                                    cdn::user_avatar(user.id, user.avatar.as_deref(), 160)
                                });
                            let (self_mute, self_deaf) = here
                                .filter(|_| Some(user.id) == me)
                                .and_then(|own| own.own_flags(channel_id))
                                .unwrap_or((voice.self_mute, voice.self_deaf));
                            Some(Participant {
                                id: user.id,
                                name: state.display_name(guild, user),
                                avatar,
                                muted: voice.mute || self_mute,
                                deafened: voice.deaf || self_deaf,
                                server_muted: voice.mute,
                                server_deafened: voice.deaf,
                                streaming: voice.self_stream,
                                is_self: Some(user.id) == me,
                                ringing: false,
                            })
                        })
                        .collect();
                    people.sort_by_key(|person| person.name.to_lowercase());
                    Some((people, joined, watching))
                })
            })
            .flatten()
        else {
            clear_box(&self.voice_view);
            self.voice_tiles.borrow_mut().clear();
            return;
        };
        self.build_call_view(account, &people, joined, watching, Some(channel_id));
    }

    /// Lays the call out. With nothing enlarged, every tile sits in a grid
    /// that fills the room; with one enlarged, it takes the room and the
    /// rest line up small beneath it.
    /// The people being rung in a conversation's call who have not answered.
    fn rung_people(&self, channel_id: Snowflake, people: &[Participant]) -> Vec<Participant> {
        // Everyone, until Discord says who is rung in a call just started.
        let calling = self.calling_channel() == Some(channel_id) && self.sounds.calling_all.get();
        self.with_session(|session| {
            session.store.read(|state| {
                let ringing = state.ringing(channel_id);
                let recipients = state.channels.get(&channel_id)?.recipients.as_ref()?;
                Some(
                    recipients
                        .iter()
                        .filter(|user| ringing.contains(&user.id) || (calling && ringing.is_empty()))
                        .filter(|user| !people.iter().any(|person| person.id == user.id))
                        .map(|user| {
                            let user = state.users.get(&user.id).unwrap_or(user);
                            Participant {
                                id: user.id,
                                name: state.display_name(None, user),
                                avatar: cdn::user_avatar(user.id, user.avatar.as_deref(), 160),
                                muted: false,
                                deafened: false,
                                server_muted: false,
                                server_deafened: false,
                                streaming: false,
                                is_self: false,
                                ringing: true,
                            }
                        })
                        .collect(),
                )
            })
        })
        .flatten()
        .unwrap_or_default()
    }

    /// "Ring …", over a conversation's call you are alone in: the other
    /// person again, or in a group whoever you pick.
    fn ring_button(self: &Rc<Self>, channel: &Channel) -> Option<gtk::Button> {
        let others = channel.recipients.as_ref().filter(|others| !others.is_empty())?;
        let (channel_id, group) = (channel.id, channel.kind == kc_state::ChannelType::GroupDm);
        let text = match others.as_slice() {
            [other] if !group => {
                let name = self
                    .with_session(|session| session.store.read(|state| state.display_name(None, other)))
                    .unwrap_or_else(|| other.username.clone());
                format!("Ring {name}")
            }
            _ => "Ring…".to_owned(),
        };
        let row = gtk::Box::new(gtk::Orientation::Horizontal, 8);
        let phone = gtk::Image::from_icon_name("call-start-symbolic");
        phone.add_css_class("kc-ring-phone");
        row.append(&phone);
        row.append(&label(&text, &[]));
        let button = gtk::Button::new();
        button.set_child(Some(&row));
        button.add_css_class("kc-ring-button");
        button.set_halign(gtk::Align::Center);
        let app = Rc::downgrade(self);
        button.connect_clicked(move |_| {
            let Some(app) = app.upgrade() else { return };
            if group {
                app.ring_dialog(channel_id);
            } else {
                app.ring_everyone(channel_id);
            }
        });
        Some(button)
    }

    /// The pictures of the people in a conversation's call, side by side.
    fn call_faces(self: &Rc<Self>, call: &CallContext, people: &[Participant], size: i32) -> gtk::Widget {
        let faces = gtk::FlowBox::new();
        faces.add_css_class("kc-call-faces");
        faces.set_selection_mode(gtk::SelectionMode::None);
        faces.set_homogeneous(true);
        faces.set_max_children_per_line(people.len().clamp(1, FACES_ACROSS) as u32);
        faces.set_column_spacing(36);
        faces.set_row_spacing(32);
        faces.set_halign(gtk::Align::Center);
        faces.set_valign(gtk::Align::Center);
        for person in people {
            faces.append(&self.call_tile(call, person, false, Role::Face(size)));
        }
        let mut child = faces.first_child();
        while let Some(slot) = child {
            slot.set_focusable(false);
            child = slot.next_sibling();
        }
        faces.upcast()
    }

    fn build_call_view(
        self: &Rc<Self>,
        account: AccountId,
        people: &[Participant],
        joined: bool,
        watching: Option<Snowflake>,
        channel_id: Option<Snowflake>,
    ) {
        clear_box(&self.voice_view);
        self.voice_tiles.borrow_mut().clear();
        self.call_bar.forget_tiles();
        // Once the new tiles have their places.
        let bar = Rc::downgrade(&self.call_bar);
        gtk::glib::timeout_add_local_once(Duration::from_millis(60), move || {
            if let Some(bar) = bar.upgrade() {
                bar.make_way();
            }
        });
        // The call controls, over the call you are in.
        self.call_bar.set_enabled(joined);
        // The channel to offer joining, when we are not in it.
        let join_target = channel_id
            .filter(|_| !joined)
            .and_then(|channel_id| {
                self.with_session(|session| {
                    session
                        .store
                        .read(|state| state.channels.get(&channel_id).cloned())
                })
            })
            .flatten();
        if people.is_empty() {
            self.voice_view.set_valign(gtk::Align::Center);
            let page = empty_state(
                "audio-volume-high-symbolic",
                "No One Is Here",
                "Nobody is in this voice channel yet.",
            );
            if let Some(channel) = join_target {
                page.set_child(Some(&self.join_button(channel)));
            }
            self.voice_view.append(&page);
            return;
        }
        self.voice_view.set_valign(gtk::Align::Fill);

        // A DM's or group DM's call: whoever is rung is among the people,
        // until the ring stops (answered, declined or given up).
        let conversation = channel_id
            .and_then(|channel_id| {
                self.with_session(|session| session.store.read(|state| state.channels.get(&channel_id).cloned()))
            })
            .flatten()
            .filter(|channel| channel.guild_id.is_none());
        let rung = conversation
            .as_ref()
            .map(|channel| self.rung_people(channel.id, people))
            .unwrap_or_default();
        // What stands over the people: Ring, and how long the call has lasted.
        let top = gtk::Box::new(gtk::Orientation::Vertical, 8);
        if joined
            && people.len() == 1
            && rung.is_empty()
            && let Some(ring) = conversation.as_ref().and_then(|channel| self.ring_button(channel))
        {
            top.append(&ring);
        }
        let everyone: Vec<Participant> = people.iter().chain(&rung).cloned().collect();
        let people = everyone.as_slice();

        // How long the call has been going, joined or not.
        let start = channel_id.and_then(|channel_id| {
            self.with_session(|session| session.store.read(|state| state.call_starts.get(&channel_id).copied()))
                .flatten()
        });
        let start = start.or_else(|| self.voice_demo.borrow().as_ref().and_then(|demo| demo.start));
        let mut length = None;
        if let Some(start) = start {
            let row = gtk::Box::new(gtk::Orientation::Horizontal, 6);
            row.add_css_class("kc-call-length");
            row.set_halign(gtk::Align::Center);
            let icon = gtk::Image::from_icon_name("call-start-symbolic");
            icon.add_css_class("dim-label");
            row.append(&icon);
            row.append(&crate::call_timer::label(start));
            length = Some(row);
        }

        let guild_of_call = channel_id.and_then(|channel_id| {
            self.with_session(|session| {
                session.store.read(|state| {
                    state
                        .channels
                        .get(&channel_id)
                        .and_then(|channel| channel.guild_id)
                })
            })
            .flatten()
        });

        // Streams first, then people, as Discord orders them. A stream is
        // always a tile of its own, next to its owner's.
        let tiles: Vec<(&Participant, bool)> = people
            .iter()
            .filter(|person| person.streaming)
            .map(|person| (person, true))
            .chain(people.iter().map(|person| (person, false)))
            .collect();

        let call = CallContext {
            account,
            joined,
            watching,
            speaking: self.speaking.borrow().clone(),
            place: channel_id.map(|channel_id| (guild_of_call, channel_id)),
        };
        // The enlarged tile, if it still shows a picture (or is about to).
        let focused = self.focused_video.get().filter(|(user, is_stream)| {
            tiles
                .iter()
                .find(|(person, stream)| person.id == *user && stream == is_stream)
                .is_some_and(|(person, stream)| {
                    matches!(
                        self.tile_face(&call, person, *stream),
                        Face::Video(_) | Face::Connecting
                    )
                })
        });

        // Tiles are for something to watch: a camera, a stream, an activity.
        let faces_only = conversation.as_ref().is_some_and(|channel| {
            tiles.iter().all(|(person, stream)| {
                !stream && matches!(self.tile_face(&call, person, false), Face::Avatar)
            }) && self.activity_tiles(channel.id, None, joined, None).is_empty()
        });

        if conversation.is_some() && self.call_watching.replace(!faces_only) == faces_only {
            self.place_call();
        }

        // Over an enlarged picture (below), so that it takes no room from it
        // and the row under it; else on top.
        let over = focused.and(length.take_if(|_| !faces_only));
        if let Some(length) = &length {
            top.append(length);
        }

        if faces_only {
            // In the middle of the whole view, not of what `top` leaves.
            let page = gtk::CenterBox::new();
            page.set_orientation(gtk::Orientation::Vertical);
            page.set_vexpand(true);
            page.set_start_widget(Some(&top));
            // As big as the room allows, now and as it changes.
            let count = people.len();
            let scroll = self.voice_view.ancestor(gtk::ScrolledWindow::static_type());
            let room = move || scroll.as_ref().map_or((0, 0), |scroll| (scroll.width(), scroll.height()));
            let faces = self.call_faces(&call, people, face_size(count, room()));
            page.set_center_widget(Some(&faces));
            if let Some(channel) = join_target {
                page.set_end_widget(Some(&self.join_button(channel)));
            }
            // An overlay asks where its children go at every layout.
            let probe = gtk::Box::new(gtk::Orientation::Horizontal, 0);
            probe.set_can_target(false);
            let view = gtk::Overlay::new();
            view.set_child(Some(&page));
            view.add_overlay(&probe);
            let (faces, shown) = (faces.downgrade(), Rc::new(Cell::new(face_size(count, room()))));
            view.connect_get_child_position(move |_, _| {
                let wanted = face_size(count, room());
                if shown.replace(wanted) != wanted
                    && let Some(faces) = faces.upgrade()
                {
                    glib::idle_add_local_once(move || resize_faces(&faces, wanted));
                }
                None
            });
            self.voice_view.append(&view);
            return;
        }
        if top.first_child().is_some() {
            self.voice_view.append(&top);
        }

        match focused {
            Some((user, is_stream)) => {
                let others: Vec<&(&Participant, bool)> = tiles
                    .iter()
                    .filter(|(person, stream)| !(person.id == user && *stream == is_stream))
                    .collect();
                if let Some((person, stream)) = tiles
                    .iter()
                    .find(|(person, stream)| person.id == user && *stream == is_stream)
                {
                    let stage =
                        self.call_tile(&call, person, *stream, Role::Stage(!others.is_empty()));
                    if let (Some(length), Some(stage)) = (&over, stage.downcast_ref::<gtk::Overlay>()) {
                        length.add_css_class("kc-over-picture");
                        length.set_valign(gtk::Align::Start);
                        stage.add_overlay(length);
                    }
                    self.voice_view.append(&stage);
                }
                let area = self.voice_view.ancestor(gtk::ScrolledWindow::static_type());
                let room = move || area.as_ref().map_or((0, 0), |area| (area.width(), area.height()));
                let activities = channel_id
                    .map(|channel| {
                        self.activity_tiles(channel, guild_of_call, joined, Some(mini_tile(1, room())))
                    })
                    .unwrap_or_default();
                if (!others.is_empty() || !activities.is_empty()) && !self.members_hidden.get() {
                    let strip = gtk::Box::new(gtk::Orientation::Horizontal, tile_grid::SPACING);
                    strip.set_halign(gtk::Align::Center);
                    for (person, stream) in others {
                        strip.append(&self.call_tile(&call, person, *stream, Role::Mini));
                    }
                    for tile in &activities {
                        strip.append(tile);
                    }
                    let scroll = gtk::ScrolledWindow::new();
                    scroll.set_policy(gtk::PolicyType::Automatic, gtk::PolicyType::Never);
                    scroll.set_child(Some(&strip));
                    // As big as the room allows, now and as it changes.
                    let count = strip.observe_children().n_items() as usize;
                    let resize = |strip: &gtk::Box, (width, height): (i32, i32)| {
                        let mut child = strip.first_child();
                        while let Some(tile) = child {
                            tile.set_size_request(width, height);
                            child = tile.next_sibling();
                        }
                    };
                    let shown = Cell::new(mini_tile(count, room()));
                    resize(&strip, shown.get());
                    let probe = gtk::Box::new(gtk::Orientation::Horizontal, 0);
                    probe.set_can_target(false);
                    let row = gtk::Overlay::new();
                    row.set_child(Some(&scroll));
                    row.add_overlay(&probe);
                    let strip = strip.downgrade();
                    row.connect_get_child_position(move |_, _| {
                        let wanted = mini_tile(count, room());
                        if shown.replace(wanted) != wanted
                            && let Some(strip) = strip.upgrade()
                        {
                            glib::idle_add_local_once(move || resize(&strip, wanted));
                        }
                        None
                    });
                    self.voice_view.append(&row);
                }
            }
            None => {
                let grid = TileGrid::new();
                grid.set_hexpand(true);
                grid.set_vexpand(true);
                // Activities first, as streams are: something to join.
                if let Some(channel) = channel_id {
                    for tile in self.activity_tiles(channel, guild_of_call, joined, None) {
                        grid.append(&tile);
                    }
                }
                for (person, stream) in &tiles {
                    grid.append(&self.call_tile(&call, person, *stream, Role::Grid));
                }
                self.voice_view.append(&grid);
            }
        }

        if let Some(channel) = join_target {
            self.voice_view.append(&self.join_button(channel));
        }
    }

    /// The button that joins a call we are not in: a guild voice channel
    /// or a DM call.
    fn join_button(self: &Rc<Self>, channel: Channel) -> gtk::Button {
        let guild = channel.guild_id.is_some();
        let join = gtk::Button::with_label(if guild { "Join Voice" } else { "Join Call" });
        join.add_css_class("suggested-action");
        join.add_css_class("pill");
        join.set_halign(gtk::Align::Center);
        let app = self.clone();
        join.connect_clicked(move |button| {
            // Once is enough; the page is redrawn when the call starts.
            button.set_sensitive(false);
            if guild {
                app.join_voice_channel(&channel);
            } else {
                app.join_call(&channel);
            }
        });
        join
    }

    /// What a tile has to show for a person (or, with `is_stream`, for
    /// their stream).
    fn tile_face(&self, call: &CallContext, person: &Participant, is_stream: bool) -> Face {
        let key = (call.account, person.id, is_stream);
        if self.popouts.borrow().contains_key(&key) {
            return Face::PoppedOut;
        }
        let video = self
            .videos
            .borrow()
            .get(&key)
            .map(|video| video.paintable.clone());
        if !is_stream {
            return video.map_or(Face::Avatar, Face::Video);
        }
        // Your own stream needs no watching: it is previewed locally.
        let tuned_in = person.is_self || call.watching == Some(person.id);
        match video {
            Some(paintable) if tuned_in => Face::Video(paintable),
            _ if person.is_self => Face::OwnStream,
            _ if call.watching == Some(person.id) => Face::Connecting,
            _ => Face::NotWatching,
        }
    }

    /// One tile of the call: a person (their camera, or their avatar) or a
    /// stream, at the size its place in the layout gives it.
    fn call_tile(
        self: &Rc<Self>,
        call: &CallContext,
        person: &Participant,
        is_stream: bool,
        role: Role,
    ) -> gtk::Widget {
        let account = call.account;
        let user_id = person.id;
        let key = (account, user_id, is_stream);
        let face = self.tile_face(call, person, is_stream);
        let stage = matches!(role, Role::Stage(_));
        let title = if is_stream {
            format!("{}'s stream", person.name)
        } else {
            format!("{}'s camera", person.name)
        };

        let tile = gtk::Overlay::new();
        if matches!(role, Role::Face(_)) {
            tile.add_css_class("kc-call-face");
            tile.set_halign(gtk::Align::Center);
            tile.set_valign(gtk::Align::Center);
        } else {
            tile.add_css_class("kc-tile");
            tile.set_overflow(gtk::Overflow::Hidden);
        }
        if person.ringing {
            tile.add_css_class("kc-rung");
        }
        if is_stream || matches!(face, Face::Video(_)) {
            tile.add_css_class("kc-tile-dark");
        }
        if !is_stream && call.speaking.contains(&user_id) {
            tile.add_css_class("kc-speaking");
        }
        match role {
            // The row gives a small one its size.
            Role::Grid | Role::Face(_) | Role::Mini => {}
            Role::Stage(_) => {
                tile.set_hexpand(true);
                tile.set_vexpand(true);
                tile.set_size_request(-1, 180);
            }
        }

        // -- what fills the tile -----------------------------------------
        let avatar_size = match role {
            Role::Mini => mini_avatar(0, 0),
            Role::Face(size) => size,
            _ => TILE_AVATAR,
        };
        let centred = |children: &[gtk::Widget]| {
            let column = gtk::Box::new(gtk::Orientation::Vertical, 8);
            column.set_halign(gtk::Align::Center);
            column.set_valign(gtk::Align::Center);
            for child in children {
                child.set_halign(gtk::Align::Center);
                column.append(child);
            }
            column
        };
        let caption = |text: &str| {
            let caption = label(text, &["kc-tile-caption"]);
            caption.set_ellipsize(gtk::pango::EllipsizeMode::End);
            caption.upcast::<gtk::Widget>()
        };
        let content: gtk::Widget = match &face {
            Face::Video(paintable) => {
                let picture = gtk::Picture::for_paintable(paintable);
                // Always whole: filling the tile would cut the top and
                // bottom off a phone held upright.
                picture.set_content_fit(gtk::ContentFit::Contain);
                picture.upcast()
            }
            Face::Avatar => {
                let avatar = self
                    .images
                    .avatar(avatar_size, &person.name, Some(&person.avatar));
                // In the grid and on stage, as big as the tile allows.
                match role {
                    Role::Face(_) => {}
                    Role::Mini => grow_with_tile(&tile, &avatar, mini_avatar),
                    _ => grow_with_tile(&tile, &avatar, tile_avatar),
                }
                let avatar = self.wear(&avatar, Some(&person.avatar), self.decoration_of(None, user_id), false);
                crate::nitro::plays_over(&avatar, &tile);
                crate::nitro::talks(&avatar, call.speaking.contains(&user_id));
                if person.ringing {
                    // Round it, as the picture itself is grayed.
                    let pulse = gtk::Box::new(gtk::Orientation::Horizontal, 0);
                    pulse.add_css_class("kc-rung-pulse");
                    pulse.append(&avatar);
                    centred(&[pulse.upcast()]).upcast()
                } else {
                    centred(&[avatar.upcast()]).upcast()
                }
            }
            Face::Connecting => {
                let spinner = crate::widgets::loader(32);
                let mut children = vec![spinner.upcast::<gtk::Widget>()];
                if role != Role::Mini {
                    children.push(caption("Connecting to stream…"));
                }
                centred(&children).upcast()
            }
            Face::NotWatching => {
                if call.joined {
                    let watch = gtk::Button::with_label(if role == Role::Mini {
                        "Watch"
                    } else {
                        "Watch Stream"
                    });
                    watch.add_css_class("kc-watch");
                    watch.add_css_class("suggested-action");
                    let app = self.clone();
                    watch.connect_clicked(move |_| {
                        let _ = app
                            .cmd_tx
                            .try_send(Command::WatchStream { account, user_id });
                    });
                    centred(&[watch.upcast()]).upcast()
                } else {
                    centred(&[caption("Join to watch")]).upcast()
                }
            }
            Face::OwnStream => centred(&[caption("You're live")]).upcast(),
            Face::PoppedOut => {
                let back = gtk::Button::with_label("Pop In");
                back.add_css_class("kc-watch");
                let app = self.clone();
                back.connect_clicked(move |_| app.pop_in_video(key));
                let mut children = Vec::new();
                if role != Role::Mini {
                    children.push(caption("In its own window"));
                }
                children.push(back.upcast());
                centred(&children).upcast()
            }
        };
        // A stream not being watched shows its still, dimmed, behind the
        // button: what is on it, before joining or tuning in.
        let content = match (&face, call.place) {
            (Face::NotWatching, Some((guild, channel))) => {
                let still = gtk::Picture::new();
                still.set_content_fit(gtk::ContentFit::Contain);
                still.set_can_shrink(true);
                still.add_css_class("kc-stream-still");
                let key = crate::session::stream_key(guild, channel, user_id);
                self.follow_stream_preview(key, &still, 0);
                let layered = gtk::Overlay::new();
                layered.set_child(Some(&still));
                layered.add_overlay(&content);
                layered.upcast()
            }
            _ => content,
        };
        tile.set_child(Some(&content));

        // -- along the bottom: name, members toggle, viewers -------------
        // One row, so a long name gives way (ellipsized) instead of running
        // under the toggle or the viewers' faces.
        let bottom = gtk::CenterBox::new();
        bottom.set_valign(gtk::Align::End);
        bottom.set_margin_start(6);
        bottom.set_margin_end(6);
        bottom.set_margin_bottom(6);
        let name = gtk::Box::new(gtk::Orientation::Horizontal, 5);
        name.add_css_class("kc-tile-name");
        name.set_halign(gtk::Align::Start);
        name.set_valign(gtk::Align::End);
        name.set_margin_end(6);
        let small_icon = |icon: &str, tooltip: &str| {
            let image = gtk::Image::from_icon_name(icon);
            image.set_pixel_size(12);
            image.set_tooltip_text(Some(tooltip));
            image
        };
        if is_stream {
            name.append(&small_icon("video-display-symbolic", "Stream"));
        }
        let text = gtk::Label::new(Some(&person.name));
        text.set_ellipsize(gtk::pango::EllipsizeMode::End);
        text.set_max_width_chars(28);
        name.append(&text);
        if !is_stream {
            if person.muted {
                let icon = small_icon(
                    crate::widgets::mic_muted_icon(),
                    if person.server_muted {
                        "Server Muted"
                    } else {
                        "Muted"
                    },
                );
                if person.server_muted {
                    icon.add_css_class("kc-server-muted");
                }
                name.append(&icon);
            }
            if person.deafened {
                let icon = small_icon(
                    crate::widgets::deafened_icon(),
                    if person.server_deafened {
                        "Server Deafened"
                    } else {
                        "Deafened"
                    },
                );
                if person.server_deafened {
                    icon.add_css_class("kc-server-muted");
                }
                name.append(&icon);
            }
        }
        bottom.set_start_widget(Some(&name));
        // Who is watching a stream, bottom right, as the web client shows
        // them: a few faces, all of them named on hover.
        if is_stream && let Some((guild, channel)) = call.place {
            let viewers =
                self.stream_viewers(&crate::session::stream_key(guild, channel, user_id));
            let size = match role {
                Role::Mini => 18,
                Role::Grid | Role::Face(_) => 24,
                Role::Stage(_) => 28,
            };
            if let Some(faces) = self.viewer_faces(&viewers, size) {
                faces.set_margin_start(6);
                bottom.set_end_widget(Some(&faces));
            }
        }
        if matches!(role, Role::Face(_)) {
            // Named on hover; the corner says muted or deafened.
            tile.set_tooltip_text(Some(&if person.ringing {
                format!("Ringing {}…", person.name)
            } else {
                person.name.clone()
            }));
            text.set_visible(false);
            if person.deafened && let Some(muted) = text.next_sibling().filter(|_| person.muted) {
                muted.set_visible(false);
            }
            name.remove_css_class("kc-tile-name");
            name.add_css_class("kc-call-face-badge");
            name.set_halign(gtk::Align::End);
            name.set_margin_end(0);
            name.set_visible(person.muted || person.deafened);
            bottom.set_start_widget(gtk::Widget::NONE);
            tile.add_overlay(&name);
        } else {
            tile.add_overlay(&bottom);
        }

        if is_stream && !stage {
            let live = gtk::Label::new(Some("LIVE"));
            live.add_css_class("kc-badge");
            live.set_halign(gtk::Align::End);
            live.set_valign(gtk::Align::Start);
            live.set_margin_end(6);
            live.set_margin_top(6);
            tile.add_overlay(&live);
        }

        // -- controls: pop out, and on the enlarged tile the rest ---------
        let has_video = matches!(face, Face::Video(_));
        let controls = gtk::Box::new(gtk::Orientation::Horizontal, 4);
        controls.add_css_class("kc-tile-controls");
        controls.set_valign(gtk::Align::Start);
        controls.set_margin_top(6);
        if stage {
            controls.add_css_class("kc-shown");
            controls.set_halign(gtk::Align::End);
            controls.set_margin_end(6);
        } else {
            controls.set_halign(gtk::Align::Start);
            controls.set_margin_start(6);
        }
        let control = |icon: &str, tooltip: &str| {
            let button = gtk::Button::from_icon_name(icon);
            button.set_tooltip_text(Some(tooltip));
            button
        };
        if has_video && role != Role::Mini {
            let info = control("dialog-information-symbolic", "Stream information");
            let app = self.clone();
            info.connect_clicked(move |_| {
                app.video_info.borrow_mut().toggle(key);
                app.refresh_voice_view();
            });
            controls.append(&info);
        }
        if has_video {
            let pop = control("window-new-symbolic", "Pop out into its own window");
            let app = self.clone();
            let title = title.clone();
            pop.connect_clicked(move |_| app.pop_out_video(key, &title));
            controls.append(&pop);
        }
        if stage {
            let minimise = control("view-restore-symbolic", "Back to the grid");
            let app = self.clone();
            minimise.connect_clicked(move |_| app.set_focused_video(None));
            controls.append(&minimise);
            if is_stream && !person.is_self {
                let stop = gtk::Button::with_label("Stop Watching");
                let app = self.clone();
                stop.connect_clicked(move |_| {
                    let _ = app.cmd_tx.try_send(Command::StopWatching { account });
                });
                controls.append(&stop);
            }
        }
        if controls.first_child().is_some() {
            tile.add_overlay(&controls);
        }

        // -- information about the picture, when asked for ----------------
        if has_video && role != Role::Mini && self.video_info.borrow().shown(key) {
            let panel = self.video_info_label(key);
            panel.set_halign(gtk::Align::Start);
            panel.set_valign(gtk::Align::Start);
            panel.set_margin_start(6);
            panel.set_margin_top(6);
            // On a tile the controls share this corner while the pointer
            // is over it, and the panel moves down out of their way.
            if !stage {
                panel.add_css_class("kc-video-info-yields");
            }
            tile.add_overlay(&panel);
        }

        // -- hide or show the others, under the enlarged tile -------------
        if role == Role::Stage(true) {
            let hidden = self.members_hidden.get();
            let toggle = gtk::Button::new();
            toggle.add_css_class("kc-members-toggle");
            let icons = gtk::Box::new(gtk::Orientation::Horizontal, 4);
            icons.append(&gtk::Image::from_icon_name(if hidden {
                "pan-up-symbolic"
            } else {
                "pan-down-symbolic"
            }));
            icons.append(&gtk::Image::from_icon_name("system-users-symbolic"));
            toggle.set_child(Some(&icons));
            toggle.set_tooltip_text(Some(if hidden {
                "Show Members"
            } else {
                "Hide Members"
            }));
            toggle.set_halign(gtk::Align::Center);
            toggle.set_valign(gtk::Align::End);
            let app = self.clone();
            toggle.connect_clicked(move |_| {
                app.members_hidden.set(!app.members_hidden.get());
                app.refresh_voice_view();
            });
            self.call_bar.set_members_button(toggle.upcast_ref());
            bottom.set_center_widget(Some(&toggle));
        }

        // Clicking a picture enlarges it (or, enlarged, puts it back); an
        // avatar opens the profile. Right-click always opens the user menu.
        let focusable = matches!(face, Face::Video(_) | Face::Connecting);
        let click = gtk::GestureClick::new();
        let app = self.clone();
        click.connect_released(move |gesture, _, _, _| {
            if focusable {
                app.set_focused_video((!stage).then_some((user_id, is_stream)));
            } else if !is_stream && let Some(widget) = gesture.widget() {
                app.show_profile(user_id, &widget);
            }
        });
        tile.add_controller(click);
        if focusable || !is_stream {
            tile.set_cursor_from_name(Some("pointer"));
        }
        // A stream's tile is about the stream; a person's, about them.
        self.call_bar.add_tile(tile.upcast_ref(), user_id, is_stream);

        if !is_stream {
            self.voice_tiles
                .borrow_mut()
                .insert(user_id, tile.clone().upcast());
        }
        tile.upcast()
    }

    /// Sets (or clears) the enlarged video and redraws the voice view.
    pub(crate) fn set_focused_video(self: &Rc<Self>, value: Option<(Snowflake, bool)>) {
        self.focused_video.set(value);
        self.refresh_voice_view();
    }

    // -- who is watching a stream ---------------------------------------

    /// The people watching a stream (its STREAM_UPDATE `viewer_ids`), as
    /// far as the cache knows them, its owner left out.
    fn stream_viewers(&self, stream_key: &str) -> Vec<Viewer> {
        let Some((guild, _, owner)) = crate::session::stream_key_target(stream_key) else {
            return Vec::new();
        };
        self.with_session(|session| {
            session.store.read(|state| {
                let Some(stream) = state.streams.get(stream_key) else {
                    return Vec::new();
                };
                stream
                    .viewer_ids
                    .iter()
                    .filter(|id| **id != owner)
                    .filter_map(|id| state.users.get(id))
                    .map(|user| {
                        let avatar = guild
                            .and_then(|guild| {
                                let hash = state.member(guild, user.id)?.avatar.clone()?;
                                Some(cdn::member_avatar(guild, user.id, &hash, 64))
                            })
                            .unwrap_or_else(|| cdn::user_avatar(user.id, user.avatar.as_deref(), 64));
                        Viewer {
                            name: state.display_name(guild, user),
                            avatar,
                        }
                    })
                    .collect()
            })
        })
        .unwrap_or_default()
    }

    /// A few overlapping faces of the people watching, the last a "+N" when
    /// there are more, everyone named in the tooltip; `None` when nobody is.
    fn viewer_faces(&self, viewers: &[Viewer], size: i32) -> Option<gtk::Widget> {
        if viewers.is_empty() {
            return None;
        }
        let shown = viewers.len().min(MAX_VIEWER_FACES);
        let step = size - size / 3;
        let faces = gtk::Fixed::new();
        faces.add_css_class("kc-viewers");
        faces.set_size_request(size + step * (shown as i32 - 1), size);
        faces.set_halign(gtk::Align::End);
        faces.set_valign(gtk::Align::End);
        for (index, viewer) in viewers.iter().take(shown).enumerate() {
            let x = f64::from(step * index as i32);
            if index + 1 == shown && viewers.len() > shown {
                let more = gtk::Label::new(Some(&format!("+{}", viewers.len() - shown + 1)));
                more.add_css_class("kc-viewers-more");
                more.set_size_request(size, size);
                faces.put(&more, x, 0.0);
            } else {
                let face = self.images.avatar(size, &viewer.name, Some(&viewer.avatar));
                faces.put(&face, x, 0.0);
            }
        }
        let names: Vec<&str> = viewers.iter().map(|viewer| viewer.name.as_str()).collect();
        faces.set_tooltip_text(Some(&format!("Watching\n{}", names.join("\n"))));
        Some(faces.upcast())
    }

    /// A stream's viewers changed: its tile and its window show the new
    /// faces.
    pub(crate) fn stream_viewers_changed(self: &Rc<Self>, stream_key: &str) {
        let popouts: Vec<gtk::Box> = self
            .popouts
            .borrow()
            .values()
            .filter_map(|popout| popout.viewers.as_ref())
            .filter(|(key, _)| key == stream_key)
            .map(|(_, corner)| corner.clone())
            .collect();
        if !popouts.is_empty() {
            let viewers = self.stream_viewers(stream_key);
            for corner in popouts {
                clear_box(&corner);
                if let Some(faces) = self.viewer_faces(&viewers, 32) {
                    corner.append(&faces);
                }
            }
        }
        let shown = self.with_session(|session| session.selected_channel).flatten();
        let channel = crate::session::stream_key_target(stream_key).map(|(_, channel, _)| channel);
        if shown.is_some() && shown == channel {
            self.refresh_voice_view();
        }
    }

    // -- videos in their own windows -------------------------------------

    /// Moves a camera or stream into a window of its own. Closing that
    /// window puts it back in the call.
    pub(crate) fn pop_out_video(self: &Rc<Self>, key: VideoKey, title: &str) {
        crate::stalls::step("video popout", || self.pop_out_video_now(key, title));
    }

    fn pop_out_video_now(self: &Rc<Self>, key: VideoKey, title: &str) {
        if let Some(popout) = self.popouts.borrow().get(&key) {
            popout.window.present();
            return;
        }
        let Some(paintable) = self
            .videos
            .borrow()
            .get(&key)
            .map(|video| video.paintable.clone())
        else {
            return;
        };
        let picture = gtk::Picture::for_paintable(&paintable);
        picture.set_content_fit(gtk::ContentFit::Contain);
        // The information button shows while the pointer is over the
        // window; its panel stays until it is clicked again.
        let view = gtk::Overlay::new();
        view.add_css_class("kc-popout");
        view.set_child(Some(&picture));
        let panel = self.video_info_label(key);
        panel.set_halign(gtk::Align::Start);
        panel.set_valign(gtk::Align::Start);
        panel.set_margin_start(6);
        panel.set_margin_top(6);
        panel.add_css_class("kc-video-info-yields");
        panel.set_visible(self.video_info.borrow().shown(key));
        view.add_overlay(&panel);
        let controls = gtk::Box::new(gtk::Orientation::Horizontal, 4);
        controls.add_css_class("kc-tile-controls");
        controls.set_halign(gtk::Align::Start);
        controls.set_valign(gtk::Align::Start);
        controls.set_margin_start(6);
        controls.set_margin_top(6);
        let info = gtk::Button::from_icon_name("dialog-information-symbolic");
        info.set_tooltip_text(Some("Stream information"));
        let app = self.clone();
        let shown = panel.clone();
        info.connect_clicked(move |_| {
            let on = app.video_info.borrow_mut().toggle(key);
            shown.set_visible(on);
        });
        controls.append(&info);
        let dock = crate::widgets::dock_button();
        let app = self.clone();
        dock.connect_clicked(move |_| app.pop_in_video(key));
        controls.append(&dock);
        // For a stream we are watching (not our own), a way to stop without
        // the right-click menu, as the in-call tile has.
        let (account, user_id, is_stream) = key;
        let watching = self
            .voice_demo
            .borrow()
            .as_ref()
            .map(|demo| demo.watching)
            .unwrap_or_else(|| {
                self.with_session(|session| session.voice.as_ref().and_then(|voice| voice.watching))
                    .flatten()
            });
        let watching_this = is_stream && watching == Some(user_id);
        if watching_this {
            let stop = gtk::Button::with_label("Stop Watching");
            let app = self.clone();
            stop.connect_clicked(move |_| {
                let _ = app.cmd_tx.try_send(Command::StopWatching { account });
            });
            controls.append(&stop);
        }
        view.add_overlay(&controls);
        // The same right-click menu as in the call: volume and so on.
        if is_stream {
            self.attach_stream_menu(&view, user_id);
        } else {
            self.attach_user_menu(&view, user_id);
        }
        // A stream's viewers, bottom right, kept current by
        // `stream_viewers_changed`.
        let place = self
            .with_session(|session| session.voice.as_ref().map(|voice| (voice.guild_id, voice.channel_id)))
            .flatten();
        let viewers = place.filter(|_| is_stream).map(|(guild, channel)| {
            let stream_key = crate::session::stream_key(guild, channel, user_id);
            let corner = gtk::Box::new(gtk::Orientation::Horizontal, 0);
            corner.set_halign(gtk::Align::End);
            corner.set_valign(gtk::Align::End);
            corner.set_margin_end(12);
            corner.set_margin_bottom(12);
            if let Some(faces) = self.viewer_faces(&self.stream_viewers(&stream_key), 32) {
                corner.append(&faces);
            }
            view.add_overlay(&corner);
            (stream_key, corner)
        });
        let window = gtk::Window::builder()
            .title(title)
            .default_width(960)
            .default_height(540)
            .child(&view)
            .build();
        window.set_application(self.window.application().as_ref());
        crate::platform::opens_over(&window, &self.window);
        let fills = |window: &gtk::Window| {
            crate::platform::may_fill_screen(window);
            window.set_fullscreened(!window.is_fullscreen());
        };

        // Double-click (or F / F11) fills the screen; Escape leaves it.
        let double = gtk::GestureClick::new();
        let target = window.clone();
        double.connect_released(move |_, presses, _, _| {
            if presses == 2 {
                fills(&target);
            }
        });
        picture.add_controller(double);
        let keys = gtk::EventControllerKey::new();
        let target = window.clone();
        keys.connect_key_pressed(move |_, key, _, _| match key {
            gtk::gdk::Key::f | gtk::gdk::Key::F | gtk::gdk::Key::F11 => {
                fills(&target);
                gtk::glib::Propagation::Stop
            }
            gtk::gdk::Key::Escape if target.is_fullscreen() => {
                target.set_fullscreened(false);
                gtk::glib::Propagation::Stop
            }
            _ => gtk::glib::Propagation::Proceed,
        });
        window.add_controller(keys);

        let app = self.clone();
        window.connect_close_request(move |_| {
            // Closed by hand: back into the call. (Closed because the
            // video ended, it has been forgotten already.)
            if app.popouts.borrow_mut().remove(&key).is_some() {
                app.refresh_voice_view();
            }
            gtk::glib::Propagation::Proceed
        });
        self.popouts.borrow_mut().insert(
            key,
            Popout {
                window: window.clone(),
                picture,
                viewers,
            },
        );
        if self.focused_video.get() == Some((key.1, key.2)) {
            self.focused_video.set(None);
        }
        window.present();
        self.refresh_voice_view();
    }

    /// Closes a video's own window, which puts it back in the call.
    pub(crate) fn pop_in_video(self: &Rc<Self>, key: VideoKey) {
        let popout = self.popouts.borrow_mut().remove(&key);
        if let Some(popout) = popout {
            popout.window.close();
            self.refresh_voice_view();
        }
    }

    /// A video restarted: its window, if it has one, shows the new picture.
    pub(crate) fn update_popout(&self, key: VideoKey) {
        if let (Some(popout), Some(video)) = (
            self.popouts.borrow().get(&key),
            self.videos.borrow().get(&key),
        ) {
            popout.picture.set_paintable(Some(&video.paintable));
        }
    }

    /// Closes every video window (the call ended, or kubecord is closing).
    pub(crate) fn close_popouts(&self) {
        let popouts: Vec<Popout> = self.popouts.borrow_mut().drain().map(|(_, p)| p).collect();
        for popout in popouts {
            popout.close();
        }
        self.put_call_back();
    }

    /// Development aid (`KUBECORD_VIDEO_DEMO`): a made-up call with
    /// locally generated video, to check the layout without a real one.
    /// The value picks the state: `grid`, `focus`, `focus-two` (a call of
    /// two, one of them seen as their picture), `hidden` (focused, with the
    /// others hidden), `popout`, `info` and `info-grid` (information
    /// panels showing), or `sequence` (watch a stream, enlarge a camera,
    /// then put it back).
    pub(crate) fn show_video_demo(self: &Rc<Self>, mode: &str) {
        let account = self.model.borrow().active.unwrap_or(0);
        let person = |id: u64, name: &str, streaming: bool| Participant {
            id: Snowflake::new(id),
            name: name.to_owned(),
            avatar: String::new(),
            muted: id.is_multiple_of(3),
            deafened: id == 6,
            server_muted: id == 3,
            server_deafened: false,
            streaming,
            is_self: id == 2,
            ringing: false,
        };
        let two = mode == "focus-two";
        let mut people = vec![
            person(1, "kyleraykbs", true),
            person(2, "Lambda Ignition", true),
            person(3, "lain", false),
            person(4, "Gamma", false),
            person(5, "someone with a rather long name", false),
            person(6, "Delta", false),
        ];
        // Streams from the first two, cameras from the first three.
        let mut keys = vec![(1, true), (2, true), (1, false), (2, false), (3, false)];
        if two {
            people.truncate(2);
            people[1].streaming = false;
            keys = vec![(1, true), (1, false)];
        }
        let mut feeds = Vec::new();
        for (id, stream) in keys {
            let feed = std::sync::Arc::new(kc_media::decode::VideoFeed::default());
            if let Some(video) = crate::live::LiveVideo::start(feed.clone()) {
                self.videos
                    .borrow_mut()
                    .insert((account, Snowflake::new(id), stream), video);
            }
            feeds.push(feed);
        }
        // The last camera is a phone held upright, with a red top and a blue
        // bottom that every tile has to show.
        if let Some(video) = self.videos.borrow_mut().get_mut(&(account, Snowflake::new(3), false)) {
            let (width, height) = (90, 160);
            let pixels: Vec<u8> = (0..height)
                .flat_map(|row| match row {
                    0..12 => [220, 40, 40],
                    148.. => [40, 80, 220],
                    _ => [150, 150, 150],
                }
                .repeat(width))
                .collect();
            video.paintable = gtk::gdk::MemoryTexture::new(
                width as i32,
                height,
                gtk::gdk::MemoryFormat::R8g8b8,
                &gtk::glib::Bytes::from_owned(pixels),
                width * 3,
            )
            .upcast();
        }
        std::thread::spawn(move || {
            let Ok(frames) = kc_media::decode::test_pattern(90, 30) else {
                return;
            };
            for frame in frames.iter().cycle().take(1800) {
                for feed in &feeds {
                    feed.push(frame.clone(), kc_voice::rtp::is_keyframe(frame));
                }
                std::thread::sleep(Duration::from_millis(33));
            }
        });
        *self.voice_demo.borrow_mut() = Some(DemoCall {
            people,
            // The demo's own user is 1: a stream in its own window is another's.
            watching: Some(Snowflake::new(if mode == "popout" { 2 } else { 1 })),
            start: two.then(|| kc_state::CallStart { at: kc_state::time::unix_millis_now() - 360_000, exact: true }),
        });
        self.stack.set_visible_child_name("chat");
        self.set_call_layout(CallLayout::Only);
        // The voice panel too, with a made-up ping (`KUBECORD_DEMO_PING`,
        // milliseconds) to show the signal bars.
        self.voice_panel.set_visible(true);
        let ping = std::env::var("KUBECORD_DEMO_PING")
            .ok()
            .and_then(|millis| millis.parse().ok())
            .unwrap_or(40);
        self.note_ping(Some(ping));
        let stream = (Snowflake::new(if mode == "popout" { 2 } else { 1 }), true);
        let camera = (Snowflake::new(3), false);
        match mode {
            "focus" | "focus-two" => self.focused_video.set(Some(stream)),
            // Information panels: on the enlarged stream, or on grid tiles.
            "info" => {
                self.focused_video.set(Some(stream));
                self.video_info
                    .borrow_mut()
                    .toggle((account, stream.0, true));
            }
            "info-grid" => {
                let mut info = self.video_info.borrow_mut();
                info.toggle((account, stream.0, true));
                info.toggle((account, camera.0, false));
            }
            "hidden" => {
                self.focused_video.set(Some(stream));
                self.members_hidden.set(true);
            }
            // The same with the controls over it, the arrow included: the
            // members button is above them.
            "hidden-bar" => {
                self.focused_video.set(Some(stream));
                self.members_hidden.set(true);
                let bar = self.call_bar.clone();
                gtk::glib::timeout_add_local_once(Duration::from_millis(3000), move || {
                    bar.show_room(Some(true), 3, None);
                    bar.show_now();
                });
            }
            "grid-bar" => {
                let bar = self.call_bar.clone();
                gtk::glib::timeout_add_local_once(Duration::from_millis(3000), move || bar.show_now());
            }
            "popout" => {
                self.refresh_voice_view();
                self.pop_out_video((account, stream.0, true), "Lambda Ignition's stream");
                // Save the pop-out window of its own (it is a separate
                // surface, so the main screenshot does not hold it) to
                // `<screenshot>.popout.png`, to check its controls.
                if let Ok(path) = std::env::var("KUBECORD_SCREENSHOT") {
                    let app = self.clone();
                    let key = (account, stream.0, true);
                    if let Some(window) = app.popouts.borrow().get(&key).map(|p| p.window.clone()) {
                        window.present();
                        // Its right-click menu, as `<screenshot>.menu.png`.
                        let (app, menu) = (self.clone(), format!("{path}.menu.png"));
                        gtk::glib::timeout_add_local_once(Duration::from_millis(1000), move || {
                            app.show_stream_menu(stream.0, window.upcast_ref(), 300.0, 200.0);
                            gtk::glib::timeout_add_local_once(Duration::from_millis(1200), move || {
                                let mut child = window.last_child();
                                while let Some(widget) = child {
                                    if let Some(popover) = widget.downcast_ref::<gtk::Popover>() {
                                        let _ = crate::app::save_window_png(popover, std::path::Path::new(&menu));
                                    }
                                    child = widget.prev_sibling();
                                }
                            });
                        });
                    }
                    gtk::glib::timeout_add_local_once(Duration::from_millis(3000), move || {
                        if let Some(window) =
                            app.popouts.borrow().get(&key).map(|p| p.window.clone())
                        {
                            let path = format!("{path}.popout.png");
                            if let Err(error) =
                                crate::app::save_window_png(&window, std::path::Path::new(&path))
                            {
                                eprintln!("demo: could not save the pop-out: {error}");
                            }
                        }
                    });
                }
            }
            "sequence" => {
                self.focused_video.set(Some(stream));
                let app = self.clone();
                gtk::glib::timeout_add_local_once(Duration::from_millis(700), move || {
                    app.set_focused_video(Some(camera));
                });
                let app = self.clone();
                gtk::glib::timeout_add_local_once(Duration::from_millis(1400), move || {
                    app.set_focused_video(None);
                });
            }
            _ => {}
        }
        self.refresh_voice_view();
    }

    /// Lights or clears the speaking ring on a person's tile and sidebar
    /// row, without redrawing either.
    pub(crate) fn show_speaking(&self, user_id: Snowflake, speaking: bool) {
        let tiles = self.voice_tiles.borrow();
        let rows = self.voice_rows.borrow();
        // You, also on your own avatar in the user bar.
        let me = self.with_session(|session| session.user.as_ref().map(|user| user.id)).flatten();
        let own = (me == Some(user_id)).then(|| self.user_avatar_slot.clone().upcast::<gtk::Widget>());
        for widget in [tiles.get(&user_id), rows.get(&user_id), own.as_ref()]
            .into_iter()
            .flatten()
        {
            crate::nitro::talks(widget, speaking);
            if speaking {
                widget.add_css_class("kc-speaking");
            } else {
                widget.remove_css_class("kc-speaking");
            }
        }
    }
}

impl AppState {
    /// The ringing card for a call to us, over the top of the window: who is
    /// calling, Decline and Accept. It never takes the keyboard. As a dialog
    /// with Accept focused, it had whoever was typing join the call.
    pub(crate) fn show_incoming_call(self: &Rc<Self>, channel_id: Snowflake) {
        if self
            .incoming_call
            .borrow()
            .as_ref()
            .is_some_and(|(ringing, _)| *ringing == channel_id)
        {
            return;
        }
        if let Some((_, old)) = self.incoming_call.borrow_mut().take() {
            take_down(&old);
        }
        let Some(caller) = self
            .with_session(|session| {
                session.store.read(|state| {
                    let channel = state.channels.get(&channel_id)?;
                    // A DM shows the other person; a group DM shows itself.
                    let solo = channel
                        .recipients
                        .as_ref()
                        .filter(|recipients| recipients.len() == 1)
                        .and_then(|recipients| recipients.first());
                    Some(match solo {
                        Some(user) => (
                            state.display_name(None, user),
                            Some(cdn::user_avatar(user.id, user.avatar.as_deref(), 160)),
                        ),
                        None => (
                            channel.display_name(),
                            channel
                                .icon
                                .as_deref()
                                .map(|hash| cdn::channel_icon(channel_id, hash, 160)),
                        ),
                    })
                })
            })
            .flatten()
        else {
            return;
        };
        let (name, avatar_url) = caller;

        // Not autohide: that is what takes the keyboard (and a click
        // elsewhere would close it). A popover is above dialogs too.
        let popover = gtk::Popover::new();
        popover.set_autohide(false);
        popover.set_has_arrow(false);
        popover.set_position(gtk::PositionType::Bottom);
        popover.set_parent(&self.window);
        popover.set_pointing_to(Some(&gtk::gdk::Rectangle::new(self.window.width() / 2, 48, 1, 1)));
        let card = gtk::Box::new(gtk::Orientation::Vertical, 6);
        card.set_size_request(260, -1);
        card.set_margin_top(20);
        card.set_margin_bottom(24);
        card.set_margin_start(24);
        card.set_margin_end(24);
        let avatar = self.images.avatar(96, &name, avatar_url.as_deref());
        avatar.add_css_class("kc-ringing");
        avatar.set_halign(gtk::Align::Center);
        avatar.set_margin_bottom(10);
        card.append(&avatar);
        let title = gtk::Label::new(Some(&name));
        title.add_css_class("title-3");
        title.set_wrap(true);
        title.set_justify(gtk::Justification::Center);
        card.append(&title);
        let subtitle = gtk::Label::new(Some("Incoming Call…"));
        subtitle.add_css_class("dim-label");
        card.append(&subtitle);

        let decline = gtk::Button::from_icon_name("call-stop-symbolic");
        decline.add_css_class("kc-call-decline");
        decline.set_tooltip_text(Some("Decline"));
        let accept = gtk::Button::from_icon_name("call-start-symbolic");
        accept.add_css_class("kc-call-accept");
        accept.set_tooltip_text(Some("Accept"));
        let buttons = gtk::Box::new(gtk::Orientation::Horizontal, 16);
        buttons.set_halign(gtk::Align::Center);
        buttons.set_margin_top(18);
        buttons.append(&decline);
        buttons.append(&accept);
        card.append(&buttons);
        let hide = gtk::Button::from_icon_name("window-close-symbolic");
        hide.set_tooltip_text(Some("Hide without answering"));
        hide.add_css_class("flat");
        hide.add_css_class("circular");
        hide.set_halign(gtk::Align::End);
        hide.set_valign(gtk::Align::Start);
        for button in [&decline, &accept, &hide] {
            // Only a click answers.
            button.set_focusable(false);
        }
        let layers = gtk::Overlay::new();
        layers.set_child(Some(&card));
        layers.add_overlay(&hide);
        popover.set_child(Some(&layers));
        let app = self.clone();
        hide.connect_clicked(move |_| app.dismiss_incoming_call(channel_id));

        let app = self.clone();
        decline.connect_clicked(move |_| {
            app.dismiss_incoming_call(channel_id);
            let Some((_, http, _)) = app.active() else {
                return;
            };
            let me = app
                .with_session(|session| session.user.as_ref().map(|user| user.id))
                .flatten();
            app.spawn(
                async move {
                    let me: Vec<Snowflake> = me.into_iter().collect();
                    http.stop_ringing(channel_id, Some(&me)).await
                },
                |app, result| {
                    if let Err(error) = result {
                        app.set_status(&format!("Could not decline: {error}"));
                    }
                },
            );
        });
        let app = self.clone();
        accept.connect_clicked(move |_| {
            app.dismiss_incoming_call(channel_id);
            let channel = app
                .with_session(|session| {
                    session
                        .store
                        .read(|state| state.channels.get(&channel_id).cloned())
                })
                .flatten();
            if let Some(channel) = channel {
                app.open_channel(channel.clone());
                // Answering never rings, even if the caller just hung up.
                app.enter_call(&channel, false);
            }
        });
        popover.popup();
        *self.incoming_call.borrow_mut() = Some((channel_id, popover));
        if !self.do_not_disturb() {
            self.start_ring(channel_id, false);
        }
    }

    /// Takes the ringing card for `channel_id` away, if it shows.
    pub(crate) fn dismiss_incoming_call(&self, channel_id: Snowflake) {
        self.withdraw_call_notification(channel_id);
        self.stop_ring(false);
        let card = {
            let mut current = self.incoming_call.borrow_mut();
            if current
                .as_ref()
                .is_some_and(|(ringing, _)| *ringing == channel_id)
            {
                current.take().map(|(_, card)| card)
            } else {
                None
            }
        };
        if let Some(card) = card {
            take_down(&card);
        }
    }
}

/// Closes a ringing card for good, after its button's click has run.
fn take_down(card: &gtk::Popover) {
    card.popdown();
    let card = card.clone();
    gtk::glib::idle_add_local_once(move || card.unparent());
}

#[cfg(test)]
mod tile_avatar_tests {
    use super::*;

    /// The tiles from the reports: big ones (fixed 80 before), and a short
    /// one above the Join Call button (about 48 before).
    #[test]
    fn avatars_fill_more_of_their_tile() {
        assert!(tile_avatar(340, 190) >= 120, "{:?}", tile_avatar(340, 190));
        assert!(tile_avatar(290, 160) >= 100, "{:?}", tile_avatar(290, 160));
        assert!(tile_avatar(210, 115) >= 70, "{:?}", tile_avatar(210, 115));
    }

    #[test]
    fn it_stays_well_inside_the_tile() {
        for (width, height) in [(340, 190), (290, 160), (210, 115), (200, 140), (600, 340), (900, 500), (180, 300)] {
            let size = tile_avatar(width, height);
            assert!((height - size) / 2 >= 15, "{width}x{height}: {size}");
            assert!(f64::from(size) <= f64::from(width) * 0.45, "{width}x{height}: {size}");
        }
    }

    #[test]
    fn call_pictures_grow_with_the_room() {
        // A small room leaves them as they were.
        assert_eq!(face_size(2, (500, 250)), 112);
        // The row under a stream: a quarter of the height, while they fit.
        assert_eq!(mini_tile(2, (1050, 800)), (355, 200));
        assert_eq!(mini_tile(2, (0, 0)), (176, 99));
        assert_eq!(mini_tile(20, (1050, 800)), (176, 99));
        assert!(mini_tile(4, (1050, 800)).0 * 4 + 24 <= 1050);
        assert_eq!(mini_avatar(355, 200), 156);
        assert_eq!(face_size(2, (0, 0)), 112);
        // A large one does not, up to what the picture has.
        assert_eq!(face_size(2, (1050, 796)), 238);
        assert_eq!(face_size(2, (3000, 2000)), FACE_MOST);
        // Ten in two rows take less each, and always fit beside each other.
        let many = face_size(10, (1050, 796));
        assert!(many < 238 && many * 5 < 1050, "{many}");
    }

    #[test]
    fn it_grows_with_the_tile_and_has_bounds() {
        let sizes: Vec<i32> = (100..=600).step_by(20).map(|height| tile_avatar(height * 16 / 9, height)).collect();
        assert!(sizes.windows(2).all(|pair| pair[1] >= pair[0]), "{sizes:?}");
        assert_eq!(tile_avatar(2000, 1200), TILE_AVATAR_MOST);
        assert_eq!(tile_avatar(60, 40), 48);
        assert_eq!(tile_avatar(0, 0), TILE_AVATAR);
    }
}
