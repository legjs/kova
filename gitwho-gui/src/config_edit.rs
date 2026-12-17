//! Comment-preserving, conflict-safe editing of `accounts.toml` with
//! `toml_edit`. Pure logic, no UI.
//!
//! Writing keeps every comment and field order intact by editing the existing
//! document in place rather than reserializing. `save_document` re-reads the
//! file before writing and refuses to clobber changes made by someone else
//! since the caller loaded the document (the `baseline` string).

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};

use toml_edit::{Item, Table, Value};

#[derive(Debug)]
pub enum EditError {
    /// The file is not valid TOML.
    Parse(toml_edit::TomlError),
    Io(std::io::Error),
    /// The file on disk changed since the caller's baseline.
    Conflict,
    /// No account (or the `defaults` table) named as requested.
    NotFound,
}

/// Read a TOML file into an editable document.
pub fn load_document(path: &Path) -> Result<toml_edit::DocumentMut, EditError> {
    let text = std::fs::read_to_string(path).map_err(EditError::Io)?;
    parse_document(&text)
}

/// Parse TOML text into an editable document.
///
/// Separate from [`load_document`] so a caller that already has the text --
/// because it read the file itself, and needs the *same* bytes the config was
/// parsed from -- does not read the file a second time and risk pairing the
/// config with a different version of the document.
pub fn parse_document(text: &str) -> Result<toml_edit::DocumentMut, EditError> {
    text.parse().map_err(EditError::Parse)
}

/// Update fields of the `[[accounts]]` entry with the given `name`.
pub fn update_account_fields(
    doc: &mut toml_edit::DocumentMut,
    name: &str,
    fields: &[(&str, toml_edit::Item)],
) -> Result<(), EditError> {
    let accounts = doc["accounts"]
        .as_array_of_tables_mut()
        .ok_or(EditError::NotFound)?;
    let entry = accounts
        .iter_mut()
        .find(|item| item.get("name").and_then(toml_edit::Item::as_str) == Some(name))
        .ok_or(EditError::NotFound)?;
    for (key, value) in fields {
        set_field(entry, key, value.clone());
    }
    Ok(())
}

/// Update fields of the `[defaults]` table.
pub fn set_defaults(
    doc: &mut toml_edit::DocumentMut,
    fields: &[(&str, toml_edit::Item)],
) -> Result<(), EditError> {
    let table = doc["defaults"].as_table_mut().ok_or(EditError::NotFound)?;
    for (key, value) in fields {
        if !value.is_value() && !value.is_none() {
            return Err(EditError::NotFound);
        }
        set_field(table, key, value.clone());
    }
    Ok(())
}

/// Write `value` into `table[key]`, keeping whatever the file already said
/// around the value.
///
/// `Table::insert` replaces the whole `Item`, and an `Item`'s decor is where
/// `toml_edit` keeps the comments and whitespace around it. Replacing the
/// item therefore deletes the comment written above the field and the one
/// trailing it on the same line, and collapses the blank-line spacing between
/// fields -- silently, because the file still parses and still means the same
/// thing to gitwho.
///
/// So an existing key is mutated in place instead: the old value's decor is
/// carried over to the new one, which keeps both the leading comment and the
/// trailing one. The decor of the *value* is the decor of the key-value pair
/// for a plain value, so this is where the surrounding text lives.
///
/// Arrays are edited element-wise, one level down, so a comment trailing one
/// glob of a `match` list survives too.
///
/// `Item::None` means "this key is not in the file": the key is removed if it
/// is there, and left alone if it is not. That is how an absent field stays
/// absent -- writing `match = []` into an account that never had the key would
/// put a statement into the user's file that they did not make (R8).
///
/// A key that is not in the table yet has no decor to keep, so it is inserted
/// normally.
fn set_field(table: &mut Table, key: &str, value: Item) {
    if value.is_none() {
        table.remove(key);
        return;
    }
    match table.get_mut(key) {
        Some(Item::Value(existing)) => {
            let decor = existing.decor().clone();
            let replacement = value
                .into_value()
                .unwrap_or_else(|_| Value::from(String::new()));
            merge_into(existing, replacement);
            *existing.decor_mut() = decor;
        }
        Some(other) => {
            // A non-value item (an inline table, an array of tables) has no
            // value decor to carry, so it is replaced outright.
            *other = value;
        }
        None => {
            table.insert(key, value);
        }
    }
}

