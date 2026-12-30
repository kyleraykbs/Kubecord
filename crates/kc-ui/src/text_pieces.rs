//! What the text viewer (`text_viewer.rs`) shows: which files are text, their
//! bytes as text, and that text as styled pieces, either as it is with its
//! language coloured or as formatted Markdown. All of it runs on a worker
//! thread; the pieces go to the window a few at a time.

use pulldown_cmark::{CodeBlockKind, Event, HeadingLevel, Options, Parser, Tag, TagEnd};
use unicode_width::UnicodeWidthStr;

/// How a piece looks. What concerns whole lines is the same in all of a line.
#[derive(Clone, Debug, Default, PartialEq, Eq, Hash)]
pub(crate) struct Look {
    pub color: Option<(u8, u8, u8)>,
    pub bold: bool,
    pub italic: bool,
    pub strike: bool,
    pub mono: bool,
    pub dim: bool,
    /// 1 to 6; 0 for no heading.
    pub heading: u8,
    /// How deep in lists and quotes.
    pub depth: u8,
    /// The line of a list's bullet: it sticks out to the left.
    pub bullet: bool,
    /// On the ground of a block of code.
    pub block: bool,
    /// Not to be wrapped (a table's row).
    pub row: bool,
    /// The half line between two paragraphs.
    pub gap: bool,
    pub link: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Piece {
    pub text: String,
    pub look: Look,
}

/// Endings of text files that name no language.
const PLAIN: &[&str] = &[
    "txt", "text", "log", "csv", "tsv", "ini", "cfg", "conf", "config", "env", "lock", "srt", "vtt", "ass", "lrc", "nfo", "properties",
    "service", "desktop", "rules", "gitignore", "gitattributes", "editorconfig", "asc", "pem", "crt", "pub", "org", "rst", "adoc",
    "textile", "tex", "bib", "svg", "vtf", "vdf", "acf", "reg", "inf", "url", "m3u", "m3u8", "cue", "sub", "sbv", "glsl", "vert", "frag",
    "hlsl", "wgsl", "ipynb", "geojson", "ndjson", "jsonl", "har", "plist", "qml", "blp", "ui",
];

fn ending(name: &str) -> Option<String> {
    name.rsplit_once('.').map(|(_, ending)| ending.to_lowercase())
}

/// Whether the file is one to read: by its name, or else by what Discord says
/// it is.
pub(crate) fn is_text(name: &str, content_type: Option<&str>) -> bool {
    let ending = ending(name);
    let kind = content_type.unwrap_or_default().to_lowercase();
    let media = ["image/", "video/", "audio/", "font/"].iter().any(|media| kind.starts_with(media));
    // A program in TypeScript is told to be an MPEG stream; and SVG is XML.
    if media && !ending.as_deref().is_some_and(|ending| ["ts", "mts", "svg", "mod", "m3u", "m3u8"].contains(&ending)) {
        return false;
    }
    ending.as_deref().is_some_and(|ending| PLAIN.contains(&ending))
        || language(name, "").is_some()
        || kind.starts_with("text/")
        || ["json", "xml", "javascript", "yaml", "toml", "x-sh", "sql", "x-httpd-php", "x-tex"].iter().any(|text| {
            kind.strip_prefix("application/").is_some_and(|kind| kind.split(';').next().is_some_and(|kind| kind.trim().ends_with(text)))
        })
}

pub(crate) fn is_markdown(name: &str) -> bool {
    ending(name).is_some_and(|ending| ["md", "markdown", "mdown", "mkd", "mdx"].contains(&ending.as_str()))
}

/// Whether Markdown may well be in it although its name does not say so.
/// `message.txt` is what Discord makes of a message too long to send.
pub(crate) fn may_be_markdown(name: &str) -> bool {
    is_markdown(name) || ending(name).is_none_or(|ending| ending == "txt" || ending == "text")
}

/// The language of a file, by its name, or else by how it starts.
pub(crate) fn language(name: &str, text: &str) -> Option<&'static syntect::parsing::SyntaxReference> {
    let name = name.rsplit(['/', '\\']).next().unwrap_or(name);
    let ending = ending(name);
    let by_ending = match ending.as_deref() {
        Some("txt" | "text" | "log") | None => None,
        Some("svg" | "ui" | "plist" | "qrc") => crate::code::syntax_for("xml"),
        Some("ipynb" | "geojson" | "ndjson" | "jsonl" | "har" | "lock") if name != "Cargo.lock" => crate::code::syntax_for("json"),
        Some(ending) => crate::code::syntax_for(ending),
    };
    let whole = || match name.to_lowercase().as_str() {
        "cargo.lock" => crate::code::syntax_for("toml"),
        "cmakelists.txt" => crate::code::syntax_for("cmake"),
        "dockerfile" | "makefile" | ".bashrc" | ".zshrc" | ".profile" | ".gitconfig" | "pkgbuild" | "gemfile" | "rakefile" => {
            crate::code::by_file_name(name)
        }
        _ => None,
    };
    whole().or(by_ending).or_else(|| by_start(text)).filter(|syntax| syntax.name != "Plain Text")
}

