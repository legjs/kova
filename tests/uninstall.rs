//! `kova uninstall`: undo what the journal says kova wrote.
//!
//! Every test states only what it is about: one journal row, one file, and the
//! outcome that row has to reach. The `home` temp directories below are the
//! *files* under test (a `.gitconfig` is a file in a home directory); `plan` and
//! `apply` never receive a home, because the journal directory is the caller's
//! and nothing here derives a location from `HOME`.

mod common;

use kova::init::Snippet;
use kova::installed::{Entry, Journal, Kind};
use kova::uninstall::{apply, journal_note, plan, Outcome, Places};

/// One journal entry, so each test states only what it is about.
fn entry(kind: Kind, path: &std::path::Path, marker: &str, backup: Option<&str>) -> Entry {
    Entry {
        kind,
        path: path.to_path_buf(),
        marker: Some(marker.to_string()),
        at: "2026-12-25T10:00:00Z".to_string(),
        backup: backup.map(std::path::PathBuf::from),
    }
}

#[test]
fn an_uninstall_dry_run_changes_nothing() {
    let dir = tempfile::tempdir().unwrap();
    let home = tempfile::tempdir().unwrap();
    let gitconfig = home.path().join(".gitconfig");
    std::fs::write(&gitconfig, "before\n").unwrap();

    let mut journal = Journal::load(dir.path());
    journal.record(entry(
        Kind::GitconfigInclude,
        &gitconfig,
        "includes.gitconfig",
        None,
    ));

    let mut items = plan(&journal, &Places::default());
    apply(&mut items, dir.path(), false).unwrap();

    assert_eq!(std::fs::read_to_string(&gitconfig).unwrap(), "before\n");
    assert!(items.iter().all(|i| matches!(i.outcome, Outcome::Pending)));
}

#[test]
fn an_uninstall_removes_the_block_and_keeps_everything_else() {
    let dir = tempfile::tempdir().unwrap();
    let home = tempfile::tempdir().unwrap();
    let gitconfig = home.path().join(".gitconfig");
    let snippet = Snippet::gitconfig_include(
        &std::path::PathBuf::from("/home/x/.config/kova/git/includes.gitconfig"),
        std::path::Path::new("/home/x"),
    );
    std::fs::write(
        &gitconfig,
        format!("# mine\n{}[user]\n\temail = a@b\n", snippet.contents),
    )
    .unwrap();

    let mut journal = Journal::load(dir.path());
    journal.record(entry(
        Kind::GitconfigInclude,
        &gitconfig,
        &snippet.markers[0],
        None,
    ));

    let mut items = plan(&journal, &Places::default());
    apply(&mut items, dir.path(), true).unwrap();

    let after = std::fs::read_to_string(&gitconfig).unwrap();
    assert!(!after.contains("includes.gitconfig"), "{after}");
    assert!(
        after.contains("# mine") && after.contains("email = a@b"),
        "{after}"
    );
    // Byte for byte what the file held before `init` appended its block: the
    // blank line the snippet opens with is the separator that kept the append
    // from splicing, so it goes with the block.
    assert_eq!(after, "# mine\n[user]\n\temail = a@b\n");
    assert!(matches!(items[0].outcome, Outcome::Removed));
}

/// A spelling `init` never writes, but a person may: the wiring line quoted, or
/// written with `${HOME}`. The block still comes out whole -- header comments and
/// the blank line above it included -- and the rest of the file is untouched.
#[test]
fn a_hand_edited_spelling_of_the_wiring_line_still_goes_with_its_block() {
    let dir = tempfile::tempdir().unwrap();
    let home = tempfile::tempdir().unwrap();
    let gitconfig = home.path().join(".gitconfig");
    std::fs::write(
        &gitconfig,
        "# mine\n\n# Added by `kova init`. Identity and credential rules,\n\
         # generated from ~/.config/kova/accounts.toml.\n\
         [include]\n\tpath = \"~/.config/kova/git/includes.gitconfig\"\n\
         [user]\n\temail = a@b\n",
    )
    .unwrap();

    let mut journal = Journal::load(dir.path());
    // The absolute spelling, which is what a row can hold when the same block
    // was once written by hand.
    journal.record(entry(
        Kind::GitconfigInclude,
        &gitconfig,
        "/home/x/.config/kova/git/includes.gitconfig",
        None,
    ));

    let mut items = plan(&journal, &Places::default());
    apply(&mut items, dir.path(), true).unwrap();

    assert_eq!(
        std::fs::read_to_string(&gitconfig).unwrap(),
        "# mine\n[user]\n\temail = a@b\n",
        "{:?}",
        items[0].outcome
    );
}

