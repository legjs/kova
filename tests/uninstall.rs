//! `kova uninstall`: undo what the journal says kova wrote.
//!
//! Every test states only what it is about: one journal row, one file, and the
//! outcome that row has to reach. The `home` temp directories below are the
//! *files* under test (a `.gitconfig` is a file in a home directory); `plan` and
//! `apply` never receive a home, because the journal directory is the caller's
//! and nothing here derives a location from `HOME`.

use kova::init::Snippet;
use kova::installed::{Entry, Journal, Kind};
use kova::uninstall::{apply, journal_note, plan, Outcome};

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

    let mut items = plan(dir.path(), &journal);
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

    let mut items = plan(dir.path(), &journal);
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

    let mut items = plan(dir.path(), &journal);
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

    let mut items = plan(dir.path(), &journal);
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

    let mut items = plan(dir.path(), &journal);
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

    let mut items = plan(dir.path(), &journal);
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

    let mut items = plan(dir.path(), &journal);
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

    let mut items = plan(dir.path(), &journal);
    apply(&mut items, dir.path(), true).unwrap();

    assert!(matches!(items[0].outcome, Outcome::AlreadyGone));
}

#[test]
fn a_mcp_rewrite_is_restored_from_its_backup() {
    let dir = tempfile::tempdir().unwrap();
    let home = tempfile::tempdir().unwrap();
    let config = home.path().join(".mcp.json");
    let original = r#"{"mcpServers":{"gh":{"command":"npx","args":["github-mcp"]}}}"#;
    std::fs::create_dir_all(dir.path().join("backups/2026-12-25T10-00-00Z")).unwrap();
    std::fs::write(
        dir.path().join("backups/2026-12-25T10-00-00Z/.mcp.json"),
        original,
    )
    .unwrap();
    std::fs::write(
        &config,
        r#"{"mcpServers":{"gh":{"command":"/usr/local/bin/kova"}}}"#,
    )
    .unwrap();

    let mut journal = Journal::load(dir.path());
    journal.record(entry(
        Kind::McpRewrite,
        &config,
        "/usr/local/bin/kova",
        Some("backups/2026-12-25T10-00-00Z/.mcp.json"),
    ));

    let mut items = plan(dir.path(), &journal);
    apply(&mut items, dir.path(), true).unwrap();

    assert_eq!(std::fs::read_to_string(&config).unwrap(), original);
    assert!(matches!(items[0].outcome, Outcome::Removed));
}

#[test]
fn a_mcp_rewrite_with_no_backup_says_so_and_leaves_the_file_alone() {
    // Review Focus 5.
    let dir = tempfile::tempdir().unwrap();
    let home = tempfile::tempdir().unwrap();
    let config = home.path().join(".mcp.json");
    let wrapped = r#"{"mcpServers":{"gh":{"command":"/usr/local/bin/kova"}}}"#;
    std::fs::write(&config, wrapped).unwrap();

    let mut journal = Journal::load(dir.path());
    journal.record(entry(
        Kind::McpRewrite,
        &config,
        "/usr/local/bin/kova",
        None,
    ));

    let mut items = plan(dir.path(), &journal);
    apply(&mut items, dir.path(), true).unwrap();

    assert!(
        matches!(items[0].outcome, Outcome::NeedsManual(_)),
        "{:?}",
        items[0].outcome
    );
    assert_eq!(std::fs::read_to_string(&config).unwrap(), wrapped);
}

/// A row whose copy has already been deleted from `backups/` is the same case
/// as a row that never had one: there is nothing to put back.
#[test]
fn a_backup_copy_that_is_gone_is_reported_before_anything_is_read() {
    let dir = tempfile::tempdir().unwrap();
    let home = tempfile::tempdir().unwrap();
    let config = home.path().join(".mcp.json");
    let wrapped = r#"{"mcpServers":{"gh":{"command":"/usr/local/bin/kova"}}}"#;
    std::fs::write(&config, wrapped).unwrap();

    let mut journal = Journal::load(dir.path());
    journal.record(entry(
        Kind::McpRewrite,
        &config,
        "/usr/local/bin/kova",
        Some("backups/2026-12-25T10-00-00Z/.mcp.json"),
    ));

    let mut items = plan(dir.path(), &journal);
    apply(&mut items, dir.path(), true).unwrap();

    assert!(
        matches!(items[0].outcome, Outcome::NeedsManual(_)),
        "{:?}",
        items[0].outcome
    );
    assert_eq!(std::fs::read_to_string(&config).unwrap(), wrapped);
}

/// The other half of Review Focus 5: the user has already put the original
/// command back. Restoring an older copy over that would undo their edit, so
/// the file is left alone and the row is reported instead.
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

    let mut items = plan(dir.path(), &journal);
    apply(&mut items, dir.path(), true).unwrap();

    assert!(
        matches!(items[0].outcome, Outcome::NeedsManual(_)),
        "{:?}",
        items[0].outcome
    );
    assert_eq!(std::fs::read_to_string(&config).unwrap(), reverted);
}

/// A row is a file on disk like any other, and a hand-edited `backup` must not be
/// able to climb out of kova's directory: the restore reads the whole copy and
/// writes it over the user's config, so an escaping path is reported, not read.
#[test]
fn a_copy_that_climbs_out_of_kovas_directory_is_not_read() {
    let root = tempfile::tempdir().unwrap();
    let dir = root.path().join("store");
    std::fs::create_dir_all(&dir).unwrap();
    let home = tempfile::tempdir().unwrap();
    let config = home.path().join(".mcp.json");
    let wrapped = r#"{"mcpServers":{"gh":{"command":"/usr/local/bin/kova"}}}"#;
    std::fs::write(&config, wrapped).unwrap();
    // It exists, one level up, so nothing but the containment check stops it.
    std::fs::write(root.path().join("outside.json"), "{}\n").unwrap();

    let mut journal = Journal::load(&dir);
    journal.record(entry(
        Kind::McpRewrite,
        &config,
        "/usr/local/bin/kova",
        Some("../outside.json"),
    ));

    let mut items = plan(&dir, &journal);
    apply(&mut items, &dir, true).unwrap();

    assert!(
        matches!(items[0].outcome, Outcome::NeedsManual(_)),
        "{:?}",
        items[0].outcome
    );
    assert_eq!(std::fs::read_to_string(&config).unwrap(), wrapped);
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

    let mut items = plan(dir.path(), &journal);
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

    let mut journal = Journal::load(dir.path());
    journal.record(entry(Kind::Hook, &hook, "# kova guard", None));

    let mut items = plan(dir.path(), &journal);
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

    let mut items = plan(dir.path(), &Journal::load(dir.path()));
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

    let note = journal_note(dir.path(), &journal).expect("a damaged journal is reported");
    assert!(note.contains("installed.toml"), "{note}");

    let mut items = plan(dir.path(), &journal);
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
