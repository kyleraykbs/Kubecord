//! Message search: a results panel beside the chat, with the web client's
//! filters, tabs and orders.
//!
//! The search box takes words and filters typed the web client's way
//! (`from:ada has:image before:2026-01-01 cats`); the Filters dialog edits
//! the same filters with fields, and the two stay in step: the dialog writes
//! the box's text, and one parser reads it. In a server the whole server is
//! searched, as on the web; `in:` narrows it to channels.

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::time::Duration;

use gtk::glib;
use gtk::prelude::*;
use libadwaita as adw;
use libadwaita::prelude::*;

use kc_core::Snowflake;
use kc_http::search::{AuthorType, Has, Scope, SearchParams, Sort, Tab};
use kc_state::{ChannelType, Message};

use crate::shell::AppState;
use crate::widgets::{clear_box, clear_list, empty_state, first_icon, icon_button, label, paragraph};

/// The filters the box understands, by the name typed before the colon.
const KEYS: [(&str, Key); 17] = [
    ("from", Key::From),
    ("mentions", Key::Mentions),
    ("mention", Key::Mentions),
    ("has", Key::Has),
    ("in", Key::In),
    ("pinned", Key::Pinned),
    ("before", Key::Before),
    ("after", Key::After),
    ("during", Key::During),
    ("on", Key::During),
    ("authortype", Key::AuthorType),
    ("author", Key::AuthorType),
    ("linkfrom", Key::LinkFrom),
    ("link", Key::LinkFrom),
    ("filetype", Key::FileType),
    ("filename", Key::FileName),
    ("file", Key::FileName),
];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Key {
    From,
    Mentions,
    Has,
    In,
    Pinned,
    Before,
    After,
    During,
    AuthorType,
    LinkFrom,
    FileType,
    FileName,
}

impl Key {
    /// The name written back into the box.
    const fn name(self) -> &'static str {
        match self {
            Key::From => "from",
            Key::Mentions => "mentions",
            Key::Has => "has",
            Key::In => "in",
            Key::Pinned => "pinned",
            Key::Before => "before",
            Key::After => "after",
            Key::During => "during",
            Key::AuthorType => "authorType",
            Key::LinkFrom => "linkFrom",
            Key::FileType => "fileType",
            Key::FileName => "fileName",
        }
    }
}

/// Splits what was typed into its words and its `key:value` filters. Values
/// (and words) may be quoted to hold spaces. An unknown `key:` is a word.
pub(crate) fn parse_query(text: &str) -> (String, Vec<(Key, String)>) {
    let mut words: Vec<String> = Vec::new();
    let mut filters = Vec::new();
    let mut chars = text.chars().peekable();
    loop {
        while chars.peek().is_some_and(|c| c.is_whitespace()) {
            chars.next();
        }
        if chars.peek().is_none() {
            break;
        }
        // One token: quoted parts keep their spaces.
        let mut token = String::new();
        let mut quoted_value = false;
        let mut in_quotes = false;
        while let Some(&c) = chars.peek() {
            if c == '"' {
                in_quotes = !in_quotes;
                chars.next();
                if token.ends_with(':') || token.is_empty() {
                    quoted_value = true;
                }
                continue;
            }
            if c.is_whitespace() && !in_quotes {
                break;
            }
            token.push(c);
            chars.next();
        }
        let filter = token.split_once(':').and_then(|(key, value)| {
            let key = key.to_ascii_lowercase().replace('_', "");
            let key = KEYS.iter().find(|(name, _)| *name == key)?.1;
            (!value.trim().is_empty()).then(|| (key, value.trim().to_owned()))
        });
        match filter {
            Some(filter) => filters.push(filter),
            None if quoted_value && token.contains(' ') => words.push(format!("\"{token}\"")),
            None => words.push(token),
        }
    }
    (words.join(" "), filters)
}

/// A value written into the box, quoted when it holds a space.
fn quote(value: &str) -> String {
    if value.contains(char::is_whitespace) {
        format!("\"{value}\"")
    } else {
        value.to_owned()
    }
}

/// A day typed as `2026-01-31` (or with slashes), `today` or `yesterday`.
pub(crate) fn parse_day(text: &str) -> Option<glib::DateTime> {
    let text = text.trim().to_ascii_lowercase();
    let today = glib::DateTime::now_local().ok()?;
    let midnight = |date: &glib::DateTime| {
        glib::DateTime::from_local(date.year(), date.month(), date.day_of_month(), 0, 0, 0.0).ok()
    };
    match text.as_str() {
        "today" => return midnight(&today),
        "yesterday" => return midnight(&today.add_days(-1).ok()?),
        _ => {}
    }
    let parts: Vec<&str> = text.split(['-', '/', '.']).collect();
    let [year, month, day] = parts.as_slice() else {
        return None;
    };
    glib::DateTime::from_local(year.parse().ok()?, month.parse().ok()?, day.parse().ok()?, 0, 0, 0.0).ok()
}

/// The snowflake for a moment (the lowest id a message then could have).
fn snowflake_at(time: &glib::DateTime) -> Snowflake {
    const DISCORD_EPOCH_MS: i64 = 1_420_070_400_000;
    let ms = time.to_unix() * 1000;
    Snowflake(((ms - DISCORD_EPOCH_MS).max(0) as u64) << 22)
}

/// The search as chosen: what was typed, resolved (names to ids), with the
/// names kept for the chips.
#[derive(Clone, Debug, Default)]
pub(crate) struct Filters {
    pub content: String,
    /// Each filter as typed (for the box and the chips) and as sent.
    pub items: Vec<(Key, String)>,
    pub params: SearchParams,
}

impl Filters {
    /// The box's text for these filters.
    pub(crate) fn text(&self) -> String {
        let mut parts: Vec<String> = self
            .items
            .iter()
            .map(|(key, value)| format!("{}:{}", key.name(), quote(value)))
            .collect();
        if !self.content.trim().is_empty() {
            parts.push(self.content.trim().to_owned());
        }
        parts.join(" ")
    }

    pub(crate) fn is_empty(&self) -> bool {
        self.params.is_empty()
    }
}

/// Where a search runs, and the open search panel's state.
struct Run {
    scope: Scope,
    guild: Option<Snowflake>,
    filters: Filters,
    tab: Tab,
    sort: Sort,
    /// Results loaded so far and the total Discord reported.
    offset: u32,
    total: u64,
    loading: bool,
    /// Bumped by each new search, so a late page of an old one is dropped.
    generation: u64,
    /// Retries while Discord is still indexing.
    retries: u32,
}

/// The results panel, built when first needed.
pub(crate) struct SearchPanel {
    root: gtk::Box,
    title: gtk::Label,
    tabs: Vec<(Tab, gtk::ToggleButton)>,
    sort: gtk::DropDown,
    chips: gtk::FlowBox,
    list: gtk::Box,
    scroll: gtk::ScrolledWindow,
    footer: gtk::Label,
    run: RefCell<Run>,
    /// A search is open (in the DM or server it was opened in).
    active: Cell<bool>,
    /// Set while the tab and sort widgets are being set from code.
    quiet: Cell<bool>,
}