/// The other kind of block: the `PATH` export in a shell rc file. Its wiring
/// line has a different shape (`export PATH="...:$PATH"`), so it is the case
/// that would silently do nothing if the two kinds were handled as one.
#[test]
fn a_shell_path_line_comes_out_and_the_rest_of_the_file_stays() {
    let dir = tempfile::tempdir().unwrap();
    let home = tempfile::tempdir().unwrap();
    let zshrc = home.path().join(".zshrc");
    let snippet = Snippet::path_export(
        &std::path::PathBuf::from("/home/x/.local/share/kova/shims"),
        std::path::Path::new("/home/x"),
    );
    std::fs::write(
        &zshrc,
        format!("# mine\n{}\nalias ll='ls -l'\n", snippet.contents),
    )
    .unwrap();

    let mut journal = Journal::load(dir.path());
    journal.record(entry(Kind::ShellPath, &zshrc, &snippet.markers[1], None));

    let mut items = plan(&journal, &Places::default());
    apply(&mut items, dir.path(), true).unwrap();

    assert!(
        matches!(items[0].outcome, Outcome::Removed),
        "{:?}",
        items[0].outcome
    );
    assert_eq!(
        std::fs::read_to_string(&zshrc).unwrap(),
        "# mine\n\nalias ll='ls -l'\n"
    );
}

/// The layout `init` produces (block at the end of the file), followed by the
/// edit everybody makes: the user's own include, on the very next line.
///
/// kova's `[include]` is a line kova writes, so a strip that only asks "did kova
/// write this line?" takes the user's header with its own block and leaves the
/// user's `path = ...` orphaned -- a block that stops working while the run says
/// it removed kova's (R8, Review Focus 1).
#[test]
fn the_users_own_include_that_follows_kovas_block_survives() {
    let dir = tempfile::tempdir().unwrap();
    let home = tempfile::tempdir().unwrap();
    let gitconfig = home.path().join(".gitconfig");
    let snippet = Snippet::gitconfig_include(
        &std::path::PathBuf::from("/home/x/.config/kova/git/includes.gitconfig"),
        std::path::Path::new("/home/x"),
    );
    std::fs::write(
        &gitconfig,
        format!(
            "# mine\n{}[include]\n\tpath = ~/.gitconfig-work\n",
            snippet.contents
        ),
    )
    .unwrap();

    let mut journal = Journal::load(dir.path());
    journal.record(entry(
        Kind::GitconfigInclude,
        &gitconfig,
        &snippet.markers[0],
        None,
    ));

    let mut items = plan(&journal, &Places::default());
    apply(&mut items, dir.path(), true).unwrap();

    assert_eq!(
        std::fs::read_to_string(&gitconfig).unwrap(),
        "# mine\n[include]\n\tpath = ~/.gitconfig-work\n",
        "the user's own include has to come out of this readable"
    );
    assert!(
        matches!(items[0].outcome, Outcome::Removed),
        "{:?}",
        items[0].outcome
    );
}

/// A wiring line the user wrote by hand, in a spelling `init` never writes and
/// with none of kova's header above it: the line is kova's to remove (the marker
/// found it), but the blank line above it is not, so that one stays.
#[test]
fn a_hand_written_wiring_line_keeps_the_blank_line_above_it() {
    let dir = tempfile::tempdir().unwrap();
    let home = tempfile::tempdir().unwrap();
    let gitconfig = home.path().join(".gitconfig");
    std::fs::write(
        &gitconfig,
        "[user]\n\temail = a@b\n\n[include]\n\tpath = \"~/.config/kova/git/includes.gitconfig\"\n",
    )
    .unwrap();

    let mut journal = Journal::load(dir.path());
    journal.record(entry(
        Kind::GitconfigInclude,
        &gitconfig,
        "/home/x/.config/kova/git/includes.gitconfig",
        None,
    ));

    let mut items = plan(&journal, &Places::default());
    apply(&mut items, dir.path(), true).unwrap();

    assert_eq!(
        std::fs::read_to_string(&gitconfig).unwrap(),
        "[user]\n\temail = a@b\n\n",
        "a line kova never wrote must not go: {:?}",
        items[0].outcome
    );
}

#[test]
fn a_block_that_appears_twice_is_removed_twice() {
    // Review Focus 1: a hand-edited duplicate must not leave one behind.
    let dir = tempfile::tempdir().unwrap();
    let home = tempfile::tempdir().unwrap();
    let gitconfig = home.path().join(".gitconfig");
    let snippet = Snippet::gitconfig_include(
        &std::path::PathBuf::from("/home/x/.config/kova/git/includes.gitconfig"),
        std::path::Path::new("/home/x"),
    );
    std::fs::write(
        &gitconfig,
        format!("{}{}", snippet.contents, snippet.contents),
    )
    .unwrap();

    let mut journal = Journal::load(dir.path());
    journal.record(entry(
        Kind::GitconfigInclude,
        &gitconfig,
        &snippet.markers[0],
        None,
    ));

    let mut items = plan(&journal, &Places::default());
    apply(&mut items, dir.path(), true).unwrap();

    let after = std::fs::read_to_string(&gitconfig).unwrap();
    assert!(
        !after.contains("includes.gitconfig"),
        "both copies should go: {after}"
    );
    assert!(
        !after.contains("[include]"),
        "both copies should go: {after}"
    );
}

#[test]
fn an_entry_whose_file_is_gone_is_already_gone() {
    let dir = tempfile::tempdir().unwrap();
    let home = tempfile::tempdir().unwrap();
    let zshrc = home.path().join(".zshrc");

    let mut journal = Journal::load(dir.path());
    journal.record(entry(Kind::ShellPath, &zshrc, "kova/shims", None));

    let mut items = plan(&journal, &Places::default());
    apply(&mut items, dir.path(), true).unwrap();

    assert!(matches!(items[0].outcome, Outcome::AlreadyGone));
}

