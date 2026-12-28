use std::path::PathBuf;
use std::process::Command;

use kova::mcp;

/// The shape found in the wild, and the reason this module exists: a provider
/// MCP with no `env` block at all, so it inherits whatever the shell had.
const REAL_SHAPE: &str = r#"{
  "mcpServers": {
    "gitea": {
      "type": "stdio",
      "command": "/opt/mcp/gitea-mcp",
      "args": ["-d"]
    },
    "sequential-thinking": {
      "type": "stdio",
      "command": "npx",
      "args": ["-y", "@modelcontextprotocol/server-sequential-thinking"],
      "env": {}
    }
  }
}"#;

#[test]
fn wraps_a_provider_server_so_it_launches_through_exec() {
    let (rewritten, changed) = mcp::wrap(REAL_SHAPE, "/usr/local/bin/kova").unwrap();

    assert_eq!(changed, vec!["gitea".to_string()]);

    let parsed: serde_json::Value = serde_json::from_str(&rewritten).unwrap();
    let gitea = &parsed["mcpServers"]["gitea"];
    assert_eq!(gitea["command"], "/usr/local/bin/kova");
    assert_eq!(
        gitea["args"],
        serde_json::json!(["exec", "--", "/opt/mcp/gitea-mcp", "-d"])
    );
}

#[test]
fn leaves_servers_that_touch_no_provider_alone() {
    let (rewritten, _) = mcp::wrap(REAL_SHAPE, "/usr/local/bin/kova").unwrap();

    let parsed: serde_json::Value = serde_json::from_str(&rewritten).unwrap();
    let other = &parsed["mcpServers"]["sequential-thinking"];
    assert_eq!(other["command"], "npx");
    assert_eq!(
        other["args"],
        serde_json::json!(["-y", "@modelcontextprotocol/server-sequential-thinking"])
    );
}

#[test]
fn wrapping_twice_does_not_double_wrap() {
    // `mcp sync` will be run again whenever a server is added. A second pass
    // must be a no-op, or the command grows a new `kova exec --` prefix
    // every time.
    let (once, _) = mcp::wrap(REAL_SHAPE, "/usr/local/bin/kova").unwrap();
    let (twice, changed) = mcp::wrap(&once, "/usr/local/bin/kova").unwrap();

    assert!(
        changed.is_empty(),
        "second pass reported changes: {changed:?}"
    );
    assert_eq!(once, twice, "second pass altered the file");
}

#[test]
fn unrelated_keys_and_their_order_survive() {
    // These files are committed. Reordering keys would turn a one-line change
    // into a whole-file diff.
    let input = r#"{
  "mcpServers": {
    "zzz-last": { "command": "npx", "args": ["thing"] },
    "gitea": { "command": "gitea-mcp", "args": ["-d"] },
    "aaa-first": { "command": "npx", "args": ["other"] }
  }
}"#;

    let (rewritten, _) = mcp::wrap(input, "/usr/local/bin/kova").unwrap();

    let order: Vec<&str> = rewritten
        .lines()
        .filter_map(|l| {
            let t = l.trim();
            ["\"zzz-last\"", "\"gitea\"", "\"aaa-first\""]
                .iter()
                .find(|k| t.starts_with(*k))
                .copied()
        })
        .collect();
    assert_eq!(order, vec!["\"zzz-last\"", "\"gitea\"", "\"aaa-first\""]);
}

#[test]
fn a_server_with_no_provider_marker_is_not_touched() {
    let input = r#"{
  "mcpServers": {
    "filesystem": {
      "command": "npx",
      "args": ["-y", "@modelcontextprotocol/server-filesystem", "/home/someone"]
    }
  }
}"#;

    let (_, changed) = mcp::wrap(input, "/usr/local/bin/kova").unwrap();

    assert!(
        changed.is_empty(),
        "a non-provider server was wrapped: {changed:?}"
    );
}

#[test]
fn reports_which_servers_still_run_unwrapped() {
    // What `doctor` needs: naming the exposure without changing anything.
    let unwrapped = mcp::unwrapped_servers(REAL_SHAPE).unwrap();

    assert_eq!(unwrapped, vec!["gitea".to_string()]);
}

// --- `mcp sync` must not write anything it cannot undo ---------------------

/// A `.mcp.json` that `mcp::wrap` will change: one provider server, unwrapped.
const NEEDS_WRAPPING: &str = r#"{"mcpServers":{"gh":{"command":"npx","args":["github-mcp"]}}}"#;

