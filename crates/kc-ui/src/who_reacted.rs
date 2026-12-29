//! Who Reacted (Settings → Features): pointing at a reaction lists who
//! reacted with it (faces and names, "and N more"); with Faces Beside
//! Reactions, the first few faces also sit inside each reaction.
//!
//! The people come from Discord as the web client asks for them when a
//! reaction is pointed at: the first 3, `GET /channels/{c}/messages/{m}/
//! reactions/{emoji}?limit=3&type={0 normal | 1 super}`. They are kept for
//! the session and asked for again only once that reaction's count has
//! changed. The faces beside reactions are asked for without pointing,
//! so through a small queue: one request at a time, at most
//! [`PER_SECOND`] a second, only for reactions on screen.

use std::cell::{Cell, RefCell};
use std::collections::{HashMap, VecDeque};
use std::rc::Rc;
use std::time::Duration;

use gtk::glib;
use gtk::prelude::*;

use kc_core::Snowflake;
use kc_http::cdn;
use kc_state::{Message, Reaction, User};

use crate::session::AccountId;
use crate::shell::AppState;
use crate::widgets::{label, paragraph};

/// How many people are asked for (the web client's tooltip asks for 3).
const LIMIT: u8 = 3;
/// The queue's pace for faces beside reactions.
const PER_SECOND: u64 = 3;

/// One reaction of one message, as seen by one account.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
struct Key {
    account: AccountId,
    message_id: Snowflake,
    /// The REST form: the character, or `name:id`.
    emoji: String,
    burst: bool,
}

/// The first reactors, and the count they were asked for at.
struct Reactors {
    count: u32,
    users: Vec<User>,
}

/// A chip that wants to know when its reactors arrive.
struct Waiter {
    chip: glib::WeakRef<gtk::ToggleButton>,
    faces: Option<glib::WeakRef<gtk::Box>>,
}

/// A reaction waiting in the faces queue.
struct Queued {
    key: Key,
    channel_id: Snowflake,
    count: u32,
    chip: glib::WeakRef<gtk::ToggleButton>,
    faces: glib::WeakRef<gtk::Box>,
}

thread_local! {
    static KNOWN: RefCell<HashMap<Key, Reactors>> = RefCell::default();
    /// Asked for, not answered yet.
    static ASKED: RefCell<HashMap<Key, Vec<Waiter>>> = RefCell::default();
    static QUEUE: RefCell<VecDeque<Queued>> = RefCell::default();
    static TICKING: Cell<bool> = const { Cell::new(false) };
    /// Whether scrolling the chat restarts the queue (hooked once).
    static HOOKED: Cell<bool> = const { Cell::new(false) };
}

/// Whether `chip` is in view: shown, and inside its scrolled window's
/// visible part.
fn on_screen(chip: &gtk::ToggleButton) -> bool {
    if !chip.is_mapped() {
        return false;
    }
    let Some(scroll) = chip.ancestor(gtk::ScrolledWindow::static_type()) else {
        return true;
    };
    chip.compute_bounds(&scroll).is_some_and(|bounds| {
        bounds.y() + bounds.height() > 0.0 && bounds.y() < scroll.height() as f32
    })
}

/// The cached reactors of `key`, with whether they are still current for
/// `count`.
fn known(key: &Key, count: u32) -> Option<(Vec<User>, bool)> {
    KNOWN.with_borrow(|known| known.get(key).map(|reactors| (reactors.users.clone(), reactors.count == count)))
}

