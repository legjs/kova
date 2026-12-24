//! Reading a repository's working tree, for browsing it read-only.
//!
//! The history view answers "how did this repository come to be"; this
//! answers "what is in it". Both are read-only: the panel that browses a
//! working tree without a way to change it cannot be the thing that
//! changed it (R12).
//!
//! Directories are read as they are opened, and read again on every frame
//! that draws them: a tree that showed what the disk held when the panel
//! opened would go quietly wrong as the user works in their editor, and a
//! wrong-and-quiet listing is the failure this project exists to prevent
//! (R8). The reads are of open directories only -- a handful per frame,
//! microseconds each on a warm cache.

use std::collections::HashSet;
use std::path::Path;

/// One entry of a directory, as the tree shows it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Entry {
    /// The file or directory's name.
    pub name: String,
    /// Where it is: repository-relative, `/`-separated, the root's children
    /// at depth 0.
    pub path: String,
    /// Whether it is a directory.
    pub is_dir: bool,
}

/// The rows the tree shows: the entries of every open directory, each
/// indented under its parent.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Row {
    /// How deep the entry sits: the root's children are 0.
    pub depth: usize,
    /// The entry itself.
    pub entry: Entry,
    /// Whether the directory is open. `false` for files.
    pub expanded: bool,
}

/// The directory's entries, directories first and then names in order.
///
/// `.git` and `.jj` are not listed: they are the repository's own
/// machinery -- the control files of the VCSes themselves -- and a browser
/// that offered them as directories invites the one click every user
/// regrets.
pub fn read_dir(root: &Path, relative: &str) -> Vec<Entry> {
    let dir = if relative.is_empty() {
        root.to_path_buf()
    } else {
        root.join(relative)
    };
    let Ok(entries) = std::fs::read_dir(&dir) else {
        return Vec::new();
    };
    let mut out: Vec<Entry> = entries
        .flatten()
        .filter_map(|entry| {
            let name = entry.file_name().into_string().ok()?;
            if name == ".git" || name == ".jj" {
                return None;
            }
            let is_dir = entry.file_type().map(|t| t.is_dir()).unwrap_or(false);
            let path = if relative.is_empty() {
                name.clone()
            } else {
                format!("{relative}/{name}")
            };
            Some(Entry { name, path, is_dir })
        })
        .collect();
    out.sort_by(|a, b| {
        b.is_dir
            .cmp(&a.is_dir)
            .then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
    });
    out
}

/// The rows the tree shows: every open directory's entries, in tree order.
///
/// A directory that is not open shows its row and nothing under it; a
/// directory that cannot be read shows its row and, on being opened,
/// nothing -- which is also what an empty directory shows, and the
/// difference is not worth a complaint the user cannot act on.
pub fn flatten(root: &Path, expanded: &HashSet<String>) -> Vec<Row> {
    let mut rows = Vec::new();
    walk(root, "", 0, expanded, &mut rows);
    // The rows of deeper directories are appended as their parents are
    // found, so a parent's children follow it even when another directory
    // was opened in between.
    let mut index = 0;
    while index < rows.len() {
        let Row {
            depth,
            entry,
            expanded: is_open,
        } = rows[index].clone();
        index += 1;
        if entry.is_dir && is_open {
            let at = rows.len();
            walk(root, &entry.path, depth + 1, expanded, &mut rows);
            let children: Vec<Row> = rows.drain(at..).collect();
            // The children go right after their parent: the first row from
            // the parent onwards that is no deeper than the parent is where
            // this branch ends.
            let insert = rows[index..]
                .iter()
                .position(|row| row.depth <= depth)
                .map(|offset| index + offset)
                .unwrap_or(rows.len());
            rows.splice(insert..insert, children);
        }
    }
    rows
}