/// The config directory for a test run.
///
/// `sync_with_journal` takes a thunk, not a path, so that a dry run never
/// resolves one. A test always knows the directory, so it answers at once.
fn config_dir(dir: &std::path::Path) -> impl FnOnce() -> Result<PathBuf, String> + '_ {
    move || Ok(dir.to_path_buf())
}

#[test]
fn a_wrapped_mcp_config_is_backed_up_and_recorded() {
    let dir = tempfile::tempdir().unwrap();
    let config = dir.path().join(".mcp.json");
    let original = r#"{"mcpServers":{"gh":{"command":"npx","args":["github-mcp"]}}}"#;
    std::fs::write(&config, original).unwrap();

    kova::mcp::sync_with_journal(
        config_dir(dir.path()),
        std::slice::from_ref(&config),
        "/usr/local/bin/kova",
        true,
        "2026-12-25T10:00:00Z",
    )
    .expect("the sync should succeed");

    assert!(std::fs::read_to_string(&config)
        .unwrap()
        .contains("/usr/local/bin/kova"));

    let journal = kova::installed::Journal::load(dir.path());
    let entry = &journal.entries()[0];
    assert_eq!(entry.kind, kova::installed::Kind::McpRewrite);
    let backup = dir.path().join(entry.backup.as_ref().unwrap());
    assert_eq!(std::fs::read_to_string(backup).unwrap(), original);
}

#[test]
fn a_dry_run_never_writes_a_backup_or_a_journal_entry() {
    let dir = tempfile::tempdir().unwrap();
    let config = dir.path().join(".mcp.json");
    // `NEEDS_WRAPPING`, not a config with no provider server in it: one that
    // matches nothing is skipped before the `write` flag is ever looked at, so
    // the test would stay green with the dry-run guard deleted. This one would
    // be rewritten (and copied, and recorded) if the guard were not there.
    std::fs::write(&config, NEEDS_WRAPPING).unwrap();

    kova::mcp::sync_with_journal(
        config_dir(dir.path()),
        std::slice::from_ref(&config),
        "/usr/local/bin/kova",
        false,
        "2026-12-25T10:00:00Z",
    )
    .unwrap();

    assert_eq!(
        std::fs::read_to_string(&config).unwrap(),
        NEEDS_WRAPPING,
        "a dry run must not touch a byte"
    );
    assert!(!dir.path().join("backups").exists());
    assert!(
        !dir.path().join("installed.toml").exists(),
        "a dry run must not create a journal"
    );
    assert!(kova::installed::Journal::load(dir.path())
        .entries()
        .is_empty());
}

#[test]
fn a_dry_run_does_not_need_a_config_directory_to_print_its_report() {
    let dir = tempfile::tempdir().unwrap();
    let config = dir.path().join(".mcp.json");
    std::fs::write(&config, NEEDS_WRAPPING).unwrap();

    // A machine with no `HOME`: `main`'s `config_dir` cannot answer, and a dry
    // run files nothing, so it must still say what it would do rather than fail
    // over a directory it never needed.
    let report = kova::mcp::sync_with_journal(
        || Err("cannot find kova's config directory: HOME is not set".to_string()),
        std::slice::from_ref(&config),
        "/usr/local/bin/kova",
        false,
        "t",
    )
    .expect("a dry run must not need the config directory");

    assert!(
        report.iter().any(|line| line.contains("would wrap")),
        "{report:?}"
    );
    assert_eq!(std::fs::read_to_string(&config).unwrap(), NEEDS_WRAPPING);
}

#[test]
fn a_write_that_needs_a_config_directory_it_cannot_find_writes_nothing() {
    let dir = tempfile::tempdir().unwrap();
    let config = dir.path().join(".mcp.json");
    std::fs::write(&config, NEEDS_WRAPPING).unwrap();

    // The same machine, with `--write`: the directory *is* needed now, and the
    // reason it is missing is what the user gets. Nothing may be written on the
    // way to that error (R8).
    let error = kova::mcp::sync_with_journal(
        || Err("cannot find kova's config directory: HOME is not set".to_string()),
        std::slice::from_ref(&config),
        "/usr/local/bin/kova",
        true,
        "t",
    )
    .expect_err("a write with nowhere to file its row must fail");

    assert!(error.contains("config directory"), "{error}");
    assert_eq!(std::fs::read_to_string(&config).unwrap(), NEEDS_WRAPPING);
    assert!(!dir.path().join("backups").exists());
}