impl AppState {
    /// Adds Who Reacted to a reaction chip of `message` (its tooltip, and
    /// with the inline option the faces inside `content`), as switched on.
    pub(crate) fn attach_who_reacted(
        self: &Rc<Self>,
        chip: &gtk::ToggleButton,
        content: &gtk::Box,
        message: &Message,
        reaction: &Reaction,
        emoji: &str,
    ) {
        let (hover, inline) = {
            let prefs = self.capture.borrow();
            (prefs.who_reacted, prefs.who_reacted && prefs.who_reacted_inline)
        };
        if !hover || message.send_state != kc_state::SendState::Sent || message.deleted {
            return;
        }
        let Some((account, _, _)) = self.active() else {
            return;
        };
        let key = Key {
            account,
            message_id: message.id,
            emoji: emoji.to_owned(),
            burst: reaction.burst_only(),
        };
        let channel_id = message.channel_id;
        let name = reaction.emoji.name.clone().unwrap_or_default();
        let emoji_id = reaction.emoji.id;
        quiet_children(content.upcast_ref());

        let faces = inline.then(|| {
            let faces = gtk::Box::new(gtk::Orientation::Horizontal, 0);
            faces.add_css_class("kc-reaction-faces");
            faces.set_valign(gtk::Align::Center);
            content.append(&faces);
            faces
        });
        self.refresh_faces(chip, faces.as_ref(), message, reaction, emoji);

        chip.set_has_tooltip(true);
        let app = Rc::downgrade(self);
        let faces = faces.map(|faces| faces.downgrade());
        chip.connect_query_tooltip(move |chip, _, _, _, tooltip| {
            let Some(app) = app.upgrade() else {
                return false;
            };
            // The number as it is now: the chip stays when it changes.
            let Some(count) = shown_count(chip) else {
                return false;
            };
            let found = known(&key, count);
            if !found.as_ref().is_some_and(|(_, current)| *current) {
                app.ask_reactors(&key, channel_id, count, chip, faces.as_ref().and_then(glib::WeakRef::upgrade).as_ref());
            }
            tooltip.set_custom(Some(&app.reactors_panel(emoji_id, &name, channel_id, count, found.map(|(users, _)| users))));
            true
        });
    }

    /// The faces inside a reaction, for its number now; with none known
    /// for it, they are asked for (and those from before stay till then).
    pub(crate) fn refresh_faces(
        self: &Rc<Self>,
        chip: &gtk::ToggleButton,
        faces: Option<&gtk::Box>,
        message: &Message,
        reaction: &Reaction,
        emoji: &str,
    ) {
        let (Some(faces), Some((account, _, _))) = (faces, self.active()) else {
            return;
        };
        let key =
            Key { account, message_id: message.id, emoji: emoji.to_owned(), burst: reaction.burst_only() };
        let found = known(&key, reaction.count);
        let current = found.as_ref().is_some_and(|(_, current)| *current);
        if let Some((users, _)) = found {
            self.fill_faces(faces, &users);
        }
        if !current {
            self.queue_reactors(key, message.channel_id, reaction.count, chip, faces);
        }
    }

    /// The tooltip: the emoji's name, then each reactor, "and N more".
    fn reactors_panel(
        &self,
        emoji_id: Option<Snowflake>,
        name: &str,
        channel_id: Snowflake,
        count: u32,
        users: Option<Vec<User>>,
    ) -> gtk::Widget {
        let panel = gtk::Box::new(gtk::Orientation::Vertical, 6);
        panel.add_css_class("kc-reactors");
        // The emoji at full size, and its name beside it when that fits
        // the panel's width, else under it.
        let big: gtk::Widget = match emoji_id {
            Some(id) => {
                let image = gtk::Image::new();
                image.set_pixel_size(EMOJI_SIZE);
                self.images.set_image(&image, &cdn::emoji(id, false, 96));
                image.upcast()
            }
            None => match crate::discord_emoji::image(name, EMOJI_SIZE) {
                Some(image) => image.upcast(),
                None => label(name, &["title-1"]).upcast(),
            },
        };
        big.set_has_tooltip(false);
        let title = emoji_title(emoji_id.is_some(), name);
        let head_slot = gtk::Box::new(gtk::Orientation::Vertical, 0);
        panel.append(&head_slot);
        let place_head = |widest: usize| {
            let beside = title.as_deref().is_none_or(|title| title_beside(title, widest));
            let head = gtk::Box::new(
                if beside { gtk::Orientation::Horizontal } else { gtk::Orientation::Vertical },
                if beside { 10 } else { 2 },
            );
            head.set_halign(if beside { gtk::Align::Start } else { gtk::Align::Center });
            big.set_halign(gtk::Align::Center);
            head.append(&big);
            if let Some(title) = &title {
                let text = paragraph(title, &["heading"]);
                text.set_valign(gtk::Align::Center);
                text.set_halign(if beside { gtk::Align::Start } else { gtk::Align::Center });
                text.set_max_width_chars(28);
                head.append(&text);
            }
            head_slot.append(&head);
        };
        let Some(users) = users else {
            place_head(0);
            panel.append(&crate::widgets::list_loader());
            return panel.upcast();
        };
        let named: Vec<(String, String, Snowflake, Option<String>)> = self
            .with_session(|session| {
                session.store.read(|state| {
                    let guild = state.channels.get(&channel_id).and_then(|channel| channel.guild_id);
                    users
                        .iter()
                        .filter(|user| !state.is_blocked(user.id))
                        .map(|user| {
                            (state.display_name(guild, user), user.username.clone(), user.id, user.avatar.clone())
                        })
                        .collect()
                })
            })
            .unwrap_or_default();
        // The widest row of people, in characters (with room for the face).
        let widest = named
            .iter()
            .map(|(name, username, _, _)| {
                name.chars().count() + if name != username { username.chars().count() + 1 } else { 0 } + 3
            })
            .max()
            .unwrap_or(0);
        place_head(widest);
        for (name, username, id, avatar) in &named {
            let row = gtk::Box::new(gtk::Orientation::Horizontal, 8);
            row.append(&self.images.avatar(20, name, Some(&cdn::user_avatar(*id, avatar.as_deref(), 40))));
            row.append(&label(name, &[]));
            if name != username {
                row.append(&label(username, &["dim-label"]));
            }
            panel.append(&row);
        }
        let more = (count as usize).saturating_sub(named.len());
        if named.is_empty() {
            panel.append(&label("Nobody you can see", &["dim-label"]));
        } else if more > 0 {
            panel.append(&label(&format!("and {more} more"), &["dim-label"]));
        }
        panel.upcast()
    }

