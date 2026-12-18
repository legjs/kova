//! The history panel's data: commits from `git log`, a file's patch from
//! `git show`, and the pure parsers both go through.
//!
//! Read-only (R12): the panel looks at what happened in the repository,
//! it never changes it. The parsing is separated from the git calls so
//! the formats are testable without a repository.

use std::path::Path;
use std::process::Command;

/// One file a commit changed, with its line counts.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChangedFile {
    pub path: String,
    pub added: u32,
    pub deleted: u32,
}

/// One commit, as the history list shows it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Commit {
    pub sha: String,
    pub short: String,
    pub author: String,
    /// The author date, as git's relative form ("2 days ago").
    pub when: String,
    /// The first line of the message.
    pub summary: String,
    pub files: Vec<ChangedFile>,
    /// The provider's own totals when the list endpoint supplied them;
    /// `None` until the detail is known (local always knows, and its
    /// totals come from the files themselves).
    pub stats: Option<(u32, u32)>,
    /// Whether the changed files (and so the totals) are known. Local
    /// commits are always true; remote commits become true once their
    /// detail has loaded.
    pub detail_loaded: bool,
    /// The provider reported more changed files than were returned.
    pub truncated: bool,
}

impl Commit {
    /// The commit's total added lines: the provider's total when it gave
    /// one, otherwise the sum of the known files.
    pub fn added(&self) -> u32 {
        self.stats
            .map(|(added, _)| added)
            .unwrap_or_else(|| self.files.iter().map(|file| file.added).sum())
    }

    /// The commit's total deleted lines: the provider's total when it gave
    /// one, otherwise the sum of the known files.
    pub fn deleted(&self) -> u32 {
        self.stats
            .map(|(_, deleted)| deleted)
            .unwrap_or_else(|| self.files.iter().map(|file| file.deleted).sum())
    }
}

/// One line of a unified diff, with the old and/or new line number the
/// left gutter shows beside it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DiffLine {
    /// A hunk header, `@@ -old,count +new,count @@`.
    Hunk { header: String, old: u32, new: u32 },
    /// An unchanged line (both numbers exist).
    Context { old: u32, new: u32, text: String },
    /// An added line (only the new number exists).
    Added { new: u32, text: String },
    /// A removed line (only the old number exists).
    Removed { old: u32, text: String },
    /// Not a content line: a binary-file notice or another remark.
    Note(String),
}

/// Which side of a split diff a cell stands for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CellKind {
    Context,
    Added,
    Removed,
}

/// One side (old or new) of an aligned diff row.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DiffCell {
    /// The line number on that side.
    pub number: u32,
    pub text: String,
    pub kind: CellKind,
}

/// One row of winc's split diff: an aligned pair of old/new cells, a fold
/// of unchanged lines, a hunk header, or a note (binary file).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DiffRow {
    /// `N` unchanged lines between hunks, shown as "N 行未改动".
    Fold(usize),
    /// The raw hunk header line.
    Hunk(String),
    /// Old and new side aligned on one row; either side may be absent
    /// (a pure addition or a pure deletion).
    Pair {
        left: Option<DiffCell>,
        right: Option<DiffCell>,
    },
    Note(String),
}

/// Aligns a unified diff into the side-by-side rows winc shows: removed
/// lines pair up with the added lines that replaced them, context lines
/// sit on both sides, pure additions/removals leave the other side empty,
/// and the unchanged gaps between hunks become fold rows.
pub fn split_rows(lines: &[DiffLine]) -> Vec<DiffRow> {
    let mut rows = Vec::new();
    let mut removed: Vec<DiffCell> = Vec::new();
    let mut added: Vec<DiffCell> = Vec::new();
    let mut old_next: Option<u32> = None;
    for line in lines {
        match line {
            DiffLine::Hunk { header, old, .. } => {
                flush_pair(&mut removed, &mut added, &mut rows);
                match old_next {
                    Some(next) if *old > next => rows.push(DiffRow::Fold((*old - next) as usize)),
                    None if *old > 1 => rows.push(DiffRow::Fold((*old - 1) as usize)),
                    _ => {}
                }
                rows.push(DiffRow::Hunk(header.clone()));
                old_next = Some(*old);
            }
            DiffLine::Context { old, new, text } => {
                flush_pair(&mut removed, &mut added, &mut rows);
                rows.push(DiffRow::Pair {
                    left: Some(DiffCell {
                        number: *old,
                        text: text.clone(),
                        kind: CellKind::Context,
                    }),
                    right: Some(DiffCell {
                        number: *new,
                        text: text.clone(),
                        kind: CellKind::Context,
                    }),
                });
                old_next = Some(*old + 1);
            }
            DiffLine::Removed { old, text } => {
                removed.push(DiffCell {
                    number: *old,
                    text: text.clone(),
                    kind: CellKind::Removed,
                });
                old_next = Some(*old + 1);
            }
            DiffLine::Added { new, text } => {
                added.push(DiffCell {
                    number: *new,
                    text: text.clone(),
                    kind: CellKind::Added,
                });
            }
            DiffLine::Note(text) => {
                flush_pair(&mut removed, &mut added, &mut rows);
                rows.push(DiffRow::Note(text.clone()));
            }
        }
    }
    flush_pair(&mut removed, &mut added, &mut rows);
    rows
}

