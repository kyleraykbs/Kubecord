//! Whom to ring in a group's call: everyone who is not in it, or the ones
//! ticked. Discord lets only friends be rung one by one.

use std::cell::RefCell;
use std::rc::Rc;

use gtk::prelude::*;
use kc_core::Snowflake;
use kc_http::cdn;
use kc_state::RingAction;
use libadwaita as adw;
use libadwaita::prelude::*;

use crate::shell::AppState;

impl AppState {
    pub(crate) fn ring_dialog(self: &Rc<Self>, channel_id: Snowflake) {
        let Some((title, others)) = self
            .with_session(|session| {
                session.store.read(|state| {
                    let channel = state.channels.get(&channel_id)?;
                    let here: Vec<Snowflake> = state.in_dm_call(channel_id).collect();
                    let mut others: Vec<_> = channel
                        .recipients
                        .iter()
                        .flatten()
                        .filter(|user| !here.contains(&user.id))
                        .map(|user| {
                            let user = state.users.get(&user.id).unwrap_or(user);
                            (
                                user.id,
                                state.display_name(None, user),
                                cdn::user_avatar(user.id, user.avatar.as_deref(), 64),
                                state.ring_action(channel_id, user.id) == Some(RingAction::Ring),
                            )
                        })
                        .collect();
                    others.sort_by_key(|(_, name, _, can)| (!can, name.to_lowercase()));
                    Some((state.channel_title(channel), others))
                })
            })
            .flatten()
        else {
            return;
        };

        let dialog = adw::Dialog::new();
        dialog.set_title("Ring");
        dialog.set_content_width(400);
        let header = adw::HeaderBar::new();
        header.set_title_widget(Some(&adw::WindowTitle::new("Ring", &title)));
        let body = gtk::Box::new(gtk::Orientation::Vertical, 12);
        body.set_margin_top(6);
        body.set_margin_bottom(16);
        body.set_margin_start(16);
        body.set_margin_end(16);

        let list = crate::widgets::card_list();
        list.set_valign(gtk::Align::Start);
        let picked: Rc<RefCell<Vec<Snowflake>>> = Rc::default();
        let selected = gtk::Button::with_label("Ring Selected");
        selected.set_sensitive(false);
        for (id, name, avatar, can) in others {
            let row = adw::ActionRow::new();
            row.set_use_markup(false);
            row.set_title(&name);
            row.add_prefix(&self.images.avatar(32, &name, Some(&avatar)));
            if can {
                let check = gtk::CheckButton::new();
                check.set_valign(gtk::Align::Center);
                row.add_suffix(&check);
                row.set_activatable_widget(Some(&check));
                let (picked, selected) = (picked.clone(), selected.clone());
                check.connect_toggled(move |check| {
                    let mut picked = picked.borrow_mut();
                    picked.retain(|other| *other != id);
                    if check.is_active() {
                        picked.push(id);
                    }
                    selected.set_sensitive(!picked.is_empty());
                });
            } else {
                row.set_subtitle("Only friends can be rung one by one");
                row.set_sensitive(false);
            }
            list.append(&row);
        }
        let scroll = gtk::ScrolledWindow::new();
        crate::smooth_scroll::attach(&scroll);
        scroll.set_policy(gtk::PolicyType::Never, gtk::PolicyType::Automatic);
        scroll.set_propagate_natural_height(true);
        scroll.set_max_content_height(360);
        scroll.set_child(Some(&list));
        body.append(&scroll);

        let everyone = gtk::Button::with_label("Ring Everyone");
        everyone.add_css_class("suggested-action");
        let buttons = gtk::Box::new(gtk::Orientation::Horizontal, 8);
        buttons.set_homogeneous(true);
        for button in [&selected, &everyone] {
            button.add_css_class("pill");
            buttons.append(button);
        }
        body.append(&buttons);

        let app = Rc::downgrade(self);
        let open = dialog.downgrade();
        selected.connect_clicked(move |_| {
            if let Some(open) = open.upgrade() {
                open.close();
            }
            let Some(app) = app.upgrade() else { return };
            for id in picked.take() {
                app.ring_person(channel_id, id, RingAction::Ring);
            }
        });
        let app = Rc::downgrade(self);
        let open = dialog.downgrade();
        everyone.connect_clicked(move |_| {
            if let Some(open) = open.upgrade() {
                open.close();
            }
            if let Some(app) = app.upgrade() {
                app.ring_everyone(channel_id);
            }
        });

        let view = adw::ToolbarView::new();
        view.add_top_bar(&header);
        view.set_content(Some(&body));
        dialog.set_child(Some(&view));
        dialog.present(Some(&self.window));
    }
}