    /// Up to three overlapping faces.
    fn fill_faces(&self, faces: &gtk::Box, users: &[User]) {
        crate::widgets::clear_box(faces);
        for user in users.iter().take(LIMIT as usize) {
            let face = self.images.avatar(
                16,
                user.display_name(),
                Some(&cdn::user_avatar(user.id, user.avatar.as_deref(), 32)),
            );
            face.add_css_class("kc-reaction-face");
            faces.append(&face);
        }
        faces.set_visible(!users.is_empty());
    }

    /// Asks for `key`'s reactors now (pointing at it), unless already
    /// asked; `chip` (and its `faces`) are told when they arrive.
    fn ask_reactors(
        self: &Rc<Self>,
        key: &Key,
        channel_id: Snowflake,
        count: u32,
        chip: &gtk::ToggleButton,
        faces: Option<&gtk::Box>,
    ) {
        let waiter = Waiter { chip: chip.downgrade(), faces: faces.map(|faces| faces.downgrade()) };
        let first = ASKED.with_borrow_mut(|asked| match asked.get_mut(key) {
            Some(waiting) => {
                // The tooltip asks on every pointer move: once per chip.
                if !waiting.iter().any(|known| known.chip.upgrade() == waiter.chip.upgrade()) {
                    waiting.push(waiter);
                }
                false
            }
            None => {
                asked.insert(key.clone(), vec![waiter]);
                true
            }
        });
        if !first {
            return;
        }
        let Some((account, http, store)) = self.active() else {
            ASKED.with_borrow_mut(|asked| asked.remove(key));
            return;
        };
        if account != key.account {
            ASKED.with_borrow_mut(|asked| asked.remove(key));
            return;
        }
        let key = key.clone();
        let (message_id, emoji, burst) = (key.message_id, key.emoji.clone(), key.burst);
        crate::video_setup::spawn_local(
            self,
            async move { http.reactors(channel_id, message_id, &emoji, LIMIT, burst).await },
            move |app, result| {
                // A failure (no access, deleted) is kept too, until the
                // count changes, so it is not asked for again and again.
                let users: Vec<User> = result
                    .unwrap_or_default()
                    .into_iter()
                    .filter(|user| !store.read(|state| state.is_blocked(user.id)))
                    .collect();
                KNOWN.with_borrow_mut(|known| known.insert(key.clone(), Reactors { count, users: users.clone() }));
                let waiting = ASKED.with_borrow_mut(|asked| asked.remove(&key)).unwrap_or_default();
                for waiter in waiting {
                    if let Some(faces) = waiter.faces.as_ref().and_then(glib::WeakRef::upgrade) {
                        app.fill_faces(&faces, &users);
                    }
                    if let Some(chip) = waiter.chip.upgrade() {
                        chip.trigger_tooltip_query();
                    }
                }
            },
        );
    }