/// The spec is explicit: undo is "remove the block", never "restore the
/// backup". So a rewrapped server is un-wrapped -- its original command and
/// arguments read back out of the file -- and everything the user added after
/// `mcp sync --write` stays exactly where it is.
#[test]
fn a_mcp_rewrite_is_undone_by_unwrapping_the_server_and_nothing_else_moves() {
    let dir = tempfile::tempdir().unwrap();
    let home = tempfile::tempdir().unwrap();
    let config = home.path().join(".mcp.json");
    std::fs::write(
        &config,
        r#"{"mcpServers":{"gh":{"command":"/usr/local/bin/kova","args":["exec","--","npx","github-mcp"],"env":{"TOKEN_HINT":"x"}},"mine":{"command":"my-own-server","args":["--serve"]}}}"#,
    )
    .unwrap();

    let mut journal = Journal::load(dir.path());
    journal.record(entry(
        Kind::McpRewrite,
        &config,
        "/usr/local/bin/kova",
        None,
    ));

    let mut items = plan(&journal, &Places::default());
    apply(&mut items, dir.path(), true).unwrap();

    assert!(
        matches!(items[0].outcome, Outcome::Removed),
        "{:?}",
        items[0].outcome
    );
    let after: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(&config).unwrap()).unwrap();
    assert_eq!(after["mcpServers"]["gh"]["command"], "npx");
    assert_eq!(
        after["mcpServers"]["gh"]["args"],
        serde_json::json!(["github-mcp"])
    );
    assert_eq!(
        after["mcpServers"]["gh"]["env"]["TOKEN_HINT"], "x",
        "the env block is the user's, and survives"
    );
    assert_eq!(
        after["mcpServers"]["mine"]["command"], "my-own-server",
        "a server added after the rewrite is not kova's to touch"
    );
}

/// A row with no copy filed is still undoable: what kova substituted is in the
/// file, so the un-wrap does not need the copy at all. A copy of nothing is not
/// the reason to leave a wrapper in place.
#[test]
fn a_mcp_rewrite_with_no_backup_is_still_undone() {
    let dir = tempfile::tempdir().unwrap();
    let home = tempfile::tempdir().unwrap();
    let config = home.path().join(".mcp.json");
    std::fs::write(
        &config,
        r#"{"mcpServers":{"gh":{"command":"/usr/local/bin/kova","args":["exec","--","npx","github-mcp"]}}}"#,
    )
    .unwrap();

    let mut journal = Journal::load(dir.path());
    journal.record(entry(
        Kind::McpRewrite,
        &config,
        "/usr/local/bin/kova",
        None,
    ));

    let mut items = plan(&journal, &Places::default());
    apply(&mut items, dir.path(), true).unwrap();

    assert!(
        matches!(items[0].outcome, Outcome::Removed),
        "{:?}",
        items[0].outcome
    );
    let after: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(&config).unwrap()).unwrap();
    assert_eq!(after["mcpServers"]["gh"]["command"], "npx");
}

/// Review Focus 5, the half that has nothing to do: the user has already put the
/// original command back. There is no wrapper of kova's left to take out, so the
/// file is left alone, the row is reported, and the copy filed before the write
/// is named for a person to compare against.
#[test]
fn a_mcp_config_already_put_back_by_hand_is_not_overwritten() {
    let dir = tempfile::tempdir().unwrap();
    let home = tempfile::tempdir().unwrap();
    let config = home.path().join(".mcp.json");
    let reverted = r#"{"mcpServers":{"gh":{"command":"npx","args":["github-mcp"]}}}"#;
    std::fs::create_dir_all(dir.path().join("backups/2026-12-25T10-00-00Z")).unwrap();
    std::fs::write(
        dir.path().join("backups/2026-12-25T10-00-00Z/.mcp.json"),
        r#"{"mcpServers":{"gh":{"command":"npx"}}}"#,
    )
    .unwrap();
    std::fs::write(&config, reverted).unwrap();

    let mut journal = Journal::load(dir.path());
    journal.record(entry(
        Kind::McpRewrite,
        &config,
        "/usr/local/bin/kova",
        Some("backups/2026-12-25T10-00-00Z/.mcp.json"),
    ));

    let mut items = plan(&journal, &Places::default());
    apply(&mut items, dir.path(), true).unwrap();

    match &items[0].outcome {
        Outcome::NeedsManual(said) => assert!(
            said.contains("2026-12-25T10-00-00Z/.mcp.json"),
            "the copy is named for a person to look at: {said}"
        ),
        other => panic!("expected a manual step, got {other:?}"),
    }
    assert_eq!(std::fs::read_to_string(&config).unwrap(), reverted);
}

