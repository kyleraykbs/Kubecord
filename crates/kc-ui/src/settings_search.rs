//! The search over the settings' page list.
//!
//! What can be found is read off the pages themselves: every titled row, every
//! label that names a control (`field_label`, its mnemonic widget) and every
//! button standing on its own. A new setting is found without doing anything
//! here; only everyday words for it go in [`SYNONYMS`]. The pages are built,
//! one per idle turn, when the box is first used, never when Settings opens.
//! So **building a page must send nothing and start nothing**: do that when it
//! is shown (`connect_map`, or where its row is selected).

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::time::{Duration, Instant};

use gtk::prelude::*;
use gtk::{gdk, glib};
use libadwaita as adw;
use libadwaita::prelude::*;

/// Everyday words, and what the settings call the same thing.
pub(crate) const SYNONYMS: [(&str, &[&str]); 46] = [
    ("ocr", &["captions"]),
    ("mic", &["microphone"]),
    ("microphone", &["mic"]),
    ("headphones", &["speaker"]),
    ("headset", &["speaker", "microphone"]),
    ("loudness", &["volume"]),
    ("krisp", &["noise suppression"]),
    ("noise cancelling", &["noise suppression"]),
    ("noise cancellation", &["noise suppression"]),
    ("background noise", &["noise suppression"]),
    ("agc", &["automatic gain"]),
    ("webcam", &["camera"]),
    ("fps", &["framerate"]),
    ("frame rate", &["framerate"]),
    ("share screen", &["screen share"]),
    ("screenshare", &["screen share"]),
    ("gpu", &["encoder", "graphics card"]),
    ("hardware acceleration", &["encoder", "graphics card"]),
    ("dark mode", &["discord theme", "color scheme"]),
    ("light mode", &["discord theme", "color scheme"]),
    ("night mode", &["discord theme", "color scheme"]),
    ("colour", &["color"]),
    ("appearance", &["theme", "theming"]),
    ("translucent", &["transparent"]),
    ("reduce motion", &["animations"]),
    ("reduced motion", &["animations"]),
    ("font size", &["interface size"]),
    ("text size", &["interface size"]),
    ("zoom", &["interface size"]),
    ("scale", &["interface size"]),
    ("scaling", &["interface size"]),
    ("notification", &["mention", "notifies"]),
    ("ping", &["mention", "notification"]),
    ("alert", &["notification"]),
    ("popup", &["notification"]),
    ("ringtone", &["ring", "incoming call"]),
    ("afk", &["idle"]),
    ("clock", &["24-hour time"]),
    ("time format", &["24-hour time"]),
    ("autocorrect", &["spelling"]),
    ("deleted messages", &["message logger"]),
    ("pfp", &["profile"]),
    ("nickname", &["display name"]),
    ("2fa", &["multi-factor"]),
    ("two factor", &["multi-factor"]),
    ("sessions", &["devices"]),
];
/// A synonym counts from this many letters of it on, while it is typed.
const SYNONYM_FROM: usize = 3;
/// How long to wait at most for a page to be laid out and its rows to open.
const SETTLE: Duration = Duration::from_secs(10);

thread_local! {
    /// Counts the settings shown: one still on its way gives way to the next.
    static SHOWN: Cell<u64> = const { Cell::new(0) };
}

// -- matching ----------------------------------------------------------------

/// `text` for comparing: small letters, no accents, no apostrophes.
fn fold(text: &str) -> String {
    glib::normalize(text, glib::NormalizeMode::All)
        .chars()
        .filter(|c| !matches!(c, '\u{300}'..='\u{36f}' | '\'' | '\u{2019}'))
        .flat_map(char::to_lowercase)
        .collect()
}

/// The words of a query, without punctuation around them.
fn words(query: &str) -> Vec<String> {
    fold(query)
        .split_whitespace()
        .map(|word| word.trim_matches(|c: char| !c.is_alphanumeric()))
        .filter(|word| !word.is_empty())
        .map(str::to_owned)
        .collect()
}

