//! Selecting text across several messages.
//!
//! Each message's text is its own widget (or several: code blocks are their
//! own), and GTK selects within one widget only. It also takes a drag for its
//! own as soon as that covers one letter. A gesture on the message list, which
//! sees the pointer first, takes it before that and selects from where the
//! drag began to the pointer: the rest of the first message, every message
//! between in full, and the last one up to the pointer. Near the top and
//! bottom the list scrolls on. Ctrl+C copies all of it, one message per line,
//! with the author's name where a new author starts.
//!
//! A message's text takes the button for itself as soon as it is pressed, and
//! a drag that began on it then stayed in that one text. So a press on text is
//! taken here first; one that turns out to be a click (on a link, a spoiler)
//! is given back when the button is let go, and GTK then tells the text of it
//! as if it had just been pressed. A label does nothing with that, so its links
//! are followed from here ([`follow_link`]).
//!
//! A double click selects a word and a triple click the whole message, and
//! dragging on from there goes across messages by the word or message. GTK's
//! text takes those clicks for itself at once, and then selects within that
//! one text only: they are counted and taken here before it sees them.

use std::cell::RefCell;
use std::rc::Rc;

use gtk::prelude::*;
use gtk::{gdk, glib};
use kc_core::Snowflake;

use crate::shell::AppState;

/// A point in the selection: a message (by its index in the list) and a
/// character offset in its text, which runs through all its text widgets
/// (prose and code blocks), one line break between each.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Point {
    row: usize,
    offset: usize,
    /// Whose place `row` is: rows move as older messages load.
    message: Snowflake,
}

/// What a drag selects at a time: by how often the button was clicked.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum Unit {
    #[default]
    Letter,
    Word,
    Message,
}

/// The last press: when (ms), where, and which of a row of clicks it was.
#[derive(Clone, Copy, Default)]
struct Press {
    time: u32,
    x: f64,
    y: f64,
    count: u32,
}

impl Press {
    /// The press after this one: another click of the same row, or a first.
    fn next(self, time: u32, x: f64, y: f64, within: (u32, f64)) -> Self {
        let (ms, distance) = within;
        let again = self.count > 0
            && time.wrapping_sub(self.time) <= ms
            && (x - self.x).abs() <= distance
            && (y - self.y).abs() <= distance;
        Self { time, x, y, count: if again { self.count + 1 } else { 1 } }
    }
}

#[derive(Default)]
struct Selection {
    unit: Unit,
    /// The word or message first clicked: always part of the selection.
    anchor: Option<(Point, Point)>,
    /// The list scrolls on while this drag is at its edge.
    scrolls: bool,
    /// Where the drag began (in list coordinates), and the point there.
    start: Option<(f64, f64, Point)>,
    /// There is a selection: the drag covered some text.
    across: bool,
    /// The pointer, in the scrolled view, while the drag goes on.
    pointer: Option<(f64, f64)>,
    /// The point under the pointer.
    end: Option<Point>,
    /// The text widgets given a selection, and from where to where.
    marked: Vec<(gtk::Widget, usize, usize)>,
}

thread_local! {
    static SELECTION: RefCell<Selection> = RefCell::new(Selection::default());
    static COLOR: RefCell<Option<gtk::Label>> = const { RefCell::new(None) };
    static PRESS: std::cell::Cell<Press> = std::cell::Cell::new(Press::default());
}

/// The message's text widgets (labels, text views), in order: its prose
/// and each code block.
fn texts_of(body: &gtk::Widget) -> Vec<gtk::Widget> {
    fn collect(widget: &gtk::Widget, out: &mut Vec<gtk::Widget>) {
        if widget.has_css_class("kc-message-text") {
            out.push(widget.clone());
            return;
        }
        let mut child = widget.first_child();
        while let Some(next) = child {
            collect(&next, out);
            child = next.next_sibling();
        }
    }
    let mut out = Vec::new();
    collect(body, &mut out);
    out
}

/// Where each text widget's characters start in the message's text.
fn bases(texts: &[gtk::Widget]) -> Vec<usize> {
    let mut base = 0;
    texts
        .iter()
        .map(|text| {
            let start = base;
            base += length(text) + 1;
            start
        })
        .collect()
}

/// How many characters the message's text holds.
fn total_length(texts: &[gtk::Widget]) -> usize {
    bases(texts).last().zip(texts.last()).map_or(0, |(base, text)| base + length(text))
}

/// The word around `offset` of `text`: letters and digits, or else what is
/// alike there (a gap, or one other character).
fn word_at(text: &str, offset: usize) -> (usize, usize) {
    let chars: Vec<char> = text.chars().collect();
    if chars.is_empty() {
        return (0, 0);
    }
    let word = |c: char| c.is_alphanumeric() || c == '_';
    // Between two letters under the pointer: right behind a word is the word.
    let mut at = offset.min(chars.len() - 1);
    if !word(chars[at]) && offset > 0 && word(chars[offset.min(chars.len()) - 1]) {
        at = offset.min(chars.len()) - 1;
    }
    // An apostrophe between letters is part of the word.
    let alike = |index: usize| {
        let c = chars[index];
        if word(chars[at]) {
            word(c) || (matches!(c, '\'' | '’') && index > 0 && index + 1 < chars.len() && word(chars[index - 1]) && word(chars[index + 1]))
        } else {
            chars[at].is_whitespace() && c.is_whitespace() && c != '\n'
        }
    };
    let (mut from, mut to) = (at, at + 1);
    while from > 0 && alike(from - 1) {
        from -= 1;
    }
    while to < chars.len() && alike(to) {
        to += 1;
    }
    (from, to)
}

