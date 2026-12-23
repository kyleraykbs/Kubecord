//! Syntax highlighting for code blocks: syntect with the languages and themes
//! of `two-face` (bat's set of about 200: Rust, Python, JavaScript/TypeScript,
//! C/C++/C#, Java, Kotlin, Go, shell, SQL, JSON, YAML, TOML, Nix, Lua,
//! HTML/CSS, Dockerfile, Zig, and many more), as runs of coloured text.

use std::collections::HashSet;
use std::sync::{LazyLock, Mutex};

use syntect::easy::HighlightLines;
use syntect::highlighting::FontStyle;
use syntect::parsing::{SyntaxReference, SyntaxSet};
use syntect::util::LinesWithEndings;
use two_face::theme::{EmbeddedLazyThemeSet, EmbeddedThemeName};

static SYNTAXES: LazyLock<SyntaxSet> = LazyLock::new(two_face::syntax::extra_newlines);
static THEMES: LazyLock<EmbeddedLazyThemeSet> = LazyLock::new(two_face::theme::extra);

/// The longest code block that is highlighted; longer ones show plain, so a
/// huge paste cannot stall the window.
const MAX_HIGHLIGHT: usize = 20_000;

/// The languages (by syntax name) highlighted once already: their rules
/// are compiled, so highlighting more in them is quick. The first block in
/// a language compiles its rules: 13 to 37 ms for Rust, Python or
/// JavaScript, which on the main thread dropped frames of a scroll.
static READY: LazyLock<Mutex<HashSet<&'static str>>> = LazyLock::new(Mutex::default);

/// Languages made ready at start, off the main thread: the ones most code
/// blocks are in.
const COMMON: &[&str] = &[
    "rust", "python", "javascript", "typescript", "c", "cpp", "cs", "java", "go", "bash", "json",
    "yaml", "toml", "nix", "lua", "html", "css", "sql", "diff", "kotlin", "ruby", "php", "markdown",
    "xml", "swift", "dockerfile",
];

/// Loads the languages and themes ahead of the first code block, and
/// compiles the common languages' rules (off the main thread).
pub fn warm() {
    LazyLock::force(&SYNTAXES);
    for language in COMMON {
        prepare(language);
    }
}

/// Whether a block in `language` highlights quickly now: its rules are
/// compiled (or it is not a language known: nothing to compile).
pub fn ready(language: &str) -> bool {
    syntax_for(language).is_none_or(|syntax| READY.lock().is_ok_and(|ready| ready.contains(syntax.name.as_str())))
}

/// A little of what code blocks hold in most languages (names, calls,
/// strings, numbers, comments of each kind): highlighting it compiles the
/// rules a language uses most, each compiled when first reached.
const SAMPLE: &str = "let x = f(\"s\", 'c', 1.5) // c\n# c\n/* c */ -- c\nfn g() { return [x]; }\n<a b=\"c\">d</a>\n";

/// Compiles `language`'s rules and both themes, by highlighting a sample.
pub fn prepare(language: &str) {
    for dark in [true, false] {
        let _ = highlight(SAMPLE, language, dark);
    }
}

/// The syntax for a code block's language tag: a name (`rust`), a file
/// extension (`rs`), or a common alias Discord users type.
pub fn syntax_for(language: &str) -> Option<&'static SyntaxReference> {
    let language = language.trim().to_ascii_lowercase();
    let token = match language.as_str() {
        "c++" => "cpp",
        "c#" | "csharp" => "cs",
        "golang" => "go",
        "shell" | "console" | "zsh" | "fish" => "bash",
        "js" | "node" => "javascript",
        "ts" => "typescript",
        "py" | "python3" => "python",
        "rb" => "ruby",
        "kt" => "kotlin",
        "yml" => "yaml",
        "md" => "markdown",
        "objc" | "objective-c" => "m",
        "docker" => "dockerfile",
        "asm" | "nasm" | "x86" => "x86_64 Assembly",
        "vue" => "Vue Component",
        "tf" | "hcl" => "terraform",
        "proto" | "protobuf" => "Protocol Buffer",
        "jsonc" | "json5" => "json",
        other => other,
    };
    let syntaxes = &*SYNTAXES;
    syntaxes
        .find_syntax_by_token(token)
        .or_else(|| syntaxes.find_syntax_by_name(&language))
        .or_else(|| {
            syntaxes
                .syntaxes()
                .iter()
                .find(|syntax| syntax.name.eq_ignore_ascii_case(&language))
        })
}

