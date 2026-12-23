//! Finding the emoji in plain text.

/// Characters below the supplementary planes that are emoji by default
/// (Emoji_Presentation); any other there (©, ™, ↔, digits...) is text unless
/// followed by U+FE0F, as Discord shows it.
fn emoji_by_default(c: char) -> bool {
    matches!(c as u32,
        0x231a..=0x231b | 0x23e9..=0x23ec | 0x23f0 | 0x23f3 | 0x25fd..=0x25fe | 0x2614..=0x2615
        | 0x2648..=0x2653 | 0x267f | 0x2693 | 0x26a1 | 0x26aa..=0x26ab | 0x26bd..=0x26be
        | 0x26c4..=0x26c5 | 0x26ce | 0x26d4 | 0x26ea | 0x26f2..=0x26f3 | 0x26f5 | 0x26fa | 0x26fd
        | 0x2705 | 0x270a..=0x270b | 0x2728 | 0x274c | 0x274e | 0x2753..=0x2755 | 0x2757
        | 0x2795..=0x2797 | 0x27b0 | 0x27bf | 0x2b1b..=0x2b1c | 0x2b50 | 0x2b55)
        || c as u32 >= 0x1f000
}

/// A run of text, or one emoji Discord has art for.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Segment {
    Text(String),
    Emoji(String),
}

/// Splits `text` into plain runs and emoji Discord draws, using `known` to
/// tell which sequences have art (the longest match wins).
pub fn split_with(text: &str, known: &dyn Fn(&str) -> bool) -> Vec<Segment> {
    let chars: Vec<(usize, char)> = text.char_indices().collect();
    let mut out = Vec::new();
    let mut plain_start = 0;
    let mut i = 0;
    while i < chars.len() {
        let (start, first) = chars[i];
        let could_start = !first.is_ascii() || matches!(first, '#' | '*' | '0'..='9');
        let mut matched = None;
        if could_start {
            let longest = (chars.len() - i).min(12);
            for len in (1..=longest).rev() {
                let end = chars.get(i + len).map_or(text.len(), |(index, _)| *index);
                let candidate = &text[start..end];
                // `#`, `*` and digits are emoji only as keycaps; other
                // text-default symbols (©, ™, ↔...) need a following
                // selector or joiner.
                let text_digit = first.is_ascii() && !candidate.contains('\u{20e3}');
                let text_symbol = len == 1 && !emoji_by_default(first);
                if !text_digit && !text_symbol && known(candidate) {
                    matched = Some((len, end));
                    break;
                }
            }
        }
        match matched {
            Some((len, end)) => {
                if plain_start < start {
                    out.push(Segment::Text(text[plain_start..start].to_owned()));
                }
                out.push(Segment::Emoji(text[start..end].to_owned()));
                plain_start = end;
                i += len;
            }
            None => i += 1,
        }
    }
    if plain_start < text.len() {
        out.push(Segment::Text(text[plain_start..].to_owned()));
    }
    out
}
