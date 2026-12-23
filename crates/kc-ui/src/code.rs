//! Highlighted code (kc-app's [`kc_app::code`]) as Pango markup.

use gtk::glib;

pub use kc_app::code::warm;
pub(crate) use kc_app::code::{ready, syntax_for};

/// `code` as Pango markup, highlighted for `language` in the dark or light
/// theme; `None` when the language is unknown (or the code is huge).
pub(crate) fn highlight(code: &str, language: &str, dark: bool) -> Option<String> {
    let mut markup = String::with_capacity(code.len() * 2);
    for run in kc_app::code::highlight(code, language, dark)? {
        markup.push_str(&format!("<span foreground=\"#{:06x}\"", run.color));
        if run.bold {
            markup.push_str(" weight=\"bold\"");
        }
        if run.italic {
            markup.push_str(" style=\"italic\"");
        }
        markup.push('>');
        markup.push_str(&glib::markup_escape_text(&run.text));
        markup.push_str("</span>");
    }
    Some(markup)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn highlighted_code_is_valid_markup() {
        let markup = highlight("fn main() {\n    let x = 1;\n}\n", "rust", true).unwrap();
        assert!(markup.contains("<span foreground=\"#"));
        let (_, text, _) = gtk::pango::parse_markup(&markup, '\0').unwrap();
        assert_eq!(text, "fn main() {\n    let x = 1;\n}");
        // Markup characters in the code are escaped.
        let markup = highlight("if a < b && c > d {}", "rust", false).unwrap();
        assert!(gtk::pango::parse_markup(&markup, '\0').is_ok());
        assert!(highlight("x", "unknown-language", true).is_none());
    }
}