#[test]
fn the_journal_row_names_the_kova_path_that_was_substituted() {
    let dir = tempfile::tempdir().unwrap();
    let config = dir.path().join(".mcp.json");
    std::fs::write(&config, NEEDS_WRAPPING).unwrap();

    kova::mcp::sync_with_journal(
        config_dir(dir.path()),
        std::slice::from_ref(&config),
        "/usr/local/bin/kova",
        true,
        "2026-12-25T10:00:00Z",
    )
    .unwrap();

    let journal = kova::installed::Journal::load(dir.path());
    let entry = &journal.entries()[0];
    // What `uninstall` searches for when the journal is all it has: the path
    // that replaced the original command.
    assert_eq!(entry.marker.as_deref(), Some("/usr/local/bin/kova"));
    assert_eq!(entry.at, "2026-12-25T10:00:00Z");
    assert_eq!(entry.path, config);
}

#[test]
fn a_config_that_needs_no_change_gets_no_backup_and_no_row() {
    let dir = tempfile::tempdir().unwrap();
    let config = dir.path().join(".mcp.json");
    // Already wrapped, so there is nothing to undo and nothing to copy.
    std::fs::write(
        &config,
        r#"{"mcpServers":{"gh":{"command":"/usr/local/bin/kova","args":["exec","--","npx","github-mcp"]}}}"#,
    )
    .unwrap();
    let before = std::fs::read_to_string(&config).unwrap();

    kova::mcp::sync_with_journal(
        config_dir(dir.path()),
        std::slice::from_ref(&config),
        "/usr/local/bin/kova",
        true,
        "2026-12-25T10:00:00Z",
    )
    .unwrap();

    assert_eq!(std::fs::read_to_string(&config).unwrap(), before);
    assert!(!dir.path().join("backups").exists());
    assert!(kova::installed::Journal::load(dir.path())
        .entries()
        .is_empty());
}

#[test]
fn a_backup_that_cannot_be_taken_leaves_the_config_alone() {
    let dir = tempfile::tempdir().unwrap();
    let config = dir.path().join(".mcp.json");
    std::fs::write(&config, NEEDS_WRAPPING).unwrap();
    // A file where the backup directory goes: the copy cannot be filed, so the
    // write must not happen either (R8 -- no silently un-undoable write).
    std::fs::write(dir.path().join("backups"), "not a directory").unwrap();

    let error = kova::mcp::sync_with_journal(
        config_dir(dir.path()),
        std::slice::from_ref(&config),
        "/usr/local/bin/kova",
        true,
        "2026-12-25T10:00:00Z",
    )
    .expect_err("a write with no backup must fail");

    assert!(!error.is_empty());
    assert_eq!(std::fs::read_to_string(&config).unwrap(), NEEDS_WRAPPING);
    assert!(kova::installed::Journal::load(dir.path())
        .entries()
        .is_empty());
}

#[test]
fn a_damaged_journal_stops_the_write_before_it_happens() {
    let dir = tempfile::tempdir().unwrap();
    let config = dir.path().join(".mcp.json");
    std::fs::write(&config, NEEDS_WRAPPING).unwrap();
    std::fs::write(dir.path().join("installed.toml"), "not = = toml").unwrap();

    let error = kova::mcp::sync_with_journal(
        config_dir(dir.path()),
        std::slice::from_ref(&config),
        "/usr/local/bin/kova",
        true,
        "2026-12-25T10:00:00Z",
    )
    .expect_err("a write that could not be recorded must not happen");

    // The message has to name the journal: the user has to move it aside.
    assert!(error.contains("installed.toml"), "{error}");
    assert_eq!(std::fs::read_to_string(&config).unwrap(), NEEDS_WRAPPING);
    assert!(!dir.path().join("backups").exists());
}

