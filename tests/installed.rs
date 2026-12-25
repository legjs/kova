//! The journal of what kova writes outside its own directory.
//!
//! Everything inside `~/.config/kova` can be undone by deleting a directory.
//! These rows are the other half of the promise: a gitconfig include, a shell
//! `PATH` line, a rewrapped MCP config, a shim, a hook -- each one named, so
//! that `uninstall` and `guard remove` can find it again instead of guessing
//! from file contents.

use std::os::unix::fs::PermissionsExt;
use std::path::PathBuf;

use kova::installed::{
    ensure_owner_only_dir, journal_path, write_owner_only, Entry, Journal, Kind,
};

/// One entry with only the fields a test is about spelled out.
fn entry(kind: Kind, path: &str) -> Entry {
    Entry {
        kind,
        path: PathBuf::from(path),
        marker: None,
        at: "2026-12-25T10:00:00Z".into(),
        backup: None,
    }
}

#[test]
fn an_entry_survives_a_round_trip_and_keeps_its_kind() {
    let dir = tempfile::tempdir().unwrap();
    let mut journal = Journal::load(dir.path());
    let written = Entry {
        kind: Kind::GitconfigInclude,
        path: std::path::PathBuf::from("/home/x/.gitconfig"),
        marker: Some("path = /home/x/.config/kova/git/includes.gitconfig".into()),
        at: "2026-12-25T10:00:00Z".into(),
        backup: Some(std::path::PathBuf::from(
            "backups/2026-12-25T10-00-00Z/gitconfig",
        )),
    };
    journal.record(written.clone());
    journal.save(dir.path()).expect("the journal should save");

    let back = Journal::load(dir.path());
    assert_eq!(back.entries().len(), 1);
    // Whole-entry equality, not one field at a time: `save` spells each field
    // name once and the `Deserialize` derive spells it again, so only a full
    // comparison catches the two disagreeing about `marker` (the field
    // `uninstall` searches for) or `backup`.
    assert_eq!(back.entries()[0], written);
    // Spelled out anyway, because a future `PartialEq` that stopped looking at
    // a field would make the line above pass on its own.
    assert_eq!(back.entries()[0].kind, Kind::GitconfigInclude);
    assert_eq!(
        back.entries()[0].path.to_string_lossy(),
        "/home/x/.gitconfig"
    );
    assert_eq!(
        back.entries()[0].marker.as_deref(),
        Some("path = /home/x/.config/kova/git/includes.gitconfig")
    );
    assert_eq!(back.entries()[0].at, "2026-12-25T10:00:00Z");
    assert_eq!(
        back.entries()[0].backup.as_deref(),
        Some(std::path::Path::new(
            "backups/2026-12-25T10-00-00Z/gitconfig"
        ))
    );
}

#[test]
fn absent_optional_fields_come_back_absent_not_empty() {
    // The other half of the round trip: a row written without `marker` and
    // `backup` must read back as `None`, not as `Some("")` or `Some(Path::new("")`
    // -- an empty marker would make `uninstall` search for the empty string.
    let dir = tempfile::tempdir().unwrap();
    let mut journal = Journal::load(dir.path());
    let written = entry(Kind::Shim, "/a/shims/gh");
    journal.record(written.clone());
    journal.save(dir.path()).expect("the journal should save");

    let back = Journal::load(dir.path());
    assert_eq!(back.entries().len(), 1);
    assert_eq!(back.entries()[0], written);
    assert_eq!(back.entries()[0].marker, None);
    assert_eq!(back.entries()[0].backup, None);
    assert_eq!(back.entries()[0].at, "2026-12-25T10:00:00Z");
}

#[test]
fn a_missing_journal_is_empty_and_not_an_error() {
    let dir = tempfile::tempdir().unwrap();
    assert!(Journal::load(dir.path()).entries().is_empty());
}

