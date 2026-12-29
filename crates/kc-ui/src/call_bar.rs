//! The bar of call controls over the call, as Discord shows it: it appears
//! while the pointer is over the call you are in, and hides when the
//! pointer leaves or rests.
//!
//! Its toggles are the voice panel's, bound both ways: either one changes
//! the call, and both always show the same.

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::time::Duration;

use gtk::glib;
use libadwaita as adw;
use gtk::prelude::*;
use kc_core::Snowflake;

use crate::shell::AppState;
use crate::widgets::{first_icon, icon_available};

/// How long the bar stays after the pointer stops moving.
const IDLE_HIDE: Duration = Duration::from_secs(3);

const MIC_ON: &str = "audio-input-microphone-symbolic";
const CAMERA_ON: &str = "camera-web-symbolic";

pub(crate) struct CallBar {
    /// What the call area shows: the call, with the bar over it.
    pub overlay: gtk::Overlay,
    revealer: gtk::Revealer,
    mute: gtk::ToggleButton,
    mute_menu: gtk::MenuButton,
    camera: gtk::ToggleButton,
    camera_menu: gtk::MenuButton,
    screen: gtk::ToggleButton,
    screen_menu: gtk::MenuButton,
    activities: gtk::Button,
    soundboard: gtk::Button,
    more: gtk::MenuButton,
    hang_up: gtk::Button,
    /// Bottom left: the call over the chat, or the chat back, with how many
    /// messages came in behind the call.
    left: gtk::Revealer,
    pub expand: gtk::Button,
    behind: gtk::Label,
    /// Bottom right: a window of its own, and the whole screen.
    right: gtk::Revealer,
    pub pop_out: gtk::Button,
    pub full_screen: gtk::Button,
    /// Whether the pointer is over the call.
    near: Cell<bool>,
    /// The enlarged tile's members button, which makes way for the controls,
    /// and whether it does now: one made anew takes its place at once.
    members_button: glib::WeakRef<gtk::Widget>,
    lifted: Cell<bool>,
    /// The tiles on show: whose, and whether it is their stream.
    tiles: RefCell<Vec<(glib::WeakRef<gtk::Widget>, Snowflake, bool)>>,
    /// Whether the call on show is the one you are in.
    enabled: Cell<bool>,
    /// The pending hide after the pointer rests.
    idle: RefCell<Option<glib::SourceId>>,
    /// The pointer is over the bar itself (it stays while it is).
    over_bar: Cell<bool>,
}

fn bar_toggle(icon: &str, tooltip: &str) -> gtk::ToggleButton {
    let button = gtk::ToggleButton::new();
    button.set_icon_name(icon);
    button.set_tooltip_text(Some(tooltip));
    button
}

fn bar_button(icon: &str, tooltip: &str) -> gtk::Button {
    let button = gtk::Button::from_icon_name(icon);
    button.set_tooltip_text(Some(tooltip));
    button
}

fn arrow(tooltip: &str) -> gtk::MenuButton {
    let menu = gtk::MenuButton::new();
    menu.set_icon_name("pan-down-symbolic");
    menu.set_tooltip_text(Some(tooltip));
    menu.add_css_class("kc-call-arrow");
    menu.set_direction(gtk::ArrowType::Up);
    menu
}

/// A button and its ▾, joined.
fn split(main: &impl IsA<gtk::Widget>, menu: &gtk::MenuButton) -> gtk::Box {
    let group = gtk::Box::new(gtk::Orientation::Horizontal, 0);
    group.add_css_class("linked");
    group.add_css_class("kc-call-group");
    group.append(main);
    group.append(menu);
    group
}

/// From the corners' buttons to the lower edge of the call.
const CORNER_MARGIN: i32 = 22;

