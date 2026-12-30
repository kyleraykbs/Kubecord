//! Finding a favourite GIF by what you would call it.
//!
//! Discord keeps no title for a favourite, only its links. What there is to
//! go by is put together here: the words in the link (`cat-dance-gif-123`),
//! what you searched for when you starred it, words you gave it yourself
//! (right-click it in the picker) and the writing in the picture. Words may
//! come in any order, in part, or with a slip; those you send often come
//! first among equals.
//!
//! Kept on this machine in `gif_words.json` beside `settings.json`, by the
//! favourite's link: Discord has no place for it.

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, LazyLock, Mutex, PoisonError};

use kc_core::paths::{config_dir, ensure_dir};
use kc_http::Gif;
use serde::{Deserialize, Serialize};

const FILE: &str = "gif_words.json";
/// Searches remembered for one GIF.
const SEARCHES: usize = 8;

/// What is known of one GIF.
#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(default)]
pub struct Known {
    /// Your own words for it.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub words: String,
    /// What was searched for when it was starred or sent.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub searches: Vec<String>,
    /// The writing in the picture: `None` when not looked at yet.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub caption: Option<String>,
    /// Times sent from the picker.
    pub sent: u32,
}

/// Loaded from disk on first use.
static KNOWN: Mutex<Option<HashMap<String, Known>>> = Mutex::new(None);
/// What each GIF is found by, put together when first looked through.
static TEXTS: LazyLock<Mutex<HashMap<String, Texts>>> = LazyLock::new(Mutex::default);
/// It is to be written within the second.
static SAVING: AtomicBool = AtomicBool::new(false);

fn load() -> HashMap<String, Known> {
    config_dir()
        .ok()
        .and_then(|dir| std::fs::read(dir.join(FILE)).ok())
        .and_then(|bytes| serde_json::from_slice(&bytes).ok())
        .unwrap_or_default()
}

/// A GIF by its link, without what changes each time Discord signs it.
pub fn key(gif: &Gif) -> String {
    let link = if gif.url.is_empty() { &gif.src } else { &gif.url };
    link.split(['?', '#']).next().unwrap_or_default().to_owned()
}

/// The words of a link's last part, without its ids and what every GIF's says.
fn link_words(link: &str) -> Vec<String> {
    let path = link.split(['?', '#']).next().unwrap_or_default();
    // A bare host has no name in it.
    let path = path.split_once("://").map_or(path, |(_, rest)| rest);
    let Some((_, name)) = path.trim_end_matches('/').rsplit_once('/') else {
        return Vec::new();
    };
    let name = name.replace("%20", " ");
    let name = name.rsplit_once('.').map_or(name.as_str(), |(name, kind)| if kind.len() <= 4 { name } else { &name[..] });
    name.split(|c: char| !c.is_alphanumeric())
        .filter(|word| !word.is_empty() && !is_id(word))
        .map(str::to_lowercase)
        .filter(|word| !matches!(word.as_str(), "gif" | "gifs" | "tenor" | "giphy" | "image0" | "video0" | "unknown"))
        .collect()
}

/// Whether part of a link is an id rather than a word: a long number, or
/// letters and digits or capitals mixed at random.
fn is_id(word: &str) -> bool {
    let digits = word.chars().filter(char::is_ascii_digit).count();
    if digits == word.chars().count() {
        return digits > 4;
    }
    let capitals = word.chars().skip(1).filter(|c| c.is_uppercase()).count();
    let small = word.chars().filter(|c| c.is_lowercase()).count();
    word.chars().count() >= 8 && (digits > 0 && word.chars().next_back().is_some_and(char::is_alphanumeric) && digits + capitals >= 2 || capitals >= 2 && small >= 2)
}

fn words(text: &str) -> Vec<String> {
    text.to_lowercase()
        .replace(['\'', '’'], "")
        .split(|c: char| !c.is_alphanumeric())
        .filter(|word| !word.is_empty())
        .map(str::to_owned)
        .collect()
}