fn by_start(text: &str) -> Option<&'static syntect::parsing::SyntaxReference> {
    let start = text.trim_start();
    // Only what is nothing else: words in brackets start many a log.
    if start.starts_with(['{', '[']) && serde_json::from_str::<serde::de::IgnoredAny>(text).is_ok() {
        return crate::code::syntax_for("json");
    }
    text.lines().next().filter(|line| line.starts_with("#!") || line.starts_with("<?")).and_then(crate::code::by_first_line)
}

/// A file's bytes as text; `None` for what is no text.
pub(crate) fn decode(bytes: &[u8]) -> Option<String> {
    let wide = |bytes: &[u8], unit: fn([u8; 2]) -> u16| {
        let units: Vec<u16> = bytes.chunks_exact(2).map(|pair| unit([pair[0], pair[1]])).collect();
        String::from_utf16_lossy(&units)
    };
    let text = match bytes {
        [0xEF, 0xBB, 0xBF, rest @ ..] => String::from_utf8_lossy(rest).into_owned(),
        // What Windows' programs like to save.
        [0xFF, 0xFE, rest @ ..] => wide(rest, u16::from_le_bytes),
        [0xFE, 0xFF, rest @ ..] => wide(rest, u16::from_be_bytes),
        _ if bytes.contains(&0) => return None,
        _ => match std::str::from_utf8(bytes) {
            Ok(text) => text.to_owned(),
            // Old Western European files: each byte is a letter.
            Err(_) => bytes.iter().map(|byte| char::from(*byte)).collect(),
        },
    };
    Some(text.replace("\r\n", "\n").replace('\r', "\n").replace('\0', "\u{FFFD}"))
}

/// Longer lines are broken: laying one out of a megabyte (some JSON) would
/// hold the window for seconds. Copying the file copies it whole.
const LONGEST_LINE: usize = 2_000;
/// Colouring stops here, the rest is plain.
const MOST_COLOURED: usize = 4 * 1024 * 1024;

/// Pieces on their way, sent some at a time. `send` tells whether anyone is
/// still there for them.
struct Out<'a> {
    pieces: Vec<Piece>,
    bytes: usize,
    send: &'a mut dyn FnMut(Vec<Piece>) -> bool,
    gone: bool,
    /// Nothing is on the last line yet, or nothing at all.
    at_start: bool,
}

impl<'a> Out<'a> {
    fn new(send: &'a mut dyn FnMut(Vec<Piece>) -> bool) -> Self {
        Self { pieces: Vec::new(), bytes: 0, send, gone: false, at_start: true }
    }

    fn put(&mut self, text: &str, look: &Look) {
        if text.is_empty() || self.gone {
            return;
        }
        self.at_start = text.ends_with('\n');
        self.bytes += text.len();
        match self.pieces.last_mut() {
            Some(last) if last.look == *look && last.text.len() < 4_096 => last.text.push_str(text),
            _ => self.pieces.push(Piece { text: text.to_owned(), look: look.clone() }),
        }
        if self.pieces.len() >= 256 || self.bytes >= 16_384 {
            self.flush();
        }
    }

