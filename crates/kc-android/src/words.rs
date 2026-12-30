//! Which words are English: the list the desktop checks spelling with. It is
//! read through each time, off the main thread, rather than kept in memory.

use std::collections::HashSet;
use std::io::{BufRead, BufReader};

static LIST: &[u8] = include_bytes!("../../kc-ui/assets/words.txt.gz");

/// Those of `words` that are in the list; it has contractions without their
/// apostrophe.
pub fn known(words: &[String]) -> HashSet<String> {
    let plain = |word: &str| word.replace('\'', "");
    let mut wanted: HashSet<String> = words.iter().map(|word| plain(word)).collect();
    let mut found = HashSet::new();
    for line in BufReader::new(flate2::read::GzDecoder::new(LIST)).lines().map_while(Result::ok) {
        if wanted.is_empty() {
            break;
        }
        if let Some(word) = wanted.take(line.trim()) {
            found.insert(word);
        }
    }
    words.iter().filter(|word| found.contains(&plain(word))).cloned().collect()
}

/// The words in what was read of a picture.
pub fn caption(read: &[String]) -> String {
    let texts: Vec<Vec<String>> = read.iter().map(|text| kc_app::gif_search::caption_words(text, |_| true)).collect();
    let known = known(&texts.concat());
    let mut words: Vec<String> = Vec::new();
    for text in read {
        for word in kc_app::gif_search::caption_words(text, |word| known.contains(word)) {
            if !words.contains(&word) {
                words.push(word);
            }
        }
    }
    words.join(" ")
}

#[cfg(test)]
mod tests {
    #[test]
    fn a_caption_has_only_words() {
        let read = ["WHEN THE CODE\n\nFINALLY WORKS qqzx", "{ what I’m doing", "o ¥ A & e, i) 4 is on"].map(str::to_owned);
        assert_eq!(super::caption(&read), "when the code finally works what i'm doing");
        assert_eq!(super::caption(&["ﬁ@?@é ymMmmmmm FZZML".to_owned()]), "");
    }
}
