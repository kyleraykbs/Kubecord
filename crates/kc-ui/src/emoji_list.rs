//! The emoji of the pickers, under headings, with widgets only for the lines
//! on screen: a button for each of the 1,900 standard ones held the window
//! for an eighth of a second when the picker opened. `GtkListView` keeps 200
//! lines around, which here is nearly all. Every line is as high as another,
//! so where one is follows from its number.

use std::cell::{Cell, RefCell};
use std::collections::BTreeMap;
use std::rc::Rc;

use gtk::glib;
use gtk::prelude::*;

use kc_core::Snowflake;

pub(crate) const IN_A_LINE: usize = 8;
const LINE: i32 = 40;
const WIDTH: i32 = 336;
/// Lines made above and below those in view.
const BEYOND: usize = 2;

#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Emoji {
    Standard(&'static emojis::Emoji),
    Custom { id: Snowflake, name: String, animated: bool },
}

#[derive(Debug, PartialEq)]
enum Line {
    Heading(String),
    Emoji(Vec<Emoji>),
}

/// The lines of `sections`, and at which each begins.
fn lines_of(sections: Vec<(String, Vec<Emoji>)>) -> (Vec<Line>, Vec<usize>) {
    let (mut lines, mut starts) = (Vec::new(), Vec::new());
    for (heading, emoji) in sections {
        starts.push(lines.len());
        if emoji.is_empty() {
            continue;
        }
        lines.push(Line::Heading(heading));
        lines.extend(emoji.chunks(IN_A_LINE).map(|some| Line::Emoji(some.to_vec())));
    }
    (lines, starts)
}

/// The lines to have widgets for, scrolled to `value` in a view of `page`.
fn in_view(value: f64, page: f64, count: usize) -> std::ops::Range<usize> {
    let line = f64::from(LINE);
    let first = (value.max(0.0) / line) as usize;
    let last = ((value.max(0.0) + page.max(280.0)) / line).ceil() as usize;
    first.saturating_sub(BEYOND).min(count)..(last + BEYOND).min(count)
}

type Make = Box<dyn Fn(&Emoji) -> gtk::Button>;

pub(crate) struct EmojiList {
    pub scroll: gtk::ScrolledWindow,
    fixed: gtk::Fixed,
    make: Make,
    lines: RefCell<Vec<Line>>,
    starts: RefCell<Vec<usize>>,
    shown: RefCell<BTreeMap<usize, gtk::Widget>>,
    queued: Cell<bool>,
}

impl EmojiList {
    pub(crate) fn new(make: impl Fn(&Emoji) -> gtk::Button + 'static) -> Rc<Self> {
        let scroll = gtk::ScrolledWindow::new();
        crate::smooth_scroll::attach(&scroll);
        scroll.set_policy(gtk::PolicyType::Never, gtk::PolicyType::Automatic);
        scroll.set_min_content_height(280);
        scroll.set_min_content_width(WIDTH);
        let fixed = gtk::Fixed::new();
        fixed.set_halign(gtk::Align::Center);
        scroll.set_child(Some(&fixed));
        let list = Rc::new(Self {
            scroll,
            fixed,
            make: Box::new(make),
            lines: RefCell::default(),
            starts: RefCell::default(),
            shown: RefCell::default(),
            queued: Cell::new(false),
        });
        let adjustment = list.scroll.vadjustment();
        let this = Rc::downgrade(&list);
        adjustment.connect_value_changed(move |_| {
            if let Some(list) = this.upgrade() {
                list.update();
            }
        });
        // Told in the middle of a layout, where nothing may be added.
        let this = Rc::downgrade(&list);
        adjustment.connect_page_size_notify(move |_| {
            let Some(list) = this.upgrade() else { return };
            if !list.queued.replace(true) {
                let this = this.clone();
                glib::idle_add_local_once(move || {
                    if let Some(list) = this.upgrade() {
                        list.queued.set(false);
                        list.update();
                    }
                });
            }
        });
        list
    }

    /// Shows `sections` (those without emoji not at all), from the top.
    pub(crate) fn show(&self, sections: Vec<(String, Vec<Emoji>)>) {
        for (_, widget) in std::mem::take(&mut *self.shown.borrow_mut()) {
            self.fixed.remove(&widget);
        }
        let (lines, starts) = lines_of(sections);
        self.fixed.set_size_request(WIDTH, lines.len() as i32 * LINE);
        self.lines.replace(lines);
        self.starts.replace(starts);
        self.scroll.vadjustment().set_value(0.0);
        self.update();
    }

    /// Scrolls to where section `index` begins.
    pub(crate) fn jump_to(&self, index: usize) {
        let Some(line) = self.starts.borrow().get(index).copied() else { return };
        let adjustment = self.scroll.vadjustment();
        let most = (adjustment.upper() - adjustment.page_size()).max(0.0);
        adjustment.set_value(f64::from(line as i32 * LINE).min(most));
    }

    fn update(&self) {
        let adjustment = self.scroll.vadjustment();
        let lines = self.lines.borrow();
        let wanted = in_view(adjustment.value(), adjustment.page_size(), lines.len());
        let mut shown = self.shown.borrow_mut();
        shown.retain(|line, widget| {
            let stays = wanted.contains(line);
            if !stays {
                self.fixed.remove(widget);
            }
            stays
        });
        for line in wanted {
            if !shown.contains_key(&line) {
                let widget = self.widget(&lines[line]);
                self.fixed.put(&widget, 0.0, f64::from(line as i32 * LINE));
                shown.insert(line, widget);
            }
        }
    }

    fn widget(&self, line: &Line) -> gtk::Widget {
        match line {
            Line::Heading(text) => {
                let heading = crate::widgets::label(text, &["kc-category"]);
                heading.set_xalign(0.0);
                heading.set_yalign(1.0);
                heading.set_ellipsize(gtk::pango::EllipsizeMode::End);
                heading.set_size_request(WIDTH, LINE);
                heading.upcast()
            }
            Line::Emoji(some) => {
                let row = gtk::Box::new(gtk::Orientation::Horizontal, 0);
                row.set_homogeneous(true);
                row.set_size_request(WIDTH, LINE);
                for emoji in some {
                    let button = (self.make)(emoji);
                    button.set_halign(gtk::Align::Center);
                    button.set_valign(gtk::Align::Center);
                    row.append(&button);
                }
                for _ in some.len()..IN_A_LINE {
                    row.append(&gtk::Box::new(gtk::Orientation::Horizontal, 0));
                }
                row.upcast()
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn custom(count: u64) -> Vec<Emoji> {
        (0..count).map(|id| Emoji::Custom { id: Snowflake(id), name: "a".into(), animated: false }).collect()
    }

    #[test]
    fn lines_hold_eight_and_an_empty_section_is_left_out() {
        let (lines, starts) = lines_of(vec![("One".into(), custom(9)), ("None".into(), custom(0)), ("Two".into(), custom(8))]);
        assert_eq!(starts, [0, 3, 3]);
        assert_eq!(lines.len(), 5);
        assert_eq!(lines[3], Line::Heading("Two".into()));
    }

    #[test]
    fn only_what_is_in_view_has_widgets() {
        assert_eq!(in_view(0.0, 0.0, 300), 0..9);
        assert_eq!(in_view(4000.0, 320.0, 300), 98..110);
        assert_eq!(in_view(12_000.0, 320.0, 300), 298..300);
        assert_eq!(in_view(500.0, 320.0, 0), 0..0);
    }
}
