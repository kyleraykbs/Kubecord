//! What shows while someone's soundboard sound plays: a blue ring round
//! their avatar (in the channel list and on their call tile) and the
//! sound's emoji popping up over it, until the sound ends.
//!
//! The sidebar and the call redraw often, so the effect is not drawn once:
//! a short timer puts it on whatever row and tile stand for the person now,
//! and takes it off when the sound finishes (or, for a sound not heard
//! here, after a moment).

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::{Rc, Weak};
use std::time::{Duration, Instant};

use gtk::glib;
use gtk::prelude::*;

use kc_core::Snowflake;
use kc_state::StatusEmoji;

use crate::shell::AppState;

/// How often the effect follows redraws and checks the sound.
const TICK: Duration = Duration::from_millis(150);
/// How long it shows for a sound not heard here (not in the call, or
/// deafened): about a soundboard sound's length.
const UNHEARD: Duration = Duration::from_secs(3);
/// The longest it shows, whatever happens (sounds are at most 5.2 s, plus
/// the download).
const LONGEST: Duration = Duration::from_secs(8);

struct Effect {
    emoji: Option<StatusEmoji>,
    started: Instant,
    /// The sound playing here, once it started; `heard` says one is coming.
    sound: Option<Rc<kc_media::sound::Sound>>,
    heard: bool,
    /// The widgets wearing it, with the emoji on each (held, so a
    /// redrawn-away row can have it taken off before it goes).
    shown: Vec<(gtk::Widget, Option<Emoji>)>,
}

impl Effect {
    fn over(&self) -> bool {
        let elapsed = self.started.elapsed();
        elapsed > LONGEST
            || self.sound.as_ref().is_some_and(|sound| sound.finished())
            || (!self.heard && elapsed > UNHEARD)
    }

    fn take_off(&mut self) {
        for (widget, popover) in self.shown.drain(..) {
            take_off(&widget, popover);
        }
    }
}

thread_local! {
    static ACTIVE: RefCell<HashMap<Snowflake, Effect>> = RefCell::new(HashMap::new());
    static TICKING: Cell<bool> = const { Cell::new(false) };
}

/// Where the emoji is: over a call card's middle (on the avatar), or
/// popped up above a smaller avatar.
enum Emoji {
    OnCard(gtk::Widget),
    Above(gtk::Popover),
}

fn take_off(widget: &gtk::Widget, emoji: Option<Emoji>) {
    match emoji {
        Some(Emoji::Above(popover)) => {
            popover.popdown();
            popover.unparent();
        }
        Some(Emoji::OnCard(child)) => {
            if let Some(card) = widget.downcast_ref::<gtk::Overlay>() {
                card.remove_overlay(&child);
            }
        }
        None => {}
    }
    widget.remove_css_class("kc-soundboard");
}

/// The first avatar inside `widget`, depth first.
fn avatar_in(widget: &gtk::Widget) -> Option<gtk::Widget> {
    if widget.css_name() == "avatar" {
        return Some(widget.clone());
    }
    let mut child = widget.first_child();
    while let Some(current) = child {
        if let Some(found) = avatar_in(&current) {
            return Some(found);
        }
        child = current.next_sibling();
    }
    None
}

/// The emoji, in Discord's art where it can be.
fn emoji_widget(app: &AppState, emoji: &StatusEmoji, size: i32) -> gtk::Widget {
    match emoji {
        StatusEmoji::Custom { id, animated, .. } => {
            let picture = gtk::Picture::new();
            picture.set_size_request(size, size);
            picture.set_can_shrink(true);
            app.images
                .set_picture(&picture, &kc_http::cdn::emoji(*id, *animated, size as u32 * 2));
            picture.upcast()
        }
        StatusEmoji::Unicode(text) => match crate::discord_emoji::image(text, size) {
            Some(image) => image.upcast(),
            None => {
                let label = gtk::Label::new(Some(text));
                label.add_css_class("kc-soundboard-emoji-text");
                label.upcast()
            }
        },
    }
}

