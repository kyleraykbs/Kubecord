//! The profile popout, after Discord's full profile: a card with the banner
//! and the avatar over it on the left; activity, mutual friends and mutual
//! servers on the right. In a server it switches between the server profile
//! and the global one.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use gtk::glib;
use gtk::prelude::*;
use libadwaita as adw;
use libadwaita::prelude::*;
use serde_json::Value;

use kc_app::profile::{Connection, Model, Mutual, View, fallback_color, rgb};
use kc_core::Snowflake;
use kc_state::Relationship;

use crate::content::StateResolver;
use crate::members::friendly_date_ms;
use crate::rich;
use crate::shell::AppState;
use crate::video_setup::spawn_local;
use crate::widgets::{avatar_with_status, clear_box, hex_color};

const BANNER_HEIGHT: i32 = 120;
const AVATAR_SIZE: i32 = 92;
const CARD_WIDTH: i32 = 400;
/// Least height of the status bubble, centred on the banner's lower edge.
const STATUS_HEIGHT: i32 = 30;
/// The status wraps to at most this many lines before it is shortened.
const STATUS_MAX_LINES: i32 = 6;

struct Profile {
    app: Rc<AppState>,
    dialog: adw::Dialog,
    card: gtk::Box,
    view: Cell<View>,
    model: RefCell<Model>,
}

impl AppState {
    pub(crate) fn show_profile(self: &Rc<Self>, user_id: Snowflake, anchor: &gtk::Widget) {
        self.show_profile_from(user_id, anchor, false);
    }

    /// The account's own profile from the user bar's menu, which the web
    /// client asks for as `type=account_popout` (capture `08-profile-settings`).
    pub(crate) fn show_own_profile(self: &Rc<Self>, user_id: Snowflake, anchor: &gtk::Widget) {
        self.show_profile_from(user_id, anchor, true);
    }

    fn show_profile_from(
        self: &Rc<Self>,
        user_id: Snowflake,
        _anchor: &gtk::Widget,
        user_bar: bool,
    ) {
        let Some(model) = self.profile_model(user_id) else {
            return;
        };
        let guild = model.guild;
        let is_me = model.is_me;
        let kind = model.kind(user_bar);
        let activities = self.profile_activities(user_id);

        let dialog = adw::Dialog::new();
        dialog.set_title("Profile");
        dialog.add_css_class("kc-profile");
        let card = gtk::Box::new(gtk::Orientation::Vertical, 0);
        card.add_css_class("kc-profile-card");
        card.set_overflow(gtk::Overflow::Hidden);
        card.set_valign(gtk::Align::Start);
        card.set_size_request(CARD_WIDTH, -1);
        let profile = Rc::new(Profile {
            app: self.clone(),
            dialog: dialog.clone(),
            card: card.clone(),
            view: Cell::new(if guild.is_some() {
                View::Server
            } else {
                View::Global
            }),
            model: RefCell::new(model),
        });
        profile.render();

        let card_scroll = gtk::ScrolledWindow::new();
        card_scroll.set_policy(gtk::PolicyType::Never, gtk::PolicyType::Automatic);
        card_scroll.set_child(Some(&card));
        crate::smooth_scroll::attach(&card_scroll);
        card_scroll.set_size_request(CARD_WIDTH, -1);

        // Activity and mutuals; your own profile has no mutuals.
        let stack = adw::ViewStack::new();
        stack.set_vexpand(true);
        if !activities.is_empty() {
            stack.add_titled(
                &scrolled(&activity_list(&activities)),
                Some("activity"),
                "Activity",
            );
        }
        let friends = list_box();
        let servers = list_box();
        if !is_me {
            friends.append(&placeholder("Loading…"));
            servers.append(&placeholder("Loading…"));
            stack.add_titled(&scrolled(&friends), Some("friends"), "Mutual Friends");
            stack.add_titled(&scrolled(&servers), Some("servers"), "Mutual Servers");
            // Settings → Features → Mutual Group DMs: from the store, no request.
            if self.capture.borrow().mutual_group_dms {
                let groups = list_box();
                let count = profile.fill_mutual_groups(user_id, &groups);
                let title = match count {
                    1 => "1 Mutual Group".to_owned(),
                    0 => "Mutual Groups".to_owned(),
                    count => format!("{count} Mutual Groups"),
                };
                stack.add_titled(&scrolled(&groups), Some("groups"), &title);
            }
            stack.set_visible_child_name("friends");
        }
        let has_side = !activities.is_empty() || !is_me;
        let switcher = adw::InlineViewSwitcher::new();
        switcher.set_stack(Some(&stack));
        switcher.add_css_class("flat");
        switcher.add_css_class("kc-profile-tabs");
        switcher.add_css_class("kc-mutual-tabs");
        // Clear of the close button in the corner.
        switcher.set_margin_end(24);
        // Each tab as wide as its title, so none is cut short.
        switcher.set_homogeneous(false);
        switcher.set_halign(gtk::Align::Start);
        let side = gtk::Box::new(gtk::Orientation::Vertical, 10);
        side.set_hexpand(true);
        side.set_margin_top(8);
        side.append(&switcher);
        side.append(&stack);

        let body = gtk::Box::new(gtk::Orientation::Horizontal, 20);
        body.set_margin_top(16);
        body.set_margin_bottom(16);
        body.set_margin_start(16);
        body.set_margin_end(16);
        body.append(&card_scroll);
        if has_side {
            body.append(&side);
        }
        let close = gtk::Button::from_icon_name("window-close-symbolic");
        close.add_css_class("circular");
        close.add_css_class("osd");
        close.set_tooltip_text(Some("Close"));
        close.set_halign(gtk::Align::End);
        close.set_valign(gtk::Align::Start);
        close.set_margin_top(10);
        close.set_margin_end(10);
        let target = dialog.clone();
        close.connect_clicked(move |_| {
            target.close();
        });
        let overlay = gtk::Overlay::new();
        overlay.set_child(Some(&body));
        overlay.add_overlay(&close);
        dialog.set_child(Some(&overlay));
        close_on_blank(&overlay, &card, &dialog);
        dialog.set_content_width(if has_side { 1040 } else { CARD_WIDTH + 32 });
        dialog.set_content_height(640);

        // The widgets hold the profile weakly; this keeps it until closed.
        let holder = RefCell::new(Some(profile.clone()));
        dialog.connect_closed(move |_| {
            holder.borrow_mut().take();
        });
        dialog.present(Some(&self.window));

        let Some((_, http, _)) = self.active() else {
            return;
        };
        let weak = Rc::downgrade(&profile);
        let show = {
            let (friends, servers) = (friends.clone(), servers.clone());
            move |data: &Value| {
                let Some(profile) = weak.upgrade() else {
                    return;
                };
                profile.apply_profile(data);
                if !is_me {
                    profile.fill_mutuals(data, &stack, &friends, &servers);
                }
            }
        };
        let not_loaded: Rc<dyn Fn(&str)> = Rc::new(move |message: &str| {
            clear_box(&friends);
            clear_box(&servers);
            friends.append(&placeholder(message));
        });
        // The note comes separately (as the web client fetches it, each time
        // a profile opens), and with it the badges (the account's own as
        // `/users/%40me/badges`).
        if !is_me {
            let weak = Rc::downgrade(&profile);
            let http = http.clone();
            spawn_local(
                self,
                async move {
                    let (note, _) = tokio::join!(http.note(user_id), http.badges(Some(user_id)));
                    note
                },
                move |_, result| {
                    if let (Some(profile), Ok(note)) = (weak.upgrade(), result) {
                        profile.model.borrow_mut().note = note.unwrap_or_default();
                        profile.render();
                    }
                },
            );
        } else {
            let http = http.clone();
            spawn_local(self, async move { http.badges(None).await }, |_, _| {});
        }
        // Shown in the last few minutes: no need to ask Discord again.
        if let Some(data) = http.cached_profile(user_id, guild) {
            show(&data);
            return;
        }
        let fetch = {
            let not_loaded = not_loaded.clone();
            move |app: &Rc<Self>| {
                spawn_local(
                    app,
                    async move { http.open_profile(user_id, kind).await },
                    move |_, result| match result {
                        Ok(data) => show(&data),
                        Err(_) => not_loaded("Could not load the profile"),
                    },
                );
            }
        };
        if is_me {
            fetch(self);
            return;
        }
        // Fetching many people's profiles fast is what scrapers do.
        let refused = not_loaded.clone();
        self.guard_with_cancel(
            crate::safety::Action::ViewProfile,
            fetch,
            move |_, reason| refused(&reason),
            move |_| not_loaded("Not loaded"),
        );
    }