/// Buttons in a lower corner of the call.
fn corner(children: &[&gtk::Widget], side: gtk::Align) -> gtk::Revealer {
    let row = gtk::Box::new(gtk::Orientation::Horizontal, 6);
    row.add_css_class("kc-call-corner");
    for child in children {
        row.append(*child);
    }
    let revealer = gtk::Revealer::new();
    revealer.set_transition_type(gtk::RevealerTransitionType::Crossfade);
    revealer.set_transition_duration(150);
    revealer.set_child(Some(&row));
    revealer.set_halign(side);
    revealer.set_valign(gtk::Align::End);
    revealer.set_margin_bottom(CORNER_MARGIN);
    revealer.set_margin_start(16);
    revealer.set_margin_end(16);
    revealer.set_can_target(false);
    revealer
}

fn overlap(a: &gtk::graphene::Rect, b: &gtk::graphene::Rect) -> bool {
    a.x() < b.x() + b.width() && b.x() < a.x() + a.width() && a.y() < b.y() + b.height() && b.y() < a.y() + a.height()
}

impl CallBar {
    /// The bar over `call` (the call's scrolled tiles).
    pub(crate) fn new(call: &gtk::ScrolledWindow) -> Rc<Self> {
        let mute = bar_toggle(MIC_ON, "Mute");
        let mute_menu = arrow("Input and Output");
        let camera = bar_toggle(first_icon(&["camera-disabled-symbolic", CAMERA_ON]), "Turn On Camera");
        let camera_menu = arrow("Video Options");
        let screen = bar_toggle("video-display-symbolic", "Share Your Screen");
        let screen_menu = arrow("Screen Share Options");
        let activities = bar_button(
            first_icon(&["applications-games-symbolic", "input-gaming-symbolic", "starred-symbolic"]),
            "Activities",
        );
        let soundboard = bar_button(
            first_icon(&["soundboard-symbolic", "audio-x-generic-symbolic", "audio-volume-high-symbolic"]),
            "Soundboard",
        );
        let more = gtk::MenuButton::new();
        more.set_icon_name("view-more-symbolic");
        more.set_tooltip_text(Some("More"));
        more.set_direction(gtk::ArrowType::Up);
        let hang_up = bar_button("call-stop-symbolic", "Disconnect");
        hang_up.add_css_class("kc-call-hang-up");

        // In one row, or where the call is too narrow for that, the first
        // three above the others.
        let bar = adw::WrapBox::new();
        bar.set_child_spacing(8);
        bar.set_line_spacing(8);
        bar.set_align(0.5);
        bar.add_css_class("kc-call-bar");
        let yours = gtk::Box::new(gtk::Orientation::Horizontal, 8);
        yours.append(&split(&mute, &mute_menu));
        yours.append(&split(&camera, &camera_menu));
        yours.append(&split(&screen, &screen_menu));
        bar.append(&yours);
        let others = gtk::Box::new(gtk::Orientation::Horizontal, 8);
        let middle = gtk::Box::new(gtk::Orientation::Horizontal, 4);
        middle.add_css_class("kc-call-group");
        middle.append(&activities);
        middle.append(&soundboard);
        middle.append(&more);
        others.append(&middle);
        others.append(&hang_up);
        bar.append(&others);

        let revealer = gtk::Revealer::new();
        revealer.set_transition_type(gtk::RevealerTransitionType::Crossfade);
        revealer.set_transition_duration(150);
        revealer.set_child(Some(&bar));
        revealer.set_halign(gtk::Align::Center);
        revealer.set_valign(gtk::Align::End);
        revealer.set_margin_bottom(16);
        // Hidden, it must not take the clicks meant for the tiles under it.
        revealer.set_can_target(false);

        let overlay = gtk::Overlay::new();
        overlay.set_child(Some(call));
        overlay.add_overlay(&revealer);
        let expand = bar_button("pan-down-symbolic", "Hide Chat");
        expand.add_css_class("circular");
        let behind = gtk::Label::new(None);
        behind.add_css_class("kc-badge");
        behind.set_valign(gtk::Align::Center);
        behind.set_visible(false);
        let left = corner(&[expand.upcast_ref(), behind.upcast_ref()], gtk::Align::Start);
        let pop_out = bar_button(first_icon(&["window-new-symbolic", "view-restore-symbolic"]), "Pop Out Call");
        let full_screen = bar_button("view-fullscreen-symbolic", "Full Screen");
        for button in [&pop_out, &full_screen] {
            button.add_css_class("circular");
        }
        let right = corner(&[pop_out.upcast_ref(), full_screen.upcast_ref()], gtk::Align::End);
        overlay.add_overlay(&left);
        overlay.add_overlay(&right);
        // Beside the bar, or above it where the call is too narrow for both:
        // one of them would lie over Disconnect.
        let (bar_of, left_of, right_of) = (revealer.downgrade(), left.downgrade(), right.downgrade());
        overlay.connect_get_child_position(move |overlay, child| {
            let (bar, left, right) = (bar_of.upgrade()?, left_of.upgrade()?, right_of.upgrade()?);
            // As wide as it wants to be, or its two rows.
            let (least, wanted, ..) = bar.measure(gtk::Orientation::Horizontal, -1);
            let bar_width = if wanted <= overlay.width() { wanted } else { least };
            let bar_height = bar.measure(gtk::Orientation::Vertical, bar_width).1;
            if child == bar.upcast_ref::<gtk::Widget>() {
                return Some(gtk::gdk::Rectangle::new(
                    (overlay.width() - bar_width) / 2,
                    overlay.height() - bar_height,
                    bar_width,
                    bar_height,
                ));
            }
            let at_right = child == right.upcast_ref::<gtk::Widget>();
            if !at_right && child != left.upcast_ref::<gtk::Widget>() {
                return None;
            }
            let natural = |widget: &gtk::Revealer, way| widget.measure(way, -1).1;
            let side = natural(&left, gtk::Orientation::Horizontal).max(natural(&right, gtk::Orientation::Horizontal));
            if bar_width + 2 * side <= overlay.width() {
                return None;
            }
            let (width, height) = (child.measure(gtk::Orientation::Horizontal, -1).1, child.measure(gtk::Orientation::Vertical, -1).1);
            let lift = bar_height - CORNER_MARGIN + 8;
            Some(gtk::gdk::Rectangle::new(
                if at_right { overlay.width() - width } else { 0 },
                (overlay.height() - height - lift).max(0),
                width,
                height,
            ))
        });
        // It shows when the call does.
        call.bind_property("visible", &overlay, "visible")
            .sync_create()
            .build();

        let this = Rc::new(Self {
            overlay,
            revealer,
            mute,
            mute_menu,
            camera,
            camera_menu,
            screen,
            screen_menu,
            activities,
            soundboard,
            more,
            hang_up,
            left,
            expand,
            behind,
            right,
            pop_out,
            full_screen,
            near: Cell::new(false),
            members_button: glib::WeakRef::new(),
            lifted: Cell::new(false),
            tiles: RefCell::default(),
            enabled: Cell::new(false),
            idle: RefCell::new(None),
            over_bar: Cell::new(false),
        });

        // Over the call: shown, and hidden again once the pointer rests.
        let motion = gtk::EventControllerMotion::new();
        let bar_state = Rc::downgrade(&this);
        motion.connect_enter(move |_, _, _| {
            if let Some(bar) = bar_state.upgrade() {
                bar.poke();
            }
        });
        let bar_state = Rc::downgrade(&this);
        motion.connect_motion(move |_, _, _| {
            if let Some(bar) = bar_state.upgrade() {
                bar.poke();
            }
        });
        let bar_state = Rc::downgrade(&this);
        motion.connect_leave(move |_| {
            if let Some(bar) = bar_state.upgrade() {
                bar.pointer_left();
            }
        });
        this.overlay.add_controller(motion);

        let over = gtk::EventControllerMotion::new();
        let bar_state = Rc::downgrade(&this);
        over.connect_enter(move |_, _, _| {
            if let Some(bar) = bar_state.upgrade() {
                bar.over_bar.set(true);
            }
        });
        let bar_state = Rc::downgrade(&this);
        over.connect_leave(move |_| {
            if let Some(bar) = bar_state.upgrade() {
                bar.over_bar.set(false);
                bar.poke();
            }
        });
        bar.add_controller(over);
        for corner in [&this.left, &this.right] {
            let over = gtk::EventControllerMotion::new();
            let bar_state = Rc::downgrade(&this);
            over.connect_enter(move |_, _, _| {
                if let Some(bar) = bar_state.upgrade() {
                    bar.over_bar.set(true);
                }
            });
            let bar_state = Rc::downgrade(&this);
            over.connect_leave(move |_| {
                if let Some(bar) = bar_state.upgrade() {
                    bar.over_bar.set(false);
                    bar.poke();
                }
            });
            corner.add_controller(over);
        }

        // The icons follow the state: a struck-out microphone (in red) when
        // muted, a struck-out camera when it is off.
        this.mute.connect_active_notify(|button| {
            let muted = button.is_active();
            button.set_icon_name(if muted { crate::widgets::mic_muted_icon() } else { MIC_ON });
            button.set_tooltip_text(Some(if muted { "Unmute" } else { "Mute" }));
            if muted {
                button.add_css_class("kc-call-off");
            } else {
                button.remove_css_class("kc-call-off");
            }
        });
        this.camera.connect_active_notify(|button| {
            let on = button.is_active();
            let off_icon = "camera-disabled-symbolic";
            button.set_icon_name(if on || !icon_available(off_icon) { CAMERA_ON } else { off_icon });
            button.set_tooltip_text(Some(if on { "Turn Off Camera" } else { "Turn On Camera" }));
        });
        this.screen.connect_active_notify(|button| {
            let on = button.is_active();
            button.set_tooltip_text(Some(if on { "Stop Sharing" } else { "Share Your Screen" }));
            if on {
                button.add_css_class("suggested-action");
            } else {
                button.remove_css_class("suggested-action");
            }
        });
        this
    }