/// How many letters `a` and `b` differ by (two swapped count as one), or
/// `None` past `most`.
fn slips(a: &[char], b: &[char], most: usize) -> Option<usize> {
    if a.len().abs_diff(b.len()) > most {
        return None;
    }
    let mut before: Vec<usize> = Vec::new();
    let mut last: Vec<usize> = (0..=b.len()).collect();
    for i in 1..=a.len() {
        let mut row = vec![i];
        for j in 1..=b.len() {
            let same = usize::from(a[i - 1] != b[j - 1]);
            let mut least = (last[j] + 1).min(row[j - 1] + 1).min(last[j - 1] + same);
            if i > 1 && j > 1 && a[i - 1] == b[j - 2] && a[i - 2] == b[j - 1] {
                least = least.min(before[j - 2] + 1);
            }
            row.push(least);
        }
        before = std::mem::replace(&mut last, row);
    }
    last.last().copied().filter(|slips| *slips <= most)
}

/// How well `asked` is found in one word, 0 to 1.
fn alike(asked: &str, letters: &[char], word: &str) -> f32 {
    if word == asked {
        1.0
    } else if word.starts_with(asked) {
        0.85
    } else if letters.len() >= 3 && word.contains(asked) {
        0.6
    } else {
        let most = match letters.len() {
            0..=3 => return 0.0,
            4..=7 => 1,
            _ => 2,
        };
        let word: Vec<char> = word.chars().collect();
        // Its beginning too: still being typed.
        let start = &word[..word.len().min(letters.len())];
        match slips(letters, &word, most).or_else(|| slips(letters, start, most)) {
            Some(slips) => 0.55 - 0.1 * slips as f32,
            None => 0.0,
        }
    }
}

/// A word asked for, and how alike each word met so far is: GIFs share most
/// of theirs, and comparing letters is what takes time.
struct Asked<'a> {
    word: &'a str,
    letters: Vec<char>,
    met: HashMap<Arc<str>, f32>,
}

impl Asked<'_> {
    /// How well it is found in `text`, 0 to 1.
    fn found(&mut self, text: &Text) -> f32 {
        let mut best = 0.0f32;
        for word in &text.words {
            let score = match self.met.get(word) {
                Some(score) => *score,
                None => {
                    let score = alike(self.word, &self.letters, word);
                    self.met.insert(word.clone(), score);
                    score
                }
            };
            best = best.max(score);
        }
        // "facepalm" for "face palm".
        if best == 0.0 && self.letters.len() >= 4 && text.joined.contains(self.word) { 0.6 } else { best }
    }
}

/// Some text's words, and all of them without anything between.
#[derive(Default)]
struct Text {
    words: Vec<Arc<str>>,
    joined: String,
}

impl Text {
    fn new(words: Vec<String>) -> Self {
        Self { joined: words.concat(), words: words.into_iter().map(Arc::from).collect() }
    }
}

/// All a GIF is found by, with how much each counts.
type Texts = [(Text, f32); 4];

fn texts_of(gif: &Gif, known: Option<&Known>) -> Texts {
    let mut link = link_words(&gif.url);
    link.extend(link_words(&gif.src));
    let own = known.map(|known| words(&known.words)).unwrap_or_default();
    let searched = known.map(|known| words(&known.searches.join(" "))).unwrap_or_default();
    let caption = known.and_then(|known| known.caption.as_deref()).map(words).unwrap_or_default();
    [(Text::new(own), 1.0), (Text::new(searched), 0.9), (Text::new(link), 0.85), (Text::new(caption), 0.7)]
}

/// Words that say nothing alone: missing, they do not rule a GIF out.
const SMALL: &[&str] = &["a", "an", "the", "of", "to", "in", "on", "and", "is", "it", "gif", "with", "for", "at"];

/// How well a GIF answers `asked`: how many of its words were found, and how
/// well.
fn answers(asked: &mut [Asked], texts: &Texts) -> (usize, f32) {
    let mut hits = 0;
    let mut score = 0.0;
    for word in asked.iter_mut() {
        let best = texts.iter().map(|(text, weight)| word.found(text) * weight).fold(0.0, f32::max);
        if best > 0.0 {
            hits += 1;
            score += best;
        } else if SMALL.contains(&word.word) {
            hits += 1;
        }
    }
    if score == 0.0 { (0, 0.0) } else { (hits, score / asked.len() as f32) }
}