/// A stretch of code in one colour.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Run {
    pub text: String,
    /// `0xRRGGBB`.
    pub color: u32,
    pub bold: bool,
    pub italic: bool,
}

/// `code` in coloured runs, highlighted for `language` in the dark or light
/// theme, without its final line break (it would show as a blank line);
/// `None` when the language is unknown (or the code is huge).
pub fn highlight(code: &str, language: &str, dark: bool) -> Option<Vec<Run>> {
    if code.len() > MAX_HIGHLIGHT {
        return None;
    }
    let syntax = syntax_for(language)?;
    let theme = THEMES.get(if dark {
        EmbeddedThemeName::OneHalfDark
    } else {
        EmbeddedThemeName::OneHalfLight
    });
    let mut lines = HighlightLines::new(syntax, theme);
    let mut runs: Vec<Run> = Vec::new();
    for line in LinesWithEndings::from(code) {
        for (style, text) in lines.highlight_line(line, &SYNTAXES).ok()? {
            let color = style.foreground;
            runs.push(Run {
                text: text.to_owned(),
                color: u32::from_be_bytes([0, color.r, color.g, color.b]),
                bold: style.font_style.contains(FontStyle::BOLD),
                italic: style.font_style.contains(FontStyle::ITALIC),
            });
        }
    }
    // All of it done: what it used is compiled.
    if let Ok(mut ready) = READY.lock() {
        ready.insert(syntax.name.as_str());
    }
    if let Some(last) = runs.last_mut() {
        last.text.truncate(last.text.trim_end_matches('\n').len());
    }
    Some(runs)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_language_is_ready_once_highlighted() {
        // Unknown: nothing to compile, always ready.
        assert!(ready("not-a-language"));
        // A language no test highlights before this one.
        assert!(!ready("haskell"));
        prepare("haskell");
        assert!(ready("haskell"));
        // By any of its names.
        assert!(ready("hs"));
    }

    #[test]
    fn a_prepared_language_highlights_far_quicker_than_a_cold_one() {
        let block = "local x = \"a\" -- note\nfunction f(y) return y * 2 end\nprint(f(x))\n";
        let timed = |language: &str| {
            let started = std::time::Instant::now();
            assert!(highlight(block, language, true).is_some());
            started.elapsed()
        };
        // Two languages no other test touches: one cold, one prepared.
        let cold = timed("erlang");
        prepare("scala");
        let prepared = timed("scala");
        assert!(prepared * 4 < cold, "prepared {prepared:?}, cold {cold:?}");
    }

    #[test]
    fn common_languages_and_aliases_are_known() {
        for language in [
            "rust", "rs", "python", "py", "javascript", "js", "typescript", "ts", "tsx", "c", "cpp",
            "c++", "cs", "csharp", "java", "kotlin", "kt", "go", "golang", "bash", "sh", "shell",
            "zsh", "sql", "json", "yaml", "yml", "toml", "nix", "lua", "html", "css", "dockerfile",
            "ruby", "php", "swift", "haskell", "markdown", "diff", "xml", "asm", "vue", "proto",
            "zig", "dart", "scala", "elixir", "graphql", "terraform", "makefile", "cmake", "ini",
        ] {
            assert!(syntax_for(language).is_some(), "no syntax for {language}");
        }
        assert!(syntax_for("not-a-language").is_none());
    }

    #[test]
    fn highlighting_colors_the_code_and_keeps_its_text() {
        let runs = highlight("fn main() {\n    let x = 1;\n}\n", "rust", true).unwrap();
        let text: String = runs.iter().map(|run| run.text.as_str()).collect();
        assert_eq!(text, "fn main() {\n    let x = 1;\n}");
        assert!(runs.iter().any(|run| run.color != runs[0].color));
        assert!(highlight("x", "unknown-language", true).is_none());
    }
}