    /// The pointer went off the call, which opening a menu does too: hiding
    /// the bar would close the menu with it.
    pub(crate) fn pointer_left(&self) {
        if !self.menu_open() {
            self.set_shown(false);
        }
    }

    /// Whether a menu is open from any of its buttons, its own ▾ or not
    /// (the soundboard and the Activities).
    fn menu_open(&self) -> bool {
        fn open_below(widget: &gtk::Widget) -> bool {
            let mut child = widget.first_child();
            while let Some(this) = child {
                if this.is::<gtk::Popover>() {
                    if this.is_visible() {
                        return true;
                    }
                } else if open_below(&this) {
                    return true;
                }
                child = this.next_sibling();
            }
            false
        }
        open_below(self.revealer.upcast_ref())
    }

    /// Its buttons that open menus, for the demo that times them.
    pub(crate) fn menus(&self) -> Vec<(&'static str, gtk::Widget)> {
        vec![
            ("microphone", self.mute_menu.clone().upcast()),
            ("camera", self.camera_menu.clone().upcast()),
            ("share", self.screen_menu.clone().upcast()),
            ("more", self.more.clone().upcast()),
            ("activities", self.activities.clone().upcast()),
            ("soundboard", self.soundboard.clone().upcast()),
        ]
    }

    fn set_shown(&self, shown: bool) {
        self.near.set(shown);
        self.show_corners();
        let bar = shown && self.enabled.get();
        self.revealer.set_reveal_child(bar);
        self.revealer.set_can_target(bar);
        self.make_way();
        if !shown {
            if let Some(source) = self.idle.borrow_mut().take() {
                source.remove();
            }
        }
    }