/// One directory's entries as rows, appended to `rows`.
fn walk(
    root: &Path,
    relative: &str,
    depth: usize,
    expanded: &HashSet<String>,
    rows: &mut Vec<Row>,
) {
    for entry in read_dir(root, relative) {
        let is_expanded = entry.is_dir && expanded.contains(&entry.path);
        rows.push(Row {
            depth,
            expanded: is_expanded,
            entry,
        });
    }
}

/// A file's contents, as the content pane can show them.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FileContent {
    /// The file's lines, up to the limits.
    Text {
        lines: Vec<String>,
        /// Whether there was more than the limits show.
        truncated: bool,
    },
    /// A file with a null byte in its first block: showing it as text
    /// would be garbage with a straight face (R8).
    Binary,
}

/// A file larger than this is read only up to it, and said so.
pub const MAX_BYTES: u64 = 1024 * 1024;
/// A file longer than this is cut at it, and said so.
pub const MAX_LINES: usize = 2000;

/// The repository's README, as GitHub's own page opens on: the first
/// `README` (any case, any extension) at the top level, or `None`.
///
/// The top level only, as GitHub's is: a README in a subdirectory belongs
/// to that directory's page, not the repository's.
/// One line matching a repository search.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SearchHit {
    /// The path relative to the repository root, with `/` separators.
    pub relative: String,
    /// The 1-based line number of the match.
    pub line: usize,
    /// The matching line, trimmed and shortened for the result row.
    pub text: String,
}

/// Searches the repository's text files for `query` (case-insensitive),
/// line by line, up to `limit` hits.
///
/// The file list is git's own (`ls-files --cached --others
/// --exclude-standard`): tracked and untracked-but-not-ignored files, so
/// `target/` and `node_modules/` are never walked. Binary files and files
/// over 1 MB are skipped; the search is meant for a human's click, not a
/// full-text index (R15).
pub fn search(root: &Path, query: &str, limit: usize) -> Vec<SearchHit> {
    let needle = query.trim().to_lowercase();
    if needle.is_empty() || limit == 0 {
        return Vec::new();
    }
    let Ok(output) = std::process::Command::new("git")
        .arg("-C")
        .arg(root)
        .args(["ls-files", "--cached", "--others", "--exclude-standard"])
        .output()
    else {
        return Vec::new();
    };
    if !output.status.success() {
        return Vec::new();
    }
    let mut hits = Vec::new();
    for relative in String::from_utf8_lossy(&output.stdout).lines() {
        if hits.len() >= limit {
            break;
        }
        let path = root.join(relative);
        let Ok(metadata) = std::fs::metadata(&path) else {
            continue;
        };
        if !metadata.is_file() || metadata.len() > 1_000_000 {
            continue;
        }
        let Ok(bytes) = std::fs::read(&path) else {
            continue;
        };
        if bytes.iter().take(1024).any(|&byte| byte == 0) {
            continue;
        }
        let text = String::from_utf8_lossy(&bytes);
        for (index, line) in text.lines().enumerate() {
            if hits.len() >= limit {
                break;
            }
            if line.to_lowercase().contains(&needle) {
                hits.push(SearchHit {
                    relative: relative.to_string(),
                    line: index + 1,
                    text: line.trim().chars().take(160).collect(),
                });
            }
        }
    }
    hits
}

pub fn find_readme(repo: &Path) -> Option<String> {
    let mut candidates: Vec<String> = read_dir(repo, "")
        .into_iter()
        .map(|entry| entry.name)
        .filter(|name| {
            let lower = name.to_lowercase();
            lower.starts_with("readme") && (lower == "readme" || lower.contains('.'))
        })
        .collect();
    // README.md over README.txt over plain README: the rendered formats
    // first, and among them the later letters (md > rst > txt) read as
    // richer, so the sort is by name descending within the same stem.
    candidates.sort_by_key(|name| std::cmp::Reverse(readme_rank(name)));
    candidates.into_iter().next()
}

/// A README's preference: markdown first, then rst, then the rest.
fn readme_rank(name: &str) -> u8 {
    let lower = name.to_lowercase();
    if lower.ends_with(".md") || lower.ends_with(".markdown") {
        3
    } else if lower.ends_with(".rst") {
        2
    } else {
        1
    }
}