/// Whether `word` is in `text`: `Some(true)` at the start of a word.
fn find(text: &str, word: &str) -> Option<bool> {
    let mut found = None;
    for (at, _) in text.match_indices(word) {
        if !text[..at].chars().next_back().is_some_and(char::is_alphanumeric) {
            return Some(true);
        }
        found = Some(false);
    }
    found
}

/// What is compared of a setting, folded.
#[derive(Clone, Debug, Default)]
struct Texts {
    title: String,
    description: String,
    /// What can be chosen.
    choices: String,
    /// The group, tab and expander it is in.
    group: String,
    /// What the group says about itself.
    about: String,
    page: String,
}

impl Texts {
    /// Where `word` is found, best first (0 is the start of a word in the
    /// title).
    fn place(&self, word: &str) -> Option<u32> {
        let places = [&self.title, &self.description, &self.choices, &self.group, &self.about, &self.page];
        (0..).zip(places).find_map(|(at, text)| find(text, word).map(|start| at * 2 + u32::from(!start)))
    }

    /// How well the setting answers `words`, less is better: the worst place
    /// of a word, then all of them. `None` if a word is nowhere.
    fn score(&self, words: &[String]) -> Option<(u32, u32)> {
        let places: Option<Vec<u32>> = words.iter().map(|word| self.place(word)).collect();
        let places = places?;
        Some((*places.iter().max()?, places.iter().sum()))
    }
}

/// `words` as typed, and once for each synonym in them with the settings' own
/// word in its place.
fn readings(typed: &[String]) -> Vec<Vec<String>> {
    let mut readings = vec![typed.to_vec()];
    for (phrase, meanings) in SYNONYMS {
        let phrase: Vec<&str> = phrase.split(' ').collect();
        for at in 0..typed.len() {
            let here = &typed[at..typed.len().min(at + phrase.len())];
            // The last word may still be on its way.
            let last = at + here.len() == typed.len();
            let whole = here.len() == phrase.len() && here.iter().zip(&phrase).all(|(typed, word)| typed == word);
            let begun = last
                && here.join(" ").chars().count() >= SYNONYM_FROM
                && phrase.join(" ").starts_with(&here.join(" "));
            if !whole && !begun {
                continue;
            }
            for meaning in meanings {
                let mut reading = typed[..at].to_vec();
                reading.extend(words(meaning));
                reading.extend_from_slice(&typed[at + here.len()..]);
                readings.push(reading);
            }
        }
    }
    readings
}

/// The settings that answer `query`, best first, as places in `texts`.
fn matches<'a>(texts: impl Iterator<Item = &'a Texts>, query: &str) -> Vec<usize> {
    let typed = words(query);
    if typed.is_empty() {
        return Vec::new();
    }
    let readings = readings(&typed);
    let whole = typed.join(" ");
    let mut found: Vec<_> = texts
        .enumerate()
        .filter_map(|(index, texts)| {
            // The words as typed come before what they may mean.
            let best = readings
                .iter()
                .enumerate()
                .filter_map(|(reading, words)| {
                    let (worst, sum) = texts.score(words)?;
                    Some((worst * 2 + u32::from(reading > 0), sum))
                })
                .min()?;
            Some((best.0, !texts.title.starts_with(&whole), best.1, index))
        })
        .collect();
    found.sort_unstable();
    found.into_iter().map(|(.., index)| index).collect()
}

// -- reading the pages -------------------------------------------------------

/// A setting on a page.
struct Setting {
    texts: Texts,
    title: String,
    /// The page and what it is in there: "Voice › Voice Processing".
    place: String,
    page: &'static str,
    widget: glib::WeakRef<gtk::Widget>,
}

/// Where on a page the reading is.
#[derive(Clone, Default)]
struct Around {
    page: &'static str,
    path: Vec<String>,
    about: String,
    in_group: bool,
}

fn plain(text: &str, markup: bool) -> String {
    if markup && let Ok((_, text, _)) = gtk::pango::parse_markup(text, '\0') {
        return text.to_string();
    }
    text.to_owned()
}

impl Around {
    fn inside(&self, title: String) -> Self {
        let mut around = self.clone();
        if !title.is_empty() {
            around.path.push(title);
        }
        around
    }