/// Pairs the pending removed and added lines in order into rows; the
/// longer list's extras get an empty other side.
fn flush_pair(removed: &mut Vec<DiffCell>, added: &mut Vec<DiffCell>, rows: &mut Vec<DiffRow>) {
    if removed.is_empty() && added.is_empty() {
        return;
    }
    let removed = std::mem::take(removed);
    let added = std::mem::take(added);
    let count = removed.len().max(added.len());
    for index in 0..count {
        rows.push(DiffRow::Pair {
            left: removed.get(index).cloned(),
            right: added.get(index).cloned(),
        });
    }
}

/// The last `limit` commits of `repo` with their changed files.
pub fn log(repo: &Path, limit: usize) -> Result<Vec<Commit>, String> {
    let output = Command::new("git")
        .arg("-C")
        .arg(repo)
        .args([
            "log",
            &format!("-n{limit}"),
            "--pretty=format:%x1e%H%x1f%h%x1f%an%x1f%ar%x1f%s",
            "--numstat",
        ])
        .output()
        .map_err(|error| {
            crate::i18n::fill(
                crate::i18n::t("无法运行 git：{}"),
                &[crate::i18n::arg(&error)],
            )
        })?;
    if !output.status.success() {
        let message = String::from_utf8_lossy(&output.stderr).trim().to_string();
        return Err(if message.is_empty() {
            crate::i18n::t("读取历史失败").to_string()
        } else {
            message
        });
    }
    Ok(parse_log(&String::from_utf8_lossy(&output.stdout)))
}

/// The patch of one file in one commit (`git show`).
pub fn file_diff(repo: &Path, sha: &str, path: &str) -> Result<String, String> {
    let output = Command::new("git")
        .arg("-C")
        .arg(repo)
        .args([
            "show",
            "--format=",
            "--patch",
            "--find-renames",
            sha,
            "--",
            path,
        ])
        .output()
        .map_err(|error| {
            crate::i18n::fill(
                crate::i18n::t("无法运行 git：{}"),
                &[crate::i18n::arg(&error)],
            )
        })?;
    if !output.status.success() {
        let message = String::from_utf8_lossy(&output.stderr).trim().to_string();
        return Err(if message.is_empty() {
            crate::i18n::t("读取差异失败").to_string()
        } else {
            message
        });
    }
    Ok(String::from_utf8_lossy(&output.stdout).to_string())
}

/// Parses the `\x1e`-separated `--pretty=format:... --numstat` output.
pub fn parse_log(text: &str) -> Vec<Commit> {
    let mut commits = Vec::new();
    for record in text.split('\u{1e}') {
        let record = record.trim_start_matches('\n');
        if record.trim().is_empty() {
            continue;
        }
        let mut lines = record.lines();
        let Some(header) = lines.next() else {
            continue;
        };
        let fields: Vec<&str> = header.split('\u{1f}').collect();
        if fields.len() < 5 {
            continue;
        }
        let mut files = Vec::new();
        for line in lines {
            if line.trim().is_empty() {
                continue;
            }
            let fields: Vec<&str> = line.split('\t').collect();
            if fields.len() < 3 {
                continue;
            }
            let count = |value: &str| value.parse::<u32>().unwrap_or(0);
            files.push(ChangedFile {
                path: fields[2..].join("\t"),
                added: count(fields[0]),
                deleted: count(fields[1]),
            });
        }
        commits.push(Commit {
            sha: fields[0].to_string(),
            short: fields[1].to_string(),
            author: fields[2].to_string(),
            when: fields[3].to_string(),
            summary: fields[4].to_string(),
            files,
            stats: None,
            detail_loaded: true,
            truncated: false,
        });
    }
    commits
}