    fn flush(&mut self) {
        self.bytes = 0;
        if !self.pieces.is_empty() && !(self.send)(std::mem::take(&mut self.pieces)) {
            self.gone = true;
        }
    }
}

fn coloured(out: &mut Out, text: &str, syntax: Option<&'static syntect::parsing::SyntaxReference>, dark: bool, look: &Look) {
    let mut colours = syntax.map(|syntax| crate::code::Colours::new(syntax, dark));
    let mut done = 0;
    for line in text.split_inclusive('\n') {
        if out.gone {
            return;
        }
        done += line.len();
        if line.len() > LONGEST_LINE {
            let mut rest = line;
            while !rest.is_empty() {
                let cut = rest.floor_char_boundary(LONGEST_LINE);
                let (now, later) = rest.split_at(cut);
                out.put(now, look);
                if !later.is_empty() && later != "\n" {
                    out.put("\n", look);
                }
                rest = later;
            }
            continue;
        }
        let parts = colours.as_mut().filter(|_| done <= MOST_COLOURED).and_then(|colours| colours.line(line));
        match parts {
            Some(parts) => {
                for part in parts {
                    out.put(part.text, &Look { color: part.color, bold: part.bold, italic: part.italic, ..look.clone() });
                }
            }
            None => out.put(line, look),
        }
    }
}

/// The file as it is, its language coloured.
pub(crate) fn source(name: &str, text: &str, dark: bool, mut send: impl FnMut(Vec<Piece>) -> bool) {
    let mut out = Out::new(&mut send);
    coloured(&mut out, text, language(name, text), dark, &Look::default());
    out.flush();
}

/// Addresses a click may open.
fn openable(address: &str) -> Option<String> {
    ["https://", "http://"].iter().any(|start| address.to_lowercase().starts_with(start)).then(|| address.to_owned())
}

/// HTML in Markdown: what it says, without its tags.
fn without_tags(html: &str) -> String {
    let mut out = String::new();
    let mut rest = html;
    while let Some(at) = rest.find('<') {
        out.push_str(&rest[..at]);
        let tag = &rest[at..];
        let end = if tag.starts_with("<!--") { tag.find("-->").map(|end| end + 3) } else { tag.find('>').map(|end| end + 1) };
        let Some(end) = end else {
            rest = if tag.starts_with("<!--") { "" } else { tag };
            break;
        };
        let lower = tag[..end].to_lowercase();
        if lower.starts_with("<br") || lower.starts_with("</p") || lower.starts_with("</div") || lower.starts_with("</li") {
            out.push('\n');
        }
        rest = &tag[end..];
    }
    out.push_str(rest);
    out
}

struct Table {
    rows: Vec<Vec<String>>,
}