/// The favourites that answer `query`, best first; all of them, as they are,
/// for none. With none that has every word, those with the most of them.
pub fn search(query: &str, gifs: &[Gif]) -> Vec<Gif> {
    with(|known| rank(query, gifs, known, &mut texts()))
}

fn rank(query: &str, gifs: &[Gif], known: &HashMap<String, Known>, texts: &mut HashMap<String, Texts>) -> Vec<Gif> {
    let query = words(query);
    let mut asked: Vec<Asked> = query
        .iter()
        .map(|word| Asked { word, letters: word.chars().collect(), met: HashMap::new() })
        .collect();
    if asked.is_empty() {
        return gifs.to_vec();
    }
    let mut answers: Vec<(usize, f32, &Gif)> = gifs
        .iter()
        .filter_map(|gif| {
            let key = key(gif);
            let known = known.get(&key);
            let texts = texts.entry(key).or_insert_with(|| texts_of(gif, known));
            let (hits, score) = answers(&mut asked, texts);
            // Often sent: ahead of an equal, not of a better answer.
            let sent = known.map_or(0, |known| known.sent) as f32;
            (hits > 0).then(|| (hits, score + 0.12 * (1.0 - 1.0 / (1.0 + sent / 4.0)), gif))
        })
        .collect();
    let most = answers.iter().map(|(hits, ..)| *hits).max().unwrap_or(0);
    answers.retain(|(hits, ..)| *hits == most);
    // Stable: equals keep Discord's order, the newest first.
    answers.sort_by(|a, b| b.1.total_cmp(&a.1));
    answers.into_iter().map(|(_, _, gif)| gif.clone()).collect()
}

fn with<R>(f: impl FnOnce(&mut HashMap<String, Known>) -> R) -> R {
    f(KNOWN.lock().unwrap_or_else(PoisonError::into_inner).get_or_insert_with(load))
}

fn texts() -> std::sync::MutexGuard<'static, HashMap<String, Texts>> {
    TEXTS.lock().unwrap_or_else(PoisonError::into_inner)
}

/// What is known of `gif`.
pub fn known(gif: &Gif) -> Known {
    with(|known| known.get(&key(gif)).cloned().unwrap_or_default())
}

/// Whether the writing in `gif` was not looked at yet.
pub fn unread(gif: &Gif) -> bool {
    with(|known| known.get(&key(gif)).is_none_or(|known| known.caption.is_none()))
}

/// Changes what is known of `gif`, and keeps it a moment later: what comes
/// until then is written with it.
fn change(gif: &Gif, change: impl FnOnce(&mut Known)) {
    let key = key(gif);
    if key.is_empty() {
        return;
    }
    let changed = with(|known| {
        let entry = known.entry(key).or_default();
        let before = entry.clone();
        change(entry);
        *entry != before
    });
    if changed {
        texts().remove(&self::key(gif));
    }
    if changed && !SAVING.swap(true, Ordering::AcqRel) {
        std::thread::spawn(|| {
            std::thread::sleep(std::time::Duration::from_secs(1));
            SAVING.store(false, Ordering::Release);
            save_now();
        });
    }
}

/// Writes it at once.
fn save_now() {
    if let Some(text) = with(|known| serde_json::to_vec(known).ok()) {
        save(text);
    }
}

/// Written beside and put in place: a crash halfway leaves the old one.
fn save(text: Vec<u8>) {
    let Ok(dir) = config_dir() else { return };
    let path = dir.join(FILE);
    let beside = dir.join(format!("{FILE}.new"));
    if ensure_dir(&dir).is_ok() && std::fs::write(&beside, text).is_ok() {
        let _ = kc_core::paths::restrict(&beside);
        let _ = std::fs::rename(beside, path);
    }
}

/// Your own words for `gif`.
pub fn set_words(gif: &Gif, words: &str) {
    change(gif, |known| known.words = words.trim().to_owned());
    save_now();
}

/// The writing in `gif`, as it was read; empty where there is none.
pub fn set_caption(gif: &Gif, caption: String) {
    change(gif, |known| known.caption = Some(caption));
}