impl AppState {
    /// Whether a search is open for the DM or server on screen (it stays
    /// with the one it was opened in).
    pub(crate) fn search_open(&self) -> bool {
        let here = self.search_scope().map(|(scope, _)| scope);
        self.search
            .borrow()
            .as_ref()
            .is_some_and(|panel| panel.active.get() && Some(panel.run.borrow().scope) == here)
    }

    /// Shows the side for what is on screen: the search results where a
    /// search is open, else the member list (when `show`), keeping the
    /// chat's view in place as its width changes.
    pub(crate) fn show_member_side(self: &Rc<Self>, show: bool) {
        let search = self.search_open();
        let page = if search { "search" } else { "members" };
        let shown = search || show;
        let changes = self.split.shows_sidebar() != shown
            || (shown && self.sidebar_stack.visible_child_name().as_deref() != Some(page));
        if changes {
            self.hold_scroll_through_resize();
        }
        self.sidebar_stack.set_visible_child_name(page);
        if search {
            self.split.set_min_sidebar_width(340.0);
            self.split.set_max_sidebar_width(460.0);
            self.split.set_sidebar_width_fraction(0.32);
        } else {
            self.split.set_min_sidebar_width(220.0);
            self.split.set_max_sidebar_width(260.0);
            self.split.set_sidebar_width_fraction(0.25);
        }
        self.panes.changing_side(|| self.split.set_show_sidebar(shown));
        self.fit_search_entry();
    }

    /// The scope a search from the open channel covers: its server, or the
    /// DM itself.
    fn search_scope(&self) -> Option<(Scope, Option<Snowflake>)> {
        self.with_session(|session| {
            let channel_id = session.selected_channel?;
            let guild = session.store.read(|state| state.channels.get(&channel_id).and_then(|c| c.guild_id));
            Some(match guild {
                Some(guild) => (Scope::Guild(guild), Some(guild)),
                None => (Scope::Channel(channel_id), None),
            })
        })
        .flatten()
    }

    /// Reads the search box's text into filters, naming what could not be
    /// understood.
    pub(crate) fn resolve_search(&self, text: &str, guild: Option<Snowflake>) -> (Filters, Vec<String>) {
        let (content, typed) = parse_query(text);
        let mut filters = Filters {
            content: content.clone(),
            params: SearchParams {
                content,
                ..SearchParams::default()
            },
            ..Filters::default()
        };
        let mut problems = Vec::new();
        let channel = self.with_session(|session| session.selected_channel).flatten();
        self.with_session(|session| {
            session.store.read(|state| {
                let find_user = |name: &str| -> Option<Snowflake> {
                    let name = name.trim().trim_start_matches('@');
                    if let Ok(id) = name.parse::<u64>()
                        && id > 1 << 32
                    {
                        return Some(Snowflake(id));
                    }
                    let lower = name.to_lowercase();
                    let mut candidates: Vec<kc_state::User> = match guild {
                        Some(guild) => state.guild_member_users(guild),
                        None => Vec::new(),
                    };
                    if let Some(channel) = channel.and_then(|id| state.channels.get(&id)) {
                        candidates.extend(channel.recipients.iter().flatten().cloned());
                    }
                    candidates.extend(state.me.clone());
                    candidates.extend(state.users.values().cloned());
                    candidates
                        .iter()
                        .find(|user| {
                            user.username.to_lowercase() == lower
                                || user.global_name.as_deref().is_some_and(|n| n.to_lowercase() == lower)
                                || state.display_name(guild, user).to_lowercase() == lower
                        })
                        .map(|user| user.id)
                };
                for (key, value) in typed {
                    let mut ok = true;
                    match key {
                        Key::From | Key::Mentions => match find_user(&value) {
                            Some(id) if key == Key::From => filters.params.authors.push(id),
                            Some(id) => filters.params.mentions.push(id),
                            None => {
                                problems.push(format!("No one called “{value}” here"));
                                ok = false;
                            }
                        },
                        Key::Has => match Has::named(&value) {
                            Some(has) => filters.params.has.push(has),
                            None => {
                                problems.push(format!("“has:{value}” isn't a kind of content"));
                                ok = false;
                            }
                        },
                        Key::AuthorType => match AuthorType::named(&value) {
                            Some(kind) => filters.params.author_types.push(kind),
                            None => {
                                problems.push(format!("“{value}” isn't user, bot or webhook"));
                                ok = false;
                            }
                        },
                        Key::Pinned => match value.to_ascii_lowercase().as_str() {
                            "true" | "yes" | "1" => filters.params.pinned = Some(true),
                            "false" | "no" | "0" => filters.params.pinned = Some(false),
                            _ => {
                                problems.push(format!("“pinned:{value}” is true or false"));
                                ok = false;
                            }
                        },
                        Key::In => {
                            let name = value.trim_start_matches('#').to_lowercase();
                            let found = guild.and_then(|guild| {
                                state
                                    .channels
                                    .values()
                                    .filter(|channel| channel.guild_id == Some(guild))
                                    .find(|channel| {
                                        channel.id.to_string() == name
                                            || channel.name.as_deref().is_some_and(|n| n.to_lowercase() == name)
                                    })
                                    .map(|channel| channel.id)
                            });
                            match found {
                                Some(id) => filters.params.channels.push(id),
                                None => {
                                    problems.push(format!("No channel called “{value}” here"));
                                    ok = false;
                                }
                            }
                        }
                        Key::Before | Key::After | Key::During => match parse_day(&value) {
                            Some(day) => {
                                let next = day.add_days(1).ok();
                                match key {
                                    Key::Before => filters.params.max_id = Some(snowflake_at(&day)),
                                    Key::After => filters.params.min_id = next.as_ref().map(snowflake_at),
                                    _ => {
                                        filters.params.min_id = Some(snowflake_at(&day));
                                        filters.params.max_id = next.as_ref().map(snowflake_at);
                                    }
                                }
                            }
                            None => {
                                problems.push(format!("“{value}” isn't a date like 2026-01-31"));
                                ok = false;
                            }
                        },
                        Key::LinkFrom => filters.params.link_hostnames.push(value.trim().to_lowercase()),
                        Key::FileType => filters
                            .params
                            .extensions
                            .push(value.trim().trim_start_matches('.').to_lowercase()),
                        Key::FileName => filters.params.filenames.push(value.trim().to_owned()),
                    }
                    if ok {
                        filters.items.push((key, value));
                    }
                }
            })
        });
        (filters, problems)
    }

    /// Runs what is in the search box.
    pub(crate) fn search_from_entry(self: &Rc<Self>) {
        let text = self.search_entry.text().to_string();
        let Some((scope, guild)) = self.search_scope() else {
            return;
        };
        let (filters, problems) = self.resolve_search(&text, guild);
        if !problems.is_empty() {
            self.set_status(&problems.join("; "));
        }
        if filters.is_empty() {
            return;
        }
        self.start_search(scope, guild, filters);
    }

    /// Opens the panel on a new search.
    fn start_search(self: &Rc<Self>, scope: Scope, guild: Option<Snowflake>, filters: Filters) {
        let panel = self.search_panel();
        {
            let mut run = panel.run.borrow_mut();
            run.scope = scope;
            run.guild = guild;
            run.filters = filters;
            run.tab = Tab::Messages;
        }
        panel.quiet.set(true);
        for (tab, button) in &panel.tabs {
            button.set_active(*tab == Tab::Messages);
        }
        panel.quiet.set(false);
        panel.active.set(true);
        self.show_member_side(true);
        self.rerun_search();
    }

