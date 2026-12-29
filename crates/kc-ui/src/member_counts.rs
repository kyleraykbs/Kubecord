//! How many of a server are online and how many there are: two tiles above the
//! member list.

use gtk::prelude::*;

use crate::video_info::grouped;
use crate::widgets::{label, status_dot};

pub(crate) struct MemberCounts {
    pub(crate) tiles: gtk::Box,
    online: Tile,
    members: Tile,
}

struct Tile {
    tile: gtk::Box,
    number: gtk::Label,
    word: &'static str,
}

impl MemberCounts {
    pub(crate) fn new() -> Self {
        let tiles = gtk::Box::new(gtk::Orientation::Horizontal, 3);
        tiles.set_homogeneous(true);
        // In line with the cards of the list below.
        tiles.set_margin_top(8);
        tiles.set_margin_start(8);
        tiles.set_margin_end(8);
        // The list scrolls away under a line: not right against the tiles.
        tiles.set_margin_bottom(8);
        tiles.set_visible(false);
        let (online, members) = (Tile::new("online", "Online"), Tile::new("offline", "Members"));
        tiles.append(&online.tile);
        tiles.append(&members.tile);
        Self { tiles, online, members }
    }

    pub(crate) fn show(&self, online: u64, members: u64) {
        self.online.show(online);
        self.members.show(members);
        self.tiles.set_visible(true);
    }
}

impl Tile {
    fn new(dot: &str, word: &'static str) -> Self {
        let tile = gtk::Box::new(gtk::Orientation::Vertical, 0);
        tile.add_css_class("kc-member-count");
        let top = gtk::Box::new(gtk::Orientation::Horizontal, 6);
        let dot = status_dot(dot);
        dot.set_valign(gtk::Align::Center);
        // The tile says what it is.
        dot.set_tooltip_text(None);
        let number = label("", &["kc-member-count-number"]);
        top.append(&dot);
        top.append(&number);
        tile.append(&top);
        tile.append(&label(word, &["caption", "dim-label"]));
        Self { tile, number, word }
    }

    fn show(&self, count: u64) {
        self.number.set_label(&short(count));
        self.tile.set_tooltip_text(Some(&format!("{} {}", grouped(count), self.word)));
    }
}

/// A count in at most six letters: 9,999, 12.3K, 123K, 1.2M. Never more than
/// there are.
fn short(count: u64) -> String {
    let (unit, letter) = match count {
        0..10_000 => return grouped(count),
        10_000..1_000_000 => (1_000, 'K'),
        _ => (1_000_000, 'M'),
    };
    let (whole, tenth) = (count / unit, count % unit * 10 / unit);
    if whole >= 100 || tenth == 0 { format!("{}{letter}", grouped(whole)) } else { format!("{whole}.{tenth}{letter}") }
}

#[cfg(test)]
mod tests {
    use super::short;

    #[test]
    fn counts_stay_short() {
        for (count, text) in [
            (0, "0"), (38, "38"), (9_999, "9,999"), (10_000, "10K"), (12_345, "12.3K"), (99_999, "99.9K"),
            (123_456, "123K"), (999_999, "999K"), (1_000_000, "1M"), (1_250_000, "1.2M"),
        ] {
            assert_eq!(short(count), text);
        }
    }
}
