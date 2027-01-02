//! How much room the call gets: over the chat, in a window of its own, or
//! filling the screen.
//!
//! Over the chat, the messages behind it are not read: they stay unread,
//! notify as those of any channel you are not looking at, and are counted
//! next to the arrow that brings the chat back.
//!
//! There is one call page. In its own window it is that same page, moved, so
//! it stays with its call while other channels are read here.

use std::rc::Rc;

use gtk::prelude::*;
use kc_core::Snowflake;

use crate::session::AccountId;
use crate::shell::AppState;
use crate::voice::{is_voice_only, CallLayout};

/// The call page's own window.
pub(crate) struct CallWindow {
    window: gtk::Window,
    account: AccountId,
    channel: Snowflake,
    /// Opened to fill the screen: leaving full screen closes it.
    for_full_screen: bool,
}

/// What stands where the call was, while it is in its own window.
pub(crate) fn away_page() -> (libadwaita::StatusPage, gtk::Button) {
    let page = libadwaita::StatusPage::new();
    page.set_icon_name(Some("call-start-symbolic"));
    page.set_title("The Call Is in Its Own Window");
    let back = gtk::Button::with_label("Bring It Back");
    back.add_css_class("pill");
    back.set_halign(gtk::Align::Center);
    page.set_child(Some(&back));
    page.set_vexpand(true);
    page.set_visible(false);
    (page, back)
}

impl AppState {
    pub(crate) fn connect_call_page(self: &Rc<Self>) {
        let app = Rc::downgrade(self);
        self.call_bar.expand.connect_clicked(move |_| {
            if let Some(app) = app.upgrade() {
                app.toggle_call_over_chat();
            }
        });
        let app = Rc::downgrade(self);
        self.call_bar.pop_out.connect_clicked(move |_| {
            let Some(app) = app.upgrade() else { return };
            if app.call_window.borrow().is_some() {
                app.put_call_back();
                app.render_messages();
            } else {
                app.move_call_out(false);
            }
        });
        let app = Rc::downgrade(self);
        self.call_bar.full_screen.connect_clicked(move |_| {
            let Some(app) = app.upgrade() else { return };
            let window = app.call_window.borrow().as_ref().map(|call| call.window.clone());
            match window {
                Some(window) => window.set_fullscreened(!window.is_fullscreen()),
                None => app.move_call_out(true),
            }
        });
        let app = Rc::downgrade(self);
        self.call_away_back.connect_clicked(move |_| {
            if let Some(app) = app.upgrade() {
                app.put_call_back();
                app.render_messages();
            }
        });
    }

    fn selected(&self) -> Option<Snowflake> {
        self.with_session(|session| session.selected_channel).flatten()
    }

    fn is_voice_channel(&self, channel: Snowflake) -> bool {
        self.with_session(|session| {
            session.store.read(|state| state.channels.get(&channel).is_some_and(is_voice_only))
        })
        .unwrap_or(false)
    }

    // -- over the chat ---------------------------------------------------

    /// Whether the call hides this channel's chat, on the account on show.
    pub(crate) fn call_over_chat(&self, channel: Snowflake) -> bool {
        self.model
            .borrow()
            .active
            .is_some_and(|account| self.calls_over_chat.borrow().contains_key(&(account, channel)))
    }

    /// The arrow: the call over the chat, or the chat back.
    pub(crate) fn toggle_call_over_chat(self: &Rc<Self>) {
        let (Some(account), Some(channel)) = (self.model.borrow().active, self.selected()) else {
            return;
        };
        // A voice channel's chat has a button of its own, which does it all.
        if self.is_voice_channel(channel) {
            self.side_chat_toggle.set_active(!self.side_chat.get());
            return;
        }
        let over = self.calls_over_chat.borrow_mut().remove(&(account, channel)).is_none();
        if over {
            self.calls_over_chat.borrow_mut().insert((account, channel), 0);
        }
        self.chat.borrow_mut().channel = None;
        self.render_messages();
        if !over {
            self.ack_channel(channel);
            self.composer.grab_focus();
        }
    }

    /// Someone else's message arrived: counted, if a call hides it.
    pub(crate) fn count_behind_call(&self, account: AccountId, channel: Snowflake, message: Snowflake) {
        if !self.calls_over_chat.borrow().contains_key(&(account, channel)) {
            return;
        }
        let own = self.model.borrow().sessions.get(&account).is_some_and(|session| {
            session.store.read(|state| {
                state
                    .messages
                    .get(&channel)
                    .and_then(|messages| messages.get(message))
                    .is_some_and(|message| Some(message.author.id) == state.my_id())
            })
        });
        if own {
            return;
        }
        if let Some(count) = self.calls_over_chat.borrow_mut().get_mut(&(account, channel)) {
            *count += 1;
        }
        self.show_call_room();
    }

    /// Calls that are over: the next one there starts above its chat again.
    pub(crate) fn forget_ended_calls(&self) {
        if self.calls_over_chat.borrow().is_empty() {
            return;
        }
        let model = self.model.borrow();
        self.calls_over_chat.borrow_mut().retain(|(account, channel), _| {
            model.sessions.get(account).is_some_and(|session| {
                session.voice.as_ref().is_some_and(|voice| voice.channel_id == *channel)
                    || session
                        .store
                        .read(|state| state.voice_states.values().any(|voice| voice.channel_id == Some(*channel)))
            })
        });
    }

