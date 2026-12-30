//! Theming: the system's libadwaita colors or Discord's own palette, and the
//! optional use of Discord's own typeface (gg sans).
//!
//! gg sans is Discord's and is not shipped with kubecord. Like the sounds, it
//! is downloaded on request from discord.com's public web app (no account
//! details are sent) into the cache. Discord serves it as WOFF2, which Pango
//! refuses (it skips fonts in a WOFF wrapper), so each file is unwrapped to a
//! plain TrueType file on download.

use std::cell::{Cell, RefCell};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::LazyLock;

use gtk::prelude::*;
use libadwaita as adw;

use crate::settings::{CapturePreferences, DiscordDarkTheme};
use crate::shell::AppState;

const WEB_APP: &str = "https://discord.com/app";
/// Stylesheets read at most while looking for the font. The faces sit in the
/// main stylesheet, which the page links near the end, so the list is read
/// from the end.
const MAX_STYLESHEETS: usize = 40;
/// The family name Discord's CSS (and the font files) use.
pub(crate) const FAMILY: &str = "gg sans";

static STYLESHEET: LazyLock<regex::Regex> =
    LazyLock::new(|| regex::Regex::new(r"/assets/[A-Za-z0-9._-]+\.css").unwrap());
static FONT_FACE: LazyLock<regex::Regex> =
    LazyLock::new(|| regex::Regex::new(r"@font-face\s*\{([^}]*)\}").unwrap());

thread_local! {
    /// Discord's palette, while the system's colors are not followed.
    static PALETTE_CSS: RefCell<Option<gtk::CssProvider>> = const { RefCell::new(None) };
    /// The stylesheet that puts gg sans on every widget, while it is on.
    static FONT_CSS: RefCell<Option<gtk::CssProvider>> = const { RefCell::new(None) };
    /// Square Icons, while on.
    static SQUARE_CSS: RefCell<Option<gtk::CssProvider>> = const { RefCell::new(None) };
    /// The see-through background, while on.
    static TRANSPARENCY_CSS: RefCell<Option<gtk::CssProvider>> = const { RefCell::new(None) };
    /// gg sans has been registered with Pango this run (it cannot be taken
    /// back out; turning the setting off only stops using it).
    static REGISTERED: Cell<bool> = const { Cell::new(false) };
    /// A download is under way.
    static FETCHING: Cell<bool> = const { Cell::new(false) };
}

/// Applies the colors: the system's libadwaita palette (and its light/dark
/// preference), or Discord's own palette in its dark or light theme.
pub(crate) fn apply_color_scheme(prefs: &CapturePreferences) {
    let scheme = if prefs.follow_system_scheme {
        adw::ColorScheme::Default
    } else if DiscordTheme::of(prefs).is_dark() {
        adw::ColorScheme::ForceDark
    } else {
        adw::ColorScheme::ForceLight
    };
    let manager = adw::StyleManager::default();
    if manager.color_scheme() != scheme {
        manager.set_color_scheme(scheme);
    }
    let theme = (!prefs.follow_system_scheme).then(|| DiscordTheme::of(prefs));
    set_palette_css(theme.map(discord_palette).as_deref());
    let see_through = prefs
        .transparent_background
        .then(|| transparency_css(prefs.background_opacity, theme));
    set_css(&TRANSPARENCY_CSS, see_through.as_deref(), 3);
    crate::platform::set_glass(prefs.transparent_background);
}