/// All a text widget holds, a character for each place in it (an emoji's
/// picture too).
fn plain(text: &gtk::Widget) -> String {
    if let Some(label) = text.downcast_ref::<gtk::Label>() {
        label.text().to_string()
    } else if let Some(view) = text.downcast_ref::<gtk::TextView>() {
        let (start, end) = view.buffer().bounds();
        view.buffer().slice(&start, &end, true).to_string()
    } else {
        String::new()
    }
}

/// The colour of selected text, in the theme's accent. (The style manager
/// tells of the system's, which neither the user's theme nor one of ours
/// changes: a hidden label in that colour does.)
fn highlight() -> gdk::RGBA {
    accent().with_alpha(0.40)
}

pub(crate) fn accent() -> gdk::RGBA {
    let own = COLOR.with_borrow(|label| label.as_ref().map(gtk::prelude::WidgetExt::color));
    own.unwrap_or_else(|| libadwaita::StyleManager::default().accent_color_rgba())
}

/// The hidden label [`highlight`] looks at.
pub(crate) fn color_label() -> gtk::Label {
    let label = gtk::Label::new(None);
    label.add_css_class("kc-selected-color");
    label.set_visible(false);
    COLOR.set(Some(label.clone()));
    label
}

/// Which part of each text widget the message's characters `from..to` are.
fn parts(texts: Vec<gtk::Widget>, from: usize, to: usize) -> impl Iterator<Item = (gtk::Widget, usize, usize)> {
    let bases = bases(&texts);
    texts.into_iter().zip(bases).map(move |(text, base)| {
        let len = length(&text);
        (text, from.saturating_sub(base).min(len), to.saturating_sub(base).min(len))
    })
}

/// The message's characters `from..to`, a line break between its pieces.
fn text_across(texts: &[gtk::Widget], from: usize, to: usize) -> String {
    let mut out = String::new();
    for (text, base) in texts.iter().zip(bases(texts)) {
        let len = length(text);
        if to <= base || from > base + len {
            continue;
        }
        if !out.is_empty() || (from < base && base > 0) {
            out.push('\n');
        }
        out.push_str(&text_in(text, from.saturating_sub(base).min(len), to.saturating_sub(base).min(len)));
    }
    out
}

/// How many characters a text widget holds.
fn length(text: &gtk::Widget) -> usize {
    if let Some(label) = text.downcast_ref::<gtk::Label>() {
        label.text().chars().count()
    } else if let Some(view) = text.downcast_ref::<gtk::TextView>() {
        view.buffer().char_count().max(0) as usize
    } else {
        0
    }
}

/// The character offset in `text` under `(x, y)` (in `text`'s coordinates):
/// 0 above it, the end below it.
fn offset_at(text: &gtk::Widget, x: f64, y: f64) -> usize {
    if y < 0.0 {
        return 0;
    }
    if y > f64::from(text.height()) {
        return length(text);
    }
    if let Some(label) = text.downcast_ref::<gtk::Label>() {
        let layout = label.layout();
        let (dx, dy) = label.layout_offsets();
        let scale = f64::from(gtk::pango::SCALE);
        let (_, index, trailing) =
            layout.xy_to_index(((x - f64::from(dx)) * scale) as i32, ((y - f64::from(dy)) * scale) as i32);
        let label_text = label.text();
        let index = (index.max(0) as usize).min(label_text.len());
        label_text[..index].chars().count() + trailing.max(0) as usize
    } else if let Some(view) = text.downcast_ref::<gtk::TextView>() {
        let (bx, by) = view.window_to_buffer_coords(gtk::TextWindowType::Text, x as i32, y as i32);
        view.iter_at_location(bx, by)
            .map_or_else(|| length(text), |iter| iter.offset().max(0) as usize)
    } else {
        0
    }
}