    /// The pointer moved over the call: shown, and the rest timer restarted.
    fn poke(self: &Rc<Self>) {
        self.set_shown(true);
        if let Some(source) = self.idle.borrow_mut().take() {
            source.remove();
        }
        let bar = Rc::downgrade(self);
        let source = glib::timeout_add_local_once(IDLE_HIDE, move || {
            let Some(bar) = bar.upgrade() else { return };
            bar.idle.borrow_mut().take();
            if bar.menu_open() {
                // Looks again once the menu may have closed.
                bar.poke();
            } else if !bar.over_bar.get() {
                bar.set_shown(false);
            }
        });
        *self.idle.borrow_mut() = Some(source);
    }

    /// Whether the call on show is the one you are in (the bar only offers
    /// itself then).
    pub(crate) fn set_enabled(&self, enabled: bool) {
        if self.enabled.replace(enabled) != enabled {
            self.set_shown(enabled && self.near.get());
        }
    }

    /// The corners' buttons: `over` is whether the call hides the chat
    /// (`None`: no arrow), `count` the messages behind it, and `away` whether
    /// the call is in its own window, and if so whether that fills the screen.
    pub(crate) fn show_room(&self, over: Option<bool>, count: u32, away: Option<bool>) {
        self.expand.set_visible(over.is_some());
        let over = over.unwrap_or(false);
        self.expand
            .set_icon_name(if over { "pan-up-symbolic" } else { "pan-down-symbolic" });
        self.expand.set_tooltip_text(Some(if over { "Show Chat" } else { "Hide Chat" }));
        self.behind.set_visible(over && count > 0);
        self.behind
            .set_label(&if count > 99 { "99+".to_owned() } else { count.to_string() });
        self.pop_out
            .set_tooltip_text(Some(if away.is_some() { "Pop Call Back In" } else { "Pop Out Call" }));
        let full = away == Some(true);
        self.full_screen.set_icon_name(if full && icon_available("view-restore-symbolic") {
            "view-restore-symbolic"
        } else {
            "view-fullscreen-symbolic"
        });
        self.full_screen
            .set_tooltip_text(Some(if full { "Exit Full Screen" } else { "Full Screen" }));
        self.show_corners();
    }