/// The main window's surfaces at `opacity` percent (1-100), the desktop
/// showing through the rest. Each part is painted once, side by side over
/// a clear window, never one over another (the member list inside the chat
/// pane came out nearly solid when both were painted). The title bar, alone
/// over the desktop, is kept more solid than the panes. With one of
/// Discord's themes, its own rail and account bar colors are used.
pub(crate) fn transparency_css(opacity: u8, theme: Option<DiscordTheme>) -> String {
    let opacity = opacity.clamp(1, 100);
    let title_opacity = opacity + (100 - opacity) / 2;
    let see = |color: &str| format!("color-mix(in srgb, {color} {opacity}%, transparent)");
    // Raised surfaces (message box, cards, bars) lie over a pane: a tint on
    // it, not a solid layer, or they hide the see-through (see
    // `raised_alpha`).
    let raised = raised_alpha(opacity);
    let lift = |color: &str| format!("color-mix(in srgb, {color} {raised}%, transparent)");
    let palette = theme.map(Palette::of);
    format!(
        "window.kc-main-window {{ background-color: transparent; }}
window.kc-main-window .kc-title-bar,
window.kc-main-window .kc-title-bar:backdrop {{
    background-color: color-mix(in srgb, {title} {title_opacity}%, transparent);
    box-shadow: none;
}}
/* Unfocused, libadwaita fades header bars' contents to half and repaints
   their bars; over a see-through window that reads as the text itself
   going transparent. */
window.kc-main-window .kc-title-bar:backdrop > windowhandle,
window.kc-main-window toolbarview > .top-bar:backdrop > windowhandle {{ filter: none; }}
window.kc-main-window toolbarview > .top-bar,
window.kc-main-window toolbarview > .top-bar:backdrop {{ background-color: transparent; box-shadow: none; }}
/* Dividers, otherwise a faint line the desktop shows through. */
window.kc-main-window paned > separator {{ background-color: {chat}; }}
window.kc-main-window .kc-rail {{ background-color: {rail}; }}
window.kc-main-window .kc-pane-sidebar {{ background-color: {sidebar}; }}
window.kc-main-window .kc-pane-chat > .top-bar,
window.kc-main-window .kc-pane-chat > .top-bar:backdrop,
window.kc-main-window .kc-chat-body,
window.kc-main-window .kc-pane-friends {{ background-color: {chat}; box-shadow: none; }}
/* The login page, header included (its bar is cleared above): otherwise
   nothing at all is painted behind the form and its text. */
window.kc-main-window toolbarview.kc-login {{ background-color: {chat}; }}
window.kc-main-window .kc-pane-members {{ background-color: {members}; }}
/* Raised surfaces: all a little see-through (a fully opaque one also
   becomes the window's opaque region, and some compositors then draw a
   stray 1px line above it). */
window.kc-main-window .kc-userbar {{ background-color: {user_bar}; }}
window.kc-main-window .kc-composer {{ background-color: {composer}; }}
window.kc-main-window .card {{ background-color: {card}; }}
window.kc-main-window .kc-toolbar,
window.kc-main-window .kc-share-bar {{ background-color: {floating}; }}
window.kc-main-window .kc-notice {{ background-color: {notice}; }}
window.kc-main-window .kc-tile.kc-tile-dark {{ background-color: {dark}; }}
window.kc-main-window .kc-pane-chat,
window.kc-main-window .kc-chat-header,
window.kc-main-window .kc-chat-header:backdrop,
window.kc-main-window .kc-pane-sidebar headerbar,
window.kc-main-window .kc-pane-sidebar headerbar:backdrop,
window.kc-main-window .kc-pane-sidebar toolbarview,
window.kc-main-window .kc-pane-chat toolbarview,
window.kc-main-window .kc-pane-chat .sidebar-pane,
window.kc-main-window .kc-pane-chat .sidebar-pane:backdrop,
window.kc-main-window .kc-pane-chat .content-pane,
window.kc-main-window .kc-pane-chat .content-pane:backdrop,
window.kc-main-window .kc-pane-sidebar list,
window.kc-main-window .kc-pane-chat list,
window.kc-main-window .kc-pane-members list {{ background-color: transparent; box-shadow: none; }}
/* The lines under the headers, which the rule above would take away. */
window.kc-main-window headerbar.kc-chat-header,
window.kc-main-window headerbar.kc-chat-header:backdrop,
window.kc-main-window .kc-pane-sidebar headerbar,
window.kc-main-window .kc-pane-sidebar headerbar:backdrop {{ box-shadow: inset 0 -1px {line}; }}
",
        rail = see(palette.as_ref().map_or(
            "color-mix(in srgb, @window_bg_color 92%, black)",
            |p| p.rail
        )),
        user_bar = lift(palette.as_ref().map_or(
            "color-mix(in srgb, @sidebar_bg_color 88%, black)",
            |p| p.user_bar
        )),
        composer = lift(palette.as_ref().map_or(
            "color-mix(in srgb, @window_bg_color 94%, @window_fg_color)",
            |p| p.input
        )),
        card = lift(palette.as_ref().map_or(
            "color-mix(in srgb, @window_bg_color 95%, @window_fg_color)",
            |p| p.card
        )),
        floating = lift(palette.as_ref().map_or("@popover_bg_color", |p| p.floating)),
        notice = lift("color-mix(in srgb, @window_bg_color 84%, @window_fg_color)"),
        dark = lift("black"),
        sidebar = see(palette.as_ref().map_or("@sidebar_bg_color", |p| p.sidebar)),
        members = see(palette.as_ref().map_or("@sidebar_bg_color", |p| p.members)),
        title = palette.as_ref().map_or("@headerbar_bg_color", |p| p.sidebar),
        chat = see(palette.as_ref().map_or("@window_bg_color", |p| p.chat)),
        line = palette
            .as_ref()
            .map_or("alpha(@window_fg_color, 0.1)", |p| p.border),
    )
}

/// How solid a raised surface (the message box, the voice card, the user
/// bar) is drawn over its pane at window opacity `opacity`. It is laid on a
/// pane already `opacity` solid, so the two together are
/// `1 − (1 − pane)(1 − raised)`: drawn at 90% over an 80% pane (as they
/// were) they came out 98% solid, and looked it. A 35% tint leaves them
/// clearly see-through (87% over an 80% pane) while still a step firmer
/// than the pane, at every opacity up to 80%. Above that it rises to 95%
/// at 100%, where see-through is all but off and the colours should be as
/// without it (never fully solid: a solid surface becomes the window's
/// opaque region, and some compositors draw a stray line above it).
pub(crate) fn raised_alpha(opacity: u8) -> u8 {
    const TINT: u32 = 35;
    const MOST: u32 = 95;
    let opacity = u32::from(opacity.clamp(1, 100));
    let alpha = if opacity <= 80 { TINT } else { TINT + (MOST - TINT) * (opacity - 80) / 20 };
    alpha as u8
}

/// How solid `raised` over `pane` comes out together (both 0–100).
#[cfg(test)]
fn stacked(pane: u8, raised: u8) -> f64 {
    let (pane, raised) = (f64::from(pane) / 100.0, f64::from(raised) / 100.0);
    100.0 * (1.0 - (1.0 - pane) * (1.0 - raised))
}

/// One of Discord's themes, as the settings list them.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum DiscordTheme {
    Dark(DiscordDarkTheme),
    Light,
    ClassicDark,
    ClassicLight,
}

