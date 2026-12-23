//! Settings → Features → Show Hidden Channels: a server's channels the
//! account may not view are listed too, dimmed with a lock. Discord sends a
//! user account all of a server's channels, with their names, topics and
//! permission overwrites; the web client only leaves the hidden ones out.
//! Clicking one opens nothing (no history is fetched, nothing subscribed:
//! Discord would refuse, and the web client never asks): it shows what the
//! store knows of the channel and who may view it.

use std::rc::Rc;

use gtk::glib;
use gtk::prelude::*;
use libadwaita as adw;
use libadwaita::prelude::*;

use kc_app::permissions::hidden;
use kc_core::Snowflake;

use crate::shell::AppState;

impl AppState {
    /// Whether Settings → Features → Show Hidden Channels is on.
    pub(crate) fn show_hidden_channels(&self) -> bool {
        self.capture.borrow().show_hidden_channels
    }

    /// The panel of a channel the account may not view, from the store.
    pub(crate) fn show_hidden_channel(self: &Rc<Self>, channel: Snowflake) {
        let panel = self
            .with_session(|session| {
                let me = session.user.as_ref().map(|user| user.id)?;
                session.store.read(|state| hidden(state, channel, me))
            })
            .flatten();
        let Some(panel) = panel else {
            return;
        };

        let page = adw::PreferencesPage::new();
        let top = adw::PreferencesGroup::new();
        let header = gtk::Box::new(gtk::Orientation::Vertical, 6);
        header.set_halign(gtk::Align::Center);
        let lock = gtk::Image::from_icon_name(lock_icon());
        lock.set_pixel_size(48);
        lock.add_css_class("dim-label");
        header.append(&lock);
        let title = gtk::Label::new(Some(&if panel.withheld {
            panel.name.clone()
        } else {
            format!("#{}", panel.name)
        }));
        title.add_css_class("title-2");
        title.set_wrap(true);
        header.append(&title);
        let blurb = gtk::Label::new(Some(if panel.withheld {
            "You can't view this channel. Discord no longer tells apps the names or topics of channels you can't view, only that they exist, where they sit and who can see them."
        } else {
            "You can't view this channel, so its messages are not shown."
        }));
        blurb.add_css_class("dim-label");
        blurb.set_wrap(true);
        blurb.set_justify(gtk::Justification::Center);
        header.append(&blurb);
        top.add(&header);
        page.add(&top);

        let about = adw::PreferencesGroup::new();
        about.set_title("About");
        let fact = |title: &str, value: &str| {
            let row = adw::ActionRow::new();
            row.set_title(title);
            row.set_subtitle(&glib::markup_escape_text(value));
            row.set_subtitle_selectable(true);
            row.add_css_class("property");
            about.add(&row);
        };
        fact("Type", panel.kind);
        if let Some(category) = &panel.category {
            fact("Category", category);
        }
        fact(
            "Topic",
            panel.topic.as_deref().filter(|topic| !topic.is_empty()).unwrap_or("No topic"),
        );
        if panel.nsfw {
            fact("Age-Restricted", "Yes");
        }
        if panel.slowmode > 0 {
            fact("Slowmode", &format!("{} s between messages", panel.slowmode));
        }
        fact("Why You Can't View It", &panel.why);
        page.add(&about);

        for (title, description, list) in [
            (
                "Who Can View It",
                "Allowed by the channel's own settings. Administrators and the owner always can.",
                &panel.allowed,
            ),
            ("Who Can't", "Denied by the channel's own settings.", &panel.denied),
        ] {
            let group = adw::PreferencesGroup::new();
            group.set_title(title);
            group.set_description(Some(description));
            if list.is_empty() {
                let row = adw::ActionRow::new();
                row.set_title("No one named");
                row.add_css_class("dim-label");
                group.add(&row);
            }
            for viewer in list {
                let row = adw::ActionRow::new();
                row.set_title(&glib::markup_escape_text(&viewer.name));
                match viewer.color {
                    Some(color) => row.add_prefix(&crate::moderation::color_dot(color)),
                    None => row.add_prefix(&self.images.avatar(28, &viewer.name, viewer.avatar.as_deref())),
                }
                group.add(&row);
            }
            page.add(&group);
        }

        let toolbar = adw::ToolbarView::new();
        toolbar.add_top_bar(&adw::HeaderBar::new());
        toolbar.set_content(Some(&page));
        let dialog = adw::Dialog::new();
        dialog.set_title("Hidden Channel");
        dialog.set_content_width(480);
        dialog.set_content_height(640);
        dialog.set_child(Some(&toolbar));
        dialog.present(Some(&self.window));
    }
}

/// The lock on hidden channels.
pub(crate) fn lock_icon() -> &'static str {
    crate::widgets::first_icon(&["changes-prevent-symbolic", "system-lock-screen-symbolic"])
}