/// Reads the file at `relative` under `root`, as much as the pane shows.
pub fn read_file_at(root: &Path, relative: &str) -> FileContent {
    read_file(&root.join(relative))
}

/// Reads the file, as much of it as the pane shows.
fn read_file(path: &Path) -> FileContent {
    use std::io::Read;

    let Ok(mut file) = std::fs::File::open(path) else {
        return FileContent::Text {
            lines: Vec::new(),
            truncated: false,
        };
    };
    let mut head = [0u8; 8192];
    let head_len = file.read(&mut head).unwrap_or(0);
    if head[..head_len].contains(&0) {
        return FileContent::Binary;
    }

    // The whole file up to the byte limit, plus one byte to know there was
    // more: a pane that silently stopped at the limit would be a pane that
    // lied about where the file ends (R8).
    let mut limited = head[..head_len].to_vec();
    let mut rest = Vec::new();
    let _ = file
        .take(MAX_BYTES + 1 - head_len as u64)
        .read_to_end(&mut rest);
    limited.extend(rest);
    content_from_bytes(&limited, false)
}

/// Converts raw bytes from a file (local or remote) into the preview's
/// `FileContent`: binary when a NUL appears in the first 1024 bytes, otherwise
/// text capped at `MAX_BYTES` / `MAX_LINES` with an explicit truncation flag.
pub fn content_from_bytes(bytes: &[u8], truncated: bool) -> FileContent {
    if bytes.iter().take(1024).any(|&byte| byte == 0) {
        return FileContent::Binary;
    }
    let over_bytes = bytes.len() > MAX_BYTES as usize;
    let limited = if over_bytes {
        &bytes[..MAX_BYTES as usize]
    } else {
        bytes
    };
    let text = String::from_utf8_lossy(limited);
    let mut lines: Vec<String> = text.split('\n').map(str::to_string).collect();
    if lines.last().is_some_and(String::is_empty) {
        lines.pop();
    }
    let over_lines = lines.len() > MAX_LINES;
    if over_lines {
        lines.truncate(MAX_LINES);
    }
    FileContent::Text {
        lines,
        truncated: truncated || over_bytes || over_lines,
    }
}

