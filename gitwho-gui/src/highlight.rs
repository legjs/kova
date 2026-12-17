//! Syntax highlighting for the file preview, with syntect.
//!
//! winc's own themes are compiled into its binary and cannot be read out
//! in one piece; its light theme is a VS Code-style paper theme, and
//! syntect's `InspiredGitHub` is the same manner -- paper ground, low
//! saturation, one accent per meaning. That is the scheme the preview
//! uses (the prototype's one visual reference for code, winc, translated
//! to the library the GUI can actually carry).
//!
//! The syntax set is two-face's: syntect's own dump holds 75 languages
//! and no TOML, TypeScript, Swift, Kotlin or Dockerfile -- a preview that
//! colours Rust but not the project's own Cargo.toml is half a preview
//! (R8). Two-face's set holds 228, and is the same pure-Rust backend.
//!
//! The highlighter is a process-wide singleton: the syntax set and theme
//! are built once (they cost tens of milliseconds), and every frame after
//! the first reads the cache. A line is highlighted on demand and kept in
//! the cache, because a preview is scrolled, not re-tokenized.

use std::collections::HashMap;
use std::path::Path;
use std::sync::{Mutex, OnceLock};

use cpui::Color;
use syntect::easy::HighlightLines;
use syntect::highlighting::Theme as SyntectTheme;
use syntect::parsing::{SyntaxReference, SyntaxSet};

/// The theme's paper ground, for the pane behind the highlighted lines.
pub fn background(dark: bool) -> Color {
    let settings = theme(dark).settings;
    let rgb = settings
        .background
        .map(|color| Color::hex((color.r as u32) << 16 | (color.g as u32) << 8 | color.b as u32));
    rgb.unwrap_or_else(|| Color::hex(0xf8f8f8))
}

/// A cache of a line's runs: the text and its colour, already in the
/// theme's palette.
#[derive(Clone, Debug)]
pub struct StyledLine {
    /// The runs of one line: `(text, colour)`.
    pub runs: Vec<(String, Color)>,
}

struct Cache {
    syntaxes: SyntaxSet,
    light: SyntectTheme,
    dark: SyntectTheme,
    /// The lines already highlighted, keyed by theme, file digest and line.
    lines: HashMap<(bool, String, usize), StyledLine>,
}

/// A syntax palette as a syntect theme, mapped onto TextMate scopes the
/// way an editor's token kinds map.
struct Palette {
    text: u32,
    keyword: u32,
    builtin: u32,
    string: u32,
    number: u32,
    comment: u32,
    function: u32,
    decorator: u32,
    property: u32,
}

/// The light theme: GitHub Light's palette -- ink grey text, red
/// keywords, navy strings, blue numbers/properties, purple functions,
/// orange-brown types, grey italic comments. The previous winc 晴空
/// colours (pure blue keywords, green strings) read harsh on white.
const LIGHT_PALETTE: Palette = Palette {
    text: 0x24292f,
    keyword: 0xcf222e,
    builtin: 0x953800,
    string: 0x0a3069,
    number: 0x0550ae,
    comment: 0x6e7781,
    function: 0x8250df,
    decorator: 0x953800,
    property: 0x0550ae,
};

/// winc 「墨蓝」 (DARK_TOKENS.syntax, palettes.rs).
const DARK_PALETTE: Palette = Palette {
    text: 0xbcbec4,
    keyword: 0xcf8e6d,
    builtin: 0xc77dbb,
    string: 0x6aab73,
    number: 0x2aacb8,
    comment: 0x7a7e85,
    function: 0x56a8f5,
    decorator: 0xb3ae60,
    property: 0xc77dbb,
};

