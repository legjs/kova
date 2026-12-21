//! The GUI's own settings: appearance and the editor's display.
//!
//! Kept in `gui.toml` beside `accounts.toml` -- kova's own state, not the
//! CLI's. A missing or unreadable file falls back to the defaults the
//! interface has always had; a bad value falls back field by field, so one
//! typo cannot reset everything (R8).

use std::path::{Path, PathBuf};

use cpui::Appearance;

/// The code preview's display settings.
#[derive(Debug, Clone, PartialEq)]
pub struct EditorSettings {
    /// The monospaced family. CPUI fixes its font set at startup, so a
    /// change applies on the next launch (the settings page says so).
    pub font: String,
    /// The code and gutter text size, in logical pixels.
    pub font_size: f32,
    /// One line's height, in logical pixels (gutter and code share it).
    pub line_height: f32,
    /// The text weight: 300 light, 400 regular, 500 medium, 600 semibold.
    pub font_weight: u16,
    /// How many columns one tab becomes when drawn.
    pub tab_size: u8,
    /// Whether the line-number gutter is shown.
    pub line_numbers: bool,
    /// Whether the code minimap is drawn at the right of the preview.
    pub minimap: bool,
}

impl Default for EditorSettings {
    fn default() -> Self {
        EditorSettings {
            font: "Menlo".to_string(),
            font_size: 11.5,
            line_height: 24.0,
            font_weight: 400,
            tab_size: 4,
            line_numbers: true,
            minimap: true,
        }
    }
}

/// Everything kova remembers between runs.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Settings {
    /// The chosen appearance; `None` follows the system.
    pub appearance: Option<Appearance>,
    /// The saved interface language; `None` follows the system locale at
    /// startup (the default), and an explicit choice overrides it.
    pub language: Option<crate::i18n::Lang>,
    /// The saved CLI output language (the same file's `[cli] language`,
    /// read by `kova`/`kv`); `None` follows the system.
    pub cli_language: Option<crate::i18n::Lang>,
    pub editor: EditorSettings,
}

impl Settings {
    /// The settings file beside the accounts file, if there is one.
    pub fn path_for(config: Option<&Path>) -> Option<PathBuf> {
        Some(config?.parent()?.join("gui.toml"))
    }

    /// Reads the file at `path`; any failure is the defaults, as a fresh
    /// install has no settings file at all.
    pub fn load(path: &Path) -> Settings {
        let Ok(text) = std::fs::read_to_string(path) else {
            return Settings::default();
        };
        Settings::parse(&text)
    }

    /// The settings a `gui.toml` document holds: each field on its own, so
    /// an unreadable one does not take the others down with it.
    pub fn parse(text: &str) -> Settings {
        let Ok(document) = text.parse::<toml_edit::DocumentMut>() else {
            return Settings::default();
        };
        let mut settings = Settings::default();
        if let Some(appearance) = document
            .get("appearance")
            .and_then(|item| item.as_str())
            .and_then(appearance_from_str)
        {
            settings.appearance = Some(appearance);
        }
        if let Some(code) = document.get("language").and_then(|item| item.as_str()) {
            if !code.eq_ignore_ascii_case("system") {
                settings.language = crate::i18n::Lang::from_code(code);
            }
        }
        if let Some(code) = document
            .get("cli")
            .and_then(|cli| cli.get("language"))
            .and_then(|item| item.as_str())
        {
            if !code.eq_ignore_ascii_case("system") {
                settings.cli_language = crate::i18n::Lang::from_code(code);
            }
        }
        if let Some(editor) = document.get("editor").and_then(|item| item.as_table_like()) {
            let mut out = EditorSettings::default();
            if let Some(font) = editor.get("font").and_then(|item| item.as_str()) {
                if !font.trim().is_empty() {
                    out.font = font.trim().to_string();
                }
            }
            // Whole numbers may be written either way (`14` or `14.0`):
            // toml_edit reads an unadorned integer as an integer.
            let as_f64 = |item: &toml_edit::Item| {
                item.as_float()
                    .or_else(|| item.as_integer().map(|value| value as f64))
            };
            if let Some(size) = editor.get("font_size").and_then(as_f64) {
                if (6.0..=40.0).contains(&size) {
                    out.font_size = size as f32;
                }
            }
            if let Some(height) = editor.get("line_height").and_then(as_f64) {
                if (10.0..=80.0).contains(&height) {
                    out.line_height = height as f32;
                }
            }
            if let Some(weight) = editor.get("font_weight").and_then(|item| item.as_integer()) {
                if (100..=900).contains(&weight) && weight % 100 == 0 {
                    out.font_weight = weight as u16;
                }
            }
            if let Some(tab) = editor.get("tab_size").and_then(|item| item.as_integer()) {
                if (1..=8).contains(&tab) {
                    out.tab_size = tab as u8;
                }
            }
            if let Some(numbers) = editor.get("line_numbers").and_then(|item| item.as_bool()) {
                out.line_numbers = numbers;
            }
            if let Some(minimap) = editor.get("minimap").and_then(|item| item.as_bool()) {
                out.minimap = minimap;
            }
            settings.editor = out;
        }
        settings
    }

