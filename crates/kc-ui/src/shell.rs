//! The application window: widget construction and the shared state every
//! interface module hangs its behaviour on.

use std::cell::{Cell, RefCell};
use std::collections::{HashMap, HashSet};
use std::rc::Rc;
use std::sync::Arc;

use gtk::prelude::*;
use libadwaita as adw;
use libadwaita::prelude::*;

use kc_core::{AccountStore, Snowflake};

use crate::chat::ChatView;
use crate::images::ImageCache;
use crate::session::{AccountId, Command, Session, UiEvent};
use crate::settings::{CapturePreferences, SIDEBAR_MAX, SIDEBAR_MIN};
use crate::widgets::{first_icon, icon_available, icon_button, toggle_icon_button};

pub(crate) struct Model {
    pub accounts: AccountStore,
    pub sessions: HashMap<AccountId, Session>,
    pub active: Option<AccountId>,
}

pub(crate) struct AppState {
    pub window: adw::ApplicationWindow,
    pub stack: gtk::Stack,
    /// Notices at the top of the window (see [`AppState::notify`]).
    pub notices: gtk::Box,

    /// The login page (also for adding an account).
    pub login: crate::login::LoginPage,

    // Server rail and channel sidebar.
    pub guild_box: gtk::Box,
    pub guild_name_label: gtk::Label,
    /// The server-name dropdown in the sidebar header.
    pub guild_menu: gtk::MenuButton,
    pub guild_menu_arrow: gtk::Image,
    pub channel_box: gtk::Box,

    // User bar.
    pub account_button: gtk::MenuButton,
    pub account_popover: gtk::Popover,
    pub account_popover_box: gtk::Box,
    pub user_avatar: adw::Avatar,
    pub user_avatar_slot: gtk::Overlay,
    pub user_name_label: gtk::Label,
    pub user_status_label: gtk::Label,
    /// Holds the custom status's emoji, ahead of the status text.
    pub user_status_emoji: gtk::Box,

    // Voice controls.
    pub voice_panel: gtk::Box,
    pub voice_channel_label: gtk::Label,
    /// How long the call has been going, beside "Voice Connected".
    pub voice_elapsed: gtk::Label,
    pub voice_status_label: gtk::Label,
    /// The call's signal bars and ping graph, and what they show.
    pub ping: crate::ping::PingWidgets,
    pub ping_history: RefCell<std::collections::VecDeque<crate::ping::Sample>>,
    pub voice_leave: gtk::Button,
    pub voice_mute: gtk::ToggleButton,
    pub voice_deafen: gtk::ToggleButton,
    pub voice_camera: gtk::ToggleButton,
    pub voice_screen: gtk::ToggleButton,
    pub voice_soundboard: gtk::Button,
    pub voice_activities: gtk::Button,
    /// The settings gear in the user bar, always visible.
    pub capture_button: gtk::Button,
    /// Splits the channel sidebar from the content; dragging resizes it.
    pub sidebar_paned: gtk::Paned,
    /// What shows of the lists and the chat in a narrow window.
    pub panes: crate::narrow::Panes,

    // Content header.
    pub banner: adw::Banner,
    pub header_icon: gtk::Image,
    pub channel_title_label: gtk::Label,
    pub channel_topic_label: gtk::Label,
    pub search_entry: gtk::SearchEntry,
    /// Runs the search in the box.
    pub search_button: gtk::Button,
    pub pins_button: gtk::Button,
    /// The channel's threads, or what can be done with the open one.
    pub threads_button: gtk::Button,
    /// Recent mentions.
    pub inbox_button: gtk::Button,
    /// Share mode: choose messages to export as a picture or text.
    pub share_button: gtk::Button,
    pub members_toggle: gtk::ToggleButton,
    pub dm_call_button: gtk::Button,
    /// In a DM, start a group with them; in a group DM, add people.
    pub dm_add_button: gtk::Button,
    /// A voice channel's text chat beside its call.
    pub side_chat_toggle: gtk::ToggleButton,

    // Content.
    pub content_stack: gtk::Stack,
    pub split: adw::OverlaySplitView,
    /// The side of the chat: the member list, or search results.
    pub sidebar_stack: gtk::Stack,
    /// The search results panel, once a search has run.
    pub search: RefCell<Option<Rc<crate::search::SearchPanel>>>,
    pub messages_scroll: gtk::ScrolledWindow,
    pub message_stack: gtk::Stack,
    /// The call (tiles) above the chat; the divider resizes it.
    pub call_split: gtk::Paned,
    pub call_area: gtk::ScrolledWindow,
    /// The call controls over the call.
    pub call_bar: Rc<crate::call_bar::CallBar>,
    /// Stands in the call's place while it is in its own window.
    pub call_away: adw::StatusPage,
    pub call_away_back: gtk::Button,
    /// The call page's own window, while it is there.
    pub call_window: RefCell<Option<crate::call_page::CallWindow>>,
    /// Calls that hide their chat, and the messages that came in behind each.
    pub calls_over_chat: RefCell<HashMap<(AccountId, Snowflake), u32>>,
    /// Messages and the composer, under the call.
    pub chat_box: gtk::Box,
    pub message_overlay: gtk::Overlay,
    pub toolbar: gtk::Box,
    pub hover: RefCell<crate::chat::Hover>,
    /// The newest messages: those shown when the channel opened and
    /// those that came since.
    pub messages_list: gtk::ListBox,
    /// Pages of older messages, each a list of its own, drawn above
    /// `messages_list` (the oldest page on top).
    pub messages_history: crate::history_stack::HistoryStack,
    /// Everything scrolled: the history and the list. Places of messages
    /// are measured in it.
    pub messages_column: gtk::Box,
    /// Above the first message there is.
    pub(crate) channel_start: crate::channel_start::ChannelStart,
    pub history_spinner: adw::Spinner,
    pub(crate) new_messages: crate::new_messages::NewMessages,
    pub chat_placeholder: gtk::Box,
    pub voice_view: gtk::Box,
    /// Participant tiles of the open voice view, for speaking updates.
    pub voice_tiles: RefCell<HashMap<Snowflake, gtk::Widget>>,
    /// Who the call on show was drawn with (voice.rs).
    pub(crate) call_drawn: RefCell<Option<crate::voice::CallState>>,
    /// Cameras and streams being received, by account, person and whether
    /// it is their stream (`true`) or their camera.
    pub videos: RefCell<HashMap<(AccountId, Snowflake, bool), crate::live::LiveVideo>>,
    /// The enlarged video in the voice view: `(user, is_stream)`. Clicking a
    /// tile focuses it; clicking the big one again clears this.
    pub focused_video: Cell<Option<(Snowflake, bool)>>,
    /// Cameras and streams moved into windows of their own.
    pub popouts: RefCell<HashMap<crate::voice::VideoKey, crate::voice::Popout>>,
    /// Separate non-modal windows (image viewers) by key.
    pub aux_windows: RefCell<HashMap<String, crate::windows::AuxWindow>>,
    /// With a video enlarged: the row of other tiles under it is hidden.
    pub members_hidden: Cell<bool>,
    /// A made-up call shown by `KUBECORD_VIDEO_DEMO`.
    pub voice_demo: RefCell<Option<crate::voice::DemoCall>>,
    /// The videos whose information panel is showing, and what it needs.
    pub video_info: RefCell<crate::video_info::VideoInfo>,
    /// The ringing card for an incoming call, and its channel.
    pub incoming_call: RefCell<Option<(Snowflake, gtk::Popover)>>,
    /// The open question whether a group's call rings everyone, and the
    /// account and channel it is about.
    pub call_question: RefCell<Option<(AccountId, Snowflake, adw::AlertDialog)>>,
    /// Desktop notifications shown, by account and channel, so opening the
    /// channel takes them away; and how many arrived while the window was
    /// not looked at (for the window title).
    pub notifications: RefCell<crate::notifications::Shown>,
    /// Interface sounds: Discord's, downloaded, and what is ringing.
    pub sounds: crate::sounds::Sounds,
    /// Remembered per-user voice playback volumes (1.0 = unchanged), for the
    /// menu slider to reopen at the chosen level.
    pub user_volumes: RefCell<HashMap<Snowflake, f32>>,
    /// Remembered per-user stream (screen-share sound) playback volumes
    /// (1.0 = unchanged), kept apart from their voice.
    pub stream_volumes: RefCell<HashMap<Snowflake, f32>>,
    /// Remembered per-user soundboard volumes (1.0 = unchanged): how loud
    /// the sounds each person plays are here.
    pub soundboard_volumes: RefCell<HashMap<Snowflake, f32>>,
    /// The last voice channel clicked and when, to recognise double-clicks.
    pub last_channel_click: Cell<Option<(Snowflake, std::time::Instant)>>,
    /// The once-a-second tick of the call timer, while in a call.
    pub call_timer: RefCell<Option<glib::SourceId>>,
    pub typing_label: gtk::Label,