    fn setting(&self, widget: &gtk::Widget, title: &str, description: &str, choices: &str) -> Setting {
        let page = self.path.first().map_or("", String::as_str);
        Setting {
            texts: Texts {
                title: fold(title),
                description: fold(description),
                choices: fold(choices),
                group: fold(&self.path[1.min(self.path.len())..].join(" ")),
                about: fold(&self.about),
                page: fold(page),
            },
            title: title.to_owned(),
            place: self.path.join(" › "),
            page: self.page,
            widget: widget.downgrade(),
        }
    }
}

fn children(widget: &gtk::Widget) -> impl Iterator<Item = gtk::Widget> {
    std::iter::successors(widget.first_child(), gtk::Widget::next_sibling)
}

/// Every text shown in `widget`, for a row made by hand.
fn labels_in(widget: &gtk::Widget, texts: &mut Vec<String>) {
    if let Some(label) = widget.downcast_ref::<gtk::Label>() {
        texts.push(label.text().to_string());
    } else if !widget.is::<gtk::DropDown>() {
        children(widget).for_each(|child| labels_in(&child, texts));
    }
}

/// A row's explanation: whole, where `condense` left only its start.
fn description_of(row: &adw::PreferencesRow) -> String {
    if let Some(row) = row.downcast_ref::<adw::ExpanderRow>() {
        return plain(&row.subtitle(), row.uses_markup());
    }
    let Some(action) = row.downcast_ref::<adw::ActionRow>() else {
        let mut texts = Vec::new();
        labels_in(row.upcast_ref(), &mut texts);
        return texts.join(" ");
    };
    let subtitle = plain(&action.subtitle().unwrap_or_default(), row.uses_markup());
    match row.tooltip_text() {
        Some(whole) if whole.starts_with(subtitle.as_str()) => whole.to_string(),
        _ => subtitle,
    }
}

fn choices_of(row: &adw::PreferencesRow) -> String {
    let names = row.downcast_ref::<adw::ComboRow>().and_then(adw::ComboRow::model).and_downcast::<gtk::StringList>();
    let Some(names) = names else { return String::new() };
    (0..names.n_items()).filter_map(|at| names.string(at)).collect::<Vec<_>>().join(", ")
}

/// Adds the settings in `widget`. What is hidden here (on this system, for
/// this account) is left out.
fn read(widget: &gtk::Widget, around: &Around, settings: &mut Vec<Setting>) {
    if !widget.get_visible() {
        return;
    }
    if let Some(row) = widget.downcast_ref::<adw::PreferencesRow>() {
        // An expander's own header is a row with the expander's title.
        let header = row.has_css_class("header");
        let title = plain(&row.title(), row.uses_markup());
        if !header && !title.is_empty() {
            settings.push(around.setting(widget, &title, &description_of(row), &choices_of(row)));
        }
        if row.is::<adw::ExpanderRow>() {
            let inside = around.inside(title);
            children(widget).for_each(|child| read(&child, &inside, settings));
        }
        return;
    }
    if let Some(group) = widget.downcast_ref::<adw::PreferencesGroup>() {
        let mut inside = around.inside(plain(&group.title(), true));
        inside.in_group = true;
        let description = group.description().unwrap_or_default();
        inside.about = plain(&group.tooltip_text().unwrap_or(description), false);
        children(widget).for_each(|child| read(&child, &inside, settings));
        return;
    }
    if let Some(label) = widget.downcast_ref::<gtk::Label>() {
        if let Some(control) = label.mnemonic_widget().filter(|_| !around.in_group) {
            let about = control.tooltip_text().unwrap_or_default();
            settings.push(around.setting(&control, &label.text(), &about, ""));
        }
        return;
    }
    // Not those built on it, such as a switcher's tabs.
    if widget.type_() == gtk::Button::static_type() {
        let button = widget.downcast_ref::<gtk::Button>().and_then(gtk::Button::label);
        if let Some(title) = button.filter(|_| !around.in_group) {
            settings.push(around.setting(widget, &title, &widget.tooltip_text().unwrap_or_default(), ""));
        }
        return;
    }
    let tabs = widget.downcast_ref::<gtk::Stack>();
    // A heading names what comes after it.
    let mut here = around.clone();
    for child in children(widget) {
        if let Some(label) = child.downcast_ref::<gtk::Label>()
            && !around.in_group
            && label.has_css_class("heading")
            && label.mnemonic_widget().is_none()
        {
            here = around.inside(label.text().to_string());
            continue;
        }
        match tabs.and_then(|tabs| tabs.page(&child).title()) {
            Some(tab) => read(&child, &here.inside(tab.to_string()), settings),
            None => read(&child, &here, settings),
        }
    }
}