    /// The arrow, its number and the window buttons, for the call on show.
    pub(crate) fn show_call_room(&self) {
        let away = self.call_window.borrow().as_ref().map(|call| call.window.is_fullscreen());
        let (Some(account), Some(channel)) = (self.model.borrow().active, self.selected()) else {
            self.call_bar.show_room(None, 0, away);
            return;
        };
        let voice = self.is_voice_channel(channel);
        if voice {
            // Its chat counts too, while it is hidden.
            if self.side_chat.get() {
                self.calls_over_chat.borrow_mut().remove(&(account, channel));
            } else {
                self.calls_over_chat.borrow_mut().entry((account, channel)).or_insert(0);
            }
        }
        let count = self.calls_over_chat.borrow().get(&(account, channel)).copied();
        self.call_bar
            .show_room(away.is_none().then_some(count.is_some()), count.unwrap_or(0), away);
    }

    // -- a window of its own ----------------------------------------------

    /// The channel whose call is in its own window.
    pub(crate) fn call_away(&self) -> Option<Snowflake> {
        self.call_window.borrow().as_ref().map(|call| call.channel)
    }

    pub(crate) fn demo_call_window(&self) -> Option<gtk::Window> {
        self.call_window.borrow().as_ref().map(|call| call.window.clone())
    }

    /// Moves the call page on show into its own window.
    pub(crate) fn move_call_out(self: &Rc<Self>, full_screen: bool) {
        let (Some(account), Some(channel)) = (self.model.borrow().active, self.selected()) else {
            return;
        };
        if self.call_window.borrow().is_some() {
            return;
        }
        let title = self
            .with_session(|session| {
                session
                    .store
                    .read(|state| state.channels.get(&channel).map(|channel| state.channel_title(channel)))
            })
            .flatten()
            .unwrap_or_default();
        let window = gtk::Window::builder()
            .title(format!("Call: {title}"))
            .default_width(1100)
            .default_height(700)
            .build();
        window.add_css_class("kc-call-window");
        window.set_application(self.window.application().as_ref());
        crate::platform::opens_over(&window, &self.window);
        self.call_split.set_start_child(Some(&self.call_away));
        window.set_child(Some(&self.call_bar.overlay));

        let keys = gtk::EventControllerKey::new();
        let target = window.downgrade();
        keys.connect_key_pressed(move |_, key, _, _| {
            let Some(window) = target.upgrade() else {
                return gtk::glib::Propagation::Proceed;
            };
            match key {
                gtk::gdk::Key::F11 => window.set_fullscreened(!window.is_fullscreen()),
                gtk::gdk::Key::Escape if window.is_fullscreen() => window.set_fullscreened(false),
                _ => return gtk::glib::Propagation::Proceed,
            }
            gtk::glib::Propagation::Stop
        });
        window.add_controller(keys);
        let app = Rc::downgrade(self);
        window.connect_fullscreened_notify(move |window| {
            let Some(app) = app.upgrade() else { return };
            let back = !window.is_fullscreen()
                && app.call_window.borrow().as_ref().is_some_and(|call| call.for_full_screen);
            if back {
                // Not from within the window's own change.
                gtk::glib::idle_add_local_once(move || {
                    app.put_call_back();
                    app.render_messages();
                });
            } else {
                app.show_call_room();
            }
        });
        let app = Rc::downgrade(self);
        window.connect_close_request(move |_| {
            if let Some(app) = app.upgrade()
                && app.call_window.borrow().is_some()
            {
                app.put_call_back();
                app.render_messages();
            }
            gtk::glib::Propagation::Proceed
        });
        *self.call_window.borrow_mut() = Some(CallWindow {
            window: window.clone(),
            account,
            channel,
            for_full_screen: full_screen,
        });
        if full_screen {
            crate::platform::fill_screen_of(&window, &self.window);
        }
        window.present();
        self.render_messages();
        self.refresh_voice_view();
    }

    /// Takes the call page back from its window, which closes. What the
    /// page then shows is the caller's to draw.
    pub(crate) fn put_call_back(&self) {
        let Some(call) = self.call_window.borrow_mut().take() else {
            return;
        };
        call.window.set_child(gtk::Widget::NONE);
        self.call_split.set_start_child(Some(&self.call_bar.overlay));
        self.call_away.set_visible(false);
        // Once whatever asked for it (a click in it, its own closing) is over.
        call.window.set_visible(false);
        let window = call.window;
        gtk::glib::idle_add_local_once(move || window.destroy());
        self.show_call_room();
    }

    /// Puts the call back when its window has nothing to show any more: you
    /// left it, or another account is on show.
    pub(crate) fn check_call_window(&self) {
        let Some((account, channel)) = self.call_window.borrow().as_ref().map(|call| (call.account, call.channel))
        else {
            return;
        };
        let here = self.voice_demo.borrow().is_some() || self.in_call_of(channel);
        if self.model.borrow().active != Some(account) || !here {
            self.put_call_back();
        }
    }

    /// The layout for `channel`, given what a DM's or voice channel's call
    /// would have here.
    pub(crate) fn call_room(&self, channel: Snowflake, layout: CallLayout) -> CallLayout {
        match layout {
            // The one call page is elsewhere: just the chat.
            CallLayout::WithChat if self.call_window.borrow().is_some() => CallLayout::Hidden,
            CallLayout::WithChat if self.call_over_chat(channel) => CallLayout::Only,
            layout => layout,
        }
    }
}