/// The 1-based line in `content` that first contains `query`
/// (case-insensitive), for jumping from a remote search hit into the file
/// when the provider could not name a line.
pub fn find_line_in_content(content: &FileContent, query: &str) -> Option<usize> {
    let needle = query.trim().to_lowercase();
    if needle.is_empty() {
        return None;
    }
    match content {
        FileContent::Binary => None,
        FileContent::Text { lines, .. } => lines
            .iter()
            .position(|line| line.to_lowercase().contains(&needle))
            .map(|index| index + 1),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn content_from_bytes_detects_binary_truncates_lines_and_size() {
        assert_eq!(content_from_bytes(&[0, 1, 2], false), FileContent::Binary);
        let long = "a\n".repeat(MAX_LINES + 10);
        match content_from_bytes(long.as_bytes(), false) {
            FileContent::Text { lines, truncated } => {
                assert_eq!(lines.len(), MAX_LINES);
                assert!(truncated);
            }
            other => panic!("expected text, got {other:?}"),
        }
        let over = vec![b'x'; MAX_BYTES as usize + 1];
        match content_from_bytes(&over, false) {
            FileContent::Text { lines, truncated } => {
                assert_eq!(lines.len(), 1);
                assert!(truncated);
            }
            other => panic!("expected text, got {other:?}"),
        }
        assert_eq!(
            content_from_bytes(b"a\nb\n", false),
            FileContent::Text {
                lines: vec!["a".to_string(), "b".to_string()],
                truncated: false
            }
        );
    }

    #[test]
    fn read_dir_and_flatten_use_repo_relative_strings() {
        let dir = tempfile::tempdir().expect("tempdir");
        std::fs::create_dir(dir.path().join("src")).expect("mkdir");
        std::fs::write(dir.path().join("src/main.rs"), "fn main() {}\n").expect("write");
        std::fs::write(dir.path().join("README.md"), "# hi\n").expect("write");

        let entries = read_dir(dir.path(), "");
        let paths: Vec<&str> = entries.iter().map(|entry| entry.path.as_str()).collect();
        assert_eq!(paths, ["src", "README.md"]);

        let mut expanded = HashSet::new();
        expanded.insert("src".to_string());
        let rows = flatten(dir.path(), &expanded);
        let rows: Vec<(usize, &str, bool)> = rows
            .iter()
            .map(|row| (row.depth, row.entry.path.as_str(), row.entry.is_dir))
            .collect();
        assert_eq!(
            rows,
            vec![
                (0, "src", true),
                (1, "src/main.rs", false),
                (0, "README.md", false),
            ],
            "paths are repo-relative, forward-slash, root is the empty string"
        );
    }

    #[test]
    fn find_readme_is_top_level_and_returns_relative_path() {
        let dir = tempfile::tempdir().expect("tempdir");
        std::fs::create_dir(dir.path().join("docs")).expect("mkdir");
        std::fs::write(dir.path().join("docs/README.md"), "# nested\n").expect("write");
        assert_eq!(find_readme(dir.path()), None, "nested READMEs do not count");
        std::fs::write(dir.path().join("README.md"), "# top\n").expect("write");
        assert_eq!(find_readme(dir.path()), Some("README.md".to_string()));
    }

    #[test]
    fn search_returns_relative_path_and_finds_line_case_insensitively() {
        let dir = tempfile::tempdir().expect("tempdir");
        let repo = dir.path();
        std::process::Command::new("git")
            .arg("-C")
            .arg(repo)
            .args(["init", "-q"])
            .status()
            .expect("git init");
        std::fs::create_dir(repo.join("src")).expect("mkdir");
        std::fs::write(
            repo.join("src/lib.rs"),
            "pub fn a() {}\n// NeEdLe here\npub fn b() {}\n",
        )
        .expect("write");

        let hits = search(repo, "needle", 50);
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].relative, "src/lib.rs");
        assert_eq!(hits[0].line, 2);
        let content = read_file_at(repo, "src/lib.rs");
        match &content {
            FileContent::Text { lines, .. } => assert_eq!(
                lines,
                &[
                    "pub fn a() {}".to_string(),
                    "// NeEdLe here".to_string(),
                    "pub fn b() {}".to_string(),
                ]
            ),
            other => panic!("a text file read as {other:?}"),
        }
        assert_eq!(find_line_in_content(&content, "needle"), Some(2));
        assert_eq!(find_line_in_content(&content, "missing"), None);
    }

    /// Directories first, then names in order, and no `.git`.
    #[test]
    fn directories_come_first_and_git_is_hidden() {
        let dir = tempfile::tempdir().expect("tempdir");
        for name in ["z.txt", "a.txt", ".git", ".jj", "src"] {
            let path = dir.path().join(name);
            if name == "src" || name == ".jj" {
                std::fs::create_dir(&path).expect("mkdir");
            } else {
                std::fs::write(&path, "x").expect("write");
            }
        }
        let entries = read_dir(dir.path(), "");
        let names: Vec<&str> = entries.iter().map(|e| e.name.as_str()).collect();
        assert_eq!(names, ["src", "a.txt", "z.txt"]);
        assert!(entries[0].is_dir);
    }

    /// An open directory's rows follow its own, indented one deeper.
    #[test]
    fn flattening_walks_open_directories_only() {
        let dir = tempfile::tempdir().expect("tempdir");
        std::fs::create_dir(dir.path().join("outer")).expect("mkdir");
        std::fs::create_dir(dir.path().join("outer/inner")).expect("mkdir");
        std::fs::write(dir.path().join("outer/inner/deep.txt"), "x").expect("write");
        std::fs::write(dir.path().join("top.txt"), "x").expect("write");

        let closed = flatten(dir.path(), &HashSet::new());
        let names: Vec<&str> = closed.iter().map(|r| r.entry.name.as_str()).collect();
        assert_eq!(
            names,
            ["outer", "top.txt"],
            "nothing under a closed directory"
        );

        let mut expanded = HashSet::new();
        expanded.insert("outer".to_string());
        let rows = flatten(dir.path(), &expanded);
        let names: Vec<&str> = rows.iter().map(|r| r.entry.name.as_str()).collect();
        assert_eq!(names, ["outer", "inner", "top.txt"]);
        assert_eq!(rows[1].depth, 1, "the child sits one deeper");

        expanded.insert("outer/inner".to_string());
        let rows = flatten(dir.path(), &expanded);
        let names: Vec<&str> = rows.iter().map(|r| r.entry.name.as_str()).collect();
        assert_eq!(names, ["outer", "inner", "deep.txt", "top.txt"]);
        assert_eq!(rows[2].depth, 2, "the grandchild sits two deep");
    }

    /// Text reads as lines; a trailing newline does not invent an empty
    /// last one.
    #[test]
    fn text_files_read_as_lines() {
        let dir = tempfile::tempdir().expect("tempdir");
        std::fs::write(dir.path().join("a.txt"), "one\ntwo\nthree\n").expect("write");
        assert_eq!(
            read_file_at(dir.path(), "a.txt"),
            FileContent::Text {
                lines: vec!["one".to_string(), "two".to_string(), "three".to_string()],
                truncated: false,
            }
        );
    }

    /// A null byte in the first block says binary, whatever the rest holds.
    #[test]
    fn binary_files_say_so() {
        let dir = tempfile::tempdir().expect("tempdir");
        std::fs::write(dir.path().join("a.bin"), b"ok\x00rest").expect("write");
        assert_eq!(read_file_at(dir.path(), "a.bin"), FileContent::Binary);
    }

    /// Both limits are said, not silently applied.
    #[test]
    fn long_files_are_cut_and_said_so() {
        let dir = tempfile::tempdir().expect("tempdir");
        let text = "line\n".repeat(MAX_LINES + 500);
        std::fs::write(dir.path().join("long.txt"), text).expect("write");
        match read_file_at(dir.path(), "long.txt") {
            FileContent::Text { lines, truncated } => {
                assert_eq!(lines.len(), MAX_LINES);
                assert!(truncated, "the cut must be said");
            }
            other => panic!("a text file read as {other:?}"),
        }
    }
}