    // Composer.
    pub composer_area: gtk::Box,
    pub composer_box: gtk::Box,
    pub composer: gtk::TextView,
    pub composer_hint: gtk::Label,
    pub context_bar: gtk::Box,
    pub context_label: gtk::Label,
    pub context_ping: gtk::ToggleButton,
    pub context_cancel: gtk::Button,
    pub upload_tray: gtk::Box,
    /// The chat and composer, where files can be dropped to attach them.
    pub chat_drop: gtk::Overlay,
    /// "Drop to upload", shown over the chat while files are dragged on it.
    pub chat_drop_hint: gtk::Box,
    pub attach_button: gtk::Button,
    pub gif_button: gtk::MenuButton,
    /// Whether others see you typing; mirrors the setting in Features.
    pub typing_toggle: gtk::Button,
    pub emoji_button: gtk::MenuButton,
    /// Sends what is in the composer (as Enter does).
    pub send_button: gtk::Button,
    /// Characters left near the message limit, or how far over it (and into
    /// how many messages it will be split).
    pub length_label: gtk::Label,
    pub blocked_label: gtk::Label,
    /// In a message request's DM: Accept and Ignore, in place of the box.
    pub request_bar: gtk::Box,
    pub completion: gtk::Popover,
    pub completion_list: gtk::ListBox,

    // Friends page and member list.
    pub friends_box: gtk::Box,
    pub members_box: gtk::Box,
    pub members_shown: RefCell<crate::members::MembersShown>,
    pub(crate) member_counts: crate::member_counts::MemberCounts,

    pub model: RefCell<Model>,
    pub cmd_tx: async_channel::Sender<Command>,
    pub runtime: Arc<tokio::runtime::Runtime>,
    pub ui_tx: async_channel::Sender<UiEvent>,
    pub images: ImageCache,
    pub capture: RefCell<CapturePreferences>,
    /// The Go Live that is running, as it was started and changed since.
    pub live_stream: RefCell<Option<crate::share_menu::LiveStream>>,
    pub window_identifier: RefCell<Option<Arc<kc_media::portal::PickerParent>>>,
    pub chat: RefCell<ChatView>,
    pub show_members: Cell<bool>,
    /// Voice channels show their text chat beside the call.
    pub side_chat: Cell<bool>,
    pub members_guard: Cell<bool>,
    pub speaking: RefCell<HashSet<Snowflake>>,
    /// Sidebar rows of people in voice channels, for speaking updates.
    pub voice_rows: RefCell<HashMap<Snowflake, gtk::Widget>>,
    /// Coalesces bursts of store events into one sidebar redraw.
    pub sidebar_redraw_queued: Cell<bool>,
    /// A full redraw is waiting for the main loop (see `queue_render_all`).
    pub render_all_queued: Cell<bool>,
    /// What the account menu says: see `render_account_controls`.
    pub account_menu_shown: RefCell<String>,
    /// The part of an opened channel that waits for its first frame.
    pub render_rest_queued: Cell<bool>,
    /// The server's list has channels without a row yet, and whether making
    /// more is on its way.
    pub guild_rows_left: Cell<bool>,
    pub guild_rows_queued: Cell<bool>,
    /// The spinner under them until all are there.
    pub guild_rows_loader: RefCell<Option<gtk::Widget>>,
    /// DMs or not, and the server, that `render_opened` last showed.
    pub server_shown: Cell<Option<(bool, Option<Snowflake>)>>,
    /// The call above a DM's chat has something to watch, not only faces.
    pub call_watching: Cell<bool>,
    /// The height the call and the chat last shared, and where the line
    /// between them was put then.
    pub call_placed: Cell<(i32, i32)>,
    /// A Friends page redraw is waiting (see `queue_friends`).
    pub friends_redraw_queued: Cell<bool>,
    /// Which list the channel sidebar last showed: `(dm_mode, guild)`.
    /// Redrawing the same list keeps its scroll position.
    pub sidebar_shown: Cell<Option<(bool, Option<Snowflake>)>>,
    /// Hash of what the rail last drew, to skip a rebuild that would redraw
    /// the same thing. Reset to `None` to force the next rebuild.
    pub rail_fingerprint: Cell<Option<u64>>,
    /// Hash of what the channel list last drew, for the same reason.
    pub channels_fingerprint: Cell<Option<u64>>,
    pub guild_rows: RefCell<crate::sidebar::GuildList>,
    /// The DM list as built: what its order depends on, and each DM's row
    /// with a hash of what it shows, to redraw only the rows that changed.
    pub dm_rows: RefCell<crate::sidebar::DmList>,
    /// Cached guild tiles by id, with a hash of their drawn state, so a rail
    /// rebuild reuses the tiles (and their loaded avatars) that did not
    /// change instead of recreating one per server.
    pub(crate) rail_pieces: RefCell<HashMap<crate::rail::Piece, (u64, gtk::Widget)>>,
    /// Inline GIF players and the widgets showing them.
    pub players: RefCell<Vec<std::rc::Weak<crate::player::GifVideo>>>,
    /// Pictures of messages, let go of far from the view.
    pub far_pictures: RefCell<Vec<std::rc::Weak<crate::player::FarPicture>>>,
    pub pictures_looked_at: Cell<bool>,
    pub players_update_queued: Cell<bool>,
}