    /// What the store knows about a user, before the profile request.
    fn profile_model(&self, user_id: Snowflake) -> Option<Model> {
        let guild = self
            .with_session(|session| session.selected_guild.filter(|_| !session.dm_mode))
            .flatten();
        let (_, _, store) = self.active()?;
        store.read(|state| kc_app::profile::model(state, guild, user_id))
    }

    fn profile_activities(&self, user_id: Snowflake) -> Vec<(String, String)> {
        self.active()
            .map(|(_, _, store)| store.read(|state| kc_app::profile::activities(state, user_id)))
            .unwrap_or_default()
    }
}

impl Profile {
    /// Rebuilds the card for the current view.
    fn render(self: &Rc<Self>) {
        clear_box(&self.card);
        let model = self.model.borrow();
        let view = self.view.get();
        self.card.append(&self.header(&model, view));
        self.card.append(&self.body(&model, view));
    }

    fn header(self: &Rc<Self>, model: &Model, view: View) -> gtk::Overlay {
        let look = model.look(view);
        let banner = gtk::Overlay::new();
        let fill = gtk::DrawingArea::new();
        fill.set_content_height(BANNER_HEIGHT);
        let (red, green, blue) = rgb(look.color.unwrap_or_else(|| fallback_color(model.user_id)));
        fill.set_draw_func(move |_, cairo, _, _| {
            cairo.set_source_rgb(red, green, blue);
            let _ = cairo.paint();
        });
        banner.set_child(Some(&fill));
        if let Some(url) = &look.banner {
            let picture = gtk::Picture::new();
            picture.set_content_fit(gtk::ContentFit::Cover);
            picture.set_can_shrink(true);
            self.app.images.set_picture(&picture, url);
            banner.add_overlay(&picture);
        }
        let column = gtk::Box::new(gtk::Orientation::Vertical, 0);
        column.append(&banner);
        // Room under the banner for the lower half of the avatar.
        let room = gtk::Box::new(gtk::Orientation::Horizontal, 0);
        room.set_size_request(-1, AVATAR_SIZE / 2 + 8);
        column.append(&room);

        let header = gtk::Overlay::new();
        header.set_child(Some(&column));
        let avatar =
            self.app
                .images
                .avatar(AVATAR_SIZE, &model.shown_name(view), Some(&look.avatar));
        avatar.add_css_class("kc-profile-avatar");
        let ring = avatar_with_status(&avatar, &model.status);
        ring.add_css_class("kc-profile-status");
        ring.set_halign(gtk::Align::Start);
        ring.set_valign(gtk::Align::Start);
        ring.set_margin_start(16);
        ring.set_margin_top(BANNER_HEIGHT - AVATAR_SIZE / 2);
        header.add_overlay(&ring);

        // The status in a bubble beside the avatar. It wraps and grows up
        // and down alike, so it stays centred on the line between the
        // banner and the content.
        let status = gtk::Label::new(Some(&model.status_text));
        status.set_xalign(0.0);
        status.set_wrap(true);
        status.set_wrap_mode(gtk::pango::WrapMode::WordChar);
        status.set_lines(STATUS_MAX_LINES);
        status.set_ellipsize(gtk::pango::EllipsizeMode::End);
        status.set_valign(gtk::Align::Center);
        status.add_css_class("caption");
        let bubble = gtk::Box::new(gtk::Orientation::Horizontal, 4);
        bubble.add_css_class("kc-status-bubble");
        bubble.set_size_request(-1, STATUS_HEIGHT);
        if let Some(emoji) = &model.status_emoji {
            bubble.append(&crate::widgets::status_emoji_widget(&self.app.images, emoji, 16));
        }
        bubble.append(&status);
        header.add_overlay(&bubble);
        let target = bubble.downgrade();
        header.connect_get_child_position(move |overlay, widget| {
            let bubble = target.upgrade()?;
            if widget != bubble.upcast_ref::<gtk::Widget>() {
                return None;
            }
            let x = 16 + AVATAR_SIZE + 10;
            let card = if overlay.width() > 0 {
                overlay.width()
            } else {
                CARD_WIDTH
            };
            let room = (card - x - 14).max(40);
            let (least, natural, _, _) = widget.measure(gtk::Orientation::Horizontal, -1);
            let width = natural.min(room).max(least);
            let (least, natural, _, _) = widget.measure(gtk::Orientation::Vertical, width);
            let height = natural.max(least);
            let y = (BANNER_HEIGHT - height / 2).max(4);
            Some(gtk::gdk::Rectangle::new(x, y, width, height))
        });
        header
    }