fn winc_theme(p: &Palette, name: &str, background: u32) -> SyntectTheme {
    use syntect::highlighting::{
        Color as SColor, FontStyle, StyleModifier, Theme, ThemeItem, ThemeSettings,
    };

    fn rgb(hex: u32) -> SColor {
        SColor {
            r: (hex >> 16) as u8,
            g: (hex >> 8) as u8,
            b: hex as u8,
            a: 255,
        }
    }
    fn item(scope: &str, hex: u32, italic: bool) -> ThemeItem {
        ThemeItem {
            scope: scope.parse().expect("a scope selector"),
            style: StyleModifier {
                foreground: Some(rgb(hex)),
                background: None,
                font_style: if italic {
                    Some(FontStyle::ITALIC)
                } else {
                    None
                },
            },
        }
    }

    Theme {
        name: Some(name.to_string()),
        author: None,
        settings: ThemeSettings {
            foreground: Some(rgb(p.text)),
            background: Some(rgb(background)),
            ..ThemeSettings::default()
        },
        // Order matters: specific after general (later items win).
        scopes: vec![
            // Comments: grey, italic as in most editors.
            item("comment", p.comment, true),
            // Strings, including the regex of some languages.
            item("string", p.string, false),
            item("constant.character", p.string, false),
            // Numbers and other constants (true/false/nil).
            item("constant.numeric", p.number, false),
            item("constant.language", p.builtin, false),
            // Keywords: control flow, storage (def/class/let), operators.
            item("keyword", p.keyword, false),
            item("storage", p.keyword, false),
            item("keyword.operator", p.keyword, false),
            // Builtins and type names.
            item("support", p.builtin, false),
            item("entity.name.type", p.builtin, false),
            item("entity.name.class", p.builtin, false),
            item("support.type", p.builtin, false),
            // Functions (after support, so support.function is the function hue).
            item("entity.name.function", p.function, false),
            item("support.function", p.function, false),
            item("meta.function-call", p.function, false),
            // Decorators, attributes.
            item("meta.annotation", p.decorator, false),
            item("storage.type.annotation", p.decorator, false),
            item("entity.other.attribute-name", p.decorator, false),
            // Properties and object keys.
            item("variable.other.property", p.property, false),
            item("meta.object-literal.key", p.property, false),
            item("variable.other.member", p.property, false),
            // The shebang of a script is a comment.
            item("comment.line.number-sign", p.comment, true),
            // Tags in markup.
            item("entity.name.tag", p.keyword, false),
            // Headings in markdown.
            item("markup.heading", p.keyword, false),
            item("markup.bold", p.keyword, false),
        ],
    }
}

static CACHE: OnceLock<Mutex<Cache>> = OnceLock::new();

/// The cache, built on first use: the syntax set from the defaults, the
/// theme from syntect's own InspiredGitHub.
fn cache() -> &'static Mutex<Cache> {
    CACHE.get_or_init(|| {
        Mutex::new(Cache {
            syntaxes: two_face::syntax::extra_newlines(),
            // Two palettes: GitHub Light on white paper, and winc's
            // 「墨蓝」 dark tokens on its card ground.
            light: winc_theme(&LIGHT_PALETTE, "kova-light", 0xffffff),
            dark: winc_theme(&DARK_PALETTE, "winc-dark", 0x181a1e),
            lines: HashMap::new(),
        })
    })
}

/// The theme of one appearance.
fn theme(dark: bool) -> SyntectTheme {
    let cache = cache();
    let cache = cache.lock().expect("the highlight cache is not poisoned");
    if dark {
        cache.dark.clone()
    } else {
        cache.light.clone()
    }
}

/// The syntax for a file, by its name's extension; plain text when the
/// name names nothing syntect knows -- a file whose language is not
/// recognized is still a file to read.
///
/// The lock is taken and released here, and the answer is a clone: the
/// caller may already hold the cache's lock, and std's Mutex is not
/// reentrant -- a second lock inside the first is a deadlock, and it is
/// the kind that only shows under the tests that run in parallel (R8).
fn syntax_for(file_name: &str) -> SyntaxReference {
    let cache = cache();
    let cache = cache.lock().expect("the highlight cache is not poisoned");
    cache
        .syntaxes
        .find_syntax_by_extension(
            Path::new(file_name)
                .extension()
                .and_then(|e| e.to_str())
                .unwrap_or(""),
        )
        .or_else(|| {
            cache.syntaxes.find_syntax_by_extension(
                Path::new(file_name)
                    .file_name()
                    .and_then(|n| n.to_str())
                    .unwrap_or(""),
            )
        })
        .cloned()
        .unwrap_or_else(|| cache.syntaxes.find_syntax_plain_text().clone())
}

/// A cheap digest of a file's lines: its length and a sample of lines
/// from the top, middle and bottom. Enough to tell two files apart
/// without hashing megabytes per requested line.
fn text_digest(lines: &[String]) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    lines.len().hash(&mut hasher);
    if let Some(first) = lines.first() {
        first.hash(&mut hasher);
    }
    if let Some(last) = lines.last() {
        last.hash(&mut hasher);
    }
    if lines.len() > 2 {
        lines[lines.len() / 2].hash(&mut hasher);
    }
    hasher.finish()
}

/// Highlights `line` of `file_name`, or returns `None` when it is not
/// worth colouring (the file's language is plain text).
///
/// Highlighting one line alone would mis-tokenize multi-line constructs
/// (a block comment, a triple-quoted string), so the whole file is fed
/// to the highlighter the first time any of its lines is asked for; the
/// per-line results are kept in the cache. `lines` is the file's whole
/// text, line by line, as the preview read it.
pub fn line(file_name: &str, index: usize, lines: &[String]) -> Option<StyledLine> {
    line_for(false, file_name, index, lines)
}