/// The file as formatted Markdown, as GitHub writes it (tables, tasks,
/// strikethrough). Pictures are links only: fetching them would tell whoever
/// keeps them that, when and from where this is read.
pub(crate) fn markdown(text: &str, dark: bool, mut send: impl FnMut(Vec<Piece>) -> bool) {
    let mut out = Out::new(&mut send);
    let options = Options::ENABLE_TABLES | Options::ENABLE_STRIKETHROUGH | Options::ENABLE_TASKLISTS;
    let mut look = Look::default();
    let (mut bold, mut italic, mut strike, mut quotes) = (0u8, 0u8, 0u8, 0u8);
    let mut lists: Vec<Option<u64>> = Vec::new();
    let mut links: Vec<Option<String>> = Vec::new();
    let mut gap = false;
    let mut code: Option<(String, String)> = None;
    let mut html: Option<String> = None;
    let mut table: Option<Table> = None;
    // Before a block: on a line of its own, half a line after the last.
    fn begin(out: &mut Out, gap: &mut bool, look: &Look) {
        if !out.at_start {
            out.put("\n", look);
        }
        if std::mem::take(gap) {
            out.put("\n", &Look { gap: true, ..Look::default() });
        }
    }
    for event in Parser::new_ext(text, options) {
        if out.gone {
            return;
        }
        look.bold = bold > 0;
        look.italic = italic > 0;
        look.strike = strike > 0;
        look.dim = quotes > 0;
        look.depth = quotes.saturating_add(lists.len() as u8);
        look.link = links.last().cloned().flatten();
        // The words of a table are laid out once all are known, of code once
        // its language can be coloured as a whole.
        let words = match &event {
            Event::Text(words) | Event::Code(words) => Some(words.as_ref()),
            Event::SoftBreak | Event::HardBreak => Some(" "),
            _ => None,
        };
        if let Some(words) = words {
            if let Some((_, code)) = &mut code {
                code.push_str(words);
                continue;
            }
            if let Some(cell) = table.as_mut().and_then(|table| table.rows.last_mut()?.last_mut()) {
                cell.push_str(words);
                continue;
            }
        }
        match event {
            Event::Text(words) => out.put(&words, &look),
            Event::Code(words) => out.put(&words, &Look { mono: true, ..look.clone() }),
            Event::SoftBreak => out.put(" ", &look),
            Event::HardBreak => {
                out.put("\n", &look);
                look.bullet = false;
            }
            Event::TaskListMarker(done) => out.put(if done { "☑ " } else { "☐ " }, &look),
            Event::Rule => {
                begin(&mut out, &mut gap, &look);
                out.put(&format!("{}\n", "─".repeat(32)), &Look { dim: true, ..Look::default() });
                gap = true;
            }
            Event::Html(words) => match &mut html {
                Some(html) => html.push_str(&words),
                None => out.put(without_tags(&words).trim(), &look),
            },
            Event::InlineHtml(words) => out.put(&without_tags(&words), &look),
            Event::Start(tag) => match tag {
                Tag::Paragraph => begin(&mut out, &mut gap, &look),
                Tag::Heading { level, .. } => {
                    begin(&mut out, &mut gap, &look);
                    look.heading = match level {
                        HeadingLevel::H1 => 1,
                        HeadingLevel::H2 => 2,
                        HeadingLevel::H3 => 3,
                        HeadingLevel::H4 => 4,
                        HeadingLevel::H5 => 5,
                        HeadingLevel::H6 => 6,
                    };
                }
                Tag::BlockQuote(_) => {
                    begin(&mut out, &mut gap, &look);
                    quotes += 1;
                }
                Tag::CodeBlock(kind) => {
                    begin(&mut out, &mut gap, &look);
                    let language = match kind {
                        CodeBlockKind::Fenced(info) => info.split([' ', ',', '{']).next().unwrap_or_default().to_owned(),
                        CodeBlockKind::Indented => String::new(),
                    };
                    code = Some((language, String::new()));
                }
                Tag::HtmlBlock => html = Some(String::new()),
                Tag::List(first) => {
                    if lists.is_empty() {
                        begin(&mut out, &mut gap, &look);
                    }
                    lists.push(first);
                }
                Tag::Item => {
                    begin(&mut out, &mut gap, &look);
                    look.bullet = true;
                    match lists.last_mut() {
                        Some(Some(number)) => {
                            out.put(&format!("{number}. "), &look);
                            *number += 1;
                        }
                        _ => out.put(if lists.len() % 2 == 1 { "•  " } else { "◦  " }, &look),
                    }
                    // Its first paragraph starts on this line.
                    out.at_start = true;
                }
                Tag::Emphasis => italic += 1,
                Tag::Strong => bold += 1,
                Tag::Strikethrough => strike += 1,
                Tag::Link { dest_url, .. } => links.push(openable(&dest_url)),
                Tag::Image { dest_url, .. } => {
                    let link = openable(&dest_url).or_else(|| links.last().cloned().flatten());
                    out.put("🖼 ", &Look { link: link.clone(), ..look.clone() });
                    links.push(link);
                }
                Tag::Table(_) => {
                    begin(&mut out, &mut gap, &look);
                    table = Some(Table { rows: Vec::new() });
                }
                Tag::TableHead | Tag::TableRow => table.iter_mut().for_each(|table| table.rows.push(Vec::new())),
                Tag::TableCell => table.iter_mut().filter_map(|table| table.rows.last_mut()).for_each(|row| row.push(String::new())),
                _ => {}
            },
            Event::End(tag) => match tag {
                TagEnd::Paragraph | TagEnd::Heading(_) => {
                    if !out.at_start {
                        out.put("\n", &look);
                    }
                    look.heading = 0;
                    look.bullet = false;
                    gap = true;
                }
                TagEnd::BlockQuote(_) => quotes = quotes.saturating_sub(1),
                TagEnd::CodeBlock => {
                    if let Some((language, code)) = code.take() {
                        let look = Look { block: true, mono: true, depth: look.depth, ..Look::default() };
                        coloured(&mut out, &code, crate::code::syntax_for(&language), dark, &look);
                        if !out.at_start {
                            out.put("\n", &look);
                        }
                    }
                    look.bullet = false;
                    gap = true;
                }
                TagEnd::HtmlBlock => {
                    let words = html.take().map(|html| without_tags(&html)).unwrap_or_default();
                    let lines: Vec<&str> = words.lines().map(str::trim).filter(|line| !line.is_empty()).collect();
                    if !lines.is_empty() {
                        begin(&mut out, &mut gap, &look);
                        out.put(&format!("{}\n", lines.join("\n")), &look);
                        gap = true;
                    }
                }
                TagEnd::List(_) => {
                    lists.pop();
                    look.bullet = false;
                    gap = lists.is_empty();
                }
                TagEnd::Item => {
                    if !out.at_start {
                        out.put("\n", &look);
                    }
                    look.bullet = false;
                }
                TagEnd::Emphasis => italic = italic.saturating_sub(1),
                TagEnd::Strong => bold = bold.saturating_sub(1),
                TagEnd::Strikethrough => strike = strike.saturating_sub(1),
                TagEnd::Link | TagEnd::Image => _ = links.pop(),
                TagEnd::Table => {
                    if let Some(table) = table.take() {
                        put_table(&mut out, &table, look.depth);
                    }
                    gap = true;
                }
                _ => {}
            },
            _ => {}
        }
    }
    out.flush();
}