/// Parses one file's unified diff into numbered lines.
pub fn parse_diff(text: &str) -> Vec<DiffLine> {
    let mut out = Vec::new();
    let mut old = 0u32;
    let mut new = 0u32;
    let mut in_hunk = false;
    for line in text.lines() {
        if let Some(rest) = line.strip_prefix("@@ ") {
            let mut parts = rest.split(' ');
            let old_start = parts.next().and_then(parse_range);
            let new_start = parts.next().and_then(parse_range);
            if let (Some(old_start), Some(new_start)) = (old_start, new_start) {
                old = old_start;
                new = new_start;
                out.push(DiffLine::Hunk {
                    header: line.to_string(),
                    old,
                    new,
                });
                in_hunk = true;
            }
            continue;
        }
        if !in_hunk {
            if line.starts_with("Binary files") || line.starts_with("GIT binary patch") {
                out.push(DiffLine::Note(line.to_string()));
            }
            continue;
        }
        if line.starts_with('\\') {
            // "\ No newline at end of file": a remark, not a line.
            continue;
        }
        if let Some(text) = line.strip_prefix('+') {
            out.push(DiffLine::Added {
                new,
                text: text.to_string(),
            });
            new += 1;
        } else if let Some(text) = line.strip_prefix('-') {
            out.push(DiffLine::Removed {
                old,
                text: text.to_string(),
            });
            old += 1;
        } else if let Some(text) = line.strip_prefix(' ') {
            out.push(DiffLine::Context {
                old,
                new,
                text: text.to_string(),
            });
            old += 1;
            new += 1;
        }
    }
    out
}

