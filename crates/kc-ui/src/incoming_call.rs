//! Someone is calling us. On the account on show that is a card over the top
//! of the window, with Decline and Accept; on another account it is a banner
//! there, which says whose call it is and switches to that account, where the
//! card takes its place. Both ring until the call is answered, declined or
//! given up. Neither ever takes the keyboard: as a dialog with Accept focused,
//! it had whoever was typing join the call.

use std::rc::Rc;

use gtk::prelude::*;
use kc_core::Snowflake;
use kc_http::cdn;

use crate::session::AccountId;
use crate::shell::AppState;

/// How far down the window the first one is, and how far apart they are.
const TOP: i32 = 48;
const GAP: i32 = 12;

/// A call that rings us.
pub(crate) struct IncomingCall {
    pub account: AccountId,
    pub channel: Snowflake,
    pub popover: gtk::Popover,
    /// For another account than the one on show.
    pub banner: bool,
    /// That account is on Do Not Disturb.
    silent: bool,
}

/// Who calls: a DM shows the other person; a group DM shows itself.
struct Caller {
    name: String,
    picture: Option<String>,
    group: bool,
}

/// What a banner says: who calls, and which account.
fn banner_text(caller: &str, group: bool, account: &str) -> (String, String) {
    let who = if group { format!("Incoming Call in {caller}") } else { format!("Incoming Call from {caller}") };
    (who, format!("On your account {account}"))
}

/// An account by its name, and its user name where that is another.
fn full_name(name: &str, username: Option<&str>) -> String {
    match username.filter(|username| !username.eq_ignore_ascii_case(name)) {
        Some(username) => format!("{name} (@{username})"),
        None => name.to_owned(),
    }
}

impl AppState {
    fn caller(&self, account: AccountId, channel_id: Snowflake) -> Option<Caller> {
        self.store_of(account)?.read(|state| {
            let channel = state.channels.get(&channel_id)?;
            let solo = channel
                .recipients
                .as_ref()
                .filter(|recipients| recipients.len() == 1)
                .and_then(|recipients| recipients.first());
            Some(match solo {
                Some(user) => Caller {
                    name: state.display_name(None, user),
                    picture: Some(cdn::user_avatar(user.id, user.avatar.as_deref(), 160)),
                    group: false,
                },
                None => Caller {
                    name: channel.display_name(),
                    picture: channel.icon.as_deref().map(|hash| cdn::channel_icon(channel_id, hash, 160)),
                    group: true,
                },
            })
        })
    }

    /// The name of an account as its banner gives it.
    pub(crate) fn full_account_name(&self, account: AccountId) -> String {
        let known = self
            .model
            .borrow()
            .sessions
            .get(&account)
            .map(|session| (session.account.clone(), session.user.as_ref().map(|user| user.username.clone())));
        known.map_or_else(
            || "another account".to_owned(),
            |(account, username)| full_name(&self.account_name(&account), username.as_deref()),
        )
    }

    /// Shows that `account` is called in `channel_id`, and rings.
    pub(crate) fn show_incoming_call(self: &Rc<Self>, account: AccountId, channel_id: Snowflake) {
        let known = |call: &IncomingCall| call.account == account && call.channel == channel_id;
        if self.incoming_calls.borrow().iter().any(known) {
            return;
        }
        let Some(caller) = self.caller(account, channel_id) else { return };
        let silent = self
            .store_of(account)
            .is_some_and(|store| store.read(|state| state.status.as_deref() == Some("dnd")));
        let banner = self.model.borrow().active != Some(account);
        // Not autohide: that is what takes the keyboard (and a click
        // elsewhere would close it). A popover is above dialogs too.
        let popover = gtk::Popover::new();
        popover.set_autohide(false);
        popover.set_has_arrow(false);
        popover.set_position(gtk::PositionType::Bottom);
        popover.set_child(Some(&if banner {
            self.call_banner(account, channel_id, &caller)
        } else {
            self.call_card(account, channel_id, &caller)
        }));
        popover.set_parent(&self.window);
        {
            let mut calls = self.incoming_calls.borrow_mut();
            // The card before the banners.
            let at = if banner { calls.len() } else { 0 };
            calls.insert(at, IncomingCall { account, channel: channel_id, popover: popover.clone(), banner, silent });
        }
        self.place_incoming_calls();
        popover.popup();
        self.ring_for_calls();
    }

