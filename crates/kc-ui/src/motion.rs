//! Interface motion (Settings → Theming → Motion): whether there is any
//! (never where the system asks for none), how fast it is, and which kinds.
//!
//! The effects are CSS, written here for the chosen speed and put over the
//! application's stylesheet. None of them delays anything: a click acts at
//! once and the motion follows it. They move a button's contents rather
//! than the button, so what can be clicked never shrinks under the pointer.

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::hash::Hash;
use std::time::{Duration, Instant};

use gtk::glib;
use gtk::prelude::*;
use serde::{Deserialize, Serialize};

use crate::settings::CapturePreferences;

/// How fast the interface moves.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MotionSpeed {
    Fast,
    #[default]
    Normal,
    Relaxed,
}

/// The choices, in the order Settings lists them.
pub const MOTION_SPEEDS: [(MotionSpeed, &str); 3] = [
    (MotionSpeed::Fast, "Fast"),
    (MotionSpeed::Normal, "Normal"),
    (MotionSpeed::Relaxed, "Relaxed"),
];

/// How much a dragged person, channel or server swings from the pointer.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DragWobble {
    Off,
    Gentle,
    #[default]
    Normal,
    Wild,
}

/// The choices, in the order Settings lists them.
pub const DRAG_WOBBLES: [(DragWobble, &str); 4] = [
    (DragWobble::Off, "Off"),
    (DragWobble::Gentle, "Gentle"),
    (DragWobble::Normal, "Normal"),
    (DragWobble::Wild, "Wild"),
];

/// The settings as last applied.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Motion {
    speed: MotionSpeed,
    wobble: DragWobble,
    buttons: bool,
    arrivals: bool,
}

/// How long something that just arrived is kept marked: past the longest
/// arrival at the slowest speed.
const ARRIVAL: Duration = Duration::from_millis(700);
/// A list redrawn this soon after someone arrived still brings them in (one
/// change often redraws it twice).
const JUST_NOW: Duration = Duration::from_millis(120);
/// How long a page takes to change, at normal speed.
const PAGE_MS: f64 = 160.0;

thread_local! {
    /// The system's own animation setting, as it was before Kubecord
    /// changed it.
    static SYSTEM: Cell<Option<bool>> = const { Cell::new(None) };
    static MOTION: Cell<Option<Motion>> = const { Cell::new(None) };
    static PROVIDER: RefCell<Option<gtk::CssProvider>> = const { RefCell::new(None) };
    static PAGES: RefCell<Vec<glib::WeakRef<gtk::Stack>>> = const { RefCell::new(Vec::new()) };
}

/// Puts the Motion settings into effect. GTK stops CSS transitions and
/// animations too when motion is off, so every effect follows it.
pub(crate) fn apply(prefs: &CapturePreferences) {
    if !gtk::is_initialized_main_thread() {
        return;
    }
    let Some(settings) = gtk::Settings::default() else {
        return;
    };
    let system = SYSTEM.get().unwrap_or_else(|| {
        let system = settings.is_gtk_enable_animations();
        SYSTEM.set(Some(system));
        system
    });
    let on = system && prefs.animations;
    if settings.is_gtk_enable_animations() != on {
        settings.set_gtk_enable_animations(on);
    }

    let motion = Motion {
        speed: prefs.motion_speed,
        wobble: prefs.drag_wobble,
        buttons: prefs.button_motion,
        arrivals: prefs.arrival_motion,
    };
    // Any setting changing comes here: the stylesheet is only replaced (and
    // everything restyled) when it is one of these.
    if MOTION.replace(Some(motion)) == Some(motion) {
        return;
    }
    let Some(display) = gtk::gdk::Display::default() else {
        return;
    };
    PROVIDER.with_borrow_mut(|provider| {
        provider
            .get_or_insert_with(|| {
                let provider = gtk::CssProvider::new();
                gtk::style_context_add_provider_for_display(
                    &display,
                    &provider,
                    gtk::STYLE_PROVIDER_PRIORITY_APPLICATION + 1,
                );
                provider
            })
            .load_from_string(&css(motion));
    });
    PAGES.with_borrow_mut(|pages| {
        pages.retain(|page| page.upgrade().inspect(|page| set_page_speed(page, motion.speed)).is_some());
    });
}

/// Whether motion is off.
pub(crate) fn still() -> bool {
    !gtk::Settings::default().is_some_and(|settings| settings.is_gtk_enable_animations())
}

/// How long motion takes at the chosen speed, 1.0 being normal.
pub(crate) fn pace() -> f64 {
    factor(MOTION.get().map_or(MotionSpeed::Normal, |motion| motion.speed))
}

fn factor(speed: MotionSpeed) -> f64 {
    match speed {
        MotionSpeed::Fast => 0.6,
        MotionSpeed::Normal => 1.0,
        MotionSpeed::Relaxed => 1.7,
    }
}