impl AppState {
    pub(crate) fn new(
        window: adw::ApplicationWindow,
        accounts: AccountStore,
        cmd_tx: async_channel::Sender<Command>,
        runtime: Arc<tokio::runtime::Runtime>,
        ui_tx: async_channel::Sender<UiEvent>,
    ) -> Rc<Self> {
        crate::style::install();

        let stack = gtk::Stack::new();
        crate::motion::fade_pages(&stack);

        // -- login -------------------------------------------------------
        let login = crate::login::LoginPage::new();
        stack.add_named(&login.page, Some("login"));

        // -- server rail -------------------------------------------------
        let guild_box = crate::long_list::long_box(8);
        guild_box.set_margin_top(10);
        guild_box.set_margin_bottom(10);
        guild_box.set_valign(gtk::Align::Start);
        let guild_scroll = gtk::ScrolledWindow::new();
        crate::smooth_scroll::attach(&guild_scroll);
        crate::rail_card::rest_while_scrolling(&guild_scroll);
        guild_scroll.set_policy(gtk::PolicyType::Never, gtk::PolicyType::External);
        guild_scroll.set_width_request(72);
        guild_scroll.set_child(Some(&guild_box));
        guild_scroll.add_css_class("kc-rail");

        // -- channel sidebar ---------------------------------------------
        let guild_name_label = gtk::Label::new(None);
        guild_name_label.set_ellipsize(gtk::pango::EllipsizeMode::End);
        guild_name_label.add_css_class("heading");

        // The server name is a dropdown: in a guild it opens the server
        // menu, in DMs it is just a title.
        let guild_menu_arrow = gtk::Image::from_icon_name("pan-down-symbolic");
        let guild_menu_box = gtk::Box::new(gtk::Orientation::Horizontal, 6);
        guild_menu_box.append(&guild_name_label);
        guild_menu_box.append(&guild_menu_arrow);
        let guild_menu = gtk::MenuButton::new();
        guild_menu.add_css_class("flat");
        guild_menu.add_css_class("kc-guild-menu");
        guild_menu.set_child(Some(&guild_menu_box));

        let sidebar_header = adw::HeaderBar::new();
        sidebar_header.set_show_end_title_buttons(false);
        sidebar_header.set_show_start_title_buttons(false);
        sidebar_header.set_title_widget(Some(&guild_menu));

        let channel_box = crate::long_list::long_box(1);
        channel_box.set_margin_top(6);
        channel_box.set_margin_bottom(8);
        channel_box.set_margin_start(8);
        channel_box.set_margin_end(8);
        channel_box.set_valign(gtk::Align::Start);
        let channel_scroll = gtk::ScrolledWindow::new();
        crate::smooth_scroll::attach(&channel_scroll);
        channel_scroll.set_policy(gtk::PolicyType::Never, gtk::PolicyType::Automatic);
        channel_scroll.set_vexpand(true);
        channel_scroll.set_child(Some(&channel_box));

        // Voice connected card. It stays visible for as long as the account
        // has a voice session, whichever channel is being browsed.
        let voice_panel = gtk::Box::new(gtk::Orientation::Vertical, 4);
        voice_panel.add_css_class("card");
        voice_panel.set_margin_start(8);
        voice_panel.set_margin_end(8);
        voice_panel.set_margin_top(4);
        voice_panel.set_margin_bottom(6);

        let voice_connected = gtk::Label::new(Some("Voice Connected"));
        voice_connected.set_xalign(0.0);
        voice_connected.add_css_class("caption-heading");
        voice_connected.add_css_class("kc-voice-connected");

        let voice_channel_label = gtk::Label::new(None);
        voice_channel_label.set_xalign(0.0);
        voice_channel_label.set_ellipsize(gtk::pango::EllipsizeMode::End);
        voice_channel_label.add_css_class("caption");
        voice_channel_label.add_css_class("dim-label");

        let voice_status_label = gtk::Label::new(None);
        voice_status_label.set_xalign(0.0);
        voice_status_label.set_ellipsize(gtk::pango::EllipsizeMode::End);
        voice_status_label.add_css_class("dim-label");
        voice_status_label.add_css_class("caption");
        voice_status_label.set_visible(false);

        let voice_camera = toggle_icon_button("camera-video-symbolic", "Turn On Camera");
        let voice_screen = toggle_icon_button("video-display-symbolic", "Share Your Screen");
        let voice_leave = icon_button("call-stop-symbolic", "Disconnect");
        voice_leave.add_css_class("error");

        let voice_text = gtk::Box::new(gtk::Orientation::Vertical, 0);
        voice_text.set_hexpand(true);
        let voice_elapsed = gtk::Label::new(None);
        voice_elapsed.add_css_class("caption");
        voice_elapsed.add_css_class("numeric");
        voice_elapsed.add_css_class("dim-label");
        voice_elapsed.set_tooltip_text(Some("Time in this call"));
        let voice_heading = gtk::Box::new(gtk::Orientation::Horizontal, 6);
        voice_heading.append(&voice_connected);
        voice_heading.append(&voice_elapsed);
        voice_text.append(&voice_heading);
        voice_text.append(&voice_channel_label);
        let ping = crate::ping::PingWidgets::new();
        let voice_top = gtk::Box::new(gtk::Orientation::Horizontal, 4);
        voice_top.append(&ping.button);
        voice_top.append(&voice_text);
        voice_top.append(&voice_leave);

        let voice_buttons = gtk::Box::new(gtk::Orientation::Horizontal, 4);
        voice_buttons.set_homogeneous(true);
        let voice_soundboard = icon_button(
            first_icon(&["soundboard-symbolic", "audio-x-generic-symbolic", "audio-volume-high-symbolic"]),
            "Soundboard",
        );
        let voice_activities = icon_button(
            first_icon(&[
                "applications-games-symbolic",
                "input-gaming-symbolic",
                "starred-symbolic",
            ]),
            "Activities",
        );
        for button in [voice_camera.upcast_ref::<gtk::Widget>(), voice_screen.upcast_ref(), voice_activities.upcast_ref(), voice_soundboard.upcast_ref()] {
            button.add_css_class("kc-tray");
        }
        voice_buttons.append(&voice_camera);
        voice_buttons.append(&voice_screen);
        voice_buttons.append(&voice_activities);
        voice_buttons.append(&voice_soundboard);

        let voice_content = gtk::Box::new(gtk::Orientation::Vertical, 4);
        voice_content.set_margin_top(8);
        voice_content.set_margin_bottom(8);
        voice_content.set_margin_start(10);
        voice_content.set_margin_end(8);
        voice_content.append(&voice_top);
        voice_content.append(&voice_status_label);
        voice_content.append(&voice_buttons);
        voice_panel.append(&voice_content);
        voice_panel.set_visible(false);

        // User bar, fixed at the bottom of the sidebar. The avatar and name
        // open the status and account menu.
        let user_avatar = adw::Avatar::new(48, None, true);
        // Room round it for the speaking ring, which the button around the
        // account area would otherwise cut off.
        user_avatar.set_margin_top(3);
        user_avatar.set_margin_bottom(3);
        user_avatar.set_margin_start(3);
        user_avatar.set_margin_end(3);
        let user_avatar_slot = gtk::Overlay::new();
        user_avatar_slot.add_css_class("kc-user-slot");
        user_avatar_slot.set_child(Some(&user_avatar));
        // The ring that lights while you talk (or your soundboard sound
        // plays): a circle of its own over the avatar, as a style on the
        // avatar inside the account button never showed.
        let user_ring = gtk::Box::new(gtk::Orientation::Horizontal, 0);
        user_ring.add_css_class("kc-user-ring");
        user_ring.set_can_target(false);
        user_ring.set_halign(gtk::Align::Fill);
        user_ring.set_valign(gtk::Align::Fill);
        user_avatar_slot.add_overlay(&user_ring);
        // Hug the avatar: stretched to the bar's height, the slot put the
        // status dot below the avatar instead of on its corner.
        user_avatar_slot.set_valign(gtk::Align::Center);

        // One line, cut with an ellipsis, as in Discord's user panel: the bar
        // is the same height for every account. (Wrapping at spaces made a
        // name with a space ask for two lines' height even when it fit on
        // one.)
        let user_name_label = gtk::Label::new(None);
        user_name_label.set_xalign(0.0);
        user_name_label.set_single_line_mode(true);
        user_name_label.set_ellipsize(gtk::pango::EllipsizeMode::End);
        // A small natural width lets the box hand the name the leftover
        // space rather than widening the sidebar for a long name.
        user_name_label.set_max_width_chars(1);
        user_name_label.set_hexpand(true);
        user_name_label.add_css_class("heading");

        let user_status_label = gtk::Label::new(Some("Offline"));
        user_status_label.set_xalign(0.0);
        user_status_label.set_ellipsize(gtk::pango::EllipsizeMode::End);
        user_status_label.add_css_class("dim-label");
        user_status_label.add_css_class("caption");

        let user_status_emoji = gtk::Box::new(gtk::Orientation::Horizontal, 0);
        user_status_emoji.set_visible(false);
        let user_status_row = gtk::Box::new(gtk::Orientation::Horizontal, 4);
        user_status_row.append(&user_status_emoji);
        user_status_row.append(&user_status_label);

        let user_text = gtk::Box::new(gtk::Orientation::Vertical, 0);
        user_text.set_valign(gtk::Align::Center);
        user_text.append(&user_name_label);
        user_text.append(&user_status_row);

        let user_identity = gtk::Box::new(gtk::Orientation::Horizontal, 8);
        user_identity.append(&user_avatar_slot);
        user_identity.append(&user_text);

        let account_button = gtk::MenuButton::new();
        account_button.add_css_class("flat");
        account_button.set_hexpand(true);
        account_button.set_child(Some(&user_identity));
        account_button.set_tooltip_text(Some("Status and accounts"));
        account_button.set_direction(gtk::ArrowType::Up);
        let account_popover = gtk::Popover::new();
        let account_popover_box = gtk::Box::new(gtk::Orientation::Vertical, 2);
        account_popover_box.set_margin_top(6);
        account_popover_box.set_margin_bottom(6);
        account_popover_box.set_margin_start(6);
        account_popover_box.set_margin_end(6);
        account_popover_box.set_width_request(260);
        account_popover_box.add_css_class("kc-account-menu");
        account_popover.set_child(Some(&account_popover_box));
        account_button.set_popover(Some(&account_popover));

        let voice_mute = toggle_icon_button(crate::widgets::mic_muted_icon(), "Mute");
        voice_mute.set_sensitive(false);
        let voice_deafen = toggle_icon_button(crate::widgets::deafened_icon(), "Deafen");
        voice_deafen.set_sensitive(false);
        let capture_button = icon_button("emblem-system-symbolic", "User Settings");
        // Square, not as tall as the bar when pressed in.
        for button in [voice_mute.upcast_ref::<gtk::Widget>(), voice_deafen.upcast_ref(), capture_button.upcast_ref()] {
            button.set_valign(gtk::Align::Center);
            button.add_css_class("kc-tray");
        }
        // On, these two take something away: red, not green.
        voice_mute.add_css_class("kc-tray-off");
        voice_deafen.add_css_class("kc-tray-off");

        let user_bar = gtk::Box::new(gtk::Orientation::Horizontal, 2);
        user_bar.add_css_class("kc-userbar");
        let user_bar_inner = gtk::Box::new(gtk::Orientation::Horizontal, 4);
        user_bar_inner.set_margin_start(4);
        user_bar_inner.set_margin_end(8);
        user_bar_inner.set_margin_top(4);
        user_bar_inner.set_margin_bottom(4);
        user_bar_inner.set_hexpand(true);
        user_bar_inner.append(&account_button);
        user_bar_inner.append(&voice_mute);
        user_bar_inner.append(&voice_deafen);
        user_bar_inner.append(&capture_button);
        user_bar.append(&user_bar_inner);

        let sidebar_body = gtk::Box::new(gtk::Orientation::Vertical, 0);
        sidebar_body.append(&channel_scroll);
        sidebar_body.append(&voice_panel);
        sidebar_body.append(&user_bar);

        let channel_sidebar = adw::ToolbarView::new();
        channel_sidebar.add_css_class("kc-pane-sidebar");
        channel_sidebar.add_top_bar(&sidebar_header);
        channel_sidebar.set_content(Some(&sidebar_body));
        // The paned below sets the width; the minimum keeps the user bar's
        // buttons on screen.
        channel_sidebar.set_width_request(SIDEBAR_MIN);
        channel_sidebar.add_css_class("sidebar-pane");

        // -- content header ----------------------------------------------
        let header_icon = gtk::Image::new();
        header_icon.add_css_class("dim-label");

        let channel_title_label = gtk::Label::new(None);
        channel_title_label.set_ellipsize(gtk::pango::EllipsizeMode::End);
        channel_title_label.add_css_class("heading");

        let channel_topic_label = gtk::Label::new(None);
        channel_topic_label.set_xalign(0.0);
        channel_topic_label.set_hexpand(true);
        channel_topic_label.set_ellipsize(gtk::pango::EllipsizeMode::End);
        channel_topic_label.add_css_class("dim-label");
        channel_topic_label.add_css_class("caption");
        channel_topic_label.set_margin_start(8);

        let title_box = crate::title_row::TitleRow::new(&[
            header_icon.upcast_ref(),
            channel_title_label.upcast_ref(),
            channel_topic_label.upcast_ref(),
        ]);
        title_box.set_margin_start(6);

        let search_entry = gtk::SearchEntry::new();
        search_entry.set_placeholder_text(Some("Search"));
        search_entry.set_width_request(180);
        search_entry.set_valign(gtk::Align::Center);

        let pins_button = icon_button(first_icon(&["view-pin-symbolic", "kc-pin-symbolic"]), "Pinned Messages");
        let threads_button = crate::threads::threads_button();
        let inbox_button = icon_button(
            first_icon(&["mail-inbox-symbolic", "inbox-symbolic", "mail-unread-symbolic"]),
            "Inbox",
        );
        let share_button = icon_button(
            first_icon(&["share-symbolic", "emblem-shared-symbolic", "send-to-symbolic", "kc-share-symbolic"]),
            "Share Messages",
        );
        let members_toggle = toggle_icon_button("system-users-symbolic", "Member List");
        members_toggle.set_active(true);

        // Start/join a call in a DM, shown only for DM and group-DM channels.
        let dm_call_button = icon_button("call-start-symbolic", "Start Voice Call");
        dm_call_button.set_visible(false);
        let dm_add_button = icon_button(
            first_icon(&["kc-person-add-symbolic", "contact-new-symbolic", "list-add-symbolic"]),
            "Add Friends to DM",
        );
        dm_add_button.set_visible(false);

        // A voice channel's own text chat, beside the call.
        let side_chat_toggle = toggle_icon_button(
            first_icon(&["chat-bubbles-text-symbolic", "chat-symbolic", "mail-message-new-symbolic"]),
            "Show Chat",
        );
        side_chat_toggle.set_visible(false);

        let content_header = adw::HeaderBar::new();
        content_header.add_css_class("kc-chat-header");
        content_header.set_show_title(false);
        // The window's buttons are on the title bar above.
        content_header.set_show_end_title_buttons(false);
        content_header.set_show_start_title_buttons(false);
        // The box and a button to run it, joined.
        let search_button = icon_button("edit-find-symbolic", "Search");
        search_button.set_valign(gtk::Align::Center);
        let search_bar = gtk::Box::new(gtk::Orientation::Horizontal, 0);
        search_bar.add_css_class("linked");
        search_bar.set_valign(gtk::Align::Center);
        search_bar.append(&search_entry);
        search_bar.append(&search_button);
        content_header.pack_end(&inbox_button);
        content_header.pack_end(&search_bar);
        content_header.pack_end(&members_toggle);
        content_header.pack_end(&share_button);
        content_header.pack_end(&pins_button);
        content_header.pack_end(&threads_button);
        content_header.pack_end(&dm_call_button);
        content_header.pack_end(&dm_add_button);
        content_header.pack_end(&side_chat_toggle);

        let banner = adw::Banner::new("");
        banner.set_revealed(false);

        // -- messages ----------------------------------------------------
        let messages_list = gtk::ListBox::new();
        messages_list.set_selection_mode(gtk::SelectionMode::None);
        messages_list.add_css_class("kc-messages");
        messages_list.set_valign(gtk::Align::End);
        crate::long_list::shorten(&messages_list);

        // Messages loading: floats over the chat (in the list's column it
        // pushed every message down as it came and went), at the top where
        // older ones come in (`sync_history_spinner`).
        let history_spinner = crate::widgets::loader(40);
        history_spinner.set_can_target(false);
        history_spinner.set_visible(false);

        // The spacer absorbs spare height so a short history sits at the
        // bottom of the pane, next to the composer.
        let messages_column = gtk::Box::new(gtk::Orientation::Vertical, 0);
        let spacer = gtk::Box::new(gtk::Orientation::Vertical, 0);
        spacer.set_vexpand(true);
        messages_column.append(&spacer);
        // Pages of older messages, above the list of the newest (see
        // `history_stack` for why they are not rows of the one list).
        let messages_history = crate::history_stack::HistoryStack::new();
        let channel_start = crate::channel_start::ChannelStart::new();
        messages_column.append(&channel_start.root);
        messages_column.append(&messages_history);
        messages_column.append(&messages_list);
        // The typing line above the composer supplies the rest of the gap.
        messages_column.set_margin_bottom(4);

        let messages_scroll = gtk::ScrolledWindow::new();
        crate::smooth_scroll::attach(&messages_scroll);
        crate::smooth_scroll::remember_past_top(&messages_scroll);
        messages_scroll.set_policy(gtk::PolicyType::Never, gtk::PolicyType::Automatic);
        messages_scroll.set_vexpand(true);
        messages_scroll.set_child(Some(&messages_column));
        // A button clicked in a message (a poll's Vote) takes the focus, and
        // a viewport scrolls the focused widget into view, moving the chat
        // away from where it was. The chat keeps its place itself.
        if let Some(viewport) = messages_scroll.child().and_downcast::<gtk::Viewport>() {
            viewport.set_scroll_to_focus(false);
        }

        let chat_placeholder = gtk::Box::new(gtk::Orientation::Vertical, 0);
        chat_placeholder.set_vexpand(true);
        let placeholder_scroll = gtk::ScrolledWindow::new();
        crate::smooth_scroll::attach(&placeholder_scroll);
        placeholder_scroll.set_policy(gtk::PolicyType::Never, gtk::PolicyType::Automatic);
        placeholder_scroll.set_child(Some(&chat_placeholder));

        // Voice channels show who is connected instead of a message list.
        let voice_view = gtk::Box::new(gtk::Orientation::Vertical, 8);
        voice_view.set_valign(gtk::Align::Center);
        voice_view.set_margin_top(12);
        voice_view.set_margin_bottom(12);
        voice_view.set_margin_start(12);
        voice_view.set_margin_end(12);
        let voice_scroll = gtk::ScrolledWindow::new();
        crate::smooth_scroll::attach(&voice_scroll);
        voice_scroll.set_policy(gtk::PolicyType::Never, gtk::PolicyType::Automatic);
        voice_scroll.set_child(Some(&voice_view));

        // One hover toolbar for the whole list, placed over the hovered row
        // by `connect_chat`.
        let toolbar = gtk::Box::new(gtk::Orientation::Horizontal, 0);
        toolbar.add_css_class("kc-toolbar");
        toolbar.set_visible(false);
        let message_overlay = gtk::Overlay::new();
        message_overlay.set_child(Some(&messages_scroll));
        message_overlay.add_overlay(&history_spinner);
        let new_messages = crate::new_messages::NewMessages::new();
        message_overlay.add_overlay(&new_messages.bar);
        message_overlay.add_overlay(&toolbar);

        let message_stack = gtk::Stack::new();
        message_stack.add_named(&message_overlay, Some("messages"));
        message_stack.add_named(&placeholder_scroll, Some("placeholder"));
        // Between the click on a server or DM and its messages.
        message_stack.add_named(&crate::widgets::loader(28), Some("blank"));
        message_stack.set_vexpand(true);
        // The placeholder page is taller than a short window allows; it must
        // not set the minimum height of the message list.
        message_stack.set_vhomogeneous(false);

        // -- composer ----------------------------------------------------
        let context_label = gtk::Label::new(None);
        context_label.set_xalign(0.0);
        context_label.set_hexpand(true);
        context_label.set_ellipsize(gtk::pango::EllipsizeMode::End);
        let context_ping = gtk::ToggleButton::with_label("@ ON");
        context_ping.add_css_class("flat");
        context_ping.set_active(true);
        context_ping.set_tooltip_text(Some("Notify the author of the message you reply to"));
        let context_cancel = icon_button("window-close-symbolic", "Cancel");
        let context_bar = gtk::Box::new(gtk::Orientation::Horizontal, 6);
        context_bar.add_css_class("kc-composer-bar");
        context_bar.append(&context_label);
        context_bar.append(&context_ping);
        context_bar.append(&context_cancel);
        context_bar.set_visible(false);

        let upload_tray = gtk::Box::new(gtk::Orientation::Horizontal, 8);
        upload_tray.add_css_class("kc-composer-bar");
        upload_tray.set_visible(false);

        let composer = gtk::TextView::new();
        composer.set_wrap_mode(gtk::WrapMode::WordChar);
        composer.set_accepts_tab(false);
        composer.set_top_margin(16);
        composer.set_bottom_margin(16);
        composer.set_left_margin(4);
        composer.set_right_margin(4);

        let composer_hint = gtk::Label::new(None);
        composer_hint.set_xalign(0.0);
        composer_hint.set_margin_start(4);
        composer_hint.add_css_class("dim-label");
        composer_hint.set_can_target(false);
        composer_hint.set_ellipsize(gtk::pango::EllipsizeMode::End);

        let composer_scroll = gtk::ScrolledWindow::new();
        composer_scroll.set_policy(gtk::PolicyType::Never, gtk::PolicyType::Automatic);
        composer_scroll.set_max_content_height(COMPOSER_MAX_HEIGHT);
        composer_scroll.set_propagate_natural_height(true);
        composer_scroll.set_child(Some(&composer));
        fit_composer_height(&composer, &composer_scroll);

        let composer_overlay = gtk::Overlay::new();
        composer_overlay.set_hexpand(true);
        // Centre the text vertically: the round buttons beside it are taller
        // than a single line, so a top-aligned entry looked lifted.
        composer_overlay.set_valign(gtk::Align::Center);
        composer_overlay.set_child(Some(&composer_scroll));
        composer_overlay.add_overlay(&composer_hint);
        // In the text area's bottom-right corner, as in Discord: it takes no
        // width from the text.
        let length_label = gtk::Label::new(None);
        length_label.add_css_class("kc-length");
        length_label.add_css_class("caption");
        length_label.set_halign(gtk::Align::End);
        length_label.set_valign(gtk::Align::End);
        length_label.set_can_target(false);
        length_label.set_visible(false);
        composer_overlay.add_overlay(&length_label);
        composer_hint.set_valign(gtk::Align::Center);

        // Files, polls, stickers and voice messages, behind a hamburger
        // (drawn: the icon theme's menu icon is three dots).
        let attach_button = icon_button("open-menu-symbolic", "More");
        let hamburger = gtk::DrawingArea::new();
        hamburger.set_content_width(16);
        hamburger.set_content_height(16);
        hamburger.set_halign(gtk::Align::Center);
        hamburger.set_valign(gtk::Align::Center);
        hamburger.set_draw_func(|area, cr, width, height| {
            let colour = area.color();
            cr.set_source_rgba(
                f64::from(colour.red()),
                f64::from(colour.green()),
                f64::from(colour.blue()),
                f64::from(colour.alpha()),
            );
            let (width, height) = (f64::from(width), f64::from(height));
            for line in 0..3 {
                let y = height / 2.0 + (f64::from(line) - 1.0) * 5.0 - 1.0;
                cr.rectangle(1.0, y.round(), width - 2.0, 2.0);
            }
            let _ = cr.fill();
        });
        attach_button.set_child(Some(&hamburger));
        attach_button.set_valign(gtk::Align::Center);
        attach_button.add_css_class("circular");

        // Shows and switches whether others see you typing.
        let typing_toggle = gtk::Button::new();
        typing_toggle.add_css_class("flat");
        typing_toggle.add_css_class("circular");
        typing_toggle.set_valign(gtk::Align::Center);

        let gif_button = gtk::MenuButton::new();
        gif_button.add_css_class("flat");
        // A child label instead of `set_label`, which adds a menu arrow.
        gif_button.set_child(Some(&gtk::Label::new(Some("GIF"))));
        gif_button.set_tooltip_text(Some("Send a GIF"));
        gif_button.set_valign(gtk::Align::Center);
        gif_button.set_direction(gtk::ArrowType::Up);

        let emoji_button = gtk::MenuButton::new();
        emoji_button.add_css_class("flat");
        emoji_button.add_css_class("circular");
        emoji_button.set_tooltip_text(Some("Emoji"));
        emoji_button.set_valign(gtk::Align::Center);
        emoji_button.set_direction(gtk::ArrowType::Up);
        if icon_available("face-smile-symbolic") {
            emoji_button.set_icon_name("face-smile-symbolic");
        } else {
            emoji_button.set_label("Emoji");
        }

        let send_button = icon_button(
            first_icon(&["paper-plane-symbolic", "kc-send-symbolic"]),
            "Send Message",
        );
        send_button.add_css_class("circular");
        send_button.set_valign(gtk::Align::Center);

        let composer_box = gtk::Box::new(gtk::Orientation::Horizontal, 4);
        composer_box.add_css_class("kc-composer");
        composer_box.append(&attach_button);
        composer_box.append(&composer_overlay);
        composer_box.append(&typing_toggle);
        composer_box.append(&emoji_button);
        composer_box.append(&gif_button);
        composer_box.append(&send_button);
        // Padding lives on the children so the rounded background reaches
        // the edges.
        attach_button.set_margin_start(6);
        send_button.set_margin_end(6);

        let completion_list = gtk::ListBox::new();
        completion_list.set_selection_mode(gtk::SelectionMode::Browse);
        completion_list.add_css_class("navigation-sidebar");
        let completion = gtk::Popover::new();
        completion.set_child(Some(&completion_list));
        completion.set_autohide(false);
        completion.set_can_focus(false);
        completion.set_has_arrow(false);
        completion.set_position(gtk::PositionType::Top);
        completion.set_halign(gtk::Align::Start);
        completion.set_parent(&composer_box);

        let blocked_label = gtk::Label::new(Some(
            "You do not have permission to send messages in this channel.",
        ));
        blocked_label.add_css_class("dim-label");
        blocked_label.set_margin_top(12);
        blocked_label.set_margin_bottom(12);
        blocked_label.set_visible(false);

        // "Someone is typing", just above the bar. Its line is reserved so
        // the bar does not move when someone starts typing.
        let typing_label = gtk::Label::new(None);
        typing_label.set_xalign(0.0);
        typing_label.set_margin_start(8);
        typing_label.set_margin_bottom(2);
        typing_label.add_css_class("caption");
        typing_label.add_css_class("dim-label");
        typing_label.set_ellipsize(gtk::pango::EllipsizeMode::End);
        typing_label.set_height_request(18);
        typing_label.set_valign(gtk::Align::End);

        let composer_area = gtk::Box::new(gtk::Orientation::Vertical, 0);
        composer_area.set_margin_start(16);
        composer_area.set_margin_end(16);
        // The same gap below the bar as beside it.
        composer_area.set_margin_bottom(16);
        composer_area.append(&typing_label);
        composer_area.append(&context_bar);
        composer_area.append(&upload_tray);
        composer_area.append(&composer_box);
        composer_area.append(&blocked_label);
        let request_bar = gtk::Box::new(gtk::Orientation::Horizontal, 8);
        request_bar.add_css_class("card");
        request_bar.add_css_class("kc-request-bar");
        request_bar.set_visible(false);
        composer_area.append(&request_bar);

        let chat_box = gtk::Box::new(gtk::Orientation::Vertical, 0);
        chat_box.append(&message_stack);
        chat_box.append(&composer_area);
        chat_box.set_size_request(-1, 160);

        // A call sits above the chat, as in Discord, and the divider between
        // them drags. Voice channels show the call alone, and without a
        // call the chat has the whole column.
        voice_scroll.set_size_request(-1, crate::settings::CALL_HEIGHT_MIN);
        voice_scroll.set_visible(false);
        let call_split = gtk::Paned::new(gtk::Orientation::Vertical);
        let call_bar = crate::call_bar::CallBar::new(&voice_scroll);
        call_split.set_start_child(Some(&call_bar.overlay));
        let (call_away, call_away_back) = crate::call_page::away_page();
        // Files dragged over the chat show where they will go.
        let chat_drop_hint = gtk::Box::new(gtk::Orientation::Vertical, 8);
        chat_drop_hint.add_css_class("kc-drop-hint");
        chat_drop_hint.set_valign(gtk::Align::Fill);
        chat_drop_hint.set_halign(gtk::Align::Fill);
        chat_drop_hint.set_can_target(false);
        chat_drop_hint.set_visible(false);
        let drop_icon = gtk::Image::from_icon_name("document-send-symbolic");
        drop_icon.set_pixel_size(48);
        drop_icon.set_vexpand(true);
        drop_icon.set_valign(gtk::Align::End);
        chat_drop_hint.append(&drop_icon);
        let drop_label = gtk::Label::new(Some("Drop to Upload"));
        drop_label.add_css_class("title-2");
        drop_label.set_vexpand(true);
        drop_label.set_valign(gtk::Align::Start);
        chat_drop_hint.append(&drop_label);
        let chat_drop = gtk::Overlay::new();
        chat_drop.set_child(Some(&chat_box));
        chat_drop.add_overlay(&chat_drop_hint);
        // A call shown alone hides the chat: the overlay goes with it.
        chat_box
            .bind_property("visible", &chat_drop, "visible")
            .sync_create()
            .build();
        call_split.set_end_child(Some(&chat_drop));
        call_split.set_resize_start_child(false);
        call_split.set_shrink_start_child(false);
        call_split.set_shrink_end_child(false);
        call_split.set_vexpand(true);

        let chat_column = gtk::Box::new(gtk::Orientation::Vertical, 0);
        chat_column.add_css_class("kc-chat-body");
        chat_column.append(&call_split);
        chat_column.append(&crate::chat_select::color_label());

        // -- member list -------------------------------------------------
        let member_counts = crate::member_counts::MemberCounts::new();

        let members_box = crate::long_list::long_box(3);
        members_box.set_margin_bottom(8);
        members_box.set_margin_start(8);
        members_box.set_margin_end(8);
        members_box.set_valign(gtk::Align::Start);
        let members_scroll = gtk::ScrolledWindow::new();
        crate::smooth_scroll::attach(&members_scroll);
        members_scroll.set_policy(gtk::PolicyType::Never, gtk::PolicyType::Automatic);
        members_scroll.set_vexpand(true);
        members_scroll.set_child(Some(&members_box));

        let members_panel = gtk::Box::new(gtk::Orientation::Vertical, 0);
        members_panel.add_css_class("kc-pane-members");
        members_panel.append(&member_counts.tiles);
        members_panel.append(&members_scroll);

        let split = adw::OverlaySplitView::new();
        split.set_sidebar_position(gtk::PackType::End);
        split.set_content(Some(&chat_column));
        let sidebar_stack = gtk::Stack::new();
        crate::motion::fade_pages(&sidebar_stack);
        sidebar_stack.add_named(&members_panel, Some("members"));
        split.set_sidebar(Some(&sidebar_stack));
        split.set_min_sidebar_width(220.0);
        split.set_max_sidebar_width(260.0);
        split.set_show_sidebar(false);

        // -- friends page ------------------------------------------------
        let friends_box = gtk::Box::new(gtk::Orientation::Vertical, 0);
        let friends_clamp = adw::Clamp::new();
        friends_clamp.set_maximum_size(760);
        friends_clamp.set_child(Some(&friends_box));
        let friends_scroll = gtk::ScrolledWindow::new();
        crate::smooth_scroll::attach(&friends_scroll);
        friends_scroll.add_css_class("kc-pane-friends");
        friends_scroll.set_policy(gtk::PolicyType::Never, gtk::PolicyType::Automatic);
        friends_scroll.set_child(Some(&friends_clamp));

        let content_stack = gtk::Stack::new();
        content_stack.add_named(&split, Some("chat"));
        content_stack.add_named(&friends_scroll, Some("friends"));

        let content = adw::ToolbarView::new();
        content.add_css_class("kc-pane-chat");
        content.add_top_bar(&content_header);
        content.add_top_bar(&banner);
        content.set_content(Some(&content_stack));
        content.set_hexpand(true);

        // The sidebar keeps its width when the window resizes; dragging the
        // handle changes it.
        let capture = CapturePreferences::load();
        capture.apply_devices();
        let sidebar_paned = gtk::Paned::new(gtk::Orientation::Horizontal);
        sidebar_paned.set_start_child(Some(&channel_sidebar));
        sidebar_paned.set_end_child(Some(&content));
        sidebar_paned.set_resize_start_child(false);
        sidebar_paned.set_shrink_start_child(false);
        sidebar_paned.set_resize_end_child(true);
        sidebar_paned.set_shrink_end_child(false);
        sidebar_paned.set_position(capture.sidebar_width.clamp(SIDEBAR_MIN, SIDEBAR_MAX));
        sidebar_paned.set_hexpand(true);

        let body = gtk::Box::new(gtk::Orientation::Horizontal, 0);
        body.append(&guild_scroll);
        body.append(&sidebar_paned);
        let panes = crate::narrow::Panes::new(&body, &guild_scroll, &channel_sidebar, &content);
        content_header.pack_start(&panes.to_lists);
        content_header.pack_start(&title_box);
        sidebar_header.pack_end(&panes.to_open);
        // Across the top: the app's name with its logo, in the middle, and
        // the window's buttons.
        let chat_page = adw::ToolbarView::new();
        chat_page.add_top_bar(&title_bar());
        chat_page.set_content(Some(&panes.bin));
        stack.add_named(&chat_page, Some("chat"));

        // Notices drop in at the top, under the header bars, where they do
        // not cover the message box.
        // No spacing: each notice's margin parts them, and leaves the
        // revealer room for the pill's shadow.
        let notices = gtk::Box::new(gtk::Orientation::Vertical, 0);
        notices.set_halign(gtk::Align::Center);
        notices.set_valign(gtk::Align::Start);
        notices.set_margin_top(90);
        let page = gtk::Overlay::new();
        page.set_child(Some(&stack));
        page.add_overlay(&notices);
        crate::shader_warmup::begin(&page);
        window.set_content(Some(&page));
        window.add_css_class("kc-main-window");
        crate::interface_size::watch(&window);

        let images = ImageCache::new(runtime.clone());
        let saved_volumes = crate::volumes::Volumes::load();

        Rc::new(Self {
            window,
            stack,
            notices,
            login,
            guild_box,
            guild_name_label,
            guild_menu,
            guild_menu_arrow,
            channel_box,
            account_button,
            account_popover,
            account_popover_box,
            user_avatar,
            user_avatar_slot,
            user_name_label,
            user_status_label,
            user_status_emoji,
            voice_panel,
            voice_channel_label,
            voice_elapsed,
            voice_status_label,
            ping,
            ping_history: RefCell::new(std::collections::VecDeque::new()),
            voice_leave,
            voice_mute,
            voice_deafen,
            voice_camera,
            voice_screen,
            voice_soundboard,
            voice_activities,
            capture_button,
            sidebar_paned,
            panes,
            banner,
            header_icon,
            channel_title_label,
            channel_topic_label,
            search_entry,
            search_button,
            pins_button,
            threads_button,
            inbox_button,
            share_button,
            members_toggle,
            dm_call_button,
            dm_add_button,
            side_chat_toggle,
            content_stack,
            split,
            sidebar_stack,
            search: RefCell::new(None),
            messages_scroll,
            message_stack: message_stack.clone(),
            call_split,
            call_area: voice_scroll,
            call_bar,
            call_away,
            call_away_back,
            call_window: RefCell::new(None),
            calls_over_chat: RefCell::new(HashMap::new()),
            chat_box,
            message_overlay,
            toolbar,
            hover: RefCell::new(crate::chat::Hover::default()),
            messages_list,
            messages_history,
            messages_column,
            channel_start,
            history_spinner,
            new_messages,
            chat_placeholder,
            voice_view,
            voice_tiles: RefCell::new(HashMap::new()),
            call_drawn: RefCell::default(),
            videos: RefCell::new(HashMap::new()),
            focused_video: Cell::new(None),
            popouts: RefCell::new(HashMap::new()),
            aux_windows: RefCell::new(HashMap::new()),
            members_hidden: Cell::new(false),
            voice_demo: RefCell::new(None),
            video_info: RefCell::default(),
            incoming_call: RefCell::new(None),
            call_question: RefCell::new(None),
            notifications: RefCell::new(Default::default()),
            sounds: Default::default(),
            user_volumes: RefCell::new(saved_volumes.users()),
            stream_volumes: RefCell::new(saved_volumes.streams()),
            soundboard_volumes: RefCell::new(saved_volumes.soundboard()),
            last_channel_click: Cell::new(None),
            call_timer: RefCell::new(None),
            typing_label,
            composer_area,
            chat_drop,
            chat_drop_hint,
            composer_box,
            composer,
            composer_hint,
            context_bar,
            context_label,
            context_ping,
            context_cancel,
            upload_tray,
            attach_button,
            gif_button,
            typing_toggle,
            emoji_button,
            send_button,
            length_label,
            blocked_label,
            request_bar,
            completion,
            completion_list,
            friends_box,
            members_box,
            members_shown: RefCell::default(),
            member_counts,
            model: RefCell::new(Model {
                accounts,
                sessions: HashMap::new(),
                active: None,
            }),
            cmd_tx,
            runtime,
            ui_tx,
            images,
            capture: RefCell::new(capture),
            live_stream: RefCell::new(None),
            window_identifier: RefCell::new(None),
            chat: RefCell::new(ChatView::default()),
            show_members: Cell::new(true),
            side_chat: Cell::new(false),
            members_guard: Cell::new(false),
            speaking: RefCell::new(HashSet::new()),
            voice_rows: RefCell::new(HashMap::new()),
            sidebar_redraw_queued: Cell::new(false),
            render_all_queued: Cell::new(false),
            account_menu_shown: RefCell::default(),
            render_rest_queued: Cell::new(false),
            guild_rows_left: Cell::new(false),
            guild_rows_queued: Cell::new(false),
            guild_rows_loader: RefCell::default(),
            server_shown: Cell::new(None),
            call_watching: Cell::new(false),
            call_placed: Cell::new((0, 0)),
            friends_redraw_queued: Cell::new(false),
            sidebar_shown: Cell::new(None),
            rail_fingerprint: Cell::new(None),
            channels_fingerprint: Cell::new(None),
            guild_rows: RefCell::default(),
            dm_rows: RefCell::default(),
            rail_pieces: RefCell::default(),
            players: RefCell::new(Vec::new()),
            far_pictures: RefCell::default(),
            pictures_looked_at: Cell::new(false),
            players_update_queued: Cell::new(false),
        })
    }