// -- showing one -------------------------------------------------------------

/// Opens what `widget` is in on its page (rows, tabs), scrolls it into view
/// and highlights it. An option of a feature that is off cannot be shown: the
/// feature is, and stays off.
fn show(widget: &gtk::Widget, page: &gtk::Widget) {
    let mut target = widget.clone();
    let mut inner = widget.clone();
    while let Some(outer) = inner.parent().filter(|outer| outer != page) {
        if let Some(row) = outer.downcast_ref::<adw::ExpanderRow>() {
            if row.enables_expansion() {
                row.set_expanded(true);
            } else {
                target = outer.clone();
            }
        } else if let Some(tabs) = outer.downcast_ref::<gtk::Stack>() {
            tabs.set_visible_child(&inner);
        }
        inner = outer;
    }
    let Some(scroll) = target.ancestor(gtk::ScrolledWindow::static_type()).and_downcast::<gtk::ScrolledWindow>() else {
        return;
    };
    // The row takes the keyboard, without pulling the view to where it is
    // before all is laid out.
    if !target.grab_focus() {
        target.child_focus(gtk::DirectionType::TabForward);
    }
    crate::chat::show_flash(&target, Instant::now());
    let started = Instant::now();
    let (last, weak) = (Cell::new(f64::NAN), target.downgrade());
    let number = SHOWN.get() + 1;
    SHOWN.set(number);
    scroll.add_tick_callback(move |scroll, _| {
        let Some(target) = weak.upgrade().filter(|_| SHOWN.get() == number) else { return glib::ControlFlow::Break };
        let content = scroll.child().and_downcast::<gtk::Viewport>().and_then(|viewport| viewport.child());
        let Some(bounds) = content.and_then(|content| target.compute_bounds(&content)) else {
            return glib::ControlFlow::Break;
        };
        let adjustment = scroll.vadjustment();
        let spare = (adjustment.page_size() - f64::from(bounds.height())).max(0.0);
        let wanted = (f64::from(bounds.y()) - spare / 3.0)
            .clamp(0.0, (adjustment.upper() - adjustment.page_size()).max(0.0));
        let still = (wanted - last.replace(wanted)).abs() < 0.5 && bounds.height() > 1.0;
        adjustment.set_value(wanted);
        // Rows above or around it may still be opening.
        let mut opening = false;
        let mut outer = target.parent();
        while let Some(widget) = outer {
            opening |= widget.downcast_ref::<gtk::Revealer>().is_some_and(|part| !part.is_child_revealed());
            outer = widget.parent();
        }
        if (still && !opening) || started.elapsed() > SETTLE {
            glib::ControlFlow::Break
        } else {
            glib::ControlFlow::Continue
        }
    });
}

// -- the search --------------------------------------------------------------

/// The box and its results, over the page list. Held by the settings dialog
/// alone; the handlers hold it weakly.
pub(crate) struct SettingsSearch {
    entry: gtk::SearchEntry,
    /// "pages" (the page list), "results" or "none".
    lists: gtk::Stack,
    results: gtk::ListBox,
    pages: gtk::Stack,
    /// Name and title, in order.
    names: Vec<(&'static str, &'static str)>,
    /// Builds a page unless it is.
    ensure: Rc<dyn Fn(&str)>,
    /// Goes to a page, or back to the list (`None`).
    go: Box<dyn Fn(Option<&str>)>,
    settings: RefCell<Vec<Setting>>,
    /// Those listed, as places in `settings`.
    listed: RefCell<Vec<usize>>,
    preparing: Cell<bool>,
    ready: Cell<bool>,
}