    /// The demo: `text` searched, answered with `messages` (no network).
    pub(crate) fn demo_search(self: &Rc<Self>, text: &str, messages: Vec<Message>) {
        let Some((scope, guild)) = self.search_scope() else {
            return;
        };
        let (filters, problems) = self.resolve_search(text, guild);
        eprintln!("demo: search {:?} -> {} problems {problems:?}", filters.text(), filters.params.path(scope, Tab::Messages, Sort::Newest, 0, false));
        self.search_entry.set_text(&filters.text());
        let panel = self.search_panel();
        {
            let mut run = panel.run.borrow_mut();
            run.scope = scope;
            run.guild = guild;
            run.filters = filters;
            run.total = messages.len() as u64;
            run.offset = messages.len() as u32;
        }
        panel.active.set(true);
        self.show_member_side(true);
        self.render_chips(&panel);
        panel.title.set_label(&format!("{} Results", messages.len()));
        self.append_results(&panel, messages);
        panel.footer.set_label("That's everything.");
    }

    /// Opens the panel as the search box takes focus: on what the box
    /// already holds, or on the filters to start from.
    pub(crate) fn open_search_from_focus(self: &Rc<Self>) {
        if self.search_open() {
            return;
        }
        let Some((scope, guild)) = self.search_scope() else {
            return;
        };
        let text = self.search_entry.text().to_string();
        let (filters, _) = self.resolve_search(&text, guild);
        self.start_search(scope, guild, filters);
    }

    /// The empty panel: each filter, to add to the box with a click.
    fn show_filter_hints(self: &Rc<Self>, panel: &Rc<SearchPanel>) {
        let guild = matches!(panel.run.borrow().scope, Scope::Guild(_));
        let hints: Vec<(&str, &str)> = [
            ("from:", "a person"),
            ("mentions:", "a person"),
            ("has:", "link, embed, file, image, video, sound, sticker, poll or forward"),
            ("in:", "a channel"),
            ("before:", "a date, like 2026-01-31"),
            ("during:", "a date, today or yesterday"),
            ("after:", "a date"),
            ("pinned:", "true or false"),
            ("authorType:", "user, bot or webhook"),
            ("linkFrom:", "a website, like youtube.com"),
            ("fileType:", "an extension, like pdf"),
            ("fileName:", "part of a file's name"),
        ]
        .into_iter()
        .filter(|(key, _)| guild || *key != "in:")
        .collect();
        panel.list.append(&paragraph("Search for words, or add a filter:", &["dim-label", "caption"]));
        let rows = gtk::ListBox::new();
        rows.add_css_class("boxed-list");
        rows.set_selection_mode(gtk::SelectionMode::None);
        for (key, what) in hints {
            let row = adw::ActionRow::new();
            row.set_title(key);
            row.set_subtitle(what);
            row.set_activatable(true);
            let app = self.clone();
            let key = key.to_owned();
            row.connect_activated(move |_| {
                let mut text = app.search_entry.text().to_string();
                if !text.is_empty() && !text.ends_with(' ') {
                    text.push(' ');
                }
                text.push_str(&key);
                app.search_entry.set_text(&text);
                app.search_entry.grab_focus();
                app.search_entry.set_position(-1);
            });
            rows.append(&row);
        }
        panel.list.append(&rows);
        let filters = gtk::Button::with_label("More Filters…");
        filters.add_css_class("flat");
        filters.set_halign(gtk::Align::Start);
        let app = self.clone();
        filters.connect_clicked(move |_| app.show_search_filters());
        panel.list.append(&filters);
    }

    /// Closes the panel; the member list comes back.
    pub(crate) fn close_search(self: &Rc<Self>) {
        if let Some(panel) = self.search.borrow().as_ref() {
            panel.run.borrow_mut().generation += 1;
            panel.active.set(false);
        }
        self.render_members();
    }

    /// Searches again from the first page (new filters, tab or order).
    fn rerun_search(self: &Rc<Self>) {
        let panel = self.search_panel();
        {
            let mut run = panel.run.borrow_mut();
            run.offset = 0;
            run.total = 0;
            run.retries = 0;
            run.generation += 1;
        }
        clear_box(&panel.list);
        panel.scroll.vadjustment().set_value(0.0);
        self.render_chips(&panel);
        if panel.run.borrow().filters.is_empty() {
            panel.title.set_label("Search");
            panel.footer.set_label("");
            self.show_filter_hints(&panel);
            return;
        }
        panel.title.set_label("Searching…");
        self.fetch_search_page(&panel);
    }

    /// Fetches the page at the current offset.
    fn fetch_search_page(self: &Rc<Self>, panel: &Rc<SearchPanel>) {
        let Some((_, http, _)) = self.active() else {
            return;
        };
        let (scope, params, tab, sort, offset, generation) = {
            let mut run = panel.run.borrow_mut();
            run.loading = true;
            (run.scope, run.filters.params.clone(), run.tab, run.sort, run.offset, run.generation)
        };
        panel.footer.set_label("");
        // Taken away by the answer, or with the list by another search.
        let loading = crate::widgets::list_loader();
        panel.list.append(&loading);
        let panel = panel.clone();
        crate::video_setup::spawn_local(
            self,
            async move { http.search(scope, &params, tab, sort, offset).await },
            move |app, result| {
                if panel.run.borrow().generation != generation {
                    return;
                }
                panel.run.borrow_mut().loading = false;
                if loading.parent().is_some() {
                    panel.list.remove(&loading);
                }
                match result {
                    Ok(page) if page.indexing => {
                        // Discord indexes a channel on its first search; ask
                        // again shortly.
                        let retries = {
                            let mut run = panel.run.borrow_mut();
                            run.retries += 1;
                            run.retries
                        };
                        if retries > 6 {
                            panel.title.set_label("Still Indexing");
                            panel.footer.set_label("Discord is still indexing these messages. Try again in a minute.");
                            return;
                        }
                        panel.title.set_label("Indexing…");
                        panel.footer.set_label("Discord is indexing these messages for the first time.");
                        let app = app.clone();
                        glib::timeout_add_local_once(Duration::from_secs(3), move || {
                            if panel.run.borrow().generation == generation {
                                app.fetch_search_page(&panel);
                            }
                        });
                    }
                    Ok(page) => {
                        let (offset, total) = {
                            let mut run = panel.run.borrow_mut();
                            run.total = page.total;
                            run.offset += page.messages.len() as u32;
                            (run.offset, run.total)
                        };
                        panel.title.set_label(&match total {
                            0 => "No Results".to_owned(),
                            1 => "1 Result".to_owned(),
                            total => format!("{total} Results"),
                        });
                        if total == 0 {
                            panel.list.append(&empty_state(
                                "edit-find-symbolic",
                                "No Results",
                                "Nothing matches. Try fewer filters or other words.",
                            ));
                        }
                        app.append_results(&panel, page.messages);
                        let more = u64::from(offset) < total && offset > 0;
                        panel.footer.set_label(if more { "" } else if total > 0 { "That's everything." } else { "" });
                    }
                    Err(error) => {
                        panel.title.set_label("Search Failed");
                        panel.footer.set_label(&error.to_string());
                    }
                }
            },
        );
    }