    /// The file's text, as [`Settings::parse`] reads it.
    pub fn to_toml(&self) -> String {
        let appearance = match self.appearance {
            None => "system",
            Some(Appearance::System) => "system",
            Some(Appearance::Light) => "light",
            Some(Appearance::Dark) => "dark",
        };
        let editor = &self.editor;
        format!(
            "# kova's own settings. Written by the settings page; hand edits are read too.\n\
             appearance = \"{appearance}\"\n\
             language = \"{}\"\n\
             \n\
             [cli]\n\
             language = \"{}\"\n\
             \n\
             [editor]\n\
             font = \"{}\"\n\
             font_size = {}\n\
             line_height = {}\n\
             font_weight = {}\n\
             tab_size = {}\n\
             line_numbers = {}\n\
             minimap = {}\n",
            self.language.map(|lang| lang.code()).unwrap_or("system"),
            self.cli_language
                .map(|lang| lang.code())
                .unwrap_or("system"),
            escape(&editor.font),
            number(editor.font_size),
            number(editor.line_height),
            editor.font_weight,
            editor.tab_size,
            editor.line_numbers,
            editor.minimap,
        )
    }

    /// Writes the file atomically: a temp file beside it, then a rename, so
    /// a crash mid-write cannot leave half a settings file (the same rule
    /// as accounts.toml -- this is state the app reads on every launch).
    pub fn save(&self, path: &Path) -> std::io::Result<()> {
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        let temp = path.with_extension("toml.tmp");
        std::fs::write(&temp, self.to_toml())?;
        std::fs::rename(&temp, path)
    }
}

/// The appearance a settings file's string names.
pub fn appearance_from_str(text: &str) -> Option<Appearance> {
    match text.trim().to_ascii_lowercase().as_str() {
        "system" | "auto" => Some(Appearance::System),
        "light" => Some(Appearance::Light),
        "dark" => Some(Appearance::Dark),
        _ => None,
    }
}

/// A number as TOML wants it: `24` for whole numbers, `11.5` otherwise.
fn number(value: f32) -> String {
    if (value - value.round()).abs() < f32::EPSILON {
        crate::i18n::arg(&(value as i64))
    } else {
        format!("{value}")
    }
}

/// A string with TOML's own escapes, so a font name with a quote stays one
/// string.
fn escape(text: &str) -> String {
    text.replace('\\', "\\\\").replace('"', "\\\"")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_missing_file_is_the_defaults() {
        let dir = tempfile::tempdir().expect("tempdir");
        let settings = Settings::load(&dir.path().join("no-such-file.toml"));
        assert_eq!(settings, Settings::default());
        assert_eq!(settings.editor.font, "Menlo");
        assert_eq!(settings.appearance, None);
    }

    #[test]
    fn settings_round_trip_through_the_file() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("gui.toml");
        let settings = Settings {
            appearance: Some(Appearance::Dark),
            language: Some(crate::i18n::Lang::ZhTw),
            cli_language: Some(crate::i18n::Lang::ZhCn),
            editor: EditorSettings {
                font: "JetBrains Mono".to_string(),
                font_size: 13.0,
                line_height: 22.5,
                font_weight: 500,
                tab_size: 2,
                line_numbers: false,
                minimap: false,
            },
        };
        settings.save(&path).expect("save");
        assert_eq!(Settings::load(&path), settings);
        // The temp file is gone: the rename moved it.
        assert!(!path.with_extension("toml.tmp").exists());
    }

    #[test]
    fn cli_language_round_trips_and_bad_values_fall_back() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("gui.toml");
        let settings = Settings {
            cli_language: Some(crate::i18n::Lang::En),
            ..Settings::default()
        };
        settings.save(&path).expect("save");
        let text = std::fs::read_to_string(&path).expect("read");
        assert!(
            text.contains("[cli]") && text.contains("language = \"en\""),
            "the CLI language is written under [cli]: {text}"
        );
        assert_eq!(Settings::load(&path).cli_language, settings.cli_language);

        // A bad value keeps the defaults rather than failing the load.
        std::fs::write(&path, "[cli]\nlanguage = \"klingon\"\n").expect("write");
        assert_eq!(
            Settings::load(&path).cli_language,
            None,
            "an unknown code falls back to system"
        );
    }

    #[test]
    fn a_bad_field_falls_back_alone() {
        let settings = Settings::parse(
            "appearance = \"purple\"\n[editor]\nfont = \"\"\nfont_size = 400\nline_height = 20\ntab_size = 99\nline_numbers = false\n",
        );
        // The good fields survive; only the bad ones take the defaults.
        assert_eq!(settings.appearance, None);
        assert_eq!(settings.editor.font, "Menlo");
        assert_eq!(settings.editor.font_size, 11.5);
        assert_eq!(settings.editor.line_height, 20.0);
        assert_eq!(settings.editor.tab_size, 4);
        assert!(!settings.editor.line_numbers);
    }

    #[test]
    fn a_corrupt_file_is_the_defaults_not_a_crash() {
        assert_eq!(
            Settings::parse("this is not = = toml ["),
            Settings::default()
        );
    }

    #[test]
    fn the_settings_file_lives_beside_the_accounts_file() {
        let path = Settings::path_for(Some(Path::new("/tmp/x/accounts.toml")));
        assert_eq!(path, Some(PathBuf::from("/tmp/x/gui.toml")));
        assert_eq!(Settings::path_for(None), None);
    }

    #[test]
    fn whole_numbers_are_written_without_a_decimal_point() {
        assert_eq!(number(24.0), "24");
        assert_eq!(number(11.5), "11.5");
    }
}