/// The themes in the order the Theming page lists them.
pub(crate) const DISCORD_THEMES: [(DiscordTheme, &str); 6] = [
    (DiscordTheme::Dark(DiscordDarkTheme::Dark), "Dark"),
    (DiscordTheme::Dark(DiscordDarkTheme::Ash), "Ash"),
    (DiscordTheme::Dark(DiscordDarkTheme::Onyx), "Onyx"),
    (DiscordTheme::Light, "Light"),
    (DiscordTheme::ClassicDark, "Classic Dark"),
    (DiscordTheme::ClassicLight, "Classic Light"),
];

impl DiscordTheme {
    /// The theme the settings pick.
    pub(crate) fn of(prefs: &CapturePreferences) -> Self {
        match (prefs.classic_discord_colors, prefs.dark_scheme) {
            (true, true) => Self::ClassicDark,
            (true, false) => Self::ClassicLight,
            (false, true) => Self::Dark(prefs.discord_dark_theme),
            (false, false) => Self::Light,
        }
    }

    /// Puts this theme in the settings. Picking a light one keeps the dark
    /// theme chosen before, for when dark is picked again.
    pub(crate) fn store(self, prefs: &mut CapturePreferences) {
        prefs.classic_discord_colors = matches!(self, Self::ClassicDark | Self::ClassicLight);
        prefs.dark_scheme = matches!(self, Self::Dark(_) | Self::ClassicDark);
        if let Self::Dark(theme) = self {
            prefs.discord_dark_theme = theme;
        }
    }

    pub(crate) fn is_dark(self) -> bool {
        matches!(self, Self::Dark(_) | Self::ClassicDark)
    }
}

/// A theme's colors, by what kubecord paints with them.
struct Palette {
    /// The server rail.
    rail: &'static str,
    /// The channel list (and the title bar across the window's top).
    sidebar: &'static str,
    /// The member list.
    members: &'static str,
    /// The chat, and the bar over it.
    chat: &'static str,
    /// The account's own bar under the channel list.
    user_bar: &'static str,
    /// The message box.
    input: &'static str,
    /// Menus and popovers.
    floating: &'static str,
    /// The lines under the headers and down the member list's edge.
    border: &'static str,
    dialog: &'static str,
    card: &'static str,
    text: &'static str,
    header: &'static str,
    muted: &'static str,
    accent_text: &'static str,
    shade: &'static str,
}

impl Palette {
    /// Discord's values for each theme. Today's are read from the web app's
    /// stylesheet (its `--background-base-lowest` for the rail, the channel
    /// list and the title bar, `-base-lower` for the chat and member list,
    /// checked against the web app on screen, `-base-low` for the
    /// account bar, `--chat-background-default` for the message box,
    /// `--background-surface-higher` for menus, `--modal-background`,
    /// `--background-surface-high` for cards, `--border-subtle` for lines,
    /// and `--text-default`,
    /// `--text-strong`, `--text-muted`); the classic ones are its
    /// `--background-tertiary`, `-secondary`, `-primary`,
    /// `-secondary-alt` and `--channeltextarea-background` from before the
    /// 2025 redesign.
    fn of(theme: DiscordTheme) -> Self {
        const DARK_SHADE: &str = "rgba(0, 0, 0, 0.24)";
        const LIGHT_SHADE: &str = "rgba(0, 0, 0, 0.08)";
        // `--border-subtle` in the dark themes; the classic themes had their
        // header's shadow (`--elevation-low`'s first line) instead.
        const SUBTLE_12: &str = "rgba(151, 151, 159, 0.12)";
        match theme {
            DiscordTheme::Dark(DiscordDarkTheme::Dark) => Self {
                rail: "#121214",
                sidebar: "#121214",
                members: "#1a1a1e",
                chat: "#1a1a1e",
                user_bar: "#202024",
                input: "#222327",
                floating: "#28282d",
                border: SUBTLE_12,
                dialog: "#242429",
                card: "#242429",
                text: "#efeff1",
                header: "#fbfbfb",
                muted: "#96979e",
                accent_text: "#949cf7",
                shade: DARK_SHADE,
            },
            DiscordTheme::Dark(DiscordDarkTheme::Ash) => Self {
                rail: "#2c2d32",
                sidebar: "#2c2d32",
                members: "#323339",
                chat: "#323339",
                user_bar: "#36373e",
                input: "#393a41",
                floating: "#3c3d45",
                border: SUBTLE_12,
                dialog: "#393a41",
                card: "#393a41",
                text: "#f3f3f4",
                header: "#ffffff",
                muted: "#abacb2",
                accent_text: "#949cf7",
                shade: DARK_SHADE,
            },
            DiscordTheme::Dark(DiscordDarkTheme::Onyx) => Self {
                rail: "#000000",
                sidebar: "#000000",
                members: "#000000",
                chat: "#000000",
                user_bar: "#000000",
                input: "#101013",
                floating: "#121214",
                border: "rgba(151, 151, 159, 0.2)",
                dialog: "#0a0a0c",
                card: "#0a0a0c",
                text: "#d4d5d8",
                header: "#dcdcdf",
                muted: "#81828a",
                accent_text: "#949cf7",
                shade: DARK_SHADE,
            },
            DiscordTheme::Light => Self {
                rail: "#f3f3f4",
                sidebar: "#f3f3f4",
                members: "#fbfbfb",
                chat: "#fbfbfb",
                user_bar: "#fbfbfb",
                input: "#ffffff",
                floating: "#ffffff",
                border: "rgba(151, 151, 159, 0.28)",
                dialog: "#ffffff",
                card: "#ffffff",
                text: "#2e2e34",
                header: "#28282d",
                muted: "#6c6d76",
                accent_text: "#4752c4",
                shade: LIGHT_SHADE,
            },
            DiscordTheme::ClassicDark => Self {
                rail: "#1e1f22",
                sidebar: "#2b2d31",
                members: "#2b2d31",
                chat: "#313338",
                user_bar: "#232428",
                input: "#383a40",
                floating: "#111214",
                border: "rgba(4, 4, 5, 0.2)",
                dialog: "#313338",
                card: "#2b2d31",
                text: "#dbdee1",
                header: "#f2f3f5",
                muted: "#949ba4",
                accent_text: "#949cf7",
                shade: DARK_SHADE,
            },
            DiscordTheme::ClassicLight => Self {
                rail: "#e3e5e8",
                sidebar: "#f2f3f5",
                members: "#f2f3f5",
                chat: "#ffffff",
                user_bar: "#ebedef",
                input: "#ebedef",
                floating: "#ffffff",
                border: "rgba(6, 6, 7, 0.1)",
                dialog: "#ffffff",
                card: "#f2f3f5",
                text: "#313338",
                header: "#060607",
                muted: "#5c5e66",
                accent_text: "#4752c4",
                shade: LIGHT_SHADE,
            },
        }
    }
}

