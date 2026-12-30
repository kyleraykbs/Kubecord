//! What people have beside their names: a font of their own (Nitro), the tag
//! of a server, and the icon of a role. Each has its switch in Settings →
//! Nitro.
//!
//! The fonts are Discord's and are not shipped with kubecord: they come once
//! from its public web app, as gg sans does (`theme.rs`), the first time
//! someone with one of them is seen.

use std::cell::{Cell, RefCell};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::time::{Duration, Instant};

use gtk::prelude::*;
use gtk::{glib, pango};
use kc_core::Snowflake;
use kc_http::cdn;
use libadwaita as adw;
use kc_state::{NameColors, NameStyle, Role, ServerTag};
use serde_json::Value;

use crate::nitro_colors::{number, readable, rgb};
use crate::shell::AppState;
use crate::widgets::{hex_color, label};

/// One of the fonts a name can have.
struct Font {
    /// Discord's number for it.
    id: u32,
    /// Its name in Discord's stylesheet, and inside the file.
    listed: &'static str,
    family: &'static str,
    /// The only weight it has: asking for another has it smeared.
    weight: u32,
    /// Discord's space between letters, in thousandths of the size.
    spacing: u32,
}

const fn font(id: u32, listed: &'static str, weight: u32, spacing: u32) -> Font {
    Font { id, listed, family: listed, weight, spacing }
}

/// 11 is the usual font. 1, 2, 5 and 9 are no longer in use: Discord too
/// draws those names in the usual one.
const FONTS: [Font; 12] = [
    font(3, "Sakura", 400, 40),
    font(4, "Jellybean", 400, 0),
    font(6, "Modern", 500, 10),
    font(7, "Medieval", 400, 20),
    font(8, "8Bit", 500, 20),
    font(10, "Vampyre", 400, 10),
    font(12, "Tempo", 600, 30),
    font(13, "Monkey Bars", 700, 0),
    font(14, "Mainframe", 700, 30),
    font(15, "Headbang", 400, 0),
    font(16, "Journal", 700, 0),
    Font { id: 17, listed: "Pricedown", family: "Pricedown For Discord", weight: 700, spacing: 0 },
];

/// How someone's name is drawn in a list or the chat.
#[derive(Clone, Debug, Default, PartialEq, Eq, Hash)]
pub(crate) struct NameLook {
    pub font: Option<u32>,
    /// When it has more than one.
    pub colors: Option<NameColors>,
}

impl NameLook {
    pub(crate) fn of(state: &kc_state::State, guild: Option<Snowflake>, user: &kc_state::User) -> Self {
        Self { font: state.name_font(guild, user), colors: state.name_colors(guild, user) }
    }

    pub(crate) fn plain(&self) -> bool {
        *self == Self::default()
    }
}

/// Until a failed download is tried again.
const AGAIN: Duration = Duration::from_secs(600);

thread_local! {
    /// The fonts that can be drawn with, a bit for each.
    static LOADED: Cell<u32> = const { Cell::new(0) };
    /// When they were last asked for.
    static ASKED: Cell<Option<Instant>> = const { Cell::new(None) };
    /// Counts what changes how names are drawn, for lists that keep rows.
    static GENERATION: Cell<u32> = const { Cell::new(0) };
}

pub(crate) fn generation() -> u32 {
    GENERATION.get()
}

fn file_of(dir: &Path, font: &Font) -> PathBuf {
    dir.join(format!("name-{}.ttf", font.id))
}

/// What takes a font's space between letters off the first and the last one.
/// Pango counts what lies outside of them when it looks whether a line fits,
/// but not in how wide it says the line is: a name given just that was cut
/// off, or went on in a second line.
const AT_END: &str = " letter_spacing=\"0\"";