/// Write `new` over `old`, keeping what can be kept of the old formatting.
///
/// For an array, the elements are edited one at a time rather than the array
/// being replaced wholesale: `toml_edit`'s `Array::replace` carries the old
/// element's decor onto the new one, which is how a comment trailing one glob
/// of a `match` list survives an edit of the next glob.
fn merge_into(old: &mut Value, new: Value) {
    match (old, new) {
        (Value::Array(old), Value::Array(new)) => {
            for (index, element) in new.iter().enumerate() {
                if index < old.len() {
                    old.replace(index, element.clone());
                } else {
                    old.push(element.clone());
                }
            }
            while old.len() > new.len() {
                old.remove(old.len() - 1);
            }
        }
        (old, new) => *old = new,
    }
}

/// Append `added` to the file's accounts, keeping every existing account's
/// formatting where it is.
///
/// The new table is written the way an edit writes the same fields, so a
/// row that arrives by the button and a row that arrives by the form cannot
/// grow two shapes (R8). Validated before it is written, like an edit: a
/// login the library would refuse must not reach the file to fail later.
pub fn insert_account(
    path: &std::path::Path,
    baseline: &str,
    added: &crate::model::AccountRow,
) -> Result<String, String> {
    use toml_edit::{ArrayOfTables, Item, Table};

    let mut doc = load_document(path).map_err(crate::model::edit_error)?;
    let accounts = doc
        .entry("accounts")
        .or_insert(Item::ArrayOfTables(ArrayOfTables::new()));
    let Some(array) = accounts.as_array_of_tables_mut() else {
        return Err(crate::i18n::t("accounts 不是账号数组").to_string());
    };
    let mut table = Table::new();
    for (key, value) in crate::model::edited_fields(added) {
        set_field(&mut table, key, value);
    }
    array.push(table);

    let text = doc.to_string();
    gitwho::config::Config::parse(&text).map_err(|error| error.to_string())?;

    let written = doc.to_string();
    save_document(&doc, path, baseline).map_err(crate::model::edit_error)?;
    Ok(written)
}

/// Write `doc` back, unless the file changed since `baseline` was read.
///
/// A newly created file gets mode 0600; an existing file keeps its mode.
pub fn save_document(
    doc: &toml_edit::DocumentMut,
    path: &Path,
    baseline: &str,
) -> Result<(), EditError> {
    let current = std::fs::read_to_string(path).unwrap_or_default();
    if current != baseline {
        return Err(EditError::Conflict);
    }
    write_atomically(path, doc.to_string(), path.exists())
}

/// A counter that keeps two processes from picking the same temp file name.
static TEMP_COUNTER: AtomicUsize = AtomicUsize::new(0);

/// Write `contents` to `path` without ever leaving a half-written file there.
///
/// The old code opened the target with `truncate(true)` and wrote into it. A
/// crash -- or a full disk -- between the truncate and the end of the write
/// left the user with a truncated `accounts.toml`, which is worse than no
/// write at all: the file that held every account is now a prefix of itself.
///
/// So the write goes to a temporary file in the *same directory* (the same
/// filesystem, so `rename` is atomic), is flushed to the disk, and is then
/// renamed over the target. `rename` within one filesystem is atomic: a reader
/// sees either the old file or the new one, never a mixture, and never an
/// empty one.
///
/// The permissions are the same as before the change, and reached the same
/// way: the temp file is created 0600, so a file that did not exist becomes
/// 0600; an existing file's own mode is copied onto the temp file before the
/// rename, so it survives the replacement.
///
/// The temp file is removed if anything goes wrong, so a failed save leaves
/// the directory as it found it.
fn write_atomically(path: &Path, contents: String, existed: bool) -> Result<(), EditError> {
    let dir = path.parent().unwrap_or_else(|| Path::new("."));
    let temp = temp_path_in(dir, path);

    // Guard every early return with a cleanup, so a failed write never leaves
    // a stray file next to the user's config.
    let result = write_temp_and_rename(&temp, path, &contents, existed);
    if result.is_err() {
        let _ = std::fs::remove_file(&temp);
    }
    result
}

/// A temp file name in `dir` that no other process will pick.
///
/// The name starts with the target's own name so a leftover file is
/// recognisable, and ends in `.tmp` so it is visibly not the config.
fn temp_path_in(dir: &Path, path: &Path) -> PathBuf {
    let stem = path
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_else(|| "accounts.toml".to_string());
    let counter = TEMP_COUNTER.fetch_add(1, Ordering::Relaxed);
    dir.join(format!(".{stem}.{}.{counter}.tmp", std::process::id()))
}