impl SettingsSearch {
    pub(crate) fn new(
        categories: &gtk::ListBox,
        pages: &gtk::Stack,
        names: Vec<(&'static str, &'static str)>,
        ensure: Rc<dyn Fn(&str)>,
        go: impl Fn(Option<&str>) + 'static,
    ) -> Rc<Self> {
        let entry = gtk::SearchEntry::new();
        entry.set_placeholder_text(Some("Search Settings"));
        entry.set_tooltip_text(Some("Search Settings (Ctrl+F)"));
        entry.set_margin_start(6);
        entry.set_margin_end(6);
        entry.set_margin_bottom(6);
        entry.set_hexpand(true);

        let results = gtk::ListBox::new();
        results.add_css_class("navigation-sidebar");
        results.set_selection_mode(gtk::SelectionMode::Browse);
        let none = gtk::Label::new(Some("No Settings Found"));
        none.add_css_class("dim-label");
        none.set_wrap(true);
        none.set_valign(gtk::Align::Start);
        none.set_margin_top(24);
        let lists = gtk::Stack::new();
        lists.set_vexpand(true);
        for (name, list) in
            [("pages", categories.upcast_ref::<gtk::Widget>()), ("results", results.upcast_ref()), ("none", none.upcast_ref())]
        {
            let scroll = gtk::ScrolledWindow::new();
            scroll.set_policy(gtk::PolicyType::Never, gtk::PolicyType::Automatic);
            scroll.set_child(Some(list));
            lists.add_named(&scroll, Some(name));
        }
        // Typing on a list goes into the box.
        entry.set_key_capture_widget(Some(&lists));

        let search = Rc::new(Self {
            entry,
            lists,
            results,
            pages: pages.clone(),
            names,
            ensure,
            go: Box::new(go),
            settings: RefCell::default(),
            listed: RefCell::default(),
            preparing: Cell::new(false),
            ready: Cell::new(false),
        });
        search.connect();
        search
    }

    pub(crate) fn entry(&self) -> &gtk::SearchEntry {
        &self.entry
    }

    pub(crate) fn lists(&self) -> &gtk::Stack {
        &self.lists
    }

    fn connect(self: &Rc<Self>) {
        let weak = Rc::downgrade(self);
        self.entry.connect_changed(move |_| {
            if let Some(search) = weak.upgrade() {
                search.typed();
            }
        });
        let weak = Rc::downgrade(self);
        self.entry.connect_search_started(move |_| {
            if let Some(search) = weak.upgrade() {
                search.take_keyboard();
            }
        });
        let weak = Rc::downgrade(self);
        self.entry.connect_activate(move |_| {
            if let Some(search) = weak.upgrade()
                && let Some(row) = search.results.selected_row()
            {
                search.choose(row.index() as usize);
            }
        });
        // Escape in the box, which keeps it from the dialog.
        let weak = Rc::downgrade(self);
        self.entry.connect_stop_search(move |entry| {
            if weak.upgrade().is_some_and(|search| search.clear()) {
                return;
            }
            if let Some(dialog) = entry.ancestor(adw::Dialog::static_type()).and_downcast::<adw::Dialog>() {
                dialog.close();
            }
        });
        let weak = Rc::downgrade(self);
        self.results.connect_row_activated(move |_, row| {
            if let Some(search) = weak.upgrade() {
                search.choose(row.index() as usize);
            }
        });
        // The arrows walk the results while the box keeps the keyboard.
        let keys = gtk::EventControllerKey::new();
        keys.set_propagation_phase(gtk::PropagationPhase::Capture);
        let weak = Rc::downgrade(self);
        keys.connect_key_pressed(move |_, key, _, modifiers| {
            let step = match key {
                gdk::Key::Down | gdk::Key::KP_Down => 1,
                gdk::Key::Up | gdk::Key::KP_Up => -1,
                _ => return glib::Propagation::Proceed,
            };
            let Some(search) = weak.upgrade().filter(|_| modifiers.is_empty()) else {
                return glib::Propagation::Proceed;
            };
            if search.showing("results") {
                search.step(step);
                return glib::Propagation::Stop;
            }
            if step > 0 && search.showing("pages") {
                search.lists.child_focus(gtk::DirectionType::TabForward);
                return glib::Propagation::Stop;
            }
            glib::Propagation::Proceed
        });
        self.entry.add_controller(keys);
    }