/// The start line of a hunk range: `-12,5` → 12, `+3` → 3.
fn parse_range(part: &str) -> Option<u32> {
    let digits = part.trim_start_matches(['-', '+']);
    let start = digits.split(',').next()?;
    start.parse().ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    const LOG: &str = "\u{1e}aaaa1111\u{1f}aaaa111\u{1f}Ada\u{1f}2 days ago\u{1f}Add history\n\n12\t3\tsrc/main.rs\n-\t-\tlogo.png\n\n\u{1e}bbbb2222\u{1f}bbbb222\u{1f}Grace\u{1f}last week\u{1f}Initial commit\n\n5\t0\tREADME.md\n";

    #[test]
    fn commit_stats_prefer_provider_totals_and_fall_back_to_files() {
        let with_stats = Commit {
            sha: "aaaa1111".to_string(),
            short: "aaaa111".to_string(),
            author: "Ada".to_string(),
            when: "2 days ago".to_string(),
            summary: "Add history".to_string(),
            files: vec![
                ChangedFile {
                    path: "src/main.rs".to_string(),
                    added: 12,
                    deleted: 3,
                },
                ChangedFile {
                    path: "logo.png".to_string(),
                    added: 0,
                    deleted: 0,
                },
            ],
            stats: Some((7, 2)),
            detail_loaded: false,
            truncated: false,
        };
        assert_eq!(with_stats.added(), 7);
        assert_eq!(with_stats.deleted(), 2);

        let without_stats = Commit {
            stats: None,
            ..with_stats
        };
        assert_eq!(without_stats.added(), 12);
        assert_eq!(without_stats.deleted(), 3);
    }

    #[test]
    fn the_log_parses_commits_with_their_numstat_files() {
        let commits = parse_log(LOG);
        assert_eq!(commits.len(), 2);
        assert_eq!(commits[0].sha, "aaaa1111");
        assert_eq!(commits[0].short, "aaaa111");
        assert_eq!(commits[0].author, "Ada");
        assert_eq!(commits[0].when, "2 days ago");
        assert_eq!(commits[0].summary, "Add history");
        assert_eq!(
            commits[0].files,
            vec![
                ChangedFile {
                    path: "src/main.rs".to_string(),
                    added: 12,
                    deleted: 3
                },
                ChangedFile {
                    path: "logo.png".to_string(),
                    added: 0,
                    deleted: 0
                },
            ]
        );
        assert_eq!(commits[0].added(), 12);
        assert_eq!(commits[0].deleted(), 3);
        assert_eq!(commits[1].summary, "Initial commit");
        assert_eq!(commits[1].files.len(), 1);
    }

    #[test]
    fn an_empty_log_is_no_commits() {
        assert!(parse_log("").is_empty());
        assert!(parse_log("\n\n").is_empty());
    }

    #[test]
    fn a_diff_gets_old_and_new_line_numbers_per_line() {
        let diff = "diff --git a/src/main.rs b/src/main.rs\nindex 1..2 100644\n--- a/src/main.rs\n+++ b/src/main.rs\n@@ -10,4 +10,5 @@ fn main() {\n let a = 1;\n-let b = 2;\n+let b = 3;\n+let c = 4;\n return a;\n\\ No newline at end of file\n";
        let lines = parse_diff(diff);
        assert_eq!(
            lines,
            vec![
                DiffLine::Hunk {
                    header: "@@ -10,4 +10,5 @@ fn main() {".to_string(),
                    old: 10,
                    new: 10
                },
                DiffLine::Context {
                    old: 10,
                    new: 10,
                    text: "let a = 1;".to_string()
                },
                DiffLine::Removed {
                    old: 11,
                    text: "let b = 2;".to_string()
                },
                DiffLine::Added {
                    new: 11,
                    text: "let b = 3;".to_string()
                },
                DiffLine::Added {
                    new: 12,
                    text: "let c = 4;".to_string()
                },
                DiffLine::Context {
                    old: 12,
                    new: 13,
                    text: "return a;".to_string()
                },
            ]
        );
    }

    #[test]
    fn a_binary_file_is_a_note_not_lines() {
        let diff = "diff --git a/logo.png b/logo.png\nindex 1..2 100644\nBinary files a/logo.png and b/logo.png differ\n";
        assert_eq!(
            parse_diff(diff),
            vec![DiffLine::Note(
                "Binary files a/logo.png and b/logo.png differ".to_string()
            )]
        );
    }

    /// Split diff rows: a change pairing old and new, context on both
    /// sides, pure additions leaving the old side empty, and the fold
    /// counts between hunks.
    #[test]
    fn the_unified_diff_splits_into_aligned_rows_with_folds() {
        let patch = "@@ -10,3 +10,4 @@\n a\n-b\n+c\n+d\n e\n@@ -30,2 +31,2 @@\n-x\n+y\n z\n";
        let lines = parse_diff(patch);
        let rows = split_rows(&lines);
        // Leading gap: 9 unchanged lines before line 10.
        assert_eq!(rows[0], DiffRow::Fold(9));
        assert!(matches!(rows[1], DiffRow::Hunk(_)));
        let pairs: Vec<(Option<u32>, Option<u32>)> = rows
            .iter()
            .filter_map(|row| match row {
                DiffRow::Pair { left, right } => Some((
                    left.as_ref().map(|c| c.number),
                    right.as_ref().map(|c| c.number),
                )),
                _ => None,
            })
            .collect();
        assert_eq!(
            pairs,
            vec![
                (Some(10), Some(10)), // a
                (Some(11), Some(11)), // -b / +c paired
                (None, Some(12)),     // +d alone
                (Some(12), Some(13)), // e
                (Some(30), Some(31)), // -x / +y paired
                (Some(31), Some(32)), // z
            ]
        );
        // Between hunks: old lines 13..29 = 17 unchanged lines.
        assert!(rows.contains(&DiffRow::Fold(17)));
        // Kinds: the paired row is Removed on the left, Added on the right.
        let paired = rows
            .iter()
            .find_map(|row| match row {
                DiffRow::Pair {
                    left: Some(l),
                    right: Some(r),
                } if l.text == "b" => Some((l.kind, r.kind)),
                _ => None,
            })
            .expect("the paired row");
        assert_eq!(paired, (CellKind::Removed, CellKind::Added));
    }

    #[test]
    fn hunk_headers_without_counts_parse() {
        let lines = parse_diff("@@ -1 +1 @@\n-a\n+b\n");
        assert!(matches!(lines[0], DiffLine::Hunk { old: 1, new: 1, .. }));
        assert_eq!(
            lines[1],
            DiffLine::Removed {
                old: 1,
                text: "a".to_string()
            }
        );
        assert_eq!(
            lines[2],
            DiffLine::Added {
                new: 1,
                text: "b".to_string()
            }
        );
    }
}
