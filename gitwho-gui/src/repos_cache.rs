//! The last repository listing, kept between runs.
//!
//! Listing walks each account's provider over the network, and the panel is
//! visited far more often than repositories change. So the listing is cached
//! after every refresh and restored on the next start; a visit then shows
//! what was there last time without asking the network at all.
//!
//! A restored listing re-checks its local paths instead of trusting them: a
//! clone that was deleted since is no longer "已 clone", and a card that
//! said otherwise would be a wrong answer to the one question the panel is
//! open to answer (R8). What cannot be re-checked offline -- whether the
//! repository still exists on the server -- is what the 刷新 button is for.
//!
//! The file holds private repository names, so it is written like the
//! accounts file: 0600, and only ever read back by this app. It is derived
//! data: deleting it costs one refresh, nothing else.

use std::io::Write;
use std::path::{Path, PathBuf};

use crate::model::{RepoGroup, ReposState};

const HEADER: &str = "gitwho repos cache 1";

/// The cache holding `state`, as text. One line per repository.
///
/// Tab-separated, with backslashes and tabs escaped, because a repository
/// name is server data and this file must survive any of it (R8).
pub fn encode(state: &ReposState) -> String {
    let mut out = String::from(HEADER);
    out.push('\n');
    for group in &state.groups {
        for repo in &group.repos {
            let mut fields = vec![
                escape(&group.account),
                escape(&group.provider),
                escape(&repo.full_name),
                bool_text(repo.private).to_string(),
                escape(&repo.clone_url),
                escape(&repo.ssh_url),
                escape(&repo.html_url),
                escape(&repo.updated_at),
                escape(&repo.description),
                bool_text(repo.fork).to_string(),
                bool_text(repo.archived).to_string(),
                escape(&repo.local_path_display()),
            ];
            // The account and provider live on every row so a line is a
            // whole fact; the groups are rebuilt from them on the way back.
            fields.truncate(12);
            out.push_str(&fields.join("\t"));
            out.push('\n');
        }
    }
    out
}

/// The state `text` holds, or `None` when it is not this cache's text.
///
/// A cache that cannot be read is not an error to report: it is derived
/// data, and an empty list that says "点「刷新」列出仓库" is the honest state
/// to be in. What it must never do is come back half-understood.
pub fn decode(text: &str) -> Option<ReposState> {
    let mut lines = text.lines();
    if lines.next()? != HEADER {
        return None;
    }
    let mut state = ReposState {
        listed: true,
        ..ReposState::default()
    };
    for line in lines {
        let fields: Vec<&str> = line.split('\t').collect();
        if fields.len() != 12 {
            return None;
        }
        let account = unescape(fields[0]);
        let provider = unescape(fields[1]);
        let repo = crate::model::RepoRow {
            full_name: unescape(fields[2]),
            private: fields[3] == "1",
            clone_url: unescape(fields[4]),
            ssh_url: unescape(fields[5]),
            html_url: unescape(fields[6]),
            updated_at: unescape(fields[7]),
            description: unescape(fields[8]),
            fork: fields[9] == "1",
            archived: fields[10] == "1",
            local_path: match unescape(fields[11]) {
                display if display.is_empty() => None,
                display => Some(PathBuf::from(display)),
            },
        };
        match state.groups.iter_mut().find(|g| g.account == account) {
            Some(group) => group.repos.push(repo),
            None => state.groups.push(RepoGroup {
                account,
                provider,
                repos: vec![repo],
            }),
        }
    }
    Some(state)
}

/// Drops the local marks of clones that are no longer on this machine.
///
/// The server side cannot be re-checked offline; the disk can. A card for a
/// clone that was deleted since would otherwise keep saying 已 clone, and
/// its 历史 button would open onto an error.
pub fn revalidate_local(state: &mut ReposState) {
    for group in &mut state.groups {
        for repo in &mut group.repos {
            if let Some(path) = &repo.local_path {
                if !path.exists() {
                    repo.local_path = None;
                }
            }
        }
    }
}

/// Reads the cache at `path`, re-checks it against the disk, or `None`.
pub fn load(path: &Path) -> Option<ReposState> {
    let text = std::fs::read_to_string(path).ok()?;
    let mut state = decode(&text)?;
    revalidate_local(&mut state);
    Some(state)
}

/// Writes `state` to `path`, 0600 like the accounts file.
pub fn save(path: &Path, state: &ReposState) -> Result<(), String> {
    let text = encode(state);
    // A temporary file and a rename, for the same reason the accounts file
    // is written that way: a cache half-written by a crash must not come
    // back as a listing missing half its repositories.
    let temporary = path.with_extension("cache.tmp");
    {
        let mut file = std::fs::File::create(&temporary).map_err(|error| {
            crate::i18n::fill(
                crate::i18n::t("无法写入仓库缓存：{}"),
                &[crate::i18n::arg(&error)],
            )
        })?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let _ = file.set_permissions(std::fs::Permissions::from_mode(0o600));
        }
        file.write_all(text.as_bytes()).map_err(|error| {
            crate::i18n::fill(
                crate::i18n::t("无法写入仓库缓存：{}"),
                &[crate::i18n::arg(&error)],
            )
        })?;
    }
    std::fs::rename(&temporary, path).map_err(|error| {
        crate::i18n::fill(
            crate::i18n::t("无法写入仓库缓存：{}"),
            &[crate::i18n::arg(&error)],
        )
    })
}