/// Write `contents` to `temp`, flush it, and rename it over `path`.
#[cfg(unix)]
fn write_temp_and_rename(
    temp: &Path,
    path: &Path,
    contents: &str,
    existed: bool,
) -> Result<(), EditError> {
    use std::io::Write;
    use std::os::unix::fs::OpenOptionsExt;
    use std::os::unix::fs::PermissionsExt;

    let mut options = std::fs::OpenOptions::new();
    options.write(true).create_new(true);
    // The temp file is created 0600 whatever happens next: it holds the
    // user's account file, and it exists for a moment where a wider mode
    // would expose it.
    options.mode(0o600);

    let mut file = match options.open(temp) {
        Ok(file) => file,
        Err(_) => {
            // A stale temp file with this exact name (a crash between create
            // and rename) must not block the save. Remove it and try once
            // more; if it is still in the way, the error is reported.
            let _ = std::fs::remove_file(temp);
            options.open(temp).map_err(EditError::Io)?
        }
    };

    file.write_all(contents.as_bytes()).map_err(EditError::Io)?;
    // Flush the data before the rename, so a crash right after the rename
    // cannot leave a renamed-but-empty file.
    file.sync_all().map_err(EditError::Io)?;
    drop(file);

    if existed {
        // An existing file keeps its own mode across the replacement.
        if let Ok(metadata) = std::fs::metadata(path) {
            let mode = metadata.permissions().mode() & 0o7777;
            std::fs::set_permissions(temp, std::fs::Permissions::from_mode(mode))
                .map_err(EditError::Io)?;
        }
    }

    std::fs::rename(temp, path).map_err(EditError::Io)
}