/// Discord's colors, as libadwaita's palette variables (so every widget
/// follows) plus the surfaces kubecord draws itself: the server rail, the
/// account bar and the message box.
pub(crate) fn discord_palette(theme: DiscordTheme) -> String {
    let p = Palette::of(theme);
    format!(
        ":root {{
    --window-bg-color: {chat};
    --window-fg-color: {text};
    --view-bg-color: {chat};
    --view-fg-color: {text};
    --headerbar-bg-color: {chat};
    --headerbar-fg-color: {header};
    --headerbar-backdrop-color: {chat};
    --headerbar-shade-color: {shade};
    --headerbar-darker-shade-color: {shade};
    --sidebar-bg-color: {sidebar};
    --sidebar-fg-color: {text};
    --sidebar-backdrop-color: {sidebar};
    --sidebar-shade-color: {shade};
    --secondary-sidebar-bg-color: {members};
    --secondary-sidebar-fg-color: {text};
    --secondary-sidebar-backdrop-color: {members};
    --secondary-sidebar-shade-color: {shade};
    --card-bg-color: {card};
    --card-fg-color: {text};
    --card-shade-color: {shade};
    --dialog-bg-color: {dialog};
    --dialog-fg-color: {text};
    --popover-bg-color: {floating};
    --popover-fg-color: {text};
    --popover-shade-color: {shade};
    --thumbnail-bg-color: {card};
    --thumbnail-fg-color: {text};
    --shade-color: {shade};
    --accent-bg-color: #5865f2;
    --accent-fg-color: #ffffff;
    --accent-color: {accent_text};
    --destructive-bg-color: #da373c;
    --destructive-fg-color: #ffffff;
    --destructive-color: #f23f43;
    --success-bg-color: #248046;
    --success-fg-color: #ffffff;
    --success-color: #23a55a;
    --warning-bg-color: #f0b232;
    --warning-fg-color: rgba(0, 0, 0, 0.8);
    --warning-color: #f0b232;
    --error-bg-color: #da373c;
    --error-fg-color: #ffffff;
    --error-color: #f23f43;
}}
.kc-rail {{ background-color: {rail}; }}
headerbar.kc-title-bar, headerbar.kc-title-bar:backdrop {{ background-color: {sidebar}; }}
.kc-pane-members, .kc-pane-chat .sidebar-pane {{ background-color: {members}; }}
headerbar.kc-chat-header, .kc-pane-sidebar headerbar {{ box-shadow: inset 0 -1px {border}; }}
.kc-pane-members {{ box-shadow: inset 1px 0 {border}; }}
.kc-userbar {{ background-color: {user_bar}; }}
.kc-composer {{ background-color: {input}; }}
.dim-label, .kc-category {{ color: {muted}; opacity: 1; }}
",
        chat = p.chat,
        sidebar = p.sidebar,
        members = p.members,
        rail = p.rail,
        user_bar = p.user_bar,
        input = p.input,
        floating = p.floating,
        border = p.border,
        dialog = p.dialog,
        card = p.card,
        text = p.text,
        header = p.header,
        muted = p.muted,
        accent_text = p.accent_text,
        shade = p.shade,
    )
}

/// Installs (or, with `None`, removes) the palette stylesheet. It ranks just
/// above kubecord's own stylesheet so its rail and message-box colors win.
fn set_palette_css(css: Option<&str>) {
    set_css(&PALETTE_CSS, css, 1);
}

/// Pictures of people and servers with corners, and all that follows their
/// outline.
const SQUARE_ICONS: &str = "
avatar, .kc-rail-face, .kc-rail-card-face, .kc-redacted-avatar, .kc-ringing, .kc-rung-pulse,
.kc-profile-avatar, .kc-viewers-more, .kc-user-ring {
    border-radius: 24%;
}
/* A square cannot go round: it breathes. */
.kc-user-slot.kc-connecting .kc-user-ring {
    border-color: @accent_bg_color;
    animation: kc-square-wait 900ms ease-in-out infinite alternate;
}
@keyframes kc-square-wait {
    from { border-color: alpha(@accent_bg_color, 0.2); }
    to { border-color: @accent_bg_color; }
}
";

/// Settings → Theming → Square Icons.
pub(crate) fn square_icons() -> bool {
    SQUARE_CSS.with_borrow(Option::is_some)
}

/// Settings → Theming → Square Icons.
pub(crate) fn apply_square_icons(on: bool) {
    set_css(&SQUARE_CSS, on.then_some(SQUARE_ICONS), 2);
}