    fn body(self: &Rc<Self>, model: &Model, view: View) -> gtk::Box {
        let look = model.look(view);
        let body = gtk::Box::new(gtk::Orientation::Vertical, 8);
        body.set_margin_start(18);
        body.set_margin_end(18);
        body.set_margin_bottom(18);

        // The name shown, then the original names so they are never lost.
        let shown = model.shown_name(view);
        let title = wrapped(&shown, &["title-2"]);
        title.set_selectable(true);
        body.append(&title);
        // The username line below already covers a display name that is
        // just the username.
        if shown != model.global_name && model.global_name != model.username {
            let global = wrapped(&model.global_name, &["dim-label"]);
            global.set_selectable(true);
            global.set_tooltip_text(Some("Their display name"));
            body.append(&global);
        }
        let mut handle = model.username.clone();
        if !look.pronouns.is_empty() {
            handle.push_str(" • ");
            handle.push_str(&look.pronouns);
        }
        let handle = wrapped(&handle, &["caption"]);
        handle.set_selectable(true);
        body.append(&handle);
        if let Some(seen) = &model.last_seen {
            let seen = wrapped(seen, &["caption", "dim-label"]);
            seen.set_tooltip_text(Some(crate::last_seen::NOTE));
            body.append(&seen);
        }
        // Where they are signed in right now.
        if !model.devices.is_empty() && model.status != "offline" {
            let devices = gtk::Box::new(gtk::Orientation::Horizontal, 10);
            devices.add_css_class("kc-profile-devices");
            for device in &model.devices {
                let (icons, name): (&[&str], &str) = match device.as_str() {
                    "desktop" => (&["computer-symbolic", "video-display-symbolic"], "Desktop"),
                    "mobile" => (&["phone-symbolic", "phone-apple-iphone-symbolic"], "Mobile"),
                    "web" => (&["web-browser-symbolic", "applications-internet-symbolic"], "Web"),
                    _ => (&["input-gaming-symbolic"], "Console"),
                };
                let item = gtk::Box::new(gtk::Orientation::Horizontal, 4);
                let icon = gtk::Image::from_icon_name(crate::widgets::first_icon(icons));
                icon.set_pixel_size(14);
                item.append(&icon);
                item.append(&gtk::Label::new(Some(name)));
                item.set_tooltip_text(Some(&format!("Online on {name}")));
                devices.append(&item);
            }
            body.append(&devices);
        }
        if model.bot {
            let tag = gtk::Label::new(Some("APP"));
            tag.add_css_class("kc-tag");
            tag.set_halign(gtk::Align::Start);
            body.append(&tag);
        }

        body.append(&self.actions(model));
        if model.has_server_profile() {
            body.append(&self.view_toggle(model, view));
        }

        if !look.bio.is_empty() {
            let bio = gtk::Label::new(None);
            bio.set_xalign(0.0);
            bio.set_wrap(true);
            bio.set_wrap_mode(gtk::pango::WrapMode::WordChar);
            bio.set_selectable(true);
            bio.set_margin_top(6);
            let markup = self.app.active().map(|(_, _, store)| {
                store.read(|state| {
                    rich::to_markup(
                        &rich::parse(&look.bio),
                        &StateResolver {
                            state,
                            guild: model.guild,
                        },
                        true,
                    )
                })
            });
            match markup {
                Some(markup) => bio.set_markup(&markup),
                None => bio.set_label(&look.bio),
            }
            body.append(&bio);
        }

        body.append(&heading("Member Since"));
        let since = gtk::Box::new(gtk::Orientation::Horizontal, 6);
        let created = wrapped(&friendly_date_ms(model.created_ms), &[]);
        created.set_tooltip_text(Some("Joined Discord"));
        since.append(&created);
        if let (View::Server, Some(joined)) = (view, model.joined_ms) {
            since.append(&gtk::Label::new(Some("•")));
            let icon = self
                .app
                .images
                .avatar(18, &model.guild_name, model.guild_icon.as_deref());
            since.append(&icon);
            let date = gtk::Label::new(Some(&friendly_date_ms(joined)));
            date.set_tooltip_text(Some(&format!("Joined {}", model.guild_name)));
            since.append(&date);
        }
        body.append(&since);

        if let Some(friends) = model.friends_since {
            body.append(&heading("Friends Since"));
            body.append(&wrapped(&friendly_date_ms(friends), &[]));
        }

        if view == View::Server && !model.roles.is_empty() {
            body.append(&heading("Roles"));
            let wrap = adw::WrapBox::new();
            wrap.set_child_spacing(4);
            wrap.set_line_spacing(4);
            for (role, color) in &model.roles {
                let chip = gtk::Label::new(None);
                chip.add_css_class("kc-reaction");
                let escaped = glib::markup_escape_text(role);
                if *color != 0 {
                    chip.set_markup(&format!(
                        "<span foreground=\"{}\">●</span> {escaped}",
                        hex_color(*color)
                    ));
                } else {
                    chip.set_markup(&escaped);
                }
                wrap.append(&chip);
            }
            body.append(&wrap);
        }

        if !model.connections.is_empty() {
            body.append(&heading("Connections"));
            body.append(&self.connection_grid(&model.connections));
        }

        if !model.is_me {
            body.append(&heading("Note (only visible to you)"));
            // A paragraph box: Enter starts a new line. Saved when it loses
            // focus or goes away (the profile closes or is redrawn), as the
            // official client does.
            let note = gtk::TextView::new();
            note.add_css_class("kc-note");
            note.set_wrap_mode(gtk::WrapMode::WordChar);
            note.set_accepts_tab(false);
            note.set_top_margin(6);
            note.set_bottom_margin(6);
            note.set_left_margin(8);
            note.set_right_margin(8);
            let buffer = note.buffer();
            buffer.set_text(&model.note);
            let hint = gtk::Label::new(Some("Click to add a note"));
            hint.add_css_class("dim-label");
            hint.set_halign(gtk::Align::Start);
            hint.set_valign(gtk::Align::Start);
            hint.set_margin_top(6);
            hint.set_margin_start(8);
            hint.set_can_target(false);
            let show_hint = {
                let (note, hint) = (note.downgrade(), hint.downgrade());
                move || {
                    if let (Some(note), Some(hint)) = (note.upgrade(), hint.upgrade()) {
                        // Faded out, not hidden: the box keeps its height by it.
                        let shown = note.buffer().char_count() == 0 && !note.has_focus();
                        hint.set_opacity(if shown { 1.0 } else { 0.0 });
                    }
                }
            };
            show_hint();
            let weak = Rc::downgrade(self);
            let hint_update = show_hint.clone();
            buffer.connect_changed(move |buffer| {
                hint_update();
                // Kept as a draft, so a redraw shows what was typed.
                if let Some(profile) = weak.upgrade()
                    && let Ok(mut model) = profile.model.try_borrow_mut()
                {
                    model.note = buffer
                        .text(&buffer.start_iter(), &buffer.end_iter(), false)
                        .to_string();
                }
            });
            let saved = Rc::new(RefCell::new(model.note.clone()));
            let weak = Rc::downgrade(self);
            let user_id = model.user_id;
            let save = move |note: &gtk::TextView| {
                let buffer = note.buffer();
                let text = buffer
                    .text(&buffer.start_iter(), &buffer.end_iter(), false)
                    .to_string();
                if *saved.borrow() == text {
                    return;
                }
                let Some(profile) = weak.upgrade() else {
                    return;
                };
                let Some((_, http, _)) = profile.app.active() else {
                    return;
                };
                saved.replace(text.clone());
                profile.app.spawn(
                    async move { http.set_note(user_id, &text).await },
                    |app, result| match result {
                        Ok(()) => app.set_status("Note saved"),
                        Err(error) => app.set_status(&format!("Could not save note: {error}")),
                    },
                );
            };
            let focus = gtk::EventControllerFocus::new();
            let hint_update = show_hint.clone();
            focus.connect_enter(move |_| hint_update());
            let on_leave = save.clone();
            focus.connect_leave(move |focus| {
                show_hint();
                if let Some(note) = focus.widget().and_downcast::<gtk::TextView>() {
                    on_leave(&note);
                }
            });
            note.add_controller(focus);
            note.connect_unmap(move |note| save(note));
            let holder = gtk::Overlay::new();
            holder.set_child(Some(&note));
            holder.add_overlay(&hint);
            // An empty text view can come out shorter than a line of the hint.
            hint.set_margin_bottom(6);
            holder.set_measure_overlay(&hint, true);
            body.append(&holder);
        }
        body
    }

