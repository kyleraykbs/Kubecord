//! Settings → Features → Permissions Viewer: what a member may do in a
//! server, or in one channel, permission by permission, and which roles and
//! channel overwrites decide each. Everything comes from the store (the
//! roles and overwrites Discord sent); nothing is asked of Discord.

use std::rc::Rc;

use gtk::glib;
use gtk::prelude::*;
use libadwaita as adw;
use libadwaita::prelude::*;

use kc_app::permissions::{Row, view};
use kc_core::Snowflake;

use crate::shell::AppState;

impl AppState {
    /// Whether Settings → Features → Permissions Viewer is on.
    pub(crate) fn permissions_viewer(&self) -> bool {
        self.capture.borrow().permissions_viewer
    }

    /// Shows what `user` may do in `guild`, or in `channel` (one of its
    /// channels or categories) when given.
    pub(crate) fn show_permissions(
        self: &Rc<Self>,
        guild: Snowflake,
        user: Snowflake,
        channel: Option<Snowflake>,
    ) {
        let view = self
            .with_session(|session| session.store.read(|state| view(state, guild, user, channel)))
            .flatten();
        let Some(view) = view else {
            self.set_status("Nothing is known yet of their roles here");
            return;
        };

        let page = adw::PreferencesPage::new();
        if let Some(note) = &view.note {
            let group = adw::PreferencesGroup::new();
            let label = gtk::Label::new(Some(note));
            label.set_wrap(true);
            label.set_xalign(0.0);
            label.add_css_class("kc-permissions-note");
            group.add(&label);
            page.add(&group);
        }
        for (title, rows) in &view.groups {
            let group = adw::PreferencesGroup::new();
            group.set_title(title);
            for row in rows {
                group.add(&permission_row(row));
            }
            page.add(&group);
        }

        let header = adw::HeaderBar::new();
        header.set_title_widget(Some(&adw::WindowTitle::new(
            &view.who,
            &format!("in {}", view.place),
        )));
        let toolbar = adw::ToolbarView::new();
        toolbar.add_top_bar(&header);
        toolbar.set_content(Some(&page));
        let dialog = adw::Dialog::new();
        dialog.set_title("Permissions");
        dialog.set_content_width(560);
        dialog.set_content_height(680);
        dialog.set_child(Some(&toolbar));
        dialog.present(Some(&self.window));
    }
}

fn permission_row(row: &Row) -> adw::ActionRow {
    let item = adw::ActionRow::new();
    item.set_title(row.name);
    item.set_subtitle(&glib::markup_escape_text(&row.why));
    item.set_tooltip_text(Some(row.description));
    let (icon, class, said) = if row.allowed {
        ("object-select-symbolic", "success", "Allowed")
    } else {
        ("window-close-symbolic", "error", "Denied")
    };
    let mark = gtk::Image::from_icon_name(icon);
    mark.add_css_class(class);
    mark.set_tooltip_text(Some(said));
    mark.update_property(&[gtk::accessible::Property::Label(said)]);
    item.add_prefix(&mark);
    item
}

