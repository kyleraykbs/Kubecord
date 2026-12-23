//! Drag and drop in a server's channel list: channels and categories are
//! dragged to a new place (with Manage Channels), and voice participants
//! onto another voice channel (with Move Members).
//!
//! A drop sends the new order to Discord; the list redraws from the
//! `CHANNEL_UPDATE`s that follow, so nothing moves here until Discord
//! agrees.

use std::rc::Rc;

use gtk::glib;
use gtk::prelude::*;

use kc_app::channel_settings::{Place, plan_move, slots};
use kc_core::Snowflake;
use kc_state::{Channel, permissions};

use crate::shell::AppState;

/// What a dragged channel or category carries, before its id.
const CHANNEL_DRAG: &str = "kc-channel:";
/// What a dragged voice participant carries, before their user id.
pub(crate) const VOICE_DRAG: &str = "kc-voice-user:";

/// The card a drag in the channel list carries under the pointer: `icon`
/// and `title` on a raised rounded background.
pub(crate) fn drag_card(icon: gtk::Widget, title: &str) -> gtk::Box {
    let card = gtk::Box::new(gtk::Orientation::Horizontal, 10);
    card.add_css_class("kc-drag-card");
    icon.set_valign(gtk::Align::Center);
    card.append(&icon);
    let title = gtk::Label::new(Some(title));
    title.set_xalign(0.0);
    title.add_css_class("kc-drag-card-title");
    title.set_ellipsize(gtk::pango::EllipsizeMode::End);
    title.set_max_width_chars(28);
    title.set_valign(gtk::Align::Center);
    card.append(&title);
    card
}

/// Which half of `widget` the pointer is over.
fn lower_half(target: &gtk::DropTarget, y: f64) -> bool {
    target.widget().is_some_and(|widget| y > f64::from(widget.height()) / 2.0)
}

fn clear_marks(widget: &gtk::Widget) {
    for class in ["kc-drop-above", "kc-drop-below", "kc-drop-into"] {
        widget.remove_css_class(class);
    }
}

/// The payload of a drag in the channel list.
enum Dragged {
    Channel(Snowflake),
    Voice(Snowflake),
}

fn parse(value: &glib::Value) -> Option<Dragged> {
    let text = value.get::<String>().ok()?;
    if let Some(id) = text.strip_prefix(CHANNEL_DRAG) {
        return id.parse().ok().map(Dragged::Channel);
    }
    text.strip_prefix(VOICE_DRAG)?.parse().ok().map(Dragged::Voice)
}

impl AppState {
    fn can_manage_channels(&self, guild: Snowflake) -> bool {
        self.with_session(|session| {
            session
                .store
                .read(|state| state.guild_permissions(guild) & permissions::MANAGE_CHANNELS != 0)
        })
        .unwrap_or(false)
    }

    /// Lets `widget` (a channel row or category header) be dragged to a new
    /// place, when the account may manage the server's channels.
    pub(crate) fn attach_channel_drag(self: &Rc<Self>, widget: &impl IsA<gtk::Widget>, channel: &Channel) {
        let Some(guild) = channel.guild_id else {
            return;
        };
        if channel.kind.is_thread() {
            return;
        }
        let source = gtk::DragSource::new();
        source.set_actions(gtk::gdk::DragAction::MOVE);
        let app = self.clone();
        let id = channel.id;
        source.connect_prepare(move |_, _, _| {
            if !app.can_manage_channels(guild) {
                return None;
            }
            Some(gtk::gdk::ContentProvider::for_value(&format!("{CHANNEL_DRAG}{id}").to_value()))
        });
        let (glyph_of, title) = (
            channel.clone(),
            if channel.kind.is_category() {
                channel.name.clone().unwrap_or_default().to_uppercase()
            } else {
                channel.display_name()
            },
        );
        source.connect_drag_begin(move |source, drag| {
            let card = drag_card(crate::sidebar::channel_glyph(&glyph_of), &title);
            crate::wobble::carry(source, drag, &card);
            if let Some(widget) = source.widget() {
                widget.add_css_class("kc-dragging");
            }
        });
        source.connect_drag_end(|source, _, _| {
            if let Some(widget) = source.widget() {
                widget.remove_css_class("kc-dragging");
            }
        });
        widget.add_controller(source);
    }