/// A row is a file on disk like any other, and a hand-edited `backup` must not
/// be able to make kova point at a file outside its own directory -- even in a
/// message, which is the one thing the copy is still used for.
#[test]
fn a_copy_that_climbs_out_of_kovas_directory_is_not_named() {
    let root = tempfile::tempdir().unwrap();
    let dir = root.path().join("store");
    std::fs::create_dir_all(&dir).unwrap();
    let home = tempfile::tempdir().unwrap();
    let config = home.path().join(".mcp.json");
    let reverted = r#"{"mcpServers":{"gh":{"command":"npx"}}}"#;
    std::fs::write(&config, reverted).unwrap();
    // It exists, one level up, so nothing but the containment check stops it.
    std::fs::write(root.path().join("outside.json"), "{}\n").unwrap();

    let mut journal = Journal::load(&dir);
    journal.record(entry(
        Kind::McpRewrite,
        &config,
        "/usr/local/bin/kova",
        Some("../outside.json"),
    ));

    let mut items = plan(&journal, &Places::default());
    apply(&mut items, &dir, true).unwrap();

    match &items[0].outcome {
        Outcome::NeedsManual(said) => {
            assert!(said.contains("outside kova's own directory"), "{said}");
            assert!(!said.contains("outside.json"), "{said}");
        }
        other => panic!("expected a manual step, got {other:?}"),
    }
    assert_eq!(std::fs::read_to_string(&config).unwrap(), reverted);
}

#[test]
fn a_non_utf8_file_is_reported_and_not_touched() {
    // Review Focus 4: a file kova cannot read is one it must not write.
    let dir = tempfile::tempdir().unwrap();
    let home = tempfile::tempdir().unwrap();
    let gitconfig = home.path().join(".gitconfig");
    let bytes = b"\xff\xfe[include]\n\tpath = /x/includes.gitconfig\n";
    std::fs::write(&gitconfig, bytes).unwrap();

    let mut journal = Journal::load(dir.path());
    journal.record(entry(
        Kind::GitconfigInclude,
        &gitconfig,
        "includes.gitconfig",
        None,
    ));

    let mut items = plan(&journal, &Places::default());
    apply(&mut items, dir.path(), true).unwrap();

    assert!(
        matches!(items[0].outcome, Outcome::NeedsManual(_)),
        "{:?}",
        items[0].outcome
    );
    assert_eq!(std::fs::read(&gitconfig).unwrap(), bytes);
}

#[test]
fn a_hook_left_behind_by_guard_is_named_rather_than_guessed() {
    // Kind::Hook is owned by `kova guard remove`; uninstall points at it
    // rather than deleting a repository's hook behind its back.
    let dir = tempfile::tempdir().unwrap();
    let home = tempfile::tempdir().unwrap();
    let hook = home.path().join("repo/.git/hooks/pre-commit");
    std::fs::create_dir_all(hook.parent().unwrap()).unwrap();
    std::fs::write(
        &hook,
        kova::guard::script("/usr/local/bin/kova", "pre-commit"),
    )
    .unwrap();

    let mut journal = Journal::load(dir.path());
    journal.record(entry(Kind::Hook, &hook, "# kova guard", None));

    let mut items = plan(&journal, &Places::default());
    apply(&mut items, dir.path(), true).unwrap();

    match &items[0].outcome {
        Outcome::NeedsManual(said) => assert!(said.contains("kova guard remove"), "{said}"),
        other => panic!("expected a pointer to guard remove, got {other:?}"),
    }
}

#[test]
fn an_undone_row_is_forgotten_and_the_rest_are_kept() {
    let dir = tempfile::tempdir().unwrap();
    let home = tempfile::tempdir().unwrap();
    let gitconfig = home.path().join(".gitconfig");
    let shim = home.path().join("shims/gh");
    let snippet = Snippet::gitconfig_include(
        &std::path::PathBuf::from("/home/x/.config/kova/git/includes.gitconfig"),
        std::path::Path::new("/home/x"),
    );
    std::fs::write(&gitconfig, format!("{}[user]\n", snippet.contents)).unwrap();
    std::fs::create_dir_all(home.path().join("shims")).unwrap();
    std::fs::write(&shim, "#!/bin/sh\n").unwrap();

    let mut journal = Journal::load(dir.path());
    journal.record(entry(
        Kind::GitconfigInclude,
        &gitconfig,
        &snippet.markers[1],
        None,
    ));
    journal.record(entry(Kind::Shim, &shim, "", None));
    journal.save(dir.path()).unwrap();

    let mut items = plan(&Journal::load(dir.path()), &Places::default());
    apply(&mut items, dir.path(), true).unwrap();

    assert!(!shim.exists(), "the shim is kova's own file");
    assert_eq!(
        std::fs::read_to_string(&gitconfig).unwrap(),
        "[user]\n",
        "the block went and the rest stayed"
    );
    assert!(
        Journal::load(dir.path()).entries().is_empty(),
        "both rows were undone, so both are forgotten: {:?}",
        Journal::load(dir.path()).entries()
    );
}

/// A journal that cannot be read is a fact, not an error: the command carries
/// on, says what it cannot know, and never writes over the broken file -- the
/// rows in it are the only record of writes that are still on the machine.
#[test]
fn a_damaged_journal_is_reported_and_not_written_over() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("installed.toml"), "not toml at all\n").unwrap();

    let journal = Journal::load(dir.path());
    assert!(journal.damaged(), "the fixture is not a journal");

    let mut items = plan(&journal, &Places::default());
    let note = journal_note(dir.path(), &journal, &items).expect("a damaged journal is reported");
    assert!(note.contains("installed.toml"), "{note}");
    assert!(items.is_empty());
    apply(&mut items, dir.path(), true).unwrap();

    assert_eq!(
        std::fs::read_to_string(dir.path().join("installed.toml")).unwrap(),
        "not toml at all\n",
        "an unreadable journal must not be replaced by an empty one"
    );
}