    /// The arrow stays while something waits behind the call.
    fn show_corners(&self) {
        let left = self.near.get() || self.behind.get_visible();
        let right = self.near.get() && self.enabled.get();
        for (corner, shown) in [(&self.left, left), (&self.right, right)] {
            corner.set_reveal_child(shown);
            corner.set_can_target(shown);
        }
        self.make_way();
    }

    /// The call's tiles are about to be made anew.
    pub(crate) fn forget_tiles(&self) {
        self.members_button.set(None);
        self.tiles.borrow_mut().clear();
    }

    /// A tile, whose menu a right-click opens (see `connect_tile_menus`).
    pub(crate) fn add_tile(&self, tile: &gtk::Widget, user_id: Snowflake, is_stream: bool) {
        self.tiles.borrow_mut().push((tile.downgrade(), user_id, is_stream));
    }

    /// The tile at `(x, y)` of the call, if it is not under the controls.
    fn tile_at(&self, x: f64, y: f64) -> Option<(gtk::Widget, Snowflake, bool)> {
        let mut under = self.overlay.pick(x, y, gtk::PickFlags::DEFAULT);
        while let Some(widget) = under {
            let tiles = self.tiles.borrow();
            if let Some((_, user_id, is_stream)) =
                tiles.iter().find(|(tile, ..)| tile.upgrade().as_ref() == Some(&widget))
            {
                return Some((widget, *user_id, *is_stream));
            }
            under = widget.parent().filter(|parent| parent != &self.overlay);
        }
        self.tile_behind(x, y)
    }

    /// The tile at `(x, y)` that something lies over: the controls cover
    /// half of the small ones. The smallest, as they lie over the large one.
    fn tile_behind(&self, x: f64, y: f64) -> Option<(gtk::Widget, Snowflake, bool)> {
        let point = gtk::graphene::Point::new(x as f32, y as f32);
        let area = |bounds: &gtk::graphene::Rect| bounds.width() * bounds.height();
        self.tiles
            .borrow()
            .iter()
            .filter_map(|(tile, user_id, is_stream)| {
                let tile = tile.upgrade().filter(|tile| tile.is_mapped())?;
                let bounds = tile.compute_bounds(&self.overlay)?;
                // Not where its row of tiles is scrolled out of sight.
                let seen = match tile.ancestor(gtk::ScrolledWindow::static_type()) {
                    Some(row) => row.compute_bounds(&self.overlay)?.contains_point(&point),
                    None => true,
                };
                (seen && bounds.contains_point(&point)).then_some((area(&bounds), tile, *user_id, *is_stream))
            })
            .min_by(|one, other| one.0.total_cmp(&other.0))
            .map(|(_, tile, user_id, is_stream)| (tile, user_id, is_stream))
    }