    /// Puts a reaction in the faces queue (once) and starts the queue.
    fn queue_reactors(
        self: &Rc<Self>,
        key: Key,
        channel_id: Snowflake,
        count: u32,
        chip: &gtk::ToggleButton,
        faces: &gtk::Box,
    ) {
        // Already asked: wait for that answer.
        let asked = ASKED.with_borrow_mut(|asked| {
            asked.get_mut(&key).map(|waiting| {
                waiting.push(Waiter { chip: chip.downgrade(), faces: Some(faces.downgrade()) });
            })
        });
        if asked.is_some() {
            return;
        }
        QUEUE.with_borrow_mut(|queue| {
            // A redrawn chip replaces the one queued before it.
            queue.retain(|queued| queued.key != key && queued.chip.upgrade().is_some());
            queue.push_back(Queued { key, channel_id, count, chip: chip.downgrade(), faces: faces.downgrade() });
        });
        if !HOOKED.replace(true) {
            let app = Rc::downgrade(self);
            self.messages_scroll.vadjustment().connect_value_changed(move |_| {
                if let Some(app) = app.upgrade() {
                    app.run_reactors_queue();
                }
            });
        }
        self.run_reactors_queue();
    }

    /// Starts the queue's ticks if they are not running. Each tick asks for
    /// the first queued reaction on screen; the ticks stop when none is.
    fn run_reactors_queue(self: &Rc<Self>) {
        if TICKING.replace(true) {
            return;
        }
        let app = Rc::downgrade(self);
        glib::timeout_add_local(Duration::from_millis(1000 / PER_SECOND), move || {
            let Some(app) = app.upgrade() else {
                TICKING.set(false);
                return glib::ControlFlow::Break;
            };
            let next = QUEUE.with_borrow_mut(|queue| {
                queue.retain(|queued| queued.chip.upgrade().is_some());
                let at = queue
                    .iter()
                    .position(|queued| queued.chip.upgrade().is_some_and(|chip| on_screen(&chip)))?;
                queue.remove(at)
            });
            let Some(next) = next else {
                TICKING.set(false);
                return glib::ControlFlow::Break;
            };
            if let Some(chip) = next.chip.upgrade() {
                let faces = next.faces.upgrade();
                if known(&next.key, next.count).is_none_or(|(_, current)| !current) {
                    app.ask_reactors(&next.key, next.channel_id, next.count, &chip, faces.as_ref());
                }
            }
            glib::ControlFlow::Continue
        });
    }

    /// The demo's look at a reaction's tooltip: the same panel in a
    /// popover on `chip` (a tooltip cannot be brought up from a script).
    pub(crate) fn demo_reactors_popover(
        &self,
        chip: &gtk::Widget,
        name: &str,
        channel_id: Snowflake,
        count: u32,
        users: Vec<User>,
    ) -> gtk::Popover {
        let popover = gtk::Popover::new();
        popover.set_child(Some(&self.reactors_panel(None, name, channel_id, count, Some(users))));
        popover.set_parent(chip);
        popover.set_autohide(false);
        popover.popup();
        popover
    }
}

/// Makes `users` the known reactors of a message's reaction (for the demo,
/// which cannot ask Discord).
pub(crate) fn demo_seed(account: AccountId, message_id: Snowflake, emoji: &str, count: u32, users: Vec<User>) {
    let key = Key { account, message_id, emoji: emoji.to_owned(), burst: false };
    KNOWN.with_borrow_mut(|known| known.insert(key, Reactors { count, users }));
}

/// The number a reaction shows.
fn shown_count(chip: &gtk::ToggleButton) -> Option<u32> {
    let mut child = chip.child()?.first_child();
    while let Some(widget) = child {
        if widget.has_css_class("kc-reaction-count") {
            return widget.downcast::<gtk::Label>().ok()?.text().parse().ok();
        }
        child = widget.next_sibling();
    }
    None
}

