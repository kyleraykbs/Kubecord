//! The right-click user context menu, shared by the member list, voice
//! tiles, sidebar voice rows and message authors. Built fresh on each click
//! so it reflects the current relationship, voice and video state.

use std::rc::Rc;

use gtk::gdk;
use gtk::prelude::*;
use libadwaita as adw;
use libadwaita::prelude::*;

use kc_core::Snowflake;
use kc_state::{Relationship, RingAction};

use crate::session::Command;
use crate::shell::AppState;
use crate::widgets::label;

/// What a menu item does when chosen.
pub(crate) type MenuAction = Box<dyn Fn(&Rc<AppState>)>;

/// What the menu needs to know about a user to decide which items to show.
struct UserContext {
    is_me: bool,
    bot: bool,
    relationship: Option<u8>,
    guild: Option<Snowflake>,
    /// In a voice call together, so local volume/mute make sense.
    in_voice: bool,
    streaming: bool,
    watching: bool,
}

/// The icon an item gets, from what it does (the same action has the same
/// icon in every menu); `None` leaves an aligned gap.
fn menu_icon(text: &str) -> Option<&'static str> {
    let icons: &[&str] = match text {
        "Profile" => &["avatar-default-symbolic"],
        "Message" => &["chat-bubbles-text-symbolic", "mail-message-new-symbolic"],
        "Mention" => &["mail-reply-sender-symbolic"],
        "Start a Call" | "Ring" => &["call-start-symbolic"],
        "Stop Ringing" => &["call-stop-symbolic"],
        "Mark As Read" | "Mark Folder As Read" => &["kc-read-all-symbolic", "object-select-symbolic"],
        "Mute" | "Mute Server" | "Mute Channel" | "Mute Category" => &["kc-deafened-symbolic", "audio-volume-muted-symbolic"],
        "Unmute" | "Unmute Server" | "Unmute Channel" | "Unmute Category" => &["audio-volume-high-symbolic"],
        "Watch Stream" => &["video-display-symbolic"],
        "Full Screen" => &["view-fullscreen-symbolic"],
        "Exit Full Screen" => &["view-restore-symbolic"],
        "Stop Watching" => &["media-playback-stop-symbolic"],
        "Copy User ID" | "Copy Message ID" | "Copy Channel ID" | "Copy Server ID" | "Copy Text" | "Copy Link" | "Copy Selection"
        | "Copy Message Link" => {
            &["edit-copy-symbolic"]
        }
        "Copy Image" | "Copy GIF Frame" => &["edit-copy-symbolic"],
        "Select All" => &["edit-select-all-symbolic"],
        "Add Reaction" => &["face-smile-symbolic"],
        "Forward" => &["mail-forward-symbolic", "document-send-symbolic"],
        "Open Thread" | "Create Thread" => &["chat-bubbles-text-symbolic", "mail-message-new-symbolic"],
        "Open in Browser" | "Open Link" => &["web-browser-symbolic", "external-link-symbolic", "window-new-symbolic"],
        "Open File" => &["document-open-symbolic"],
        text if text.starts_with("Save ") => &["document-save-symbolic", "folder-download-symbolic"],
        "View Raw" => &["text-x-generic-symbolic", "document-properties-symbolic"],
        "Channel Details" => &["help-about-symbolic", "dialog-information-symbolic"],
        "Download" => &["folder-download-symbolic", "document-save-symbolic"],
        "Add Friend" | "Accept Friend Request" => &["contact-new-symbolic", "list-add-symbolic"],
        "Remove Friend" | "Cancel Friend Request" => &["list-remove-symbolic"],
        "Block" => &["action-unavailable-symbolic", "dialog-error-symbolic"],
        "Unblock" => &["object-select-symbolic"],
        "Remove From Group" => &["list-remove-symbolic"],
        "Folder Settings" | "Server Settings" => &["emblem-system-symbolic"],
        "Privacy Settings" => &["security-high-symbolic", "channel-secure-symbolic"],
        "Edit Server Profile" => &["avatar-default-symbolic"],
        text if text.starts_with("Copy Server") => &["edit-copy-symbolic"],
        "Mute Conversation" => &["kc-deafened-symbolic", "audio-volume-muted-symbolic"],
        "Unmute Conversation" => &["audio-volume-high-symbolic"],
        "Notification Settings" => &["preferences-system-notifications-symbolic", "emblem-system-symbolic"],
        "Add Friends to Group" | "Invite People" | "Invite to Speak" => &["kc-person-add-symbolic", "contact-new-symbolic"],
        "Create Channel" | "Create Category" | "Add Account…" => &["list-add-symbolic"],
        "Leave Group" | "Leave Server" => &["system-log-out-symbolic"],
        "Close DM" => &["window-close-symbolic"],
        "Ungroup Folder" => &["folder-symbolic"],
        "Reply" => &["mail-reply-sender-symbolic"],
        "Edit" | "Edit Message" | "Edit Channel" | "Edit Category" | "Rename Group" => &["document-edit-symbolic"],
        "Delete" | "Delete Message" | "Delete Channel" | "Delete Category" | "Remove from Log" | "Remove Edit History" => &["user-trash-symbolic"],
        "Pin" | "Pin Message" | "Unpin Message" | "Pin DM" | "Unpin DM" => &["view-pin-symbolic"],
        "Permissions" | "View Permissions" => &["security-high-symbolic", "channel-secure-symbolic", "dialog-password-symbolic"],
        text if text.starts_with("Pop ") && text.contains("Back In") => &["view-restore-symbolic"],
        text if text.starts_with("Pop Out") => &["window-new-symbolic"],
        text if text.starts_with("Enlarge") || text.starts_with("Focus") => &["view-fullscreen-symbolic"],
        text if text.starts_with("Kick") => &["system-log-out-symbolic"],
        text if text.starts_with("Ban") => &["action-unavailable-symbolic"],
        text if text.starts_with("Timeout") || text.starts_with("Time Out") => &["alarm-symbolic", "preferences-system-time-symbolic"],
        text if text.starts_with("Move") || text.starts_with("Disconnect") => &["go-jump-symbolic"],
        "Server Mute" => &["kc-mic-muted-symbolic", "microphone-sensitivity-muted-symbolic"],
        "Remove Server Mute" => &["audio-input-microphone-symbolic"],
        "Server Deafen" => &["kc-deafened-symbolic", "audio-volume-muted-symbolic"],
        "Remove Server Deafen" => &["audio-volume-high-symbolic"],
        text if text.contains("Nickname") => &["document-edit-symbolic"],
        text if text.contains("Roles") => &["system-users-symbolic"],
        _ => return None,
    };
    Some(crate::widgets::first_icon(icons))
}