    /// Server or global profile.
    fn view_toggle(self: &Rc<Self>, model: &Model, view: View) -> adw::ToggleGroup {
        let toggles = adw::ToggleGroup::new();
        for (name, title) in [("server", "Server"), ("global", "Global")] {
            let toggle = adw::Toggle::new();
            toggle.set_name(Some(name));
            toggle.set_label(Some(title));
            toggles.add(toggle);
        }
        toggles.set_active_name(Some(if view == View::Server {
            "server"
        } else {
            "global"
        }));
        toggles.set_tooltip_text(Some(&format!(
            "Server: how {} shows them. Global: their profile everywhere else.",
            model.guild_name
        )));
        toggles.set_halign(gtk::Align::Start);
        toggles.set_margin_top(4);
        let weak = Rc::downgrade(self);
        toggles.connect_active_name_notify(move |toggles| {
            let view = if toggles.active_name().as_deref() == Some("global") {
                View::Global
            } else {
                View::Server
            };
            // Rebuild after the signal: the card holds this widget.
            let weak = weak.clone();
            glib::idle_add_local_once(move || {
                if let Some(profile) = weak.upgrade()
                    && profile.view.get() != view
                {
                    profile.view.set(view);
                    profile.render();
                }
            });
        });
        toggles
    }

    /// Message, friend, nickname and the "more" menu.
    fn actions(self: &Rc<Self>, model: &Model) -> gtk::Box {
        let row = gtk::Box::new(gtk::Orientation::Horizontal, 6);
        row.set_margin_top(6);
        let user_id = model.user_id;

        if model.is_me {
            let edit = gtk::Button::with_label("Edit Profile");
            edit.add_css_class("suggested-action");
            let weak = Rc::downgrade(self);
            edit.connect_clicked(move |_| {
                if let Some(profile) = weak.upgrade() {
                    profile.dialog.close();
                    profile.app.edit_profile_dialog();
                }
            });
            row.append(&edit);
        } else {
            let message = gtk::Button::with_label("Message");
            message.add_css_class("suggested-action");
            let weak = Rc::downgrade(self);
            message.connect_clicked(move |_| {
                if let Some(profile) = weak.upgrade() {
                    profile.dialog.close();
                    profile.app.open_dm_with(user_id);
                }
            });
            row.append(&message);
            // Start focus on Message, not a selectable label (which would
            // select its text).
            self.dialog.set_focus(Some(&message));
        }

        // A bot's app, to a server or to your apps.
        if let Some(install) = model.application.as_ref().and_then(kc_app::add_app::Install::from_profile) {
            let add = gtk::Button::new();
            let content = adw::ButtonContent::new();
            content.set_icon_name("list-add-symbolic");
            content.set_label("Add App");
            add.set_child(Some(&content));
            let weak = Rc::downgrade(self);
            add.connect_clicked(move |_| {
                if let Some(profile) = weak.upgrade() {
                    let name = profile.model.borrow().global_name.clone();
                    profile.dialog.close();
                    profile.app.add_app(install.clone(), name);
                }
            });
            row.append(&add);
        }

        // Add, accept or cancel a friend request.
        if !model.is_me && !model.bot {
            let friend = match model.relationship {
                None => Some(("contact-new-symbolic", "Add Friend")),
                Some(Relationship::INCOMING_REQUEST) => {
                    Some((
                        crate::widgets::first_icon(&["emblem-ok-symbolic", "object-select-symbolic"]),
                        "Accept Friend Request",
                    ))
                }
                Some(Relationship::OUTGOING_REQUEST) => {
                    Some(("process-stop-symbolic", "Cancel Friend Request"))
                }
                _ => None,
            };
            if let Some((icon, tooltip)) = friend {
                let button = gtk::Button::from_icon_name(icon);
                button.set_tooltip_text(Some(tooltip));
                let weak = Rc::downgrade(self);
                let current = model.relationship;
                button.connect_clicked(move |_| {
                    let Some(profile) = weak.upgrade() else {
                        return;
                    };
                    if current == Some(Relationship::OUTGOING_REQUEST) {
                        profile.app.remove_relationship(user_id, "ContextMenu");
                        profile.model.borrow_mut().relationship = None;
                        profile.rerender();
                        return;
                    }
                    let next = if current == Some(Relationship::INCOMING_REQUEST) {
                        Relationship::FRIEND
                    } else {
                        Relationship::OUTGOING_REQUEST
                    };
                    // Only once Discord takes it: a captcha or error leaves
                    // the button as it was.
                    let weak = Rc::downgrade(&profile);
                    profile.app.befriend_user_then(user_id, "User Profile", move |sent| {
                        if sent && let Some(profile) = weak.upgrade() {
                            profile.model.borrow_mut().relationship = Some(next);
                            profile.render();
                        }
                    });
                });
                row.append(&button);
            }
        }

        // Nicknames: a private one for friends, the server one if allowed.
        let friend = model.relationship == Some(Relationship::FRIEND);
        if friend || model.can_server_nick {
            let button = gtk::Button::from_icon_name("document-edit-symbolic");
            button.set_tooltip_text(Some("Edit Nickname"));
            let weak = Rc::downgrade(self);
            button.connect_clicked(move |_| {
                if let Some(profile) = weak.upgrade() {
                    profile.edit_nicknames();
                }
            });
            row.append(&button);
        }

        // Settings for this person (how long their messages are logged).
        let settings = gtk::Button::from_icon_name("emblem-system-symbolic");
        settings.set_tooltip_text(Some("Settings for This Person"));
        let weak = Rc::downgrade(self);
        settings.connect_clicked(move |_| {
            if let Some(profile) = weak.upgrade() {
                let (user, name) = {
                    let model = profile.model.borrow();
                    let name = [&model.guild_name, &model.global_name, &model.username]
                        .into_iter()
                        .find(|name| !name.is_empty())
                        .cloned()
                        .unwrap_or_default();
                    (model.user_id, name)
                };
                profile.app.show_person_settings(user, &name);
            }
        });
        row.append(&settings);

        let more = gtk::MenuButton::new();
        more.set_icon_name("view-more-symbolic");
        more.set_tooltip_text(Some("More"));
        let profile = Rc::downgrade(self);
        crate::leaks::menu_when_opened(&more, move || {
            let profile = profile.upgrade()?;
            let model = profile.model.borrow();
            Some(profile.more_menu(&model))
        });
        row.append(&more);
        row
    }