/// The letters of `name`, each in the colour that `colors` have there;
/// `spaced` with a font that has space between them.
fn in_colors(name: &str, colors: &NameColors, dark: bool, spaced: bool) -> String {
    let stops: Vec<[f32; 3]> = colors.stops.iter().map(|color| rgb(readable(*color, dark, 2.5))).collect();
    let (count, last) = (name.chars().count(), stops.len().saturating_sub(1));
    let mut text = String::new();
    for (n, letter) in name.chars().enumerate() {
        let along = match colors.every {
            Some(every) => (n as u32 % every) as f32 / every as f32,
            None => (n as f32 + 0.5) / count as f32,
        };
        let at = along * last as f32;
        let from = (at as usize).min(last);
        let to = (from + 1).min(last);
        let color = std::array::from_fn(|part| stops[from][part] + (stops[to][part] - stops[from][part]) * at.fract());
        let end = if spaced && (n == 0 || n + 1 == count) { AT_END } else { "" };
        text.push_str(&format!("<span foreground=\"{}\"{end}>{}</span>", hex_color(number(color)), glib::markup_escape_text(&letter.to_string())));
    }
    text
}

/// Whether a letter is never part of the one before it, as an accent, a skin
/// colour or the parts of an emoji may be. When in doubt it is.
fn stands_alone(letter: char) -> bool {
    letter.is_ascii() || letter.is_alphanumeric() && !matches!(letter, '\u{0900}'..='\u{109f}' | '\u{1100}'..='\u{11ff}' | '\u{1700}'..='\u{1cff}')
        || matches!(letter, '\u{00a0}'..='\u{00bf}' | '\u{2010}'..='\u{2027}' | '\u{2190}'..='\u{2bff}' | '\u{3000}'..='\u{3029}')
}

/// `name` in `font` (when that is there), `color` and `weight` ("" is as its
/// surroundings are).
fn markup(name: &str, font: Option<&Font>, color: Option<u32>, weight: &str) -> String {
    let spaced = font.is_some_and(|font| font.spacing != 0);
    let mut letters: Vec<char> = name.chars().collect();
    let last = if spaced && letters.last().is_some_and(|last| stands_alone(*last)) { letters.pop() } else { None };
    // The first only when what follows does not belong to it.
    let first = if spaced && !letters.is_empty() && letters.get(1).or(last.as_ref()).is_none_or(|next| stands_alone(*next)) {
        Some(letters.remove(0))
    } else {
        None
    };
    let end = |letter: Option<char>| letter.map(|letter| format!("<span{AT_END}>{}</span>", glib::markup_escape_text(&letter.to_string()))).unwrap_or_default();
    let between: String = letters.into_iter().collect();
    marked(&format!("{}{}{}", end(first), glib::markup_escape_text(&between), end(last)), font, color, weight)
}

fn marked(name: &str, font: Option<&Font>, color: Option<u32>, weight: &str) -> String {
    let mut looks = String::new();
    if let Some(color) = color {
        looks.push_str(&format!(" foreground=\"{}\"", hex_color(color)));
    }
    match font {
        Some(font) => {
            looks.push_str(&format!(" face=\"{}\" weight=\"{}\"", font.family, font.weight));
            if font.spacing != 0 {
                // In 1024ths of a point; a name is about 11.5 points high.
                looks.push_str(&format!(" letter_spacing=\"{}\"", font.spacing * 11_776 / 1000));
            }
        }
        None if !weight.is_empty() => looks.push_str(&format!(" weight=\"{weight}\"")),
        None => {}
    }
    if looks.is_empty() { name.to_owned() } else { format!("<span{looks}>{name}</span>") }
}

/// Downloads the fonts not in `dir` yet. One that fails is left for later.
async fn download(dir: PathBuf) -> Result<(), String> {
    let missing: Vec<&Font> = FONTS.iter().filter(|font| !file_of(&dir, font).exists()).collect();
    let found = crate::theme::find_faces(|css| {
        let faces: Vec<(&Font, String)> = missing
            .iter()
            .filter_map(|font| Some((*font, crate::theme::faces_of(css, font.listed).into_iter().next()?.url)))
            .collect();
        (!faces.is_empty()).then_some(faces)
    })
    .await?;
    for (font, url) in found {
        if let Err(error) = crate::theme::fetch_face(&url, &file_of(&dir, font)).await {
            tracing::warn!(%error, font = font.listed, "a name font did not come");
        }
    }
    Ok(())
}