/// Selects characters `from..to` of `text` (a label or text view); an empty
/// range clears it.
fn select(text: &gtk::Widget, from: usize, to: usize) {
    if let Some(label) = text.downcast_ref::<gtk::Label>() {
        // A label draws its own selection only while focused, and only one
        // widget has the focus: the range is highlighted with a background
        // over its text instead (laid on top of the label's markup).
        if from >= to {
            label.set_attributes(None);
            // It asks for its place again, which stays the same, but not to
            // be drawn: the highlight stayed until something else did.
            label.queue_draw();
            return;
        }
        let color = highlight();
        let text = label.text();
        let byte = |chars: usize| text.char_indices().nth(chars).map_or(text.len(), |(byte, _)| byte);
        let scale = |channel: f32| (channel.clamp(0.0, 1.0) * 65535.0) as u16;
        let attributes = gtk::pango::AttrList::new();
        let mut background =
            gtk::pango::AttrColor::new_background(scale(color.red()), scale(color.green()), scale(color.blue()));
        background.set_start_index(byte(from) as u32);
        background.set_end_index(byte(to) as u32);
        attributes.insert(background);
        let mut alpha = gtk::pango::AttrInt::new_background_alpha(scale(color.alpha()));
        alpha.set_start_index(byte(from) as u32);
        alpha.set_end_index(byte(to) as u32);
        attributes.insert(alpha);
        label.set_attributes(Some(&attributes));
        label.queue_draw();
    } else if let Some(view) = text.downcast_ref::<gtk::TextView>() {
        // The same highlight as a label's (its own selection is grey while
        // unfocused), as a tag over the range.
        let buffer = view.buffer();
        let tag = buffer.tag_table().lookup(SELECTED_TAG).unwrap_or_else(|| {
            let tag = gtk::TextTag::new(Some(SELECTED_TAG));
            buffer.tag_table().add(&tag);
            tag
        });
        // The theme may have changed since.
        tag.set_background_rgba(Some(&highlight()));
        let (start, end) = buffer.bounds();
        buffer.remove_tag(&tag, &start, &end);
        if from < to {
            buffer.apply_tag(&tag, &buffer.iter_at_offset(from as i32), &buffer.iter_at_offset(to as i32));
        }
    }
}

/// Clears every highlight and any selection GTK made itself in the
/// message texts under `bodies`.
fn clear_texts(bodies: &[gtk::Widget]) {
    for body in bodies {
        for text in texts_of(body) {
            unselect_native(&text);
            if let Some(label) = text.downcast_ref::<gtk::Label>() {
                if label.attributes().is_some() {
                    label.set_attributes(None);
                    label.queue_draw();
                }
            } else if let Some(view) = text.downcast_ref::<gtk::TextView>() {
                let buffer = view.buffer();
                if let Some(tag) = buffer.tag_table().lookup(SELECTED_TAG) {
                    let (start, end) = buffer.bounds();
                    let mut probe = start;
                    if probe.has_tag(&tag) || probe.forward_to_tag_toggle(Some(&tag)) {
                        buffer.remove_tag(&tag, &start, &end);
                    }
                }
            }
        }
    }
}

/// Follows the link of `label` that a click at `offset` was on, if any.
fn follow_link(label: &gtk::Label, offset: usize) {
    // The hand shows over a link only: beside one, the nearest letter may
    // still be the link's.
    if label.cursor().and_then(|cursor| cursor.name()).is_none_or(|name| name != "pointer") {
        return;
    }
    if let Some(uri) = link_near(label, offset) {
        label.emit_by_name::<bool>("activate-link", &[&uri]);
    }
}

/// The link of `label` at the letter `offset`, or that ends there.
fn link_near(label: &gtk::Label, offset: usize) -> Option<String> {
    // The link the label's text cursor is in is the only one it tells of. (A
    // click on a letter's right half is after it, which may be past the link.)
    [offset, offset.saturating_sub(1)].into_iter().find_map(|offset| {
        label.select_region(offset as i32, offset as i32);
        label.current_uri().map(Into::into)
    })
}

/// The web link under `(x, y)` of `body`, a message. (The hand shows over a
/// link only, see [`follow_link`].)
pub(crate) fn web_link_at(body: &gtk::Widget, x: f64, y: f64) -> Option<String> {
    let text = body.pick(x, y, gtk::PickFlags::DEFAULT)?;
    let at = body.compute_point(&text, &gtk::graphene::Point::new(x as f32, y as f32))?;
    let (x, y) = (at.x().into(), at.y().into());
    let uri = if let Some(label) = text.downcast_ref::<gtk::Label>() {
        label.cursor().and_then(|cursor| cursor.name()).filter(|name| name == "pointer")?;
        link_near(label, offset_at(&text, x, y))
    } else {
        crate::content::text_link_at(text.downcast_ref()?, x, y)
    };
    uri.filter(|uri| uri.starts_with("http://") || uri.starts_with("https://"))
}

/// Whether `body`, a message, has text to select.
pub(crate) fn has_text(body: &gtk::Widget) -> bool {
    total_length(&texts_of(body)) > 0
}

/// Drops GTK's own selection inside one text widget, if it has one.
fn unselect_native(text: &gtk::Widget) {
    if let Some(label) = text.downcast_ref::<gtk::Label>() {
        if label.selection_bounds().is_some() {
            label.select_region(0, 0);
        }
    } else if let Some(view) = text.downcast_ref::<gtk::TextView>() {
        let buffer = view.buffer();
        if buffer.has_selection() {
            let at = buffer.iter_at_mark(&buffer.get_insert());
            buffer.select_range(&at, &at);
        }
    }
}

/// The text view tag that highlights a selection across messages.
const SELECTED_TAG: &str = "kc-selected-across";

/// The text of characters `from..to` of `text`, emoji included.
fn text_in(text: &gtk::Widget, from: usize, to: usize) -> String {
    if let Some(label) = text.downcast_ref::<gtk::Label>() {
        label.text().chars().skip(from).take(to.saturating_sub(from)).collect()
    } else if let Some(view) = text.downcast_ref::<gtk::TextView>() {
        let buffer = view.buffer();
        crate::content::view_text(view, &buffer.iter_at_offset(from as i32), &buffer.iter_at_offset(to as i32))
    } else {
        String::new()
    }
}

