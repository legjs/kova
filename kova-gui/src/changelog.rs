//! The changelog: one Markdown file in the repository carrying every
//! release's notes in Chinese and English, compiled into the binary so the
//! update popup and the 设置 › 关于 page can show it without network access.
//!
//! Format (see `CHANGELOG.md` at the repository root):
//!
//! ```text
//! ## v0.5.0-beta.4
//! ### 中文
//! - ...
//! ### English
//! - ...
//! ```
//!
//! Section headers are matched loosely ("中文"/"English"), so the file
//! stays pleasant to read while the displayed text follows the interface
//! language.

use crate::i18n::Lang;

/// The changelog embedded at build time.
pub const SOURCE: &str = include_str!("../../CHANGELOG.md");

/// One release's notes in both languages.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Entry {
    pub version: String,
    pub chinese: String,
    pub english: String,
}

impl Entry {
    /// The notes for `lang`: any Chinese interface language shows the
    /// Chinese notes, English shows the English notes.
    pub fn body(&self, lang: Lang) -> &str {
        match lang {
            Lang::En => &self.english,
            Lang::ZhCn | Lang::ZhTw => &self.chinese,
        }
    }
}

/// Parses the changelog Markdown into entries, in file order.
pub fn parse(source: &str) -> Vec<Entry> {
    #[derive(Clone, Copy, PartialEq)]
    enum Section {
        None,
        Chinese,
        English,
    }
    let mut entries: Vec<Entry> = Vec::new();
    let mut current: Option<Entry> = None;
    let mut section = Section::None;
    let mut flush = |entry: &mut Option<Entry>| {
        if let Some(mut entry) = entry.take() {
            entry.chinese = entry.chinese.trim().to_string();
            entry.english = entry.english.trim().to_string();
            entries.push(entry);
        }
    };
    for raw in source.lines() {
        let line = raw.trim_end();
        if let Some(version) = line.strip_prefix("## ") {
            flush(&mut current);
            let version = version.trim();
            current = Some(Entry {
                version: version.to_string(),
                chinese: String::new(),
                english: String::new(),
            });
            section = Section::None;
            continue;
        }
        if let Some(entry) = current.as_mut() {
            if let Some(heading) = line.strip_prefix("### ") {
                let heading = heading.trim().to_ascii_lowercase();
                section = if heading.contains("中文") || heading.contains("zh") {
                    Section::Chinese
                } else if heading.contains("english") || heading == "en" {
                    Section::English
                } else {
                    Section::None
                };
                continue;
            }
            match section {
                Section::None => {}
                Section::Chinese => {
                    entry.chinese.push_str(line);
                    entry.chinese.push('\n');
                }
                Section::English => {
                    entry.english.push_str(line);
                    entry.english.push('\n');
                }
            }
            continue;
        }
    }
    flush(&mut current);
    entries
}

/// The parsed embedded changelog.
pub fn entries() -> Vec<Entry> {
    parse(SOURCE)
}

/// Finds the entry for `version` (with or without a leading `v`).
pub fn find(version: &str) -> Option<Entry> {
    let wanted = normalize(version);
    entries()
        .into_iter()
        .find(|entry| normalize(&entry.version) == wanted)
}

fn normalize(version: &str) -> &str {
    version.trim().trim_start_matches(['v', 'V'])
}

/// Formats Markdown-ish notes as plain text for a system dialog: bullets
/// and emphasis markers are rendered as readable glyphs.
pub fn plain(body: &str) -> String {
    let mut lines = Vec::new();
    for line in body.lines() {
        let line = line.trim_end();
        let line = line.strip_prefix("- ").map_or_else(
            || line.to_string(),
            |rest| format!("• {}", rest.trim_start()),
        );
        lines.push(line.replace("**", "").replace('`', ""));
    }
    lines.join("\n").trim().to_string()
}

/// The notes for `version` in `lang`, ready for a dialog; `None` when the
/// version is not in the embedded changelog (for example a release newer
/// than this build).
pub fn notes(version: &str, lang: Lang) -> Option<String> {
    let entry = find(version)?;
    let text = plain(entry.body(lang));
    (!text.is_empty()).then_some(text)
}

/// The whole changelog in `lang`, ready for the changelog popup.
pub fn full_text(lang: Lang) -> String {
    let mut out = String::new();
    for entry in entries() {
        let body = plain(entry.body(lang));
        if body.is_empty() {
            continue;
        }
        if !out.is_empty() {
            out.push_str("\n\n");
        }
        out.push_str(&entry.version);
        out.push('\n');
        out.push_str(&body);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    const SAMPLE: &str = "# 更新日志 / Changelog\n\n## v0.5.0-beta.4\n\n### 中文\n- 新增更新日志\n- 独立弹窗\n\n### English\n- Added changelog\n- Standalone dialog\n\n## v0.5.0-beta.3\n\n### 中文\n- 修复标签滚动\n\n### English\n- Fixed tab scrolling\n";

    #[test]
    fn parses_versions_and_both_languages() {
        let entries = parse(SAMPLE);
        assert_eq!(entries.len(), 2);
        assert_eq!(entries[0].version, "v0.5.0-beta.4");
        assert_eq!(entries[0].chinese, "- 新增更新日志\n- 独立弹窗");
        assert_eq!(entries[0].english, "- Added changelog\n- Standalone dialog");
        assert_eq!(entries[1].version, "v0.5.0-beta.3");
        assert_eq!(entries[1].body(Lang::ZhCn), "- 修复标签滚动");
        assert_eq!(entries[1].body(Lang::En), "- Fixed tab scrolling");
        // Traditional Chinese uses the Chinese notes as well.
        assert_eq!(entries[1].body(Lang::ZhTw), "- 修复标签滚动");
    }

    #[test]
    fn looks_up_a_version_with_or_without_v_and_formats_plain_text() {
        let base = parse(SAMPLE);
        assert_eq!(base.len(), 2);
        let entry = find("0.5.0-beta.4").expect("leading v is optional");
        assert_eq!(entry.version, "v0.5.0-beta.4");
        assert!(find("v9.9.9").is_none());
        assert_eq!(
            plain("- **新增** `更新日志`\n- 独立弹窗"),
            "• 新增 更新日志\n• 独立弹窗"
        );
    }

    #[test]
    fn the_embedded_changelog_has_the_current_version_in_chinese_and_english() {
        let entries = entries();
        assert!(
            entries.len() >= 4,
            "the embedded changelog lists the released versions"
        );
        assert!(
            entries
                .iter()
                .any(|entry| entry.version == "v0.5.0-beta.12"),
            "the current release has an entry"
        );
        for entry in &entries {
            assert!(
                !entry.chinese.is_empty(),
                "{} has Chinese notes",
                entry.version
            );
            assert!(
                !entry.english.is_empty(),
                "{} has English notes",
                entry.version
            );
        }
        let zh = full_text(Lang::ZhCn);
        let en = full_text(Lang::En);
        assert!(zh.contains("新增更新日志"));
        assert!(en.contains("bilingual"));
        assert!(zh.contains("CLI 命令统一为 kova"));
        assert!(en.contains("Unified the CLI command as kova"));
        assert!(notes("0.5.0-beta.4", Lang::En)
            .is_some_and(|text| text.contains("standalone system dialog")));
    }
}