#[test]
fn no_home_is_an_error_and_not_a_relative_path() {
    // Review Focus 6: the paths module already refuses to guess; the command
    // must surface that instead of writing beside the working tree.
    let dir = tempfile::tempdir().unwrap();
    let output = std::process::Command::new(env!("CARGO_BIN_EXE_kova"))
        .arg("uninstall")
        .current_dir(dir.path())
        .env_remove("HOME")
        .env_remove("USERPROFILE")
        .env_remove("KOVA_CONFIG")
        .env_remove("XDG_CONFIG_HOME")
        .output()
        .unwrap();

    assert_eq!(output.status.code(), Some(1));
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(stderr.contains("no home directory"), "{stderr}");
    assert!(
        std::fs::read_dir(dir.path()).unwrap().next().is_none(),
        "nothing should be created"
    );
}

/// The whole command, on a machine that looks set up: the dry run lists what
/// would go and writes nothing, and `--write` takes the block out and says so.
#[test]
fn the_command_lists_first_and_writes_only_with_write() {
    let home = tempfile::tempdir().unwrap();
    let store = tempfile::tempdir().unwrap();
    let config = store.path().join("accounts.toml");
    let gitconfig = home.path().join(".gitconfig");
    let snippet = Snippet::gitconfig_include(
        &std::path::PathBuf::from("/home/x/.config/kova/git/includes.gitconfig"),
        std::path::Path::new("/home/x"),
    );
    std::fs::write(
        &gitconfig,
        format!("# mine\n{}[user]\n\temail = a@b\n", snippet.contents),
    )
    .unwrap();
    let mut journal = Journal::load(store.path());
    journal.record(entry(
        Kind::GitconfigInclude,
        &gitconfig,
        &snippet.markers[1],
        None,
    ));
    journal.save(store.path()).unwrap();

    let dry = kova(&home, &config, &["uninstall"]);
    let text = stdout(&dry);
    assert!(dry.status.success(), "{text}");
    assert!(text.contains("would remove"), "{text}");
    assert!(text.contains("nothing was written"), "{text}");
    assert!(
        std::fs::read_to_string(&gitconfig)
            .unwrap()
            .contains("includes.gitconfig"),
        "a dry run must not touch the file: {text}"
    );

    let out = kova(&home, &config, &["uninstall", "--write"]);
    let text = stdout(&out);
    assert!(out.status.success(), "{text}");
    assert!(text.contains("removed"), "{text}");
    assert_eq!(
        std::fs::read_to_string(&gitconfig).unwrap(),
        "# mine\n[user]\n\temail = a@b\n"
    );
    assert!(
        Journal::load(store.path()).entries().is_empty(),
        "an undone row is forgotten: {text}"
    );
}

use std::path::Path;
use std::process::{Command, Stdio};

fn kova(home: &tempfile::TempDir, config: &Path, args: &[&str]) -> std::process::Output {
    kova_answering(home, config, args, None)
}

/// [`kova`] with something typed at it, for the one question this command asks.
fn kova_answering(
    home: &tempfile::TempDir,
    config: &Path,
    args: &[&str],
    answer: Option<&str>,
) -> std::process::Output {
    let mut command = Command::new(env!("CARGO_BIN_EXE_kova"));
    command
        // `spawn` inherits by default where `output` pipes; without this the
        // captured output would be empty and every assertion here vacuous.
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .args(args)
        .env("HOME", home.path())
        .env("SHELL", "/bin/zsh")
        .env("KOVA_CONFIG", config)
        .env_remove("KOVA_GIT_DIR")
        .env_remove("XDG_CONFIG_HOME");
    if answer.is_some() {
        command.stdin(Stdio::piped());
    } else {
        command.stdin(Stdio::null());
    }
    let mut child = command.spawn().unwrap();
    if let Some(answer) = answer {
        use std::io::Write;
        child
            .stdin
            .take()
            .unwrap()
            .write_all(answer.as_bytes())
            .unwrap();
    }
    child.wait_with_output().unwrap()
}

/// `--purge` is the only thing here that deletes kova's own directory, so it is
/// opt-in twice over: `--write` has to be given, and the answer has to be yes.
#[test]
fn purge_needs_write_and_asks_before_deleting_anything() {
    let home = tempfile::tempdir().unwrap();
    let store = tempfile::tempdir().unwrap();
    let config = store.path().join("accounts.toml");
    std::fs::write(&config, "x = 1\n").unwrap();

    let dry = kova(&home, &config, &["uninstall", "--purge"]);
    assert_eq!(dry.status.code(), Some(1), "{}", stdout(&dry));
    assert!(store.path().exists(), "a dry run deletes nothing");

    let no = kova_answering(
        &home,
        &config,
        &["uninstall", "--write", "--purge"],
        Some("n\n"),
    );
    assert!(no.status.success(), "{}", stdout(&no));
    assert!(
        store.path().exists(),
        "an answer that is not yes keeps the directory"
    );

    let yes = kova_answering(
        &home,
        &config,
        &["uninstall", "--write", "--purge"],
        Some("y\n"),
    );
    assert!(yes.status.success(), "{}", stdout(&yes));
    assert!(!store.path().exists(), "a yes deletes it");
}
fn stdout(out: &std::process::Output) -> String {
    String::from_utf8_lossy(&out.stdout).into_owned()
}

