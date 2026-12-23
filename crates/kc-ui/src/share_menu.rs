//! The ▾ beside the share button: where a stream's sound comes from, what it
//! shows and how good it looks, all changeable while it runs. Before a
//! stream it sets the sound for the next one.

use std::cell::RefCell;
use std::rc::Rc;

use gtk::prelude::*;
use libadwaita as adw;
use libadwaita::prelude::*;

use crate::session::{AccountId, Command};
use crate::settings::{BITRATES, CapturePreferences, FRAMERATES, RESOLUTIONS};
use crate::shell::AppState;
use crate::video_setup::{Apply, QualityFor, quality_controls, string_dropdown};

/// The Go Live that is running.
pub(crate) struct LiveStream {
    pub account: AccountId,
    /// Its settings: the saved ones, with what was changed for it alone.
    pub prefs: CapturePreferences,
    /// It shows a camera, whose size is set as it starts.
    pub camera: bool,
}

impl AppState {
    /// Changes the running stream's picture settings, for this stream only.
    fn change_live_stream(&self, change: &dyn Fn(&mut CapturePreferences)) {
        let mut live = self.live_stream.borrow_mut();
        let Some(live) = live.as_mut() else {
            return;
        };
        change(&mut live.prefs);
        let _ = self.cmd_tx.try_send(Command::RetuneStream {
            account: live.account,
            settings: live.prefs.video_settings(),
        });
    }

    /// The sound choice changed: the running stream takes it at once.
    pub(crate) fn stream_audio_changed(self: &Rc<Self>, account: AccountId, prefs: &CapturePreferences) {
        {
            let mut live = self.live_stream.borrow_mut();
            let Some(live) = live.as_mut().filter(|live| live.account == account) else {
                return;
            };
            live.prefs.share_audio = prefs.share_audio;
            live.prefs.share_audio_app = prefs.share_audio_app.clone();
            live.prefs.share_audio_app_name = prefs.share_audio_app_name.clone();
        }
        let _ = self.cmd_tx.try_send(Command::SetStreamAudio {
            account,
            audio: prefs.audio_share(),
        });
        self.render_voice_panel();
    }

    /// What the voice panel says while sharing (it has little room).
    pub(crate) fn sharing_text(&self) -> String {
        let live = self.live_stream.borrow();
        let sound = match live.as_ref().map(|live| &live.prefs) {
            Some(prefs) if prefs.share_audio == 1 => "desktop audio",
            Some(prefs) if prefs.share_audio == 2 => prefs.share_audio_app_name.as_deref().unwrap_or("no sound"),
            Some(prefs) if prefs.share_audio == 3 => "patchbay audio",
            Some(_) => "no sound",
            None => return "Sharing".to_owned(),
        };
        format!("Sharing, {sound}")
    }

    /// A right click on the voice panel's share button opens the same menu
    /// as the call bar's ▾, for when the call is not on show.
    pub(crate) fn connect_share_menu(self: &Rc<Self>) {
        let click = gtk::GestureClick::new();
        click.set_button(gtk::gdk::BUTTON_SECONDARY);
        let app = Rc::downgrade(self);
        click.connect_pressed(move |click, _, _, _| {
            let Some(app) = app.upgrade() else { return };
            click.set_state(gtk::EventSequenceState::Claimed);
            let menu = app.share_menu();
            menu.set_parent(&app.voice_screen);
            menu.set_position(gtk::PositionType::Top);
            menu.connect_closed(|menu| {
                // After its buttons have run.
                let menu = menu.clone();
                gtk::glib::idle_add_local_once(move || menu.unparent());
            });
            menu.popup();
        });
        self.voice_screen.add_controller(click);
    }

    pub(crate) fn share_menu(self: &Rc<Self>) -> gtk::Popover {
        let popover = gtk::Popover::new();
        let page = gtk::Box::new(gtk::Orientation::Vertical, 10);
        page.set_size_request(330, -1);
        page.set_margin_top(8);
        page.set_margin_bottom(8);
        page.set_margin_start(8);
        page.set_margin_end(8);

        let Some(account) = self.model.borrow().active else {
            return popover;
        };
        let live = self
            .live_stream
            .borrow()
            .as_ref()
            .filter(|live| live.account == account)
            .map(|live| (live.prefs.clone(), live.camera));

        if let Some((prefs, camera)) = &live {
            let switch = gtk::Button::with_label("Share Another Screen or Window…");
            switch.set_tooltip_text(Some("Your stream keeps running, showing what it does now until you have picked"));
            let app = self.clone();
            let menu = popover.clone();
            switch.connect_clicked(move |_| {
                menu.popdown();
                let parent = app.window_identifier.borrow().clone();
                let _ = app.cmd_tx.try_send(Command::SwitchStream { account, parent });
            });
            page.append(&switch);
            page.append(&self.live_quality(prefs, *camera));
            let more = gtk::Button::with_label("All Stream Settings…");
            more.add_css_class("flat");
            let app = self.clone();
            let menu = popover.clone();
            more.connect_clicked(move |_| {
                menu.popdown();
                app.show_live_settings();
            });
            page.append(&more);
            page.append(&gtk::Separator::new(gtk::Orientation::Horizontal));
        }

        let sound = Rc::new(RefCell::new(self.capture.borrow().clone()));
        page.append(&self.stream_audio_controls(account, sound));

        if live.is_none() {
            page.append(&gtk::Separator::new(gtk::Orientation::Horizontal));
            let settings = gtk::Button::with_label("Video Settings");
            settings.add_css_class("flat");
            let app = self.clone();
            let menu = popover.clone();
            settings.connect_clicked(move |_| {
                menu.popdown();
                app.show_settings_page("video");
            });
            page.append(&settings);
        }
        let scroll = gtk::ScrolledWindow::new();
        crate::smooth_scroll::attach(&scroll);
        scroll.set_policy(gtk::PolicyType::Never, gtk::PolicyType::Automatic);
        scroll.set_propagate_natural_height(true);
        scroll.set_max_content_height(560);
        scroll.set_child(Some(&page));
        popover.set_child(Some(&scroll));
        popover
    }

