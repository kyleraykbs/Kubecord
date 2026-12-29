//! The card beside an icon of the server rail while the pointer is on it:
//! the name, and of a server who is in its voice channels, who streams, and
//! how many of its members are online. As Discord's: at once, to the right,
//! with an arrow. (GTK's own tooltips wait half a second and hang below the
//! pointer.) It lists far more faces than Discord's six.
//!
//! The counts are those Discord sends anyway: all members with the server,
//! those online with its member list, so only once it has been opened.

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::time::{Duration, Instant};

use gtk::glib;
use gtk::prelude::*;

use kc_core::Snowflake;
use kc_http::cdn;
use kc_state::State;

use crate::shell::AppState;

/// Most faces of each kind, and how many are side by side.
const MOST: usize = 72;
const FACES_PER_LINE: usize = 12;
const FACE: i32 = 24;

thread_local! {
    /// The card showing now: one at most.
    static SHOWN: RefCell<Option<gtk::Popover>> = const { RefCell::new(None) };
    /// When the rail last scrolled.
    static SCROLLED: Cell<Option<Instant>> = const { Cell::new(None) };
}

/// The rail stands still again this long after it last scrolled.
const RESTS: Duration = Duration::from_millis(120);

/// How long until the rail stands still, if it scrolls.
fn scrolls_for() -> Option<Duration> {
    SCROLLED.get().and_then(|at| RESTS.checked_sub(at.elapsed())).filter(|left| !left.is_zero())
}

/// No cards while `scroll` moves: every icon passing under the pointer
/// opened one, a window of its own each.
pub(crate) fn rest_while_scrolling(scroll: &gtk::ScrolledWindow) {
    scroll.vadjustment().connect_value_changed(|_| {
        SCROLLED.set(Some(Instant::now()));
        hide();
    });
}

/// Takes the card away.
fn hide() {
    if let Some(card) = SHOWN.take() {
        card.popdown();
        card.unparent();
    }
}

fn show(beside: &gtk::Widget, inside: &gtk::Widget) {
    hide();
    let card = gtk::Popover::new();
    card.add_css_class("kc-rail-card");
    // Only to be looked at: it takes neither pointer nor keyboard.
    card.set_autohide(false);
    card.set_can_target(false);
    card.set_can_focus(false);
    card.set_position(gtk::PositionType::Right);
    card.set_child(Some(inside));
    card.set_parent(beside);
    card.popup();
    SHOWN.set(Some(card));
}

/// Shows what `make` makes beside `button` while the pointer is on it, until
/// it is pressed. `name` is what a screen reader says.
pub(crate) fn attach(button: &gtk::Button, name: &str, make: impl Fn() -> gtk::Widget + 'static) {
    button.update_property(&[gtk::accessible::Property::Label(name)]);
    let motion = gtk::EventControllerMotion::new();
    let make = Rc::new(make);
    motion.connect_enter(move |motion, _, _| {
        let Some(button) = motion.widget() else { return };
        let Some(left) = scrolls_for() else { return show(&button, &make()) };
        // Once it stands still, if the pointer is on this one then.
        let (motion, make) = (motion.downgrade(), make.clone());
        glib::timeout_add_local(left, move || {
            let Some(motion) = motion.upgrade().filter(|motion| motion.contains_pointer()) else {
                return glib::ControlFlow::Break;
            };
            if scrolls_for().is_some() {
                return glib::ControlFlow::Continue;
            }
            if let Some(button) = motion.widget() {
                show(&button, &make());
            }
            glib::ControlFlow::Break
        });
    });
    motion.connect_leave(|_| hide());
    button.add_controller(motion);
    let press = gtk::GestureClick::new();
    press.set_button(0);
    press.set_propagation_phase(gtk::PropagationPhase::Capture);
    press.connect_pressed(|_, _, _, _| hide());
    button.add_controller(press);
    // The rail is made anew under a resting pointer: the card goes with it.
    button.connect_unmap(|button| {
        let ours = SHOWN.with_borrow(|card| card.as_ref().is_some_and(|card| card.parent().as_ref() == Some(button.upcast_ref())));
        if ours {
            hide();
        }
    });
}

/// The same with a name alone.
pub(crate) fn attach_name(button: &gtk::Button, name: &str) {
    let text = name.to_owned();
    attach(button, name, move || title(&text).upcast());
}

fn title(name: &str) -> gtk::Label {
    let title = gtk::Label::new(Some(name));
    title.add_css_class("kc-rail-card-name");
    title.set_xalign(0.0);
    title.set_wrap(true);
    title.set_wrap_mode(gtk::pango::WrapMode::WordChar);
    title.set_max_width_chars(28);
    title
}