#[test]
fn forgetting_one_entry_leaves_the_others() {
    let dir = tempfile::tempdir().unwrap();
    let mut journal = Journal::load(dir.path());
    journal.record(entry(Kind::Shim, "/a/shims/gh"));
    journal.record(entry(Kind::ShellPath, "/home/x/.zshrc"));
    journal.forget(Kind::Shim, std::path::Path::new("/a/shims/gh"));

    assert_eq!(journal.entries().len(), 1);
    assert_eq!(journal.entries()[0].kind, Kind::ShellPath);
}

#[test]
fn the_journal_is_owner_only() {
    // It names private paths; the config dir's rule applies to it too.
    let dir = tempfile::tempdir().unwrap();
    Journal::load(dir.path()).save(dir.path()).unwrap();
    let mode = std::os::unix::fs::PermissionsExt::mode(
        &std::fs::metadata(journal_path(dir.path()))
            .unwrap()
            .permissions(),
    );
    assert_eq!(mode & 0o077, 0, "got {mode:o}");
}

#[test]
fn a_stale_world_readable_temporary_file_is_tightened_not_reused_as_is() {
    // The 0600 has to come from the create, not from a chmod after the bytes
    // are on disk (that ordering leaves a window). It also has to survive a
    // temporary file a previous crashed run left behind at 0644: `create` does
    // not change the mode of a file that already exists.
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("stale.tmp");
    std::fs::write(&path, "old").unwrap();
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o644)).unwrap();

    write_owner_only(&path, "new").expect("should write");

    assert_eq!(std::fs::read_to_string(&path).unwrap(), "new");
    let mode = std::fs::metadata(&path).unwrap().permissions().mode();
    assert_eq!(mode & 0o077, 0, "got {mode:o}");
}

#[test]
fn an_owner_only_dir_is_created_once_and_is_idempotent() {
    // `init --write` and the journal share this helper; the second caller must
    // not get a fake "already exists" failure (R8).
    let dir = tempfile::tempdir().unwrap();
    let store = dir.path().join("kova");

    ensure_owner_only_dir(&store).expect("first create should succeed");
    ensure_owner_only_dir(&store).expect("second create should be a no-op");

    assert!(store.is_dir());
    let mode = std::fs::metadata(&store).unwrap().permissions().mode();
    assert_eq!(mode & 0o077, 0, "got {mode:o}");

    // A file in the way is not a directory, and must not be reported as one.
    let blocked = dir.path().join("a-file");
    std::fs::write(&blocked, "").unwrap();
    assert!(ensure_owner_only_dir(&blocked).is_err());
}

#[test]
fn a_damaged_journal_reads_as_empty_but_says_that_it_was_damaged() {
    // Review Focus 3: a journal someone deleted or broke must not stop an
    // uninstall, and must not be reported as "nothing was ever written"
    // either -- `uninstall` falls back to reading the files themselves and
    // says so (R8).
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(journal_path(dir.path()), "[[entry]\nkind = ").unwrap();

    let journal = Journal::load(dir.path());
    assert!(journal.entries().is_empty());
    assert!(journal.damaged(), "a corrupt journal must be reported");

    // A journal that is simply not there yet is not a damaged one.
    let empty = tempfile::tempdir().unwrap();
    let journal = Journal::load(empty.path());
    assert!(!journal.damaged());
}

// -- backups and atomic writes ------------------------------------------------
//
// The other half of the journal: a row says where the copy went, so the copy
// has to be somewhere predictable, complete, and private. And every write
// outside kova's directory goes through the same temporary-file-then-rename,
// because a crash in the middle must leave the old file, not half of the new
// one (Review Focus 4).

#[test]
fn a_backup_keeps_the_bytes_and_lands_under_the_stamp() {
    let dir = tempfile::tempdir().unwrap();
    let target = dir.path().join("gitconfig");
    std::fs::write(&target, "# mine\n[user]\n\temail = a@b\n").unwrap();

    let relative = kova::installed::backup(dir.path(), &target, "2026-12-25T10:00:00Z").unwrap();

    assert_eq!(
        relative.to_string_lossy(),
        "backups/2026-12-25T10-00-00Z/gitconfig"
    );
    assert_eq!(
        std::fs::read_to_string(dir.path().join(&relative)).unwrap(),
        "# mine\n[user]\n\temail = a@b\n"
    );
}