#[test]
fn the_report_says_would_wrap_then_wrapped_and_hints_only_for_a_dry_run() {
    let dir = tempfile::tempdir().unwrap();
    let config = dir.path().join(".mcp.json");
    std::fs::write(&config, NEEDS_WRAPPING).unwrap();
    // A second file with nothing to change, so the report is not one line.
    let quiet = dir.path().join("quiet.mcp.json");
    std::fs::write(&quiet, r#"{"mcpServers":{"fs":{"command":"npx"}}}"#).unwrap();
    let paths = [config.clone(), quiet.clone()];

    let dry = kova::mcp::sync_with_journal(
        config_dir(dir.path()),
        &paths,
        "/usr/local/bin/kova",
        false,
        "t",
    )
    .unwrap();
    assert!(
        dry.iter().any(|line| line.contains("would wrap")),
        "{dry:?}"
    );
    assert!(
        dry.iter().any(|line| line.contains("nothing to change")),
        "{dry:?}"
    );
    assert!(
        dry.iter().any(|line| line.contains("re-run with --write")),
        "a dry run must say how to apply it: {dry:?}"
    );
    assert_eq!(std::fs::read_to_string(&config).unwrap(), NEEDS_WRAPPING);

    let wrote = kova::mcp::sync_with_journal(
        config_dir(dir.path()),
        &paths,
        "/usr/local/bin/kova",
        true,
        "2026-12-25T10:00:00Z",
    )
    .unwrap();
    assert!(
        wrote.iter().any(|line| line.contains("wrapped")),
        "{wrote:?}"
    );
    assert!(
        !wrote
            .iter()
            .any(|line| line.contains("re-run with --write")),
        "a write must not hint at applying itself: {wrote:?}"
    );
    assert!(std::fs::read_to_string(&config)
        .unwrap()
        .contains("/usr/local/bin/kova"));
}

/// The inverse of `wrap`: what an uninstall needs, and the reason it is not a
/// restore of the filed copy. Everything around the wrapper stays, including
/// the keys the user added to the server kova rewrapped.
#[test]
fn unwrapping_puts_the_original_command_back_and_leaves_the_rest_alone() {
    let wrapped = r#"{
  "mcpServers": {
    "gitea": {
      "command": "/usr/local/bin/kova",
      "args": ["exec", "--", "/opt/mcp/gitea-mcp", "-d"],
      "env": {"GITEA_HOST": "mine"}
    },
    "mine": {"command": "my-own-server"}
  }
}"#;

    let done = mcp::unwrap(wrapped, Some("/usr/local/bin/kova")).unwrap();

    assert_eq!(done.restored, vec!["gitea".to_string()]);
    assert!(done.unclear.is_empty());
    let parsed: serde_json::Value = serde_json::from_str(&done.json).unwrap();
    assert_eq!(
        parsed["mcpServers"]["gitea"]["command"],
        "/opt/mcp/gitea-mcp"
    );
    assert_eq!(
        parsed["mcpServers"]["gitea"]["args"],
        serde_json::json!(["-d"])
    );
    assert_eq!(
        parsed["mcpServers"]["gitea"]["env"]["GITEA_HOST"], "mine",
        "an env block kova did not write survives"
    );
    assert_eq!(parsed["mcpServers"]["mine"]["command"], "my-own-server");
}

/// Only kova's own wrapper is kova's to undo: another program that happens to
/// launch through `exec --` is not.
#[test]
fn unwrapping_leaves_another_tools_exec_wrapper_alone() {
    let other =
        r#"{"mcpServers":{"x":{"command":"/opt/other-tool","args":["exec","--","npx","x"]}}}"#;

    let done = mcp::unwrap(other, Some("/usr/local/bin/kova")).unwrap();

    assert!(done.restored.is_empty());
    assert!(done.unclear.is_empty());
    assert_eq!(done.json, other, "nothing to do, so nothing is reformatted");
}

/// A wrapper kova cannot undo -- `exec --` with nothing after it -- is named
/// rather than guessed at.
#[test]
fn a_wrapper_with_no_original_command_is_reported_as_unclear() {
    let broken = r#"{"mcpServers":{"x":{"command":"/usr/local/bin/kova","args":["exec","--"]}}}"#;

    let done = mcp::unwrap(broken, Some("/usr/local/bin/kova")).unwrap();

    assert!(done.restored.is_empty());
    assert_eq!(done.unclear, vec!["x".to_string()]);
    assert_eq!(done.json, broken);
}

/// A row written before kova moved still finds its own wrapper: the marker is
/// the path kova was installed at, and the file holds the path it is at now.
#[test]
fn a_wrapper_is_recognised_after_kova_moves() {
    let moved = r#"{"mcpServers":{"x":{"command":"/opt/homebrew/bin/kova","args":["exec","--","npx","github-mcp"]}}}"#;

    let done = mcp::unwrap(moved, Some("/usr/local/bin/kova")).unwrap();

    assert_eq!(done.restored, vec!["x".to_string()]);
    let parsed: serde_json::Value = serde_json::from_str(&done.json).unwrap();
    assert_eq!(parsed["mcpServers"]["x"]["command"], "npx");
}