/// The words in what was read. A picture without any gives stray letters and
/// signs: only what is in the dictionary (`is_known`) counts, and short words only beside
/// longer ones.
pub fn caption_words(text: &str, is_known: impl Fn(&str) -> bool) -> Vec<String> {
    let words: Vec<String> = text
        .split(|c: char| !c.is_alphanumeric() && c != '\'' && c != '’')
        .map(|word| word.trim_matches(['\'', '’']).to_lowercase().replace('’', "'"))
        .filter(|word| word.chars().count() >= 2 && word.chars().all(|c| c.is_alphabetic() || c == '\''))
        .filter(|word| is_known(word))
        .collect();
    if words.iter().any(|word| word.chars().count() >= 4) { words } else { Vec::new() }
}

/// How many GIFs were looked at for writing.
pub fn captions_read() -> usize {
    with(|known| known.values().filter(|known| known.caption.is_some()).count())
}

/// Forgets the writing read in every GIF, and nothing else.
pub fn clear_captions() {
    with(forget_captions);
    texts().clear();
    save_now();
}

fn forget_captions(known: &mut HashMap<String, Known>) {
    known.retain(|_, known| {
        known.caption = None;
        *known != Known::default()
    });
}

/// `gif` was starred or sent out of a search for `query`.
pub fn found_by(gif: &Gif, query: &str) {
    let query = query.trim().to_lowercase();
    // Two letters are no name for anything.
    if query.chars().count() < 3 {
        return;
    }
    change(gif, |known| {
        known.searches.retain(|search| *search != query);
        known.searches.insert(0, query);
        known.searches.truncate(SEARCHES);
    });
}

/// `gif` was sent from the picker.
pub fn sent(gif: &Gif) {
    change(gif, |known| known.sent = known.sent.saturating_add(1));
}