/// One item of a context menu: a flat button with an icon and a
/// left-aligned label, red when it does something destructive.
pub(crate) fn menu_item(text: &str, danger: bool) -> gtk::Button {
    let button = gtk::Button::new();
    button.add_css_class("flat");
    button.add_css_class("kc-menu-item");
    let row = gtk::Box::new(gtk::Orientation::Horizontal, 10);
    let icon = match menu_icon(text) {
        Some(name) => gtk::Image::from_icon_name(name),
        None => gtk::Image::new(),
    };
    icon.set_pixel_size(16);
    icon.add_css_class("kc-menu-icon");
    row.append(&icon);
    let text_label = label(text, &[]);
    text_label.set_xalign(0.0);
    text_label.set_halign(gtk::Align::Start);
    text_label.set_hexpand(true);
    // A person's name may be in it, and then it decides how wide the menu is.
    // Rather a letter short than no menu: see `fit_menu`.
    text_label.set_ellipsize(gtk::pango::EllipsizeMode::End);
    row.append(&text_label);
    button.set_child(Some(&row));
    if danger {
        button.add_css_class("kc-danger");
    }
    button
}

/// A line between two groups of a menu.
pub(crate) fn separator() -> gtk::Separator {
    let line = gtk::Separator::new(gtk::Orientation::Horizontal);
    line.add_css_class("kc-menu-sep");
    line
}

/// No menu is made lower than this, however low its window is.
const LOWEST_MENU: i32 = 480;

/// Makes a menu for a right click at `at` in `window` fit there. It goes below
/// the pointer, or above it where there is no room; a long one may have room
/// for neither, and starts further up then. One longer than the window
/// scrolls. It never asks for more than there is: a desktop may put it where
/// next to nothing is left and give it only that, and GTK closes a menu at
/// once, before it is seen, when it gets less room than it needs.
fn fit_menu(popover: &gtk::Popover, at: (i32, i32), window: &glib::WeakRef<gtk::Widget>) {
    let Some(child) = popover.child() else { return };
    let scroller = child.downcast::<gtk::ScrolledWindow>().unwrap_or_else(|child| {
        popover.set_child(None::<&gtk::Widget>);
        let scroller = gtk::ScrolledWindow::new();
        scroller.set_hscrollbar_policy(gtk::PolicyType::Never);
        scroller.set_propagate_natural_width(true);
        scroller.set_propagate_natural_height(true);
        scroller.set_child(Some(&child));
        popover.set_child(Some(&scroller));
        scroller
    });
    let (x, mut y) = at;
    let room = window.upgrade().map_or(0, |window| window.height());
    // (Itself it has no size before it is shown, what is in it does.)
    let tall = |widget: &gtk::Widget| widget.measure(gtk::Orientation::Vertical, -1).1;
    let inside = popover.first_child().unwrap_or_else(|| scroller.clone().upcast());
    scroller.set_max_content_height(-1);
    let (all, most) = (tall(&inside), room.max(LOWEST_MENU));
    if all > most {
        let around = all - tall(scroller.upcast_ref());
        scroller.set_max_content_height((most - around).max(1));
    }
    let all = all.min(most);
    if y + all > room && all > y {
        y = (room - all).max(0);
    }
    popover.set_pointing_to(Some(&gdk::Rectangle::new(x, y, 1, 1)));
}

/// Writes down whether a menu that was asked for is really there: on one
/// desktop it did not come for some people, with nothing in the log.
fn note_menu(menu: Option<&gtk::Popover>) {
    let Some(menu) = menu else {
        tracing::info!("a right click on someone made no menu");
        return;
    };
    let asked = std::time::Instant::now();
    menu.connect_closed(move |_| tracing::info!(after_ms = asked.elapsed().as_millis() as u64, "the menu of someone closed"));
    let weak = menu.downgrade();
    glib::timeout_add_local_once(std::time::Duration::from_millis(250), move || {
        let menu = weak.upgrade();
        let shown = menu.as_ref().is_some_and(|menu| menu.is_mapped());
        let size = menu.map(|menu| (menu.width(), menu.height()));
        tracing::info!(shown, ?size, "a right click on someone");
    });
}

