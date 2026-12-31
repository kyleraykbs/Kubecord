//! The first call: whether the microphone should be sent as it is or cleaned
//! of noise. Asked once ever; what was chosen is then shown, to be changed.

use std::rc::Rc;

use gtk::prelude::*;
use libadwaita as adw;
use libadwaita::prelude::*;

use crate::settings::{NOISE_BOTH, NOISE_OFF};
use crate::shell::AppState;

impl AppState {
    /// Asks, if it never was. The call goes on under it.
    pub(crate) fn ask_about_microphone(self: &Rc<Self>) {
        // Tests and demos join calls for other reasons. And what a system's
        // configuration says is not asked about.
        if self.capture.borrow().microphone_asked
            || std::env::var_os("KUBECORD_DEMO").is_some()
            || crate::declared::source_of("noise_suppression").is_some()
        {
            return;
        }
        self.show_microphone_question();
    }

    pub(crate) fn show_microphone_question(self: &Rc<Self>) {
        self.update_prefs(|prefs| prefs.microphone_asked = true);
        let dialog = adw::AlertDialog::new(
            Some("How Should Your Microphone Sound?"),
            Some("Noise Suppression takes out background noise, keyboards and mouse clicks. Raw Audio sends your microphone just as it is, for music or if you clean it elsewhere."),
        );
        dialog.add_responses(&[("raw", "Raw Audio"), ("noise", "Noise Suppression")]);
        dialog.set_response_appearance("noise", adw::ResponseAppearance::Suggested);
        dialog.set_default_response(Some("noise"));
        // Escape changes nothing.
        dialog.set_close_response("leave");
        let app = self.clone();
        dialog.connect_response(None, move |_, response| {
            match response {
                "raw" => app.update_prefs(crate::settings::CapturePreferences::raw_microphone),
                "noise" => app.update_prefs(|prefs| {
                    if prefs.noise_suppression == NOISE_OFF {
                        prefs.noise_suppression = NOISE_BOTH;
                    }
                }),
                _ => return,
            }
            app.show_microphone_setup();
        });
        dialog.present(Some(&self.window));
    }

    /// Only what was just decided, with the microphone test, and nothing else
    /// of Settings.
    pub(crate) fn show_microphone_setup(self: &Rc<Self>) {
        let dialog = adw::Dialog::new();
        dialog.set_title("Microphone");
        dialog.set_content_width(560);
        let page = gtk::Box::new(gtk::Orientation::Vertical, 18);
        page.set_margin_top(6);
        page.set_margin_bottom(6);
        page.set_margin_start(24);
        page.set_margin_end(24);
        let noise = adw::PreferencesGroup::new();
        self.add_noise_rows(&noise);
        page.append(&noise);
        // Both meters run until the dialog is gone.
        let testing = crate::settings_panel::Testing::default();
        page.append(&self.mic_test_row(&testing).0);
        page.append(&self.sensitivity_group(&testing, "Start Mic Test above, or join a call, to see your level."));
        let note = gtk::Label::new(Some("You can change this at any time in Settings, under Voice."));
        note.set_wrap(true);
        note.add_css_class("dim-label");
        note.add_css_class("caption");
        page.append(&note);
        let confirm = gtk::Button::with_label("Confirm");
        confirm.add_css_class("pill");
        confirm.add_css_class("suggested-action");
        confirm.set_halign(gtk::Align::Center);
        let shown = dialog.downgrade();
        confirm.connect_clicked(move |_| {
            if let Some(dialog) = shown.upgrade() {
                dialog.close();
            }
        });
        confirm.set_margin_top(12);
        confirm.set_margin_bottom(18);
        dialog.connect_closed(move |_| {
            testing.take();
        });

        let scroll = gtk::ScrolledWindow::new();
        crate::smooth_scroll::attach(&scroll);
        scroll.set_policy(gtk::PolicyType::Never, gtk::PolicyType::Automatic);
        scroll.set_propagate_natural_height(true);
        scroll.set_child(Some(&page));
        let view = adw::ToolbarView::new();
        view.add_top_bar(&adw::HeaderBar::new());
        view.set_content(Some(&scroll));
        view.add_bottom_bar(&confirm);
        dialog.set_child(Some(&view));
        dialog.set_default_widget(Some(&confirm));
        dialog.set_focus(Some(&confirm));
        dialog.present(Some(&self.window));
    }
}
