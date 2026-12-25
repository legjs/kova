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

use std::path::PathBuf;

use serde_json::{Map, Value};

use crate::cli_i18n::{t, tf};
use crate::installed::{self, Journal, Kind};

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

/// What [`unwrap`] found in a document.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Unwrapped {
    /// The document with kova's wrappers taken back out.
    pub json: String,
    /// The servers whose original command and arguments were put back.
    pub restored: Vec<String>,
    /// Servers that still launch through kova in a shape kova cannot undo:
    /// `exec --` with nothing after it, or an argument that is not a string.
    /// Left exactly as they are, and named so the caller can say so.
    pub unclear: Vec<String>,
}

/// Take kova's wrappers back out of a document -- the inverse of [`wrap`].
///
/// A server kova rewrapped carries its own undo: the command it now runs is
/// kova, its first two arguments are the `exec --` kova put there, and the next
/// one is the command that was substituted. Reading that back out of the file,
/// rather than writing the copy filed before the rewrite over the whole
/// document, is what keeps everything the user added since -- a second server,
/// an `env` block, a key in the server kova wrapped -- exactly as it is. The
/// spec is explicit that undo is "remove the block", never "restore the
/// backup".
///
/// `kova_path` is the path the journal recorded (the string kova substituted,
/// which is also the row's marker). A server counts as kova's when its command
/// names that path, or names a file of the same name: kova installed somewhere
/// else is still the wrapper that was put there, and a server launching some
/// other program with `exec --` is not kova's to unwrap.
///
/// The document is re-serialized only when something was restored, so a file
/// with no wrapper of kova's is not reformatted for nothing.
pub fn unwrap(json: &str, kova_path: Option<&str>) -> Result<Unwrapped, McpError> {
    let mut doc: Value = serde_json::from_str(json)?;
    let mut restored = Vec::new();
    let mut unclear = Vec::new();

    if let Some(Value::Object(servers)) = doc.get_mut("mcpServers") {
        for (name, server) in servers.iter_mut() {
            let Value::Object(server) = server else {
                continue;
            };
            let Some(Value::Array(args)) = server.get("args") else {
                continue;
            };
            let Some(command) = server.get("command").and_then(Value::as_str) else {
                continue;
            };
            let opens_kova_exec = args.first().and_then(Value::as_str) == Some("exec")
                && args.get(1).and_then(Value::as_str) == Some("--");
            if !opens_kova_exec || !is_kova_path(command, kova_path) {
                continue;
            }

            let Some(Value::String(original)) = args.get(2) else {
                unclear.push(name.clone());
                continue;
            };
            let rest: Vec<Value> = args[3..].to_vec();

            server.insert("command".to_string(), Value::String(original.clone()));
            server.insert("args".to_string(), Value::Array(rest));
            restored.push(name.clone());
        }
    }

    Ok(Unwrapped {
        json: if restored.is_empty() {
            json.to_string()
        } else {
            serde_json::to_string_pretty(&doc)?
        },
        restored,
        unclear,
    })
}

/// Whether a server's `command` is kova itself.
///
/// The full path when the journal remembered it, and the file name as the
/// fallback for both spellings of "the same program installed somewhere else":
/// a row written before kova moved, and a row with no marker at all.
fn is_kova_path(command: &str, kova_path: Option<&str>) -> bool {
    // Both separators, for the reason `shim::matches_any` gives: `Path` on unix
    // does not treat a backslash as one, so a Windows path arrives as one long
    // file name.
    fn file_name(path: &str) -> &str {
        let file = path.rsplit(['/', '\\']).next().unwrap_or(path);
        file.strip_suffix(".exe").unwrap_or(file)
    }
    match kova_path {
        Some(path) => command == path || file_name(command) == file_name(path),
        None => file_name(command) == "kova",
    }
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
/// What is decided here is only *which* files change and what their new bytes
/// are:
///
/// 1. read the file and wrap it in memory -- nothing has changed yet;
/// 2. stop here when no server needs wrapping, or when `write` is false: a dry
///    run copies nothing, records nothing and touches no byte;
/// 3. resolve the config directory, read the journal once, and stop if it cannot
///    be read -- a write that could not be recorded must not happen at all;
/// 4. hand the new bytes to [`installed::rewrite_with_journal`], which owns the
///    order every outside write has to follow: copy into `dir/backups/<at>/`
///    **before** the first byte changes, write through
///    [`installed::write_atomic`], then record and save the row.
///
/// The order lives in one place on purpose: `init` writes the same way, and two
/// copies of an ordering this branch spent four tasks getting right is two
/// copies that can drift apart.
///
/// `config_dir` is a *thunk*, not a path: it is resolved on the first file that
/// actually needs writing, so a dry run on a machine where `HOME` is unset still
/// prints what it would do instead of failing over a directory it never needed.
/// When it is resolved it is the caller's config directory -- the one that
/// honours `KOVA_CONFIG` -- and not something derived from `home` here:
/// `uninstall` reads [`Journal::load`] from that same directory, so a row filed
/// anywhere else is a write with no undo.
///
/// The journal is loaded once and saved after each file, so an interrupted run
/// keeps the rows for the files it already rewrote.
pub fn sync_with_journal(
    config_dir: impl FnOnce() -> Result<PathBuf, String>,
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
    let mut resolve = Some(config_dir);
    let mut resolved: Option<PathBuf> = None;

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

        // Only now is the directory needed, and only now is it resolved: a dry
        // run files nothing, so it must not fail over a directory it never
        // needed.
        if resolved.is_none() {
            resolved = Some((resolve
                .take()
                .expect("resolved once, on the first write"))(
            )?);
        }
        let dir = resolved
            .as_deref()
            .expect("the config directory is resolved just above");

        let journal = match &mut journal {
            Some(journal) => journal,
            None => journal.insert(Journal::load(dir)),
        };

        // The marker is what was substituted -- the path now in `command` -- so
        // `uninstall` has a string to search the file for even when the journal
        // is all it has.
        installed::rewrite_with_journal(
            dir,
            journal,
            path,
            &rewritten,
            Kind::McpRewrite,
            Some(kova_path.to_string()),
            at,
        )?;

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