    /// Loads the next page when the results are scrolled to their end.
    fn search_load_more(self: &Rc<Self>) {
        let Some(panel) = self.search.borrow().clone() else {
            return;
        };
        let more = {
            let run = panel.run.borrow();
            !run.loading && run.offset > 0 && u64::from(run.offset) < run.total
        };
        if more {
            self.fetch_search_page(&panel);
        }
    }

    /// A card for each result: where it was said, the message, and a click
    /// jumps to it.
    fn append_results(self: &Rc<Self>, panel: &Rc<SearchPanel>, messages: Vec<Message>) {
        let Some((_, _, store)) = self.active() else {
            return;
        };
        let show_channel = matches!(panel.run.borrow().scope, Scope::Guild(_));
        store.read(|state| {
            for message in &messages {
                let guild = state.channels.get(&message.channel_id).and_then(|channel| channel.guild_id);
                let card = gtk::Box::new(gtk::Orientation::Vertical, 2);
                card.add_css_class("kc-search-result");
                if show_channel {
                    let name = state
                        .channels
                        .get(&message.channel_id)
                        .map(|channel| match channel.kind {
                            kind if kind.is_thread() => format!("↳ {}", channel.display_name()),
                            ChannelType::GuildVoice | ChannelType::GuildStageVoice => {
                                format!("🔊 {}", channel.display_name())
                            }
                            _ => format!("# {}", channel.display_name()),
                        })
                        .unwrap_or_else(|| "# unknown channel".to_owned());
                    card.append(&label(&name, &["caption", "dim-label", "kc-search-channel"]));
                }
                card.append(&self.message_body(message, true, guild, state));
                let click = gtk::GestureClick::new();
                let app = self.clone();
                let (channel, id) = (message.channel_id, message.id);
                click.connect_released(move |gesture, _, _, _| {
                    gesture.set_state(gtk::EventSequenceState::Claimed);
                    app.jump_to_result(channel, id);
                });
                card.add_controller(click);
                card.set_cursor_from_name(Some("pointer"));
                panel.list.append(&card);
            }
        });
    }

    /// Opens a result's channel (when another) and jumps to it.
    pub(crate) fn jump_to_result(self: &Rc<Self>, channel_id: Snowflake, message_id: Snowflake) {
        let open = self.with_session(|session| session.selected_channel).flatten();
        if open == Some(channel_id) {
            self.jump_or_fetch(channel_id, message_id);
            return;
        }
        let Some((_, _, store)) = self.active() else {
            return;
        };
        let Some(channel) = store.read(|state| state.channels.get(&channel_id).cloned()) else {
            self.set_status("That channel isn't available.");
            return;
        };
        self.open_channel(channel);
        self.jump_when_ready(channel_id, message_id);
    }

    /// The chips for the filters in force; each removes its filter.
    fn render_chips(self: &Rc<Self>, panel: &Rc<SearchPanel>) {
        while let Some(child) = panel.chips.first_child() {
            panel.chips.remove(&child);
        }
        let filters = panel.run.borrow().filters.clone();
        let mut chips: Vec<(String, Option<usize>)> = filters
            .items
            .iter()
            .enumerate()
            .map(|(index, (key, value))| (format!("{}: {value}", key.name()), Some(index)))
            .collect();
        if !filters.content.trim().is_empty() {
            chips.push((format!("“{}”", filters.content.trim()), None));
        }
        for (text, index) in chips {
            let chip = gtk::Box::new(gtk::Orientation::Horizontal, 2);
            chip.add_css_class("kc-search-chip");
            // As wide as its text: the flow box gives each child a whole
            // column otherwise.
            chip.set_halign(gtk::Align::Start);
            chip.set_hexpand(false);
            let text_label = label(&text, &["caption"]);
            text_label.set_ellipsize(gtk::pango::EllipsizeMode::End);
            text_label.set_max_width_chars(28);
            chip.append(&text_label);
            let remove = icon_button("window-close-symbolic", "Remove");
            remove.add_css_class("flat");
            remove.add_css_class("circular");
            let app = self.clone();
            remove.connect_clicked(move |_| app.remove_search_filter(index));
            chip.append(&remove);
            panel.chips.append(&chip);
        }
        panel.chips.set_visible(panel.chips.first_child().is_some());
    }

    /// Removes one filter (`None`: the words) and searches again.
    fn remove_search_filter(self: &Rc<Self>, index: Option<usize>) {
        let Some(panel) = self.search.borrow().clone() else {
            return;
        };
        let (mut filters, guild) = {
            let run = panel.run.borrow();
            (run.filters.clone(), run.guild)
        };
        match index {
            Some(index) if index < filters.items.len() => {
                filters.items.remove(index);
            }
            Some(_) => return,
            None => filters.content.clear(),
        }
        self.apply_search_text(&filters.text(), guild);
    }

    /// Writes `text` into the box and searches it (from the chips and the
    /// Filters dialog, so the box always shows the search).
    fn apply_search_text(self: &Rc<Self>, text: &str, guild: Option<Snowflake>) -> Vec<String> {
        let (filters, problems) = self.resolve_search(text, guild);
        if !problems.is_empty() {
            return problems;
        }
        self.search_entry.set_text(&filters.text());
        let panel = self.search_panel();
        panel.run.borrow_mut().filters = filters;
        self.rerun_search();
        Vec::new()
    }

    /// The panel, built on first use.
    fn search_panel(self: &Rc<Self>) -> Rc<SearchPanel> {
        if let Some(panel) = self.search.borrow().as_ref() {
            return panel.clone();
        }
        let panel = Rc::new(build_panel());
        self.sidebar_stack.add_named(&panel.root, Some("search"));
        self.connect_panel(&panel);
        *self.search.borrow_mut() = Some(panel.clone());
        panel
    }

    fn connect_panel(self: &Rc<Self>, panel: &Rc<SearchPanel>) {
        for (tab, button) in &panel.tabs {
            let app = self.clone();
            let weak = Rc::downgrade(panel);
            let tab = *tab;
            button.connect_toggled(move |button| {
                let Some(panel) = weak.upgrade() else { return };
                if panel.quiet.get() || !button.is_active() {
                    return;
                }
                panel.run.borrow_mut().tab = tab;
                app.rerun_search();
            });
        }
        let app = self.clone();
        let weak = Rc::downgrade(panel);
        panel.sort.connect_selected_notify(move |dropdown| {
            let Some(panel) = weak.upgrade() else { return };
            if panel.quiet.get() {
                return;
            }
            panel.run.borrow_mut().sort = Sort::ALL[(dropdown.selected() as usize).min(Sort::ALL.len() - 1)];
            app.rerun_search();
        });
        let app = self.clone();
        panel.scroll.connect_edge_reached(move |_, edge| {
            if edge == gtk::PositionType::Bottom {
                app.search_load_more();
            }
        });
        // The header's buttons.
        if let Some(header) = panel.root.first_child().and_downcast::<gtk::Box>() {
            let mut child = header.first_child();
            while let Some(widget) = child {
                if let Some(button) = widget.downcast_ref::<gtk::Button>() {
                    let app = self.clone();
                    match button.widget_name().as_str() {
                        "close" => {
                            button.connect_clicked(move |_| app.close_search());
                        }
                        "filters" => {
                            button.connect_clicked(move |_| app.show_search_filters());
                        }
                        _ => {}
                    }
                }
                child = widget.next_sibling();
            }
        }
    }