impl AppState {
    /// The message under `(x, y)` (the message column's coordinates) and the offset in its
    /// text there.
    fn select_point(&self, x: f64, y: f64) -> Option<Point> {
        let list = self.messages_column.upcast_ref::<gtk::Widget>();
        let picked = list.pick(x, y, gtk::PickFlags::DEFAULT)?;
        let row = picked.ancestor(gtk::ListBoxRow::static_type())?;
        let chat = self.chat.borrow();
        let index = chat.rows.iter().position(|entry| *entry.row.upcast_ref::<gtk::Widget>() == row)?;
        let texts = texts_of(chat.rows[index].body.upcast_ref());
        if texts.is_empty() {
            return Some(Point { row: index, offset: 0, message: chat.rows[index].id });
        }
        // The last text widget that starts above the pointer (the first one
        // when it is above them all).
        let at = gtk::graphene::Point::new(x as f32, y as f32);
        let local: Vec<_> = texts.iter().map(|text| list.compute_point(text, &at)).collect();
        let piece = local.iter().rposition(|point| point.is_some_and(|point| point.y() >= 0.0)).unwrap_or(0);
        let point = local[piece]?;
        Some(Point {
            row: index,
            offset: bases(&texts)[piece] + offset_at(&texts[piece], f64::from(point.x()), f64::from(point.y())),
            message: chat.rows[index].id,
        })
    }

    /// From where to where the word or message at `point` goes.
    fn unit_at(&self, point: Point, unit: Unit) -> (Point, Point) {
        let texts = {
            let chat = self.chat.borrow();
            chat.rows.get(point.row).map(|entry| texts_of(entry.body.upcast_ref())).unwrap_or_default()
        };
        let (from, to) = match unit {
            Unit::Letter => (point.offset, point.offset),
            Unit::Message => (0, total_length(&texts)),
            Unit::Word => {
                let bases = bases(&texts);
                let piece = bases.iter().rposition(|base| *base <= point.offset).unwrap_or(0);
                texts.get(piece).map_or((point.offset, point.offset), |text| {
                    let (from, to) = word_at(&plain(text), point.offset - bases[piece]);
                    (bases[piece] + from, bases[piece] + to)
                })
            }
        };
        (Point { offset: from, ..point }, Point { offset: to, ..point })
    }

    /// The label with a message's text at a place in the message column, and
    /// the offset in it there.
    fn label_at(&self, x: f64, y: f64) -> Option<(gtk::Label, usize)> {
        let label = self.messages_column.pick(x, y, gtk::PickFlags::DEFAULT)?.downcast::<gtk::Label>().ok()?;
        if !label.has_css_class("kc-message-text") {
            return None;
        }
        let at = self.messages_column.compute_point(&label, &gtk::graphene::Point::new(x as f32, y as f32))?;
        let offset = offset_at(label.upcast_ref(), at.x().into(), at.y().into());
        Some((label, offset))
    }

    /// Whether a message's own text is at a place in the message column.
    fn on_text(&self, x: f64, y: f64) -> bool {
        std::iter::successors(self.messages_column.pick(x, y, gtk::PickFlags::DEFAULT), |widget| widget.parent())
            .take_while(|widget| !widget.is::<gtk::ListBoxRow>())
            .any(|widget| widget.has_css_class("kc-message-text"))
    }

    /// Where `point` is now, if its message is still there.
    fn placed(&self, point: Point) -> Option<Point> {
        let chat = self.chat.borrow();
        if chat.rows.get(point.row).is_some_and(|entry| entry.id == point.message) {
            return Some(point);
        }
        let row = chat.rows.iter().position(|entry| entry.id == point.message)?;
        Some(Point { row, ..point })
    }

    /// Shows the selection from `a` to `b` (either order) across the rows.
    fn show_selection(&self, a: Point, b: Point) {
        let (Some(a), Some(b)) = (self.placed(a), self.placed(b)) else { return };
        let (first, last) = if (a.row, a.offset) <= (b.row, b.offset) { (a, b) } else { (b, a) };
        let mut marked = Vec::new();
        {
            let chat = self.chat.borrow();
            for index in first.row..=last.row {
                let Some(entry) = chat.rows.get(index) else { continue };
                let texts = texts_of(entry.body.upcast_ref());
                let from = if index == first.row { first.offset } else { 0 };
                let to = if index == last.row { last.offset } else { total_length(&texts) };
                marked.extend(parts(texts, from, to));
            }
        }
        // Only what changed: each one's text is laid out again for it.
        let before = SELECTION.with_borrow_mut(|selection| std::mem::replace(&mut selection.marked, marked.clone()));
        let before: std::collections::HashMap<gtk::Widget, (usize, usize)> =
            before.into_iter().map(|(text, from, to)| (text, (from, to))).collect();
        for (text, from, to) in &marked {
            if before.get(text) != Some(&(*from, *to)) {
                select(text, *from, *to);
            }
        }
        let now: std::collections::HashSet<gtk::Widget> = marked.into_iter().map(|(text, _, _)| text).collect();
        for text in before.keys().filter(|text| !now.contains(*text)) {
            select(text, 0, 0);
        }
    }