/// Writes down what a right click in `window` landed on, by kind only.
pub(crate) fn note_right_clicks(window: &impl IsA<gtk::Widget>) {
    let press = gtk::GestureClick::new();
    press.set_button(gdk::BUTTON_SECONDARY);
    press.set_propagation_phase(gtk::PropagationPhase::Capture);
    press.connect_pressed(|press, _, x, y| {
        let mut at = press.widget().and_then(|window| window.pick(x, y, gtk::PickFlags::DEFAULT));
        let mut path = Vec::new();
        while let Some(widget) = at.take_if(|_| path.len() < 6) {
            path.push(format!("{}.{}", widget.type_().name(), widget.css_classes().join(".")));
            at = widget.parent();
        }
        tracing::info!(on = path.join(" < "), "a right click");
    });
    window.add_controller(press);
}

impl AppState {
    /// Parents a popover to the window and points it at `(x, y)` given in
    /// `anchor`'s coordinates. The window outlives any sidebar or list
    /// rebuild, so a redraw can't orphan the menu mid-display and wedge the
    /// input grab (which froze the UI when a voice row was rebuilt under an
    /// open menu).
    pub(crate) fn anchor_popover(
        &self,
        popover: &gtk::Popover,
        anchor: &impl IsA<gtk::Widget>,
        x: f64,
        y: f64,
    ) {
        // Over the window it was clicked in: a popped-out video has its own.
        let parent: gtk::Widget = anchor
            .root()
            .and_downcast::<gtk::Window>()
            .unwrap_or_else(|| self.window.clone().upcast())
            .upcast();
        let (px, py) = anchor
            .compute_point(&parent, &gtk::graphene::Point::new(x as f32, y as f32))
            .map(|point| (point.x() as f64, point.y() as f64))
            .unwrap_or((x, y));
        popover.set_parent(&parent);
        popover.add_css_class("kc-popmenu");
        popover.set_has_arrow(false);
        popover.set_halign(gtk::Align::Start);
        popover.set_valign(gtk::Align::Start);
        // Placed anew once it is filled: most are filled after this.
        let (at, room) = ((px as i32, py as i32), parent.downgrade());
        fit_menu(popover, at, &room);
        popover.connect_child_notify(move |popover| fit_menu(popover, at, &room));
        popover.connect_closed(|popover| popover.unparent());
    }

    /// Attaches the right-click user menu to a widget standing for `user_id`.
    pub(crate) fn attach_user_menu(
        self: &Rc<Self>,
        widget: &impl IsA<gtk::Widget>,
        user_id: Snowflake,
    ) {
        self.attach_user_menu_in(widget, user_id, None);
    }

    /// Like [`Self::attach_user_menu`], for a one-to-one DM's row in the DM
    /// list: the web client reports what is done from that menu as
    /// `{"location":"DMUserContextMenu"}` (capture `09-relationships`), not
    /// `ContextMenu`.
    pub(crate) fn attach_dm_user_menu(
        self: &Rc<Self>,
        widget: &impl IsA<gtk::Widget>,
        user_id: Snowflake,
        channel_id: Snowflake,
    ) {
        self.attach_user_menu_at(widget, user_id, None, "DMUserContextMenu", Some(channel_id));
    }

    /// Like [`Self::attach_user_menu`], but acts on `guild` rather than the
    /// currently-selected one — for the Server Settings members list, whose
    /// non-modal dialog may name a different server than the one open.
    pub(crate) fn attach_user_menu_in(
        self: &Rc<Self>,
        widget: &impl IsA<gtk::Widget>,
        user_id: Snowflake,
        guild: Option<Snowflake>,
    ) {
        self.attach_user_menu_at(widget, user_id, guild, "ContextMenu", None);
    }

    fn attach_user_menu_at(
        self: &Rc<Self>,
        widget: &impl IsA<gtk::Widget>,
        user_id: Snowflake,
        guild: Option<Snowflake>,
        location: &'static str,
        dm: Option<Snowflake>,
    ) {
        let gesture = gtk::GestureClick::new();
        gesture.set_button(gdk::BUTTON_SECONDARY);
        let app = self.clone();
        let anchor = widget.clone().upcast::<gtk::Widget>().downgrade();
        gesture.connect_pressed(move |gesture, _, x, y| {
            gesture.set_state(gtk::EventSequenceState::Claimed);
            let menu = anchor.upgrade().and_then(|anchor| app.show_user_menu_at(user_id, &anchor, x, y, guild, location, dm));
            note_menu(menu.as_ref());
        });
        gesture.connect_cancel(|_, _| tracing::info!("the right click on someone was taken away"));
        widget.add_controller(gesture);
    }

