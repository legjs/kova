//! Comment-preserving, conflict-safe editing of `accounts.toml` with
//! `toml_edit`. Pure logic, no UI.
//!
//! Writing keeps every comment and field order intact by editing the existing
//! document in place rather than reserializing. `save_document` re-reads the
//! file before writing and refuses to clobber changes made by someone else
//! since the caller loaded the document (the `baseline` string).

use std::path::Path;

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
        entry.insert(key, value.clone());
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
        let value = value
            .clone()
            .into_value()
            .map_err(|_| EditError::NotFound)?;
        table.insert(key, toml_edit::value(value));
    }
    Ok(())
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
    write_with_mode(path, doc.to_string(), path.exists())
}

#[cfg(unix)]
fn write_with_mode(path: &Path, contents: String, existed: bool) -> Result<(), EditError> {
    use std::os::unix::fs::OpenOptionsExt;
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create(true).truncate(true);
    if !existed {
        // Atomic 0600 on creation; `mode` only applies when the file is made.
        options.mode(0o600);
    }
    let mut file = options.open(path).map_err(EditError::Io)?;
    std::io::Write::write_all(&mut file, contents.as_bytes()).map_err(EditError::Io)
}

#[cfg(not(unix))]
fn write_with_mode(path: &Path, contents: String, _existed: bool) -> Result<(), EditError> {
    std::fs::write(path, contents).map_err(EditError::Io)
}

#[cfg(test)]
mod tests {
    use super::*;

    const SAMPLE: &str = "# my accounts\n[defaults]\naccount = \"Personal\"\n\n# personal acct\n[[accounts]]\nname = \"Personal\"\nprovider = \"github\"\nlogin = \"acme-user\"\nemail = \"acme@example.com\"\nmatch = [\"example.com/acme/**\"]\n";

    fn parse_sample() -> toml_edit::DocumentMut {
        SAMPLE.parse().expect("sample is valid toml")
    }

    fn temp_sample() -> (tempfile::TempDir, std::path::PathBuf) {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("accounts.toml");
        std::fs::write(&path, SAMPLE).expect("write sample");
        (dir, path)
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
        let name_pos = out.find("name = ").expect("name field");
        let provider_pos = out.find("provider = ").expect("provider field");
        let login_pos = out.find("login = ").expect("login field");
        assert!(name_pos < provider_pos && provider_pos < login_pos);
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
}