/// Installs `css` in `slot` (replacing what was there; `None` removes it),
/// `rank` above kubecord's own stylesheet.
fn set_css(
    slot: &'static std::thread::LocalKey<RefCell<Option<gtk::CssProvider>>>,
    css: Option<&str>,
    rank: u32,
) {
    let Some(display) = gtk::gdk::Display::default() else {
        return;
    };
    slot.with_borrow_mut(|slot| {
        if let Some(old) = slot.take() {
            gtk::style_context_remove_provider_for_display(&display, &old);
        }
        if let Some(css) = css {
            let provider = gtk::CssProvider::new();
            provider.load_from_string(css);
            gtk::style_context_add_provider_for_display(
                &display,
                &provider,
                gtk::STYLE_PROVIDER_PRIORITY_APPLICATION + rank,
            );
            *slot = Some(provider);
        }
    });
}

/// One `@font-face` of gg sans: its weight, whether italic, and its file.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Face {
    pub weight: u32,
    pub italic: bool,
    pub url: String,
}

impl Face {
    fn file_name(&self) -> String {
        format!(
            "gg-sans-{}{}.ttf",
            self.weight,
            if self.italic { "-italic" } else { "" }
        )
    }
}

/// The page's stylesheets, last first (the main one, with the fonts, is
/// linked near the end).
pub(crate) fn stylesheet_urls(html: &str) -> Vec<String> {
    let mut seen = std::collections::HashSet::new();
    let mut urls: Vec<String> = STYLESHEET
        .find_iter(html)
        .map(|found| format!("https://discord.com{}", found.as_str()))
        .filter(|url| seen.insert(url.clone()))
        .collect();
    urls.reverse();
    urls
}

/// gg sans's faces in a stylesheet (other families are ignored).
pub(crate) fn font_faces(css: &str) -> Vec<Face> {
    faces_of(css, FAMILY)
}

/// The faces of `family` in a stylesheet.
pub(crate) fn faces_of(css: &str, family: &str) -> Vec<Face> {
    let property = |block: &str, name: &str| -> Option<String> {
        block.split(';').find_map(|declaration| {
            let (key, value) = declaration.split_once(':')?;
            (key.trim() == name).then(|| value.trim().trim_matches(['"', '\'']).to_owned())
        })
    };
    FONT_FACE
        .captures_iter(css)
        .filter_map(|capture| {
            let block = &capture[1];
            if property(block, "font-family")? != family {
                return None;
            }
            let weight = property(block, "font-weight")?.parse().ok()?;
            let italic = property(block, "font-style").as_deref() == Some("italic");
            let src = property(block, "src")?;
            let path = src
                .split("url(")
                .nth(1)?
                .split(')')
                .next()?
                .trim_matches(['"', '\'']);
            path.ends_with(".woff2").then(|| Face {
                weight,
                italic,
                url: if path.starts_with("http") {
                    path.to_owned()
                } else {
                    format!("https://discord.com{path}")
                },
            })
        })
        .collect()
}

pub(crate) fn font_dir() -> Option<PathBuf> {
    kc_core::paths::cache_dir().ok().map(|dir| dir.join("fonts"))
}

/// gg sans files already in the cache.
fn cached_files(dir: &Path) -> Vec<PathBuf> {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut files: Vec<PathBuf> = entries
        .flatten()
        .map(|entry| entry.path())
        .filter(|path| {
            path.file_name()
                .and_then(|name| name.to_str())
                .is_some_and(|name| name.starts_with("gg-sans-") && name.ends_with(".ttf"))
        })
        .collect();
    files.sort();
    files
}

/// Downloads gg sans into `dir`, returning the files.
async fn download(dir: PathBuf) -> Result<Vec<PathBuf>, String> {
    let faces = find_faces(|css| Some(font_faces(css)).filter(|faces| !faces.is_empty())).await?;
    let mut files = Vec::new();
    for face in faces {
        let path = dir.join(face.file_name());
        fetch_face(&face.url, &path).await?;
        files.push(path);
    }
    Ok(files)
}

/// What `find` makes of the first of the web app's stylesheets it knows.
pub(crate) async fn find_faces<T>(find: impl Fn(&str) -> Option<T>) -> Result<T, String> {
    let html = kc_http::cdn::fetch(WEB_APP)
        .await
        .map_err(|error| format!("could not load Discord's web app: {error}"))?;
    let html = String::from_utf8_lossy(&html);
    for url in stylesheet_urls(&html).into_iter().take(MAX_STYLESHEETS) {
        let Ok(css) = kc_http::cdn::fetch(&url).await else {
            continue;
        };
        if let Some(found) = find(&String::from_utf8_lossy(&css)) {
            return Ok(found);
        }
    }
    Err("Discord's web app no longer lists the font where expected".to_owned())
}

/// Downloads the font at `url` to `path`, in the form Pango takes.
pub(crate) async fn fetch_face(url: &str, path: &Path) -> Result<(), String> {
    let bytes = kc_http::cdn::fetch(url)
        .await
        .map_err(|error| format!("could not download the font: {error}"))?;
    // Pango will not use a font inside a WOFF wrapper: unwrap it.
    let bytes = woff2_patched::convert_woff2_to_ttf(&mut bytes.as_slice())
        .map_err(|error| format!("could not unpack the font: {error}"))?;
    // Write under a temporary name so a half-written file is never used.
    let partial = path.with_extension("part");
    let folder = path.parent().unwrap_or(path);
    let written = async {
        tokio::fs::create_dir_all(folder).await?;
        tokio::fs::write(&partial, &bytes).await?;
        tokio::fs::rename(&partial, path).await
    };
    written.await.map_err(|error| format!("could not save the font: {error}"))
}