/// A marker in the bytes and not in a shape kova can parse: `include.path = ...`
/// is valid git, a trailing comment on the `export` line is valid shell, and
/// both are plausible hand-edits. The block is still wired, so calling it
/// "already gone" would forget the row while leaving it in the file (R8).
#[test]
fn a_marker_in_a_shape_kova_cannot_parse_is_reported_and_the_row_kept() {
    let dir = tempfile::tempdir().unwrap();
    let home = tempfile::tempdir().unwrap();
    let gitconfig = home.path().join(".gitconfig");
    let zshrc = home.path().join(".zshrc");
    let gitconfig_text =
        "[user]\n\temail = a@b\ninclude.path = ~/.config/kova/git/includes.gitconfig\n";
    let zshrc_text = "export PATH=\"$HOME/.local/share/kova/shims:$PATH\" # kova\n";
    std::fs::write(&gitconfig, gitconfig_text).unwrap();
    std::fs::write(&zshrc, zshrc_text).unwrap();

    let mut journal = Journal::load(dir.path());
    journal.record(entry(
        Kind::GitconfigInclude,
        &gitconfig,
        "includes.gitconfig",
        None,
    ));
    journal.record(entry(Kind::ShellPath, &zshrc, "kova/shims", None));
    journal.save(dir.path()).unwrap();

    let mut items = plan(&Journal::load(dir.path()), &Places::default());
    apply(&mut items, dir.path(), true).unwrap();

    for item in &items {
        match &item.outcome {
            Outcome::NeedsManual(said) => assert!(said.contains("cannot parse"), "{said}"),
            other => panic!("{}: expected a manual step, got {other:?}", item.what),
        }
    }
    assert_eq!(std::fs::read_to_string(&gitconfig).unwrap(), gitconfig_text);
    assert_eq!(std::fs::read_to_string(&zshrc).unwrap(), zshrc_text);
    assert_eq!(
        Journal::load(dir.path()).entries().len(),
        2,
        "a row whose block is still in the file is not forgotten"
    );
}

/// Review Focus 3, and the case every install made before the journal is in: no
/// ledger at all. The blocks kova wrote are found in the files themselves, and
/// the output says that is where the list came from.
#[test]
fn with_no_journal_the_blocks_are_found_in_the_files_themselves() {
    let dir = tempfile::tempdir().unwrap();
    let home = tempfile::tempdir().unwrap();
    let gitconfig = home.path().join(".gitconfig");
    let zshrc = home.path().join(".zshrc");
    let include = Snippet::gitconfig_include(
        &home.path().join(".config/kova/git/includes.gitconfig"),
        home.path(),
    );
    let path_line = Snippet::path_export(&home.path().join(".local/share/kova/shims"), home.path());
    std::fs::write(&gitconfig, format!("# mine\n{}", include.contents)).unwrap();
    std::fs::write(
        &zshrc,
        format!("# mine\n{}\nalias ll='ls -l'\n", path_line.contents),
    )
    .unwrap();

    let places = Places {
        home: Some(home.path().to_path_buf()),
        xdg_git_config: None,
    };
    let journal = Journal::load(dir.path());
    assert!(journal.entries().is_empty(), "the fixture has no journal");

    let mut items = plan(&journal, &places);
    assert_eq!(
        items.len(),
        2,
        "both blocks are found: {:?}",
        items.iter().map(|item| &item.what).collect::<Vec<_>>()
    );
    let note = journal_note(dir.path(), &journal, &items).expect("a missing journal is a note");
    assert!(
        note.contains("judged from the files themselves"),
        "the note must not claim the machine is untouched: {note}"
    );

    apply(&mut items, dir.path(), true).unwrap();

    assert_eq!(std::fs::read_to_string(&gitconfig).unwrap(), "# mine\n");
    assert_eq!(
        std::fs::read_to_string(&zshrc).unwrap(),
        "# mine\n\nalias ll='ls -l'\n"
    );
    assert!(
        !dir.path().join("installed.toml").exists(),
        "nothing was recorded, so no journal is created on the way out"
    );
}

/// The same scan, on a machine that has nothing of kova's: the note says so in
/// its own words, and points at the files rather than claiming there is nothing
/// to check.
#[test]
fn with_no_journal_and_nothing_found_the_note_points_at_the_files() {
    let dir = tempfile::tempdir().unwrap();
    let home = tempfile::tempdir().unwrap();

    let places = Places {
        home: Some(home.path().to_path_buf()),
        xdg_git_config: None,
    };
    let journal = Journal::load(dir.path());
    let mut items = plan(&journal, &places);

    assert!(items.is_empty());
    let note = journal_note(dir.path(), &journal, &items).expect("a missing journal is a note");
    assert!(note.contains("check those files yourself"), "{note}");

    apply(&mut items, dir.path(), true).unwrap();
    assert!(!dir.path().join("installed.toml").exists());
}