    /// The three that matter most, side by side.
    fn live_quality(self: &Rc<Self>, prefs: &CapturePreferences, camera: bool) -> gtk::Box {
        let row = gtk::Box::new(gtk::Orientation::Horizontal, 8);
        row.set_homogeneous(true);
        let add = |name: &str, dropdown: &gtk::DropDown| {
            let column = gtk::Box::new(gtk::Orientation::Vertical, 4);
            let label = gtk::Label::new(Some(name));
            label.set_xalign(0.0);
            label.add_css_class("caption");
            column.append(&label);
            column.append(dropdown);
            row.append(&column);
        };
        let automatic = |names: Vec<String>| {
            let mut all = vec!["Automatic".to_owned()];
            all.extend(names);
            string_dropdown(&all)
        };
        let listed = |values: &[u32], value: Option<u32>| {
            value
                .and_then(|value| values.iter().position(|candidate| *candidate == value))
                .map_or(0, |index| index as u32 + 1)
        };

        if !camera {
            let names: Vec<String> = RESOLUTIONS.iter().map(|(_, height, _)| format!("{height}p")).collect();
            let resolution = string_dropdown(&names);
            let current = RESOLUTIONS
                .iter()
                .position(|(width, height, _)| (*width, *height) == (prefs.width, prefs.height));
            resolution.set_selected(current.unwrap_or(1) as u32);
            let app = self.clone();
            resolution.connect_selected_notify(move |dropdown| {
                if let Some((width, height, _)) = RESOLUTIONS.get(dropdown.selected() as usize) {
                    app.change_live_stream(&|prefs| {
                        prefs.width = *width;
                        prefs.height = *height;
                    });
                }
            });
            add("Resolution", &resolution);
        }

        let framerate = automatic(FRAMERATES.iter().map(|fps| format!("{fps} fps")).collect());
        framerate.set_selected(listed(&FRAMERATES, (!prefs.fps_auto).then_some(prefs.fps)));
        let app = self.clone();
        framerate.connect_selected_notify(move |dropdown| {
            let fixed = (dropdown.selected() as usize).checked_sub(1).and_then(|index| FRAMERATES.get(index));
            app.change_live_stream(&|prefs| {
                prefs.fps_auto = fixed.is_none();
                if let Some(fps) = fixed {
                    prefs.fps = *fps;
                }
            });
        });
        add("Framerate", &framerate);

        let bitrate = automatic(BITRATES.iter().map(|kbps| format!("{} Mbps", f64::from(*kbps) / 1000.0)).collect());
        bitrate.set_selected(listed(&BITRATES, prefs.bitrate_kbps));
        let app = self.clone();
        bitrate.connect_selected_notify(move |dropdown| {
            let fixed = (dropdown.selected() as usize).checked_sub(1).and_then(|index| BITRATES.get(index)).copied();
            app.change_live_stream(&|prefs| prefs.bitrate_kbps = fixed);
        });
        add("Bitrate", &bitrate);
        row
    }

    /// Everything that can change while a stream runs, with what it does.
    pub(crate) fn show_live_settings(self: &Rc<Self>) {
        let Some((prefs, camera)) = self
            .live_stream
            .borrow()
            .as_ref()
            .map(|live| (live.prefs.clone(), live.camera))
        else {
            return;
        };
        let app = self.clone();
        let apply: Apply = Rc::new(move |change| app.change_live_stream(change));
        let controls = quality_controls(&prefs, QualityFor::Running, apply);
        let page = gtk::Box::new(gtk::Orientation::Vertical, 18);
        page.set_margin_top(6);
        page.set_margin_bottom(20);
        page.set_margin_start(20);
        page.set_margin_end(20);
        let quality = adw::PreferencesGroup::new();
        quality.set_description(Some("Applies at once, to this stream only."));
        // A camera's size (the first row) is set as it starts.
        for row in controls.rows.iter().skip(usize::from(camera)) {
            quality.add(row);
        }
        page.append(&quality);
        let recovery = adw::PreferencesGroup::new();
        recovery.set_title("Recovery from Lost Packets");
        for row in &controls.advanced {
            recovery.add(row);
        }
        page.append(&recovery);
        let scroll = gtk::ScrolledWindow::new();
        crate::smooth_scroll::attach(&scroll);
        scroll.set_policy(gtk::PolicyType::Never, gtk::PolicyType::Automatic);
        scroll.set_child(Some(&page));

        let view = adw::ToolbarView::new();
        view.add_top_bar(&adw::HeaderBar::new());
        view.set_content(Some(&scroll));
        let dialog = adw::Dialog::new();
        dialog.set_title("Stream Settings");
        dialog.set_content_width(900);
        dialog.set_content_height(680);
        dialog.set_child(Some(&view));
        dialog.present(Some(&self.window));
    }
}