    /// The button at the bottom of the enlarged tile that brings the other
    /// people back.
    pub(crate) fn set_members_button(&self, button: &gtk::Widget) {
        if self.lifted.get() {
            button.add_css_class("kc-lifted");
        }
        self.members_button.set(Some(button));
    }

    /// Moves that button above the controls on show if it would be under
    /// them, and back. Names stay: they may be covered.
    pub(crate) fn make_way(&self) {
        let Some(button) = self.members_button.upgrade() else {
            return;
        };
        // Where it is when not lifted: within its row.
        let place = button.parent().and_then(|row| {
            let (row_at, at) = (row.compute_bounds(&self.overlay)?, button.compute_bounds(&row)?);
            Some(gtk::graphene::Rect::new(row_at.x() + at.x(), row_at.y(), at.width(), row_at.height()))
        });
        let under = place.filter(|place| place.width() > 0.0).is_some_and(|place| {
            [&self.left, &self.revealer, &self.right]
                .into_iter()
                .filter(|control| control.reveals_child())
                .filter_map(|control| control.compute_bounds(&self.overlay))
                .any(|control| overlap(&control, &place))
        });
        self.lifted.set(under);
        if under {
            button.add_css_class("kc-lifted");
        } else {
            button.remove_css_class("kc-lifted");
        }
    }

    /// Opens the share button's menu (the demo's screenshot).
    pub(crate) fn open_share_menu(&self) -> Option<gtk::Popover> {
        self.screen_menu.popup();
        self.screen_menu.popover()
    }

    /// Shown now, without waiting for the pointer (the demo's screenshot).
    pub(crate) fn show_now(&self) {
        self.set_shown(true);
    }
}

/// The microphones and the outputs.
type Devices = (Vec<kc_media::devices::AudioDevice>, Vec<kc_media::devices::AudioDevice>);

thread_local! {
    /// As last seen, for the microphone's menu.
    static DEVICES: RefCell<Option<Devices>> = const { RefCell::new(None) };
}

fn ask_for_devices() -> Devices {
    (kc_media::devices::inputs(), kc_media::devices::outputs())
}

impl AppState {
    /// Looks which sound devices there are, so that the menu has them when it
    /// opens. Asking can take a tenth of a second: not while it does.
    fn look_for_devices(self: &Rc<Self>) {
        crate::video_setup::spawn_local(
            self,
            async { tokio::task::spawn_blocking(ask_for_devices).await.ok() },
            |_, devices| {
                if devices.is_some() {
                    DEVICES.replace(devices);
                }
            },
        );
    }

    /// A right-click on a tile opens its menu. Watched for on the call, not on
    /// the tiles: they are made anew whenever someone joins, mutes or turns a
    /// camera on, and until the pointer moves again GTK gives a click to what
    /// is left of the old ones.
    fn connect_tile_menus(self: &Rc<Self>) {
        let menu = gtk::GestureClick::new();
        menu.set_button(gtk::gdk::BUTTON_SECONDARY);
        menu.set_propagation_phase(gtk::PropagationPhase::Capture);
        let app = Rc::downgrade(self);
        menu.connect_pressed(move |gesture, _, x, y| {
            let Some(app) = app.upgrade() else { return };
            if app.open_tile_menu(x, y) {
                gesture.set_state(gtk::EventSequenceState::Claimed);
                return;
            }
            // New tiles have no place before the next frame.
            let app = Rc::downgrade(&app);
            glib::timeout_add_local_once(Duration::from_millis(50), move || {
                if let Some(app) = app.upgrade() {
                    app.open_tile_menu(x, y);
                }
            });
        });
        self.call_bar.overlay.add_controller(menu);
    }