/// `gitconfig_path` writes to `~/.config/git/config` whenever that file exists,
/// and `XDG_CONFIG_HOME` unset is the common macOS layout: the block kova wrote
/// is *there*, not in `~/.gitconfig`, so a scan that read only `.gitconfig`
/// would report nothing to undo over a machine that is still wired.
#[test]
fn the_git_config_under_dot_config_is_scanned_as_well() {
    let dir = tempfile::tempdir().unwrap();
    let home = tempfile::tempdir().unwrap();
    let gitconfig = home.path().join(".config/git/config");
    std::fs::create_dir_all(gitconfig.parent().unwrap()).unwrap();
    let include = Snippet::gitconfig_include(
        &home.path().join(".config/kova/git/includes.gitconfig"),
        home.path(),
    );
    std::fs::write(
        &gitconfig,
        format!("[user]\n\tname = Someone\n{}", include.contents),
    )
    .unwrap();

    let places = Places {
        home: Some(home.path().to_path_buf()),
        xdg_git_config: None,
    };
    let journal = Journal::load(dir.path());
    let mut items = plan(&journal, &places);
    assert_eq!(
        items.len(),
        1,
        "the block in ~/.config/git/config is found: {:?}",
        items.iter().map(|item| &item.what).collect::<Vec<_>>()
    );
    let note = journal_note(dir.path(), &journal, &items).expect("a missing journal is a note");
    assert!(note.contains("judged from the files themselves"), "{note}");

    apply(&mut items, dir.path(), true).unwrap();
    assert_eq!(
        std::fs::read_to_string(&gitconfig).unwrap(),
        "[user]\n\tname = Someone\n"
    );
    assert!(
        !dir.path().join("installed.toml").exists(),
        "nothing was recorded, so no journal is created on the way out"
    );
}

/// A journal older than the block rows -- a machine that ran `mcp sync --write`
/// before this ledger existed -- holds a row for something else and no row for
/// the gitconfig. The gate is per kind, so the block is still found, and the
/// note says that part of the list came from the files rather than a ledger.
#[test]
fn a_row_for_another_kind_does_not_hide_the_gitconfig_block() {
    let dir = tempfile::tempdir().unwrap();
    let home = tempfile::tempdir().unwrap();
    let gitconfig = home.path().join(".gitconfig");
    let mcp = home.path().join(".mcp.json");
    let include = Snippet::gitconfig_include(
        &home.path().join(".config/kova/git/includes.gitconfig"),
        home.path(),
    );
    std::fs::write(&gitconfig, format!("# mine\n{}", include.contents)).unwrap();
    std::fs::write(
        &mcp,
        r#"{"mcpServers":{"gh":{"command":"/usr/local/bin/kova","args":["exec","--","npx","github-mcp"]}}}"#,
    )
    .unwrap();

    let mut journal = Journal::load(dir.path());
    journal.record(entry(Kind::McpRewrite, &mcp, "/usr/local/bin/kova", None));
    journal.save(dir.path()).unwrap();

    let places = Places {
        home: Some(home.path().to_path_buf()),
        xdg_git_config: None,
    };
    let journal = Journal::load(dir.path());
    let mut items = plan(&journal, &places);
    assert_eq!(
        items.len(),
        2,
        "the row and the block, not the row alone: {:?}",
        items.iter().map(|item| &item.what).collect::<Vec<_>>()
    );
    let note = journal_note(dir.path(), &journal, &items)
        .expect("part of the list has no row behind it, and the note has to say so");
    assert!(note.contains("judged from the files themselves"), "{note}");

    apply(&mut items, dir.path(), true).unwrap();
    assert_eq!(std::fs::read_to_string(&gitconfig).unwrap(), "# mine\n");
    assert!(
        Journal::load(dir.path()).entries().is_empty(),
        "both the row and the block are gone"
    );
}

/// The scan looks for *kova's* wiring, not for any include at all: a line
/// pointing at some other file is the user's own, and taking it out would be a
/// global command deleting wiring it never wrote.
#[test]
fn with_no_journal_a_users_own_include_is_not_kovas_to_remove() {
    let dir = tempfile::tempdir().unwrap();
    let home = tempfile::tempdir().unwrap();
    std::fs::write(
        home.path().join(".gitconfig"),
        "[include]\n\tpath = ~/.gitconfig-work\n",
    )
    .unwrap();
    std::fs::write(
        home.path().join(".zshrc"),
        "export PATH=\"$HOME/bin:$PATH\"\n",
    )
    .unwrap();

    let places = Places {
        home: Some(home.path().to_path_buf()),
        xdg_git_config: None,
    };
    assert!(plan(&Journal::load(dir.path()), &places).is_empty());
}

/// A hook row whose repository is gone points at a command that cannot be run
/// anywhere: `kova guard remove` needs the repository. The row is stale rather
/// than a manual step, and it is forgotten (Review recommendation 4).
#[test]
fn a_hook_row_for_a_repository_that_is_gone_is_already_gone() {
    let dir = tempfile::tempdir().unwrap();
    let home = tempfile::tempdir().unwrap();
    let hook = home.path().join("deleted-repo/.git/hooks/pre-commit");

    let mut journal = Journal::load(dir.path());
    journal.record(entry(Kind::Hook, &hook, "# kova guard", None));
    journal.save(dir.path()).unwrap();

    let mut items = plan(&Journal::load(dir.path()), &Places::default());
    assert!(
        matches!(items[0].outcome, Outcome::AlreadyGone),
        "{:?}",
        items[0].outcome
    );

    apply(&mut items, dir.path(), true).unwrap();
    assert!(Journal::load(dir.path()).entries().is_empty());
}