/// A round trip: `wrap` then `unwrap` gives the servers back.
#[test]
fn wrapping_and_unwrapping_is_a_round_trip() {
    let (wrapped, _) = mcp::wrap(REAL_SHAPE, "/usr/local/bin/kova").unwrap();
    let done = mcp::unwrap(&wrapped, Some("/usr/local/bin/kova")).unwrap();

    assert_eq!(done.restored, vec!["gitea".to_string()]);
    let before: serde_json::Value = serde_json::from_str(REAL_SHAPE).unwrap();
    let after: serde_json::Value = serde_json::from_str(&done.json).unwrap();
    assert_eq!(after["mcpServers"], before["mcpServers"]);
}

// --- `mcp sync` at the CLI: default files and --check ----------------------

#[test]
fn check_reports_an_unwrapped_server_and_exits_one() {
    let dir = tempfile::tempdir().unwrap();
    let config = dir.path().join("claude.json");
    std::fs::write(
        &config,
        r#"{"numStartups":3,"mcpServers":{"gh":{"command":"npx","args":["github-mcp"]}}}"#,
    )
    .unwrap();

    let output = Command::new(env!("CARGO_BIN_EXE_kova"))
        .args(["mcp", "sync", "--check", config.to_str().unwrap()])
        .env("KOVA_CONFIG", dir.path().join("accounts.toml"))
        .output()
        .unwrap();

    assert_eq!(
        output.status.code(),
        Some(1),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(String::from_utf8_lossy(&output.stdout).contains("gh"));
    assert!(
        !std::fs::read_to_string(&config).unwrap().contains("kova"),
        "--check must not write"
    );
}

#[test]
fn wrapping_keeps_top_level_keys_that_are_not_mcp_servers() {
    let dir = tempfile::tempdir().unwrap();
    let config = dir.path().join("claude.json");
    std::fs::write(
        &config,
        r#"{"numStartups":3,"tipsHistory":["a"],"mcpServers":{"gh":{"command":"npx","args":["github-mcp"]}}}"#,
    )
    .unwrap();

    let status = Command::new(env!("CARGO_BIN_EXE_kova"))
        .args(["mcp", "sync", "--write", config.to_str().unwrap()])
        .env("KOVA_CONFIG", dir.path().join("accounts.toml"))
        .status()
        .unwrap();
    assert!(status.success());

    let after = std::fs::read_to_string(&config).unwrap();
    assert!(
        after.contains("\"numStartups\":3") || after.contains("\"numStartups\": 3"),
        "{after}"
    );
    assert!(after.contains("tipsHistory"), "{after}");
    assert!(
        after.contains("kova"),
        "the server should now be wrapped: {after}"
    );
}

#[test]
fn check_exits_zero_when_everything_is_wrapped_and_files_nothing() {
    let dir = tempfile::tempdir().unwrap();
    let config = dir.path().join(".mcp.json");
    let wrapped = r#"{"mcpServers":{"gh":{"command":"/usr/local/bin/kova","args":["exec","--","npx","github-mcp"]}}}"#;
    std::fs::write(&config, wrapped).unwrap();

    let output = Command::new(env!("CARGO_BIN_EXE_kova"))
        .args(["mcp", "sync", "--check", config.to_str().unwrap()])
        .env("KOVA_CONFIG", dir.path().join("accounts.toml"))
        .output()
        .unwrap();

    assert_eq!(
        output.status.code(),
        Some(0),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert_eq!(std::fs::read_to_string(&config).unwrap(), wrapped);
    assert!(!dir.path().join("backups").exists());
    assert!(!dir.path().join("installed.toml").exists());
}

#[test]
fn check_and_write_together_are_refused() {
    let dir = tempfile::tempdir().unwrap();
    let config = dir.path().join(".mcp.json");
    std::fs::write(&config, NEEDS_WRAPPING).unwrap();

    let output = Command::new(env!("CARGO_BIN_EXE_kova"))
        .args([
            "mcp",
            "sync",
            "--check",
            "--write",
            config.to_str().unwrap(),
        ])
        .env("KOVA_CONFIG", dir.path().join("accounts.toml"))
        .output()
        .unwrap();

    assert_eq!(output.status.code(), Some(1));
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(stderr.contains("--check"), "{stderr}");
    assert!(stderr.contains("--write"), "{stderr}");
    assert_eq!(std::fs::read_to_string(&config).unwrap(), NEEDS_WRAPPING);
    assert!(!dir.path().join("backups").exists());
    assert!(!dir.path().join("installed.toml").exists());
}

#[test]
fn no_paths_processes_claude_json_and_project_mcp_json_that_exist() {
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path().join("home");
    let project = dir.path().join("project");
    std::fs::create_dir_all(&home).unwrap();
    std::fs::create_dir_all(&project).unwrap();
    let claude = home.join(".claude.json");
    let mcp_json = project.join(".mcp.json");
    std::fs::write(
        &claude,
        r#"{"numStartups":3,"mcpServers":{"gh":{"command":"npx","args":["github-mcp"]}}}"#,
    )
    .unwrap();
    std::fs::write(
        &mcp_json,
        r#"{"mcpServers":{"glab":{"command":"npx","args":["gitlab-mcp"]}}}"#,
    )
    .unwrap();

    let status = Command::new(env!("CARGO_BIN_EXE_kova"))
        .args(["mcp", "sync", "--write"])
        .current_dir(&project)
        .env("HOME", &home)
        .env("KOVA_CONFIG", dir.path().join("accounts.toml"))
        .status()
        .unwrap();

    assert!(status.success());
    let claude_after = std::fs::read_to_string(&claude).unwrap();
    assert!(claude_after.contains("kova"), "{claude_after}");
    assert!(claude_after.contains("numStartups"), "{claude_after}");
    let mcp_after = std::fs::read_to_string(&mcp_json).unwrap();
    assert!(mcp_after.contains("kova"), "{mcp_after}");
}

#[test]
fn no_paths_processes_only_the_default_files_that_exist() {
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path().join("home");
    let project = dir.path().join("project");
    std::fs::create_dir_all(&home).unwrap();
    std::fs::create_dir_all(&project).unwrap();
    // Only the project file exists; the missing ~/.claude.json is skipped, not
    // reported as an error.
    let mcp_json = project.join(".mcp.json");
    std::fs::write(
        &mcp_json,
        r#"{"mcpServers":{"glab":{"command":"npx","args":["gitlab-mcp"]}}}"#,
    )
    .unwrap();

    let status = Command::new(env!("CARGO_BIN_EXE_kova"))
        .args(["mcp", "sync", "--write"])
        .current_dir(&project)
        .env("HOME", &home)
        .env("KOVA_CONFIG", dir.path().join("accounts.toml"))
        .status()
        .unwrap();

    assert!(status.success());
    assert!(std::fs::read_to_string(&mcp_json).unwrap().contains("kova"));
}

#[test]
fn no_paths_without_either_file_errors_and_names_both_locations() {
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path().join("home");
    let project = dir.path().join("project");
    std::fs::create_dir_all(&home).unwrap();
    std::fs::create_dir_all(&project).unwrap();

    let output = Command::new(env!("CARGO_BIN_EXE_kova"))
        .args(["mcp", "sync"])
        .current_dir(&project)
        .env("HOME", &home)
        .env("KOVA_CONFIG", dir.path().join("accounts.toml"))
        .output()
        .unwrap();

    assert_eq!(output.status.code(), Some(1));
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(stderr.contains(".claude.json"), "{stderr}");
    assert!(stderr.contains(".mcp.json"), "{stderr}");
    assert!(
        output.stdout.is_empty(),
        "stdout must stay empty: {}",
        String::from_utf8_lossy(&output.stdout)
    );
}

#[test]
fn check_is_bilingual() {
    let dir = tempfile::tempdir().unwrap();
    let config = dir.path().join(".mcp.json");
    std::fs::write(&config, NEEDS_WRAPPING).unwrap();

    let output = Command::new(env!("CARGO_BIN_EXE_kova"))
        .args(["mcp", "sync", "--check", config.to_str().unwrap()])
        .env("KOVA_CONFIG", dir.path().join("accounts.toml"))
        .env("KOVA_LANG", "zh-CN")
        .output()
        .unwrap();

    assert_eq!(output.status.code(), Some(1));
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(stdout.contains("尚未包装"), "{stdout}");
    assert!(stdout.contains("gh"), "{stdout}");
}