#[cfg(not(unix))]
fn write_temp_and_rename(
    temp: &Path,
    path: &Path,
    contents: &str,
    _existed: bool,
) -> Result<(), EditError> {
    std::fs::write(temp, contents).map_err(EditError::Io)?;
    std::fs::rename(temp, path).map_err(EditError::Io)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A fixture with comments attached to the *fields*, not only to the
    /// block. The block comment (`# personal acct`) survives an `insert`
    /// because it belongs to the `[[accounts]]` header, so a test that only
    /// checks that one gives false confidence: it passes while every field
    /// comment is being destroyed.
    ///
    /// This one puts a comment directly above `login`, an inline trailing
    /// comment on it, and a blank line above and below it.
    const SAMPLE: &str = "\
# my accounts
[defaults]
account = \"Personal\"

# personal acct
[[accounts]]
name = \"Personal\"
provider = \"github\"

# The gh login this account's token is held under.
login = \"acme-user\"  # inline trailing note

email = \"acme@example.com\"
match = [\"example.com/acme/**\"]
";

    fn parse_sample() -> toml_edit::DocumentMut {
        SAMPLE.parse().expect("sample is valid toml")
    }

    fn temp_sample() -> (tempfile::TempDir, std::path::PathBuf) {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("accounts.toml");
        std::fs::write(&path, SAMPLE).expect("write sample");
        (dir, path)
    }

    /// The text of the account's own block, so an order assertion is scoped to
    /// the account rather than to the whole file. A global `find` can pass for
    /// the wrong reason -- the `[defaults]` block also has keys, and a field
    /// that moved out of the account entirely would still be found somewhere.
    fn account_block(text: &str) -> &str {
        let start = text.find("[[accounts]]").expect("an accounts block");
        let rest = &text[start..];
        match rest.find("\n[[accounts]]") {
            Some(end) => &rest[..end],
            None => rest,
        }
    }

    #[test]
    fn editing_a_field_keeps_the_comment_above_it() {
        let mut doc = parse_sample();
        update_account_fields(
            &mut doc,
            "Personal",
            &[("login", toml_edit::value("acme-other"))],
        )
        .expect("update");
        let out = doc.to_string();
        assert!(
            out.contains("# The gh login this account's token is held under."),
            "the comment above the edited field was destroyed: {out}"
        );
    }

    #[test]
    fn editing_a_field_keeps_the_inline_trailing_comment() {
        let mut doc = parse_sample();
        update_account_fields(
            &mut doc,
            "Personal",
            &[("login", toml_edit::value("acme-other"))],
        )
        .expect("update");
        let out = doc.to_string();
        assert!(
            out.contains("login = \"acme-other\"  # inline trailing note"),
            "the trailing comment on the edited field was destroyed: {out}"
        );
    }

    #[test]
    fn editing_a_field_keeps_the_blank_lines_around_it() {
        let mut doc = parse_sample();
        update_account_fields(
            &mut doc,
            "Personal",
            &[("login", toml_edit::value("acme-other"))],
        )
        .expect("update");
        let out = doc.to_string();
        // The blank line before the comment and the one after the field are
        // both part of the spacing the file used.
        assert!(
            out.contains("provider = \"github\"\n\n# The gh login"),
            "the blank line above the edited field was collapsed: {out}"
        );
        assert!(
            out.contains("# inline trailing note\n\nemail = "),
            "the blank line below the edited field was collapsed: {out}"
        );
    }

    #[test]
    fn editing_a_field_keeps_the_fields_of_the_account_in_order() {
        let mut doc = parse_sample();
        update_account_fields(
            &mut doc,
            "Personal",
            &[("login", toml_edit::value("acme-other"))],
        )
        .expect("update");
        let out = doc.to_string();
        let block = account_block(&out);
        let name = block.find("name = ").expect("name field");
        let provider = block.find("provider = ").expect("provider field");
        let login = block.find("login = ").expect("login field");
        let email = block.find("email = ").expect("email field");
        let matched = block.find("match = ").expect("match field");
        assert!(
            name < provider && provider < login && login < email && email < matched,
            "field order changed inside the account: {block}"
        );
    }

    #[test]
    fn editing_a_field_leaves_the_untouched_fields_alone() {
        let mut doc = parse_sample();
        update_account_fields(
            &mut doc,
            "Personal",
            &[("login", toml_edit::value("acme-other"))],
        )
        .expect("update");
        let out = doc.to_string();
        assert!(
            out.contains("email = \"acme@example.com\""),
            "an untouched field was rewritten: {out}"
        );
        assert!(
            out.contains("match = [\"example.com/acme/**\"]"),
            "an untouched field was rewritten: {out}"
        );
        assert!(
            out.contains("# my accounts"),
            "the header comment was lost: {out}"
        );
    }

    #[test]
    fn update_preserves_comments_and_field_order() {
        let mut doc = parse_sample();
        update_account_fields(
            &mut doc,
            "Personal",
            &[("login", toml_edit::value("acme-other"))],
        )
        .expect("update");
        let out = doc.to_string();
        assert!(out.contains("# personal acct"), "comment lost: {out}");
        assert!(out.contains("login = \"acme-other\""));
    }

    #[test]
    fn updated_document_round_trips_through_config_parse() {
        let mut doc = parse_sample();
        update_account_fields(
            &mut doc,
            "Personal",
            &[("login", toml_edit::value("acme-other"))],
        )
        .expect("update");
        let config = gitwho::config::Config::parse(&doc.to_string()).expect("parse");
        assert_eq!(config.accounts[0].login, "acme-other");
    }

    #[test]
    fn update_unknown_account_is_not_found() {
        let mut doc = parse_sample();
        let err = update_account_fields(&mut doc, "Missing", &[("login", toml_edit::value("x"))])
            .expect_err("no such account");
        assert!(matches!(err, EditError::NotFound), "got {err:?}");
    }

    #[test]
    fn a_field_that_was_absent_is_added_without_a_decor() {
        let mut doc = parse_sample();
        update_account_fields(
            &mut doc,
            "Personal",
            &[("gitName", toml_edit::value("Acme"))],
        )
        .expect("update");
        let out = doc.to_string();
        assert!(out.contains("gitName = \"Acme\""), "field not added: {out}");
        gitwho::config::Config::parse(&out).expect("still parses");
    }

    #[test]
    fn save_detects_external_change_as_conflict() {
        let (_dir, path) = temp_sample();
        let baseline = std::fs::read_to_string(&path).expect("read baseline");
        let mut doc = parse_sample();
        update_account_fields(
            &mut doc,
            "Personal",
            &[("login", toml_edit::value("acme-other"))],
        )
        .expect("update");
        // Someone else edited the file after the caller took its baseline.
        std::fs::write(&path, "# changed externally\n").expect("clobber");
        let err = save_document(&doc, &path, &baseline).expect_err("conflict expected");
        assert!(matches!(err, EditError::Conflict), "got {err:?}");
        // The conflicting write must not have clobbered the external content.
        assert_eq!(
            std::fs::read_to_string(&path).expect("re-read"),
            "# changed externally\n"
        );
    }

    #[cfg(unix)]
    #[test]
    fn save_succeeds_when_unchanged_and_new_files_get_0600() {
        use std::os::unix::fs::PermissionsExt;
        let (dir, path) = temp_sample();
        let baseline = std::fs::read_to_string(&path).expect("read baseline");
        let mut doc = parse_sample();
        update_account_fields(
            &mut doc,
            "Personal",
            &[("login", toml_edit::value("acme-other"))],
        )
        .expect("update");
        // New file (not yet on disk) gets 0600.
        let new_path = dir.path().join("fresh.toml");
        save_document(&doc, &new_path, "").expect("save new");
        assert_eq!(
            std::fs::metadata(&new_path)
                .expect("stat")
                .permissions()
                .mode()
                & 0o777,
            0o600,
            "new file must be 0600"
        );
        save_document(&doc, &path, &baseline).expect("save");
        assert!(std::fs::read_to_string(&path)
            .expect("read")
            .contains("acme-other"));

        // Existing file keeps its mode (e.g. 0644) on a later save.
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o644)).expect("chmod");
        let baseline2 = std::fs::read_to_string(&path).expect("read baseline");
        set_defaults(&mut doc, &[("gitName", toml_edit::value("Acme"))]).expect("defaults");
        save_document(&doc, &path, &baseline2).expect("save again");
        assert_eq!(
            std::fs::metadata(&path).expect("stat").permissions().mode() & 0o777,
            0o644
        );
    }

    #[cfg(not(unix))]
    #[test]
    fn save_succeeds_when_unchanged() {
        let (_dir, path) = temp_sample();
        let baseline = std::fs::read_to_string(&path).expect("read baseline");
        let mut doc = parse_sample();
        update_account_fields(
            &mut doc,
            "Personal",
            &[("login", toml_edit::value("acme-other"))],
        )
        .expect("update");
        save_document(&doc, &path, &baseline).expect("save");
        assert!(std::fs::read_to_string(&path)
            .expect("read")
            .contains("acme-other"));
    }

    #[test]
    fn set_defaults_preserves_comments() {
        let mut doc = parse_sample();
        set_defaults(&mut doc, &[("gitName", toml_edit::value("Acme"))]).expect("defaults");
        let out = doc.to_string();
        assert!(out.contains("# my accounts"), "comment lost: {out}");
        assert!(
            out.contains("account = \"Personal\""),
            "pre-existing defaults content lost: {out}"
        );
        assert!(out.contains("gitName = \"Acme\""));
        gitwho::config::Config::parse(&out).expect("still parses");
    }

    /// The same rule as for an account field, applied to `[defaults]`: a
    /// comment attached to the edited key survives.
    #[test]
    fn editing_defaults_keeps_the_comment_on_that_key() {
        let sample = "# my accounts\n[defaults]\n# Who commits as, when an account does not say.\naccount = \"Personal\"\n";
        let mut doc: toml_edit::DocumentMut = sample.parse().expect("valid toml");
        set_defaults(&mut doc, &[("account", toml_edit::value("Work"))]).expect("defaults");
        let out = doc.to_string();
        assert!(
            out.contains("# Who commits as, when an account does not say."),
            "the comment on the edited defaults key was destroyed: {out}"
        );
        assert!(
            out.contains("account = \"Work\""),
            "value not written: {out}"
        );
    }

    /// The write must not happen in the target file.
    ///
    /// The old code opened the target with `truncate(true)` and wrote into it,
    /// so a crash between the truncate and the end of the write left the user
    /// with a truncated `accounts.toml`. The fix writes a temp file and
    /// renames it over the target, so the target is *replaced*, not emptied.
    ///
    /// The replacement is observable: the file the path names afterwards is a
    /// different file -- a different inode -- from the one that was there
    /// before. An in-place write would leave the same inode in place.
    #[cfg(unix)]
    #[test]
    fn the_write_replaces_the_file_rather_than_truncating_it() {
        use std::os::unix::fs::MetadataExt;

        let (_dir, path) = temp_sample();
        let baseline = std::fs::read_to_string(&path).expect("read baseline");
        let before = std::fs::metadata(&path).expect("stat").ino();

        let mut doc = parse_sample();
        update_account_fields(
            &mut doc,
            "Personal",
            &[("login", toml_edit::value("acme-other"))],
        )
        .expect("update");
        save_document(&doc, &path, &baseline).expect("save");

        let after = std::fs::metadata(&path).expect("stat").ino();
        assert_ne!(
            before, after,
            "the target was written in place; a crash mid-write would truncate it"
        );
        assert!(
            std::fs::read_to_string(&path)
                .expect("read")
                .contains("acme-other"),
            "the new contents must be there"
        );
    }

    /// A save that cannot finish must leave the user's file exactly as it
    /// was, and must not leave a temp file behind.
    ///
    /// The way to make the save fail is to make the *directory* unwritable:
    /// the temp file cannot be created there. The old code never created a
    /// file in the directory at all -- it wrote into the target -- so it
    /// failed at a different point, and the target had already been
    /// truncated by then.
    #[cfg(unix)]
    #[test]
    fn a_failed_save_leaves_the_file_and_the_directory_untouched() {
        use std::os::unix::fs::PermissionsExt;

        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("accounts.toml");
        std::fs::write(&path, SAMPLE).expect("write sample");
        let baseline = std::fs::read_to_string(&path).expect("read baseline");

        let mut doc = parse_sample();
        update_account_fields(
            &mut doc,
            "Personal",
            &[("login", toml_edit::value("acme-other"))],
        )
        .expect("update");

        // Make the directory read-only, so no file can be created in it.
        std::fs::set_permissions(dir.path(), std::fs::Permissions::from_mode(0o500))
            .expect("chmod the directory");

        let result = save_document(&doc, &path, &baseline);

        // Put the mode back so the temp dir can be cleaned up.
        std::fs::set_permissions(dir.path(), std::fs::Permissions::from_mode(0o700))
            .expect("chmod the directory back");

        assert!(
            result.is_err(),
            "the save should have failed with an unwritable directory"
        );
        assert_eq!(
            std::fs::read_to_string(&path).expect("re-read"),
            baseline,
            "the file must be exactly as it was: a failed save must not touch it"
        );
        // And nothing may be left behind next to it.
        let leftovers: Vec<String> = std::fs::read_dir(dir.path())
            .expect("read the directory")
            .filter_map(|entry| entry.ok())
            .map(|entry| entry.file_name().to_string_lossy().into_owned())
            .filter(|name| name != "accounts.toml")
            .collect();
        assert!(
            leftovers.is_empty(),
            "a failed save left files behind: {leftovers:?}"
        );
    }

    /// A successful save leaves nothing behind either.
    #[cfg(unix)]
    #[test]
    fn a_successful_save_leaves_no_temp_file_behind() {
        let (dir, path) = temp_sample();
        let baseline = std::fs::read_to_string(&path).expect("read baseline");
        let mut doc = parse_sample();
        update_account_fields(
            &mut doc,
            "Personal",
            &[("login", toml_edit::value("acme-other"))],
        )
        .expect("update");
        save_document(&doc, &path, &baseline).expect("save");

        let names: Vec<String> = std::fs::read_dir(dir.path())
            .expect("read the directory")
            .filter_map(|entry| entry.ok())
            .map(|entry| entry.file_name().to_string_lossy().into_owned())
            .collect();
        assert_eq!(
            names,
            vec!["accounts.toml".to_string()],
            "the save left files behind: {names:?}"
        );
    }

    /// The mode rules survive the change: a new file is 0600, and an
    /// existing file keeps the mode it had.
    #[cfg(unix)]
    #[test]
    fn the_mode_rules_survive_the_atomic_write() {
        use std::os::unix::fs::PermissionsExt;

        let (dir, path) = temp_sample();
        let baseline = std::fs::read_to_string(&path).expect("read baseline");
        let mut doc = parse_sample();

        // A file that does not exist yet comes out 0600.
        let new_path = dir.path().join("fresh.toml");
        save_document(&doc, &new_path, "").expect("save new");
        assert_eq!(
            std::fs::metadata(&new_path)
                .expect("stat")
                .permissions()
                .mode()
                & 0o777,
            0o600,
            "a new file must be 0600"
        );

        // An existing file keeps its own mode.
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o640)).expect("chmod");
        let baseline2 = std::fs::read_to_string(&path).expect("read baseline");
        update_account_fields(
            &mut doc,
            "Personal",
            &[("login", toml_edit::value("acme-other"))],
        )
        .expect("update");
        save_document(&doc, &path, &baseline2).expect("save");
        assert_eq!(
            std::fs::metadata(&path).expect("stat").permissions().mode() & 0o777,
            0o640,
            "an existing file must keep its mode"
        );
        assert!(std::fs::read_to_string(&path)
            .expect("read")
            .contains("acme-other"));
        let _ = baseline;
    }
}
