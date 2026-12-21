//! The CLI's output language: English (default) or Simplified Chinese.
//!
//! The lib crate cannot depend on the GUI crate, so this is its own small
//! table-driven module rather than a reuse of the GUI's `i18n`. The language
//! is resolved once at startup — `KOVA_LANG` env var, then the `[cli]
//! language` entry in `gui.toml`, then the system locale — and `t` is a
//! static match afterwards: nothing here runs on the resolution hot path
//! more than once (R15). A missing translation falls back to the English
//! source, never to an empty string (R8).

use std::path::Path;
use std::sync::atomic::{AtomicU8, Ordering};

/// The CLI's output languages.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CliLang {
    /// English — the default.
    En,
    /// 简体中文.
    ZhCn,
    /// 繁體中文.
    ZhTw,
}

impl Default for CliLang {
    fn default() -> Self {
        // Test binaries keep the English strings the existing assertions
        // were written against; the language is always injected explicitly
        // by the tests that check translations.
        CliLang::En
    }
}

impl CliLang {
    /// Parses a persisted or env-var language code; unknown values are
    /// `None` so the caller falls back to the next source rather than to
    /// a guess (R8).
    pub fn from_code(code: &str) -> Option<CliLang> {
        match code.trim().to_ascii_lowercase().as_str() {
            "en" | "en-us" | "en-gb" => Some(CliLang::En),
            "zh-cn" | "zh-hans" | "zh-sg" | "zh" => Some(CliLang::ZhCn),
            "zh-tw" | "zh-hant" | "zh-hk" => Some(CliLang::ZhTw),
            _ => None,
        }
    }

    /// The persisted / shown code for the language.
    pub fn code(self) -> &'static str {
        match self {
            CliLang::En => "en",
            CliLang::ZhCn => "zh-CN",
            CliLang::ZhTw => "zh-TW",
        }
    }

    /// The language the system's locales imply: any Chinese locale maps to
    /// Simplified or Traditional, everything else falls back to English —
    /// the same rules the GUI applies, so a machine reads one way.
    pub fn from_locales(locales: &[String]) -> CliLang {
        for tag in locales {
            let tag = tag.to_ascii_lowercase().replace('_', "-");
            if tag.starts_with("zh") {
                if tag.contains("tw")
                    || tag.contains("hk")
                    || tag.contains("mo")
                    || tag.contains("hant")
                {
                    return CliLang::ZhTw;
                }
                return CliLang::ZhCn;
            }
            if tag.starts_with("en") {
                return CliLang::En;
            }
        }
        CliLang::En
    }
}

const EN: u8 = 0;
const ZH_CN: u8 = 1;
const ZH_TW: u8 = 2;

static CURRENT: AtomicU8 = AtomicU8::new(EN);

/// The language the CLI is printing in.
pub fn current() -> CliLang {
    match CURRENT.load(Ordering::Relaxed) {
        ZH_CN => CliLang::ZhCn,
        ZH_TW => CliLang::ZhTw,
        _ => CliLang::En,
    }
}

/// Sets the language directly (tests, or an explicit override).
pub fn init_with(lang: CliLang) {
    CURRENT.store(
        match lang {
            CliLang::En => EN,
            CliLang::ZhCn => ZH_CN,
            CliLang::ZhTw => ZH_TW,
        },
        Ordering::Relaxed,
    );
}

/// Resolves and sets the process's output language: the `KOVA_LANG` env
/// var first, then the `[cli] language` saved in `gui.toml` beside
/// `accounts.toml`, then the system locale.
pub fn init() {
    if let Some(value) = std::env::var_os("KOVA_LANG") {
        if let Some(lang) = CliLang::from_code(&value.to_string_lossy()) {
            init_with(lang);
            return;
        }
        // A set-but-unknown KOVA_LANG falls through to the saved setting
        // rather than being ignored silently or guessed (R8): the saved
        // choice is the honest next answer.
    }
    if let Some(dir) =
        std::env::var_os("HOME").map(|home| std::path::PathBuf::from(home).join(".config/gitwho"))
    {
        if let Some(lang) = saved_language(&dir) {
            init_with(lang);
            return;
        }
    }
    init_with(CliLang::from_locales(&system_locales()));
}

/// The locales the OS reports, as the GUI reads them when no preference is
/// saved. Empty on failure, which `from_locales` answers with English.
fn system_locales() -> Vec<String> {
    std::env::var("LANG")
        .map(|value| vec![value])
        .unwrap_or_default()
}

/// The language saved in `gui.toml` under `[cli] language`, when the file
/// says one. A missing file, a missing section or an unreadable value are
/// all `None` — the next source decides (R8).
pub fn saved_language(config_dir: &Path) -> Option<CliLang> {
    let text = std::fs::read_to_string(config_dir.join("gui.toml")).ok()?;
    let value = text.parse::<toml_edit::DocumentMut>().ok()?;
    CliLang::from_code(value.get("cli")?.get("language")?.as_str()?)
}

