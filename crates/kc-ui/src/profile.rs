//! The profile popout, after Discord's full profile: a card with the banner
//! and the avatar over it on the left; activity, mutual friends and mutual
//! servers on the right. In a server it switches between the server profile
//! and the global one.

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::Rc;

use gtk::glib;
use gtk::prelude::*;
use libadwaita as adw;
use libadwaita::prelude::*;
use serde_json::Value;

use kc_core::Snowflake;
use kc_http::cdn;
use kc_state::board::{GameInfo, Widget};
use kc_state::recent::{Recent, Sign};
use kc_state::{Relationship, permissions};

use crate::content::StateResolver;
use crate::members::friendly_date_ms;
use crate::moving::{Layer, Place, Scene};
use crate::nitro::{Backdrop, Shade};
use crate::nitro_colors::ProfileColors;
use crate::rich;
use crate::shell::AppState;
use crate::video_setup::spawn_local;
use crate::widgets::{avatar_with_status, clear_box, hex_color, status_label};

// The sizes of Discord's own window, in pixels.
const WINDOW_WIDTH: i32 = 962;
const WINDOW_HEIGHT: i32 = 800;
/// Around what is in the window; the card goes down to its lower edge.
const AROUND: i32 = 48;
const BETWEEN: i32 = 32;
const CORNERS: f32 = 16.0;
const BANNER_HEIGHT: i32 = 140;
const AVATAR_SIZE: i32 = 120;
/// Beside what is in the card.
const INSIDE: i32 = 32;
/// The banner, the lower half of the avatar, and room under it.
const HEADER_HEIGHT: i32 = BANNER_HEIGHT + AVATAR_SIZE / 2 + 20;
/// Left free around the window: a frame sticks out this far above it.
const ROOM_ABOVE: i32 = 54;
const ROOM_BESIDE: i32 = 24;
/// Least height of the status bubble, which starts just above the banner's
/// lower edge.
const STATUS_HEIGHT: i32 = 30;
const STATUS_TOP: i32 = BANNER_HEIGHT - 8;
/// The status wraps to at most this many lines before it is shortened.
const STATUS_MAX_LINES: i32 = 6;