    fn user_context(
        &self,
        account_user: Option<Snowflake>,
        user_id: Snowflake,
        guild_override: Option<Snowflake>,
    ) -> Option<UserContext> {
        self.with_session(|session| {
            let guild =
                guild_override.or_else(|| session.selected_guild.filter(|_| !session.dm_mode));
            let voice = session.voice.as_ref();
            let watching = voice.and_then(|voice| voice.watching) == Some(user_id);
            session.store.read(|state| {
                // Someone known only by id (a voice channel occupant whose
                // member Discord has not sent yet) still gets the menu;
                // `show_user_menu_at` asks for the member meanwhile.
                let user = state.users.get(&user_id);
                let in_voice = voice.is_some_and(|voice| {
                    state
                        .voice_states
                        .values()
                        .any(|vs| vs.channel_id == Some(voice.channel_id) && vs.user_id == user_id)
                });
                let streaming = state
                    .voice_states
                    .values()
                    .any(|vs| vs.user_id == user_id && vs.self_stream);
                Some(UserContext {
                    is_me: account_user == Some(user_id),
                    bot: user.is_some_and(|user| user.bot == Some(true)),
                    relationship: state.relationships.get(&user_id).map(|r| r.kind),
                    guild,
                    in_voice,
                    streaming,
                    watching,
                })
            })
        })
        .flatten()
    }

    /// Shows the user menu at `(x, y)` of `anchor`, and returns it.
    pub(crate) fn show_user_menu(
        self: &Rc<Self>,
        user_id: Snowflake,
        anchor: &gtk::Widget,
        x: f64,
        y: f64,
    ) -> Option<gtk::Popover> {
        self.show_user_menu_in(user_id, anchor, x, y, None)
    }

    /// The menu a one-to-one DM's row opens (see [`Self::attach_dm_user_menu`]).
    pub(crate) fn show_dm_user_menu(
        self: &Rc<Self>,
        user_id: Snowflake,
        anchor: &gtk::Widget,
        x: f64,
        y: f64,
        channel_id: Snowflake,
    ) -> Option<gtk::Popover> {
        self.show_user_menu_at(user_id, anchor, x, y, None, "DMUserContextMenu", Some(channel_id))
    }

    /// Like [`Self::show_user_menu`], but computes the menu against `guild`
    /// instead of the selected one (the Server Settings members list).
    pub(crate) fn show_user_menu_in(
        self: &Rc<Self>,
        user_id: Snowflake,
        anchor: &gtk::Widget,
        x: f64,
        y: f64,
        guild: Option<Snowflake>,
    ) -> Option<gtk::Popover> {
        self.show_user_menu_at(user_id, anchor, x, y, guild, "ContextMenu", None)
    }