impl AppState {
    /// The markup for someone's name.
    pub(crate) fn name_markup(self: &Rc<Self>, name: &str, look: &NameLook, color: Option<u32>, weight: &str) -> String {
        let font = self.name_font(look.font);
        match look.colors.as_ref().filter(|colors| !colors.stops.is_empty() && self.capture.borrow().name_effects) {
            Some(colors) => marked(&in_colors(name, colors, adw::StyleManager::default().is_dark(), font.is_some_and(|font| font.spacing != 0)), font, None, weight),
            None => markup(name, font, color, weight),
        }
    }

    /// A name with its effect, as the profile has it. None: it has none, or
    /// they are off.
    pub(crate) fn fancy_name(self: &Rc<Self>, name: &str, style: &NameStyle, dark: bool) -> Option<crate::fancy_name::FancyName> {
        if style.colors.is_empty() || !self.capture.borrow().name_effects {
            return None;
        }
        let around = marked("\u{1}", self.name_font(Some(style.font_id)), None, "");
        let (before, after) = around.split_once('\u{1}')?;
        Some(crate::fancy_name::FancyName::new(name, style, (before.to_owned(), after.to_owned()), dark))
    }

    /// The font with this number, when it is there and wanted.
    fn name_font(self: &Rc<Self>, font: Option<u32>) -> Option<&'static Font> {
        let font = font
            .filter(|_| self.capture.borrow().name_fonts)
            .and_then(|id| FONTS.iter().find(|font| font.id == id));
        let there = font.filter(|font| LOADED.get() & (1 << font.id) != 0);
        if font.is_some() && there.is_none() {
            self.fetch_name_fonts();
        }
        there
    }

    /// Makes the fonts already downloaded known to Pango. Says whether there
    /// were new ones.
    pub(crate) fn use_name_fonts(&self) -> bool {
        if !self.capture.borrow().name_fonts {
            return false;
        }
        let (Some(dir), Some(map)) = (crate::theme::font_dir(), self.window.pango_context().font_map()) else {
            return false;
        };
        let (before, began) = (LOADED.get(), Instant::now());
        for font in FONTS.iter().filter(|font| before & (1 << font.id) == 0) {
            let file = file_of(&dir, font);
            if !file.exists() {
                continue;
            }
            match crate::theme::add_font(&map, &file, font.family) {
                Ok(()) => LOADED.set(LOADED.get() | 1 << font.id),
                Err(error) => tracing::warn!(%error, font = font.listed, "could not add a name font"),
            }
        }
        let new = LOADED.get() != before;
        if new {
            tracing::info!(ms = began.elapsed().as_secs_f64() * 1000.0, fonts = LOADED.get().count_ones(), "the fonts of names are here");
        }
        new
    }

    fn fetch_name_fonts(self: &Rc<Self>) {
        if ASKED.get().is_some_and(|asked| asked.elapsed() < AGAIN) || std::env::var_os("KUBECORD_DEMO").is_some_and(|_| std::env::var_os("KUBECORD_NAME_FONTS").is_none()) {
            return;
        }
        let Some(dir) = crate::theme::font_dir() else {
            return;
        };
        ASKED.set(Some(Instant::now()));
        crate::video_setup::spawn_local(self, download(dir), |app, result| {
            if let Err(error) = result {
                tracing::warn!(%error, "could not get the fonts of names");
            }
            if app.use_name_fonts() {
                app.names_changed();
            }
        });
    }

    /// Draws the names in view again, after a setting or with new fonts.
    pub(crate) fn names_changed(self: &Rc<Self>) {
        GENERATION.set(GENERATION.get().wrapping_add(1));
        self.use_name_fonts();
        self.redraw_for_emoji();
        self.render_channels();
    }

    /// A server's tag as it stands after a name. `opens` it shows the server
    /// when clicked; in a row that is a button itself it does not.
    pub(crate) fn server_tag(self: &Rc<Self>, tag: &ServerTag, opens: bool) -> Option<gtk::Widget> {
        if !self.capture.borrow().server_tags {
            return None;
        }
        let inside = gtk::Box::new(gtk::Orientation::Horizontal, 3);
        if let Some(badge) = &tag.badge {
            let picture = gtk::Image::new();
            picture.set_pixel_size(12);
            self.images.set_image(&picture, &cdn::tag_badge(tag.guild, badge));
            inside.append(&picture);
        }
        inside.append(&gtk::Label::new(Some(&tag.tag)));
        let widget: gtk::Widget = if opens {
            let button = gtk::Button::new();
            button.add_css_class("flat");
            button.set_child(Some(&inside));
            button.set_focus_on_click(false);
            let (app, guild) = (Rc::downgrade(self), tag.guild);
            button.connect_clicked(move |button| {
                if let Some(app) = app.upgrade() {
                    app.show_server_card(guild, button);
                }
            });
            button.upcast()
        } else {
            inside.upcast()
        };
        widget.add_css_class("kc-server-tag");
        widget.set_valign(gtk::Align::Center);
        Some(widget)
    }

    /// The icon of `role` as it stands after a name.
    pub(crate) fn role_icon(&self, role: &Role) -> Option<gtk::Widget> {
        const SIZE: i32 = 20;
        if !self.capture.borrow().role_icons {
            return None;
        }
        let widget: gtk::Widget = match (role.icon.as_deref().filter(|hash| !hash.is_empty()), role.unicode_emoji.as_deref()) {
            (Some(hash), _) => {
                let picture = gtk::Image::new();
                picture.set_pixel_size(SIZE);
                self.images.set_image(&picture, &cdn::role_icon(role.id, hash));
                picture.upcast()
            }
            (None, Some(emoji)) => match crate::discord_emoji::image(emoji, SIZE) {
                Some(image) => image.upcast(),
                None => gtk::Label::new(Some(emoji)).upcast(),
            },
            (None, None) => return None,
        };
        widget.add_css_class("kc-role-icon");
        widget.set_valign(gtk::Align::Center);
        widget.set_tooltip_text(Some(&role.name));
        Some(widget)
    }

    /// The server behind a tag, in a card at `at`.
    fn show_server_card(self: &Rc<Self>, guild: Snowflake, at: &gtk::Button) {
        let card = gtk::Box::new(gtk::Orientation::Vertical, 8);
        card.add_css_class("kc-server-card");
        card.set_size_request(240, -1);
        card.append(&crate::widgets::loader(24));
        let popover = gtk::Popover::new();
        popover.set_child(Some(&card));
        popover.set_parent(at);
        popover.connect_closed(|popover| {
            let popover = popover.clone();
            glib::idle_add_local_once(move || popover.unparent());
        });
        // Its row may go while it is open.
        let weak = popover.downgrade();
        at.connect_destroy(move |_| {
            if let Some(popover) = weak.upgrade().filter(|popover| popover.parent().is_some()) {
                popover.unparent();
            }
        });
        popover.popup();
        let Some((_, http, _)) = self.active() else {
            return;
        };
        let weak = popover.downgrade();
        crate::video_setup::spawn_local(self, async move { http.guild_profile(guild).await }, move |app, result| {
            let Some(popover) = weak.upgrade() else {
                return;
            };
            crate::widgets::clear_box(&card);
            match result {
                Ok(profile) => app.fill_server_card(&card, &popover, guild, &profile),
                Err(_) => card.append(&label("This server does not show its profile.", &["dim-label"])),
            }
        });
    }

    fn fill_server_card(self: &Rc<Self>, card: &gtk::Box, popover: &gtk::Popover, guild: Snowflake, profile: &Value) {
        let name = profile["name"].as_str().unwrap_or("Server");
        let head = gtk::Box::new(gtk::Orientation::Horizontal, 10);
        let icon = profile["icon_hash"].as_str().map(|hash| cdn::guild_icon(guild, hash, 96));
        head.append(&self.images.avatar(48, name, icon.as_deref()));
        let words = gtk::Box::new(gtk::Orientation::Vertical, 0);
        words.set_valign(gtk::Align::Center);
        words.append(&label(name, &["heading"]));
        let count = |key: &str| profile[key].as_u64().unwrap_or(0);
        let (online, members) = (count("online_count"), count("member_count"));
        words.append(&label(
            &format!("{online} online • {members} member{}", if members == 1 { "" } else { "s" }),
            &["caption", "dim-label"],
        ));
        head.append(&words);
        card.append(&head);
        if let Some(text) = profile["description"].as_str().filter(|text| !text.is_empty()) {
            let text = label(text, &[]);
            text.set_ellipsize(pango::EllipsizeMode::None);
            text.set_wrap(true);
            text.set_wrap_mode(pango::WrapMode::WordChar);
            text.set_max_width_chars(34);
            card.append(&text);
        }
        if self.with_session(|session| session.store.read(|state| state.guilds.contains_key(&guild))).unwrap_or(false) {
            let go = gtk::Button::with_label("Go to Server");
            let (app, popover) = (Rc::downgrade(self), popover.downgrade());
            go.connect_clicked(move |_| {
                if let Some(popover) = popover.upgrade() {
                    popover.popdown();
                }
                if let Some(app) = app.upgrade() {
                    app.select_guild(guild);
                }
            });
            card.append(&go);
        }
    }
}