    /// Opens the menu of the tile at `(x, y)` of the call, if there is one.
    fn open_tile_menu(self: &Rc<Self>, x: f64, y: f64) -> bool {
        let Some((_, user_id, is_stream)) = self.call_bar.tile_at(x, y) else {
            return false;
        };
        // Over the call, which outlasts the tile.
        let anchor = self.call_bar.overlay.clone().upcast::<gtk::Widget>();
        if is_stream {
            self.show_stream_menu(user_id, &anchor, x, y);
        } else {
            self.show_user_menu(user_id, &anchor, x, y);
        }
        true
    }

    /// The bar's buttons: its toggles bound to the voice panel's, the rest
    /// doing what the panel's do.
    pub(crate) fn connect_call_bar(self: &Rc<Self>) {
        self.connect_share_menu();
        self.connect_tile_menus();
        self.connect_call_page();
        crate::paint_watch::install(&self.window);
        crate::frame_share::watch(&self.window);
        for (list, more) in [
            (&self.channel_box, Self::more_dms as fn(&Rc<Self>)),
            (&self.friends_box, Self::more_friends),
        ] {
            let Some(scroll) = list.ancestor(gtk::ScrolledWindow::static_type()).and_downcast::<gtk::ScrolledWindow>() else {
                continue;
            };
            let app = Rc::downgrade(self);
            let rows = list.downgrade();
            let room = move || rows.upgrade().map_or(0.0, |rows| crate::widgets::room_left(&rows));
            crate::widgets::near_the_end(&scroll, room, move || {
                if let Some(app) = app.upgrade() {
                    more(&app);
                }
            });
        }
        let bar = self.call_bar.clone();
        for (mine, panel) in [
            (&bar.mute, &self.voice_mute),
            (&bar.camera, &self.voice_camera),
            (&bar.screen, &self.voice_screen),
        ] {
            panel
                .bind_property("active", mine, "active")
                .bidirectional()
                .sync_create()
                .build();
        }

        let app = self.clone();
        bar.activities
            .connect_clicked(move |button| app.show_activities(button.upcast_ref()));
        let app = self.clone();
        bar.soundboard.connect_clicked(move |button| {
            let _ = app.show_soundboard(button.upcast_ref());
        });
        let app = self.clone();
        bar.hang_up.connect_clicked(move |_| app.leave_voice());

        // Each time the bar comes up, as a device may have come or gone.
        let app = Rc::downgrade(self);
        bar.revealer.connect_reveal_child_notify(move |revealer| {
            if revealer.reveals_child()
                && let Some(app) = app.upgrade()
            {
                app.look_for_devices();
            }
        });
        // The menus are built as they open.
        let app = Rc::downgrade(self);
        bar.mute_menu.set_create_popup_func(move |menu| {
            if let Some(app) = app.upgrade() {
                menu.set_popover(Some(&app.audio_menu()));
            }
        });
        let app = Rc::downgrade(self);
        bar.camera_menu.set_create_popup_func(move |menu| {
            if let Some(app) = app.upgrade() {
                menu.set_popover(Some(&app.settings_menu(&[("Video Settings", "video")])));
            }
        });
        let app = Rc::downgrade(self);
        bar.screen_menu.set_create_popup_func(move |menu| {
            if let Some(app) = app.upgrade() {
                menu.set_popover(Some(&app.share_menu()));
            }
        });
        let app = Rc::downgrade(self);
        bar.more.set_create_popup_func(move |menu| {
            if let Some(app) = app.upgrade() {
                let popover = app.settings_menu(&[("Voice Settings", "voice"), ("Video Settings", "video")]);
                if let Some(list) = popover.child().and_downcast::<gtk::Box>() {
                    list.prepend(&gtk::Separator::new(gtk::Orientation::Horizontal));
                    list.prepend(&app.deafen_item(&popover));
                }
                menu.set_popover(Some(&popover));
            }
        });
    }