/// What the card of a server says.
#[derive(Debug, Default, PartialEq)]
struct Told {
    /// Name and picture of those in voice channels, and of those streaming.
    voice: Vec<(String, String)>,
    streams: Vec<(String, String)>,
    online: Option<u64>,
    members: Option<u64>,
    muted: bool,
}

impl Told {
    fn of(state: &State, guild_id: Snowflake) -> Self {
        let guild = state.guilds.get(&guild_id);
        let afk = guild.and_then(|guild| guild.afk_channel_id);
        let (mut voice, mut streams) = (Vec::new(), Vec::new());
        for one in state.voice_states.values().filter(|voice| voice.guild_id == Some(guild_id) && !state.is_blocked(voice.user_id)) {
            let seen = one
                .channel_id
                .is_some_and(|channel| Some(channel) != afk && state.can(channel, kc_state::permissions::VIEW_CHANNEL));
            let Some(user) = state.users.get(&one.user_id).filter(|_| seen) else { continue };
            let picture = state
                .member(guild_id, user.id)
                .and_then(|member| member.avatar.clone())
                .map(|hash| cdn::member_avatar(guild_id, user.id, &hash, 64))
                .unwrap_or_else(|| cdn::user_avatar(user.id, user.avatar.as_deref(), 64));
            // Whoever streams is told of there only.
            let list = if one.self_stream { &mut streams } else { &mut voice };
            list.push((state.display_name(Some(guild_id), user), picture));
        }
        for list in [&mut voice, &mut streams] {
            list.sort_by_key(|(name, _)| name.to_lowercase());
        }
        // Every audience's list says the same of the whole server.
        let lists = state.member_lists.get(&guild_id);
        let most = |count: fn(&kc_state::MemberList) -> u32| {
            lists.and_then(|lists| lists.values().map(count).max()).filter(|count| *count > 0).map(u64::from)
        };
        Self {
            voice,
            streams,
            online: most(|list| list.online_count),
            members: most(|list| list.member_count).or_else(|| guild.and_then(|guild| guild.member_count)),
            muted: state.guild_muted(guild_id),
        }
    }
}

/// A number with its thousands apart.
fn spaced(number: u64) -> String {
    let digits = number.to_string();
    let mut text = String::new();
    for (at, digit) in digits.chars().enumerate() {
        if at > 0 && (digits.len() - at) % 3 == 0 {
            text.push(',');
        }
        text.push(digit);
    }
    text
}

impl AppState {
    /// The card of a server.
    pub(crate) fn guild_card(&self, guild_id: Snowflake, name: &str) -> gtk::Widget {
        let told = self
            .with_session(|session| session.store.read(|state| Told::of(state, guild_id)))
            .unwrap_or_default();
        let panel = gtk::Box::new(gtk::Orientation::Vertical, 8);
        panel.append(&title(name));
        for (icon, people) in [("audio-volume-high-symbolic", &told.voice), ("video-display-symbolic", &told.streams)] {
            if !people.is_empty() {
                panel.append(&self.people_row(icon, people));
            }
        }
        if told.online.is_some() || told.members.is_some() {
            let row = gtk::Box::new(gtk::Orientation::Horizontal, 6);
            row.add_css_class("kc-rail-card-counts");
            for (count, class) in [(told.online, "kc-online"), (told.members, "kc-all")] {
                let Some(count) = count else { continue };
                let dot = gtk::Box::new(gtk::Orientation::Horizontal, 0);
                dot.add_css_class("kc-count-dot");
                dot.add_css_class(class);
                dot.set_valign(gtk::Align::Center);
                let number = gtk::Label::new(Some(&spaced(count)));
                number.add_css_class(class);
                if class == "kc-online" {
                    number.set_margin_end(8);
                }
                row.append(&dot);
                row.append(&number);
            }
            panel.append(&row);
        }
        if told.muted {
            let muted = gtk::Label::new(Some("Muted"));
            muted.add_css_class("kc-rail-card-muted");
            muted.set_xalign(0.0);
            panel.append(&muted);
        }
        panel.upcast()
    }