/// The path a text field takes: `\` escapes itself, `\t` and `\n` their
/// characters, so no server-side name can split a line.
fn escape(value: &str) -> String {
    let mut out = String::with_capacity(value.len());
    for c in value.chars() {
        match c {
            '\\' => out.push_str("\\\\"),
            '\t' => out.push_str("\\t"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            other => out.push(other),
        }
    }
    out
}

fn unescape(value: &str) -> String {
    let mut out = String::with_capacity(value.len());
    let mut chars = value.chars();
    while let Some(c) = chars.next() {
        if c != '\\' {
            out.push(c);
            continue;
        }
        match chars.next() {
            Some('t') => out.push('\t'),
            Some('n') => out.push('\n'),
            Some('r') => out.push('\r'),
            Some('\\') => out.push('\\'),
            Some(other) => {
                out.push('\\');
                out.push(other);
            }
            None => out.push('\\'),
        }
    }
    out
}

fn bool_text(flag: bool) -> &'static str {
    if flag {
        "1"
    } else {
        "0"
    }
}

/// The repo's local path as a field that keeps an empty field empty.
trait LocalDisplay {
    fn local_path_display(&self) -> String;
}

impl LocalDisplay for crate::model::RepoRow {
    fn local_path_display(&self) -> String {
        match &self.local_path {
            Some(path) => path.display().to_string(),
            None => String::new(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn repo(name: &str, local: Option<&str>) -> crate::model::RepoRow {
        crate::model::RepoRow {
            full_name: name.to_string(),
            private: true,
            clone_url: format!("https://example.com/{name}.git"),
            ssh_url: format!("git@example.com:{name}.git"),
            html_url: format!("https://example.com/{name}"),
            updated_at: "2026-12-11T10:00:00Z".to_string(),
            description: "the api".to_string(),
            fork: false,
            archived: false,
            local_path: local.map(PathBuf::from),
        }
    }

    fn listing() -> ReposState {
        ReposState {
            listed: true,
            failures: vec![("Old".to_string(), "token expired".to_string())],
            groups: vec![
                RepoGroup {
                    account: "Personal".to_string(),
                    provider: "github".to_string(),
                    repos: vec![
                        repo("acme/api", Some("/src/acme/api")),
                        repo("acme/web", None),
                    ],
                },
                RepoGroup {
                    account: "Work".to_string(),
                    provider: "github".to_string(),
                    repos: vec![repo("corp/secret", None)],
                },
            ],
        }
    }

    /// Everything a line must survive: a tab, a newline, a backslash in a
    /// name -- server data, not local data (R8).
    #[test]
    fn a_listing_round_trips_through_the_cache() {
        let mut state = listing();
        state.groups[0].repos[0].description = "has\ttab and \\ slash\nnewline".to_string();
        let text = encode(&state);
        let back = decode(&text).expect("the cache reads back");
        assert_eq!(back.groups.len(), 2);
        assert_eq!(back.groups[0].account, "Personal");
        assert_eq!(back.groups[0].repos.len(), 2);
        assert_eq!(
            back.groups[0].repos[0].description,
            "has\ttab and \\ slash\nnewline"
        );
        assert_eq!(
            back.groups[0].repos[0].local_path,
            Some(PathBuf::from("/src/acme/api"))
        );
        assert_eq!(back.groups[0].repos[1].local_path, None);
        assert_eq!(back.groups[1].repos[0].full_name, "corp/secret");
        assert_eq!(back.groups[1].provider, "github");
    }

    /// A cache that is not this cache's text is not half-read.
    #[test]
    fn foreign_text_is_not_a_listing() {
        assert!(decode("").is_none());
        assert!(decode("gitwho repos cache 1\nonly\tone\tfield\n").is_none());
        assert!(decode("something else\n").is_none());
    }

    /// A clone that is gone is no longer said to be here; one that is still
    /// on disk keeps its mark.
    #[test]
    fn revalidation_drops_marks_for_clones_that_are_gone() {
        let dir = tempfile::tempdir().expect("tempdir");
        let here = dir.path().to_str().expect("utf8").to_string();
        let mut state = ReposState {
            listed: true,
            failures: Vec::new(),
            groups: vec![RepoGroup {
                account: "Personal".to_string(),
                provider: "github".to_string(),
                repos: vec![
                    repo("acme/here", Some(&here)),
                    repo("acme/gone", Some("/definitely/not/here/at/all")),
                ],
            }],
        };
        revalidate_local(&mut state);
        assert_eq!(
            state.groups[0].repos[0].local_path,
            Some(PathBuf::from(&here))
        );
        assert_eq!(state.groups[0].repos[1].local_path, None);
    }

    /// The file is written whole by a rename, and reads back what was
    /// written.
    #[test]
    fn saving_and_loading_a_cache_file() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("repos.cache");
        let state = listing();
        save(&path, &state).expect("the cache is written");
        let back = load(&path).expect("the cache is read back");
        assert_eq!(back.groups.len(), 2);
        // The listing's local path (/src/acme/api) does not exist here, so
        // revalidation has already cleared it.
        assert_eq!(back.groups[0].repos[0].local_path, None);
        assert_eq!(back.groups[0].repos[1].full_name, "acme/web");
    }
}