    fn more_menu(self: &Rc<Self>, model: &Model) -> gtk::Popover {
        let popover = gtk::Popover::new();
        let items = gtk::Box::new(gtk::Orientation::Vertical, 0);
        items.add_css_class("kc-menu");
        popover.set_child(Some(&items));
        let user_id = model.user_id;
        type Action = Box<dyn Fn(&Rc<Profile>)>;
        let mut entries: Vec<(&str, bool, Action)> = Vec::new();
        if !model.is_me && !model.bot {
            entries.push((
                "Start a Call",
                false,
                Box::new(move |profile| {
                    profile.dialog.close();
                    profile.app.start_call_with(user_id);
                }),
            ));
        }
        if model.relationship == Some(Relationship::FRIEND) {
            entries.push((
                "Remove Friend",
                true,
                Box::new(move |profile| {
                    profile.app.remove_relationship(user_id, "ContextMenu");
                    profile.model.borrow_mut().relationship = None;
                    profile.rerender();
                }),
            ));
        }
        if !model.is_me {
            if model.relationship == Some(Relationship::BLOCKED) {
                entries.push((
                    "Unblock",
                    false,
                    Box::new(move |profile| {
                        profile.app.remove_relationship(user_id, "ContextMenu");
                        profile.model.borrow_mut().relationship = None;
                        profile.rerender();
                    }),
                ));
            } else {
                entries.push((
                    "Block",
                    true,
                    Box::new(move |profile| {
                        profile.app.block_user(user_id, "ContextMenu");
                        profile.model.borrow_mut().relationship = Some(Relationship::BLOCKED);
                        profile.rerender();
                    }),
                ));
            }
        }
        let username = model.username.clone();
        entries.push((
            "Copy Username",
            false,
            Box::new(move |profile| {
                profile.app.window.clipboard().set_text(&username);
                profile.app.set_status("Username copied");
            }),
        ));
        entries.push((
            "Copy User ID",
            false,
            Box::new(move |profile| {
                profile
                    .app
                    .window
                    .clipboard()
                    .set_text(&user_id.to_string());
                profile.app.set_status("User ID copied");
            }),
        ));
        if self.app.view_raw_on() {
            let guild = model.guild;
            entries.push((
                "View Raw",
                false,
                Box::new(move |profile| {
                    profile.app.show_raw(crate::view_raw::RawTarget::User { user_id, guild });
                }),
            ));
        }
        for (title, danger, action) in entries {
            let button = gtk::Button::with_label(title);
            button.add_css_class("flat");
            if danger {
                button.add_css_class("kc-danger");
            }
            if let Some(label) = button.child().and_downcast::<gtk::Label>() {
                label.set_xalign(0.0);
            }
            let weak = Rc::downgrade(self);
            let menu = popover.clone();
            button.connect_clicked(move |_| {
                menu.popdown();
                if let Some(profile) = weak.upgrade() {
                    action(&profile);
                }
            });
            items.append(&button);
        }
        popover
    }

    /// Re-renders once the current signal has finished.
    fn rerender(self: &Rc<Self>) {
        let weak = Rc::downgrade(self);
        glib::idle_add_local_once(move || {
            if let Some(profile) = weak.upgrade() {
                profile.render();
            }
        });
    }

