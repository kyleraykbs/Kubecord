//! Discord's fonts, which are not shipped with Kubecord: they come from its
//! public web app, once, without any account details.

use std::path::{Path, PathBuf};
use std::sync::LazyLock;

const WEB_APP: &str = "https://discord.com/app";
/// Stylesheets read at most while looking for the font. The faces sit in the
/// main stylesheet, which the page links near the end, so the list is read
/// from the end.
const MAX_STYLESHEETS: usize = 40;
static STYLESHEET: LazyLock<regex::Regex> =
    LazyLock::new(|| regex::Regex::new(r"/assets/[A-Za-z0-9._-]+\.css").unwrap());
static FONT_FACE: LazyLock<regex::Regex> =
    LazyLock::new(|| regex::Regex::new(r"@font-face\s*\{([^}]*)\}").unwrap());

/// One `@font-face` of gg sans: its weight, whether italic, and its file.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Face {
    pub weight: u32,
    pub italic: bool,
    pub url: String,
}

impl Face {
    pub fn file_name(&self) -> String {
        format!(
            "gg-sans-{}{}.ttf",
            self.weight,
            if self.italic { "-italic" } else { "" }
        )
    }
}

/// The page's stylesheets, last first (the main one, with the fonts, is
/// linked near the end).
pub fn stylesheet_urls(html: &str) -> Vec<String> {
    let mut seen = std::collections::HashSet::new();
    let mut urls: Vec<String> = STYLESHEET
        .find_iter(html)
        .map(|found| format!("https://discord.com{}", found.as_str()))
        .filter(|url| seen.insert(url.clone()))
        .collect();
    urls.reverse();
    urls
}

/// The faces of `family` in a stylesheet.
pub fn faces_of(css: &str, family: &str) -> Vec<Face> {
    let property = |block: &str, name: &str| -> Option<String> {
        block.split(';').find_map(|declaration| {
            let (key, value) = declaration.split_once(':')?;
            (key.trim() == name).then(|| value.trim().trim_matches(['"', '\'']).to_owned())
        })
    };
    FONT_FACE
        .captures_iter(css)
        .filter_map(|capture| {
            let block = &capture[1];
            if property(block, "font-family")? != family {
                return None;
            }
            let weight = property(block, "font-weight")?.parse().ok()?;
            let italic = property(block, "font-style").as_deref() == Some("italic");
            let src = property(block, "src")?;
            let path = src
                .split("url(")
                .nth(1)?
                .split(')')
                .next()?
                .trim_matches(['"', '\'']);
            path.ends_with(".woff2").then(|| Face {
                weight,
                italic,
                url: if path.starts_with("http") {
                    path.to_owned()
                } else {
                    format!("https://discord.com{path}")
                },
            })
        })
        .collect()
}

pub fn font_dir() -> Option<PathBuf> {
    kc_core::paths::cache_dir().ok().map(|dir| dir.join("fonts"))
}

/// What `find` makes of the first of the web app's stylesheets it knows.
pub async fn find_faces<T>(find: impl Fn(&str) -> Option<T>) -> Result<T, String> {
    let html = kc_http::cdn::fetch(WEB_APP)
        .await
        .map_err(|error| format!("could not load Discord's web app: {error}"))?;
    let html = String::from_utf8_lossy(&html);
    for url in stylesheet_urls(&html).into_iter().take(MAX_STYLESHEETS) {
        let Ok(css) = kc_http::cdn::fetch(&url).await else {
            continue;
        };
        if let Some(found) = find(&String::from_utf8_lossy(&css)) {
            return Ok(found);
        }
    }
    Err("Discord's web app no longer lists the font where expected".to_owned())
}

/// Downloads the font at `url` to `path`, in the form Pango takes.
pub async fn fetch_face(url: &str, path: &Path) -> Result<(), String> {
    let bytes = kc_http::cdn::fetch(url)
        .await
        .map_err(|error| format!("could not download the font: {error}"))?;
    // Pango will not use a font inside a WOFF wrapper: unwrap it.
    let bytes = woff2_patched::convert_woff2_to_ttf(&mut bytes.as_slice())
        .map_err(|error| format!("could not unpack the font: {error}"))?;
    // Write under a temporary name so a half-written file is never used.
    let partial = path.with_extension("part");
    let folder = path.parent().unwrap_or(path);
    let written = async {
        tokio::fs::create_dir_all(folder).await?;
        tokio::fs::write(&partial, &bytes).await?;
        tokio::fs::rename(&partial, path).await
    };
    written.await.map_err(|error| format!("could not save the font: {error}"))
}

/// One of the fonts a name can have.
pub struct NameFont {
    /// Discord's number for it.
    pub id: u32,
    /// Its name in Discord's stylesheet, and inside the file.
    pub listed: &'static str,
    pub family: &'static str,
    /// The only weight it has: asking for another has it smeared.
    pub weight: u32,
    /// Discord's space between letters, in thousandths of the size.
    pub spacing: u32,
}

const fn font(id: u32, listed: &'static str, weight: u32, spacing: u32) -> NameFont {
    NameFont { id, listed, family: listed, weight, spacing }
}

/// 11 is the usual font. 1, 2, 5 and 9 are no longer in use: Discord too
/// draws those names in the usual one.
pub const NAME_FONTS: [NameFont; 12] = [
    font(3, "Sakura", 400, 40),
    font(4, "Jellybean", 400, 0),
    font(6, "Modern", 500, 10),
    font(7, "Medieval", 400, 20),
    font(8, "8Bit", 500, 20),
    font(10, "Vampyre", 400, 10),
    font(12, "Tempo", 600, 30),
    font(13, "Monkey Bars", 700, 0),
    font(14, "Mainframe", 700, 30),
    font(15, "Headbang", 400, 0),
    font(16, "Journal", 700, 0),
    NameFont { id: 17, listed: "Pricedown", family: "Pricedown For Discord", weight: 700, spacing: 0 },
];

pub fn name_font_file(dir: &Path, font: &NameFont) -> PathBuf {
    dir.join(format!("name-{}.ttf", font.id))
}

/// Downloads the fonts not in `dir` yet. One that fails is left for later.
pub async fn download_name_fonts(dir: PathBuf) -> Result<(), String> {
    let missing: Vec<&NameFont> = NAME_FONTS.iter().filter(|font| !name_font_file(&dir, font).exists()).collect();
    let found = find_faces(|css| {
        let faces: Vec<(&NameFont, String)> = missing
            .iter()
            .filter_map(|font| Some((*font, faces_of(css, font.listed).into_iter().next()?.url)))
            .collect();
        (!faces.is_empty()).then_some(faces)
    })
    .await?;
    for (font, url) in found {
        if let Err(error) = fetch_face(&url, &name_font_file(&dir, font)).await {
            tracing::warn!(%error, font = font.listed, "a name font did not come");
        }
    }
    Ok(())
}

