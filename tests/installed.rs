//! The journal of what kova writes outside its own directory.
//!
//! Everything inside `~/.config/kova` can be undone by deleting a directory.
//! These rows are the other half of the promise: a gitconfig include, a shell
//! `PATH` line, a rewrapped MCP config, a shim, a hook -- each one named, so
//! that `uninstall` and `guard remove` can find it again instead of guessing
//! from file contents.

use std::path::PathBuf;

use kova::installed::{journal_path, Entry, Journal, Kind};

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
    journal.record(Entry {
        kind: Kind::GitconfigInclude,
        path: std::path::PathBuf::from("/home/x/.gitconfig"),
        marker: Some("path = /home/x/.config/kova/git/includes.gitconfig".into()),
        at: "2026-12-25T10:00:00Z".into(),
        backup: Some(std::path::PathBuf::from(
            "backups/2026-12-25T10-00-00Z/gitconfig",
        )),
    });
    journal.save(dir.path()).expect("the journal should save");

    let back = Journal::load(dir.path());
    assert_eq!(back.entries().len(), 1);
    assert_eq!(back.entries()[0].kind, Kind::GitconfigInclude);
    assert_eq!(
        back.entries()[0].path.to_string_lossy(),
        "/home/x/.gitconfig"
    );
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