    /// Shows a transient message at the top of the window. Empty text is
    /// ignored, so callers can pass a cleared status through.
    pub(crate) fn set_status(&self, text: &str) {
        if text.is_empty() {
            return;
        }
        self.notify(text, None, 4);
    }

    /// A notice at the top of the window, with an optional action button.
    /// It goes after `seconds`, or when closed or acted on; at most three
    /// show at once.
    pub(crate) fn notify(&self, text: &str, action: Option<(&str, NoticeAction)>, seconds: u32) {
        let label = gtk::Label::new(Some(text));
        label.set_wrap(true);
        label.set_max_width_chars(60);
        label.set_xalign(0.0);
        let row = gtk::Box::new(gtk::Orientation::Horizontal, 8);
        row.add_css_class("kc-notice");
        // Each pill as wide as its own text, not stretched to the widest
        // notice showing.
        row.set_halign(gtk::Align::Center);
        row.append(&label);
        let revealer = gtk::Revealer::new();
        revealer.set_transition_type(gtk::RevealerTransitionType::SlideDown);
        revealer.set_child(Some(&row));
        if let Some((title, callback)) = action {
            let button = gtk::Button::with_label(title);
            button.add_css_class("flat");
            button.set_valign(gtk::Align::Center);
            let notice = revealer.downgrade();
            button.connect_clicked(move |_| {
                callback();
                if let Some(notice) = notice.upgrade() {
                    dismiss_notice(&notice);
                }
            });
            row.append(&button);
        }
        let close = gtk::Button::from_icon_name("window-close-symbolic");
        close.add_css_class("flat");
        close.add_css_class("circular");
        close.set_valign(gtk::Align::Center);
        close.set_tooltip_text(Some("Dismiss"));
        let notice = revealer.downgrade();
        close.connect_clicked(move |_| {
            if let Some(notice) = notice.upgrade() {
                dismiss_notice(&notice);
            }
        });
        row.append(&close);

        self.notices.append(&revealer);
        let shown = revealer.downgrade();
        glib::idle_add_local_once(move || {
            if let Some(notice) = shown.upgrade() {
                notice.set_reveal_child(true);
            }
        });
        // The oldest makes way.
        let mut showing = Vec::new();
        let mut child = self.notices.first_child();
        while let Some(widget) = child {
            child = widget.next_sibling();
            if let Ok(notice) = widget.downcast::<gtk::Revealer>()
                && !notice.has_css_class("kc-leaving")
            {
                showing.push(notice);
            }
        }
        for notice in showing.iter().take(showing.len().saturating_sub(3)) {
            dismiss_notice(notice);
        }
        let notice = revealer.downgrade();
        glib::timeout_add_seconds_local_once(seconds, move || {
            if let Some(notice) = notice.upgrade() {
                dismiss_notice(&notice);
            }
        });
    }