fn set_page_speed(pages: &gtk::Stack, speed: MotionSpeed) {
    pages.set_transition_duration((PAGE_MS * factor(speed)) as u32);
}

/// Has a stack's pages fade into each other, at the chosen speed.
pub(crate) fn fade_pages(pages: &gtk::Stack) {
    pages.set_transition_type(gtk::StackTransitionType::Crossfade);
    set_page_speed(pages, MOTION.get().map_or(MotionSpeed::Normal, |motion| motion.speed));
    PAGES.with_borrow_mut(|known| known.push(pages.downgrade()));
}

/// Whether anything moves at all.
fn moving() -> bool {
    gtk::Settings::default().is_some_and(|settings| settings.is_gtk_enable_animations())
}

/// How strongly a dragged card swings; `None` for not at all.
pub(crate) fn drag_wobble() -> Option<f64> {
    let wobble = MOTION.get().filter(|_| moving())?.wobble;
    match wobble {
        DragWobble::Off => None,
        DragWobble::Gentle => Some(0.5),
        DragWobble::Normal => Some(1.0),
        DragWobble::Wild => Some(1.8),
    }
}

/// Brings `widget` in as something that just arrived: `class` is one of the
/// `kc-arrive-…` effects below.
pub(crate) fn arrive(widget: &impl IsA<gtk::Widget>, class: &'static str) {
    if !moving() || !MOTION.get().is_some_and(|motion| motion.arrivals) {
        return;
    }
    widget.add_css_class(class);
    // Taken off after, or it would play again whenever the widget is
    // hidden and shown.
    let widget = widget.upcast_ref::<gtk::Widget>().downgrade();
    glib::timeout_add_local_once(ARRIVAL, move || {
        if let Some(widget) = widget.upgrade() {
            widget.remove_css_class(class);
        }
    });
}

/// Tells what is new in lists that are drawn afresh on every change (who is
/// in a voice channel, a message's reactions).
pub(crate) struct Newcomers<L, T> {
    lists: HashMap<L, Vec<(T, Option<Instant>)>>,
}

/// Lists remembered before starting over (a missed arrival is harmless).
const MOST_LISTS: usize = 4000;

impl<L: Eq + Hash, T: PartialEq> Newcomers<L, T> {
    pub fn new() -> Self {
        Self { lists: HashMap::new() }
    }

    /// For each item now in `list`, whether it just arrived. Nothing has in
    /// a list seen for the first time: it was there before we looked.
    pub fn seen(&mut self, list: L, items: Vec<T>, now: Instant) -> Vec<bool> {
        if self.lists.len() > MOST_LISTS {
            self.lists.clear();
        }
        let before = self.lists.get(&list);
        let items: Vec<(T, Option<Instant>)> = items
            .into_iter()
            .map(|item| {
                let since = before.and_then(|before| {
                    before.iter().find(|(known, _)| *known == item).map_or(Some(now), |(_, since)| *since)
                });
                (item, since)
            })
            .collect();
        let new = items
            .iter()
            .map(|(_, since)| since.is_some_and(|since| now.duration_since(since) < JUST_NOW))
            .collect();
        self.lists.insert(list, items);
        new
    }
}