#[test]
fn a_backup_of_nothing_is_an_error_and_not_an_empty_file() {
    let dir = tempfile::tempdir().unwrap();
    let missing = dir.path().join("nope");
    assert!(kova::installed::backup(dir.path(), &missing, "2026-12-25T10:00:00Z").is_err());
    assert!(!dir.path().join("backups").exists());
}

#[test]
fn an_atomic_write_leaves_no_temporary_file_behind() {
    let dir = tempfile::tempdir().unwrap();
    let target = dir.path().join("gitconfig");
    kova::installed::write_atomic(&target, "new\n").unwrap();

    assert_eq!(std::fs::read_to_string(&target).unwrap(), "new\n");
    let leftovers: Vec<_> = std::fs::read_dir(dir.path())
        .unwrap()
        .filter_map(Result::ok)
        .map(|e| e.file_name().to_string_lossy().to_string())
        .filter(|name| name != "gitconfig")
        .collect();
    assert!(leftovers.is_empty(), "left behind: {leftovers:?}");
}

#[test]
fn a_stamp_is_a_single_legal_path_segment() {
    // The journal stores `backups/<stamp>/<name>`, and an RFC 3339 timestamp
    // has colons in it. This is the only substitution the caller should have to
    // think about.
    assert_eq!(
        kova::installed::stamp("2026-12-25T10:00:00Z"),
        "2026-12-25T10-00-00Z"
    );
}

#[test]
fn a_backup_keeps_bytes_that_are_not_utf8() {
    // Review Focus 4: a `.zshrc` with a stray byte in it. A backup that went
    // through `String` would either fail or, worse, write a lossy copy that
    // restores something the user never had.
    let dir = tempfile::tempdir().unwrap();
    let target = dir.path().join(".zshrc");
    let bytes = b"export FOO=\xff\xfe\n";
    std::fs::write(&target, bytes).unwrap();

    let relative = kova::installed::backup(dir.path(), &target, "2026-12-25T10:00:00Z").unwrap();

    assert_eq!(std::fs::read(dir.path().join(&relative)).unwrap(), bytes);
}

#[test]
fn a_backup_is_private_even_when_the_original_is_not() {
    // The spec's rule: the config directory is 0700 and the journal *and its
    // backups* are 0600. A `.gitconfig` can hold a credential helper or a
    // token, so the copy must not be wider than the journal that names it --
    // and neither must the directories it sits in.
    let dir = tempfile::tempdir().unwrap();
    let target = dir.path().join("gitconfig");
    std::fs::write(&target, "[user]\n").unwrap();
    std::fs::set_permissions(&target, std::fs::Permissions::from_mode(0o644)).unwrap();

    let relative = kova::installed::backup(dir.path(), &target, "2026-12-25T10:00:00Z").unwrap();

    let copy = dir.path().join(&relative);
    let mode = std::fs::metadata(&copy).unwrap().permissions().mode();
    assert_eq!(mode & 0o077, 0, "copy is {mode:o}");
    for directory in [
        copy.parent().unwrap(),
        copy.parent().unwrap().parent().unwrap(),
    ] {
        let mode = std::fs::metadata(directory).unwrap().permissions().mode();
        assert_eq!(mode & 0o077, 0, "{} is {mode:o}", directory.display());
    }
}