    /// Opens the Filters dialog (from the panel or the search box's menu).
    pub(crate) fn show_search_filters(self: &Rc<Self>) {
        let Some((scope, guild)) = self.search_scope() else {
            return;
        };
        let current = {
            let text = self.search_entry.text().to_string();
            self.resolve_search(&text, guild).0
        };
        let values = |wanted: Key| -> String {
            current
                .items
                .iter()
                .filter(|(key, _)| *key == wanted)
                .map(|(_, value)| value.clone())
                .collect::<Vec<_>>()
                .join(", ")
        };

        let dialog = adw::Dialog::new();
        dialog.set_title("Filters");
        dialog.set_content_width(440);
        dialog.set_content_height(640);
        let page = adw::PreferencesPage::new();

        let entry_group = |title: &str, description: &str, row_title: &str, value: String| {
            let group = adw::PreferencesGroup::new();
            group.set_title(title);
            group.set_description(Some(description));
            let row = adw::EntryRow::new();
            row.set_title(row_title);
            row.set_text(&value);
            group.add(&row);
            (group, row)
        };

        let (from_group, from) =
            entry_group("From", "Sent by any of these people.", "Names, separated by commas", values(Key::From));
        page.add(&from_group);

        let has_group = adw::PreferencesGroup::new();
        has_group.set_title("Has");
        has_group.set_description(Some("Includes any of these kinds of content."));
        let has_flow = gtk::FlowBox::new();
        has_flow.set_selection_mode(gtk::SelectionMode::None);
        has_flow.set_max_children_per_line(5);
        has_flow.set_column_spacing(6);
        has_flow.set_row_spacing(6);
        let mut has_buttons = Vec::new();
        for has in Has::ALL {
            let button = gtk::ToggleButton::with_label(has.label());
            button.set_active(current.params.has.contains(&has));
            has_flow.append(&button);
            has_buttons.push((has, button));
        }
        has_group.add(&has_flow);
        page.add(&has_group);

        let (mentions_group, mentions) = entry_group(
            "Mentions",
            "Mentions any of these people.",
            "Names, separated by commas",
            values(Key::Mentions),
        );
        page.add(&mentions_group);

        let date_group = adw::PreferencesGroup::new();
        date_group.set_title("Date");
        date_group.set_description(Some("When the message was sent: 2026-01-31, today or yesterday."));
        let date_row = |title: &str, key: Key| {
            let row = adw::EntryRow::new();
            row.set_title(title);
            row.set_text(&values(key));
            date_group.add(&row);
            row
        };
        let before = date_row("Before", Key::Before);
        let during = date_row("On", Key::During);
        let after = date_row("After", Key::After);
        page.add(&date_group);

        let author_group = adw::PreferencesGroup::new();
        author_group.set_title("Author Type");
        author_group.set_description(Some("Sent by any of these kinds of author."));
        let author_box = gtk::Box::new(gtk::Orientation::Horizontal, 6);
        let mut author_buttons = Vec::new();
        for kind in AuthorType::ALL {
            let button = gtk::ToggleButton::with_label(kind.label());
            button.set_active(current.params.author_types.contains(&kind));
            author_box.append(&button);
            author_buttons.push((kind, button));
        }
        author_group.add(&author_box);
        page.add(&author_group);

        let pinned_group = adw::PreferencesGroup::new();
        pinned_group.set_title("Pinned");
        let pinned = adw::ComboRow::new();
        pinned.set_title("Pinned or not");
        pinned.set_model(Some(&gtk::StringList::new(&["Either", "Pinned", "Not pinned"])));
        pinned.set_selected(match current.params.pinned {
            None => 0,
            Some(true) => 1,
            Some(false) => 2,
        });
        pinned_group.add(&pinned);
        page.add(&pinned_group);

        let channels = matches!(scope, Scope::Guild(_)).then(|| {
            let (group, row) = entry_group(
                "In",
                "In any of these channels (the whole server when empty).",
                "Channel names, separated by commas",
                values(Key::In),
            );
            page.add(&group);
            row
        });

        let more = adw::PreferencesGroup::new();
        more.set_title("Links and Files");
        let more_row = |title: &str, key: Key| {
            let row = adw::EntryRow::new();
            row.set_title(title);
            row.set_text(&values(key));
            more.add(&row);
            row
        };
        let link_from = more_row("Links to (example.com)", Key::LinkFrom);
        let file_type = more_row("File type (pdf, png)", Key::FileType);
        let file_name = more_row("File name contains", Key::FileName);
        page.add(&more);

        let problems = gtk::Label::new(None);
        problems.add_css_class("error");
        problems.set_wrap(true);
        problems.set_xalign(0.0);
        problems.set_visible(false);
        problems.set_margin_start(12);
        problems.set_margin_end(12);

        let clear = gtk::Button::with_label("Clear Filters");
        clear.add_css_class("flat");
        let cancel = gtk::Button::with_label("Cancel");
        let apply = gtk::Button::with_label("Apply Filters");
        apply.add_css_class("suggested-action");
        let buttons = gtk::Box::new(gtk::Orientation::Horizontal, 8);
        buttons.set_margin_top(8);
        buttons.set_margin_bottom(12);
        buttons.set_margin_start(12);
        buttons.set_margin_end(12);
        clear.set_hexpand(true);
        clear.set_halign(gtk::Align::Start);
        buttons.append(&clear);
        buttons.append(&cancel);
        buttons.append(&apply);
        let bottom = gtk::Box::new(gtk::Orientation::Vertical, 4);
        bottom.append(&problems);
        bottom.append(&buttons);

        let view = adw::ToolbarView::new();
        view.add_top_bar(&adw::HeaderBar::new());
        view.set_content(Some(&page));
        view.add_bottom_bar(&bottom);
        dialog.set_child(Some(&view));

        let target = dialog.clone();
        cancel.connect_clicked(move |_| {
            target.close();
        });
        {
            let rows: Vec<adw::EntryRow> = [&from, &mentions, &before, &during, &after, &link_from, &file_type, &file_name]
                .into_iter()
                .cloned()
                .chain(channels.clone())
                .collect();
            let has_buttons = has_buttons.clone();
            let author_buttons = author_buttons.clone();
            let pinned = pinned.clone();
            clear.connect_clicked(move |_| {
                for row in &rows {
                    row.set_text("");
                }
                for (_, button) in &has_buttons {
                    button.set_active(false);
                }
                for (_, button) in &author_buttons {
                    button.set_active(false);
                }
                pinned.set_selected(0);
            });
        }
        let app = self.clone();
        let target = dialog.clone();
        let content = current.content.clone();
        apply.connect_clicked(move |_| {
            let mut parts: Vec<String> = Vec::new();
            let mut add = |key: Key, row: &adw::EntryRow| {
                for value in row.text().split(',').map(str::trim).filter(|value| !value.is_empty()) {
                    parts.push(format!("{}:{}", key.name(), quote(value)));
                }
            };
            add(Key::From, &from);
            add(Key::Mentions, &mentions);
            add(Key::Before, &before);
            add(Key::During, &during);
            add(Key::After, &after);
            if let Some(row) = &channels {
                add(Key::In, row);
            }
            add(Key::LinkFrom, &link_from);
            add(Key::FileType, &file_type);
            add(Key::FileName, &file_name);
            for (has, button) in &has_buttons {
                if button.is_active() {
                    parts.push(format!("has:{}", has.label().to_lowercase()));
                }
            }
            for (kind, button) in &author_buttons {
                if button.is_active() {
                    parts.push(format!("authorType:{}", kind.value()));
                }
            }
            match pinned.selected() {
                1 => parts.push("pinned:true".to_owned()),
                2 => parts.push("pinned:false".to_owned()),
                _ => {}
            }
            if !content.trim().is_empty() {
                parts.push(content.trim().to_owned());
            }
            let text = parts.join(" ");
            let (filters, found) = app.resolve_search(&text, guild);
            if !found.is_empty() {
                problems.set_label(&found.join("\n"));
                problems.set_visible(true);
                return;
            }
            target.close();
            app.search_entry.set_text(&filters.text());
            if filters.is_empty() {
                app.close_search();
                return;
            }
            app.start_search(scope, guild, filters);
        });
        dialog.present(Some(&self.window));
    }
}