    /// Runs `future` on the Tokio runtime, then `done` with its result on the
    /// GTK thread.
    pub(crate) fn spawn<T: Send + 'static>(
        self: &Rc<Self>,
        future: impl std::future::Future<Output = T> + Send + 'static,
        done: impl FnOnce(&Rc<AppState>, T) + Send + 'static,
    ) {
        let ui = self.ui_tx.clone();
        let what = std::any::type_name_of_val(&done);
        self.runtime.spawn(async move {
            let result = future.await;
            let done = move |app: &Rc<AppState>| crate::stalls::step(what, || done(app, result));
            let _ = ui.send(crate::session::ui_task(done)).await;
        });
    }

    /// The active account with its REST client and store.
    pub(crate) fn active(&self) -> Option<(AccountId, kc_http::HttpClient, kc_state::Store)> {
        let model = self.model.borrow();
        let active = model.active?;
        let session = model.sessions.get(&active)?;
        Some((active, session.http.clone(), session.store.clone()))
    }

    /// Reads from the active session.
    pub(crate) fn with_session<R>(&self, read: impl FnOnce(&Session) -> R) -> Option<R> {
        let model = self.model.borrow();
        let session = model.sessions.get(&model.active?)?;
        Some(read(session))
    }

    /// Mutates the active session.
    pub(crate) fn with_session_mut<R>(&self, write: impl FnOnce(&mut Session) -> R) -> Option<R> {
        let mut model = self.model.borrow_mut();
        let active = model.active?;
        let session = model.sessions.get_mut(&active)?;
        Some(write(session))
    }

    /// Mutates one account's session, shown or not.
    pub(crate) fn with_account_session_mut<R>(
        &self,
        account: crate::session::AccountId,
        write: impl FnOnce(&mut Session) -> R,
    ) -> Option<R> {
        let mut model = self.model.borrow_mut();
        Some(write(model.sessions.get_mut(&account)?))
    }
}