    /// The card: who is calling, Decline and Accept.
    fn call_card(self: &Rc<Self>, account: AccountId, channel_id: Snowflake, caller: &Caller) -> gtk::Widget {
        let card = gtk::Box::new(gtk::Orientation::Vertical, 6);
        card.set_size_request(260, -1);
        card.set_margin_top(20);
        card.set_margin_bottom(24);
        card.set_margin_start(24);
        card.set_margin_end(24);
        let avatar = self.images.avatar(96, &caller.name, caller.picture.as_deref());
        avatar.add_css_class("kc-ringing");
        avatar.set_halign(gtk::Align::Center);
        avatar.set_margin_bottom(10);
        card.append(&avatar);
        let title = gtk::Label::new(Some(&caller.name));
        title.add_css_class("title-3");
        title.set_wrap(true);
        title.set_justify(gtk::Justification::Center);
        card.append(&title);
        let subtitle = gtk::Label::new(Some("Incoming Call…"));
        subtitle.add_css_class("dim-label");
        card.append(&subtitle);

        let decline = gtk::Button::from_icon_name("call-stop-symbolic");
        decline.add_css_class("kc-call-decline");
        decline.set_tooltip_text(Some("Decline"));
        let accept = gtk::Button::from_icon_name("call-start-symbolic");
        accept.add_css_class("kc-call-accept");
        accept.set_tooltip_text(Some("Accept"));
        let buttons = gtk::Box::new(gtk::Orientation::Horizontal, 16);
        buttons.set_halign(gtk::Align::Center);
        buttons.set_margin_top(18);
        buttons.append(&decline);
        buttons.append(&accept);
        card.append(&buttons);
        let hide = self.hide_call_button(account, channel_id);
        hide.set_halign(gtk::Align::End);
        hide.set_valign(gtk::Align::Start);
        for button in [&decline, &accept] {
            // Only a click answers.
            button.set_focusable(false);
        }
        let layers = gtk::Overlay::new();
        layers.set_child(Some(&card));
        layers.add_overlay(&hide);

        let app = self.clone();
        decline.connect_clicked(move |_| {
            app.dismiss_incoming_call(account, channel_id);
            let Some((_, http, _)) = app.active() else {
                return;
            };
            let me = app
                .with_session(|session| session.user.as_ref().map(|user| user.id))
                .flatten();
            app.spawn(
                async move {
                    let me: Vec<Snowflake> = me.into_iter().collect();
                    http.stop_ringing(channel_id, Some(&me)).await
                },
                |app, result| {
                    if let Err(error) = result {
                        app.set_status(&format!("Could not decline: {error}"));
                    }
                },
            );
        });
        let app = self.clone();
        accept.connect_clicked(move |_| {
            app.dismiss_incoming_call(account, channel_id);
            let channel = app
                .with_session(|session| {
                    session
                        .store
                        .read(|state| state.channels.get(&channel_id).cloned())
                })
                .flatten();
            if let Some(channel) = channel {
                app.open_channel(channel.clone());
                // Answering never rings, even if the caller just hung up.
                app.enter_call(&channel, false);
            }
        });
        layers.upcast()
    }

    /// The banner: who is calling which account, and a way there.
    fn call_banner(self: &Rc<Self>, account: AccountId, channel_id: Snowflake, caller: &Caller) -> gtk::Widget {
        let (who, whose) = banner_text(&caller.name, caller.group, &self.full_account_name(account));
        let row = gtk::Box::new(gtk::Orientation::Horizontal, 14);
        row.set_margin_top(8);
        row.set_margin_bottom(8);
        row.set_margin_start(12);
        row.set_margin_end(6);
        let avatar = self.images.avatar(40, &caller.name, caller.picture.as_deref());
        avatar.add_css_class("kc-ringing");
        avatar.add_css_class("kc-ringing-small");
        avatar.set_valign(gtk::Align::Center);
        row.append(&avatar);
        let texts = gtk::Box::new(gtk::Orientation::Vertical, 2);
        texts.set_valign(gtk::Align::Center);
        texts.set_hexpand(true);
        for (text, class) in [(&who, "heading"), (&whose, "dim-label")] {
            let label = gtk::Label::new(Some(text));
            label.add_css_class(class);
            label.set_xalign(0.0);
            label.set_ellipsize(gtk::pango::EllipsizeMode::End);
            label.set_max_width_chars(44);
            label.set_tooltip_text(Some(text));
            texts.append(&label);
        }
        row.append(&texts);
        let switch = gtk::Button::with_label("Switch to Account");
        switch.add_css_class("suggested-action");
        switch.add_css_class("pill");
        switch.add_css_class("kc-call-switch");
        switch.set_valign(gtk::Align::Center);
        switch.set_focusable(false);
        // The card takes the banner's place there: see `move_incoming_calls`.
        let app = self.clone();
        switch.connect_clicked(move |_| app.switch_account(account));
        row.append(&switch);
        let hide = self.hide_call_button(account, channel_id);
        hide.set_valign(gtk::Align::Center);
        row.append(&hide);
        row.upcast()
    }