fn build_panel() -> SearchPanel {
    let root = gtk::Box::new(gtk::Orientation::Vertical, 6);
    root.add_css_class("kc-search-panel");
    // The side pane's own background (as the member list has).
    root.add_css_class("kc-pane-members");

    let header = gtk::Box::new(gtk::Orientation::Horizontal, 4);
    header.set_margin_top(8);
    header.set_margin_start(12);
    header.set_margin_end(6);
    let title = gtk::Label::new(Some("Search"));
    title.add_css_class("heading");
    title.set_xalign(0.0);
    title.set_hexpand(true);
    header.append(&title);
    let labels: Vec<&str> = Sort::ALL.iter().map(|sort| sort.label()).collect();
    let sort = gtk::DropDown::from_strings(&labels);
    sort.set_tooltip_text(Some("Order"));
    sort.set_valign(gtk::Align::Center);
    sort.add_css_class("flat");
    header.append(&sort);
    let filters = icon_button(
        first_icon(&["funnel-symbolic", "filter-symbolic", "view-more-horizontal-symbolic", "view-more-symbolic"]),
        "Filters",
    );
    filters.set_widget_name("filters");
    filters.add_css_class("flat");
    header.append(&filters);
    let close = icon_button("window-close-symbolic", "Close Search");
    close.set_widget_name("close");
    close.add_css_class("flat");
    header.append(&close);
    root.append(&header);

    let chips = gtk::FlowBox::new();
    chips.set_selection_mode(gtk::SelectionMode::None);
    chips.set_max_children_per_line(6);
    chips.set_homogeneous(false);
    chips.set_column_spacing(4);
    chips.set_row_spacing(4);
    chips.set_margin_start(10);
    chips.set_margin_end(10);
    chips.set_visible(false);
    root.append(&chips);

    let tab_box = gtk::Box::new(gtk::Orientation::Horizontal, 0);
    tab_box.add_css_class("linked");
    tab_box.set_margin_start(10);
    tab_box.set_margin_end(10);
    let mut tabs = Vec::new();
    let mut first: Option<gtk::ToggleButton> = None;
    for tab in Tab::ALL {
        let button = gtk::ToggleButton::with_label(tab.label());
        button.add_css_class("caption");
        button.set_hexpand(true);
        if let Some(text) = button.child().and_downcast::<gtk::Label>() {
            text.set_ellipsize(gtk::pango::EllipsizeMode::End);
        }
        if let Some(first) = &first {
            button.set_group(Some(first));
        } else {
            first = Some(button.clone());
        }
        tab_box.append(&button);
        tabs.push((tab, button));
    }
    if let Some(first) = &first {
        first.set_active(true);
    }
    root.append(&tab_box);

    let list = gtk::Box::new(gtk::Orientation::Vertical, 6);
    list.set_margin_start(8);
    list.set_margin_end(8);
    list.set_margin_bottom(8);
    let footer = gtk::Label::new(None);
    footer.add_css_class("caption");
    footer.add_css_class("dim-label");
    footer.set_wrap(true);
    footer.set_margin_bottom(12);
    let column = gtk::Box::new(gtk::Orientation::Vertical, 6);
    column.append(&list);
    column.append(&footer);
    let scroll = gtk::ScrolledWindow::new();
    crate::smooth_scroll::attach(&scroll);
    scroll.set_policy(gtk::PolicyType::Never, gtk::PolicyType::Automatic);
    scroll.set_vexpand(true);
    scroll.set_child(Some(&column));
    root.append(&scroll);

    SearchPanel {
        root,
        title,
        tabs,
        sort,
        chips,
        list,
        scroll,
        footer,
        run: RefCell::new(Run {
            scope: Scope::Channel(Snowflake(0)),
            guild: None,
            filters: Filters::default(),
            tab: Tab::Messages,
            sort: Sort::Newest,
            offset: 0,
            total: 0,
            loading: false,
            generation: 0,
            retries: 0,
        }),
        quiet: Cell::new(false),
        active: Cell::new(false),
    }
}


// -- autocomplete -------------------------------------------------------------

/// The word being typed at `cursor` (a character index): where it starts
/// and its text.
pub(crate) fn token_at(text: &str, cursor: usize) -> (usize, String) {
    let before: Vec<char> = text.chars().take(cursor).collect();
    let mut start = before.len();
    let mut quotes = before.iter().filter(|c| **c == '"').count() % 2 == 1;
    while start > 0 {
        let c = before[start - 1];
        if c == '"' {
            quotes = !quotes;
        } else if c.is_whitespace() && !quotes {
            break;
        }
        start -= 1;
    }
    (start, before[start..].iter().collect())
}

/// The filter names starting with `typed` (`fr` → `from:`).
pub(crate) fn key_suggestions(typed: &str, guild: bool) -> Vec<(String, String)> {
    let typed = typed.to_lowercase();
    let all: [(Key, &str); 12] = [
        (Key::From, "a person"),
        (Key::Mentions, "a person"),
        (Key::Has, "link, image, video, file, …"),
        (Key::In, "a channel"),
        (Key::Before, "a date"),
        (Key::During, "a date"),
        (Key::After, "a date"),
        (Key::Pinned, "true or false"),
        (Key::AuthorType, "user, bot or webhook"),
        (Key::LinkFrom, "a website"),
        (Key::FileType, "an extension"),
        (Key::FileName, "part of a file's name"),
    ];
    all.into_iter()
        .filter(|(key, _)| guild || *key != Key::In)
        .filter(|(key, _)| key.name().to_lowercase().starts_with(&typed) && !typed.is_empty())
        .map(|(key, what)| (format!("{}:", key.name()), what.to_owned()))
        .collect()
}

/// What the dropdown offers: text shown, its detail, and the word it
/// becomes (a value ends with a space, a filter name with its colon).
type Suggestion = (String, String, String);

struct Completion {
    popover: gtk::Popover,
    list: gtk::ListBox,
    /// Whether the pointer is on the list.
    pointer: gtk::EventControllerMotion,
    items: RefCell<Vec<Suggestion>>,
    /// Where the word being completed starts (a character index).
    start: Cell<usize>,
    /// Set while the box's text is changed from here.
    quiet: Cell<bool>,
}