/// Highlights `line` in the chosen appearance: the light and dark themes
/// keep separate caches, so switching the appearance never reads the
/// other theme's colours.
pub fn line_for(dark: bool, file_name: &str, index: usize, lines: &[String]) -> Option<StyledLine> {
    if lines.is_empty() || index >= lines.len() {
        return None;
    }
    // The key carries a digest of the file's text as well as its name:
    // two files with the same name in different directories would
    // otherwise share cached lines -- one file's colours on another
    // (R8, the bug this replaces).
    let key = (dark, format!("{file_name}#{:x}", text_digest(lines)), index);

    // The cached answer, if this line was asked for before. The lock is
    // held for the lookup and released before any highlighting happens:
    // the highlighting itself takes no lock, and holding one across it
    // would serialize every file's first paint behind the slowest one.
    {
        let cache = cache();
        let cache = cache.lock().expect("the highlight cache is not poisoned");
        if let Some(styled) = cache.lines.get(&key) {
            return Some(styled.clone());
        }
    }

    // What the highlighter needs, cloned out from under the lock: the
    // syntax of this file's name, the theme, and the syntax set the
    // highlighter resolves references against.
    let syntax = syntax_for(file_name);
    let (theme, syntaxes) = {
        let cache = cache();
        let cache = cache.lock().expect("the highlight cache is not poisoned");
        let theme = if dark {
            cache.dark.clone()
        } else {
            cache.light.clone()
        };
        (theme, cache.syntaxes.clone())
    };

    // Highlight the whole file once; feed every line, so later lines see
    // the state the earlier ones left (a construct that opened on line 3
    // is still open on line 5).
    let mut highlighted: Vec<StyledLine> = Vec::with_capacity(lines.len());
    let mut highlighter = HighlightLines::new(&syntax, &theme);
    for text in lines {
        // The syntax set is the *newlines* one: its rules expect every
        // line to end with a newline, and a line without one leaves the
        // state machine stuck mid-rule -- a Python docstring, opened on
        // one line, never closes and the rest of the file tints as
        // string/comment (the bug this replaces). The newline fed, the
        // runs trimmed back off.
        let fed = if text.ends_with('\n') {
            text.clone()
        } else {
            format!("{text}\n")
        };
        let ranges = highlighter
            .highlight_line(&fed, &syntaxes)
            .unwrap_or_default();
        let mut runs: Vec<(String, cpui::Color)> = ranges
            .into_iter()
            .map(|(style, text)| (text.to_string(), to_color(style.foreground)))
            .collect();
        // The fed newline comes back as a run; take it off the end so the
        // runs join to the line as the file has it.
        if let Some((last, colour)) = runs.last_mut() {
            if let Some(trimmed) = last.strip_suffix('\n') {
                let trimmed = trimmed.to_string();
                if trimmed.is_empty() {
                    let colour = *colour;
                    runs.pop();
                    let _ = colour;
                } else {
                    *last = trimmed;
                }
            }
        }
        highlighted.push(StyledLine { runs });
    }

    // Keep what was highlighted, and answer from it.
    let cache = cache();
    let mut cache = cache.lock().expect("the highlight cache is not poisoned");
    for (at, styled) in highlighted.into_iter().enumerate() {
        cache
            .lines
            .entry((dark, format!("{file_name}#{:x}", text_digest(lines)), at))
            .or_insert(styled);
    }
    cache.lines.get(&key).cloned()
}

