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
pub fn background() -> Color {
    let settings = theme().settings;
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
    theme: SyntectTheme,
    /// The lines already highlighted, keyed by `(file name, line index)`.
    lines: HashMap<(String, usize), StyledLine>,
}

/// winc's light syntax palette as a syntect theme: the token colours of
/// winc's 「晴空」 (its `LIGHT_TOKENS.syntax`), mapped onto TextMate scopes
/// the way winc's own token kinds map. One 色相 per meaning -- keywords
/// navy, strings green, numbers blue, functions teal, builtins purple,
/// comments grey, decorators olive -- so the eye tells them apart by hue
/// before it reads the word.
fn winc_light() -> SyntectTheme {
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

    // winc 「晴空」 palette (palettes.rs):
    //   text 080808, keyword 0033B3, builtin 871094, string 057414,
    //   number 1750EB, comment 767676, function 00627A,
    //   decorator 736207, property 871094, interpolation 0033B3.
    Theme {
        name: Some("winc-light".to_string()),
        author: None,
        settings: ThemeSettings {
            foreground: Some(rgb(0x080808)),
            background: Some(rgb(0xffffff)),
            ..ThemeSettings::default()
        },
        // Order matters: specific after general (later items win).
        scopes: vec![
            // Comments: grey, italic as in most editors.
            item("comment", 0x767676, true),
            // Strings, including the regex of some languages.
            item("string", 0x057414, false),
            item("constant.character", 0x057414, false),
            // Numbers and other constants (true/false/nil).
            item("constant.numeric", 0x1750eb, false),
            item("constant.language", 0x871094, false),
            // Keywords: control flow, storage (def/class/let), operators.
            item("keyword", 0x0033b3, false),
            item("storage", 0x0033b3, false),
            item("keyword.operator", 0x0033b3, false),
            // Builtins and type names: purple.
            item("support", 0x871094, false),
            item("entity.name.type", 0x871094, false),
            item("entity.name.class", 0x871094, false),
            item("support.type", 0x871094, false),
            // Functions: teal (after support, so support.function is teal).
            item("entity.name.function", 0x00627a, false),
            item("support.function", 0x00627a, false),
            item("meta.function-call", 0x00627a, false),
            // Decorators, attributes: olive.
            item("meta.annotation", 0x736207, false),
            item("storage.type.annotation", 0x736207, false),
            item("entity.other.attribute-name", 0x736207, false),
            // Properties and object keys: purple.
            item("variable.other.property", 0x871094, false),
            item("meta.object-literal.key", 0x871094, false),
            item("variable.other.member", 0x871094, false),
            // The shebang of a script is a comment.
            item("comment.line.number-sign", 0x767676, true),
            // Tags in markup: keyword-coloured.
            item("entity.name.tag", 0x0033b3, false),
            // Headings in markdown.
            item("markup.heading", 0x0033b3, false),
            item("markup.bold", 0x0033b3, false),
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
            // winc's light palette (its 「晴空」 theme, palettes.rs): navy
            // keywords, green strings, blue numbers, teal functions,
            // purple builtins, grey comments -- the syntax colours of the
            // editor this app is compared against, on the white card the
            // rest of the interface uses (R8).
            theme: winc_light(),
            lines: HashMap::new(),
        })
    })
}

/// The theme, for the ground colour.
fn theme() -> SyntectTheme {
    cache()
        .lock()
        .expect("the highlight cache is not poisoned")
        .theme
        .clone()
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
    if lines.is_empty() || index >= lines.len() {
        return None;
    }
    // The key carries a digest of the file's text as well as its name:
    // two files with the same name in different directories would
    // otherwise share cached lines -- one file's colours on another
    // (R8, the bug this replaces).
    let key = (format!("{file_name}#{:x}", text_digest(lines)), index);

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
        (cache.theme.clone(), cache.syntaxes.clone())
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
            .entry((format!("{file_name}#{:x}", text_digest(lines)), at))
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
            .filter(|colour| *colour != background())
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
        // winc 「晴空」's keyword colour.
        let keyword = Color {
            r: 0x00 as f32 / 255.0,
            g: 0x33 as f32 / 255.0,
            b: 0xb3 as f32 / 255.0,
            a: 1.0,
        };
        assert!(
            styled.runs.iter().any(|(_, colour)| *colour == keyword),
            "def after the docstring must be keyword-coloured: {:?}",
            styled.runs
        );
    }
}