    /// Clears a selection across messages, and any selection left inside
    /// one message's text, everywhere in the chat: rows redrawn since, or
    /// a selection GTK made itself, must not linger beside a new one.
    pub(crate) fn clear_selection(&self) {
        let marked = SELECTION.with_borrow_mut(|selection| {
            selection.across = false;
            selection.unit = Unit::Letter;
            selection.anchor = None;
            selection.start = None;
            selection.end = None;
            selection.pointer = None;
            std::mem::take(&mut selection.marked)
        });
        for (text, _, _) in marked {
            select(&text, 0, 0);
        }
        let bodies: Vec<gtk::Widget> =
            self.chat.borrow().rows.iter().map(|entry| entry.body.clone().upcast()).collect();
        clear_texts(&bodies);
    }

    /// Selects all text of `message`, as a triple click does.
    pub(crate) fn select_message(&self, message: Snowflake) {
        self.clear_selection();
        let Some(row) = self.chat.borrow().rows.iter().position(|entry| entry.id == message) else { return };
        let (from, to) = self.unit_at(Point { row, offset: 0, message }, Unit::Message);
        if from == to {
            return;
        }
        SELECTION.with_borrow_mut(|selection| {
            selection.unit = Unit::Message;
            selection.anchor = Some((from, to));
            selection.start = Some((0.0, 0.0, from));
            selection.end = Some(to);
            selection.across = true;
        });
        self.show_selection(from, to);
        if let Some(text) = self.selected_across() {
            self.window.primary_clipboard().set_text(&text);
        }
    }

    /// The selection across messages as text, if there is one.
    pub(crate) fn selected_across(&self) -> Option<String> {
        let (a, b) = SELECTION.with_borrow(|selection| {
            if selection.across { Some((selection.start?.2, selection.end?)) } else { None }
        })?;
        let (a, b) = (self.placed(a)?, self.placed(b)?);
        let (first, last) = if (a.row, a.offset) <= (b.row, b.offset) { (a, b) } else { (b, a) };
        let channel = self.chat.borrow().channel?;
        let chat = self.chat.borrow();
        let ids: Vec<Snowflake> = (first.row..=last.row).filter_map(|index| chat.rows.get(index).map(|entry| entry.id)).collect();
        let authors: Vec<Option<(Snowflake, String)>> = self
            .with_session(|session| {
                let guild = session.selected_guild.filter(|_| !session.dm_mode);
                session.store.read(|state| {
                    ids.iter()
                        .map(|id| {
                            let message = state.messages.get(&channel)?.get(*id)?;
                            Some((message.author.id, state.display_name(guild, &message.author)))
                        })
                        .collect()
                })
            })
            .unwrap_or_default();
        let mut out = String::new();
        let mut previous_author = None;
        for (position, index) in (first.row..=last.row).enumerate() {
            let Some(entry) = chat.rows.get(index) else { continue };
            let texts = texts_of(entry.body.upcast_ref());
            let from = if index == first.row { first.offset } else { 0 };
            let to = if index == last.row { last.offset } else { total_length(&texts) };
            let piece = text_across(&texts, from, to);
            if piece.is_empty() {
                continue;
            }
            // The author's name where a new author starts (not when the copy
            // begins partway into a message).
            if let Some(Some((author, name))) = authors.get(position)
                && previous_author != Some(*author)
            {
                if !out.is_empty() {
                    out.push('\n');
                }
                // Nor over the text of a single message.
                if first.row != last.row && !(index == first.row && from > 0) {
                    out.push_str(name);
                    out.push_str(":\n");
                }
                previous_author = Some(*author);
            } else if !out.is_empty() {
                out.push('\n');
            }
            out.push_str(&piece);
        }
        (!out.is_empty()).then_some(out)
    }