impl AppState {
    /// `user` played a soundboard sound: show it on them. `heard` says the
    /// sound will play here ([`Self::soundboard_sound_started`] follows).
    pub(crate) fn show_soundboard_effect(self: &Rc<Self>, user: Snowflake, emoji: Option<StatusEmoji>, heard: bool) {
        ACTIVE.with_borrow_mut(|active| {
            if let Some(mut old) = active.remove(&user) {
                old.take_off();
            }
            active.insert(
                user,
                Effect {
                    emoji,
                    started: Instant::now(),
                    sound: None,
                    heard,
                    shown: Vec::new(),
                },
            );
        });
        self.follow_soundboard_effects();
        if !TICKING.replace(true) {
            let app = Rc::downgrade(self);
            glib::timeout_add_local(TICK, move || tick(&app));
        }
    }

    /// The sound `user` played is now playing here: the effect lasts as
    /// long as it does.
    pub(crate) fn soundboard_sound_started(&self, user: Snowflake, sound: Rc<kc_media::sound::Sound>) {
        ACTIVE.with_borrow_mut(|active| {
            if let Some(effect) = active.get_mut(&user) {
                effect.sound = Some(sound);
            }
        });
    }

    /// Puts each effect on the row and tile showing its person now, and
    /// takes finished ones off.
    fn follow_soundboard_effects(&self) {
        let rows = self.voice_rows.borrow().clone();
        let tiles = self.voice_tiles.borrow().clone();
        let me = self.with_session(|session| session.user.as_ref().map(|user| user.id)).flatten();
        let own: gtk::Widget = self.user_avatar_slot.clone().upcast();
        ACTIVE.with_borrow_mut(|active| {
            active.retain(|_, effect| {
                if effect.over() {
                    effect.take_off();
                    return false;
                }
                true
            });
            for (user, effect) in active.iter_mut() {
                // Rows and tiles redrawn away: off them before they go.
                let (kept, gone): (Vec<_>, Vec<_>) =
                    effect.shown.drain(..).partition(|(widget, _)| widget.root().is_some());
                for (widget, popover) in gone {
                    take_off(&widget, popover);
                }
                effect.shown = kept;
                let mine = (me == Some(*user)).then_some(&own);
                for widget in [rows.get(user), tiles.get(user), mine].into_iter().flatten() {
                    if widget.root().is_none() || effect.shown.iter().any(|(shown, _)| shown == widget) {
                        continue;
                    }
                    widget.add_css_class("kc-soundboard");
                    let popover = effect.emoji.as_ref().map(|emoji| {
                        // A call card: in its middle, over the avatar.
                        if let Some(card) = widget.downcast_ref::<gtk::Overlay>()
                            && (widget.has_css_class("kc-tile") || widget.has_css_class("kc-call-face"))
                        {
                            let size = if card.width() > 220 { 56 } else { 36 };
                            let child = emoji_widget(self, emoji, size);
                            child.add_css_class("kc-soundboard-on-card");
                            child.set_halign(gtk::Align::Center);
                            child.set_valign(gtk::Align::Center);
                            child.set_can_target(false);
                            card.add_overlay(&child);
                            return Emoji::OnCard(child);
                        }
                        let anchor = avatar_in(widget).unwrap_or_else(|| widget.clone());
                        let size = if anchor.width() > 60 { 40 } else { 24 };
                        let popover = gtk::Popover::new();
                        popover.add_css_class("kc-soundboard-emoji");
                        popover.set_has_arrow(false);
                        popover.set_autohide(false);
                        popover.set_can_target(false);
                        popover.set_can_focus(false);
                        popover.set_position(gtk::PositionType::Top);
                        popover.set_child(Some(&emoji_widget(self, emoji, size)));
                        popover.set_parent(&anchor);
                        if anchor.is_mapped() {
                            popover.popup();
                        }
                        Emoji::Above(popover)
                    });
                    effect.shown.push((widget.clone(), popover));
                }
            }
        });
    }
}

fn tick(app: &Weak<AppState>) -> glib::ControlFlow {
    let Some(app) = app.upgrade() else {
        TICKING.set(false);
        return glib::ControlFlow::Break;
    };
    app.follow_soundboard_effects();
    if ACTIVE.with_borrow(HashMap::is_empty) {
        TICKING.set(false);
        return glib::ControlFlow::Break;
    }
    glib::ControlFlow::Continue
}