#[cfg(test)]
mod search_tests {
    use super::search;

    #[test]
    fn the_search_finds_lines_in_tracked_and_ignored_skips_it() {
        let dir = tempfile::tempdir().expect("tempdir");
        let repo = dir.path();
        std::process::Command::new("git")
            .arg("-C")
            .arg(repo)
            .args(["init", "-q"])
            .status()
            .expect("git init");
        std::fs::write(
            repo.join("main.rs"),
            "fn main() {\n    println!(\"needle here\");\n}\n",
        )
        .unwrap();
        std::fs::write(repo.join("ignored.txt"), "needle in an ignored file\n").unwrap();
        std::fs::write(repo.join(".gitignore"), "ignored.txt\n").unwrap();
        std::fs::write(repo.join("bin.dat"), b"needle\0binary").unwrap();

        let hits = search(repo, "needle", 50);
        assert_eq!(
            hits.len(),
            1,
            "only the tracked text file matches: {hits:?}"
        );
        assert_eq!(hits[0].relative, "main.rs");
        assert_eq!(hits[0].line, 2);
        assert!(hits[0].text.contains("needle here"));

        // Case-insensitive and bounded.
        assert_eq!(search(repo, "NEEDLE", 1).len(), 1);
        assert!(search(repo, "   ", 50).is_empty());
        assert!(search(repo, "nothing-matches-this", 50).is_empty());
    }
}