thread_local! {
    /// The font files added, each with the family it is of.
    static ADDED: RefCell<Vec<(PathBuf, String)>> = const { RefCell::new(Vec::new()) };
    /// Told when fonts were lost and are back.
    static ON_BACK: RefCell<Option<Rc<dyn Fn()>>> = const { RefCell::new(None) };
    static LOOKING: Cell<bool> = const { Cell::new(false) };
}

/// Makes the fonts in `file`, which are of `family`, known to `map` for good.
///
/// Pango starts from nothing whenever it reads its list again (a font folder
/// of the system changed, a build of Kubecord was installed, the size of
/// text changed), and takes what fontconfig's setup has. So they go in there
/// too, and [`bring_fonts_back`] looks whether they are still there each time
/// the list changes.
pub(crate) fn add_font(map: &pango::FontMap, file: &Path, family: &str) -> Result<(), String> {
    let setup = kept_setup(map);
    crate::platform::add_font_file(map, file)?;
    setup.add(file);
    ADDED.with_borrow_mut(|added| {
        if !added.iter().any(|(known, _)| known == file) {
            added.push((file.to_owned(), family.to_owned()));
        }
    });
    Ok(())
}

/// Calls `done` whenever added fonts were gone from `map` and are back.
pub(crate) fn watch_fonts(map: &pango::FontMap, done: impl Fn() + 'static) {
    ON_BACK.set(Some(Rc::new(done)));
    let Some(list) = map.dynamic_cast_ref::<gtk::gio::ListModel>() else { return };
    list.connect_items_changed(|list, _, _, _| {
        // It is in the middle of changing, and changes once per font added.
        if LOOKING.replace(true) {
            return;
        }
        let weak = list.downgrade();
        glib::idle_add_local_once(move || {
            LOOKING.set(false);
            if let Some(map) = weak.upgrade().and_downcast::<pango::FontMap>() {
                bring_fonts_back(&map);
            }
        });
    });
}

/// Adds the fonts again that `map` no longer has. Says how many.
pub(crate) fn bring_fonts_back(map: &pango::FontMap) -> usize {
    use pango::prelude::*;
    let there: std::collections::HashSet<String> = map.list_families().iter().map(|family| family.name().to_lowercase()).collect();
    let gone: Vec<PathBuf> = ADDED.with_borrow(|added| {
        added.iter().filter(|(_, family)| !there.contains(&family.to_lowercase())).map(|(file, _)| file.clone()).collect()
    });
    let mut back = 0;
    for file in &gone {
        match crate::platform::add_font_file(map, file) {
            Ok(()) => back += 1,
            Err(error) => tracing::warn!(%error, file = %file.display(), "a font that was lost did not come back"),
        }
    }
    if back > 0 {
        tracing::info!(fonts = back, "fonts were lost, and are back");
        map.changed();
        if let Some(done) = ON_BACK.with_borrow(Clone::clone) {
            done();
        }
    }
    back
}