    /// The user menu, with `location` the place the web client reports for
    /// the relationship changes made from it (`ContextMenu`, or
    /// `DMUserContextMenu` from a DM's row). A friend request sent from it
    /// is always `ContextMenu` (capture `09-relationships`). `dm`, the DM
    /// row's channel, adds "Mark As Read" while it has unread messages.
    #[allow(clippy::too_many_arguments)]
    fn show_user_menu_at(
        self: &Rc<Self>,
        user_id: Snowflake,
        anchor: &gtk::Widget,
        x: f64,
        y: f64,
        guild: Option<Snowflake>,
        location: &'static str,
        dm: Option<Snowflake>,
    ) -> Option<gtk::Popover> {
        let (account, _, _) = self.active()?;
        let account_user = self
            .with_session(|session| session.user.as_ref().map(|u| u.id))
            .flatten();
        let ctx = self.user_context(account_user, user_id, guild)?;
        // Not known yet: ask for the member, as the web client does, so
        // the next menu (and the voice list) has their name and roles.
        let unknown = self
            .with_session(|session| session.store.read(|state| !state.users.contains_key(&user_id)))
            .unwrap_or(false);
        if unknown
            && let Some(guild) = ctx.guild
            && let Some(gateway) = crate::session::gateway(account)
        {
            gateway.request_members(guild, &[user_id]);
        }

        let popover = gtk::Popover::new();
        self.anchor_popover(&popover, anchor, x, y);

        let menu = gtk::Box::new(gtk::Orientation::Vertical, 2);
        menu.add_css_class("kc-menu");

        // Builds a menu item that dismisses the popover, then acts.
        let add = {
            let popover = popover.clone();
            let menu = menu.clone();
            move |text: &str, danger: bool, action: MenuAction, app: &Rc<AppState>| {
                let button = menu_item(text, danger);
                let popover = popover.clone();
                let app = app.clone();
                button.connect_clicked(move |_| {
                    popover.popdown();
                    action(&app);
                });
                menu.append(&button);
            }
        };
        let separator = {
            let menu = menu.clone();
            move || {
                let line = gtk::Separator::new(gtk::Orientation::Horizontal);
                line.add_css_class("kc-menu-sep");
                menu.append(&line);
            }
        };

        if let Some(channel) = dm
            && self.channel_unread(channel)
        {
            add("Mark As Read", false, Box::new(move |app| app.ack_channel_now(channel)), self);
            if self.dm_pin_label(channel).is_none() {
                separator();
            }
        }
        // Pin DMs: the DM row's own pin.
        if let Some(channel) = dm
            && let Some(text) = self.dm_pin_label(channel)
        {
            add(text, false, Box::new(move |app| app.toggle_dm_pin(channel)), self);
            separator();
        }
        if let Some(channel) = dm {
            self.add_mute_item(&menu, crate::mutes::Muted::Channel(None, channel), "Conversation");
            separator();
        }
        // By the window, not by what was clicked: a card in a list is made
        // anew when its person's status changes, also while the menu is open.
        add(
            "Profile",
            false,
            Box::new(move |app| app.show_profile(user_id, app.window.upcast_ref())),
            self,
        );
        add(
            "Mention",
            false,
            Box::new(move |app| app.insert_composer_text(&format!("<@{user_id}> "))),
            self,
        );
        if !ctx.is_me {
            add(
                "Message",
                false,
                Box::new(move |app| app.open_dm_with(user_id)),
                self,
            );
            if !ctx.bot {
                add(
                    "Start a Call",
                    false,
                    Box::new(move |app| app.start_call_with(user_id)),
                    self,
                );
            }
        }

        // Their place in the call of the conversation the menu is in (not
        // from Server Settings, which names a server).
        let conversation = dm.or_else(|| {
            self.with_session(|session| session.selected_channel)
                .flatten()
                .filter(|_| guild.is_none())
        });
        if let Some(channel) = conversation
            && let Some(action) = self
                .with_session(|session| session.store.read(|state| state.ring_action(channel, user_id)))
                .flatten()
        {
            let text = match action {
                RingAction::Ring => "Ring",
                RingAction::StopRinging => "Stop Ringing",
            };
            add(text, false, Box::new(move |app| app.ring_person(channel, user_id, action)), self);
        }

        // -- the user commands apps offer here ------------------------------
        let apps = self.context_commands(kc_http::Command::USER);
        if !apps.is_empty() {
            separator();
            let heading = label("Apps", &["caption", "dim-label"]);
            heading.set_xalign(0.0);
            heading.set_margin_start(8);
            menu.append(&heading);
            for (command, _) in apps {
                let name = command.name.clone();
                add(
                    &name,
                    false,
                    Box::new(move |app| app.run_context_command(&command, user_id)),
                    self,
                );
            }
        }

        // -- voice: your own video preview ---------------------------------
        if ctx.in_voice && ctx.is_me {
            separator();
            let preview = gtk::CheckButton::with_label("Preview My Camera and Stream");
            preview.set_tooltip_text(Some(
                "Show your own video in the call. Turning it off saves work on a slow machine.",
            ));
            preview.set_active(self.capture.borrow().self_preview);
            let app = self.clone();
            preview.connect_toggled(move |check| app.set_self_preview(check.is_active()));
            menu.append(&preview);
        }

        // -- voice: local volume and mute --------------------------------
        if ctx.in_voice && !ctx.is_me {
            separator();
            menu.append(&self.volume_control(account, user_id));
            // A second slider for their shared stream's sound, while it is
            // being watched (their stream rides a separate mixer entry from
            // their voice).
            if ctx.streaming && ctx.watching {
                menu.append(&self.stream_volume_control(account, user_id));
            }
            menu.append(&self.soundboard_volume_control(user_id));
            let muted = self
                .user_volumes
                .borrow()
                .get(&user_id)
                .is_some_and(|volume| *volume <= 0.0);
            add(
                if muted { "Unmute" } else { "Mute" },
                false,
                Box::new(move |app| {
                    let volume = if muted { 1.0 } else { 0.0 };
                    app.set_user_volume(account, user_id, volume);
                }),
                self,
            );
        }

        // -- video -------------------------------------------------------
        if ctx.streaming && !ctx.watching && !ctx.is_me {
            add(
                "Watch Stream",
                false,
                Box::new(move |app| {
                    let _ = app
                        .cmd_tx
                        .try_send(Command::WatchStream { account, user_id });
                }),
                self,
            );
        }
        if ctx.watching && !ctx.is_me {
            add(
                "Stop Watching",
                false,
                Box::new(move |app| {
                    let _ = app.cmd_tx.try_send(Command::StopWatching { account });
                }),
                self,
            );
        }
        // Each picture arriving for them (their stream, their camera) can
        // be enlarged, or moved into a window of its own and back.
        for is_stream in [true, false] {
            let key = (account, user_id, is_stream);
            if !self.videos.borrow().contains_key(&key) {
                continue;
            }
            let what = if is_stream { "Stream" } else { "Camera" };
            if self.popouts.borrow().contains_key(&key) {
                add(
                    &format!("Pop {what} Back In"),
                    false,
                    Box::new(move |app| app.pop_in_video(key)),
                    self,
                );
                continue;
            }
            add(
                &format!("Focus {what}"),
                false,
                Box::new(move |app| app.set_focused_video(Some((user_id, is_stream)))),
                self,
            );
            let title = self
                .with_session(|session| {
                    session.store.read(|state| {
                        state
                            .users
                            .get(&user_id)
                            .map(|user| user.display_name().to_owned())
                    })
                })
                .flatten()
                .map(|name| format!("{name}'s {}", what.to_lowercase()))
                .unwrap_or_else(|| what.to_owned());
            add(
                &format!("Pop Out {what}"),
                false,
                Box::new(move |app| app.pop_out_video(key, &title)),
                self,
            );
        }

        // -- moderation: nickname, roles, voice, timeout, kick, ban ------
        if let Some(guild) = ctx.guild {
            self.add_moderation_items(&menu, &popover, guild, user_id, ctx.is_me);
        }

        // -- Permissions Viewer: in the open channel when the menu is in it
        // (not from Server Settings, which names a server and no channel).
        if let Some(server) = ctx.guild
            && self.permissions_viewer()
        {
            let channel = self
                .with_session(|session| {
                    let channel = session.selected_channel.filter(|_| guild.is_none())?;
                    let in_server = session
                        .store
                        .read(|state| state.channels.get(&channel).and_then(|open| open.guild_id))
                        == Some(server);
                    in_server.then_some(channel)
                })
                .flatten();
            separator();
            add(
                "Permissions",
                false,
                Box::new(move |app| app.show_permissions(server, user_id, channel)),
                self,
            );
        }

        // -- the open group DM, when the account owns it ------------------
        if !ctx.is_me
            && let Some(group) = self.owned_group_with(user_id)
        {
            separator();
            add(
                "Remove From Group",
                true,
                Box::new(move |app| app.remove_from_group(group, user_id)),
                self,
            );
        }

        // -- always ------------------------------------------------------
        separator();
        add(
            "Copy User ID",
            false,
            Box::new(move |app| app.window.clipboard().set_text(&user_id.to_string())),
            self,
        );
        if self.view_raw_on() {
            let guild = ctx.guild;
            add(
                "View Raw",
                false,
                Box::new(move |app| app.show_raw(crate::view_raw::RawTarget::User { user_id, guild })),
                self,
            );
        }

        // -- relationships -----------------------------------------------
        if !ctx.is_me && !ctx.bot {
            separator();
            let (text, add_friend) = match ctx.relationship {
                Some(Relationship::FRIEND) => ("Remove Friend", false),
                Some(Relationship::INCOMING_REQUEST) => ("Accept Friend Request", true),
                Some(Relationship::OUTGOING_REQUEST) => ("Cancel Friend Request", false),
                Some(Relationship::BLOCKED) => ("Unblock", false),
                _ => ("Add Friend", true),
            };
            let danger = matches!(text, "Remove Friend");
            add(
                text,
                danger,
                Box::new(move |app| {
                    if add_friend {
                        app.befriend_user(user_id);
                    } else {
                        app.remove_relationship(user_id, location);
                    }
                }),
                self,
            );
            if ctx.relationship != Some(Relationship::BLOCKED) {
                add(
                    "Block",
                    true,
                    Box::new(move |app| app.block_user(user_id, location)),
                    self,
                );
            }
        }

        popover.set_child(Some(&menu));
        popover.popup();
        Some(popover)
    }