    /// Takes drops on a channel row or category header: a channel or
    /// category put before or after it (or, on a header, a channel put into
    /// the category), and, on a voice channel, a participant moved into it.
    pub(crate) fn attach_channel_drop(self: &Rc<Self>, widget: &impl IsA<gtk::Widget>, channel: &Channel) {
        let Some(guild) = channel.guild_id else {
            return;
        };
        if channel.kind.is_thread() {
            return;
        }
        let drop = gtk::DropTarget::new(String::static_type(), gtk::gdk::DragAction::MOVE);
        drop.set_preload(true);
        let is_category = channel.kind.is_category();
        let is_voice = channel.kind.is_voice() && !is_category;
        let target = channel.id;

        let app = self.clone();
        let place_for = move |dragged: Snowflake, lower: bool| -> Option<Place> {
            let dragged_category = app
                .with_session(|session| {
                    session.store.read(|state| state.channels.get(&dragged).map(|c| c.kind.is_category()))
                })
                .flatten()?;
            match (dragged_category, is_category) {
                (true, true) | (false, false) => {
                    Some(if lower { Place::After(target) } else { Place::Before(target) })
                }
                (false, true) => Some(Place::Into(target)),
                (true, false) => None,
            }
        };
        let place_for = Rc::new(place_for);

        let marks = place_for.clone();
        drop.connect_motion(move |drop, _, y| {
            let Some(widget) = drop.widget() else {
                return gtk::gdk::DragAction::empty();
            };
            clear_marks(&widget);
            match drop.value().as_ref().and_then(parse) {
                Some(Dragged::Channel(dragged)) => match marks(dragged, lower_half(drop, y)) {
                    Some(Place::Before(_)) => widget.add_css_class("kc-drop-above"),
                    Some(Place::After(_)) => widget.add_css_class("kc-drop-below"),
                    Some(Place::Into(_)) => widget.add_css_class("kc-drop-into"),
                    None => return gtk::gdk::DragAction::empty(),
                },
                Some(Dragged::Voice(_)) if is_voice => widget.add_css_class("kc-drop-into"),
                Some(Dragged::Voice(_)) => return gtk::gdk::DragAction::empty(),
                // Not loaded yet.
                None => {}
            }
            gtk::gdk::DragAction::MOVE
        });
        drop.connect_leave(|drop| {
            if let Some(widget) = drop.widget() {
                clear_marks(&widget);
            }
        });
        let app = self.clone();
        drop.connect_drop(move |drop, value, _, y| {
            if let Some(widget) = drop.widget() {
                clear_marks(&widget);
            }
            match parse(value) {
                Some(Dragged::Channel(dragged)) => {
                    let Some(place) = place_for(dragged, lower_half(drop, y)) else {
                        return false;
                    };
                    app.move_channel(guild, dragged, place);
                    true
                }
                Some(Dragged::Voice(user)) if is_voice => {
                    let allowed = app
                        .with_session(|session| {
                            session.store.read(|state| {
                                state.move_targets(guild).iter().any(|(channel, _)| *channel == target)
                            })
                        })
                        .unwrap_or(false);
                    if !allowed {
                        app.set_status("You can't move people into that channel");
                        return false;
                    }
                    app.voice_edit(guild, user, kc_http::MemberEdit::Move(Some(target)));
                    true
                }
                _ => false,
            }
        });
        widget.add_controller(drop);
    }

    /// Sends the positions that put `dragged` at `place`.
    fn move_channel(self: &Rc<Self>, guild: Snowflake, dragged: Snowflake, place: Place) {
        let Some((_, http, _)) = self.active() else {
            return;
        };
        let moves = self
            .with_session(|session| {
                session.store.read(|state| plan_move(&slots(state, guild), dragged, place))
            })
            .flatten();
        let Some(moves) = moves else {
            return;
        };
        self.spawn(async move { http.reorder_channels(guild, &moves).await }, |app, result| {
            if let Err(error) = result {
                app.report_failure("Could not move the channel", &error);
            }
        });
    }
}