/// The stylesheet for these settings.
fn css(motion: Motion) -> String {
    let ms = |normal: f64| format!("{}ms", (normal * factor(motion.speed)).round());
    // Past the end and back: a small spring.
    let spring = "cubic-bezier(0.3, 1.7, 0.5, 1)";
    let ease = "cubic-bezier(0.2, 0.8, 0.2, 1)";
    let mut css = format!(
        "popover > contents {{ animation: kc-menu-in {menu} {ease}; }}
popover.kc-popmenu > contents {{ animation: kc-menu-in {menu} {ease}; }}
.kc-dragging {{ transition: opacity {quick} ease; }}
.kc-channel, .kc-voice-row, list > row.activatable, .kc-search-result {{ transition: background-color {fade} ease; }}
.kc-channel label.kc-channel-name, .kc-channel-chat {{ transition: opacity {fade} ease; }}
.kc-dm-close {{ transition: opacity {fade} ease, background-color {quick} ease, color {quick} ease; }}
.kc-tile-bottom {{ transition: transform {fade} {ease}; }}
.kc-present {{ transition: opacity {fade} ease, transform {menu} {ease}, background-color {quick} ease; }}
.kc-dm-close-room {{ transition: min-width {quick} {ease}; }}
.kc-drop-above, .kc-drop-below, .kc-drop-into {{ transition: box-shadow {quick} ease, background-color {quick} ease; }}
",
        menu = ms(140.0),
        quick = ms(110.0),
        fade = ms(180.0),
    );
    if motion.buttons {
        // Down at once, back on the spring.
        css.push_str(&format!(
            "button > image, button > label, button > box, button > avatar, .kc-rail-face > * {{
    transition: transform {back} {spring};
}}
button:active > image, button:active > avatar, .kc-rail-button:active > .kc-rail-face > * {{
    transform: scale(0.84);
    transition: transform {down} ease-out;
}}
button:active > label, button:active > box {{
    transform: scale(0.965);
    transition: transform {down} ease-out;
}}
button.image-button:hover:not(:active) > image, .kc-rail-button:hover:not(:active) > .kc-rail-face > * {{
    transform: scale(1.1);
}}
.kc-dm-row > button > box > :first-child, .kc-cards > row.activatable > box > .prefixes > * {{
    transition: transform {back} {spring};
}}
.kc-dm-row:hover > button > box > :first-child, .kc-cards > row.activatable:hover > box > .prefixes > * {{
    transform: scale(1.07);
}}
/* People in the member list: as in the DMs. */
.kc-member-face {{
    transition: transform {back} {spring};
}}
.kc-channel:hover .kc-member-face {{
    transform: scale(1.07);
}}
.kc-channel-glyph, .kc-voice-face {{
    transition: transform {back} {spring};
}}
.kc-channel:hover .kc-channel-glyph, .kc-voice-row:hover .kc-voice-face {{
    transform: scale(1.18);
}}
label.kc-channel-name.kc-beside-glyph, .kc-voice-name {{
    transition: opacity {back} ease, transform {back} {spring};
}}
.kc-channel:hover label.kc-channel-name.kc-beside-glyph, .kc-voice-row:hover .kc-voice-name {{
    transform: translateX(3px);
}}
.kc-rail-button:active > .kc-rail-face {{
    transform: none;
}}
windowcontrols > button > image, windowcontrols > button:hover > image, windowcontrols > button:active > image {{
    transform: none;
}}
",
            back = ms(260.0),
            down = ms(60.0),
        ));
    }
    if motion.arrivals {
        css.push_str(&format!(
            ".kc-arrive-person {{ animation: kc-arrive-person {person} {spring}; }}
.kc-arrive-chip {{ animation: kc-arrive-chip {chip} {spring}; }}
.kc-arrive-message {{ animation: kc-arrive-message {message} ease-out; }}
.kc-arrive-row {{ animation: kc-arrive-row {row} ease-out; }}
@keyframes kc-arrive-row {{
    from {{ opacity: 0; transform: translateY(-6px); }}
    to {{ opacity: 1; transform: none; }}
}}
@keyframes kc-arrive-person {{
    from {{ opacity: 0; transform: translateX(-14px) scale(0.9); }}
    to {{ opacity: 1; transform: none; }}
}}
@keyframes kc-arrive-chip {{
    from {{ transform: scale(0.6); }}
    to {{ transform: none; }}
}}
@keyframes kc-arrive-message {{
    from {{ opacity: 0; }}
    to {{ opacity: 1; }}
}}
",
            person = ms(320.0),
            row = ms(150.0),
            chip = ms(260.0),
            message = ms(130.0),
        ));
    }
    css
}

#[cfg(test)]
mod tests {
    use super::*;

    const ALL: Motion = Motion {
        speed: MotionSpeed::Normal,
        wobble: DragWobble::Normal,
        buttons: true,
        arrivals: true,
    };

    #[test]
    fn each_kind_of_motion_can_be_left_out() {
        assert!(css(ALL).contains("button:active") && css(ALL).contains("kc-arrive-person"));
        assert!(!css(Motion { buttons: false, ..ALL }).contains("button"));
        assert!(!css(Motion { arrivals: false, ..ALL }).contains("kc-arrive"));
    }

    #[test]
    fn the_speed_changes_how_long_things_take() {
        assert!(css(ALL).contains("kc-menu-in 140ms"));
        assert!(css(Motion { speed: MotionSpeed::Fast, ..ALL }).contains("kc-menu-in 84ms"));
        assert!(css(Motion { speed: MotionSpeed::Relaxed, ..ALL }).contains("kc-menu-in 238ms"));
    }

    #[test]
    fn only_those_who_join_while_we_look_are_new() {
        let start = Instant::now();
        let mut lists = Newcomers::new();
        assert_eq!(lists.seen("room", vec![1, 2], start), [false, false]);
        let later = start + Duration::from_secs(5);
        assert_eq!(lists.seen("room", vec![1, 2, 3], later), [false, false, true]);
        // Drawn again at once: still arriving. A moment later: not.
        assert_eq!(lists.seen("room", vec![1, 2, 3], later + JUST_NOW / 2), [false, false, true]);
        assert_eq!(lists.seen("room", vec![1, 2, 3], later + JUST_NOW), [false, false, false]);
        // Left and came back.
        assert_eq!(lists.seen("room", vec![1], later + JUST_NOW * 2), [false]);
        assert_eq!(lists.seen("room", vec![1, 2], later + JUST_NOW * 3), [false, true]);
    }
}