/// A table in letters of one width, its columns below each other.
fn put_table(out: &mut Out, table: &Table, depth: u8) {
    let columns = table.rows.iter().map(Vec::len).max().unwrap_or(0);
    let wide = |column: usize| table.rows.iter().filter_map(|row| row.get(column)).map(|cell| cell.width()).max().unwrap_or(0);
    let widths: Vec<usize> = (0..columns).map(wide).collect();
    let look = Look { mono: true, row: true, depth, ..Look::default() };
    for (at, row) in table.rows.iter().enumerate() {
        let mut line = String::new();
        for (column, width) in widths.iter().enumerate() {
            let cell = row.get(column).map(String::as_str).unwrap_or_default();
            if column > 0 {
                line.push_str(" │ ");
            }
            line.push_str(cell);
            line.push_str(&" ".repeat(width - cell.width()));
        }
        out.put(&format!("{}\n", line.trim_end()), &Look { bold: at == 0, ..look.clone() });
        if at == 0 {
            let rule: Vec<String> = widths.iter().map(|width| "─".repeat(*width)).collect();
            out.put(&format!("{}\n", rule.join("─┼─")), &Look { dim: true, ..look.clone() });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pieces(make: impl FnOnce(&mut dyn FnMut(Vec<Piece>) -> bool)) -> Vec<Piece> {
        let mut all = Vec::new();
        make(&mut |some| {
            all.extend(some);
            true
        });
        all
    }

    fn of_markdown(text: &str) -> Vec<Piece> {
        pieces(|mut send| markdown(text, true, &mut send))
    }

    fn words(pieces: &[Piece]) -> String {
        pieces.iter().filter(|piece| !piece.look.gap).map(|piece| piece.text.as_str()).collect()
    }

    #[test]
    fn text_files_are_told_from_others() {
        for name in ["message.txt", "a.rs", "README.md", "x.LOG", "Dockerfile", "Makefile", "data.json", "pic.svg", "flake.nix", "a.csv"] {
            assert!(is_text(name, None), "{name}");
        }
        assert!(is_text("main.ts", Some("video/mp2t")));
        assert!(is_text("noname", Some("text/plain; charset=utf-8")));
        assert!(is_text("feed", Some("application/rss+xml")));
        assert!(!is_text("noname", None));
        for (name, kind) in [("a.png", "image/png"), ("a.mp4", "video/mp4"), ("a.zip", "application/zip"), ("a.pdf", "application/pdf"), ("a.exe", "application/x-msdos-program")] {
            assert!(!is_text(name, Some(kind)), "{name}");
        }
    }

    #[test]
    fn the_language_is_known_by_name_or_start() {
        let of = |name: &str, text: &str| language(name, text).map(|syntax| syntax.name.as_str());
        assert_eq!(of("a.rs", ""), Some("Rust"));
        assert_eq!(of("message.txt", "hello"), None);
        assert_eq!(of("message.txt", "{\"a\": [1]}"), Some("JSON"));
        assert_eq!(of("message.txt", "[12:00] hello"), None);
        assert_eq!(of("run", "#!/usr/bin/env python3\n"), Some("Python"));
        assert_eq!(of("CMakeLists.txt", ""), Some("CMake"));
        assert!(of("Dockerfile", "").is_some() && of("Makefile", "").is_some());
    }

    #[test]
    fn bytes_become_text() {
        assert_eq!(decode("naïve\r\nx".as_bytes()).unwrap(), "naïve\nx");
        assert_eq!(decode(b"\xEF\xBB\xBFx").unwrap(), "x");
        assert_eq!(decode(b"\xFF\xFEh\0i\0").unwrap(), "hi");
        assert_eq!(decode(b"caf\xE9").unwrap(), "café");
        assert_eq!(decode(b"MZ\0\x01"), None);
    }

    #[test]
    fn the_source_is_whole_and_coloured() {
        let text = "fn main() {\n    let x = \"é\";\n}\n\n";
        let all = pieces(|mut send| source("a.rs", text, true, &mut send));
        assert_eq!(words(&all), text);
        assert!(all.iter().any(|piece| piece.look.color.is_some()));
        // One line far too long: broken, with nothing lost.
        let long = "é".repeat(5_000);
        let all = words(&pieces(|mut send| source("a.txt", &long, true, &mut send)));
        assert_eq!(all.replace('\n', ""), long);
        assert!(all.lines().all(|line| line.len() <= LONGEST_LINE));
    }

    #[test]
    fn it_stops_once_nobody_is_there() {
        let mut sent = 0;
        source("a.txt", &"x\n".repeat(200_000), true, |_| {
            sent += 1;
            false
        });
        assert_eq!(sent, 1);
    }

    #[test]
    fn markdown_is_formatted() {
        let all = of_markdown("# Title\n\nSome **bold** and *slanted* `code` [here](https://a.b) [no](file.md).\n\n- one\n- two\n  1. in\n\n```rust\nfn f() {}\n```\n\n> said\n");
        assert_eq!(words(&all), "Title\nSome bold and slanted code here no.\n•  one\n•  two\n1. in\nfn f() {}\nsaid\n");
        let look = |text: &str| &all.iter().find(|piece| piece.text.contains(text)).unwrap_or_else(|| panic!("no {text}")).look;
        assert_eq!(look("Title").heading, 1);
        assert!(look("bold").bold && look("slanted").italic && look("code").mono);
        assert_eq!(look("here").link.as_deref(), Some("https://a.b"));
        assert_eq!(look("no").link, None);
        assert!(look("one").bullet && look("one").depth == 1 && look("1. in").depth == 2);
        assert!(all.iter().any(|piece| piece.look.block && piece.look.color.is_some()));
        assert!(look("said").dim && !look("Some").bold);
    }

    #[test]
    fn tables_tasks_and_html() {
        let all = of_markdown("| a | long |\n|---|---|\n| 日本 | x |\n\n- [x] done\n- [ ] not\n\n<p align=\"center\"><b>Hi</b></p>\n<!-- no -->\n\n![pic](https://a.b/c.png)\n");
        let text = words(&all);
        assert!(text.contains("a    │ long\n─────┼─────\n日本 │ x\n"), "{text}");
        assert!(text.contains("☑ done\n") && text.contains("☐ not\n"));
        assert!(text.contains("Hi\n") && !text.contains('<') && !text.contains("no --"));
        assert!(text.contains("🖼 pic"));
    }
}