/// Development aid.
impl AppState {
    /// Demo `names`: someone with a font, a tag and a role with an icon says
    /// something. All three must show, and go with their settings. Ends with
    /// PASS.
    pub(crate) fn names_demo(self: &Rc<Self>, store: &kc_state::Store, guild: u64, person: u64) {
        use crate::chat::find_class;
        use serde_json::json;
        let id = Snowflake::new(8_800_005);
        let guild_text = guild.to_string();
        store.apply("CHANNEL_CREATE", &json!({"id": id.to_string(), "guild_id": guild_text, "type": 0, "name": "names", "position": 91}));
        store.apply("GUILD_ROLE_CREATE", &json!({"guild_id": guild_text, "role": {"id": "8800006", "name": "Waver", "position": 40, "permissions": "0", "unicode_emoji": "👋"}}));
        self.with_session_mut(|session| session.fetched.insert(id));
        let author = |user: u64, name: &str, font: u32| json!({"id": user.to_string(), "username": name,
            "display_name_styles": {"font_id": font, "effect_id": 1, "colors": []},
            "primary_guild": {"identity_guild_id": guild_text, "identity_enabled": true, "tag": "PMOD", "badge": null}});
        store.apply("GUILD_MEMBER_UPDATE", &json!({"guild_id": guild_text, "user": author(person, "ada", 17), "roles": ["8800006"]}));
        let first = 9_100_000_000_u64;
        let mut all: Vec<kc_state::Message> = Vec::new();
        for (n, font) in FONTS.iter().enumerate() {
            let user = if font.id == 17 { person } else { 8_801_000 + n as u64 };
            let name = format!("{} name", font.listed);
            all.extend(serde_json::from_value::<kc_state::Message>(json!({"id": (first + n as u64).to_string(), "channel_id": id.to_string(), "type": 0,
                "content": format!("Font {}", font.id), "author": author(user, &name, font.id),
                "timestamp": "2026-12-28T12:00:00+00:00", "attachments": [], "embeds": [], "mentions": []})));
        }
        store.load_history(id, all);
        store.apply("CHANNEL_CREATE", &json!({"id": "8800007", "type": 1, "last_message_id": "9100000000000", "recipients": [author(8_800_008, "somebody with rather a long name", 3)]}));
        store.apply("CHANNEL_CREATE", &json!({"id": "8800009", "type": 1, "last_message_id": "9100000000001", "recipients": [{"id": "8800010", "username": "nobody"}]}));
        if let Some(channel) = store.read(|state| state.channels.get(&id).cloned()) {
            self.open_channel(channel);
        }
        let app = self.clone();
        glib::spawn_future_local(async move {
            let faults = Rc::new(RefCell::new(0));
            let check = |what: &str, good: bool| {
                *faults.borrow_mut() += u32::from(!good);
                eprintln!("names: {what}: {}", if good { "ok" } else { "FAULT" });
            };
            let last = || app.chat.borrow().rows.last().map(|entry| entry.row.clone().upcast::<gtk::Widget>());
            let has = |class: &str| last().is_some_and(|row| find_class(&row, class).is_some());
            crate::steady::wait(1500).await;
            if std::env::var_os("KUBECORD_NAME_FONTS").is_some() {
                crate::steady::wait(9000).await;
                check("every font came", LOADED.get().count_ones() as usize == FONTS.len());
                #[cfg(target_os = "macos")]
                {
                    use pango::prelude::*;
                    let families = app.window.pango_context().font_map().map(|map| map.list_families()).unwrap_or_default();
                    let missing: Vec<_> = FONTS.iter().filter(|font| !families.iter().any(|family| family.name() == font.family)).map(|font| font.family).collect();
                    eprintln!("names: not listed: {missing:?}");
                    check("and Pango lists them", missing.is_empty());
                }
                #[cfg(target_os = "linux")]
                {
                    // As when a font is installed meanwhile.
                    // SAFETY: fontconfig's own function, on the thread that draws.
                    let again = unsafe { libc::dlsym(libc::RTLD_DEFAULT, c"FcInitReinitialize".as_ptr()) };
                    if !again.is_null() {
                        let again: unsafe extern "C" fn() -> i32 = unsafe { std::mem::transmute(again) };
                        unsafe { again() };
                    }
                    let there = || {
                        let map = app.window.pango_context().font_map()?;
                        map.changed();
                        let families = map.list_families();
                        Some(FONTS.iter().filter(|font| families.iter().any(|family| family.name() == font.family)).count())
                    };
                    let there = there();
                    eprintln!("names: {there:?} fonts after the system's were read again");
                    check("and stay when the system's fonts change", there == Some(FONTS.len()));
                    // As GTK does itself, which has Pango read its list anew.
                    let changed = unsafe { libc::dlsym(libc::RTLD_DEFAULT, c"pango_fc_font_map_config_changed".as_ptr()) };
                    if let Some(map) = app.window.pango_context().font_map().filter(|_| !changed.is_null()) {
                        use glib::translate::ToGlibPtr;
                        // SAFETY: Pango's own function, given its own map.
                        let changed: unsafe extern "C" fn(*mut pango::ffi::PangoFontMap) = unsafe { std::mem::transmute(changed) };
                        unsafe { changed(map.to_glib_none().0) };
                        let families = map.list_families();
                        let there = FONTS.iter().filter(|font| families.iter().any(|family| family.name() == font.family)).count();
                        eprintln!("names: {there} fonts after Pango read its list again");
                        check("and stay when Pango reads its list again", there == FONTS.len());
                    }
                    // Whatever else may lose them: here Pango is given a setup
                    // that never had them.
                    let take = unsafe { libc::dlsym(libc::RTLD_DEFAULT, c"pango_fc_font_map_set_config".as_ptr()) };
                    if let Some(map) = app.window.pango_context().font_map().filter(|_| !take.is_null()) {
                        use glib::translate::ToGlibPtr;
                        let count = || {
                            let families = map.list_families();
                            FONTS.iter().filter(|font| families.iter().any(|family| family.name() == font.family)).count()
                        };
                        // SAFETY: Pango's own function; null is its default setup.
                        let take: unsafe extern "C" fn(*mut pango::ffi::PangoFontMap, *mut std::ffi::c_void) = unsafe { std::mem::transmute(take) };
                        let drawn = generation();
                        unsafe { take(map.to_glib_none().0, std::ptr::null_mut()) };
                        let lost = count();
                        crate::steady::wait(600).await;
                        eprintln!("names: {lost} fonts with another setup, {} a moment later", count());
                        check("and come back when they are lost", lost == 0 && count() == FONTS.len());
                        check("and the names are drawn again", generation() != drawn);
                    }
                }
            } else {
                // Without the files: as if they were there.
                LOADED.set(FONTS.iter().fold(0, |all, font| all | 1 << font.id));
                app.names_changed();
                crate::steady::wait(500).await;
            }
            let face = || {
                let row = last()?;
                let name = find_class(&row, "kc-author")?.downcast::<gtk::Label>().ok()?;
                Some(name.label().contains("Pricedown For Discord"))
            };
            check("the name has its font", face() == Some(true));
            check("the server's tag", has("kc-server-tag"));
            check("the role's icon", has("kc-role-icon"));
            let heights: Vec<i32> = app.chat.borrow().rows.iter().filter_map(|entry| Some(find_class(entry.row.upcast_ref(), "kc-author")?.height())).collect();
            eprintln!("names: heights {heights:?}");
            if std::env::var_os("KUBECORD_SCREENSHOT").is_some() {
                return;
            }
            app.update_prefs(|prefs| (prefs.name_fonts, prefs.server_tags, prefs.role_icons) = (false, false, false));
            app.names_changed();
            crate::steady::wait(500).await;
            check("off, none of them", face() == Some(false) && !has("kc-server-tag") && !has("kc-role-icon"));
            app.update_prefs(|prefs| (prefs.name_fonts, prefs.server_tags, prefs.role_icons) = (true, true, true));
            app.names_changed();
            crate::steady::wait(500).await;
            check("on again, all of them", face() == Some(true) && has("kc-server-tag") && has("kc-role-icon"));
            let tag = last().and_then(|row| find_class(&row, "kc-server-tag")).and_then(|tag| tag.downcast::<gtk::Button>().ok());
            if let Some(tag) = &tag {
                tag.emit_clicked();
            }
            crate::steady::wait(500).await;
            check("a click on the tag shows the server", tag.is_some_and(|tag| tag.last_child().is_some_and(|child| child.is::<gtk::Popover>() && child.is_mapped())));
            // The DM list: the tag beside the name, in a row no taller.
            app.open_home();
            crate::steady::wait(900).await;
            let rows: Vec<(bool, i32)> = crate::rail::descendants(app.channel_box.upcast_ref())
                .into_iter()
                .filter(|widget| widget.has_css_class("kc-dm-row") && widget.is_mapped())
                .map(|row| (find_class(&row, "kc-server-tag").is_some_and(|tag| tag.is_mapped() && tag.width() > 0), row.height()))
                .collect();
            if let Ok(path) = std::env::var("KUBECORD_NAMES_DMS") {
                let _ = crate::app::save_window_png(&app.window, std::path::Path::new(&path));
            }
            eprintln!("names: DMs (tag, height) {rows:?}");
            check("a tag where one is worn, and only there", rows.iter().any(|(tag, _)| *tag) && rows.iter().any(|(tag, _)| !tag));
            check("all of one height", rows.windows(2).all(|two| two[0].1 == two[1].1));
            let faults = *faults.borrow();
            eprintln!("names: {faults} faults: {}", if faults == 0 { "PASS" } else { "FAULT" });
            app.window.close();
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_name_is_drawn_in_its_font_and_colour() {
        assert_eq!(markup("a<b", None, None, ""), "a&lt;b");
        assert_eq!(markup("ada", None, Some(0xff0000), "bold"), "<span foreground=\"#ff0000\" weight=\"bold\">ada</span>");
        let font = FONTS.iter().find(|font| font.id == 12);
        assert_eq!(markup("ada", font, None, "bold"), "<span face=\"Tempo\" weight=\"600\" letter_spacing=\"353\"><span letter_spacing=\"0\">a</span>d<span letter_spacing=\"0\">a</span></span>");
        let ends = |name: &str| markup(name, font, None, "").matches("letter_spacing=\"0\"").count();
        assert_eq!((ends("★ | ada ★"), ends("<a>"), ends("★"), ends("")), (2, 2, 1, 0));
        // An accent of its own and the parts of an emoji stay with their letter.
        assert_eq!((ends("e\u{301}de\u{301}"), ends("👩\u{200d}🚀 a 👩\u{200d}🚀")), (0, 0));
        // Red to blue: the ends are nearly those, the middle is between.
        let colors = NameColors { stops: vec![0xff4040, 0x4040ff], every: None };
        let text = in_colors("a<c", &colors, false, false);
        assert!(text.contains("&lt;") && text.contains("#a040a0"), "{text}");
        let again = NameColors { stops: vec![0xff4040, 0x4040ff, 0xff4040], every: Some(2) };
        let text = in_colors("abab", &again, false, false);
        assert_eq!((text.matches("#ff4040").count(), text.matches("#4040ff").count()), (2, 2), "{text}");
        for font in &FONTS {
            let text = markup("ada", Some(font), Some(1), "");
            assert!(pango::parse_markup(&text, '\0').is_ok(), "{text}");
        }
    }
}