    /// Wires selecting across messages. Called once.
    pub(crate) fn connect_cross_select(self: &Rc<Self>) {
        let drag = gtk::GestureDrag::new();
        drag.set_button(gdk::BUTTON_PRIMARY);
        // Ahead of the text's own selection.
        drag.set_propagation_phase(gtk::PropagationPhase::Capture);
        let app = Rc::downgrade(self);
        drag.connect_drag_begin(move |gesture, x, y| {
            let Some(app) = app.upgrade() else { return };
            let settings = app.window.settings();
            let within = (settings.gtk_double_click_time().max(0) as u32, f64::from(settings.gtk_double_click_distance()));
            let press = PRESS.get().next(gesture.current_event_time(), x, y, within);
            PRESS.set(press);
            let taken = app.takes_drags(x, y);
            let point = app.select_point(x, y).filter(|_| !taken);
            SELECTION.with_borrow_mut(|selection| selection.scrolls = false);
            // Shift: the selection there is goes on to here.
            let shift = gesture.current_event_state().contains(gdk::ModifierType::SHIFT_MASK);
            if let Some(pointer) = app.in_view(x, y).filter(|_| {
                shift && press.count == 1 && point.is_some() && SELECTION.with_borrow(|selection| selection.across)
            }) {
                gesture.set_state(gtk::EventSequenceState::Claimed);
                app.select_to(pointer);
                return;
            }
            app.clear_selection();
            if taken {
                return;
            }
            // A word, then the message, and so on in turn.
            let unit = match press.count {
                0 | 1 => Unit::Letter,
                count if count % 2 == 0 => Unit::Word,
                _ => Unit::Message,
            };
            if let Some(point) = point.filter(|_| unit != Unit::Letter && app.on_text(x, y)) {
                gesture.set_state(gtk::EventSequenceState::Claimed);
                let (from, to) = app.unit_at(point, unit);
                SELECTION.with_borrow_mut(|selection| {
                    selection.unit = unit;
                    selection.anchor = Some((from, to));
                    selection.start = Some((x, y, from));
                    selection.end = Some(to);
                    selection.across = from != to;
                });
                app.show_selection(from, to);
                return;
            }
            if point.is_some() && app.on_text(x, y) {
                gesture.set_state(gtk::EventSequenceState::Claimed);
            }
            SELECTION.with_borrow_mut(|selection| {
                selection.start = point.map(|point| (x, y, point));
            });
        });
        let app = Rc::downgrade(self);
        drag.connect_drag_update(move |gesture, dx, dy| {
            let Some(app) = app.upgrade() else { return };
            let Some((x, y, start)) = SELECTION.with_borrow(|selection| selection.start) else {
                return;
            };
            let Some(pointer) = app.in_view(x + dx, y + dy) else { return };
            if !SELECTION.with_borrow(|selection| selection.across) {
                // Not a letter yet: it may be a click on a link.
                if app.point_in_view(pointer).is_none_or(|point| (point.message, point.offset) == (start.message, start.offset)) {
                    return;
                }
                gesture.set_state(gtk::EventSequenceState::Claimed);
                SELECTION.with_borrow_mut(|selection| selection.across = true);
            }
            let scrolls = SELECTION.with_borrow_mut(|selection| {
                selection.pointer = Some(pointer);
                std::mem::replace(&mut selection.scrolls, true)
            });
            if !scrolls {
                app.scroll_while_selecting();
            }
            app.select_to(pointer);
        });
        let app = Rc::downgrade(self);
        drag.connect_drag_end(move |gesture, _, _| {
            let Some(app) = app.upgrade() else { return };
            // Only a click: the text's own.
            let clicked = SELECTION.with_borrow(|selection| selection.start.filter(|_| !selection.across));
            if let Some((x, y, _)) = clicked {
                match app.label_at(x, y) {
                    Some((label, offset)) => follow_link(&label, offset),
                    None => {
                        gesture.set_state(gtk::EventSequenceState::Denied);
                    }
                }
            }
            SELECTION.with_borrow_mut(|selection| selection.pointer = None);
            // As any selection: a middle click pastes it, where that is so.
            if let Some(text) = app.selected_across() {
                app.window.primary_clipboard().set_text(&text);
            }
        });
        self.messages_column.add_controller(drag);

        // A press anywhere outside the chat drops the selection too.
        let outside = gtk::GestureClick::new();
        outside.set_button(0);
        outside.set_propagation_phase(gtk::PropagationPhase::Capture);
        let app = Rc::downgrade(self);
        outside.connect_pressed(move |gesture, _, x, y| {
            let Some(app) = app.upgrade() else { return };
            let inside = gesture
                .widget()
                .and_then(|window| window.pick(x, y, gtk::PickFlags::DEFAULT))
                .is_some_and(|picked| picked.is_ancestor(&app.messages_column) || picked == *app.messages_column.upcast_ref::<gtk::Widget>());
            let any = SELECTION.with_borrow(|selection| !selection.marked.is_empty());
            if !inside && any {
                app.clear_selection();
            }
        });
        self.window.add_controller(outside);

        // Ctrl+C copies a selection across messages.
        let keys = gtk::EventControllerKey::new();
        keys.set_propagation_phase(gtk::PropagationPhase::Capture);
        let app = Rc::downgrade(self);
        keys.connect_key_pressed(move |_, key, _, modifiers| {
            let Some(app) = app.upgrade() else {
                return glib::Propagation::Proceed;
            };
            let copy = modifiers.contains(gdk::ModifierType::CONTROL_MASK)
                && matches!(key, gdk::Key::c | gdk::Key::C | gdk::Key::Insert);
            // Text selected where the keyboard is (the message box) goes first.
            let typed = GtkWindowExt::focus(&app.window).is_some_and(|focus| {
                focus.downcast_ref::<gtk::TextView>().is_some_and(|view| view.buffer().has_selection())
                    || focus.downcast_ref::<gtk::Text>().is_some_and(|text| text.selection_bounds().is_some())
            });
            if !copy || typed {
                return glib::Propagation::Proceed;
            }
            match app.selected_across() {
                Some(text) => {
                    app.window.clipboard().set_text(&text);
                    glib::Propagation::Stop
                }
                None => glib::Propagation::Proceed,
            }
        });
        self.window.add_controller(keys);
    }

    /// Whether what is at a place in the message column is dragged itself: a
    /// player's sliders, a button.
    fn takes_drags(&self, x: f64, y: f64) -> bool {
        std::iter::successors(self.messages_column.pick(x, y, gtk::PickFlags::DEFAULT), |widget| widget.parent())
            .take_while(|widget| !widget.is::<gtk::ListBoxRow>())
            .any(|widget| widget.is::<gtk::Button>() || widget.is::<gtk::Range>() || widget.is::<gtk::Editable>())
    }

