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
}

impl Commit {
    /// The commit's total added lines across its files.
    pub fn added(&self) -> u32 {
        self.files.iter().map(|file| file.added).sum()
    }

    /// The commit's total deleted lines across its files.
    pub fn deleted(&self) -> u32 {
        self.files.iter().map(|file| file.deleted).sum()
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
        .map_err(|error| format!("无法运行 git：{error}"))?;
    if !output.status.success() {
        let message = String::from_utf8_lossy(&output.stderr).trim().to_string();
        return Err(if message.is_empty() {
            "读取历史失败".to_string()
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
        .map_err(|error| format!("无法运行 git：{error}"))?;
    if !output.status.success() {
        let message = String::from_utf8_lossy(&output.stderr).trim().to_string();
        return Err(if message.is_empty() {
            "读取差异失败".to_string()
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