    /// Friend nickname (private, for friends) and server nickname (if
    /// allowed), in one dialog.
    fn edit_nicknames(self: &Rc<Self>) {
        let model = self.model.borrow();
        let friend = model.relationship == Some(Relationship::FRIEND);
        let dialog = adw::AlertDialog::new(
            Some("Nicknames"),
            Some(&format!(
                "{} is @{}. Leave a field empty to clear it.",
                model.global_name, model.username
            )),
        );
        dialog.add_responses(&[("cancel", "Cancel"), ("save", "Save")]);
        dialog.set_response_appearance("save", adw::ResponseAppearance::Suggested);
        dialog.set_default_response(Some("save"));
        dialog.set_close_response("cancel");

        let fields = gtk::Box::new(gtk::Orientation::Vertical, 6);
        let friend_entry = gtk::Entry::new();
        if friend {
            fields.append(&heading("Friend Nickname"));
            let hint = wrapped(
                "Only you see this, wherever they appear.",
                &["caption", "dim-label"],
            );
            fields.append(&hint);
            friend_entry.set_text(model.friend_nick.as_deref().unwrap_or(""));
            friend_entry.set_placeholder_text(Some(&model.global_name));
            fields.append(&friend_entry);
        }
        let server_entry = gtk::Entry::new();
        if model.can_server_nick && model.guild.is_some() {
            fields.append(&heading("Server Nickname"));
            let hint = wrapped(
                &format!("Everyone in {} sees this.", model.guild_name),
                &["caption", "dim-label"],
            );
            fields.append(&hint);
            server_entry.set_text(model.server_nick.as_deref().unwrap_or(""));
            server_entry.set_placeholder_text(Some(&model.global_name));
            fields.append(&server_entry);
        }
        dialog.set_extra_child(Some(&fields));

        let old_friend = model.friend_nick.clone().unwrap_or_default();
        let old_server = model.server_nick.clone().unwrap_or_default();
        let can_server = model.can_server_nick;
        let guild = model.guild;
        let user_id = model.user_id;
        let is_me = model.is_me;
        drop(model);
        let weak = Rc::downgrade(self);
        dialog.connect_response(None, move |_, response| {
            if response != "save" {
                return;
            }
            let Some(profile) = weak.upgrade() else {
                return;
            };
            let Some((_, http, _)) = profile.app.active() else {
                return;
            };
            let friend_nick = friend_entry.text().trim().to_owned();
            if friend && friend_nick != old_friend {
                let http = http.clone();
                let nick = friend_nick.clone();
                let weak = weak.clone();
                spawn_local(
                    &profile.app,
                    async move { http.set_friend_nickname(user_id, &nick).await },
                    move |app, result| match result {
                        Ok(()) => {
                            if let Some(profile) = weak.upgrade() {
                                profile.model.borrow_mut().friend_nick =
                                    (!friend_nick.is_empty()).then_some(friend_nick);
                                profile.render();
                            }
                        }
                        Err(error) => {
                            app.set_status(&format!("Could not set the friend nickname: {error}"))
                        }
                    },
                );
            }
            let server_nick = server_entry.text().trim().to_owned();
            if let (true, Some(guild)) = (can_server, guild)
                && server_nick != old_server
            {
                let nick = server_nick.clone();
                let weak = weak.clone();
                spawn_local(
                    &profile.app,
                    async move { http.set_nickname(guild, user_id, is_me, &nick).await },
                    move |app, result| match result {
                        Ok(()) => {
                            if let Some(profile) = weak.upgrade() {
                                profile.model.borrow_mut().server_nick =
                                    (!server_nick.is_empty()).then_some(server_nick);
                                profile.render();
                            }
                        }
                        Err(error) => {
                            app.set_status(&format!("Could not set the server nickname: {error}"))
                        }
                    },
                );
            }
        });
        dialog.present(Some(&self.dialog));
    }

    /// Shows what the profile response adds.
    fn apply_profile(self: &Rc<Self>, data: &Value) {
        self.model.borrow_mut().apply(data);
        self.render();
    }

    fn fill_mutuals(
        self: &Rc<Self>,
        data: &Value,
        stack: &adw::ViewStack,
        friends: &gtk::Box,
        servers: &gtk::Box,
    ) {
        let Some((_, _, store)) = self.app.active() else {
            return;
        };
        let (mutual_friends, mutual_servers) = store.read(|state| kc_app::profile::mutuals(state, data));

        let count = |count: usize, one: &str, many: &str| match count {
            0 => many.to_owned(),
            1 => format!("1 {one}"),
            count => format!("{count} {many}"),
        };
        if let Some(child) = friends.parent().and_then(|parent| parent.parent()) {
            stack.page(&child).set_title(Some(&count(
                mutual_friends.len(),
                "Mutual Friend",
                "Mutual Friends",
            )));
        }
        if let Some(child) = servers.parent().and_then(|parent| parent.parent()) {
            stack.page(&child).set_title(Some(&count(
                mutual_servers.len(),
                "Mutual Server",
                "Mutual Servers",
            )));
        }

        clear_box(friends);
        if mutual_friends.is_empty() {
            friends.append(&placeholder("No friends in common"));
        }
        for friend in mutual_friends {
            let row = self.mutual_row(&friend);
            let weak = Rc::downgrade(self);
            let id = friend.id;
            row.connect_clicked(move |_| {
                if let Some(profile) = weak.upgrade() {
                    profile.dialog.close();
                    let anchor = profile.app.window.clone().upcast::<gtk::Widget>();
                    profile.app.show_profile(id, &anchor);
                }
            });
            self.app.attach_user_menu(&row, friend.id);
            friends.append(&row);
        }
        clear_box(servers);
        if mutual_servers.is_empty() {
            servers.append(&placeholder("No servers in common"));
        }
        for server in mutual_servers {
            let row = self.mutual_row(&server);
            let weak = Rc::downgrade(self);
            let id = server.id;
            row.connect_clicked(move |_| {
                if let Some(profile) = weak.upgrade() {
                    profile.dialog.close();
                    profile.app.select_guild(id);
                }
            });
            servers.append(&row);
        }
    }

    /// Their linked accounts as a grid of cards, two to a row: the
    /// service's logo, the account (and Discord's check when verified),
    /// the service. A card opens the account's page; one with no page
    /// copies the account's name.
    fn connection_grid(self: &Rc<Self>, connections: &[Connection]) -> gtk::Grid {
        // Two equal columns: each card half the profile's width, its name
        // cut short with "…" (in full in the tooltip) rather than widening it.
        let grid = gtk::Grid::new();
        grid.add_css_class("kc-connections");
        grid.set_column_homogeneous(true);
        grid.set_column_spacing(8);
        grid.set_row_spacing(8);
        for (index, connection) in connections.iter().enumerate() {
            let card = self.connection_card(connection);
            card.set_hexpand(true);
            grid.attach(&card, (index % 2) as i32, (index / 2) as i32, 1, 1);
        }
        grid
    }

