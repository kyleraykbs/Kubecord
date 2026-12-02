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
use gtk::prelude::*;

use crate::shell::AppState;
use crate::widgets::{first_icon, icon_available};

/// How long the bar stays after the pointer stops moving.
const IDLE_HIDE: Duration = Duration::from_secs(3);

const MIC_ON: &str = "audio-input-microphone-symbolic";
const MIC_OFF: &str = "microphone-sensitivity-muted-symbolic";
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
    activities: gtk::Button,
    soundboard: gtk::Button,
    more: gtk::MenuButton,
    hang_up: gtk::Button,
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

impl CallBar {
    /// The bar over `call` (the call's scrolled tiles).
    pub(crate) fn new(call: &gtk::ScrolledWindow) -> Rc<Self> {
        let mute = bar_toggle(MIC_ON, "Mute");
        let mute_menu = arrow("Input and Output");
        let camera = bar_toggle(first_icon(&["camera-disabled-symbolic", CAMERA_ON]), "Turn On Camera");
        let camera_menu = arrow("Video Options");
        let screen = bar_toggle("video-display-symbolic", "Share Your Screen");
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

        let bar = gtk::Box::new(gtk::Orientation::Horizontal, 8);
        bar.add_css_class("kc-call-bar");
        bar.append(&split(&mute, &mute_menu));
        bar.append(&split(&camera, &camera_menu));
        let middle = gtk::Box::new(gtk::Orientation::Horizontal, 4);
        middle.add_css_class("kc-call-group");
        middle.append(&screen);
        middle.append(&activities);
        middle.append(&soundboard);
        middle.append(&more);
        bar.append(&middle);
        bar.append(&hang_up);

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
            activities,
            soundboard,
            more,
            hang_up,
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
                // Not while one of its menus is open.
                if !bar.menu_open() {
                    bar.set_shown(false);
                }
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

        // The icons follow the state: a struck-out microphone (in red) when
        // muted, a struck-out camera when it is off.
        this.mute.connect_active_notify(|button| {
            let muted = button.is_active();
            button.set_icon_name(if muted { MIC_OFF } else { MIC_ON });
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

    fn menu_open(&self) -> bool {
        [&self.mute_menu, &self.camera_menu, &self.more]
            .iter()
            .any(|menu| menu.is_active())
    }

    fn set_shown(&self, shown: bool) {
        let shown = shown && self.enabled.get();
        self.revealer.set_reveal_child(shown);
        self.revealer.set_can_target(shown);
        if !shown {
            if let Some(source) = self.idle.borrow_mut().take() {
                source.remove();
            }
        }
    }

    /// The pointer moved over the call: shown, and the rest timer restarted.
    fn poke(self: &Rc<Self>) {
        if !self.enabled.get() {
            return;
        }
        self.set_shown(true);
        if let Some(source) = self.idle.borrow_mut().take() {
            source.remove();
        }
        let bar = Rc::downgrade(self);
        let source = glib::timeout_add_local_once(IDLE_HIDE, move || {
            let Some(bar) = bar.upgrade() else { return };
            bar.idle.borrow_mut().take();
            if !bar.over_bar.get() && !bar.menu_open() {
                bar.set_shown(false);
            }
        });
        *self.idle.borrow_mut() = Some(source);
    }

    /// Whether the call on show is the one you are in (the bar only offers
    /// itself then).
    pub(crate) fn set_enabled(&self, enabled: bool) {
        self.enabled.set(enabled);
        if !enabled {
            self.set_shown(false);
        }
    }

    /// Shown now, without waiting for the pointer (the demo's screenshot).
    pub(crate) fn show_now(&self) {
        self.set_shown(true);
    }
}

impl AppState {
    /// The bar's buttons: its toggles bound to the voice panel's, the rest
    /// doing what the panel's do.
    pub(crate) fn connect_call_bar(self: &Rc<Self>) {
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

        // The menus are built as they open, so the device lists are fresh.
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
        let current = self.capture.borrow().clone();
        let mut sections: Vec<gtk::Widget> = Vec::new();
        for (heading, devices, chosen, output) in [
            ("Input Device", kc_media::devices::inputs(), current.input_device.clone(), false),
            ("Output Device", kc_media::devices::outputs(), current.output_device.clone(), true),
        ] {
            let title = gtk::Label::new(Some(heading));
            title.set_xalign(0.0);
            title.add_css_class("kc-category");
            title.set_margin_start(6);
            title.set_margin_top(4);
            sections.push(title.upcast());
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
                sections.push(check.upcast());
            }
            sections.push(gtk::Separator::new(gtk::Orientation::Horizontal).upcast());
        }
        sections.push(self.deafen_item(&popover).upcast());
        sections.push(gtk::Separator::new(gtk::Orientation::Horizontal).upcast());
        for widget in sections.iter().rev() {
            list.prepend(widget);
        }
        popover
    }
}