    /// A popover listing buttons that open the settings on a page.
    fn settings_menu(self: &Rc<Self>, items: &[(&str, &'static str)]) -> gtk::Popover {
        let popover = gtk::Popover::new();
        let list = gtk::Box::new(gtk::Orientation::Vertical, 2);
        list.set_margin_top(6);
        list.set_margin_bottom(6);
        list.set_margin_start(6);
        list.set_margin_end(6);
        for (text, page) in items {
            let button = gtk::Button::with_label(text);
            button.add_css_class("flat");
            if let Some(label) = button.child().and_downcast::<gtk::Label>() {
                label.set_xalign(0.0);
            }
            let app = self.clone();
            let page = *page;
            let menu = popover.clone();
            button.connect_clicked(move |_| {
                menu.popdown();
                app.show_settings_page(page);
            });
            list.append(&button);
        }
        popover.set_child(Some(&list));
        popover
    }

    /// Deafen, as a menu item bound to the voice panel's toggle.
    fn deafen_item(self: &Rc<Self>, _popover: &gtk::Popover) -> gtk::CheckButton {
        let check = gtk::CheckButton::with_label("Deafen");
        self.voice_deafen
            .bind_property("active", &check, "active")
            .bidirectional()
            .sync_create()
            .build();
        check
    }

    /// The microphone's ▾: which microphone and speaker, deafen, and the
    /// voice settings.
    fn audio_menu(self: &Rc<Self>) -> gtk::Popover {
        let popover = self.settings_menu(&[("Voice Settings", "voice")]);
        let Some(list) = popover.child().and_downcast::<gtk::Box>() else {
            return popover;
        };
        list.prepend(&gtk::Separator::new(gtk::Orientation::Horizontal));
        list.prepend(&self.deafen_item(&popover));
        let devices = gtk::Box::new(gtk::Orientation::Vertical, 2);
        list.prepend(&devices);
        // All in it before it opens: GTK closes a popover whose content
        // grows past the size it was opened with, when the two cross.
        let (inputs, outputs) = DEVICES.with_borrow(Clone::clone).unwrap_or_else(ask_for_devices);
        self.list_devices(&devices, inputs, outputs);
        popover
    }

    /// Fills the microphone's menu with the devices to choose from.
    fn list_devices(
        self: &Rc<Self>,
        list: &gtk::Box,
        inputs: Vec<kc_media::devices::AudioDevice>,
        outputs: Vec<kc_media::devices::AudioDevice>,
    ) {
        let current = self.capture.borrow().clone();
        for (heading, devices, chosen, output) in [
            ("Input Device", inputs, current.input_device, false),
            ("Output Device", outputs, current.output_device, true),
        ] {
            let title = gtk::Label::new(Some(heading));
            title.set_xalign(0.0);
            title.add_css_class("kc-category");
            title.set_margin_start(6);
            title.set_margin_top(4);
            list.append(&title);
            let mut group: Option<gtk::CheckButton> = None;
            let choices = std::iter::once((String::new(), "Default".to_owned()))
                .chain(devices.into_iter().map(|device| (device.name, device.label)));
            for (name, text) in choices {
                let check = gtk::CheckButton::with_label(&text);
                if let Some(first) = &group {
                    check.set_group(Some(first));
                } else {
                    group = Some(check.clone());
                }
                check.set_active(name == chosen);
                let app = self.clone();
                check.connect_toggled(move |check| {
                    if !check.is_active() {
                        return;
                    }
                    let name = name.clone();
                    if output {
                        app.update_prefs(|prefs| prefs.output_device = name);
                    } else {
                        app.update_prefs(|prefs| prefs.input_device = name);
                    }
                });
                list.append(&check);
            }
            list.append(&gtk::Separator::new(gtk::Orientation::Horizontal));
        }
    }
}