/// What a notice's action button does.
pub(crate) type NoticeAction = Box<dyn Fn()>;

/// Slides a notice away, then removes it.
fn dismiss_notice(notice: &gtk::Revealer) {
    if notice.has_css_class("kc-leaving") {
        return;
    }
    notice.add_css_class("kc-leaving");
    notice.set_reveal_child(false);
    let gone = notice.downgrade();
    let wait = u64::from(notice.transition_duration()) + 50;
    glib::timeout_add_local_once(std::time::Duration::from_millis(wait), move || {
        if let Some(notice) = gone.upgrade()
            && let Some(parent) = notice.parent().and_downcast::<gtk::Box>()
        {
            parent.remove(&notice);
        }
    });
}

/// The logo, as drawn in the title bar.
const LOGO: &[u8] = include_bytes!("../../../data/icons/hicolor/64x64/apps/io.github.kyleraykbs.Kubecord.png");

/// The bar across the top of the window: the logo and "Kubecord" in the
/// middle, the window's buttons at the ends.
fn title_bar() -> adw::HeaderBar {
    let logo = gtk::Image::new();
    logo.set_pixel_size(28);
    if let Ok(texture) = gtk::gdk::Texture::from_bytes(&gtk::glib::Bytes::from_static(LOGO)) {
        logo.set_paintable(Some(&texture));
    }
    let name = gtk::Label::new(Some("Kubecord"));
    name.add_css_class("kc-app-name");
    let title = gtk::Box::new(gtk::Orientation::Horizontal, 8);
    title.append(&logo);
    title.append(&name);
    let bar = adw::HeaderBar::new();
    bar.add_css_class("kc-title-bar");
    bar.set_title_widget(Some(&title));
    // The logo is in the middle already: no window icon in the corner too
    // (shown when the desktop's button layout asks for one).
    if let Some(settings) = gtk::Settings::default() {
        let without_icon = |settings: &gtk::Settings, bar: &adw::HeaderBar| {
            let layout = settings.gtk_decoration_layout().map(|layout| layout.to_string()).unwrap_or_default();
            bar.set_decoration_layout(Some(&layout_without_icon(&layout)));
        };
        without_icon(&settings, &bar);
        let weak = bar.downgrade();
        settings.connect_gtk_decoration_layout_notify(move |settings| {
            if let Some(bar) = weak.upgrade() {
                without_icon(settings, &bar);
            }
        });
    }
    bar
}