    /// The right-click menu of someone's stream (its tile): only what
    /// concerns the stream. Watching it: its volume and Stop Watching; not:
    /// Watch Stream; its picture can go into a window of its own and back.
    pub(crate) fn attach_stream_menu(self: &Rc<Self>, widget: &impl IsA<gtk::Widget>, user_id: Snowflake) {
        let gesture = gtk::GestureClick::new();
        gesture.set_button(gdk::BUTTON_SECONDARY);
        let app = self.clone();
        let anchor = widget.clone().upcast::<gtk::Widget>().downgrade();
        gesture.connect_pressed(move |gesture, _, x, y| {
            gesture.set_state(gtk::EventSequenceState::Claimed);
            if let Some(anchor) = anchor.upgrade() {
                app.show_stream_menu(user_id, &anchor, x, y);
            }
        });
        widget.add_controller(gesture);
    }

    pub(crate) fn show_stream_menu(self: &Rc<Self>, user_id: Snowflake, anchor: &gtk::Widget, x: f64, y: f64) {
        let Some((account, _, _)) = self.active() else {
            return;
        };
        let (me, watching) = self
            .with_session(|session| {
                (
                    session.user.as_ref().map(|user| user.id) == Some(user_id),
                    session.voice.as_ref().and_then(|voice| voice.watching) == Some(user_id),
                )
            })
            .unwrap_or((false, false));
        let watching = watching || self.voice_demo.borrow().as_ref().is_some_and(|demo| demo.watching == Some(user_id));
        let popover = gtk::Popover::new();
        self.anchor_popover(&popover, anchor, x, y);
        let menu = gtk::Box::new(gtk::Orientation::Vertical, 2);
        menu.add_css_class("kc-menu");
        let add = |text: &str, action: MenuAction| {
            let button = menu_item(text, false);
            let popover = popover.clone();
            let app = self.clone();
            button.connect_clicked(move |_| {
                popover.popdown();
                action(&app);
            });
            menu.append(&button);
        };
        if !me {
            if watching {
                menu.append(&self.stream_volume_control(account, user_id));
                add(
                    "Stop Watching",
                    Box::new(move |app| {
                        let _ = app.cmd_tx.try_send(Command::StopWatching { account });
                    }),
                );
            } else {
                add(
                    "Watch Stream",
                    Box::new(move |app| {
                        let _ = app.cmd_tx.try_send(Command::WatchStream { account, user_id });
                    }),
                );
            }
        }
        // In a window of its own.
        let own = anchor.root().and_downcast::<gtk::Window>().filter(|window| *window != *self.window.upcast_ref::<gtk::Window>());
        if let Some(own) = own {
            let full = own.is_fullscreen();
            add(if full { "Exit Full Screen" } else { "Full Screen" }, Box::new(move |_| own.set_fullscreened(!full)));
        }
        let key = (account, user_id, true);
        if self.videos.borrow().contains_key(&key) {
            if self.popouts.borrow().contains_key(&key) {
                add("Pop Stream Back In", Box::new(move |app| app.pop_in_video(key)));
            } else {
                let title = self
                    .with_session(|session| {
                        session.store.read(|state| {
                            state.users.get(&user_id).map(|user| format!("{}'s stream", user.display_name()))
                        })
                    })
                    .flatten()
                    .unwrap_or_else(|| "Stream".to_owned());
                add("Pop Out Stream", Box::new(move |app| app.pop_out_video(key, &title)));
            }
        }
        if menu.first_child().is_none() {
            return;
        }
        popover.set_child(Some(&menu));
        popover.popup();
    }