/// For the demo: how long looking through `count` made-up favourites takes,
/// each with a caption and words, for each of `queries`, in ms.
pub fn time_search(count: usize, queries: &[&str]) -> Vec<(usize, f64)> {
    let bits = ["cat", "dance", "work", "friday", "production", "sleeping", "coffee", "monday", "panic", "finally", "simply"];
    let pick = |index: usize| bits[index % bits.len()];
    let mut known = HashMap::new();
    let gifs: Vec<Gif> = (0..count)
        .map(|index| {
            let url = format!("https://tenor.com/view/{}-{}-{}-gif-{}", pick(index), pick(index / 3), pick(index / 7), 10_000_000 + index);
            let src = format!("https://media.tenor.com/Ab{index}xYzQAAAPo/{}-{}.mp4", pick(index), pick(index / 3));
            let gif = Gif { id: String::new(), url, src: src.clone(), gif_src: src.clone(), preview: src, width: 1, height: 1, video: true };
            let caption = (0..10).map(|word| pick(index / (word + 1) + word)).collect::<Vec<_>>().join(" ");
            known.insert(key(&gif), Known { words: pick(index / 5).to_owned(), caption: Some(caption), ..Known::default() });
            gif
        })
        .collect();
    let mut texts = HashMap::new();
    queries
        .iter()
        .map(|query| {
            let started = std::time::Instant::now();
            let found = rank(query, &gifs, &known, &mut texts).len();
            (found, started.elapsed().as_secs_f64() * 1000.0)
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn gif(url: &str) -> Gif {
        Gif { url: url.to_owned(), src: url.to_owned(), ..serde_json::from_str("{}").unwrap() }
    }

    fn links(query: &str, gifs: &[Gif], known: &HashMap<String, Known>) -> Vec<String> {
        rank(query, gifs, known, &mut HashMap::new()).iter().map(|gif| gif.url.rsplit('/').next().unwrap_or_default().to_owned()).collect()
    }

    #[test]
    fn a_link_gives_its_words_and_not_its_ids() {
        let tenor = "https://tenor.com/view/cat-dance-party-gif-14689123";
        assert_eq!(link_words(tenor), ["cat", "dance", "party"]);
        assert_eq!(link_words("https://media.tenor.com/Xy12abQQ/face-palm.mp4"), ["face", "palm"]);
        assert_eq!(link_words("https://giphy.com/gifs/happy-dog-3oriO0OEd9QIDdllqo"), ["happy", "dog"]);
        assert_eq!(link_words("https://cdn.discordapp.com/attachments/1/2/image0.gif?ex=6b02&hm=cafe"), Vec::<String>::new());
        assert_eq!(link_words("https://cdn.discordapp.com/attachments/1/2/creakingwumpus.gif?ex=1"), ["creakingwumpus"]);
        assert_eq!(link_words("https://tenor.com"), Vec::<String>::new());
    }

    #[test]
    fn clearing_captions_keeps_your_own_words() {
        let read = Known { caption: Some("it works".to_owned()), ..Known::default() };
        let named = Known { words: "happy".to_owned(), sent: 2, ..read.clone() };
        let mut known = HashMap::from([("a".to_owned(), read), ("b".to_owned(), named.clone())]);
        forget_captions(&mut known);
        assert_eq!(known, HashMap::from([("b".to_owned(), Known { caption: None, ..named })]));
    }

    #[test]
    fn words_in_any_order_in_part_and_with_slips() {
        let gifs = [
            gif("https://tenor.com/view/cat-dance-party-gif-14689123"),
            gif("https://tenor.com/view/face-palm-picard-gif-222222"),
            gif("https://tenor.com/view/dog-running-gif-3333333"),
        ];
        let none = HashMap::new();
        for query in ["cat dance", "dance cat", "danc", "dnace", "cat-dance", "the cat dance", "CAT"] {
            assert_eq!(links(query, &gifs, &none), ["cat-dance-party-gif-14689123"], "{query}");
        }
        assert_eq!(links("facepalm", &gifs, &none), ["face-palm-picard-gif-222222"]);
        assert_eq!(links("runing", &gifs, &none), ["dog-running-gif-3333333"]);
        // Not by the letters of an id, nor by anything near.
        assert_eq!(links("146", &gifs, &none), Vec::<String>::new());
        assert_eq!(links("zebra", &gifs, &none), Vec::<String>::new());
        assert_eq!(links("", &gifs, &none).len(), 3);
        // Nothing has both: what has one of them.
        assert_eq!(links("dog zebra", &gifs, &none), ["dog-running-gif-3333333"]);
    }

    #[test]
    fn your_words_searches_and_captions_find_it() {
        let gifs = [gif("https://cdn.discordapp.com/attachments/1/2/image0.gif?ex=1"), gif("https://tenor.com/view/work-hard-gif-55555")];
        let mut known = HashMap::new();
        let entry = |known: Known| (key(&gifs[0]), known);
        known.extend([entry(Known { words: "Kyle's cat".into(), ..Known::default() })]);
        assert_eq!(links("kyles cat", &gifs, &known), ["image0.gif?ex=1"]);
        known.extend([entry(Known { searches: vec!["exhausted".into()], ..Known::default() })]);
        assert_eq!(links("exhausted", &gifs, &known), ["image0.gif?ex=1"]);
        known.extend([entry(Known { caption: Some("WHEN THE CODE\nFINALLY WORKS".into()), ..Known::default() })]);
        assert_eq!(links("finally works", &gifs, &known), ["image0.gif?ex=1"]);
        // Signed anew, it is the same GIF.
        assert_eq!(key(&gif("https://cdn.discordapp.com/attachments/1/2/image0.gif?ex=99")), key(&gifs[0]));
    }

    #[test]
    fn often_sent_goes_first_among_equals_only() {
        let gifs = [
            gif("https://tenor.com/view/cat-sleep-gif-11111"),
            gif("https://tenor.com/view/cat-jump-gif-22222"),
            gif("https://tenor.com/view/catalog-gif-33333"),
        ];
        let mut known = HashMap::new();
        known.insert(key(&gifs[1]), Known { sent: 9, ..Known::default() });
        known.insert(key(&gifs[2]), Known { sent: 1, ..Known::default() });
        assert_eq!(links("cat", &gifs, &known), ["cat-jump-gif-22222", "cat-sleep-gif-11111", "catalog-gif-33333"]);
    }
}