#[test]
fn a_second_backup_in_the_same_instant_does_not_eat_the_first() {
    // Both writes get the same stamp, so both want the same slot. The copy
    // taken before the *first* write is the one undo needs -- replacing it with
    // the state after that write would restore the block kova added.
    let dir = tempfile::tempdir().unwrap();
    let target = dir.path().join("gitconfig");
    std::fs::write(&target, "first\n").unwrap();
    let first = kova::installed::backup(dir.path(), &target, "2026-12-25T10:00:00Z").unwrap();

    std::fs::write(&target, "second\n").unwrap();
    let second = kova::installed::backup(dir.path(), &target, "2026-12-25T10:00:00Z").unwrap();

    assert_ne!(first, second, "the second copy took the first one's slot");
    assert_eq!(
        std::fs::read_to_string(dir.path().join(&first)).unwrap(),
        "first\n"
    );
    assert_eq!(
        std::fs::read_to_string(dir.path().join(&second)).unwrap(),
        "second\n"
    );

    // Same bytes means the same copy: re-running must not multiply files.
    let again = kova::installed::backup(dir.path(), &target, "2026-12-25T10:00:00Z").unwrap();
    assert_eq!(again, second);
}

#[test]
fn an_atomic_write_keeps_the_mode_the_file_already_had() {
    // `write_atomic` is for files kova does not own, so it must not impose the
    // journal's 0600: a gitconfig the user keeps at 0600 must not come back
    // 0644, and one at 0640 must not come back 0600 (unreadable by the editor
    // the user shares it with).
    for mode in [0o600, 0o640] {
        let dir = tempfile::tempdir().unwrap();
        let target = dir.path().join("gitconfig");
        std::fs::write(&target, "old\n").unwrap();
        std::fs::set_permissions(&target, std::fs::Permissions::from_mode(mode)).unwrap();

        kova::installed::write_atomic(&target, "new\n").unwrap();

        assert_eq!(std::fs::read_to_string(&target).unwrap(), "new\n");
        let after = std::fs::metadata(&target).unwrap().permissions().mode();
        assert_eq!(after & 0o777, mode, "mode became {after:o}");
    }
}

#[test]
fn an_atomic_write_over_a_dotfile_replaces_it_in_place() {
    // `.gitconfig` and `.zshrc` are the real targets: the temporary file has to
    // be named next to them (not `gitconfig.tmp` somewhere else), and the
    // dotfile itself must be the thing that survives.
    let dir = tempfile::tempdir().unwrap();
    let target = dir.path().join(".gitconfig");
    std::fs::write(&target, "old\n").unwrap();

    kova::installed::write_atomic(&target, "new\n").unwrap();

    assert_eq!(std::fs::read_to_string(&target).unwrap(), "new\n");
    let mut names: Vec<_> = std::fs::read_dir(dir.path())
        .unwrap()
        .filter_map(Result::ok)
        .map(|e| e.file_name().to_string_lossy().to_string())
        .collect();
    names.sort();
    assert_eq!(names, vec![".gitconfig".to_string()]);
}

#[test]
fn an_atomic_write_of_a_new_file_gets_the_umask_default() {
    // No target means nothing to preserve, and the file must come out the way
    // any other tool's new file would -- not narrowed to the journal's 0600,
    // which would leave a `.zshrc` the user's own editor cannot open. Compared
    // against a plain `std::fs::write` in the same directory rather than against
    // a hardcoded 0644, so the test says the same thing under any umask.
    let dir = tempfile::tempdir().unwrap();
    let reference = dir.path().join("plain");
    std::fs::write(&reference, "").unwrap();

    let target = dir.path().join("fresh");
    kova::installed::write_atomic(&target, "new\n").unwrap();

    let expected = std::fs::metadata(&reference).unwrap().permissions().mode() & 0o777;
    let actual = std::fs::metadata(&target).unwrap().permissions().mode() & 0o777;
    assert_eq!(
        actual, expected,
        "got {actual:o}, umask default is {expected:o}"
    );
}

#[test]
fn a_backup_never_leaves_the_config_directory_wider_than_0700() {
    // The config directory may not exist yet on a first run, and `create_dir_all`
    // would make it at the umask -- every copy inside would then sit on a
    // world-traversable path. The leaf is kova's; its parent is not.
    let dir = tempfile::tempdir().unwrap();
    let store = dir.path().join(".config").join("kova");
    let target = dir.path().join("gitconfig");
    std::fs::write(&target, "[user]\n").unwrap();

    let relative = kova::installed::backup(&store, &target, "2026-12-25T10:00:00Z").unwrap();

    assert!(store.join(&relative).is_file(), "no copy at {relative:?}");
    let mode = std::fs::metadata(&store).unwrap().permissions().mode();
    assert_eq!(mode & 0o077, 0, "config dir is {mode:o}");
}