    /// A labelled slider for one person's local voice playback volume, from
    /// silent up to the boost allowed in Settings → Features.
    fn volume_control(
        self: &Rc<Self>,
        account: crate::session::AccountId,
        user_id: Snowflake,
    ) -> gtk::Box {
        let start = self
            .user_volumes
            .borrow()
            .get(&user_id)
            .copied()
            .unwrap_or(1.0);
        let app = self.clone();
        self.playback_slider("User Volume", start, move |volume| {
            app.set_user_volume(account, user_id, volume);
        })
    }

    /// A labelled slider for the sound of one person's shared stream, on the
    /// same scale as the voice slider but a separate, remembered value.
    fn stream_volume_control(
        self: &Rc<Self>,
        account: crate::session::AccountId,
        user_id: Snowflake,
    ) -> gtk::Box {
        let start = self
            .stream_volumes
            .borrow()
            .get(&user_id)
            .copied()
            .unwrap_or(1.0);
        let app = self.clone();
        self.playback_slider("Stream Volume", start, move |volume| {
            app.set_stream_volume(account, user_id, volume);
        })
    }

    /// A slider for how loud the soundboard sounds someone plays are here.
    fn soundboard_volume_control(self: &Rc<Self>, user_id: Snowflake) -> gtk::Box {
        let start = self
            .soundboard_volumes
            .borrow()
            .get(&user_id)
            .copied()
            .unwrap_or(1.0);
        let app = self.clone();
        self.playback_slider("Soundboard Volume", start, move |volume| {
            app.soundboard_volumes.borrow_mut().insert(user_id, volume as f32);
            app.save_volumes_soon();
        })
    }

    /// Builds one playback-volume slider: `start` is the current value
    /// (1.0 = unchanged); `on_change` is called with the new fraction. The
    /// top is the boost allowed in Settings → Features.
    fn playback_slider(
        self: &Rc<Self>,
        caption: &str,
        start: f32,
        on_change: impl Fn(f64) + 'static,
    ) -> gtk::Box {
        // One line: what it is (an icon, named in the tooltip), the slider,
        // its value.
        let row = gtk::Box::new(gtk::Orientation::Horizontal, 8);
        row.add_css_class("kc-menu-slider");
        row.set_tooltip_text(Some(caption));
        let icon = gtk::Image::from_icon_name(crate::widgets::first_icon(match caption {
            "Stream Volume" => &["video-display-symbolic"],
            "Soundboard Volume" => &["soundboard-symbolic", "audio-x-generic-symbolic"],
            _ => &["audio-volume-high-symbolic"],
        }));
        icon.set_pixel_size(16);
        icon.add_css_class("kc-menu-icon");
        icon.set_valign(gtk::Align::Center);
        row.append(&icon);
        // The slider moves on Discord's perceptual curve; `start` and what
        // `on_change` gets are gains (1.0 = unchanged).
        let most = (self.capture.borrow().volume_boost_cap * 100.0).round();
        let scale = gtk::Scale::with_range(gtk::Orientation::Horizontal, 0.0, most, 1.0);
        scale.set_hexpand(true);
        scale.set_draw_value(false);
        let current = (crate::volumes::gain_to_slider(f64::from(start)) * 100.0).clamp(0.0, most).round();
        scale.set_value(current);
        let percent = gtk::Label::new(Some(&format!("{current:.0}%")));
        percent.add_css_class("caption");
        percent.add_css_class("numeric");
        percent.add_css_class("kc-menu-value");
        percent.set_width_chars(4);
        percent.set_xalign(1.0);
        percent.set_valign(gtk::Align::Center);
        let mut mark = 100.0;
        while mark <= most {
            scale.add_mark(mark, gtk::PositionType::Bottom, None);
            mark += 100.0;
        }
        let shown = percent.clone();
        scale.connect_value_changed(move |scale| {
            shown.set_label(&format!("{:.0}%", scale.value()));
        });
        scale.connect_value_changed(move |scale| {
            on_change(crate::volumes::slider_to_gain(scale.value() / 100.0));
        });
        row.append(&scale);
        row.append(&percent);
        row
    }

    /// Records and applies a per-user voice playback volume (1.0 =
    /// unchanged).
    pub(crate) fn set_user_volume(
        self: &Rc<Self>,
        account: crate::session::AccountId,
        user_id: Snowflake,
        volume: f64,
    ) {
        self.user_volumes
            .borrow_mut()
            .insert(user_id, volume as f32);
        self.save_volumes_soon();
        let _ = self.cmd_tx.try_send(Command::SetUserVolume {
            account,
            user_id,
            volume: volume as f32,
        });
    }