/// Fontconfig's setup as `map` uses it; null where there is none.
struct Setup(#[cfg_attr(not(target_os = "linux"), allow(dead_code))] *mut std::ffi::c_void);

impl Setup {
    #[cfg(target_os = "linux")]
    fn add(&self, file: &Path) {
        use std::os::unix::ffi::OsStrExt;
        type Add = unsafe extern "C" fn(*mut std::ffi::c_void, *const libc::c_char) -> i32;
        let Ok(name) = std::ffi::CString::new(file.as_os_str().as_bytes()) else { return };
        // SAFETY: the function as fontconfig's header has it, and a setup
        // the font map holds on to.
        unsafe {
            let add = libc::dlsym(libc::RTLD_DEFAULT, c"FcConfigAppFontAddFile".as_ptr());
            if self.0.is_null() || add.is_null() {
                return;
            }
            let add: Add = std::mem::transmute(add);
            add(self.0, name.as_ptr());
        }
    }

    #[cfg(not(target_os = "linux"))]
    fn add(&self, _: &Path) {}
}

/// Has `map` keep to the setup it has now, and gives that. Fontconfig makes a
/// new one when the system's fonts change, without what was added.
fn kept_setup(map: &pango::FontMap) -> Setup {
    #[cfg(target_os = "linux")]
    {
        use glib::translate::ToGlibPtr;
        type Current = unsafe extern "C" fn() -> *mut std::ffi::c_void;
        type Use = unsafe extern "C" fn(*mut pango::ffi::PangoFontMap, *mut std::ffi::c_void);
        thread_local! {
            static KEPT: Cell<Option<*mut std::ffi::c_void>> = const { Cell::new(None) };
        }
        if let Some(kept) = KEPT.get() {
            return Setup(kept);
        }
        KEPT.set(Some(std::ptr::null_mut()));
        if !map.type_().name().contains("Fc") {
            return Setup(std::ptr::null_mut());
        }
        // Both are in libraries GTK itself is linked with.
        // SAFETY: the two functions as their headers have them; the map is
        // one of fontconfig's, and takes a hold of its own on the setup.
        unsafe {
            let current = libc::dlsym(libc::RTLD_DEFAULT, c"FcConfigGetCurrent".as_ptr());
            let take = libc::dlsym(libc::RTLD_DEFAULT, c"pango_fc_font_map_set_config".as_ptr());
            if current.is_null() || take.is_null() {
                tracing::warn!("the fonts added may be lost when the system's change");
                return Setup(std::ptr::null_mut());
            }
            let current: Current = std::mem::transmute(current);
            let take: Use = std::mem::transmute(take);
            let setup = current();
            take(map.to_glib_none().0, setup);
            KEPT.set(Some(setup));
            Setup(setup)
        }
    }
    #[cfg(not(target_os = "linux"))]
    {
        let _ = map;
        Setup(std::ptr::null_mut())
    }
}

impl AppState {
    /// Uses gg sans everywhere (downloading it first if needed), or goes back
    /// to the system font.
    pub(crate) fn apply_discord_font(self: &Rc<Self>, on: bool) {
        if !on {
            set_font_css(None);
            return;
        }
        if REGISTERED.get() {
            set_font_css(Some(FAMILY));
            return;
        }
        let Some(dir) = font_dir() else {
            self.set_status("Could not use Discord's font: no cache folder");
            return;
        };
        let cached = cached_files(&dir);
        if !cached.is_empty() {
            self.register_font(&cached, false);
            return;
        }
        if FETCHING.replace(true) {
            return;
        }
        self.set_status("Downloading Discord's font…");
        crate::video_setup::spawn_local(self, download(dir), |app, result| {
            FETCHING.set(false);
            match result {
                // Still wanted? (It may have been switched off meanwhile.)
                Ok(files) if app.capture.borrow().discord_font => app.register_font(&files, true),
                Ok(_) => {}
                Err(error) => {
                    tracing::warn!(%error, "could not get Discord's font");
                    app.set_status(&format!("Could not get Discord's font: {error}"));
                }
            }
        });
    }

    /// Registers the font files with the font map the window draws with and,
    /// once Pango lists the family, switches the interface to it. `announce`
    /// says so in the status line (after a download, not at every start).
    fn register_font(&self, files: &[PathBuf], announce: bool) {
        use pango::prelude::*;
        let Some(font_map) = self.window.pango_context().font_map() else {
            return;
        };
        for file in files {
            if let Err(error) = add_font(&font_map, file, FAMILY) {
                tracing::debug!(%error, file = %file.display(), "could not add a font file");
            }
        }
        let listed = font_map
            .list_families()
            .iter()
            .any(|family| family.name().eq_ignore_ascii_case(FAMILY));
        if listed {
            REGISTERED.set(true);
            set_font_css(Some(FAMILY));
            if announce {
                self.set_status("Using Discord's font");
            }
        } else {
            tracing::warn!("Discord's font did not load");
            self.set_status(if cfg!(target_os = "macos") {
                "Discord's font shows once Kubecord is started again"
            } else {
                "Could not load Discord's font"
            });
        }
    }
}

/// Puts `family` on every widget (code keeps its monospace: more specific
/// rules win), or removes it.
fn set_font_css(family: Option<&str>) {
    let Some(display) = gtk::gdk::Display::default() else {
        return;
    };
    FONT_CSS.with_borrow_mut(|slot| {
        if let Some(old) = slot.take() {
            gtk::style_context_remove_provider_for_display(&display, &old);
        }
        if let Some(family) = family {
            let provider = gtk::CssProvider::new();
            provider.load_from_string(&format!("* {{ font-family: \"{family}\", sans-serif; }}"));
            gtk::style_context_add_provider_for_display(
                &display,
                &provider,
                gtk::STYLE_PROVIDER_PRIORITY_APPLICATION,
            );
            *slot = Some(provider);
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn discord_palette_parses_in_both_themes() {
        // GTK needs a display; a sandboxed build (Nix) has none, so there only
        // the palette's shape is checked.
        let display = std::env::var_os("WAYLAND_DISPLAY").is_some()
            || std::env::var_os("DISPLAY").is_some();
        for (theme, name) in DISCORD_THEMES {
            let css = discord_palette(theme);
            assert!(css.contains("--window-bg-color:") && css.contains(".kc-rail"));
            assert_eq!(css.matches('{').count(), css.matches('}').count());
            if !display {
                continue;
            }
            // Parse it with GTK, on gtk-rs's shared test thread (other tests
            // use it too; initialising GTK on this thread would take GTK's
            // main context from them).
            let errors = gtk::test_synced(move || {
                let provider = gtk::CssProvider::new();
                let errors = Rc::new(Cell::new(0));
                let count = errors.clone();
                provider.connect_parsing_error(move |_, _, error| {
                    eprintln!("palette CSS error: {error}");
                    count.set(count.get() + 1);
                });
                provider.load_from_string(&css);
                errors.get()
            });
            assert_eq!(errors, 0, "palette CSS should parse ({name})");
        }
    }

    #[test]
    fn every_listed_theme_is_kept_by_the_settings() {
        let mut prefs = CapturePreferences::default();
        assert_eq!(
            DiscordTheme::of(&prefs),
            DiscordTheme::Dark(DiscordDarkTheme::Dark),
            "Discord's default dark theme by default"
        );
        for (theme, name) in DISCORD_THEMES {
            theme.store(&mut prefs);
            assert_eq!(DiscordTheme::of(&prefs), theme, "{name}");
        }
        // Light and back to dark finds the dark theme picked before.
        DiscordTheme::Dark(DiscordDarkTheme::Onyx).store(&mut prefs);
        DiscordTheme::Light.store(&mut prefs);
        prefs.dark_scheme = true;
        assert_eq!(
            DiscordTheme::of(&prefs),
            DiscordTheme::Dark(DiscordDarkTheme::Onyx)
        );
    }

    #[test]
    fn classic_colors_are_the_old_ones_and_todays_differ() {
        let classic = discord_palette(DiscordTheme::ClassicDark);
        assert!(classic.contains("--window-bg-color: #313338;"));
        assert!(classic.contains(".kc-rail { background-color: #1e1f22; }"));
        // As the web app draws Dark: the channel list as dark as the rail,
        // the chat a step lighter.
        let dark = discord_palette(DiscordTheme::Dark(DiscordDarkTheme::Dark));
        assert!(dark.contains("--window-bg-color: #1a1a1e;"));
        assert!(dark.contains("--sidebar-bg-color: #121214;"));
        assert!(dark.contains("box-shadow: inset 1px 0 rgba(151, 151, 159, 0.12);"));
        assert!(dark.contains(".kc-rail { background-color: #121214; }"));
        let see = transparency_css(80, Some(DiscordTheme::Dark(DiscordDarkTheme::Dark)));
        // Raised surfaces: a tint over their pane (35% at 80).
        assert!(see.contains(".kc-userbar") && see.contains(" 35%, transparent)"));
        assert!(transparency_css(80, None).contains(".kc-userbar"));
        // The message box and cards (the voice card is one) are tinted the
        // same in both themes.
        assert!(see.contains(".kc-composer { background-color: color-mix(in srgb, #222327 35%, transparent); }"));
        let system = transparency_css(80, None);
        assert!(system.contains(".kc-composer { background-color: color-mix(in srgb, color-mix(in srgb, @window_bg_color 94%, @window_fg_color) 35%, transparent); }"));
        assert!(system.contains(".card { background-color: color-mix(in srgb,") && system.contains(" 35%, transparent); }"));
        assert!(see.contains(".card { background-color:"));
        assert!(!see.contains(" 99%, transparent)") && !system.contains(" 99%, transparent)"));
        // Nearly solid panes still leave raised surfaces a touch see-through.
        assert!(transparency_css(100, None).contains(" 95%, transparent)"));
        assert!(see.contains("toolbarview.kc-login { background-color: color-mix(in srgb, #1a1a1e 80%, transparent); }"));
        assert!(transparency_css(80, None).contains("toolbarview.kc-login { background-color: color-mix(in srgb, @window_bg_color 80%, transparent); }"));
    }

    #[test]
    fn stylesheets_are_read_last_first() {
        let html = r#"<link href="/assets/a.1.css" rel="stylesheet"><link href="/assets/b.2.css">
            <link href="/assets/a.1.css"><script src="/assets/web.js"></script>"#;
        assert_eq!(
            stylesheet_urls(html),
            vec![
                "https://discord.com/assets/b.2.css",
                "https://discord.com/assets/a.1.css"
            ]
        );
    }

    #[test]
    fn gg_sans_faces_are_found_and_other_families_skipped() {
        let css = concat!(
            r#"@font-face{font-display:swap;font-family:gg sans;font-style:normal;font-weight:400;src:url("/assets/66d7.woff2") format("woff2")}"#,
            r#"@font-face{font-family:gg sans;font-style:italic;font-weight:700;src:url(/assets/ce3b.woff2) format("woff2")}"#,
            r#"@font-face{font-family:gg mono;font-weight:400;src:url("/assets/mono.woff2")}"#,
            r#".x{color:red}"#,
        );
        assert_eq!(
            font_faces(css),
            vec![
                Face {
                    weight: 400,
                    italic: false,
                    url: "https://discord.com/assets/66d7.woff2".to_owned()
                },
                Face {
                    weight: 700,
                    italic: true,
                    url: "https://discord.com/assets/ce3b.woff2".to_owned()
                },
            ]
        );
        assert_eq!(font_faces(css)[1].file_name(), "gg-sans-700-italic.ttf");
    }
}

#[cfg(test)]
mod raised_tests {
    use super::*;

    /// The bug: the message box and the voice card looked solid in
    /// see-through mode (90% over an 80% pane: 98% together).
    #[test]
    fn raised_surfaces_stay_visibly_see_through() {
        for opacity in [30u8, 50, 65, 80] {
            let together = stacked(opacity, raised_alpha(opacity));
            // Firmer than the pane, but well short of solid: no more than
            // 40% of the way from the pane to solid.
            assert!(together > f64::from(opacity), "{opacity}: not raised at all");
            assert!(
                together <= f64::from(opacity) + 0.4 * f64::from(100 - opacity),
                "{opacity}%: raised surfaces come out {together:.0}% solid"
            );
        }
        assert!(stacked(80, raised_alpha(80)) < 90.0);
    }

    #[test]
    fn raised_surfaces_rise_smoothly_to_nearly_solid() {
        let alphas: Vec<u8> = (1..=100).map(raised_alpha).collect();
        assert!(alphas.windows(2).all(|pair| pair[1] >= pair[0]), "{alphas:?}");
        assert_eq!(raised_alpha(100), 95);
        assert!(alphas.iter().all(|alpha| *alpha < 100), "a solid surface");
    }

    #[test]
    fn every_raised_surface_uses_it() {
        let css = transparency_css(80, None);
        for selector in [".kc-composer", ".card", ".kc-userbar", ".kc-toolbar"] {
            let at = css
                .find(&format!("{selector} "))
                .or_else(|| css.find(&format!("{selector},")))
                .unwrap_or_else(|| panic!("{selector} missing"));
            let rule = &css[at..at + css[at..].find('}').unwrap()];
            assert!(rule.contains(" 35%, transparent)"), "{selector}: {rule}");
        }
    }
}