    /// A place in the message column, in what shows of it.
    fn in_view(&self, x: f64, y: f64) -> Option<(f64, f64)> {
        let at = self.messages_column.compute_point(&self.messages_scroll, &gtk::graphene::Point::new(x as f32, y as f32))?;
        Some((at.x().into(), at.y().into()))
    }

    /// The point in the text at a place in the view, or nearest to it when
    /// the pointer has left the view.
    fn point_in_view(&self, (x, y): (f64, f64)) -> Option<Point> {
        let within = |at: f64, size: i32| at.clamp(1.0, f64::from(size - 2).max(1.0)) as f32;
        let at = gtk::graphene::Point::new(within(x, self.messages_scroll.width()), within(y, self.messages_scroll.height()));
        let at = self.messages_scroll.compute_point(&self.messages_column, &at)?;
        self.select_point(at.x().into(), at.y().into())
    }

    /// Selects up to a place in the view.
    fn select_to(&self, pointer: (f64, f64)) {
        let Some(point) = self.point_in_view(pointer) else { return };
        let Some((x, y, start)) = SELECTION.with_borrow(|selection| selection.start) else { return };
        let (unit, anchor) = SELECTION.with_borrow(|selection| (selection.unit, selection.anchor));
        // By the word or message: the one under the pointer whole, and
        // always the one first clicked, whichever way it goes.
        let (from, to) = match anchor.and_then(|(first, last)| Some((self.placed(first)?, self.placed(last)?))) {
            Some((first, last)) => {
                let (low, high) = self.unit_at(point, unit);
                if (point.row, point.offset) < (first.row, first.offset) { (last, low) } else { (first, if (high.row, high.offset) < (last.row, last.offset) { last } else { high }) }
            }
            None => (start, point),
        };
        let before = SELECTION.with_borrow_mut(|selection| {
            selection.start = Some((x, y, from));
            (start, selection.end.replace(to))
        });
        if before != (from, Some(to)) {
            self.show_selection(from, to);
        }
    }

    /// Scrolls the list on for as long as a selection is dragged at its top
    /// or bottom edge, faster further out.
    fn scroll_while_selecting(self: &Rc<Self>) {
        const EDGE: f64 = 40.0;
        /// Pixels a second.
        const FASTEST: f64 = 1400.0;
        let app = Rc::downgrade(self);
        let last = std::cell::Cell::new(None::<i64>);
        self.messages_scroll.add_tick_callback(move |scroll, clock| {
            let Some(app) = app.upgrade() else { return glib::ControlFlow::Break };
            let Some(pointer) = SELECTION.with_borrow(|selection| selection.pointer.filter(|_| selection.across)) else {
                // The first turn may come before the pointer is noted.
                return if last.get().is_none() && last.replace(Some(clock.frame_time())).is_none() {
                    glib::ControlFlow::Continue
                } else {
                    glib::ControlFlow::Break
                };
            };
            let now = clock.frame_time();
            let passed = last.replace(Some(now)).map_or(0.0, |last| (now - last) as f64 / 1_000_000.0).min(0.05);
            let height = f64::from(scroll.height());
            let out = if pointer.1 < EDGE {
                (pointer.1 - EDGE).max(-EDGE)
            } else {
                (pointer.1 - (height - EDGE)).clamp(0.0, EDGE)
            };
            if out != 0.0 {
                let adjustment = scroll.vadjustment();
                adjustment.set_value(adjustment.value() + out / EDGE * FASTEST * passed);
                app.select_to(pointer);
            }
            glib::ControlFlow::Continue
        });
    }
}

impl AppState {
    /// The demo: a selection from the middle of one message's text to the
    /// middle of another three rows later, through the same steps a drag
    /// takes; prints what Ctrl+C would copy.
    pub(crate) fn demo_select_across(&self) {
        let middle = |index_from_end: usize| -> Option<(f64, f64)> {
            let chat = self.chat.borrow();
            let entry = chat.rows.iter().rev().nth(index_from_end)?;
            let text = texts_of(entry.body.upcast_ref()).into_iter().next()?;
            let bounds = text.compute_bounds(&self.messages_column)?;
            Some((f64::from(bounds.x() + bounds.width() / 3.0), f64::from(bounds.y() + bounds.height() / 2.0)))
        };
        let (Some((x1, y1)), Some((x2, y2))) = (middle(4), middle(1)) else {
            eprintln!("demo: no rows to select");
            return;
        };
        let (Some(start), Some(end)) = (self.select_point(x1, y1), self.select_point(x2, y2)) else {
            eprintln!("demo: no points");
            return;
        };
        SELECTION.with_borrow_mut(|selection| {
            selection.start = Some((x1, y1, start));
            selection.end = Some(end);
            selection.across = true;
        });
        self.show_selection(start, end);
        eprintln!("demo: selected {start:?} to {end:?}");
        eprintln!("demo: copies {:?}", self.selected_across());
        eprintln!("demo: highlighted texts {}", self.highlighted_count());
        // A second selection, as a new press starts one: only it may show.
        if std::env::var_os("KUBECORD_SELECT_AGAIN").is_some() {
            self.clear_selection();
            eprintln!("demo: after a new press, highlighted texts {}", self.highlighted_count());
            if let (Some((x1, y1)), Some((x2, y2))) = (middle(2), middle(1))
                && let (Some(start), Some(end)) = (self.select_point(x1, y1), self.select_point(x2, y2))
            {
                SELECTION.with_borrow_mut(|selection| {
                    selection.start = Some((x1, y1, start));
                    selection.end = Some(end);
                    selection.across = true;
                });
                self.show_selection(start, end);
                eprintln!("demo: second selection, highlighted texts {}", self.highlighted_count());
            }
        }
    }