/// The shim directory kova writes into, as `init` and `shim install` both find
/// it.
fn shim_dir(home: &tempfile::TempDir) -> std::path::PathBuf {
    home.path().join(".local/share/kova/shims")
}

/// `kova shim install --dir <dir> gh`, with a stand-in `gh` on `PATH`: the shim
/// is only written for a CLI that exists.
fn shim_install(
    home: &tempfile::TempDir,
    config: &Path,
    fakes: &common::FakeTools,
) -> std::process::Output {
    Command::new(env!("CARGO_BIN_EXE_kova"))
        .args(["shim", "install", "--dir"])
        .arg(shim_dir(home))
        .arg("gh")
        .env("HOME", home.path())
        .env("PATH", fakes.path())
        .env("KOVA_CONFIG", config)
        .env_remove("KOVA_GIT_DIR")
        .env_remove("XDG_CONFIG_HOME")
        .output()
        .unwrap()
}

/// `Kind::Shim` used to be a kind nothing ever recorded, so the shim half of
/// uninstall was unreachable and `~/.local/share/kova/shims/*` survived every
/// uninstall. Now the write is recorded and the undo is the row.
#[test]
fn a_shim_is_recorded_when_it_is_installed_and_deleted_when_uninstalled() {
    let home = tempfile::tempdir().unwrap();
    let store = tempfile::tempdir().unwrap();
    let config = store.path().join("accounts.toml");
    std::fs::write(&config, "x = 1\n").unwrap();
    let fakes = common::FakeTools::new();

    let installed = shim_install(&home, &config, &fakes);
    assert!(installed.status.success(), "{}", stdout(&installed));
    let shim = shim_dir(&home).join("gh");
    assert!(shim.exists(), "the shim was written");

    let journal = Journal::load(store.path());
    assert_eq!(journal.entries().len(), 1, "{:?}", journal.entries());
    assert_eq!(journal.entries()[0].kind, Kind::Shim);
    assert_eq!(journal.entries()[0].path, shim);
    assert!(
        journal.entries()[0]
            .marker
            .as_deref()
            .is_some_and(|marker| marker.contains("Generated by kova")),
        "the row carries the shim's own header line: {:?}",
        journal.entries()[0]
    );

    let out = kova(&home, &config, &["uninstall", "--write"]);
    let text = stdout(&out);
    assert!(out.status.success(), "{text}");
    assert!(!shim.exists(), "the shim is kova's own file: {text}");
    assert!(
        shim_dir(&home).is_dir(),
        "the directory is not deleted without --purge"
    );
    assert!(
        text.contains("shim directory") && text.contains("empty now"),
        "the directory left behind is named: {text}"
    );
    assert!(
        Journal::load(store.path()).entries().is_empty(),
        "the row was undone, so it is forgotten: {text}"
    );

    // `--purge` is usually a second run, and the promise the line above makes
    // has to still hold then: the rows are gone, so the default directory is
    // the one that is removed.
    let purged = kova_answering(
        &home,
        &config,
        &["uninstall", "--write", "--purge"],
        Some("y\n"),
    );
    let text = stdout(&purged);
    assert!(purged.status.success(), "{text}");
    assert!(!shim_dir(&home).exists(), "{text}");
    assert!(text.contains("deleted the shim directory"), "{text}");
}

/// `--purge` is the flag that removes what kova created, and the shim directory
/// is part of that -- once the files kova wrote are gone.
#[test]
fn purge_removes_the_shim_directory_it_emptied() {
    let home = tempfile::tempdir().unwrap();
    let store = tempfile::tempdir().unwrap();
    let config = store.path().join("accounts.toml");
    std::fs::write(&config, "x = 1\n").unwrap();
    let fakes = common::FakeTools::new();

    assert!(shim_install(&home, &config, &fakes).status.success());

    let out = kova_answering(
        &home,
        &config,
        &["uninstall", "--write", "--purge"],
        Some("y\n"),
    );
    let text = stdout(&out);
    assert!(out.status.success(), "{text}");
    assert!(!shim_dir(&home).exists(), "{text}");
    assert!(text.contains("deleted the shim directory"), "{text}");
}

/// A directory holding something kova did not write is left alone even by
/// `--purge`: it is kova's directory only as far as kova's files go.
#[test]
fn purge_leaves_a_shim_directory_holding_something_kova_did_not_write() {
    let home = tempfile::tempdir().unwrap();
    let store = tempfile::tempdir().unwrap();
    let config = store.path().join("accounts.toml");
    std::fs::write(&config, "x = 1\n").unwrap();
    let fakes = common::FakeTools::new();

    assert!(shim_install(&home, &config, &fakes).status.success());
    let foreign = shim_dir(&home).join("tea");
    std::fs::write(&foreign, "#!/bin/sh\n").unwrap();

    let out = kova_answering(
        &home,
        &config,
        &["uninstall", "--write", "--purge"],
        Some("y\n"),
    );
    let text = stdout(&out);
    assert!(out.status.success(), "{text}");
    assert!(!shim_dir(&home).join("gh").exists(), "{text}");
    assert!(foreign.exists(), "a file kova did not write stays: {text}");
    assert!(
        text.contains("files kova did not write"),
        "the directory that is left is named, with why: {text}"
    );
}