thread_local! {
    static COMPLETION: RefCell<Option<Rc<Completion>>> = const { RefCell::new(None) };
}

impl AppState {
    fn completion(self: &Rc<Self>) -> Rc<Completion> {
        if let Some(completion) = COMPLETION.with_borrow(Clone::clone) {
            return completion;
        }
        let list = gtk::ListBox::new();
        list.set_selection_mode(gtk::SelectionMode::Browse);
        list.add_css_class("navigation-sidebar");
        let popover = gtk::Popover::new();
        popover.set_child(Some(&list));
        popover.set_autohide(false);
        popover.set_can_focus(false);
        popover.set_has_arrow(false);
        popover.set_position(gtk::PositionType::Bottom);
        popover.set_halign(gtk::Align::Start);
        // On the box around the entry: a GtkSearchEntry claims every press
        // that passes through it, those on a popover of its own too, and the
        // list never saw a click.
        let around = self.search_entry.parent().unwrap_or_else(|| self.search_entry.clone().upcast());
        popover.set_parent(&around);
        // Kept open for a click that never came.
        let pointer = gtk::EventControllerMotion::new();
        let (entry, shown) = (self.search_entry.downgrade(), popover.downgrade());
        pointer.connect_leave(move |_| {
            if let (Some(entry), Some(shown)) = (entry.upgrade(), shown.upgrade())
                && !entry.state_flags().contains(gtk::StateFlags::FOCUS_WITHIN)
            {
                shown.popdown();
            }
        });
        popover.add_controller(pointer.clone());
        let completion = Rc::new(Completion {
            popover,
            list,
            pointer,
            items: RefCell::new(Vec::new()),
            start: Cell::new(0),
            quiet: Cell::new(false),
        });
        let app = self.clone();
        completion.list.connect_row_activated(move |_, row| {
            app.accept_search_completion(row.index().max(0) as usize);
        });
        COMPLETION.with_borrow_mut(|slot| *slot = Some(completion.clone()));
        completion
    }

    /// Wires the search box's autocomplete.
    pub(crate) fn connect_search_completion(self: &Rc<Self>) {
        // After the change has settled: during it, the cursor has not moved
        // past what was typed yet.
        let queued = Rc::new(Cell::new(false));
        let queue = {
            let app = self.clone();
            move || {
                if queued.replace(true) {
                    return;
                }
                let app = app.clone();
                let queued = queued.clone();
                glib::idle_add_local_once(move || {
                    queued.set(false);
                    app.update_search_completion();
                });
            }
        };
        let on_change = queue.clone();
        self.search_entry.connect_changed(move |_| on_change());
        self.search_entry.connect_notify_local(Some("cursor-position"), move |_, _| queue());
        let keys = gtk::EventControllerKey::new();
        keys.set_propagation_phase(gtk::PropagationPhase::Capture);
        let app = self.clone();
        keys.connect_key_pressed(move |_, key, _, _| {
            use gtk::gdk::Key;
            let completion = app.completion();
            if !completion.popover.is_visible() {
                return glib::Propagation::Proceed;
            }
            let count = completion.items.borrow().len() as i32;
            let selected = completion.list.selected_row().map_or(-1, |row| row.index());
            match key {
                Key::Down | Key::Up => {
                    let step = if key == Key::Down { 1 } else { -1 };
                    let next = (selected + step).rem_euclid(count.max(1));
                    if let Some(row) = completion.list.row_at_index(next) {
                        completion.list.select_row(Some(&row));
                    }
                    glib::Propagation::Stop
                }
                Key::Tab | Key::Return | Key::KP_Enter => {
                    app.accept_search_completion(selected.max(0) as usize);
                    glib::Propagation::Stop
                }
                Key::Escape => {
                    completion.popover.popdown();
                    glib::Propagation::Stop
                }
                _ => glib::Propagation::Proceed,
            }
        });
        self.search_entry.add_controller(keys);
        let focus = gtk::EventControllerFocus::new();
        focus.connect_leave(|_| {
            // On Windows a press on the list takes the focus from the box
            // before it reaches the list, which must still be there for it.
            if let Some(completion) = COMPLETION.with_borrow(Clone::clone)
                && !completion.pointer.contains_pointer()
            {
                completion.popover.popdown();
            }
        });
        self.search_entry.add_controller(focus);
    }

    /// Offers completions for the word at the cursor.
    fn update_search_completion(self: &Rc<Self>) {
        let completion = self.completion();
        if completion.quiet.get() {
            return;
        }
        let text = self.search_entry.text().to_string();
        let cursor = (self.search_entry.position().max(0) as usize).min(text.chars().count());
        let (start, token) = token_at(&text, cursor);
        let guild = self.search_scope().and_then(|(_, guild)| guild);
        let items: Vec<Suggestion> = match token.split_once(':') {
            None => key_suggestions(&token, guild.is_some())
                .into_iter()
                .map(|(key, what)| (key.clone(), what, key))
                .collect(),
            Some((key, partial)) => {
                let key = key.to_ascii_lowercase().replace('_', "");
                match KEYS.iter().find(|(name, _)| *name == key) {
                    Some((_, key)) => self.search_value_suggestions(*key, partial.trim_matches('"'), guild),
                    None => Vec::new(),
                }
            }
        };
        // Nothing to add to what is already typed.
        let useful = items.iter().any(|(_, _, word)| word.trim_end() != token);
        if items.is_empty() || !useful {
            completion.popover.popdown();
            return;
        }
        completion.start.set(start);
        clear_list(&completion.list);
        for (shown, detail, _) in &items {
            let row = gtk::Box::new(gtk::Orientation::Horizontal, 10);
            row.set_margin_top(2);
            row.set_margin_bottom(2);
            let name = label(shown, &[]);
            name.set_xalign(0.0);
            row.append(&name);
            if !detail.is_empty() {
                let detail = label(detail, &["dim-label", "caption"]);
                detail.set_xalign(0.0);
                detail.set_hexpand(true);
                detail.set_ellipsize(gtk::pango::EllipsizeMode::End);
                row.append(&detail);
            }
            completion.list.append(&row);
        }
        if let Some(first) = completion.list.row_at_index(0) {
            completion.list.select_row(Some(&first));
        }
        *completion.items.borrow_mut() = items;
        completion.popover.set_size_request(self.search_entry.width().max(260), -1);
        completion.popover.popup();
    }