    /// Records and applies a per-user stream (screen-share sound) playback
    /// volume (1.0 = unchanged), kept apart from their voice.
    pub(crate) fn set_stream_volume(
        self: &Rc<Self>,
        account: crate::session::AccountId,
        user_id: Snowflake,
        volume: f64,
    ) {
        self.stream_volumes
            .borrow_mut()
            .insert(user_id, volume as f32);
        self.save_volumes_soon();
        let _ = self.cmd_tx.try_send(Command::SetStreamVolume {
            account,
            user_id,
            volume: volume as f32,
        });
    }

    /// Sends a friend request to a user already known to the client.
    pub(crate) fn befriend_user(self: &Rc<Self>, user_id: Snowflake) {
        self.befriend_user_then(user_id, "ContextMenu", |_| {});
    }

    /// Sends (or accepts) a friend request; `done` learns whether Discord
    /// took it.
    /// `location` is where it was asked for, as the web client reports it.
    pub(crate) fn befriend_user_then(
        self: &Rc<Self>,
        user_id: Snowflake,
        location: &'static str,
        done: impl FnOnce(bool) + 'static,
    ) {
        let Some((_, _, store)) = self.active() else {
            return;
        };
        // Accepting someone's request is not sending one: only a new request
        // counts towards the safety limits.
        let accepting = store.read(|state| {
            state
                .relationships
                .get(&user_id)
                .is_some_and(|relationship| relationship.kind == kc_state::Relationship::INCOMING_REQUEST)
        });
        if accepting {
            self.befriend_now(user_id, location, done);
        } else {
            // Refused or cancelled, `done` is not called: whatever waits on
            // it stays as it was, as when Discord refuses.
            self.guard(crate::safety::Action::FriendRequest, move |app| app.befriend_now(user_id, location, done));
        }
    }

    fn befriend_now(
        self: &Rc<Self>,
        user_id: Snowflake,
        location: &'static str,
        done: impl FnOnce(bool) + 'static,
    ) {
        let Some((_, http, _)) = self.active() else {
            return;
        };
        self.with_captcha(
            "Discord wants to make sure you're human before it sends your friend request.",
            move |captcha| {
                let http = http.clone();
                async move { http.accept_friend(user_id, location, captcha.as_ref()).await }
            },
            move |app, result| match result {
                Ok(()) => {
                    app.set_status("Friend request sent");
                    done(true);
                }
                Err(error) => {
                    if error.is_captcha() {
                        app.captcha_needed(
                            "Discord wants a captcha solved to send this friend request.",
                            &format!("https://discord.com/users/{user_id}"),
                        );
                    } else {
                        app.set_status(&format!("Friend request failed: {error}"));
                    }
                    done(false);
                }
            },
        );
    }

    /// Shows or hides your own camera and stream in the call, from the tile
    /// menu or from Settings.
    pub(crate) fn set_self_preview(self: &Rc<Self>, show: bool) {
        self.update_prefs(|prefs| prefs.self_preview = show);
    }

    /// Says Discord wants a captcha, which kubecord cannot show, and offers
    /// to finish in the browser where the user is signed in.
    pub(crate) fn captcha_needed(&self, text: &str, url: &str) {
        let window = self.window.clone();
        let url = url.to_owned();
        let open = Box::new(move || {
            crate::widgets::open_uri(Some(window.upcast_ref()), &url);
        });
        self.notify(text, Some(("Open in Browser", open)), 10);
    }

    /// Blocks a user; `location` is where it was done, as the web client
    /// reports it (`ContextMenu`, `DMUserContextMenu`).
    pub(crate) fn block_user(self: &Rc<Self>, user_id: Snowflake, location: &'static str) {
        let Some((_, http, _)) = self.active() else {
            return;
        };
        self.spawn(
            async move { http.block_user(user_id, location).await },
            |app, result| match result {
                Ok(()) => app.set_status("Blocked"),
                Err(error) => app.set_status(&format!("Could not block: {error}")),
            },
        );
    }

    /// Opens a small dialog to change a guild nickname (own, or someone
    /// else's with Manage Nicknames). An empty value clears it.
    pub(crate) fn change_nickname(
        self: &Rc<Self>,
        guild: Snowflake,
        user_id: Snowflake,
        is_me: bool,
        current: Option<String>,
    ) {
        let dialog = adw::AlertDialog::new(Some("Change Nickname"), None);
        dialog.add_responses(&[("cancel", "Cancel"), ("save", "Save")]);
        dialog.set_response_appearance("save", adw::ResponseAppearance::Suggested);
        dialog.set_default_response(Some("save"));
        dialog.set_close_response("cancel");

        let entry = gtk::Entry::new();
        entry.set_text(current.as_deref().unwrap_or(""));
        entry.set_placeholder_text(Some("Nickname"));
        entry.set_margin_top(8);
        dialog.set_extra_child(Some(&entry));

        let app = self.clone();
        let entry_weak = entry.downgrade();
        dialog.connect_response(None, move |dialog, response| {
            if response != "save" {
                return;
            }
            let Some(entry) = entry_weak.upgrade() else {
                return;
            };
            let nick = entry.text().to_string();
            dialog.close();
            let Some((_, http, _)) = app.active() else {
                return;
            };
            app.spawn(
                async move { http.set_nickname(guild, user_id, is_me, &nick).await },
                |app, result| match result {
                    Ok(()) => app.set_status("Nickname updated"),
                    Err(error) => app.report_failure("Could not change the nickname", &error),
                },
            );
        });
        dialog.present(Some(&self.window));
    }
}