    /// An icon, then faces lying over each other, in lines.
    fn people_row(&self, icon: &str, people: &[(String, String)]) -> gtk::Box {
        let row = gtk::Box::new(gtk::Orientation::Horizontal, 8);
        let image = gtk::Image::from_icon_name(icon);
        image.set_pixel_size(20);
        image.add_css_class("kc-rail-card-icon");
        image.set_valign(gtk::Align::Start);
        image.set_margin_top((FACE - 20) / 2);
        row.append(&image);
        let mut faces: Vec<gtk::Widget> = people
            .iter()
            .take(MOST)
            .map(|(name, picture)| {
                let around = gtk::Box::new(gtk::Orientation::Horizontal, 0);
                around.append(&self.images.avatar(FACE, name, Some(picture)));
                around.set_valign(gtk::Align::Center);
                around.add_css_class("kc-rail-card-face");
                around.upcast()
            })
            .collect();
        if people.len() > MOST {
            let more = gtk::Label::new(Some(&format!("+{}", people.len() - MOST)));
            more.add_css_class("kc-rail-card-more");
            faces.push(more.upcast());
        }
        row.append(&lines(&faces));
        row
    }
}

/// Faces in lines of [`FACES_PER_LINE`].
fn lines(faces: &[gtk::Widget]) -> gtk::Box {
    let column = gtk::Box::new(gtk::Orientation::Vertical, 4);
    for some in faces.chunks(FACES_PER_LINE) {
        let line = gtk::Box::new(gtk::Orientation::Horizontal, 0);
        line.add_css_class("kc-rail-card-line");
        some.iter().for_each(|face| line.append(face));
        column.append(&line);
    }
    column
}

/// Demo `rail-card`: a server with 90 in voice, 3 of them streaming, and its
/// card. `rail-card-few`: two in voice, as in most.
impl AppState {
    pub(crate) fn demo_rail_card(self: &Rc<Self>, store: &kc_state::Store, guild: u64, channel: u64, few: bool) {
        for at in 0..if few { 2 } else { 90 } {
            let id = (7000 + at).to_string();
            store.apply(
                "VOICE_STATE_UPDATE",
                &serde_json::json!({"guild_id": guild.to_string(), "channel_id": channel.to_string(), "user_id": id,
                    "session_id": id, "self_stream": !few && at < 3,
                    "member": {"user": {"id": id, "username": format!("{}{at}", ["ada", "grace", "linus", "zoe"][at % 4])}, "roles": []}}),
            );
        }
        store.apply(
            "GUILD_MEMBER_LIST_UPDATE",
            &serde_json::json!({"guild_id": guild.to_string(), "id": "everyone", "member_count": if few { 38 } else { 12_345 },
                "online_count": if few { 16 } else { 1_024 }, "groups": [], "ops": []}),
        );
        self.render_guilds();
        let app = self.clone();
        gtk::glib::timeout_add_local_once(std::time::Duration::from_millis(1500), move || {
            let mut inside = vec![app.guild_box.clone().upcast::<gtk::Widget>()];
            while let Some(widget) = inside.pop() {
                if widget.widget_name() == format!("rail-{guild}") {
                    let began = std::time::Instant::now();
                    show(&widget, &app.guild_card(Snowflake::new(guild), "Demo Server"));
                    println!("rail-card: made in {:?}", began.elapsed());
                    // The card is a surface of its own: its own picture.
                    if let Ok(path) = std::env::var("KUBECORD_SCREENSHOT") {
                        gtk::glib::timeout_add_local_once(std::time::Duration::from_millis(1200), move || {
                            let Some(card) = SHOWN.with_borrow(Clone::clone) else { return println!("FAULT: the card is gone") };
                            let path = std::path::PathBuf::from(path).with_extension("card.png");
                            if let Err(error) = crate::app::save_window_png(&card, &path) {
                                println!("FAULT: {error}");
                            }
                        });
                    }
                    return;
                }
                let mut child = widget.first_child();
                while let Some(one) = child {
                    child = one.next_sibling();
                    inside.push(one);
                }
            }
            println!("FAULT: the server is not in the rail");
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn numbers_have_their_thousands_apart() {
        assert_eq!([0, 38, 999, 1000, 12345, 1_234_567].map(spaced), ["0", "38", "999", "1,000", "12,345", "1,234,567"]);
    }

    /// The bug: three faces left the room of eight.
    #[gtk::test]
    fn the_faces_take_only_their_own_width() {
        // Without a display (a sandboxed build) GTK does not start: skip.
        if !gtk::is_initialized() {
            return;
        }
        let width = |count: usize| {
            let faces: Vec<gtk::Widget> = (0..count)
                .map(|_| {
                    let face = gtk::Box::new(gtk::Orientation::Horizontal, 0);
                    face.set_size_request(FACE, FACE);
                    face.upcast()
                })
                .collect();
            lines(&faces).measure(gtk::Orientation::Horizontal, -1).1
        };
        assert_eq!(width(3), 3 * width(1));
        assert_eq!(width(FACES_PER_LINE), width(FACES_PER_LINE * 3), "more than a line widened it");
    }
}