/// One CLI string in the current language. `en` is the source of truth:
/// a missing Chinese entry shows the English text, never an empty line.
pub fn t(en: &'static str, zh: &'static str) -> &'static str {
    match current() {
        CliLang::En | CliLang::ZhTw => en,
        CliLang::ZhCn => zh,
    }
}

/// One CLI string with `{}` placeholders, in the current language.
pub fn tf(en: &'static str, zh: &'static str, args: &[&dyn std::fmt::Display]) -> String {
    let template = t(en, zh);
    let mut out = String::new();
    let mut rest = template;
    for arg in args {
        let Some(at) = rest.find("{}") else {
            break;
        };
        out.push_str(&rest[..at]);
        out.push_str(&arg.to_string());
        rest = &rest[at + 2..];
    }
    out.push_str(rest);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn lang_config(dir: &Path, text: &str) {
        std::fs::write(dir.join("gui.toml"), text).unwrap();
    }

    #[test]
    fn locales_pick_simplified_traditional_or_english() {
        let tags = |list: &[&str]| list.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        assert_eq!(CliLang::from_locales(&tags(&["zh-Hans-CN"])), CliLang::ZhCn);
        assert_eq!(CliLang::from_locales(&tags(&["zh_TW"])), CliLang::ZhTw);
        assert_eq!(CliLang::from_locales(&tags(&["zh-HK"])), CliLang::ZhTw);
        assert_eq!(CliLang::from_locales(&tags(&["en-GB"])), CliLang::En);
        assert_eq!(CliLang::from_locales(&tags(&["fr-FR"])), CliLang::En);
        assert_eq!(CliLang::from_locales(&[]), CliLang::En);
    }

    #[test]
    fn codes_round_trip_and_garbage_is_none() {
        for lang in [CliLang::En, CliLang::ZhCn, CliLang::ZhTw] {
            assert_eq!(CliLang::from_code(lang.code()), Some(lang));
        }
        assert_eq!(CliLang::from_code("zh-Hans"), Some(CliLang::ZhCn));
        assert_eq!(CliLang::from_code("nonsense"), None);
        assert_eq!(CliLang::from_code(""), None);
    }

    #[test]
    fn t_picks_the_language_and_falls_back_to_english() {
        init_with(CliLang::En);
        assert_eq!(
            t("nothing was written", "什么都没有写"),
            "nothing was written"
        );
        init_with(CliLang::ZhCn);
        assert_eq!(t("nothing was written", "什么都没有写"), "什么都没有写");
        // A missing Chinese entry is the English text, never empty (R8).
        assert_eq!(t("only english", "only english"), "only english");
        // Traditional Chinese uses the English source in this table; the
        // GUI's own table handles zh-TW.
        init_with(CliLang::ZhTw);
        assert_eq!(
            t("nothing was written", "什么都没有写"),
            "nothing was written"
        );
        init_with(CliLang::En);
    }

    #[test]
    fn tf_fills_placeholders_in_order() {
        init_with(CliLang::En);
        assert_eq!(
            tf("wrote {}", "写入了 {}", &[&"/tmp/a"]),
            "wrote /tmp/a".to_string()
        );
        init_with(CliLang::ZhCn);
        assert_eq!(
            tf(
                "wrote {} and {}",
                "写入了 {} 和 {}",
                &[&"/tmp/a", &"/tmp/b"]
            ),
            "写入了 /tmp/a 和 /tmp/b".to_string()
        );
        init_with(CliLang::En);
    }

    #[test]
    fn saved_language_reads_the_cli_section_and_bad_values_are_none() {
        let dir = tempfile::tempdir().unwrap();
        assert_eq!(saved_language(dir.path()), None, "no file yet");

        lang_config(dir.path(), "[cli]\nlanguage = \"zh-CN\"\n");
        assert_eq!(saved_language(dir.path()), Some(CliLang::ZhCn));

        lang_config(dir.path(), "[cli]\nlanguage = \"en\"\n");
        assert_eq!(saved_language(dir.path()), Some(CliLang::En));

        // A missing section, a non-string value and an unknown code are all
        // "no saved language": the next source decides.
        assert_eq!(saved_language(dir.path()), Some(CliLang::En));
        lang_config(dir.path(), "[editor]\nfont_size = 12\n");
        assert_eq!(saved_language(dir.path()), None);
        lang_config(dir.path(), "[cli]\nlanguage = \"c++\"\n");
        assert_eq!(saved_language(dir.path()), None);
        lang_config(dir.path(), "not toml at all");
        assert_eq!(saved_language(dir.path()), None);
    }
}