#[test]
fn a_stale_temporary_file_does_not_decide_the_mode_of_the_new_one() {
    // The 0600-or-0640 must come from the target, not from whatever a crashed
    // run left in `<name>.tmp`: `create` leaves an existing file's mode alone,
    // so the handle has to be re-set before the rename.
    let dir = tempfile::tempdir().unwrap();
    let target = dir.path().join("gitconfig");
    std::fs::write(&target, "old\n").unwrap();
    std::fs::set_permissions(&target, std::fs::Permissions::from_mode(0o600)).unwrap();
    let stale = target.with_extension("tmp");
    std::fs::write(&stale, "half a write\n").unwrap();
    std::fs::set_permissions(&stale, std::fs::Permissions::from_mode(0o644)).unwrap();

    kova::installed::write_atomic(&target, "new\n").unwrap();

    assert_eq!(std::fs::read_to_string(&target).unwrap(), "new\n");
    let mode = std::fs::metadata(&target).unwrap().permissions().mode();
    assert_eq!(mode & 0o777, 0o600, "mode became {mode:o}");
}

#[test]
fn an_atomic_write_through_a_symlink_keeps_the_link_and_lands_in_the_dotfiles_repo() {
    // stow and chezmoi users symlink `.gitconfig` into a dotfiles repo, which is
    // the whole reason the link exists. `rename` replaces the *link*, not what it
    // points at: without resolving first, one kova write leaves a regular file in
    // the home directory, the repo stops receiving edits, and nothing reports an
    // error -- the silent wrong result of R8.
    let dir = tempfile::tempdir().unwrap();
    let repo = dir.path().join("dotfiles");
    std::fs::create_dir(&repo).unwrap();
    let real = repo.join("gitconfig");
    std::fs::write(&real, "old\n").unwrap();
    let link = dir.path().join(".gitconfig");
    std::os::unix::fs::symlink(&real, &link).unwrap();

    kova::installed::write_atomic(&link, "new\n").unwrap();

    assert!(
        std::fs::symlink_metadata(&link)
            .unwrap()
            .file_type()
            .is_symlink(),
        "the link was replaced by a regular file"
    );
    assert_eq!(std::fs::read_link(&link).unwrap(), real, "the link moved");
    assert_eq!(
        std::fs::read_to_string(&real).unwrap(),
        "new\n",
        "the repo did not receive the bytes"
    );
    assert_eq!(std::fs::read_to_string(&link).unwrap(), "new\n");

    // The temporary file went next to the *target* and did not survive either.
    let mut names: Vec<_> = std::fs::read_dir(&repo)
        .unwrap()
        .filter_map(Result::ok)
        .map(|e| e.file_name().to_string_lossy().to_string())
        .collect();
    names.sort();
    assert_eq!(
        names,
        vec!["gitconfig".to_string()],
        "left behind: {names:?}"
    );
}

#[test]
fn an_atomic_write_through_a_chain_of_symlinks_reaches_the_last_file() {
    // One hop is the common case, not the only one: a home-directory link into a
    // stow package whose file is itself a link. The whole chain has to resolve,
    // and the last file is the one that changes.
    let dir = tempfile::tempdir().unwrap();
    let real = dir.path().join("dotfiles").join("gitconfig");
    std::fs::create_dir_all(real.parent().unwrap()).unwrap();
    std::fs::write(&real, "old\n").unwrap();
    let middle = dir.path().join("stow-package");
    std::os::unix::fs::symlink(&real, &middle).unwrap();
    let link = dir.path().join(".gitconfig");
    std::os::unix::fs::symlink(&middle, &link).unwrap();

    kova::installed::write_atomic(&link, "new\n").unwrap();

    assert!(std::fs::symlink_metadata(&link)
        .unwrap()
        .file_type()
        .is_symlink());
    assert!(std::fs::symlink_metadata(&middle)
        .unwrap()
        .file_type()
        .is_symlink());
    assert_eq!(std::fs::read_to_string(&real).unwrap(), "new\n");
}