    fn showing(&self, name: &str) -> bool {
        self.lists.visible_child_name().is_some_and(|shown| shown == name)
    }

    fn take_keyboard(&self) {
        self.entry.grab_focus();
        // Not all selected, or the next letter would replace this one.
        self.entry.set_position(-1);
    }

    /// Ctrl+F.
    pub(crate) fn focus(self: &Rc<Self>) {
        (self.go)(None);
        self.entry.grab_focus();
        self.prepare();
    }

    /// Escape elsewhere in the window: whether there was something to clear.
    pub(crate) fn clear(&self) -> bool {
        if self.entry.text().is_empty() {
            return false;
        }
        // Whoever was on the results would be left nowhere.
        let on_results = self.results.focus_child().is_some();
        self.entry.set_text("");
        if on_results {
            self.take_keyboard();
        }
        true
    }

    /// Builds the pages there are not yet, one each time nothing else waits.
    fn prepare(self: &Rc<Self>) {
        if self.preparing.replace(true) {
            return;
        }
        let weak = Rc::downgrade(self);
        let next = Cell::new(0);
        glib::idle_add_local(move || {
            let Some(search) = weak.upgrade() else { return glib::ControlFlow::Break };
            if let Some((name, _)) = search.names.get(next.replace(next.get() + 1)) {
                let started = Instant::now();
                (search.ensure)(name);
                tracing::debug!(page = name, ms = started.elapsed().as_secs_f64() * 1e3, "a settings page for the search");
                return glib::ControlFlow::Continue;
            }
            search.ready.set(true);
            search.typed();
            glib::ControlFlow::Break
        });
    }

    fn read_pages(&self) {
        let mut settings = Vec::new();
        for (name, title) in &self.names {
            if let Some(page) = self.pages.child_by_name(name) {
                let around = Around { page: name, path: vec![(*title).to_owned()], ..Around::default() };
                read(&page, &around, &mut settings);
            }
        }
        *self.settings.borrow_mut() = settings;
    }

    fn typed(self: &Rc<Self>) {
        let query = self.entry.text();
        if words(&query).is_empty() {
            self.lists.set_visible_child_name("pages");
            return;
        }
        self.prepare();
        if !self.ready.get() {
            return;
        }
        // Rows come and go with what is set, so they are read again for
        // each new search.
        if self.showing("pages") {
            self.read_pages();
        }
        let settings = self.settings.borrow();
        let mut listed = matches(settings.iter().map(|setting| &setting.texts), &query);
        listed.retain(|index| settings[*index].widget.upgrade().is_some());
        self.results.remove_all();
        for index in &listed {
            self.results.append(&result_row(&settings[*index]));
        }
        self.results.select_row(self.results.row_at_index(0).as_ref());
        if let Some(scroll) = self.results.ancestor(gtk::ScrolledWindow::static_type()).and_downcast::<gtk::ScrolledWindow>() {
            scroll.vadjustment().set_value(0.0);
        }
        self.lists.set_visible_child_name(if listed.is_empty() { "none" } else { "results" });
        *self.listed.borrow_mut() = listed;
    }

    fn step(&self, by: i32) {
        let at = self.results.selected_row().map_or(-1, |row| row.index());
        let Some(row) = self.results.row_at_index((at + by).max(0)) else { return };
        self.results.select_row(Some(&row));
        // Into view, as it would be with the keyboard on it.
        if let Some(viewport) = self.results.parent().and_downcast::<gtk::Viewport>() {
            viewport.scroll_to(&row, None);
        }
    }

