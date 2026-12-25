//! Rewriting `.mcp.json` so provider MCP servers launch through `exec`.
//!
//! An MCP server is a long-lived process started by an editor or agent, and it
//! inherits that launcher's environment wholesale. A `.mcp.json` that runs
//! `gitea-mcp` with no `env` block -- the common case, and the one this was
//! written against -- therefore holds whatever credential happened to be
//! ambient when the editor started, for as long as the editor runs.
//!
//! Wrapping the command rather than writing an `env` block is deliberate:
//! these files are usually committed, and a token in one would be a secret in
//! version control (R10).
//!
//! The rewrite is also a write to a file kova does not own, so it is never a
//! bare `write`: [`sync_with_journal`] copies the file and records a
//! [`Kind::McpRewrite`](crate::installed::Kind::McpRewrite) row before the first
//! byte changes, which is what lets `uninstall` put the original back.

use std::path::{Path, PathBuf};

use serde_json::{Map, Value};

use crate::cli_i18n::{t, tf};
use crate::installed::{self, Entry, Journal, Kind};

#[derive(Debug, thiserror::Error)]
pub enum McpError {
    #[error("not valid JSON: {0}")]
    Parse(#[from] serde_json::Error),
}

/// Command fragments that identify a server as talking to a git provider.
///
/// Matched against the command and its arguments, so both a packaged binary
/// (`gitea-mcp`) and an npx invocation (`@modelcontextprotocol/server-github`)
/// are caught. Deliberately a small explicit list: wrapping something that
/// needs no credential is harmless but confusing, and silently missing one is
/// the failure that matters, so `doctor` reports what is still unwrapped.
const PROVIDER_MARKERS: &[&str] = &[
    "gitea-mcp",
    "forgejo-mcp",
    "github-mcp",
    "gitlab-mcp",
    "server-github",
    "server-gitlab",
    "server-gitea",
];

fn is_provider_server(server: &Map<String, Value>) -> bool {
    let mut haystack = String::new();
    if let Some(Value::String(command)) = server.get("command") {
        haystack.push_str(command);
    }
    if let Some(Value::Array(args)) = server.get("args") {
        for arg in args {
            if let Value::String(arg) = arg {
                haystack.push(' ');
                haystack.push_str(arg);
            }
        }
    }

    PROVIDER_MARKERS
        .iter()
        .any(|marker| haystack.contains(marker))
}

/// Already launching through kova?
fn is_wrapped(server: &Map<String, Value>) -> bool {
    let Some(Value::Array(args)) = server.get("args") else {
        return false;
    };
    // The command path varies by install location, so the reliable signal is
    // the argument shape kova itself writes.
    matches!(args.first(), Some(Value::String(first)) if first == "exec")
}

/// Rewrite provider servers to launch through `kova exec`.
///
/// Returns the new document and the names of the servers changed. Servers that
/// touch no provider, and servers already wrapped, are left exactly as they
/// were.
pub fn wrap(json: &str, kova_path: &str) -> Result<(String, Vec<String>), McpError> {
    let mut doc: Value = serde_json::from_str(json)?;
    let mut changed = Vec::new();

    if let Some(Value::Object(servers)) = doc.get_mut("mcpServers") {
        for (name, server) in servers.iter_mut() {
            let Value::Object(server) = server else {
                continue;
            };
            if !is_provider_server(server) || is_wrapped(server) {
                continue;
            }

            let Some(Value::String(original_command)) = server.get("command").cloned() else {
                continue;
            };
            let original_args = match server.get("args") {
                Some(Value::Array(args)) => args.clone(),
                _ => Vec::new(),
            };

            let mut new_args = vec![
                Value::String("exec".to_string()),
                Value::String("--".to_string()),
                Value::String(original_command),
            ];
            new_args.extend(original_args);

            server.insert("command".to_string(), Value::String(kova_path.to_string()));
            server.insert("args".to_string(), Value::Array(new_args));
            changed.push(name.clone());
        }
    }

    Ok((serde_json::to_string_pretty(&doc)?, changed))
}

/// Wrap every provider server in `paths`, filing a backup and a journal row
/// before each file is written.
///
/// Returns the lines to print, one per input path in the order given, plus the
/// blank line and hint that close a dry run. The whole report comes back rather
/// than just the changed names because `main` must not re-derive "did anything
/// change" from the text it is about to print -- two answers to that question
/// is one answer too many (R8).
///
/// The order is the reason this is a function rather than a loop at the call
/// site, and it is the same order [`crate::init::write_with_journal`] uses:
///
/// 1. read the file and wrap it in memory -- nothing has changed yet;
/// 2. stop here when no server needs wrapping, or when `write` is false: a dry
///    run copies nothing, records nothing and touches no byte;
/// 3. read the journal, and stop if it cannot be read -- a write that could not
///    be recorded must not happen at all;
/// 4. copy the file into `dir/backups/<at>/`, **before** the first byte
///    changes, so the copy is the file as it was;
/// 5. write through [`installed::write_atomic`], which follows a dotfiles
///    symlink and gives the file back the mode it already had;
/// 6. record it in `dir/installed.toml`.
///
/// Every failure is returned, and one after step 5 says so in as many words:
/// the file has changed and there is no row pointing at the copy, which the user
/// has to be told rather than left to discover (R8).
///
/// `dir` is the directory the journal lives in -- the caller's config directory,
/// the one that honours `KOVA_CONFIG` -- and not something derived from `home`
/// here: `uninstall` reads [`Journal::load`] from that same directory, so a row
/// filed anywhere else is a write with no undo.
///
/// The journal is loaded once and saved after each file, so an interrupted run
/// keeps the rows for the files it already rewrote.
pub fn sync_with_journal(
    dir: &Path,
    paths: &[PathBuf],
    kova_path: &str,
    write: bool,
    at: &str,
) -> Result<Vec<String>, String> {
    let mut report = Vec::new();
    let mut any_changes = false;
    // Loaded on the first file that actually needs writing: a dry run, and a
    // run where nothing needs wrapping, must not read (let alone rewrite) the
    // journal.
    let mut journal: Option<Journal> = None;

    for path in paths {
        let original = std::fs::read_to_string(path).map_err(|error| {
            tf(
                "cannot read {}: {}",
                "无法读取 {}：{}",
                &[&path.display(), &error],
            )
        })?;

        let (rewritten, changed) = wrap(&original, kova_path)
            .map_err(|error| tf("{}: {}", "{}：{}", &[&path.display(), &error]))?;

        if changed.is_empty() {
            report.push(tf(
                "{}: nothing to change",
                "{}：无需改动",
                &[&path.display()],
            ));
            continue;
        }
        any_changes = true;
        let names = changed.join(", ");

        if !write {
            report.push(tf(
                "{}: would wrap {}",
                "{}：将改写 {}",
                &[&path.display(), &names],
            ));
            continue;
        }

        let journal = match &mut journal {
            Some(journal) => journal,
            None => {
                // A journal that cannot be read is refused, not replaced:
                // saving over it would throw away every earlier row and leave
                // this write looking like the only one kova ever made.
                let loaded = Journal::load(dir);
                if loaded.damaged() {
                    return Err(tf(
                        "cannot record the write to {}: {} is not a readable journal; \
                         move it aside and re-run",
                        "无法记账，因此没有写入 {}：{} 不是可读的 journal；请把它移开再重跑",
                        &[&path.display(), &installed::journal_path(dir).display()],
                    ));
                }
                journal.insert(loaded)
            }
        };

        // Before the write, never after: a config kova has already rewritten and
        // cannot put back is the failure this ledger exists to prevent.
        let backup = installed::backup(dir, path, at)?;

        installed::write_atomic(path, &rewritten)?;

        // The marker is what was substituted -- the path now in `command` -- so
        // `uninstall` has a string to search the file for even when the journal
        // is all it has.
        journal.record(Entry {
            kind: Kind::McpRewrite,
            path: path.to_path_buf(),
            marker: Some(kova_path.to_string()),
            at: at.to_string(),
            backup: Some(backup),
        });
        journal.save(dir).map_err(|error| {
            tf(
                "wrote {} but could not record it: {}",
                "已写入 {}，但记账失败：{}",
                &[&path.display(), &error],
            )
        })?;

        report.push(tf(
            "{}: wrapped {}",
            "{}：已改写 {}",
            &[&path.display(), &names],
        ));
    }

    if any_changes && !write {
        report.push(String::new());
        report.push(
            t(
                "nothing was written; re-run with --write to apply",
                "未写入任何内容；加 --write 重跑即可应用",
            )
            .to_string(),
        );
    }

    Ok(report)
}

/// Provider servers still launching without `exec` -- the ones inheriting
/// whatever credential is ambient. Read-only; for `doctor`.
pub fn unwrapped_servers(json: &str) -> Result<Vec<String>, McpError> {
    let doc: Value = serde_json::from_str(json)?;
    let mut found = Vec::new();

    if let Some(Value::Object(servers)) = doc.get("mcpServers") {
        for (name, server) in servers {
            let Value::Object(server) = server else {
                continue;
            };
            if is_provider_server(server) && !is_wrapped(server) {
                found.push(name.clone());
            }
        }
    }

    Ok(found)
}
