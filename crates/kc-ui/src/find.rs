//! The search boxes over the DMs and on the Friends page. They only sift what
//! is there already: nothing is asked of Discord.

use gtk::prelude::*;
use kc_state::User;

/// Whether every word of `query` is somewhere in `names`, whatever the case.
/// An @ before a word is as typed before a username.
pub(crate) fn matches(query: &str, names: &[&str]) -> bool {
    let names: Vec<String> = names.iter().map(|name| name.to_lowercase()).collect();
    query.split_whitespace().all(|word| {
        let word = word.to_lowercase();
        let bare = word.strip_prefix('@').unwrap_or(&word);
        names.iter().any(|name| name.contains(&word) || name.contains(bare))
    })
}

/// What someone is found by besides the name shown.
pub(crate) fn names_of(user: &User) -> [&str; 2] {
    [&user.username, user.global_name.as_deref().unwrap_or_default()]
}

/// A search box that calls `sift` as it is typed in, and `later` once it is
/// emptied (also by opening what was found, which has enough to do). Escape
/// empties it.
pub(crate) fn search_box(hint: &str, sift: impl Fn() + 'static, later: impl Fn() + 'static) -> gtk::SearchEntry {
    let entry = gtk::SearchEntry::new();
    entry.set_placeholder_text(Some(hint));
    entry.connect_changed(move |entry| if entry.text().trim().is_empty() { later() } else { sift() });
    entry.connect_stop_search(|entry| entry.set_text(""));
    entry
}

#[cfg(test)]
mod tests {
    use super::matches;

    #[test]
    fn every_word_is_in_one_of_the_names() {
        let ada = ["Ada L.", "countess", ""];
        assert!(matches("", &ada));
        assert!(matches("ADA", &ada));
        assert!(matches("@count", &ada));
        assert!(matches("count ada", &ada));
        assert!(matches("a@b", &["a@b"]));
        assert!(!matches("ada grace", &ada));
    }
}