    fn hide_call_button(self: &Rc<Self>, account: AccountId, channel_id: Snowflake) -> gtk::Button {
        let hide = gtk::Button::from_icon_name("window-close-symbolic");
        hide.set_tooltip_text(Some("Hide without answering"));
        hide.add_css_class("flat");
        hide.add_css_class("circular");
        hide.set_focusable(false);
        let app = self.clone();
        hide.connect_clicked(move |_| app.dismiss_incoming_call(account, channel_id));
        hide
    }

    /// One below the other, in the middle.
    fn place_incoming_calls(&self) {
        let (mut y, middle) = (TOP, self.window.width() / 2);
        for call in self.incoming_calls.borrow().iter() {
            call.popover.set_pointing_to(Some(&gtk::gdk::Rectangle::new(middle, y, 1, 1)));
            // (It has no size itself before it is up, what is in it does.)
            y += call.popover.child().map_or(0, |child| child.measure(gtk::Orientation::Vertical, -1).1) + GAP;
        }
    }

    /// The window is back, from the tray for one: its popovers went with it
    /// and do not return by themselves, while the calls ring on.
    fn raise_incoming_calls(&self) {
        let calls: Vec<gtk::Popover> = self.incoming_calls.borrow().iter().map(|call| call.popover.clone()).collect();
        for popover in calls.iter().filter(|popover| !popover.is_mapped()) {
            popover.set_visible(false);
            popover.popup();
        }
        self.place_incoming_calls();
    }

    /// Has the cards come back with the window.
    pub(crate) fn keep_incoming_calls(self: &Rc<Self>) {
        let app = Rc::downgrade(self);
        self.window.connect_map(move |_| {
            let app = app.clone();
            gtk::glib::idle_add_local_once(move || {
                if let Some(app) = app.upgrade() {
                    app.raise_incoming_calls();
                }
            });
        });
    }

    /// Rings while a call shows that may be heard.
    fn ring_for_calls(self: &Rc<Self>) {
        let heard = self.incoming_calls.borrow().iter().find(|call| !call.silent).map(|call| call.channel);
        match heard {
            Some(channel) => self.start_ring(channel, false),
            None => self.stop_ring(false),
        }
    }

    /// Another account is on show: the calls on it get a card, those of the
    /// one before a banner. They ring on.
    pub(crate) fn move_incoming_calls(self: &Rc<Self>) {
        let (active, mut moved) = (self.model.borrow().active, Vec::new());
        self.incoming_calls.borrow_mut().retain(|call| {
            let stays = call.banner == (active != Some(call.account));
            if !stays {
                take_down(&call.popover);
                moved.push((call.account, call.channel));
            }
            stays
        });
        for (account, channel) in moved {
            self.show_incoming_call(account, channel);
        }
    }

    /// Takes the card or banner of a call away, if it shows.
    pub(crate) fn dismiss_incoming_call(self: &Rc<Self>, account: AccountId, channel_id: Snowflake) {
        self.withdraw_call_notification(channel_id);
        self.drop_incoming_calls(|call| call.account == account && call.channel == channel_id);
    }

    /// `account` is logged out.
    pub(crate) fn forget_incoming_calls(self: &Rc<Self>, account: AccountId) {
        self.drop_incoming_calls(|call| call.account == account);
    }

    fn drop_incoming_calls(self: &Rc<Self>, which: impl Fn(&IncomingCall) -> bool) {
        let over: Vec<IncomingCall> = self.incoming_calls.borrow_mut().extract_if(.., |call| which(call)).collect();
        for call in &over {
            take_down(&call.popover);
        }
        if !over.is_empty() {
            self.place_incoming_calls();
        }
        self.ring_for_calls();
    }
}

/// Closes a card or banner for good, after its button's click has run.
fn take_down(popover: &gtk::Popover) {
    popover.popdown();
    let popover = popover.clone();
    gtk::glib::idle_add_local_once(move || popover.unparent());
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_banner_says_who_calls_which_account() {
        let account = full_name("Kai", Some("kai_two"));
        assert_eq!(account, "Kai (@kai_two)");
        assert_eq!(full_name("ada", Some("ada")), "ada", "not twice");
        assert_eq!(full_name("Ada", None), "Ada");
        let (who, whose) = banner_text("Grace", false, &account);
        assert_eq!((who.as_str(), whose.as_str()), ("Incoming Call from Grace", "On your account Kai (@kai_two)"));
        assert_eq!(banner_text("Weekend Plans", true, "Ada").0, "Incoming Call in Weekend Plans");
    }
}