/// Takes the tooltips off everything in a reaction chip, so the whole chip
/// shows who reacted: the emoji inside it had a tooltip of its own (its
/// name), and GTK shows the innermost widget's, so pointing at the emoji
/// showed only its name.
fn quiet_children(content: &gtk::Widget) {
    let mut child = content.first_child();
    while let Some(widget) = child {
        widget.set_has_tooltip(false);
        quiet_children(&widget);
        child = widget.next_sibling();
    }
}

/// How big the emoji is at the top of who reacted: its full size.
const EMOJI_SIZE: i32 = 48;

/// Whether an emoji's name goes beside it (rather than under it): when the
/// emoji and the name together are no wider than the panel will be anyway,
/// its widest row of people being `widest` characters (a short panel is at
/// least about 20).
pub(crate) fn title_beside(title: &str, widest: usize) -> bool {
    // The emoji is about four characters wide with its gap.
    title.chars().count() + 4 <= widest.max(20)
}

/// The name shown under a reaction's emoji, without colons: a server
/// emoji's own name; a standard emoji's shortcode ("sparkles" for ✨), or
/// its Unicode name. None when there is none to show.
pub(crate) fn emoji_title(custom: bool, name: &str) -> Option<String> {
    if custom {
        return (!name.is_empty()).then(|| name.to_owned());
    }
    let emoji = emojis::get(name)?;
    // A worded shortcode ("thumbsup") over a symbol one ("+1").
    let worded = emoji
        .shortcodes()
        .find(|code| code.chars().all(|c| c.is_ascii_alphanumeric() || c == '_'));
    Some(worded.or(emoji.shortcode()).map_or_else(|| emoji.name().to_owned(), str::to_owned))
}

#[cfg(test)]
mod title_tests {
    use super::*;

    /// The report: the panel read ":✨:".
    #[test]
    fn a_standard_emoji_is_named_by_its_shortcode() {
        assert_eq!(emoji_title(false, "✨").as_deref(), Some("sparkles"));
        assert_eq!(emoji_title(false, "👍").as_deref(), Some("thumbsup"));
    }

    /// The report: pointing at the emoji showed only its name; only the
    /// count showed who reacted.
    #[gtk::test]
    fn nothing_in_a_chip_has_a_tooltip_of_its_own() {
        // Without a display (a sandboxed build) GTK does not start: skip.
        if !gtk::is_initialized() {
            return;
        }
        let content = gtk::Box::new(gtk::Orientation::Horizontal, 5);
        let emoji = gtk::Image::new();
        emoji.set_tooltip_text(Some("✨"));
        let count = gtk::Label::new(Some("2"));
        let faces = gtk::Box::new(gtk::Orientation::Horizontal, 0);
        let face = gtk::Image::new();
        face.set_tooltip_text(Some("Ada"));
        faces.append(&face);
        content.append(&emoji);
        content.append(&count);
        content.append(&faces);
        quiet_children(content.upcast_ref());
        for widget in [emoji.upcast_ref::<gtk::Widget>(), count.upcast_ref(), face.upcast_ref()] {
            assert!(!widget.has_tooltip(), "{widget:?} keeps its own tooltip");
        }
    }

    #[test]
    fn a_short_name_sits_beside_its_emoji_and_a_long_one_under_it() {
        // "sparkles" beside the emoji in any panel.
        assert!(title_beside("sparkles", 0));
        assert!(title_beside("sparkles", 30));
        // A long name under it in a narrow panel ...
        let long = "regional_indicator_something_long";
        assert!(!title_beside(long, 18));
        // ... but beside it when the people listed make the panel wide.
        assert!(title_beside(long, 40));
    }

    #[test]
    fn a_server_emoji_by_its_name_and_never_with_colons() {
        assert_eq!(emoji_title(true, "blobwave").as_deref(), Some("blobwave"));
        assert_eq!(emoji_title(true, ""), None);
        for title in [emoji_title(false, "✨"), emoji_title(true, "blobwave")].into_iter().flatten() {
            assert!(!title.contains(':'), "{title}");
        }
    }
}