    fn choose(&self, at: usize) {
        let found = self.listed.borrow().get(at).and_then(|index| {
            let settings = self.settings.borrow();
            let setting = settings.get(*index)?;
            Some((setting.page, setting.widget.upgrade()?))
        });
        let Some((name, widget)) = found else { return };
        (self.go)(Some(name));
        if let Some(page) = self.pages.child_by_name(name) {
            show(&widget, &page);
        }
    }
}

fn result_row(setting: &Setting) -> gtk::Box {
    let column = gtk::Box::new(gtk::Orientation::Vertical, 2);
    column.set_margin_top(6);
    column.set_margin_bottom(6);
    column.set_margin_start(4);
    for (text, small) in [(&setting.title, false), (&setting.place, true)] {
        let label = gtk::Label::new(Some(text));
        label.set_xalign(0.0);
        label.set_wrap(true);
        label.set_wrap_mode(gtk::pango::WrapMode::WordChar);
        label.set_lines(2);
        label.set_ellipsize(gtk::pango::EllipsizeMode::End);
        if small {
            label.add_css_class("caption");
            label.add_css_class("dim-label");
        }
        column.append(&label);
    }
    column
}

#[cfg(test)]
mod tests {
    use super::*;

    fn setting(title: &str, description: &str, group: &str, page: &str) -> Texts {
        Texts {
            title: fold(title),
            description: fold(description),
            group: fold(group),
            page: fold(page),
            ..Texts::default()
        }
    }

    fn found<'a>(settings: &'a [(&'a str, Texts)], query: &str) -> Vec<&'a str> {
        matches(settings.iter().map(|(_, texts)| texts), query).into_iter().map(|at| settings[at].0).collect()
    }

    fn some() -> Vec<(&'static str, Texts)> {
        vec![
            ("page", setting("Bitrate", "", "Connection", "Sounds")),
            ("group", setting("Volume", "", "Sounds of Discord", "Voice")),
            ("description", setting("Play", "Every sound there is", "", "Voice")),
            ("middle", setting("Ultrasound", "", "", "Voice")),
            ("start", setting("Your Own Sounds", "", "", "Voice")),
            ("first", setting("Sounds Off", "", "", "Voice")),
        ]
    }

    #[test]
    fn titles_come_first_then_descriptions_groups_and_pages() {
        assert_eq!(found(&some(), "sound"), ["first", "start", "middle", "description", "group", "page"]);
    }

    #[test]
    fn every_word_has_to_be_somewhere() {
        assert_eq!(found(&some(), "volume voice"), ["group"]);
        assert!(found(&some(), "volume camera").is_empty());
        assert!(found(&some(), "  ").is_empty() && found(&some(), "?!").is_empty());
    }

    #[test]
    fn case_accents_and_punctuation_do_not_matter() {
        let settings = [("a", setting("Café @everyone, You’re In", "", "", ""))];
        for query in ["CAFE", "café", "cafe\u{301}", "@Everyone", "youre", "you're in"] {
            assert_eq!(found(&settings, query), ["a"], "{query}");
        }
    }

    #[test]
    fn everyday_words_find_what_the_settings_call_it() {
        let settings = [
            ("volume", setting("Microphone Volume", "", "", "Voice")),
            ("test", setting("Mic Test", "", "", "Voice")),
            ("size", setting("Interface Size", "", "", "Theming")),
            ("theme", setting("Discord Theme", "", "Colors", "Theming")),
        ];
        // As typed first; also with other words around it.
        assert_eq!(found(&settings, "microphone"), ["volume", "test"]);
        assert_eq!(found(&settings, "mic volume"), ["volume"]);
        // While it is typed, too.
        for query in ["zoom", "font size", "font si", "fon"] {
            assert_eq!(found(&settings, query), ["size"], "{query}");
        }
        assert_eq!(found(&settings, "dark mode"), ["theme"]);
        assert!(found(&settings, "fo").is_empty());
    }

    #[test]
    fn synonyms_are_written_as_they_are_compared() {
        for (phrase, meanings) in SYNONYMS {
            assert_eq!(words(phrase).join(" "), phrase);
            assert!(!meanings.is_empty() && meanings.iter().all(|meaning| *meaning == fold(meaning)));
        }
    }
}