/// syntect's RGB, as a CPUI colour.
fn to_color(rgb: syntect::highlighting::Color) -> Color {
    Color::hex((rgb.r as u32) << 16 | (rgb.g as u32) << 8 | rgb.b as u32)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A line of Rust comes back in more than one colour: the keywords and
    /// the identifiers are not painted the same.
    #[test]
    fn a_rust_line_is_painted_in_more_than_one_colour() {
        let lines = vec!["fn main() {}".to_string()];
        let styled = line("main.rs", 0, &lines).expect("the line is highlighted");
        let colours: Vec<Color> = styled
            .runs
            .iter()
            .map(|(_, colour)| *colour)
            .filter(|colour| *colour != background(false))
            .collect();
        assert!(
            colours.len() >= 2,
            "keywords and identifiers must differ: {:?}",
            styled.runs
        );
        // And the runs join back to the line's text.
        let joined: String = styled.runs.iter().map(|(text, _)| text.as_str()).collect();
        assert_eq!(joined, "fn main() {}");
    }

    /// A file whose extension names nothing syntect knows is plain text:
    /// one run, the theme's plain foreground.
    #[test]
    fn an_unknown_extension_is_plain_text() {
        let lines = vec!["just words".to_string()];
        let styled = line("no-extension", 0, &lines).expect("the line is still returned");
        assert_eq!(styled.runs.len(), 1, "plain text is one run");
    }

    /// The dark theme paints with winc's dark syntax colours and is not
    /// confused with the light one (separate caches): a keyword is
    /// CF8E6D on dark against CF222E on light.
    #[test]
    fn the_dark_theme_has_its_own_colours() {
        let lines = vec!["def main():".to_string()];
        let light = line_for(false, "d.py", 0, &lines).expect("light");
        let dark = line_for(true, "d.py", 0, &lines).expect("dark");
        let dark_keyword = Color {
            r: 0xcf as f32 / 255.0,
            g: 0x8e as f32 / 255.0,
            b: 0x6d as f32 / 255.0,
            a: 1.0,
        };
        assert!(
            dark.runs.iter().any(|(_, c)| *c == dark_keyword),
            "dark keyword CF8E6D: {:?}",
            dark.runs
        );
        assert_ne!(
            light
                .runs
                .iter()
                .map(|(_, c)| (c.r, c.g, c.b))
                .collect::<Vec<_>>(),
            dark.runs
                .iter()
                .map(|(_, c)| (c.r, c.g, c.b))
                .collect::<Vec<_>>(),
            "the two themes must not share the cached colours"
        );
    }

    /// The light theme paints with the GitHub Light palette: a Python
    /// keyword comes out red (CF222E), a string navy (0A3069), and text
    /// ink-grey (24292F) -- not the old pure-blue/green 晴空 colours.
    #[test]
    fn the_light_theme_uses_the_github_light_palette() {
        let lines = vec!["def main():".to_string(), "    return \"hi\"".to_string()];
        let first = line_for(false, "l.py", 0, &lines).expect("line 0");
        let keyword = cpui::Color::hex(0xcf222e);
        assert!(
            first.runs.iter().any(|(_, colour)| *colour == keyword),
            "light keywords are CF222E: {:?}",
            first.runs
        );
        let second = line_for(false, "l.py", 1, &lines).expect("line 1");
        let string = cpui::Color::hex(0x0a3069);
        assert!(
            second.runs.iter().any(|(_, colour)| *colour == string),
            "light strings are 0A3069: {:?}",
            second.runs
        );
        let text = cpui::Color::hex(0x24292f);
        assert!(
            first.runs.iter().any(|(_, colour)| *colour == text)
                || second.runs.iter().any(|(_, colour)| *colour == text),
            "body text is ink-grey 24292F"
        );
    }

    /// The same line is highlighted once: the second ask returns the
    /// cached value, which is the same answer.
    #[test]
    fn the_second_ask_is_the_cached_first() {
        let lines = vec!["let x = 1;".to_string()];
        let first = line("cached.rs", 0, &lines).expect("highlighted");
        let second = line("cached.rs", 0, &lines).expect("cached");
        assert_eq!(first.runs.len(), second.runs.len());
    }

    /// The syntax set covers the languages the project itself is written
    /// in: TOML was missing from syntect's own dump, and a preview that
    /// cannot colour the project's own Cargo.toml is half a preview (R8).
    #[test]
    fn the_syntax_set_covers_the_projects_own_languages() {
        let cache = cache();
        let cache = cache.lock().expect("the highlight cache is not poisoned");
        for (extension, language) in [
            ("toml", "TOML"),
            ("ts", "TypeScript"),
            ("swift", "Swift"),
            ("kt", "Kotlin"),
            ("dockerfile", "Dockerfile"),
        ] {
            let found = cache
                .syntaxes
                .find_syntax_by_extension(extension)
                .map(|syntax| syntax.name.clone());
            assert_eq!(
                found.as_deref(),
                Some(language),
                "{extension} must highlight as {language}"
            );
        }
    }
}

#[cfg(test)]
mod newline_tests {
    use super::*;

    /// A docstring opened on one line and closed later must not tint the
    /// rest of the file as comment: the newlines syntax set needs every
    /// fed line to end with a newline, or its state machine sticks
    /// mid-rule (the bug this pins -- a real 36-line python file came
    /// out all comment-grey).
    #[test]
    fn a_docstring_does_not_swallow_the_rest_of_the_file() {
        let lines: Vec<String> = vec![
            "import argparse".to_string(),
            "\"\"\"doc".to_string(),
            "still doc".to_string(),
            "\"\"\"".to_string(),
            "def main():".to_string(),
        ];
        let styled = line("doc.py", 4, &lines).expect("highlighted");
        // The light theme's keyword colour (GitHub Light red CF222E).
        let keyword = Color::hex(0xcf222e);
        assert!(
            styled.runs.iter().any(|(_, colour)| *colour == keyword),
            "def after the docstring must be keyword-coloured: {:?}",
            styled.runs
        );
    }
}
