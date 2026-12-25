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