/// A window button layout (`icon:minimize,close`) without the window icon.
fn layout_without_icon(layout: &str) -> String {
    layout
        .split(':')
        .map(|side| side.split(',').filter(|button| button.trim() != "icon").collect::<Vec<_>>().join(","))
        .collect::<Vec<_>>()
        .join(":")
}

#[cfg(test)]
mod title_tests {
    #[test]
    fn the_window_icon_leaves_the_layout() {
        assert_eq!(super::layout_without_icon("icon:minimize,maximize,close"), ":minimize,maximize,close");
        assert_eq!(super::layout_without_icon("close,icon:menu"), "close:menu");
        assert_eq!(super::layout_without_icon(":close"), ":close");
    }
}

/// The tallest the composer grows before its text scrolls.
const COMPOSER_MAX_HEIGHT: i32 = 220;

/// Keeps the composer exactly as tall as its text, and its text in place.
///
/// GTK's text view in a scrolled window does not do this by itself, in
/// several ways (each found by typing into it key by key and measuring where
/// the text sat; see the `composer-type` demo):
///
/// - The view does not always measure itself again when its text changes how
///   it wraps or gains a line (Shift+Enter). The height is instead worked out
///   from where the last character is drawn, which is always current, and
///   the scrolled window is held to that (up to [`COMPOSER_MAX_HEIGHT`]).
/// - When a line is added, the view scrolls (animated) to keep the cursor
///   in sight, because for a moment the box still has its old height. The
///   box then grows, but an allocation during that animation leaves the
///   scroll range as it was (`gtk_text_view_size_allocate` skips an
///   animating adjustment), so the text stayed scrolled up in a box that
///   fits it: off-centre until the next resize. While the text fits there
///   is nothing to scroll, so the offset is held at zero the moment
///   anything moves it, and a stale range is refreshed.
/// - A scrollbar that takes room (where overlay scrolling is off) narrows
///   the text, which can wrap it onto one more line, which grows the box,
///   which hides the scrollbar, and round again. There is no scrollbar at
///   all while the text fits.
/// - Past the tallest the box gets, the text scrolls. Typing at its end
///   keeps the end in view with its margin below, not flush against the
///   edge as GTK's cursor-following leaves it.
fn fit_composer_height(composer: &gtk::TextView, scroll: &gtk::ScrolledWindow) {
    use std::cell::Cell;
    use std::rc::Rc;
    /// Frames to check for after a change, and the most to keep checking
    /// while the scroll range has not caught up.
    const FRAMES: u32 = 10;
    const FRAMES_MOST: u32 = 240;

    /// The height the box needs for all of its text.
    fn needed(view: &gtk::TextView) -> i32 {
        // The whole line, not the cursor's place in it: beside an emoji
        // that is only as tall as the emoji.
        let (top, height) = view.line_yrange(&view.buffer().end_iter());
        let needed = top + height + view.top_margin() + view.bottom_margin();
        // The view rounds a wrapped paragraph's height as a whole, which can
        // differ from this by a pixel. Its own figure is exact whenever it
        // is current, which it is when the two are this close.
        let (_, measured, ..) = view.measure(gtk::Orientation::Vertical, view.width().max(1));
        let needed = if (measured - needed).abs() <= 2 { measured } else { needed };
        // An emoji alone takes less than a line of words: no jump once one
        // stands beside it.
        let line = view.pango_context().metrics(None, None).height();
        let line = (f64::from(line) / f64::from(gtk::pango::SCALE)).round() as i32;
        needed.max(line + view.top_margin() + view.bottom_margin())
    }

    /// Whether the cursor is on the text's last line.
    fn at_end(view: &gtk::TextView) -> bool {
        let buffer = view.buffer();
        let cursor = view.iter_location(&buffer.iter_at_mark(&buffer.get_insert()));
        let end = view.iter_location(&buffer.end_iter());
        // Beside an emoji it sits a little differently in the same line.
        cursor.y() + cursor.height() > end.y()
    }

    /// With text that fits, the view is never scrolled. Setting the value
    /// also ends GTK's scroll animation.
    fn hold_still(view: &gtk::TextView) {
        if needed(view) > COMPOSER_MAX_HEIGHT {
            return;
        }
        if let Some(adjustment) = view.vadjustment()
            && adjustment.value() != 0.0
        {
            adjustment.set_value(0.0);
        }
    }

    // Set on a resize of text that scrolls: the view scrolled to the cursor
    // for its old height, so the cursor is shown again once the new one is
    // laid out.
    let reveal = Rc::new(Cell::new(false));
    // Returns whether everything has settled. `typed`: this follows a change
    // of text, when the end of the text is kept in view.
    let fit = {
        let scroll = scroll.downgrade();
        let reveal = reveal.clone();
        move |view: &gtk::TextView, typed: bool| -> bool {
            let Some(scroll) = scroll.upgrade() else { return true };
            let needed = needed(view);
            let scrolls = needed > COMPOSER_MAX_HEIGHT;
            // A scrollbar only for text that scrolls: one that came and went
            // with the box's height would change the text's width with it.
            let policy = if scrolls { gtk::PolicyType::Automatic } else { gtk::PolicyType::External };
            if scroll.vscrollbar_policy() != policy {
                scroll.set_policy(gtk::PolicyType::Never, policy);
            }
            let height = needed.clamp(1, COMPOSER_MAX_HEIGHT);
            let resized =
                scroll.min_content_height() != height || scroll.max_content_height() != height;
            if resized {
                // GTK refuses a minimum above the maximum: move the one on
                // the side it is going first.
                if height > scroll.min_content_height() {
                    scroll.set_max_content_height(height);
                    scroll.set_min_content_height(height);
                } else {
                    scroll.set_min_content_height(height);
                    scroll.set_max_content_height(height);
                }
            }
            let adjustment = view.vadjustment();
            let stale = adjustment
                .as_ref()
                .is_some_and(|adjustment| view.height() > 0 && adjustment.page_size() != f64::from(view.height()));
            let mut moved = false;
            if !scrolls {
                reveal.set(false);
                hold_still(view);
            } else if typed && at_end(view) {
                // Typing at the end: the end stays in view, margin and all.
                reveal.set(false);
                if let Some(adjustment) = &adjustment {
                    let bottom = (adjustment.upper() - adjustment.page_size()).max(0.0);
                    if adjustment.value() != bottom {
                        adjustment.set_value(bottom);
                        moved = true;
                    }
                }
            } else if reveal.replace(resized) || (typed && resized) {
                view.scroll_mark_onscreen(&view.buffer().get_insert());
            }
            // The scroll range GTK left behind during an animation: the
            // next allocation (once nothing animates) brings it up to date.
            if stale {
                view.queue_allocate();
            }
            !resized && !stale && !moved
        }
    };
    fit(composer, false);

    let left = Rc::new(Cell::new(0u32));
    // Whether the checks running were started by a change of text.
    let typed = Rc::new(Cell::new(false));
    let start = {
        let view = composer.downgrade();
        let typed = typed.clone();
        move |by_typing: bool| {
            let Some(view) = view.upgrade() else { return };
            if by_typing {
                typed.set(true);
            }
            // One check running at a time, kept going while typing continues.
            let running = left.get() > 0;
            left.set(FRAMES);
            if running {
                return;
            }
            let left = left.clone();
            let fit = fit.clone();
            let typed = typed.clone();
            let most = Cell::new(FRAMES_MOST);
            view.add_tick_callback(move |view, _| {
                let settled = fit(view, typed.get());
                left.set(left.get().saturating_sub(1));
                most.set(most.get().saturating_sub(1));
                // Not settled yet: one more frame (but not for ever).
                if !settled && left.get() == 0 && most.get() > 0 {
                    left.set(1);
                }
                if left.get() > 0 {
                    glib::ControlFlow::Continue
                } else {
                    typed.set(false);
                    glib::ControlFlow::Break
                }
            });
        }
    };
    let on_text = start.clone();
    composer.buffer().connect_changed(move |_| on_text(true));
    // A new width rewraps the text: the horizontal adjustment changes with it.
    let on_width = start.clone();
    composer.hadjustment().inspect(|adjustment| {
        adjustment.connect_changed(move |_| on_width(false));
    });
    // The scroll offset is held at zero the moment anything moves it while
    // the text fits (the cursor-following animation, a drag, a wheel), and
    // a change of range starts the checks above.
    if let Some(adjustment) = composer.vadjustment() {
        let view = composer.downgrade();
        let holding = Cell::new(false);
        adjustment.connect_value_changed(move |_| {
            let Some(view) = view.upgrade() else { return };
            if !holding.replace(true) {
                hold_still(&view);
                holding.set(false);
            }
        });
        adjustment.connect_changed(move |_| start(false));
    }
}