thread_local! {
    /// The games seen on a Board.
    static GAMES: RefCell<HashMap<Snowflake, GameInfo>> = RefCell::new(HashMap::new());
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum View {
    Server,
    Global,
}

/// One of the two looks: the global profile, or the server's version.
#[derive(Clone, Default)]
struct Look {
    avatar: String,
    banner: Option<String>,
    color: Option<u32>,
    bio: String,
    pronouns: String,
    /// The two colours they picked for it.
    theme: Option<[u32; 2]>,
    /// What is around the avatar, plays over the card, and is around it.
    around: Option<kc_state::Decoration>,
    effect: Option<Snowflake>,
    frame: Option<Snowflake>,
}

struct Model {
    user_id: Snowflake,
    guild: Option<Snowflake>,
    /// They are a member of `guild`, so it has a server profile for them.
    in_guild: bool,
    guild_name: String,
    guild_icon: Option<String>,
    username: String,
    /// The global display name: `global_name`, else the username.
    global_name: String,
    /// How their name is drawn, and the tag they wear.
    name_look: crate::name_extras::NameLook,
    name_style: Option<kc_state::NameStyle>,
    tag: Option<kc_state::ServerTag>,
    server_nick: Option<String>,
    friend_nick: Option<String>,
    status: String,
    /// The custom status, else the activity, else "Online" and the like.
    status_text: String,
    /// When they were last seen, while they are offline.
    last_seen: Option<String>,
    /// The custom status's emoji, drawn ahead of `status_text`.
    status_emoji: Option<kc_state::StatusEmoji>,
    is_me: bool,
    bot: bool,
    relationship: Option<u8>,
    friends_since: Option<u64>,
    roles: Vec<(String, u32)>,
    created_ms: u64,
    joined_ms: Option<u64>,
    /// Whether we may set their nickname in this server.
    can_server_nick: bool,
    global: Look,
    server: Look,
    note: String,
    /// How a bot's app can be added, once the profile has said.
    install: Option<crate::add_app::Install>,
    /// The kinds of client they are on now (`desktop`, `mobile`, `web`).
    devices: Vec<String>,
    /// Their linked accounts, once the profile has said.
    connections: Vec<Connection>,
}

/// An account linked to their profile (`connected_accounts`).
#[derive(Clone, Debug, PartialEq)]
struct Connection {
    kind: String,
    id: String,
    name: String,
    verified: bool,
}

impl Connection {
    fn from_value(value: &Value) -> Option<Self> {
        Some(Self {
            kind: value["type"].as_str()?.to_owned(),
            id: value["id"].as_str().unwrap_or_default().to_owned(),
            name: value["name"].as_str()?.to_owned(),
            verified: value["verified"].as_bool().unwrap_or(false),
        })
    }

    /// The service's name, as Discord shows it.
    fn service(&self) -> String {
        match self.kind.as_str() {
            "amazon-music" => "Amazon Music".to_owned(),
            "battlenet" => "Battle.net".to_owned(),
            "letterboxd" => "Letterboxd".to_owned(),
            "samsung" => "Samsung Galaxy".to_owned(),
            "skype" => "Skype".to_owned(),
            "bluesky" => "Bluesky".to_owned(),
            "bungie" => "Bungie.net".to_owned(),
            "crunchyroll" => "Crunchyroll".to_owned(),
            "domain" => "Domain".to_owned(),
            "ebay" => "eBay".to_owned(),
            "epicgames" => "Epic Games".to_owned(),
            "facebook" => "Facebook".to_owned(),
            "github" => "GitHub".to_owned(),
            "instagram" => "Instagram".to_owned(),
            "leagueoflegends" => "League of Legends".to_owned(),
            "mastodon" => "Mastodon".to_owned(),
            "paypal" => "PayPal".to_owned(),
            "playstation" | "playstation-stg" => "PlayStation".to_owned(),
            "reddit" => "Reddit".to_owned(),
            "riotgames" => "Riot Games".to_owned(),
            "roblox" => "Roblox".to_owned(),
            "spotify" => "Spotify".to_owned(),
            "steam" => "Steam".to_owned(),
            "tiktok" => "TikTok".to_owned(),
            "twitch" => "Twitch".to_owned(),
            "twitter" => "X".to_owned(),
            "xbox" => "Xbox".to_owned(),
            "youtube" => "YouTube".to_owned(),
            other => {
                let mut name = other.to_owned();
                if let Some(first) = name.get_mut(..1) {
                    first.make_ascii_uppercase();
                }
                name
            }
        }
    }

    /// Their page on the service, where it has one Kubecord can name.
    fn url(&self) -> Option<String> {
        let name = &self.name;
        let id = &self.id;
        Some(match self.kind.as_str() {
            "github" => format!("https://github.com/{name}"),
            "twitch" => format!("https://www.twitch.tv/{name}"),
            "reddit" => format!("https://www.reddit.com/user/{name}"),
            "steam" => format!("https://steamcommunity.com/profiles/{id}"),
            "youtube" => format!("https://www.youtube.com/channel/{id}"),
            "spotify" => format!("https://open.spotify.com/user/{id}"),
            "twitter" => format!("https://x.com/{name}"),
            "bluesky" => format!("https://bsky.app/profile/{name}"),
            "tiktok" => format!("https://www.tiktok.com/@{name}"),
            "domain" => format!("https://{name}"),
            "mastodon" => {
                let (user, server) = name.trim_start_matches('@').split_once('@')?;
                format!("https://{server}/@{user}")
            }
            _ => return None,
        })
    }
}

impl Model {
    fn look(&self, view: View) -> &Look {
        match view {
            View::Server if self.has_server_profile() => &self.server,
            _ => &self.global,
        }
    }

    fn has_server_profile(&self) -> bool {
        self.guild.is_some() && self.in_guild
    }

    /// The name at the top of the card for `view`.
    fn shown_name(&self, view: View) -> String {
        let server = (view == View::Server)
            .then(|| self.server_nick.clone())
            .flatten();
        server
            .or_else(|| self.friend_nick.clone())
            .filter(|name| !name.is_empty())
            .unwrap_or_else(|| self.global_name.clone())
    }
}

struct Mutual {
    id: Snowflake,
    name: String,
    detail: Option<String>,
    icon: Option<String>,
    status: Option<String>,
}

struct Profile {
    app: Rc<AppState>,
    dialog: adw::Dialog,
    parts: Parts,
    view: Cell<View>,
    model: RefCell<Model>,
    /// Closed for the avatar's viewer, and back once that closes.
    away: Cell<bool>,
}

/// What of the window stays while the rest is made anew (it is, up to three
/// times while a profile opens), so that nothing that moves starts again.
struct Parts {
    /// The window with its colours, and the card with its own.
    window: gtk::Overlay,
    window_back: Backdrop,
    window_styles: gtk::CssProvider,
    /// Holds the card, and its frame behind and before it.
    place: gtk::Overlay,
    card: gtk::Overlay,
    card_back: Backdrop,
    card_styles: gtk::CssProvider,
    header: gtk::Overlay,
    banner: gtk::Overlay,
    plain: gtk::DrawingArea,
    plain_color: Rc<Cell<u32>>,
    /// The part that scrolls.
    scroll: gtk::ScrolledWindow,
    /// What is shown now, each with what it was made from.
    picture: Shown<String>,
    face: Shown<(String, Option<Snowflake>, String, String)>,
    effect: Shown<Snowflake>,
    frame: Shown<Snowflake>,
    bubble: RefCell<Option<gtk::Box>>,
    colors: Cell<Option<ProfileColors>>,
}

/// Widgets, and what they were made from.
struct Shown<Of>(RefCell<Option<Of>>, RefCell<Vec<gtk::Widget>>);

impl<Of: PartialEq> Shown<Of> {
    fn nothing() -> Self {
        Self(RefCell::new(None), RefCell::new(Vec::new()))
    }

    /// Whether what is there is not made from `of`. It is taken out of `from`
    /// then.
    fn change(&self, of: Option<Of>, from: &gtk::Overlay) -> bool {
        if *self.0.borrow() == of {
            return false;
        }
        self.0.replace(of);
        for old in self.1.take() {
            from.remove_overlay(&old);
        }
        true
    }

    fn is(&self, of: &Of) -> bool {
        self.0.borrow().as_ref() == Some(of)
    }

    fn put(&self, widget: impl IsA<gtk::Widget>) {
        self.1.borrow_mut().push(widget.upcast());
    }
}

impl Parts {
    fn new(card_width: i32) -> Self {
        let plain_color = Rc::new(Cell::new(0));
        let plain = gtk::DrawingArea::new();
        plain.set_content_height(BANNER_HEIGHT);
        let color = plain_color.clone();
        plain.set_draw_func(move |_, cairo, _, _| {
            let [red, green, blue] = crate::nitro_colors::rgb(color.get()).map(f64::from);
            cairo.set_source_rgb(red, green, blue);
            let _ = cairo.paint();
        });
        let banner = gtk::Overlay::new();
        banner.add_css_class("kc-profile-top");
        banner.set_child(Some(&plain));
        let room = gtk::Box::new(gtk::Orientation::Vertical, 0);
        room.set_size_request(-1, HEADER_HEIGHT);
        banner.set_valign(gtk::Align::Start);
        room.append(&banner);
        let header = gtk::Overlay::new();
        header.set_child(Some(&room));
        Profile::place_bubble(&header);

        let scroll = gtk::ScrolledWindow::new();
        scroll.set_policy(gtk::PolicyType::Never, gtk::PolicyType::Automatic);
        scroll.set_vexpand(true);
        crate::smooth_scroll::attach(&scroll);
        let column = gtk::Box::new(gtk::Orientation::Vertical, 0);
        column.append(&header);
        column.append(&scroll);

        let card = gtk::Overlay::new();
        card.add_css_class("kc-profile-card");
        card.set_overflow(gtk::Overflow::Hidden);
        let card_back = Backdrop::new(0.0);
        card.set_child(Some(&card_back));
        card.add_overlay(&column);
        card.set_measure_overlay(&column, true);

        let place = gtk::Overlay::new();
        place.set_size_request(card_width, -1);
        place.set_child(Some(&card));

        let window = gtk::Overlay::new();
        window.add_css_class("kc-profile-window");
        let window_back = Backdrop::new(CORNERS);
        window.set_child(Some(&window_back));

        Self {
            window_styles: crate::nitro::own_styles(&window),
            card_styles: crate::nitro::own_styles(&card),
            window,
            window_back,
            place,
            card,
            card_back,
            header,
            banner,
            plain,
            plain_color,
            scroll,
            picture: Shown::nothing(),
            face: Shown::nothing(),
            effect: Shown::nothing(),
            frame: Shown::nothing(),
            bubble: RefCell::new(None),
            colors: Cell::new(None),
        }
    }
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
        // How the web client asks for the profile from where it was opened.
        let kind = match (is_me, user_bar) {
            (true, true) => kc_http::client::ProfileKind::AccountPopout,
            (true, false) => kc_http::client::ProfileKind::SelfPopout { guild },
            (false, _) => kc_http::client::ProfileKind::Popout {
                guild,
                bot: model.bot,
            },
        };
        let activities = self.profile_activities(user_id);

        let dialog = adw::Dialog::new();
        dialog.set_title("Profile");
        dialog.add_css_class("kc-profile");
        let width = WINDOW_WIDTH.min(self.window.width() - 2 * ROOM_BESIDE).max(400);
        // As wide as in Discord's window of that width.
        let card_width = ((0.455 * f64::from(width) - 43.68) as i32).clamp(300, 400);
        let profile = Rc::new(Profile {
            app: self.clone(),
            dialog: dialog.clone(),
            parts: Parts::new(card_width),
            view: Cell::new(if guild.is_some() {
                View::Server
            } else {
                View::Global
            }),
            model: RefCell::new(model),
            away: Cell::new(false),
        });
        profile.render();

        // Activity and mutuals; your own profile has no mutuals.
        let stack = adw::ViewStack::new();
        stack.set_vexpand(true);
        // First, as in Discord's window; only for who has something on it.
        let board = list_box();
        let board_page = stack.add_titled(&scrolled(&board), Some("board"), "Board");
        board_page.set_visible(false);
        let doing = gtk::Box::new(gtk::Orientation::Vertical, 8);
        doing.set_valign(gtk::Align::Start);
        if !activities.is_empty() {
            let now = list_box();
            doing.append(&now);
            profile.show_cards("Current activity", activities.clone(), &now);
        }
        let lately = list_box();
        lately.append(&crate::widgets::list_loader());
        doing.append(&lately);
        stack.add_titled(&scrolled(&doing), Some("activity"), "Activity");
        stack.set_visible_child_name("activity");
        let friends = list_box();
        let servers = list_box();
        if !is_me {
            friends.append(&crate::widgets::list_loader());
            servers.append(&crate::widgets::list_loader());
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
        }
        let switcher = adw::InlineViewSwitcher::new();
        switcher.set_stack(Some(&stack));
        switcher.add_css_class("flat");
        switcher.add_css_class("kc-profile-tabs");
        switcher.add_css_class("kc-mutual-tabs");
        // Clear of the close button in the corner.
        // Each tab as wide as its title, so none is cut short.
        switcher.set_homogeneous(false);
        switcher.set_halign(gtk::Align::Start);
        let side = gtk::Box::new(gtk::Orientation::Vertical, 10);
        side.set_hexpand(true);
        side.set_margin_bottom(BETWEEN);
        // More tabs than there is room for can be scrolled to, by wheel too.
        let tabs = gtk::ScrolledWindow::new();
        tabs.set_policy(gtk::PolicyType::External, gtk::PolicyType::Never);
        let port = gtk::Viewport::new(None::<&gtk::Adjustment>, None::<&gtk::Adjustment>);
        port.set_hscroll_policy(gtk::ScrollablePolicy::Natural);
        port.set_scroll_to_focus(true);
        port.set_child(Some(&switcher));
        tabs.set_child(Some(&port));
        let wheel = gtk::EventControllerScroll::new(gtk::EventControllerScrollFlags::VERTICAL);
        wheel.set_propagation_phase(gtk::PropagationPhase::Capture);
        let along = tabs.hadjustment();
        wheel.connect_scroll(move |_, _, by| {
            along.set_value(along.value() + 40.0 * by);
            glib::Propagation::Stop
        });
        tabs.add_controller(wheel);
        side.append(&tabs);
        side.append(&stack);

        let body = gtk::Box::new(gtk::Orientation::Horizontal, BETWEEN);
        body.set_margin_top(AROUND);
        body.set_margin_start(AROUND);
        body.set_margin_end(AROUND);
        body.append(&profile.parts.place);
        body.append(&side);
        let close = gtk::Button::from_icon_name("window-close-symbolic");
        close.add_css_class("circular");
        close.add_css_class("osd");
        close.set_tooltip_text(Some("Close"));
        close.set_halign(gtk::Align::End);
        close.set_valign(gtk::Align::Start);
        close.set_margin_top(8);
        close.set_margin_end(8);
        let target = dialog.clone();
        close.connect_clicked(move |_| {
            target.close();
        });
        let window = &profile.parts.window;
        window.add_overlay(&body);
        window.set_measure_overlay(&body, true);
        window.add_overlay(&close);
        window.set_margin_top(ROOM_ABOVE);
        window.set_margin_bottom(ROOM_ABOVE);
        window.set_margin_start(ROOM_BESIDE);
        window.set_margin_end(ROOM_BESIDE);
        let overlay = gtk::Overlay::new();
        overlay.set_child(Some(window));
        dialog.set_child(Some(&overlay));
        close_on_blank(&overlay, &profile.parts.card, &dialog);
        dialog.set_content_width(width + 2 * ROOM_BESIDE);
        dialog.set_content_height(WINDOW_HEIGHT + 2 * ROOM_ABOVE);

        // The widgets hold the profile weakly; this keeps it until closed.
        let holder = RefCell::new(Some(profile.clone()));
        dialog.connect_closed(move |_| {
            // Only out of the way of the avatar's viewer: it comes back.
            if holder.borrow().as_ref().is_some_and(|profile| profile.away.get()) {
                return;
            }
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
                let widgets = kc_state::board::widgets(data);
                if !widgets.is_empty() {
                    profile.show_board(widgets, &board);
                    board_page.set_visible(true);
                    // It is the first tab: opened with, unless they have
                    // gone to another one by now.
                    if stack.visible_child_name().is_some_and(|name| name == "activity") {
                        stack.set_visible_child_name("board");
                    }
                }
                if !is_me {
                    profile.fill_mutuals(data, &stack, &friends, &servers);
                }
            }
        };
        let recent_list = lately.clone();
        let not_loaded: Rc<dyn Fn(&str)> = Rc::new(move |message: &str| {
            clear_box(&friends);
            clear_box(&servers);
            clear_box(&lately);
            friends.append(&placeholder(message));
            lately.append(&placeholder(message));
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
        let fill_recent = {
            let (weak, http, lately) = (Rc::downgrade(&profile), http.clone(), recent_list);
            let alone = activities.is_empty();
            move |app: &Rc<Self>| {
                spawn_local(app, async move { http.user_outbox(user_id).await }, move |_, result| {
                    let Some(profile) = weak.upgrade() else { return };
                    match result {
                        Ok(outbox) => profile.show_recent(&outbox, &lately, alone),
                        Err(_) => {
                            clear_box(&lately);
                            lately.append(&placeholder("Could not load the recent activity"));
                        }
                    }
                });
            }
        };
        // Shown in the last few minutes: no need to ask Discord again.
        if let Some(data) = http.cached_profile(user_id, guild) {
            fill_recent(self);
            show(&data);
            return;
        }
        let fetch = {
            let not_loaded = not_loaded.clone();
            move |app: &Rc<Self>| {
                fill_recent(app);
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
        store.read(|state| {
            let user = state.users.get(&user_id)?;
            let me = state.my_id();
            let member = guild.and_then(|guild| state.member(guild, user_id));
            let guild_info = guild.and_then(|guild| state.guilds.get(&guild));
            let mut roles: Vec<&kc_state::Role> = member
                .map(|member| {
                    member
                        .roles
                        .iter()
                        .filter_map(|role| state.role(guild?, *role))
                        .collect()
                })
                .unwrap_or_default();
            roles.sort_by_key(|role| std::cmp::Reverse(role.position));
            let relationship = state.relationships.get(&user_id);
            let global_avatar = cdn::user_avatar(user_id, user.avatar.as_deref(), 160);
            let server_avatar = match (guild, member.and_then(|member| member.avatar.as_deref())) {
                (Some(guild), Some(hash)) => cdn::member_avatar(guild, user_id, hash, 160),
                _ => global_avatar.clone(),
            };
            let can_server_nick = match (guild_info, me) {
                (Some(guild_info), Some(me)) => {
                    let my_roles = state
                        .member(guild_info.id, me)
                        .map(|member| member.roles.clone())
                        .unwrap_or_default();
                    let perms = permissions::base(guild_info, me, &my_roles);
                    let top = |roles: &[Snowflake]| {
                        roles
                            .iter()
                            .filter_map(|role| state.role(guild_info.id, *role))
                            .map(|role| role.position)
                            .max()
                            .unwrap_or(0)
                    };
                    if guild_info.owner_id == Some(me) || perms & permissions::ADMINISTRATOR != 0 {
                        true
                    } else if me == user_id {
                        perms & (permissions::CHANGE_NICKNAME | permissions::MANAGE_NICKNAMES) != 0
                    } else {
                        perms & permissions::MANAGE_NICKNAMES != 0
                            && guild_info.owner_id != Some(user_id)
                            && top(&my_roles)
                                > top(member.map(|member| member.roles.as_slice()).unwrap_or(&[]))
                    }
                }
                _ => false,
            };
            // Your own custom status lives in your settings; anyone else's in
            // their presence.
            let status_line = if me == Some(user_id) {
                state
                    .custom_status
                    .as_ref()
                    .map(kc_state::CustomStatus::line)
                    .filter(|line| line.emoji.is_some() || !line.text.is_empty())
            } else {
                state
                    .presence(user_id)
                    .and_then(|presence| presence.status_line())
            };
            Some(Model {
                user_id,
                guild,
                in_guild: member.is_some(),
                guild_name: guild_info
                    .map(|guild| guild.name.clone())
                    .unwrap_or_default(),
                guild_icon: guild_info.and_then(|guild| {
                    guild
                        .icon
                        .as_deref()
                        .map(|hash| cdn::guild_icon(guild.id, hash, 32))
                }),
                username: user.username.clone(),
                global_name: user.display_name().to_owned(),
                name_look: crate::name_extras::NameLook::of(state, guild, user),
                name_style: state.name_style(guild, user).cloned(),
                tag: user.server_tag(),
                server_nick: member.and_then(|member| member.nick.clone()),
                friend_nick: relationship.and_then(|relationship| relationship.nickname.clone()),
                status: state.dot_status(user_id),
                status_text: status_line
                    .as_ref()
                    .map(|line| line.text.clone())
                    .filter(|text| !text.is_empty())
                    .unwrap_or_else(|| status_label(&state.dot_status(user_id)).to_owned()),
                last_seen: crate::last_seen::seen(state, user_id),
                status_emoji: status_line.and_then(|line| line.emoji),
                is_me: me == Some(user_id),
                bot: user.bot == Some(true),
                relationship: relationship.map(|relationship| relationship.kind),
                friends_since: relationship
                    .filter(|relationship| relationship.kind == Relationship::FRIEND)
                    .and_then(|relationship| relationship.since.as_deref())
                    .and_then(kc_state::time::iso_to_unix_millis),
                roles: roles
                    .into_iter()
                    .map(|role| (role.name.clone(), role.color))
                    .collect(),
                created_ms: user_id.timestamp(),
                joined_ms: member
                    .and_then(|member| member.joined_at.as_deref())
                    .and_then(kc_state::time::iso_to_unix_millis),
                can_server_nick,
                global: Look {
                    avatar: global_avatar,
                    around: state.decoration(None, user),
                    ..Look::default()
                },
                server: Look {
                    avatar: server_avatar,
                    around: state.decoration(guild, user),
                    ..Look::default()
                },
                note: String::new(),
                install: None,
                devices: state.devices_of(user_id),
                connections: Vec::new(),
            })
        })
    }

    /// What they do right now, as cards.
    fn profile_activities(&self, user_id: Snowflake) -> Vec<Recent> {
        self.active()
            .and_then(|(_, _, store)| {
                store.read(|state| state.presence(user_id).map(|presence| kc_state::recent::doing(&presence.activities)))
            })
            .unwrap_or_default()
    }
}

impl AppState {
    /// Development aid (`profile-avatar`): clicks the avatar of the open
    /// profile, closes the viewer, and checks the profile is back.
    pub(crate) fn profile_avatar_check(self: &Rc<Self>) {
        let app = self.clone();
        glib::spawn_future_local(async move {
            use libadwaita::prelude::AdwApplicationWindowExt;
            let mut good = true;
            let mut check = |what: &str, ok: bool| {
                eprintln!("profile-avatar: {}{what}", if ok { "" } else { "FAULT: " });
                good &= ok;
            };
            let under = |class: &str| {
                crate::rail::descendants(app.window.upcast_ref())
                    .into_iter()
                    .find(|widget| widget.has_css_class(class) && widget.is_mapped())
            };
            let open = || app.window.visible_dialog().is_some();
            app.capture.borrow_mut().media_in_window = true;
            check("the profile is open", crate::steady::until(|| open() && under("kc-profile-status").is_some()).await);
            let click = under("kc-profile-status").and_then(|ring| {
                let all = ring.observe_controllers();
                (0..all.n_items()).filter_map(|n| all.item(n).and_downcast::<gtk::GestureClick>()).find(|click| click.button() == 1)
            });
            check("the avatar can be clicked", click.is_some());
            if let Some(click) = click {
                click.emit_by_name::<()>("released", &[&1i32, &5.0f64, &5.0f64]);
            }
            check("its viewer is there, with nothing over it", crate::steady::until(|| under("kc-media-viewer").is_some() && !open()).await);
            if std::env::var_os("KUBECORD_VIEW_HOLD").is_some() {
                return;
            }
            app.demo_media_overlay("close");
            check("closed, the profile is back", crate::steady::until(|| under("kc-media-viewer").is_none() && open()).await);
            check("and its avatar", crate::steady::until(|| under("kc-profile-status").is_some()).await);
            // Looked at for so long: from less than the profile takes to go,
            // to well after it is gone and could have been emptied.
            for delay in [0_u64, 1, 30, 60, 100, 150, 200, 250, 300, 400, 1500] {
                let click = under("kc-profile-status").and_then(|ring| {
                    let all = ring.observe_controllers();
                    (0..all.n_items()).filter_map(|n| all.item(n).and_downcast::<gtk::GestureClick>()).find(|click| click.button() == 1)
                });
                let Some(click) = click else {
                    check(&format!("{delay} ms: an avatar to click"), false);
                    break;
                };
                click.emit_by_name::<()>("released", &[&1i32, &5.0f64, &5.0f64]);
                if delay > 0 {
                    crate::steady::wait(delay).await;
                }
                app.demo_media_overlay("close");
                crate::steady::wait(900).await;
                let avatar = under("kc-profile-status");
                // Every widget on the way up shown, and of some size.
                let mut at = avatar.clone();
                let mut hidden = None;
                while let Some(widget) = at {
                    if !widget.is_child_visible() || widget.opacity() < 1.0 || widget.width() == 0 {
                        hidden = Some(widget.type_().to_string());
                    }
                    at = widget.parent();
                }
                check(&format!("{delay} ms: the profile is back ({}, hidden by {hidden:?}, animations {})", avatar.is_some(), adw::is_animations_enabled(&app.window)), open() && avatar.is_some() && hidden.is_none());
            }
            if std::env::var_os("KUBECORD_PROFILE_HOLD").is_some() {
                crate::steady::wait(1500).await;
                let mut at = under("kc-profile-status");
                while let Some(widget) = at {
                    let size = widget.compute_bounds(&app.window).map(|b| (b.x() as i32, b.y() as i32, b.width() as i32, b.height() as i32));
                    eprintln!("profile-avatar: {} opacity {} child {} at {size:?}", widget.type_(), widget.opacity(), widget.is_child_visible());
                    at = widget.parent();
                }
                return;
            }
            if let Some(dialog) = app.window.visible_dialog() {
                dialog.close();
            }
            check("and closes for good", crate::steady::until(|| !open()).await);
            eprintln!("profile-avatar: {}", if good { "PASS" } else { "FAIL" });
            app.window.close();
        });
    }
}

impl Profile {
    /// Rebuilds the card for the current view.
    fn render(self: &Rc<Self>) {
        let model = self.model.borrow();
        let view = self.view.get();
        self.colour(model.look(view));
        self.header(&model, view);
        let body = self.body(&model, view);
        self.parts.scroll.set_child(Some(&body));
        self.ornaments(model.look(view));
    }

    /// The colours of the window and the card.
    fn colour(&self, look: &Look) {
        let parts = &self.parts;
        let (themed, backdrop) = {
            let prefs = self.app.capture.borrow();
            (prefs.profile_colors, prefs.profile_backdrop)
        };
        let colors = look.theme.filter(|_| themed).map(|[primary, secondary]| ProfileColors::of(primary, secondary));
        let behind = look.banner.as_deref().filter(|_| backdrop).map(|banner| cdn::in_size(banner, 1024));
        parts.window_back.set_picture(&self.app.images, behind.as_deref());
        if parts.colors.replace(colors) == colors {
            return;
        }
        let Some(colors) = colors else {
            parts.window.remove_css_class("kc-profile-tinted");
            parts.window_back.set_shade(None);
            parts.card_back.set_shade(None);
            parts.window_styles.load_from_string("");
            parts.card_styles.load_from_string("");
            return;
        };
        parts.window.add_css_class("kc-profile-tinted");
        parts.window_back.set_shade(Some(Shade { colors: colors.window, from: 0.0, to: Some(300.0) }));
        parts.card_back.set_shade(Some(Shade { colors: colors.card, from: BANNER_HEIGHT as f32, to: None }));
        let hex = |color| hex_color(crate::nitro_colors::number(color));
        let (text, press) = if colors.light { ("black", "white") } else { ("white", "black") };
        let plate = if colors.light { "rgb(255 255 255 / 72%)" } else { "rgb(255 255 255 / 8%)" };
        parts.window_styles.load_from_string(&format!(
            "* {{ color: {text}; --window-fg-color: {text}; --view-fg-color: {text}; --card-fg-color: {text}; \
             --card-bg-color: {plate}; --kc-button: {}; --kc-press: {press}; --kc-card: {}; }}",
            hex(colors.button),
            hex(colors.card[0]),
        ));
    }

    /// The effect that plays over the card, and the frame around it.
    fn ornaments(self: &Rc<Self>, look: &Look) {
        let parts = &self.parts;
        let (effects, frames) = {
            let prefs = self.app.capture.borrow();
            (prefs.profile_effects, prefs.profile_frames)
        };
        let effect = look.effect.filter(|_| effects);
        if parts.effect.change(effect, &parts.card)
            && let Some(sku) = effect
        {
            let weak = Rc::downgrade(self);
            self.app.profile_effect(sku, move |scene| {
                let Some(profile) = weak.upgrade().filter(|profile| profile.parts.effect.is(&sku)) else { return };
                profile.parts.card.add_overlay(&scene);
                profile.parts.effect.put(scene);
            });
        }
        let frame = look.frame.filter(|_| frames);
        if parts.frame.change(frame, &parts.place)
            && let Some(sku) = frame
        {
            let weak = Rc::downgrade(self);
            self.app.profile_frame(sku, move |behind, before| {
                let Some(profile) = weak.upgrade().filter(|profile| profile.parts.frame.is(&sku)) else { return };
                let parts = &profile.parts;
                parts.place.add_overlay(&behind);
                parts.place.add_overlay(&before);
                // Under the card, which is drawn first otherwise.
                behind.insert_before(&parts.place, Some(&parts.card));
                parts.frame.put(behind);
                parts.frame.put(before);
            });
        }
    }

    fn header(self: &Rc<Self>, model: &Model, view: View) {
        let look = model.look(view);
        let parts = &self.parts;
        parts.plain_color.set(look.color.unwrap_or_else(|| fallback_color(model.user_id)));
        parts.plain.queue_draw();
        let banner = look.banner.clone().filter(|_| self.app.capture.borrow().profile_banners);
        if parts.picture.change(banner.clone(), &parts.banner)
            && let Some(url) = &banner
        {
            let moving = cdn::moving(url, 600).filter(|_| self.app.capture.borrow().moving_banners);
            let layer = Layer { moving, still: Some(url.clone()), place: Place::Fill, timing: None };
            let picture = Scene::new(&self.app.images, vec![layer], true);
            parts.banner.add_overlay(&picture);
            parts.picture.put(picture);
        }

        let name = model.shown_name(view);
        let made_from = (look.avatar.clone(), look.around.map(|around| around.sku_id), model.status.clone(), name.clone());
        if parts.face.change(Some(made_from), &parts.header) {
            let avatar = self.app.images.avatar(AVATAR_SIZE, &name, Some(&look.avatar));
            avatar.add_css_class("kc-profile-avatar");
            let worn = self.app.wear(&avatar, Some(&look.avatar), look.around, true);
            let ring = avatar_with_status(&worn, &model.status);
            ring.add_css_class("kc-profile-status");
            self.avatar_opens(&ring, &look.avatar);
            ring.set_halign(gtk::Align::Start);
            ring.set_valign(gtk::Align::Start);
            ring.set_margin_start(INSIDE);
            ring.set_margin_top(BANNER_HEIGHT - AVATAR_SIZE / 2);
            parts.header.add_overlay(&ring);
            parts.face.put(ring);
        }

        // The status in a bubble beside the avatar. It wraps and grows
        // downwards, and upwards once there is no more room.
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
        if let Some(old) = parts.bubble.replace(Some(bubble.clone())) {
            parts.header.remove_overlay(&old);
        }
        parts.header.add_overlay(&bubble);
    }

    /// Where the status bubble goes.
    fn place_bubble(header: &gtk::Overlay) {
        header.connect_get_child_position(|header, widget| {
            if !widget.has_css_class("kc-status-bubble") {
                return None;
            }
            let x = INSIDE + AVATAR_SIZE + 20;
            let room = (header.width() - x - 16).max(40);
            let (least, natural, _, _) = widget.measure(gtk::Orientation::Horizontal, -1);
            let width = natural.min(room).max(least);
            let (least, natural, _, _) = widget.measure(gtk::Orientation::Vertical, width);
            let height = natural.max(least);
            let y = STATUS_TOP.min(HEADER_HEIGHT - 8 - height).max(4);
            Some(gtk::gdk::Rectangle::new(x, y, width, height))
        });
    }

    /// A click on the avatar shows it at its full size, as media in the
    /// chat is; a right click has the same menu.
    fn avatar_opens(self: &Rc<Self>, ring: &impl IsA<gtk::Widget>, shown: &str) {
        use crate::media_menu::{MediaLinks, MediaType};
        let (url, moves) = cdn::full_size(shown);
        let links = MediaLinks {
            link: url.clone(),
            file: Some(url.clone()),
            kind: if moves { MediaType::Gif } else { MediaType::Image },
        };
        self.app.attach_media_menu(ring, links.clone());
        ring.set_cursor_from_name(Some("pointer"));
        ring.set_tooltip_text(Some("View Avatar"));
        let click = gtk::GestureClick::new();
        let (weak, preview) = (Rc::downgrade(self), shown.to_owned());
        click.connect_released(move |_, _, _, _| {
            if let Some(profile) = weak.upgrade() {
                profile.view_avatar(&url, &preview, moves, links.clone());
            }
        });
        ring.add_controller(click);
    }

    fn view_avatar(self: &Rc<Self>, url: &str, preview: &str, moves: bool, links: crate::media_menu::MediaLinks) {
        use crate::media_overlay::{ItemKind, MediaItem};
        if !self.app.media_in_window() {
            return self.app.show_image(url, preview);
        }
        let item = MediaItem {
            kind: if moves { ItemKind::AnimatedGif } else { ItemKind::Image },
            url: url.to_owned(),
            preview: preview.to_owned(),
            size: None,
            links,
            hidden: None,
        };
        // The profile waits until it closes: what moves in it would be drawn
        // and blurred behind the picture all the while.
        let profile = self.clone();
        let opened = self.app.open_picture_overlay(item, move || {
            profile.away.set(false);
            profile.dialog.remove_css_class(crate::leaks::COMES_BACK);
            profile.dialog.present(Some(&profile.app.window));
        });
        if opened {
            self.away.set(true);
            self.dialog.add_css_class(crate::leaks::COMES_BACK);
            self.dialog.force_close();
        } else {
            self.app.show_image(url, preview);
        }
    }

    fn body(self: &Rc<Self>, model: &Model, view: View) -> gtk::Box {
        let look = model.look(view);
        let body = gtk::Box::new(gtk::Orientation::Vertical, 8);
        body.set_margin_start(INSIDE);
        body.set_margin_end(INSIDE);
        body.set_margin_bottom(INSIDE);

        // The name shown, then the original names so they are never lost.
        let shown = model.shown_name(view);
        let dark = self.parts.colors.get().map_or_else(|| adw::StyleManager::default().is_dark(), |colors| !colors.light);
        if let Some(name) = model.name_style.as_ref().and_then(|style| self.app.fancy_name(&shown, style, dark)) {
            name.add_css_class("title-2");
            body.append(&name);
        } else {
            let title = wrapped(&shown, &["title-2"]);
            title.set_markup(&self.app.name_markup(&shown, &model.name_look, None, ""));
            title.set_selectable(true);
            body.append(&title);
        }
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
        match model.tag.as_ref().and_then(|tag| self.app.server_tag(tag, true)) {
            Some(tag) => {
                let line = gtk::Box::new(gtk::Orientation::Horizontal, 8);
                line.append(&handle);
                line.append(&tag);
                body.append(&line);
            }
            None => body.append(&handle),
        }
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
        if let Some(install) = model.install.clone() {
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

    /// Takes banners, colours, bios, pronouns and the note from the profile
    /// response, then shows them.
    fn apply_profile(self: &Rc<Self>, data: &Value) {
        {
            let mut model = self.model.borrow_mut();
            let user_id = model.user_id;
            let global = Look {
                avatar: model.global.avatar.clone(),
                banner: text_at(data, "/user_profile/banner")
                    .or_else(|| text_at(data, "/user/banner"))
                    .map(|hash| cdn::user_banner(user_id, hash, 600)),
                color: color_at(data, "/user_profile")
                    .or_else(|| number_at(data, "/user/accent_color")),
                bio: text_at(data, "/user_profile/bio")
                    .or_else(|| text_at(data, "/user/bio"))
                    .unwrap_or("")
                    .to_owned(),
                pronouns: text_at(data, "/user_profile/pronouns")
                    .unwrap_or("")
                    .to_owned(),
                theme: theme_at(data, "/user_profile"),
                around: worn_at(data, "/user").or(model.global.around),
                effect: collected(data, "/user_profile", EFFECT),
                frame: collected(data, "/user_profile", FRAME),
            };
            if let Some(guild) = model.guild {
                model.server = Look {
                    avatar: text_at(data, "/guild_member/avatar")
                        .map(|hash| cdn::member_avatar(guild, user_id, hash, 160))
                        .unwrap_or_else(|| model.server.avatar.clone()),
                    banner: text_at(data, "/guild_member_profile/banner")
                        .or_else(|| text_at(data, "/guild_member/banner"))
                        .map(|hash| cdn::member_banner(guild, user_id, hash, 600))
                        .or_else(|| global.banner.clone()),
                    color: color_at(data, "/guild_member_profile").or(global.color),
                    bio: text_at(data, "/guild_member_profile/bio")
                        .map(str::to_owned)
                        .unwrap_or_else(|| global.bio.clone()),
                    pronouns: text_at(data, "/guild_member_profile/pronouns")
                        .map(str::to_owned)
                        .unwrap_or_else(|| global.pronouns.clone()),
                    theme: theme_at(data, "/guild_member_profile").or(global.theme),
                    around: worn_at(data, "/guild_member").or(global.around),
                    effect: collected(data, "/guild_member_profile", EFFECT).or(global.effect),
                    frame: collected(data, "/guild_member_profile", FRAME).or(global.frame),
                };
                if data
                    .get("guild_member")
                    .is_some_and(|member| !member.is_null())
                {
                    model.in_guild = true;
                }
                if let Some(nick) = text_at(data, "/guild_member/nick") {
                    model.server_nick = Some(nick.to_owned());
                }
                if let Some(joined) = text_at(data, "/guild_member/joined_at")
                    .and_then(kc_state::time::iso_to_unix_millis)
                {
                    model.joined_ms = Some(joined);
                }
            } else {
                model.server = global.clone();
            }
            model.global = global;
            if model.bot {
                model.install = data
                    .get("application")
                    .and_then(crate::add_app::Install::from_profile);
            }
            model.connections = data["connected_accounts"]
                .as_array()
                .map(|accounts| accounts.iter().filter_map(Connection::from_value).collect())
                .unwrap_or_default();
            if let Some(note) = text_at(data, "/notes/note").or_else(|| text_at(data, "/note/note"))
            {
                model.note = note.to_owned();
            }
        }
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
        let mutual_friends: Vec<Mutual> = data["mutual_friends"]
            .as_array()
            .map(|list| {
                list.iter()
                    .filter_map(|user| {
                        let id = user["id"].as_str()?.parse::<Snowflake>().ok()?;
                        let name = user["global_name"]
                            .as_str()
                            .filter(|name| !name.is_empty())
                            .or_else(|| user["username"].as_str())?
                            .to_owned();
                        let (status, detail) = store.read(|state| {
                            (
                                state.dot_status(id),
                                state.presence(id).and_then(|presence| presence.summary()),
                            )
                        });
                        Some(Mutual {
                            id,
                            name,
                            detail,
                            icon: Some(cdn::user_avatar(id, user["avatar"].as_str(), 80)),
                            status: Some(status),
                        })
                    })
                    .collect()
            })
            .unwrap_or_default();
        let mutual_servers: Vec<Mutual> = data["mutual_guilds"]
            .as_array()
            .map(|list| {
                list.iter()
                    .filter_map(|entry| {
                        let id = entry["id"].as_str()?.parse::<Snowflake>().ok()?;
                        let (name, icon) = store.read(|state| {
                            let guild = state.guilds.get(&id)?;
                            Some((
                                guild.name.clone(),
                                guild
                                    .icon
                                    .as_deref()
                                    .map(|hash| cdn::guild_icon(id, hash, 80)),
                            ))
                        })?;
                        Some(Mutual {
                            id,
                            name,
                            detail: entry["nick"]
                                .as_str()
                                .map(|nick| format!("Nickname: {nick}")),
                            icon,
                            status: None,
                        })
                    })
                    .collect()
            })
            .unwrap_or_default();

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
            .with_session(|session| {
                session.store.read(|state| {
                    state
                        .dm_channels()
                        .into_iter()
                        .filter(|channel| channel.kind == kc_state::ChannelType::GroupDm)
                        .filter(|channel| {
                            channel
                                .recipients
                                .as_ref()
                                .is_some_and(|people| people.iter().any(|person| person.id == user))
                        })
                        .map(|channel| {
                            // The recipients leave out the account itself.
                            let members = channel.recipients.as_ref().map_or(0, Vec::len) + 1;
                            Mutual {
                                id: channel.id,
                                name: state.channel_title(channel),
                                detail: Some(format!("{members} Members")),
                                icon: channel
                                    .icon
                                    .as_deref()
                                    .map(|hash| cdn::channel_icon(channel.id, hash, 80)),
                                status: None,
                            }
                        })
                        .collect()
                })
            })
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

    /// The Board: first the games' places, then their names and covers.
    fn show_board(self: &Rc<Self>, widgets: Vec<Widget>, list: &gtk::Box) {
        clear_box(list);
        list.append(&crate::widgets::list_loader());
        let mut unknown: Vec<Snowflake> = GAMES.with_borrow(|games| {
            widgets.iter().flat_map(|widget| &widget.games).map(|game| game.id).filter(|id| !games.contains_key(id)).collect()
        });
        let mut seen = std::collections::HashSet::new();
        unknown.retain(|id| seen.insert(*id));
        let (weak, list) = (Rc::downgrade(self), list.clone());
        let fill = move || {
            let Some(profile) = weak.upgrade() else { return };
            clear_box(&list);
            for widget in &widgets {
                list.append(&heading(widget.kind.title()));
                list.append(&profile.board_widget(widget));
            }
        };
        let Some((_, http, _)) = self.app.active().filter(|_| !unknown.is_empty()) else {
            return fill();
        };
        spawn_local(&self.app, async move { http.games(&unknown).await }, move |_, result| {
            if let Ok(answer) = result {
                GAMES.with_borrow_mut(|games| games.extend(kc_state::board::games(&answer).into_iter().map(|game| (game.id, game))));
            }
            fill();
        });
    }

    fn board_widget(&self, widget: &Widget) -> gtk::Widget {
        let known = |id: Snowflake| GAMES.with_borrow(|games| games.get(&id).cloned());
        if !widget.kind.in_lines() {
            let covers = adw::WrapBox::new();
            covers.set_child_spacing(8);
            covers.set_line_spacing(8);
            for game in &widget.games {
                covers.append(&self.cover(known(game.id).as_ref(), 92));
            }
            return covers.upcast();
        }
        let lines = gtk::Box::new(gtk::Orientation::Vertical, 4);
        for game in &widget.games {
            let info = known(game.id);
            let text = gtk::Box::new(gtk::Orientation::Vertical, 6);
            text.set_valign(gtk::Align::Center);
            text.set_hexpand(true);
            text.append(&wrapped(info.as_ref().map_or("Unknown game", |info| &info.name), &["heading"]));
            if let Some(comment) = &game.comment {
                text.append(&wrapped(comment, &[]));
            }
            if !game.tags.is_empty() {
                let tags = adw::WrapBox::new();
                tags.set_child_spacing(6);
                tags.set_line_spacing(4);
                for tag in &game.tags {
                    let label = gtk::Label::new(Some(tag));
                    label.add_css_class("caption");
                    label.add_css_class("kc-board-tag");
                    tags.append(&label);
                }
                text.append(&tags);
            }
            let line = gtk::Box::new(gtk::Orientation::Horizontal, 12);
            line.add_css_class("card");
            line.add_css_class("kc-recent");
            line.append(&self.cover(info.as_ref(), 66));
            line.append(&text);
            lines.append(&line);
        }
        lines.upcast()
    }

    /// A game's cover, `width` wide; its name where there is none.
    fn cover(&self, info: Option<&GameInfo>, width: i32) -> gtk::Overlay {
        let name = info.map_or("Unknown game", |info| &info.name);
        let label = gtk::Label::new(Some(name));
        label.set_wrap(true);
        label.set_wrap_mode(gtk::pango::WrapMode::WordChar);
        label.set_justify(gtk::Justification::Center);
        label.set_lines(4);
        label.set_ellipsize(gtk::pango::EllipsizeMode::End);
        label.set_max_width_chars(1);
        label.add_css_class("caption");
        let cover = gtk::Overlay::new();
        cover.set_child(Some(&label));
        cover.set_size_request(width, width * 4 / 3);
        cover.set_valign(gtk::Align::Center);
        cover.set_overflow(gtk::Overflow::Hidden);
        cover.add_css_class("kc-recent-picture");
        cover.update_property(&[gtk::accessible::Property::Label(name)]);
        show_about(&cover, info.cloned());
        let whole = info.is_some_and(|info| info.cover.is_none());
        let icon = || info.and_then(|info| Some(cdn::app_icon(info.id, info.icon.as_deref()?, 128)));
        if let Some(address) = info.and_then(|info| info.cover.clone()).or_else(icon) {
            let cover = cover.downgrade();
            self.app.images.load(&address, move |texture| {
                if let Some(cover) = cover.upgrade() {
                    let picture = gtk::Picture::for_paintable(texture);
                    picture.set_content_fit(gtk::ContentFit::Cover);
                    picture.set_can_shrink(true);
                    if whole {
                        // Only an icon: whole and in the middle, not blown up.
                        let size = (width * 2 / 3).min(64);
                        picture.set_size_request(size, size);
                        picture.set_halign(gtk::Align::Center);
                        picture.set_valign(gtk::Align::Center);
                    }
                    cover.add_overlay(&picture);
                    if let Some(label) = cover.child() {
                        label.set_opacity(0.0);
                    }
                }
            });
        }
        cover
    }

    /// The cards of what they did lately, once their pictures' addresses are
    /// known. `alone`: nothing stands above them.
    fn show_recent(self: &Rc<Self>, outbox: &Value, list: &gtk::Box, alone: bool) {
        let user_id = self.model.borrow().user_id;
        let Some((_, _, store)) = self.app.active() else { return };
        let activities =
            store.read(|state| state.presence(user_id).map(|presence| presence.activities.clone()).unwrap_or_default());
        let cards = kc_state::recent::recent(outbox, &activities, kc_state::time::unix_millis_now());
        if cards.is_empty() {
            clear_box(list);
            if alone {
                list.append(&placeholder("No recent activity"));
            }
            return;
        }
        self.show_cards("Recent activity", cards, list);
    }

    /// `cards` under `title` in `list`, once the icons' addresses are known.
    fn show_cards(self: &Rc<Self>, title: &'static str, cards: Vec<Recent>, list: &gtk::Box) {
        let apps = cards.iter().filter(|card| card.picture.is_none()).filter_map(|card| card.application).collect();
        let (weak, list) = (Rc::downgrade(self), list.clone());
        self.app.with_app_info(apps, move || {
            let Some(profile) = weak.upgrade() else { return };
            clear_box(&list);
            list.append(&heading(title));
            for card in &cards {
                list.append(&profile.recent_card(card));
            }
        });
    }

    fn recent_card(&self, card: &Recent) -> gtk::Box {
        const PICTURE: i32 = 48;
        // What it is, until (or unless) there is a picture.
        let picture = gtk::Image::from_icon_name(card.badges.first().map_or("applications-games-symbolic", |badge| {
            sign_icon(if badge.sign == Sign::Trophy { Sign::Game } else { badge.sign })
        }));
        picture.set_pixel_size(PICTURE / 2);
        picture.set_size_request(PICTURE, PICTURE);
        picture.set_valign(gtk::Align::Center);
        picture.set_overflow(gtk::Overflow::Hidden);
        picture.add_css_class("kc-recent-picture");
        let icon = || {
            let app = card.application?;
            Some(cdn::app_icon(app, &crate::activities::app_icon(app)?, 128))
        };
        if let Some(address) = card.picture.clone().or_else(icon) {
            let picture = picture.downgrade();
            self.app.images.load(&address, move |texture| {
                if let Some(picture) = picture.upgrade() {
                    picture.set_pixel_size(PICTURE);
                    picture.set_paintable(Some(texture));
                }
            });
        }
        let text = gtk::Box::new(gtk::Orientation::Vertical, 2);
        text.set_valign(gtk::Align::Center);
        text.set_hexpand(true);
        let line = |shown: &str, classes: &[&str]| {
            let label = gtk::Label::new(Some(shown));
            label.set_xalign(0.0);
            label.set_ellipsize(gtk::pango::EllipsizeMode::End);
            label.set_tooltip_text(Some(shown));
            for class in classes {
                label.add_css_class(class);
            }
            label
        };
        text.append(&line(&card.title, &["heading"]));
        if let Some(subtitle) = &card.subtitle {
            text.append(&line(subtitle, &["caption"]));
        }
        let badges = adw::WrapBox::new();
        badges.set_child_spacing(10);
        badges.set_line_spacing(2);
        for badge in &card.badges {
            let shown = gtk::Box::new(gtk::Orientation::Horizontal, 4);
            let sign = gtk::Image::from_icon_name(sign_icon(badge.sign));
            sign.set_pixel_size(12);
            shown.append(&sign);
            let label = gtk::Label::new(Some(&badge.text));
            label.add_css_class("caption");
            shown.append(&label);
            if let Some(since) = card.since {
                shown.append(&clock(since));
            }
            shown.add_css_class("dim-label");
            badges.append(&shown);
        }
        text.append(&badges);
        let whole = gtk::Box::new(gtk::Orientation::Horizontal, 12);
        whole.add_css_class("card");
        whole.add_css_class("kc-recent");
        whole.append(&picture);
        whole.append(&text);
        whole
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
fn close_on_blank(content: &gtk::Overlay, card: &gtk::Overlay, dialog: &adw::Dialog) {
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
                    || widget.has_css_class("kc-profile-window")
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

/// For the demo: a Board with each kind of widget.
pub(crate) fn made_up_board() -> Value {
    let names = ["Risk of Rain 2", "Playrooms", "HELLDIVERS™ 2", "Island Beekeeper", "A Game With a Very Long Name Indeed", "Deadlock", "Chess"];
    GAMES.with_borrow_mut(|games| {
        for (id, name) in (1..).zip(names) {
            let id = Snowflake::new(id);
            games.insert(id, GameInfo { id, name: name.to_owned(), made: Some("Somebody Games · 2016".to_owned()),
                about: Some("You have inherited your grandfather's old farm plot. Armed with hand-me-down tools and a few coins, you set out to begin your new life. Can you learn to live off the land and turn these overgrown fields into a thriving home?".to_owned()),
                themes: vec!["Action".to_owned(), "Sandbox".to_owned()], ..GameInfo::default() });
        }
    });
    let game = |id: u64, comment: Option<&str>, tags: &[&str]| serde_json::json!({"game_id": id.to_string(), "comment": comment, "tags": tags});
    serde_json::json!([
        {"id": "1", "data": {"type": "favorite_games", "games": [game(1, Some("A thousand hours and still not bored of it."), &["obsessed", "open_to_teach"])]}},
        {"id": "2", "data": {"type": "current_games", "games": [game(2, None, &["learning_the_ropes"]), game(3, None, &[])]}},
        {"id": "3", "data": {"type": "played_games", "games": (1..=7).map(|id| game(id, None, &[])).collect::<Vec<_>>()}}
    ])
}

/// For the demo: one card of every sort.
pub(crate) fn made_up_outbox() -> Value {
    let id = |hours: u64| ((kc_state::time::unix_millis_now() - hours * 3_600_000 - 1_420_070_400_000) << 22).to_string();
    let game = |hours: u64, name: &str, traits: Value| {
        serde_json::json!({"id": id(hours), "content_type": 1, "traits": traits, "extra": {"game_name": name, "application_id": "1"}})
    };
    serde_json::json!({"entries": [
        {"id": id(3), "content_type": 5, "traits": [], "extra": {"entries": [
            {"media": {"title": "Pay & Display", "artists": [{"name": "Lovejoy"}]}}]}},
        game(48, "Risk of Rain 2", serde_json::json!([{"type": 8, "streak_count_days": 6}])),
        game(96, "Playrooms", serde_json::json!([{"type": 1, "first_time": true}])),
        game(170, "Island Beekeeper", serde_json::json!([{"type": 2, "duration_seconds": 14400}, {"type": 6, "marathon": true}])),
        game(340, "A Game With a Very Long Name That Does Not Fit Beside Its Picture at All",
            serde_json::json!([{"type": 1, "first_time": true}, {"type": 9, "trending": 1}, {"type": 2, "duration_seconds": 90000},
                {"type": 6, "marathon": true}])),
        {"id": id(30), "content_type": 2, "traits": [], "extra": {"media_title": "Overgeared", "media_subtitle": "Comrades in the Guild",
            "media_assets_large_text": "Season 1, Episode 9"}},
        {"id": "1", "content_type": 3, "traits": [{"type": 2, "duration_seconds": 142000}], "extra": {"game_name": "Deadlock", "application_id": "1"}}
    ]})
}

/// The game's name and what is known of it, in a card over its cover for as
/// long as the pointer is on it. It comes at once, unlike a tooltip.
fn show_about(cover: &gtk::Overlay, info: Option<GameInfo>) {
    let open: Rc<RefCell<Option<gtk::Popover>>> = Rc::default();
    let close = {
        let open = open.clone();
        move || {
            if let Some(card) = open.take() {
                card.popdown();
                glib::idle_add_local_once(move || card.unparent());
            }
        }
    };
    let motion = gtk::EventControllerMotion::new();
    let (weak, shown) = (cover.downgrade(), open.clone());
    motion.connect_enter(move |_, _, _| {
        let Some(cover) = weak.upgrade().filter(|_| shown.borrow().is_none()) else { return };
        let card = gtk::Popover::new();
        card.set_autohide(false);
        card.set_can_target(false);
        card.set_can_focus(false);
        card.set_position(gtk::PositionType::Top);
        card.set_child(Some(&about(info.as_ref())));
        card.set_parent(&cover);
        card.popup();
        shown.replace(Some(card));
    });
    let left = close.clone();
    motion.connect_leave(move |_| left());
    cover.add_controller(motion);
    // The profile closed, or another tab, with the pointer still here.
    cover.connect_unmap(move |_| close());
    cover.connect_destroy(move |_| {
        if let Some(card) = open.take() {
            card.unparent();
        }
    });
}

fn about(info: Option<&GameInfo>) -> gtk::Box {
    let card = gtk::Box::new(gtk::Orientation::Vertical, 4);
    let line = |text: &str, lines: i32, classes: &[&str]| {
        let label = wrapped(text, classes);
        label.set_max_width_chars(34);
        label.set_lines(lines);
        label.set_ellipsize(gtk::pango::EllipsizeMode::End);
        card.append(&label);
    };
    let Some(info) = info else {
        line("Unknown game", 1, &["heading"]);
        return card;
    };
    line(&info.name, 2, &["heading"]);
    if let Some(made) = &info.made {
        line(made, 1, &["caption", "dim-label"]);
    }
    if let Some(about) = &info.about {
        line(about, 5, &[]);
    }
    if !info.themes.is_empty() {
        line(&info.themes.join(", "), 1, &["caption", "dim-label"]);
    }
    card
}

/// How long it goes on for, counting while it can be seen.
fn clock(since: u64) -> gtk::Label {
    let text = move || kc_state::recent::running(since, kc_state::time::unix_millis_now());
    let label = gtk::Label::new(Some(&text()));
    label.add_css_class("caption");
    label.add_css_class("numeric");
    let weak = label.downgrade();
    glib::timeout_add_seconds_local(1, move || {
        let Some(label) = weak.upgrade() else { return glib::ControlFlow::Break };
        if label.is_mapped() {
            label.set_label(&text());
        }
        glib::ControlFlow::Continue
    });
    label
}

fn sign_icon(sign: Sign) -> &'static str {
    match sign {
        Sign::Game => "applications-games-symbolic",
        Sign::App => "application-x-addon-symbolic",
        Sign::Music => "audio-x-generic-symbolic",
        Sign::Screen => "video-display-symbolic",
        Sign::NewRelease => "star-new-symbolic",
        Sign::NewPlayer => "contact-new-symbolic",
        Sign::Streak => "kc-streak-symbolic",
        Sign::Trending => "kc-trending-symbolic",
        Sign::Returned => "kc-returned-symbolic",
        Sign::Marathon => "preferences-system-time-symbolic",
        Sign::Trophy => "kc-trophy-symbolic",
        Sign::Episode => "view-list-bullet-symbolic",
    }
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

fn text_at<'a>(data: &'a Value, pointer: &str) -> Option<&'a str> {
    data.pointer(pointer)?
        .as_str()
        .filter(|text| !text.is_empty())
}

fn number_at(data: &Value, pointer: &str) -> Option<u32> {
    data.pointer(pointer)?
        .as_u64()
        .and_then(|value| u32::try_from(value).ok())
}

/// A profile's banner colour: the first theme colour, else the accent.
fn color_at(data: &Value, profile: &str) -> Option<u32> {
    number_at(data, &format!("{profile}/theme_colors/0"))
        .or_else(|| number_at(data, &format!("{profile}/accent_color")))
}

/// Both colours of a profile's theme.
fn theme_at(data: &Value, profile: &str) -> Option<[u32; 2]> {
    let color = |n: u32| number_at(data, &format!("{profile}/theme_colors/{n}"));
    Some([color(0)?, color(1)?])
}

/// What is around the avatar of a user or a member.
fn worn_at(data: &Value, whose: &str) -> Option<kc_state::Decoration> {
    let sku_id = text_at(data, &format!("{whose}/avatar_decoration_data/sku_id"))?.parse().ok()?;
    Some(kc_state::Decoration { sku_id })
}

/// The kinds of things from the shop on a profile.
const EFFECT: u64 = 1;
const FRAME: u64 = 3;

fn collected(data: &Value, profile: &str, kind: u64) -> Option<Snowflake> {
    let all = data.pointer(&format!("{profile}/collectibles"))?.as_array()?;
    all.iter().find(|one| one["type"].as_u64() == Some(kind))?["sku_id"].as_str()?.parse().ok()
}

/// A muted colour picked from the user id, for profiles without a banner
/// or colour of their own.
fn fallback_color(user_id: Snowflake) -> u32 {
    const PALETTE: [u32; 6] = [0x3b4a6b, 0x4a3b6b, 0x3b6b5a, 0x6b4a3b, 0x5a3b4a, 0x3b5a6b];
    PALETTE[(user_id.0 % PALETTE.len() as u64) as usize]
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn server_profile_falls_back_to_the_global_one() {
        let data = json!({
            "user": { "banner": "abc", "accent_color": 0x112233 },
            "user_profile": { "bio": "global bio", "pronouns": "she/her", "theme_colors": [0x445566, 1] },
            "guild_member_profile": { "bio": "", "pronouns": "they/them" },
            "guild_member": { "nick": "Nick" }
        });
        assert_eq!(text_at(&data, "/guild_member_profile/bio"), None);
        assert_eq!(text_at(&data, "/user_profile/bio"), Some("global bio"));
        let github = Connection::from_value(&json!({"type": "github", "id": "1", "name": "octo", "verified": true})).unwrap();
        assert_eq!((github.service(), github.url().as_deref()), ("GitHub".to_owned(), Some("https://github.com/octo")));
        let mastodon = Connection::from_value(&json!({"type": "mastodon", "id": "2", "name": "@kyle@example.social"})).unwrap();
        assert_eq!(mastodon.url().as_deref(), Some("https://example.social/@kyle"));
        let unknown = Connection::from_value(&json!({"type": "newthing", "id": "3", "name": "x"})).unwrap();
        assert_eq!((unknown.service(), unknown.url()), ("Newthing".to_owned(), None));
        assert_eq!(color_at(&data, "/user_profile"), Some(0x445566));
        assert_eq!(color_at(&data, "/guild_member_profile"), None);
        assert_eq!(number_at(&data, "/user/accent_color"), Some(0x112233));
        assert_eq!(theme_at(&data, "/user_profile"), Some([0x445566, 1]));
        assert_eq!(theme_at(&data, "/guild_member_profile"), None);
        let nitro = json!({
            "user": {"avatar_decoration_data": {"asset": "a_1", "sku_id": "7"}},
            "user_profile": {"collectibles": [{"sku_id": "8", "type": 1}, {"sku_id": "9", "type": 3}]},
        });
        assert_eq!(worn_at(&nitro, "/user").map(|around| around.sku_id), Some(Snowflake::new(7)));
        assert_eq!(collected(&nitro, "/user_profile", EFFECT), Some(Snowflake::new(8)));
        assert_eq!(collected(&nitro, "/user_profile", FRAME), Some(Snowflake::new(9)));
        assert_eq!(collected(&data, "/user_profile", FRAME), None);
    }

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
        let activity = gtk::Box::new(gtk::Orientation::Vertical, 0);
        activity.add_css_class("card");
        activity.append(&wrapped("Playing a game", &["heading"]));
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
        crate::steady::run(300);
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