    /// How many message texts in the chat show a highlight (demo check).
    fn highlighted_count(&self) -> usize {
        self.chat
            .borrow()
            .rows
            .iter()
            .flat_map(|entry| texts_of(entry.body.upcast_ref()))
            .filter(|text| text.downcast_ref::<gtk::Label>().is_some_and(|label| label.attributes().is_some()))
            .count()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_double_click_takes_the_word_under_it() {
        let word = |text: &str, offset| {
            let (from, to) = word_at(text, offset);
            text.chars().skip(from).take(to - from).collect::<String>()
        };
        assert_eq!(word("so I don't know", 7), "don't");
        assert_eq!(word("fdskl", 5), "fdskl", "right behind the last letter");
        assert_eq!(word("fdskl", 0), "fdskl");
        assert_eq!(word("héllo_1 wörld!", 9), "wörld");
        assert_eq!(word("héllo_1 wörld!", 3), "héllo_1");
        assert_eq!(word("a   b", 2), "   ");
        assert_eq!(word("one\ntwo", 3), "one");
        assert_eq!(word("?!", 1), "!");
        assert_eq!(word("", 0), "");
    }

    #[test]
    fn clicks_in_a_row_are_counted() {
        let within = (400, 5.0);
        let first = Press::default().next(1000, 10.0, 10.0, within);
        let second = first.next(1200, 12.0, 9.0, within);
        assert_eq!((first.count, second.count), (1, 2));
        assert_eq!(second.next(1500, 12.0, 9.0, within).count, 3);
        assert_eq!(second.next(1700, 12.0, 9.0, within).count, 1, "too late");
        assert_eq!(second.next(1300, 30.0, 9.0, within).count, 1, "elsewhere");
    }

    /// A message body as the chat builds one: its text widgets marked.
    fn body(texts: &[&str]) -> (gtk::Box, Vec<gtk::Label>) {
        let body = gtk::Box::new(gtk::Orientation::Vertical, 0);
        let labels: Vec<gtk::Label> = texts
            .iter()
            .map(|text| {
                let label = gtk::Label::new(Some(text));
                label.set_selectable(true);
                label.add_css_class("kc-message-text");
                body.append(&label);
                label
            })
            .collect();
        (body, labels)
    }

    fn highlighted(label: &gtk::Label) -> bool {
        label.attributes().is_some()
    }

    /// The bug: a selection across messages, then another, and the first
    /// stayed lit (with GTK's own selection left in one message too).
    #[gtk::test]
    fn a_new_selection_leaves_nothing_of_the_last() {
        // Without a display (a sandboxed build) GTK does not start: skip.
        if !gtk::is_initialized() {
            return;
        }
        let (first, first_texts) = body(&["3~ hours"]);
        let (second, second_texts) = body(&["probably until 10", "and a second line"]);
        let (third, third_texts) = body(&["i can do my best to keep you up"]);
        // The last selection: across the first two messages, with GTK's
        // own selection left inside the second.
        select(first_texts[0].upcast_ref(), 0, 8);
        select(second_texts[0].upcast_ref(), 0, 5);
        second_texts[0].select_region(5, 12);
        // And a highlight on a row redrawn since (not in any list kept).
        select(third_texts[0].upcast_ref(), 0, 10);
        assert!(highlighted(&first_texts[0]) && highlighted(&third_texts[0]));

        clear_texts(&[first.upcast(), second.upcast(), third.upcast()]);
        for label in first_texts.iter().chain(&second_texts).chain(&third_texts) {
            assert!(!highlighted(label), "{:?} still lit", label.text());
            assert!(label.selection_bounds().is_none(), "{:?} still selected", label.text());
        }
    }

    #[gtk::test]
    fn highlights_cover_exactly_the_range_asked() {
        if !gtk::is_initialized() {
            return;
        }
        let (_, texts) = body(&["héllo wörld"]);
        let label = &texts[0];
        select(label.upcast_ref(), 0, 5);
        let attributes = label.attributes().expect("a highlight");
        let ranges: Vec<(u32, u32)> = attributes
            .attributes()
            .iter()
            .map(|attribute| (attribute.start_index(), attribute.end_index()))
            .collect();
        // Five characters, counted in bytes for Pango ("é" is two).
        assert!(ranges.iter().all(|range| *range == (0, 6)), "{ranges:?}");
        // An empty range clears it.
        select(label.upcast_ref(), 3, 3);
        assert!(label.attributes().is_none());
    }
}