    fn connection_card(self: &Rc<Self>, connection: &Connection) -> gtk::Button {
        let service = connection.service();
        let card = gtk::Button::new();
        card.add_css_class("kc-connection-card");

        let logo = gtk::Image::from_icon_name(match connection.kind.as_str() {
            "domain" => "web-browser-symbolic",
            _ => "applications-internet-symbolic",
        });
        logo.set_pixel_size(22);
        self.app.connection_logo(&connection.kind, &logo);
        // A fixed square tile, the logo centred in it.
        let tile = gtk::CenterBox::new();
        tile.add_css_class("kc-connection-logo");
        tile.set_size_request(36, 36);
        tile.set_hexpand(false);
        tile.set_halign(gtk::Align::Start);
        tile.set_valign(gtk::Align::Center);
        tile.set_center_widget(Some(&logo));

        let name = gtk::Label::new(Some(&connection.name));
        name.add_css_class("kc-connection-name");
        name.set_xalign(0.0);
        name.set_ellipsize(gtk::pango::EllipsizeMode::End);
        // The grid's half-width decides how much shows; long names end
        // in "…".
        name.set_tooltip_text(Some(&connection.name));
        let name_row = gtk::Box::new(gtk::Orientation::Horizontal, 4);
        name_row.append(&name);
        if connection.verified {
            let check = gtk::Image::from_icon_name("emblem-ok-symbolic");
            check.set_pixel_size(12);
            check.add_css_class("kc-connection-verified");
            check.set_tooltip_text(Some("Verified"));
            name_row.append(&check);
        }
        let kind = gtk::Label::new(Some(&service));
        kind.add_css_class("caption");
        kind.add_css_class("dim-label");
        kind.set_xalign(0.0);
        let text = gtk::Box::new(gtk::Orientation::Vertical, 1);
        text.set_valign(gtk::Align::Center);
        text.set_hexpand(true);
        text.append(&name_row);
        text.append(&kind);

        let url = connection.url();
        let go = gtk::Image::from_icon_name(if url.is_some() {
            "adw-external-link-symbolic"
        } else {
            "edit-copy-symbolic"
        });
        go.set_pixel_size(12);
        go.add_css_class("kc-connection-go");
        // Floats in the corner, taking no room from the name.
        go.set_halign(gtk::Align::End);
        go.set_valign(gtk::Align::Start);
        go.set_can_target(false);

        let row = gtk::Box::new(gtk::Orientation::Horizontal, 12);
        row.append(&tile);
        row.append(&text);
        let layers = gtk::Overlay::new();
        layers.set_child(Some(&row));
        layers.add_overlay(&go);
        card.set_child(Some(&layers));

        match url {
            Some(url) => {
                card.set_tooltip_text(Some(&format!("Open {} on {service}", connection.name)));
                let window = self.app.window.clone();
                card.connect_clicked(move |_| {
                    crate::widgets::open_uri(Some(window.upcast_ref()), &url);
                });
            }
            None => {
                card.set_tooltip_text(Some(&format!("Copy {}", connection.name)));
                let text = connection.name.clone();
                card.connect_clicked(move |card| {
                    card.clipboard().set_text(&text);
                    // A check for a moment: copied.
                    go.set_icon_name(Some("object-select-symbolic"));
                    go.add_css_class("kc-copied");
                    let go = go.clone();
                    glib::timeout_add_local_once(std::time::Duration::from_millis(1400), move || {
                        go.set_icon_name(Some("edit-copy-symbolic"));
                        go.remove_css_class("kc-copied");
                    });
                });
            }
        }
        card
    }

    /// The group DMs in the store that `user` is in, most recent first,
    /// into `list`; each opens its group. Returns how many.
    fn fill_mutual_groups(self: &Rc<Self>, user: Snowflake, list: &gtk::Box) -> usize {
        let groups: Vec<Mutual> = self
            .app
            .with_session(|session| session.store.read(|state| kc_app::profile::mutual_groups(state, user)))
            .unwrap_or_default();
        if groups.is_empty() {
            list.append(&placeholder("No group DMs in common"));
        }
        for group in &groups {
            let row = self.mutual_row(group);
            let weak = Rc::downgrade(self);
            let id = group.id;
            row.connect_clicked(move |_| {
                let Some(profile) = weak.upgrade() else {
                    return;
                };
                let channel = profile
                    .app
                    .with_session(|session| session.store.read(|state| state.channels.get(&id).cloned()))
                    .flatten();
                if let Some(channel) = channel {
                    profile.dialog.close();
                    profile.app.open_channel(channel);
                }
            });
            list.append(&row);
        }
        groups.len()
    }

    fn mutual_row(&self, mutual: &Mutual) -> gtk::Button {
        let avatar = self
            .app
            .images
            .avatar(40, &mutual.name, mutual.icon.as_deref());
        let row = gtk::Box::new(gtk::Orientation::Horizontal, 12);
        match &mutual.status {
            Some(status) => row.append(&avatar_with_status(&avatar, status)),
            None => row.append(&avatar),
        }
        let text = gtk::Box::new(gtk::Orientation::Vertical, 0);
        text.set_valign(gtk::Align::Center);
        let name = gtk::Label::new(Some(&mutual.name));
        name.set_xalign(0.0);
        name.set_ellipsize(gtk::pango::EllipsizeMode::End);
        text.append(&name);
        if let Some(detail) = &mutual.detail {
            let detail = gtk::Label::new(Some(detail));
            detail.set_xalign(0.0);
            detail.set_ellipsize(gtk::pango::EllipsizeMode::End);
            detail.add_css_class("caption");
            detail.add_css_class("dim-label");
            text.append(&detail);
        }
        row.append(&text);
        let button = gtk::Button::new();
        button.add_css_class("flat");
        button.add_css_class("kc-profile-row");
        button.set_child(Some(&row));
        button
    }
}

// -- pieces ------------------------------------------------------------------

/// Closes `dialog` on a left click in the blank space of its `content`
/// (clicks outside it close it in `app.rs`): pressed and let go of there,
/// without moving, so not the end of a drag or of selecting text.
fn close_on_blank(content: &gtk::Overlay, card: &gtk::Box, dialog: &adw::Dialog) {
    let pressed = Rc::new(Cell::new(None::<(f64, f64)>));
    let click = gtk::GestureClick::new();
    click.set_button(gtk::gdk::BUTTON_PRIMARY);
    let (down, inside) = (pressed.clone(), card.downgrade());
    click.connect_pressed(move |click, _, x, y| {
        let blank = click
            .widget()
            .zip(inside.upgrade())
            .is_some_and(|(content, card)| blank_at(&content, card.upcast_ref(), x, y));
        down.set(blank.then_some((x, y)));
    });
    let (inside, dialog) = (card.downgrade(), dialog.downgrade());
    click.connect_released(move |click, _, x, y| {
        let Some((from_x, from_y)) = pressed.take() else {
            return;
        };
        let (Some(content), Some(card), Some(dialog)) = (click.widget(), inside.upgrade(), dialog.upgrade()) else {
            return;
        };
        if !content.drag_check_threshold(from_x as i32, from_y as i32, x as i32, y as i32)
            && blank_at(&content, card.upcast_ref(), x, y)
        {
            dialog.close();
        }
    });
    content.add_controller(click);
}