    /// The values a filter can take that start with (or contain) `partial`.
    fn search_value_suggestions(&self, key: Key, partial: &str, guild: Option<Snowflake>) -> Vec<Suggestion> {
        let lower = partial.to_lowercase();
        let matches = |name: &str| lower.is_empty() || name.to_lowercase().contains(&lower);
        let word = |value: &str| format!("{}:{} ", key.name(), quote(value));
        let fixed = |values: &[(&str, &str)]| -> Vec<Suggestion> {
            let mut found: Vec<Suggestion> = values
                .iter()
                .filter(|(value, _)| matches(value))
                .map(|(value, detail)| (value.to_string(), detail.to_string(), word(value)))
                .collect();
            // Those starting with what was typed first.
            found.sort_by_key(|(shown, _, _)| !shown.to_lowercase().starts_with(&lower));
            found
        };
        match key {
            Key::Has => {
                let kinds: Vec<(&str, &str)> = Has::ALL
                    .iter()
                    .map(|has| (has.label(), ""))
                    .collect();
                fixed(&kinds)
                    .into_iter()
                    .map(|(shown, detail, _)| {
                        let value = shown.to_lowercase();
                        (shown, detail, word(&value))
                    })
                    .collect()
            }
            Key::AuthorType => fixed(&[("user", "a person"), ("bot", "an app"), ("webhook", "a webhook")]),
            Key::Pinned => fixed(&[("true", "pinned"), ("false", "not pinned")]),
            Key::Before | Key::After | Key::During => {
                let today = glib::DateTime::now_local()
                    .ok()
                    .and_then(|now| now.format("%Y-%m-%d").ok())
                    .map(|date| date.to_string())
                    .unwrap_or_default();
                let mut values = vec![("today", ""), ("yesterday", "")];
                if !today.is_empty() {
                    values.push((today.as_str(), "a date: year-month-day"));
                }
                fixed(&values)
            }
            Key::From | Key::Mentions => self
                .with_session(|session| {
                    session.store.read(|state| {
                        let mut users: Vec<kc_state::User> = match guild {
                            Some(guild) => state.guild_member_users(guild),
                            None => session
                                .selected_channel
                                .and_then(|id| state.channels.get(&id))
                                .and_then(|channel| channel.recipients.clone())
                                .unwrap_or_default(),
                        };
                        users.extend(state.me.clone());
                        users.sort_by_key(|user| user.username.to_lowercase());
                        users.dedup_by_key(|user| user.id);
                        let mut found: Vec<Suggestion> = users
                            .iter()
                            .filter(|user| {
                                matches(&user.username)
                                    || user.global_name.as_deref().is_some_and(matches)
                                    || matches(&state.display_name(guild, user))
                            })
                            .map(|user| {
                                let shown = state.display_name(guild, user);
                                let detail = if shown == user.username { String::new() } else { user.username.clone() };
                                (shown, detail, word(&user.username))
                            })
                            .collect();
                        // Names starting with what was typed come first.
                        found.sort_by_key(|(shown, username, _)| {
                            !(shown.to_lowercase().starts_with(&lower) || username.to_lowercase().starts_with(&lower))
                        });
                        found.truncate(8);
                        found
                    })
                })
                .unwrap_or_default(),
            Key::In => self
                .with_session(|session| {
                    session.store.read(|state| {
                        let Some(guild) = guild else { return Vec::new() };
                        let mut found: Vec<Suggestion> = state
                            .channel_tree(guild)
                            .into_iter()
                            .flat_map(|section| section.channels)
                            .filter(|channel| channel.kind.is_text())
                            .filter_map(|channel| {
                                let name = channel.name.clone()?;
                                matches(&name).then(|| (format!("# {name}"), String::new(), word(&name)))
                            })
                            .collect();
                        found.truncate(8);
                        found
                    })
                })
                .unwrap_or_default(),
            Key::LinkFrom | Key::FileType | Key::FileName => Vec::new(),
        }
    }

    /// Puts the chosen completion in place of the word being typed.
    fn accept_search_completion(self: &Rc<Self>, index: usize) {
        let completion = self.completion();
        let Some((_, _, word)) = completion.items.borrow().get(index).cloned() else {
            completion.popover.popdown();
            return;
        };
        let text = self.search_entry.text().to_string();
        let cursor = (self.search_entry.position().max(0) as usize).min(text.chars().count());
        let start = completion.start.get().min(cursor);
        let chars: Vec<char> = text.chars().collect();
        let before: String = chars[..start].iter().collect();
        let after: String = chars[cursor..].iter().collect();
        let new = format!("{before}{word}{}", after.trim_start());
        completion.quiet.set(true);
        if !self.search_entry.state_flags().contains(gtk::StateFlags::FOCUS_WITHIN) {
            self.search_entry.grab_focus();
        }
        self.search_entry.set_text(&new);
        completion.quiet.set(false);
        self.search_entry.set_position((before.chars().count() + word.chars().count()) as i32);
        completion.popover.popdown();
        // A filter name goes straight on to its values.
        if word.ends_with(':') {
            self.update_search_completion();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_box_reads_words_and_filters() {
        let (content, filters) = parse_query("from:ada has:image cats in:\"general chat\" pinned:true dogs");
        assert_eq!(content, "cats dogs");
        assert_eq!(
            filters,
            vec![
                (Key::From, "ada".to_owned()),
                (Key::Has, "image".to_owned()),
                (Key::In, "general chat".to_owned()),
                (Key::Pinned, "true".to_owned()),
            ]
        );
        // Unknown keys and empty values are words.
        let (content, filters) = parse_query("time:12 from: ok");
        assert_eq!(content, "time:12 from: ok");
        assert!(filters.is_empty());
        // Names are matched however they are cased.
        let (_, filters) = parse_query("AuthorType:bot fileName:report LinkFrom:x.com");
        assert_eq!(
            filters,
            vec![
                (Key::AuthorType, "bot".to_owned()),
                (Key::FileName, "report".to_owned()),
                (Key::LinkFrom, "x.com".to_owned()),
            ]
        );
    }

    #[test]
    fn filters_write_back_what_reads_the_same() {
        let filters = Filters {
            content: "hello there".into(),
            items: vec![(Key::From, "ada lovelace".into()), (Key::Has, "image".into())],
            ..Filters::default()
        };
        let text = filters.text();
        assert_eq!(text, "from:\"ada lovelace\" has:image hello there");
        let (content, items) = parse_query(&text);
        assert_eq!(content, "hello there");
        assert_eq!(items, filters.items);
    }

    #[test]
    fn the_word_at_the_cursor_is_completed() {
        assert_eq!(token_at("cats fr", 7), (5, "fr".to_owned()));
        assert_eq!(token_at("from:ada has:im", 15), (9, "has:im".to_owned()));
        assert_eq!(token_at("in:\"general ch", 14), (0, "in:\"general ch".to_owned()));
        assert_eq!(token_at("cats ", 5), (5, String::new()));
        let keys: Vec<String> = key_suggestions("fr", true).into_iter().map(|(key, _)| key).collect();
        assert_eq!(keys, ["from:"]);
        let keys: Vec<String> = key_suggestions("f", false).into_iter().map(|(key, _)| key).collect();
        assert_eq!(keys, ["from:", "fileType:", "fileName:"]);
        assert!(key_suggestions("i", false).is_empty(), "no in: outside a server");
        assert!(key_suggestions("", true).is_empty());
    }

    #[test]
    fn days_become_the_snowflakes_around_them() {
        let day = parse_day("2026-01-31").unwrap();
        assert_eq!((day.year(), day.month(), day.day_of_month(), day.hour()), (2026, 1, 31, 0));
        assert!(parse_day("2026/1/31").is_some());
        assert!(parse_day("today").is_some() && parse_day("yesterday").is_some());
        assert!(parse_day("someday").is_none() && parse_day("2026-13-40").is_none());
        let next = day.add_days(1).unwrap();
        assert!(snowflake_at(&next).0 - snowflake_at(&day).0 == 86_400_000 << 22);
    }
}