#[test]
fn an_atomic_write_to_a_dangling_symlink_is_an_error_and_leaves_the_link() {
    // The target is gone (repo not checked out yet). Writing the link's own name
    // would replace it with a regular file, and inventing the target would create
    // a file the user never named. Both are guesses about where the bytes belong,
    // so this refuses and says which path it refused.
    let dir = tempfile::tempdir().unwrap();
    std::fs::create_dir(dir.path().join("dotfiles")).unwrap();
    let missing = dir.path().join("dotfiles").join("gitconfig");
    let link = dir.path().join(".gitconfig");
    std::os::unix::fs::symlink(&missing, &link).unwrap();

    let error = kova::installed::write_atomic(&link, "new\n").unwrap_err();

    assert!(
        error.contains(".gitconfig"),
        "the error does not name the path: {error}"
    );
    assert!(
        std::fs::symlink_metadata(&link)
            .unwrap()
            .file_type()
            .is_symlink(),
        "the link was replaced by a regular file"
    );
    assert_eq!(
        std::fs::read_link(&link).unwrap(),
        missing,
        "the link moved"
    );
    assert!(!missing.exists(), "guessed a target and wrote it");
}

/// A row describes what is on the machine now, so a second write to the same
/// file replaces it -- except for a rewrite, whose copy is the file from
/// *before kova first touched it*. A second `mcp sync --write` files a copy that
/// already holds kova's wrapper, and pointing the row at that one would leave
/// the un-wrap comparing itself against itself.
#[test]
fn a_second_rewrite_keeps_the_earliest_copy_and_the_newest_marker() {
    let dir = tempfile::tempdir().unwrap();
    let mut journal = Journal::load(dir.path());

    let mut first = entry(Kind::McpRewrite, "/repo/.mcp.json");
    first.backup = Some(PathBuf::from("backups/first/.mcp.json"));
    first.marker = Some("/usr/local/bin/kova".into());
    journal.record(first);

    let mut second = entry(Kind::McpRewrite, "/repo/.mcp.json");
    second.backup = Some(PathBuf::from("backups/second/.mcp.json"));
    second.marker = Some("/opt/homebrew/bin/kova".into());
    second.at = "2026-12-26T10:00:00Z".into();
    journal.record(second);

    assert_eq!(journal.entries().len(), 1, "one file, one row");
    let row = &journal.entries()[0];
    assert_eq!(
        row.backup.as_deref(),
        Some(std::path::Path::new("backups/first/.mcp.json")),
        "the copy from before the first write is the one an undo wants"
    );
    assert_eq!(
        row.marker.as_deref(),
        Some("/opt/homebrew/bin/kova"),
        "the marker names what is in the file now"
    );
    assert_eq!(row.at, "2026-12-26T10:00:00Z");
}

/// The block kinds are the opposite: a second `init --write` over the same
/// gitconfig is the same block with a newer copy, so the row follows it.
#[test]
fn a_second_block_write_replaces_the_row() {
    let dir = tempfile::tempdir().unwrap();
    let mut journal = Journal::load(dir.path());

    let mut first = entry(Kind::GitconfigInclude, "/home/x/.gitconfig");
    first.backup = Some(PathBuf::from("backups/first/gitconfig"));
    journal.record(first);

    let mut second = entry(Kind::GitconfigInclude, "/home/x/.gitconfig");
    second.backup = Some(PathBuf::from("backups/second/gitconfig"));
    journal.record(second);

    assert_eq!(journal.entries().len(), 1);
    assert_eq!(
        journal.entries()[0].backup.as_deref(),
        Some(std::path::Path::new("backups/second/gitconfig"))
    );
}