/// Whether there is nothing but blank space at `x, y` of `content`: only
/// what holds other widgets, or a label beside its text. Anything else
/// (the profile's card, tabs, rows, buttons, scrollbars) is not blank.
fn blank_at(content: &gtk::Widget, card: &gtk::Widget, x: f64, y: f64) -> bool {
    let mut at = content.pick(x, y, gtk::PickFlags::DEFAULT);
    while let Some(widget) = at {
        if widget == *content {
            return true;
        }
        let blank = if let Some(label) = widget.downcast_ref::<gtk::Label>() {
            content
                .compute_point(label, &gtk::graphene::Point::new(x as f32, y as f32))
                .is_some_and(|point| !on_text(label, f64::from(point.x()), f64::from(point.y())))
        } else {
            widget != *card
                && !widget.has_css_class("card")
                && (widget.is::<gtk::Box>()
                    || widget.is::<gtk::ScrolledWindow>()
                    || widget.is::<gtk::Viewport>()
                    || widget.is::<adw::ViewStack>())
        };
        if !blank {
            return false;
        }
        at = widget.parent();
    }
    false
}

/// Whether `x, y` of `label` is on its text, a little around it included.
fn on_text(label: &gtk::Label, x: f64, y: f64) -> bool {
    const AROUND: f64 = 4.0;
    let (left, top) = label.layout_offsets();
    let (_, text) = label.layout().pixel_extents();
    let (left, top) = (f64::from(left + text.x()), f64::from(top + text.y()));
    (left - AROUND..=left + f64::from(text.width()) + AROUND).contains(&x)
        && (top - AROUND..=top + f64::from(text.height()) + AROUND).contains(&y)
}

fn activity_list(activities: &[(String, String)]) -> gtk::Box {
    let list = list_box();
    for (title, details) in activities {
        let item = gtk::Box::new(gtk::Orientation::Vertical, 2);
        item.add_css_class("card");
        let inner = gtk::Box::new(gtk::Orientation::Vertical, 2);
        inner.set_margin_top(10);
        inner.set_margin_bottom(10);
        inner.set_margin_start(12);
        inner.set_margin_end(12);
        inner.append(&wrapped(title, &["heading"]));
        if !details.is_empty() {
            inner.append(&wrapped(details, &["dim-label"]));
        }
        item.append(&inner);
        list.append(&item);
    }
    list
}

fn list_box() -> gtk::Box {
    let list = gtk::Box::new(gtk::Orientation::Vertical, 4);
    list.set_valign(gtk::Align::Start);
    list
}

fn scrolled(child: &gtk::Box) -> gtk::ScrolledWindow {
    let scroll = gtk::ScrolledWindow::new();
    scroll.set_policy(gtk::PolicyType::Never, gtk::PolicyType::Automatic);
    scroll.set_vexpand(true);
    scroll.set_child(Some(child));
    crate::smooth_scroll::attach(&scroll);
    scroll
}

fn placeholder(text: &str) -> gtk::Label {
    let label = gtk::Label::new(Some(text));
    label.add_css_class("dim-label");
    label.set_margin_top(24);
    label
}

fn heading(text: &str) -> gtk::Label {
    let label = gtk::Label::new(Some(text));
    label.set_xalign(0.0);
    label.add_css_class("kc-profile-heading");
    label.set_margin_top(6);
    label
}

fn wrapped(text: &str, classes: &[&str]) -> gtk::Label {
    let label = gtk::Label::new(Some(text));
    label.set_xalign(0.0);
    label.set_wrap(true);
    label.set_wrap_mode(gtk::pango::WrapMode::WordChar);
    for class in classes {
        label.add_css_class(class);
    }
    label
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Blank space in the window closes it; the card, tabs, rows, buttons
    /// and text do not, though a label is as wide as its column.
    #[gtk::test]
    fn only_blank_space_counts_as_blank() {
        if !gtk::is_initialized() {
            return;
        }
        let card = gtk::Box::new(gtk::Orientation::Vertical, 0);
        card.set_size_request(200, 100);
        card.set_valign(gtk::Align::Start);
        let card_scroll = gtk::ScrolledWindow::new();
        card_scroll.set_child(Some(&card));
        card_scroll.set_size_request(200, -1);
        let list = list_box();
        let words = placeholder("No friends in common");
        list.append(&words);
        let row = gtk::Button::with_label("Ada");
        list.append(&row);
        let activity = activity_list(&[("Playing".to_owned(), "a game".to_owned())]);
        list.append(&activity);
        let side = scrolled(&list);
        side.set_hexpand(true);
        let body = gtk::Box::new(gtk::Orientation::Horizontal, 20);
        body.append(&card_scroll);
        body.append(&side);
        let content = gtk::Overlay::new();
        content.set_child(Some(&body));
        let window = gtk::Window::new();
        window.set_default_size(700, 500);
        window.set_child(Some(&content));
        window.present();
        let until = std::time::Instant::now() + std::time::Duration::from_millis(300);
        while std::time::Instant::now() < until {
            while gtk::glib::MainContext::default().iteration(false) {}
            std::thread::sleep(std::time::Duration::from_millis(4));
        }
        let content = content.upcast::<gtk::Widget>();
        let blank = |x: f64, y: f64| blank_at(&content, card.upcast_ref(), x, y);
        let middle = |widget: &gtk::Widget| {
            let bounds = widget.compute_bounds(&content).expect("laid out");
            (f64::from(bounds.x() + bounds.width() / 2.0), f64::from(bounds.y() + bounds.height() / 2.0))
        };
        assert!(!blank(50.0, 50.0), "the card");
        assert!(blank(50.0, f64::from(content.height()) - 5.0), "below the card");
        assert!(blank(210.0, 50.0), "between the card and the lists");
        assert!(blank(450.0, f64::from(content.height()) - 5.0), "below the list");
        let (x, y) = middle(words.upcast_ref());
        assert!(!blank(x, y), "the text itself");
        assert!(blank(240.0, y), "beside the text, in its label");
        let (x, y) = middle(row.upcast_ref());
        assert!(!blank(x, y), "a row");
        let (_, y) = middle(activity.upcast_ref());
        assert!(!blank(680.0, y), "an activity's card, beside its text");
        window.close();
    }
}
