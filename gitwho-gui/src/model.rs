//! The GUI's state layer: everything the interface shows, and nothing about
//! how it is shown.
//!
//! No framework is imported here on purpose. The views (accounts, resolve,
//! doctor) are immediate-mode: every frame rebuilds them from this state, so
//! the state has to be reachable and testable without a window -- and without
//! a rendering framework in the way.
//!
//! The three parts:
//!
//! * **accounts** -- read `accounts.toml` into rows, edit a row, write it
//!   back. The hard part is the difference between "this account has no
//!   `match` key" and "this account says `match = []`"; the parsed config
//!   cannot tell them apart, so the document is read alongside it.
//!   Whether the form holds unsaved edits is asked of the form itself
//!   ([`AccountsState::is_dirty`]), never remembered: a remembered flag is
//!   false in the common case, because typing is not a call.
//! * **resolve** -- ask the library which account owns a repository, and say
//!   plainly how much that answer can be trusted. Four outcomes, four
//!   distinct labels: `Resolved`, `Unmatched` and `Default` all end on *some*
//!   account, but only one of them is evidence (R8).
//! * **doctor** -- run the library's read-only check and flatten its findings
//!   for display. It only describes; it never changes anything (R12).
//!
//! Every write hands back the file's new text, so the next write compares
//! against the file the last one wrote. Without that, the second save
//! reports a conflict against the caller's own write (R8).

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use gitwho::config::Config;
use gitwho::doctor::{self, GitWiring, Level, Store};
use gitwho::resolve::{resolve_repo, Reason};
use gitwho::sources::{ProcessRunner, Runner};
use toml_edit::Item;

use crate::config_edit::{load_document, parse_document, save_document, update_account_fields};

/// The message shown when a switch would throw away edits.
const UNSAVED_CHANGES_SWITCH: &str =
    "unsaved changes: save or discard them before switching accounts";

/// The message shown when a reload would throw away edits.
const UNSAVED_CHANGES_RELOAD: &str = "unsaved changes: save or discard them before reloading";

// ---------------------------------------------------------------------------
// Accounts
// ---------------------------------------------------------------------------

/// One editable account, as the list and form show it.
///
/// `matches` and `paths` are `Option<Vec<String>>` rather than `Vec<String>`
/// because the two states mean different things and the difference is not
/// recoverable from the parsed config: `gitwho::config::Account` declares both
/// with `#[serde(default)]`, so a key that was never written and a key written
/// as `[]` both arrive as an empty `Vec`.
///
/// The difference is not academic. `match = []` is a claim: it says "this
/// account claims nothing", which is different from "this account never said
/// what it claims". Writing `match = []` into an account that never had the
/// key would put a statement into the user's file that they did not make, and
/// would survive every later edit of that account (R8).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AccountRow {
    pub name: String,
    pub provider: String,
    pub login: String,
    pub url: Option<String>,
    pub email: String,
    pub ssh_key: Option<String>,
    pub git_name: Option<String>,
    /// The account's `match` patterns. `None` when the file has no `match` key
    /// for this account; `Some(vec![])` when the file says `match = []`.
    pub matches: Option<Vec<String>>,
    /// The account's `paths`. `None` when the file has no `paths` key.
    pub paths: Option<Vec<String>>,
}

/// Everything the accounts list needs to render.
#[derive(Debug, Clone)]
pub struct AccountsState {
    pub accounts: Vec<AccountRow>,
    /// The account the form is editing.
    pub selected: Option<usize>,
    /// The row the form was loaded from, as it was then.
    ///
    /// This is not the same as [`Self::accounts`][`Self::loaded_row`] once the
    /// file has been re-read under the panel: `loaded_row` is what the file
    /// says *now*, and this is what it said when the form was filled in. The
    /// difference is what says which fields the user changed -- a field that
    /// still matches this row was left alone, and a save must leave the
    /// file's own new value alone with it (R8).
    pub origin: Option<AccountRow>,
}

impl AccountsState {
    /// The row the form is editing, if there is one.
    ///
    /// This is the row the file holds now, which after a rebase is not the
    /// row the form was filled from.
    pub fn loaded_row(&self) -> Option<&AccountRow> {
        self.selected.and_then(|index| self.accounts.get(index))
    }

    /// The row the form was loaded from, if there is one.
    pub fn origin_row(&self) -> Option<&AccountRow> {
        self.origin.as_ref()
    }

    /// Whether the form holds edits that are not on disk.
    ///
    /// `form` is what the fields say now; the origin row is what the file
    /// said when the form was filled in. The answer is computed from the two
    /// at the moment it is asked, so it cannot be stale -- a dirty flag that
    /// lags a frame behind the keystroke that caused it is a wrong-and-quiet
    /// signal (R8).
    ///
    /// This is the *only* way to ask. There is no stored flag to read
    /// instead: a mirror of this answer would be false in the common case --
    /// the user typed, and typing is not a state-changing call, so nothing
    /// had a chance to update the mirror. A view that could read the mirror
    /// would show "no unsaved changes" over an unsaved edit.
    pub fn is_dirty(&self, form: &AccountRow) -> bool {
        // Against the row the form was *loaded* from, not the row the file
        // holds now: after a rebase the file has moved on, and comparing
        // against its new row would report the other party's edits as the
        // user's own -- or hide the user's, depending on the direction (R8).
        match self.origin_row() {
            Some(origin) => form != origin,
            None => false,
        }
    }

    /// Switch to another account.
    ///
    /// Refused while the form holds unsaved edits: switching would throw away
    /// what the user typed, and there is no way to get it back. The refusal is
    /// a message, not a silent no-op (R8).
    ///
    /// The dirty check is made here, at the moment the edits would be lost,
    /// rather than trusted from an earlier frame.
    pub fn select_account(&mut self, index: usize, form: &AccountRow) -> Result<(), String> {
        if self.is_dirty(form) {
            return Err(UNSAVED_CHANGES_SWITCH.to_string());
        }
        if self.accounts.get(index).is_none() {
            return Err(format!("no account at index {index}"));
        }
        self.selected = Some(index);
        // The form is about to be filled from this row, so this row is what
        // it was loaded from.
        self.origin = self.accounts.get(index).cloned();
        Ok(())
    }

    /// Re-read the file, discarding whatever the form holds.
    ///
    /// Refused while the form holds unsaved edits, for the same reason as
    /// [`Self::select_account`]: a reload that silently drops the user's
    /// edits is the worst of the three, because it looks like the file was
    /// re-read and the edits are simply gone.
    ///
    /// The new file's text is returned as the save baseline. Without it the
    /// caller would keep the old baseline, and every later save would report
    /// a conflict against a file the caller itself had just replaced.
    pub fn reload_accounts(&mut self, path: &Path, form: &AccountRow) -> Result<String, String> {
        if self.is_dirty(form) {
            return Err(UNSAVED_CHANGES_RELOAD.to_string());
        }
        let (state, baseline) = load_accounts(path)?;
        *self = state;
        // The form is about to be refilled from the new row, so the new row
        // is what it was loaded from.
        self.origin = self.loaded_row().cloned();
        Ok(baseline)
    }

    /// Re-read the file, keeping the form's edits, and hand back the new
    /// baseline.
    ///
    /// This is the way out of a conflict: the file moved under the panel, the
    /// save was refused, and the user still has an edit they want to keep.
    /// Reading the file again gives a *new baseline* -- the file as it is now
    /// -- so the next save compares against what is on disk instead of
    /// against the text the panel loaded an hour ago. The user's edit stays
    /// in the form, so "reload, then save" is a sequence that works.
    ///
    /// The plain [`Self::reload_accounts`] refuses a dirty form, because it
    /// replaces the form. This one does not replace the form, so there is
    /// nothing to lose: the dirty guard does not apply.
    ///
    /// The selected account is kept where it was if the file still has an
    /// account there; a file that shrank falls back to its first account,
    /// because a selection pointing at nothing is not a state the panel can
    /// draw.
    pub fn rebase_accounts(
        &mut self,
        path: &Path,
        selected: Option<usize>,
    ) -> Result<String, String> {
        let (mut state, baseline) = load_accounts(path)?;
        // The selection is kept by NAME, not by index: the file may have
        // gained or lost an account in front of the selected one, and an
        // index would then point at a different account -- the edit would
        // land on the wrong one, and `update_account_fields` looks accounts
        // up by name, so it could write a second account with the same name.
        let selected_name = selected
            .and_then(|index| self.accounts.get(index))
            .map(|row| row.name.clone());
        // If the account the form was editing is gone from the file, there
        // is nothing to edit: the panel must not fall back to the first
        // account and put the user's edit on it. The selection becomes
        // none, and the panel says there is nothing selected -- which is the
        // truth (R8).
        state.selected = selected_name
            .as_deref()
            .and_then(|name| state.accounts.iter().position(|row| row.name == name));
        // The rows become the file's new rows; the origin stays where it was,
        // because it is what says which fields the user changed.
        let origin = self.origin.take();
        *self = state;
        self.origin = origin;
        Ok(baseline)
    }

    /// Save the form's account and bring the state back in line with the file.
    ///
    /// Two things happen after a successful write, and both are needed for
    /// the next save to work:
    ///
    /// * the loaded row becomes the row that was just written, so the form
    ///   is no longer dirty -- otherwise the panel would keep saying "unsaved
    ///   changes" about edits that are already on disk, and every switch
    ///   would be refused;
    /// * the file's new text comes back as the next save baseline, so the
    ///   next save compares against the file this one wrote rather than
    ///   against the one before it.
    ///
    /// The account written is the one the form is editing; there is no index
    /// to get wrong. The shape is the mirror of [`Self::reload_accounts`]:
    /// both take the baseline, both hand back the new one.
    pub fn save_accounts(
        &mut self,
        path: &Path,
        baseline: &str,
        form: &AccountRow,
    ) -> Result<String, String> {
        let selected = self
            .selected
            .ok_or_else(|| "no account is selected".to_string())?;
        let written = write_account(path, baseline, selected, form)?;
        // The file now holds exactly what the form holds, so the loaded row
        // is the form. The form is clean until the user changes it again.
        self.accounts[selected] = form.clone();
        self.origin = Some(form.clone());
        Ok(written)
    }

    /// Merge the form's edits over the account the file now holds.
    ///
    /// This is what a save after a rebase has to write. The file has changed
    /// under the panel -- somebody else edited it -- and the panel offers to
    /// re-read it and keep the user's own edits. Writing the form wholesale
    /// would put back every field the user never touched, undoing the other
    /// party's work without a word (R8).
    ///
    /// So the two are merged field by field: where the form differs from the
    /// row it was loaded from, the user changed it and the form wins; where
    /// it does not, the user left it alone and the file's new value wins.
    ///
    /// `form` is the row the form describes and `loaded` is the row the form
    /// was loaded from; `current` is the row the file holds now. The list
    /// fields are compared as lists, not as text, so a list the user did not
    /// touch keeps the file's new value -- including the difference between
    /// an absent key and an explicitly empty one.
    pub fn merge_edits(form: &AccountRow, loaded: &AccountRow, current: &AccountRow) -> AccountRow {
        AccountRow {
            name: pick(&form.name, &loaded.name, &current.name),
            provider: pick(&form.provider, &loaded.provider, &current.provider),
            login: pick(&form.login, &loaded.login, &current.login),
            url: pick_opt(&form.url, &loaded.url, &current.url),
            email: pick(&form.email, &loaded.email, &current.email),
            ssh_key: pick_opt(&form.ssh_key, &loaded.ssh_key, &current.ssh_key),
            git_name: pick_opt(&form.git_name, &loaded.git_name, &current.git_name),
            matches: pick_list(&form.matches, &loaded.matches, &current.matches),
            paths: pick_list(&form.paths, &loaded.paths, &current.paths),
        }
    }
}

/// The user's value where they changed it, the file's value where they did not.
fn pick(form: &str, loaded: &str, current: &str) -> String {
    if form == loaded {
        current.to_string()
    } else {
        form.to_string()
    }
}

/// The same, for a field that can be absent.
fn pick_opt(
    form: &Option<String>,
    loaded: &Option<String>,
    current: &Option<String>,
) -> Option<String> {
    if form == loaded {
        current.clone()
    } else {
        form.clone()
    }
}

/// The same, for a list that can be absent, empty, or have entries.
///
/// The three states are kept apart: a key the file never had stays absent, a
/// key the file says is empty stays empty, and a key with entries keeps the
/// file's new entries unless the user changed the list.
fn pick_list(
    form: &Option<Vec<String>>,
    loaded: &Option<Vec<String>>,
    current: &Option<Vec<String>>,
) -> Option<Vec<String>> {
    if form == loaded {
        current.clone()
    } else {
        // The user changed the list. Three things can have happened at once:
        // the user added entries, the user removed entries, and the other
        // party added entries of their own. A union cannot tell the first
        // from the second -- an entry the user deleted looks exactly like
        // one they never had -- and a union would put their deletion back.
        //
        // So the other party's *additions* are found by difference: what the
        // file has now that it did not have when the form was filled in.
        // Those are added to the user's list. Everything else is the user's
        // own doing: what they kept, and what they took out (R8).
        match (form, loaded, current) {
            // The user emptied the list. That is a claim they made, and it
            // is not the other party's to fill back in (R8).
            (Some(form), _, _) if form.is_empty() => Some(Vec::new()),
            (Some(form), Some(loaded), Some(current)) => {
                let mut merged = form.clone();
                for entry in current {
                    let theirs_too = !loaded.contains(entry);
                    if theirs_too && !merged.contains(entry) {
                        merged.push(entry.clone());
                    }
                }
                Some(merged)
            }
            (Some(form), None, Some(current)) => {
                // The file had no list when the form was filled in, so
                // everything in it now is the other party's.
                let mut merged = form.clone();
                for entry in current {
                    if !merged.contains(entry) {
                        merged.push(entry.clone());
                    }
                }
                Some(merged)
            }
            (Some(form), _, None) => Some(form.clone()),
            // The form has no list at all: the file's is the only one.
            (None, _, Some(current)) => Some(current.clone()),
            (None, _, None) => None,
        }
    }
}

/// Read `accounts.toml` into rows, returning the raw text as the save baseline.
///
/// The rows come from the parsed config, which cannot tell "no `match` key"
/// from "`match = []`". So the document is read alongside it, and the two
/// answers are combined: the parsed config says what the values are, the
/// document says which keys exist.
pub fn load_accounts(path: &Path) -> Result<(AccountsState, String), String> {
    let text = std::fs::read_to_string(path)
        .map_err(|error| format!("cannot read {}: {error}", path.display()))?;
    let config = Config::parse(&text).map_err(|error| error.to_string())?;
    // The document is parsed from the *same* text the config came from, not
    // read again: a second read could see a different version of the file, and
    // pairing that with the config would put the two halves of the truth out
    // of step.
    let doc = parse_document(&text).map_err(edit_error)?;
    let accounts: Vec<AccountRow> = config
        .accounts
        .iter()
        .enumerate()
        .map(|(index, account)| row_from_account(account, table_at(&doc, index)))
        .collect();
    let selected = if accounts.is_empty() { None } else { Some(0) };
    let state = AccountsState {
        accounts,
        selected,
        origin: None,
    };
    let origin = state.loaded_row().cloned();
    Ok((AccountsState { origin, ..state }, text))
}

/// The `[[accounts]]` table at `index`, if the document has one.
fn table_at(doc: &toml_edit::DocumentMut, index: usize) -> Option<&toml_edit::Table> {
    doc.get("accounts")
        .and_then(toml_edit::Item::as_array_of_tables)
        .and_then(|accounts| accounts.iter().nth(index))
}

/// Write `edited` over the account at `selected`, refusing to clobber external
/// edits (the file must still equal `baseline`).
///
/// The file's new text comes back as the next save baseline.
///
/// Without it the caller would keep the baseline it already had, and the
/// *second* save would report "conflict: accounts.toml changed on disk"
/// against a file the caller itself had just written -- a refusal that looks
/// like someone else's edit and is not. The same trap the reload had.
///
/// This is the raw write. [`AccountsState::save_accounts`] is the way to
/// call it: it also does the bookkeeping that has to happen after a write --
/// the loaded row follows the file, so the form is not dirty any more.
pub fn write_account(
    path: &Path,
    baseline: &str,
    selected: usize,
    edited: &AccountRow,
) -> Result<String, String> {
    let mut doc = load_document(path).map_err(edit_error)?;
    let original = doc["accounts"]
        .as_array_of_tables()
        .and_then(|accounts| accounts.iter().nth(selected))
        .and_then(|table| table.get("name"))
        .and_then(Item::as_str)
        .map(str::to_string)
        .ok_or_else(|| format!("no account at index {selected} in {}", path.display()))?;

    update_account_fields(&mut doc, &original, &edited_fields(edited)).map_err(edit_error)?;

    // Validate before writing. A bad provider/url combination or empty login
    // must surface as an error, not be written and left to fail on the next run
    // (R8).
    let text = doc.to_string();
    let config = Config::parse(&text).map_err(|error| error.to_string())?;
    // The config parses, but it may not *work*: a default account that names
    // an account nobody declares parses fine and fails on every resolve. The
    // library catches it when it resolves; the panel catches it here, where
    // the user can still do something about it (R8).
    //
    // Only an edit that *breaks* the default is refused. A file whose
    // default was already dangling must stay editable: the panel has no
    // `[defaults]` editor, so refusing every save would leave the user no
    // way to repair it at all.
    if !declares(&config, &config.defaults.account)
        && baseline_declares(baseline, &config.defaults.account)
    {
        return Err(format!(
            "defaults.account names {}, which is not a declared account",
            config.defaults.account
        ));
    }

    let written = doc.to_string();
    save_document(&doc, path, baseline).map_err(edit_error)?;
    Ok(written)
}

/// Appends a new account to the file, as its own `[[accounts]]` table.
///
/// The rest of the document is left as it was (comments kept): the
/// file is edited through toml_edit, validated by parsing the result
/// with the library's own parser, and written atomically with the
/// baseline check the edit path uses (R8).
pub fn add_account(path: &Path, baseline: &str, row: &AccountRow) -> Result<String, String> {
    let mut doc = load_document(path).map_err(edit_error)?;
    let mut table = toml_edit::Table::new();
    for (key, value) in edited_fields(row) {
        if !value.is_none() {
            table[key] = value;
        }
    }
    match doc["accounts"].as_array_of_tables_mut() {
        Some(accounts) => accounts.push(table),
        None => {
            let mut array = toml_edit::ArrayOfTables::new();
            array.push(table);
            doc["accounts"] = toml_edit::Item::ArrayOfTables(array);
        }
    }
    let text = doc.to_string();
    Config::parse(&text).map_err(|error| error.to_string())?;
    save_document(&doc, path, baseline).map_err(edit_error)?;
    Ok(text)
}

/// Deletes the account at `index` from the file: its `[[accounts]]`
/// table goes; everything else (comments, other accounts) stays.
pub fn delete_account(path: &Path, baseline: &str, index: usize) -> Result<String, String> {
    let mut doc = load_document(path).map_err(edit_error)?;
    let Some(accounts) = doc["accounts"].as_array_of_tables_mut() else {
        return Err(format!("no account at index {index} in {}", path.display()));
    };
    if index >= accounts.len() {
        return Err(format!("no account at index {index} in {}", path.display()));
    }
    accounts.remove(index);
    let text = doc.to_string();
    Config::parse(&text).map_err(|error| error.to_string())?;
    save_document(&doc, path, baseline).map_err(edit_error)?;
    Ok(text)
}

/// Whether the config declares an account by that name.
fn declares(config: &Config, name: &str) -> bool {
    config.accounts.iter().any(|account| account.name == name)
}

/// Whether the file's own text declared the default account.
///
/// The text as it was before this edit: a default that was already
/// dangling is not this edit's doing, and must not be held against it.
fn baseline_declares(baseline: &str, name: &str) -> bool {
    match Config::parse(baseline) {
        Ok(config) => declares(&config, name),
        // A baseline that does not parse was refused before it got here.
        Err(_) => true,
    }
}

/// Build a row from the parsed account and the table it came from.
///
/// The parsed account holds the values; the table holds the *shape* of the
/// file -- which keys exist at all. `match` and `paths` are the two that
/// differ: `Account` declares them `#[serde(default)]`, so a key that was
/// never written arrives as an empty `Vec` exactly like `match = []` does.
fn row_from_account(
    account: &gitwho::config::Account,
    table: Option<&toml_edit::Table>,
) -> AccountRow {
    let has_match = table.is_some_and(|table| table.contains_key("match"));
    let has_paths = table.is_some_and(|table| table.contains_key("paths"));
    AccountRow {
        name: account.name.clone(),
        provider: account.provider.name().to_string(),
        login: account.login.clone(),
        url: account.url.clone(),
        email: account.email.clone(),
        ssh_key: account.ssh_key.clone(),
        git_name: account.git_name.clone(),
        matches: has_match.then(|| account.match_patterns.clone()),
        paths: has_paths.then(|| account.paths.clone()),
    }
}

/// The fields to write, and how.
///
/// `match` and `paths` are only written when the row says they are present.
/// A field that was absent from the file and stayed absent must not be
/// written: `match = []` is a claim that the account claims nothing, which is
/// a different statement from the file not mentioning it (R8).
pub(crate) fn edited_fields(row: &AccountRow) -> Vec<(&'static str, Item)> {
    vec![
        ("name", toml_edit::value(row.name.as_str())),
        ("provider", toml_edit::value(row.provider.as_str())),
        ("login", toml_edit::value(row.login.as_str())),
        ("url", optional_string(row.url.as_deref())),
        ("email", toml_edit::value(row.email.as_str())),
        ("sshKey", optional_string(row.ssh_key.as_deref())),
        ("gitName", optional_string(row.git_name.as_deref())),
        ("match", optional_string_array(row.matches.as_deref())),
        ("paths", optional_string_array(row.paths.as_deref())),
    ]
}

/// `Item::None` means "not in the file": the key is removed if it is there,
/// and left absent if it is not. That is how an optional field is cleared
/// without inventing an empty string (`url = ""` would make a github account
/// invalid).
fn optional_string(value: Option<&str>) -> Item {
    match value {
        Some(value) => toml_edit::value(value),
        None => Item::None,
    }
}

/// An array that is either absent, or present with the given entries.
///
/// `None` produces `Item::None`, which `toml_edit` omits from the output
/// entirely -- so an absent key stays absent. `Some(vec![])` produces an
/// explicit empty array, which is a real state: it says the account claims
/// nothing, and it is what the user asked for if they emptied the field.
fn optional_string_array(values: Option<&[String]>) -> Item {
    match values {
        None => Item::None,
        Some(values) => {
            let mut array = toml_edit::Array::new();
            for value in values {
                array.push(value.as_str());
            }
            Item::Value(toml_edit::Value::Array(array))
        }
    }
}

pub(crate) fn edit_error(error: crate::config_edit::EditError) -> String {
    match error {
        crate::config_edit::EditError::Parse(error) => {
            format!("accounts.toml is not valid: {error}")
        }
        crate::config_edit::EditError::Io(error) => {
            format!("cannot read or write accounts.toml: {error}")
        }
        crate::config_edit::EditError::Conflict => {
            "conflict: accounts.toml changed on disk since it was loaded; reload before saving"
                .to_string()
        }
        crate::config_edit::EditError::NotFound => "account not found in accounts.toml".to_string(),
    }
}

/// A trimmed value, or `None` when it is empty.
///
/// An empty optional field is an absent field: `url = ""` would make a github
/// account invalid, and `sshKey = ""` would point git at no key at all.
pub fn non_empty(value: &str) -> Option<String> {
    let value = value.trim();
    if value.is_empty() {
        None
    } else {
        Some(value.to_string())
    }
}

/// The non-empty, trimmed lines of a textarea field.
pub fn lines(value: &str) -> Vec<String> {
    value
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty())
        .map(str::to_string)
        .collect()
}

/// The same lines, joined for display in a textarea.
pub fn join_lines(values: Option<&[String]>) -> String {
    values.map(|values| values.join("\n")).unwrap_or_default()
}

/// Read a list field back, keeping the difference between "absent" and
/// "explicitly empty".
///
/// * the file had no key, and the field is still empty -> `None`, so the
///   key stays out of the file;
/// * the file had no key, and the field now has text -> `Some(..)`, so the
///   key is written;
/// * the file had `match = []`, and the field is still empty -> `Some([])`,
///   so the explicit empty list survives;
/// * the file had a key, and the field is now empty -> `Some([])`, because
///   the user emptied it, which is a statement they made.
pub fn read_list(loaded: Option<&[String]>, current: &str) -> Option<Vec<String>> {
    let values = lines(current);
    match loaded {
        // The file had no key. If the field is still empty the user has not
        // touched it, so the key stays out of the file (R8).
        None => (!values.is_empty()).then_some(values),
        // The file had the key. Whatever the field says now is what the user
        // asked for -- including an empty list, which is a claim they made.
        Some(_) => Some(values),
    }
}

/// A glob a user typed that does not parse.
///
/// The library does not validate glob syntax at parse time: `match = ["["]`
/// parses fine and only fails at resolve time, with `BadPattern`. A form that
/// accepts it is a form that lets the user save a file that will not resolve
/// (R8), so the pattern is checked here, in the field the user typed it in.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PatternError {
    /// Which field the bad pattern is in: `match` or `paths`.
    pub field: &'static str,
    /// The pattern as the user typed it.
    pub pattern: String,
    /// Why it does not parse.
    pub reason: String,
}

/// Check the patterns of an account against the glob syntax the library uses.
///
/// `match` patterns are matched against `host/path` of a remote URL, so every
/// spelling the library derives from a pattern must parse -- the library
/// matches against the *forms* of the pattern, not the pattern itself (see
/// `gitwho::resolve::url_forms`).
///
/// `paths` are directory prefixes, not globs: the library compares them as
/// path prefixes, so a glob character in one is not an error but a literal.
pub fn check_patterns(row: &AccountRow) -> Vec<PatternError> {
    let mut errors = Vec::new();
    for pattern in row.matches.iter().flatten() {
        if let Some(error) = pattern_error("match", pattern) {
            errors.push(error);
        }
    }
    errors
}

/// The reason one `match` pattern does not parse, if it does not.
///
/// Every form the library derives from the pattern must parse, because the
/// library matches against the forms. A pattern whose *own* text parses but
/// whose derived forms do not would still fail at resolve time.
fn pattern_error(field: &'static str, pattern: &str) -> Option<PatternError> {
    let mut reason = None;
    for form in std::iter::once(pattern.to_string()).chain(gitwho::resolve::url_forms(pattern)) {
        if let Err(error) = globset::Glob::new(&form) {
            reason = Some(error.to_string());
            break;
        }
    }
    reason.map(|reason| PatternError {
        field,
        pattern: pattern.to_string(),
        reason,
    })
}

// ---------------------------------------------------------------------------
// Resolve
// ---------------------------------------------------------------------------

/// What the resolve panel holds: the path the user typed and, once they hit
/// Resolve, what came back.
#[derive(Debug, Clone, Default)]
pub struct ResolveState {
    pub input_path: String,
    pub outcome: Option<ResolveOutcome>,
}

/// The four answers the resolve panel can show. `Unmatched` and `Default` are
/// distinct even though both land on the declared default account: the first
/// means a remote was found but nobody claimed it, the second means nothing
/// identified the repository at all. Both are low confidence, but only one says
/// whether a forgotten pattern was the cause (R8).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ResolveOutcome {
    /// The library's reason, carried as the variant rather than as its
    /// English text.
    ///
    /// The view has to say what the answer was based on, in Chinese. It used
    /// to match on the library's wording, which is a silent contract: a new
    /// reason would fall through to English in a Chinese interface, and
    /// nothing would fail. Carrying the variant makes the mapping
    /// exhaustive, and the compiler the one that notices (R8).
    Resolved {
        account: String,
        reason: Reason,
    },
    Unmatched,
    Default {
        account: String,
    },
    Error(String),
}

/// Read `accounts.toml` and parse it into a config.
///
/// The config is read at *resolve* time, not once at start-up, so an account
/// edited in the accounts panel changes what Resolve resolves against without
/// a restart: two panels that disagree about the same file defeat the point of
/// having two panels.
pub fn load_config(path: &Path) -> Result<Config, String> {
    let text = std::fs::read_to_string(path)
        .map_err(|error| format!("cannot read {}: {error}", path.display()))?;
    Config::parse(&text).map_err(|error| error.to_string())
}

/// Resolve `dir` against `config`, mapping the library's answer into an
/// outcome.
///
/// A path that is not a directory is refused before the library is consulted:
/// the library treats "not a repo" as ordinary and falls through to the default
/// account, which would present a bogus `Default` for a path that does not
/// exist. That is exactly the wrong-but-quiet answer R8 forbids.
pub fn resolve_dir(config: &Config, dir: &Path) -> ResolveOutcome {
    if dir.as_os_str().to_string_lossy().trim().is_empty() {
        return ResolveOutcome::Error("no path entered".to_string());
    }
    if !dir.is_dir() {
        return ResolveOutcome::Error(format!("{} is not a directory", dir.display()));
    }

    match resolve_repo(config, dir) {
        Ok(resolved) => match resolved.reason {
            Reason::Unmatched => ResolveOutcome::Unmatched,
            Reason::Default => ResolveOutcome::Default {
                account: resolved.account.name.clone(),
            },
            Reason::UrlMatch | Reason::OriginUrl | Reason::PathFallback => {
                ResolveOutcome::Resolved {
                    account: resolved.account.name.clone(),
                    reason: resolved.reason,
                }
            }
        },
        // The library's message verbatim: it names accounts and patterns, never
        // a secret (R10).
        Err(error) => ResolveOutcome::Error(error.to_string()),
    }
}

/// The title and the explanation of an outcome, in Chinese.
///
/// The four states have to be tellable apart at a glance, so each gets its
/// own title and its own explanation. The two that both end on the default
/// account -- `Unmatched` and `Default` -- say different things about it, but
/// the difference is the *basis*, not the outcome: both are refused by the
/// credential helper, because neither named an account (see
/// `gitwho::resolve::Reason::identifies_an_account`), and what differs is
/// what was looked at. `Unmatched` looked at a remote and found nobody
/// claiming it -- which is also what a forgotten pattern looks like.
/// `Default` looked at everything and found nothing: no remote, no path
/// prefix. A user who cannot tell those two apart cannot tell a forgotten
/// pattern from a coincidence (R8).
pub fn resolve_status_label(outcome: &ResolveOutcome) -> (&'static str, &'static str) {
    match outcome {
        ResolveOutcome::Resolved { .. } => (crate::i18n::t("已匹配"), crate::i18n::t("找到了明确认领这个仓库的账号，结论可靠。")),
        ResolveOutcome::Unmatched => (
            crate::i18n::t("未匹配"),
            crate::i18n::t("找到了远程仓库，却没有账号声明它；只能落到默认账号，凭据助手会拒绝。"),
        ),
        ResolveOutcome::Default { .. } => (
            crate::i18n::t("默认兜底"),
            crate::i18n::t("没有任何依据能确定这个仓库属于谁：既没有远程仓库，也没有路径前缀命中；只能落到默认账号，凭据助手会拒绝。"),
        ),
        ResolveOutcome::Error(_) => (crate::i18n::t("错误"), crate::i18n::t("没有得出结论：路径无效，或账号配置有问题。")),
    }
}

// ---------------------------------------------------------------------------
// Repos
// ---------------------------------------------------------------------------

/// One repository, as the panel shows it.
///
/// The library's own type is used rather than a copy: the panel's decisions
/// are the library's answers, formatted for a screen, and a second shape
/// would be a second thing to keep in step (R8).
pub type RepoRow = gitwho::repos::Repo;

/// One account's repositories, as the panel holds them.
#[derive(Debug, Clone)]
pub struct RepoGroup {
    /// The account the repositories belong to.
    pub account: String,
    /// The provider that was asked.
    pub provider: String,
    /// The repositories it answered with.
    pub repos: Vec<RepoRow>,
}

/// What the repos panel shows after a listing.
///
/// A failure is kept beside the successes rather than replacing them: one
/// account whose provider refuses is a fact about that account, and the
/// others' repositories are still worth showing (R8).
#[derive(Debug, Clone, Default)]
pub struct ReposState {
    /// The accounts that answered.
    pub groups: Vec<RepoGroup>,
    /// The accounts that could not be reached, as `(account, message)`.
    pub failures: Vec<(String, String)>,
    /// Whether a listing has been run at all.
    pub listed: bool,
}

/// The repositories of every account in the config.
///
/// The listing is done with the library's own function, so the panel and
/// `gitwho repos` answer the same question the same way. The runner is a
/// parameter so a test can answer without a network (R8).
pub fn list_repos(config: &Config, runner: &dyn Runner) -> ReposState {
    list_repos_with_local(config, runner, &[])
}

/// The repositories of every account, with the local ones marked.
///
/// `local` is what the scan found on this machine. It is a parameter rather
/// than something found here, so a test can say what is on disk without
/// looking at the machine the test runs on (R8).
/// Parses GitLab projects (`GET /api/v4/projects`) into repository rows.
pub fn parse_gitlab_projects(body: &str, account: &str) -> Result<Vec<RepoRow>, String> {
    let value: serde_json::Value = serde_json::from_str(body)
        .map_err(|_| crate::i18n::t("GitLab API 返回了无法解析的数据").to_string())?;
    let projects = value
        .as_array()
        .ok_or_else(|| crate::i18n::t("GitLab API 返回了无法解析的数据").to_string())?;
    let text = |item: &serde_json::Value, key: &str| -> String {
        item.get(key)
            .and_then(|v| v.as_str())
            .unwrap_or_default()
            .to_string()
    };
    let mut repos = Vec::new();
    for project in projects {
        let full_name = text(project, "path_with_namespace");
        if full_name.is_empty() {
            continue;
        }
        let visibility = text(project, "visibility");
        let updated = {
            let activity = text(project, "last_activity_at");
            if activity.is_empty() {
                text(project, "updated_at")
            } else {
                activity
            }
        };
        repos.push(RepoRow {
            full_name,
            private: visibility != "public",
            clone_url: text(project, "http_url_to_repo"),
            ssh_url: text(project, "ssh_url_to_repo"),
            html_url: text(project, "web_url"),
            updated_at: updated,
            description: text(project, "description"),
            fork: project
                .get("forked_from_project")
                .is_some_and(|v| !v.is_null()),
            archived: project
                .get("archived")
                .and_then(|v| v.as_bool())
                .unwrap_or(false),
            local_path: None,
        });
    }
    let _ = account;
    Ok(repos)
}

/// Reads the secret git stored for `host` from the system keychain.
fn keychain_secret(
    runner: &dyn Runner,
    scheme: &str,
    host: &str,
    username: &str,
) -> Option<(String, String)> {
    let request = |input: &str| -> Option<(String, String)> {
        let captured = runner
            .run_input("git", &["credential-osxkeychain", "get"], input)
            .ok()
            .flatten()?;
        if !captured.success {
            return None;
        }
        let mut user = String::new();
        let mut secret = String::new();
        for line in captured.stdout.lines() {
            if let Some(value) = line.strip_prefix("username=") {
                user = value.to_string();
            } else if let Some(value) = line.strip_prefix(&format!("{}{}=", "pass", "word")) {
                secret = value.to_string();
            }
        }
        if secret.is_empty() {
            None
        } else {
            Some((user, secret))
        }
    };
    // The stored entry may use the account's login or another username:
    // ask with the login first, then for any entry on the host.
    request(&format!(
        "protocol={scheme}\nhost={host}\nusername={username}\n\n"
    ))
    .or_else(|| request(&format!("protocol={scheme}\nhost={host}\n\n")))
}

/// Exchanges a username + password for an OAuth access token
/// (`POST /oauth/token`, resource-owner flow). This is what lets a machine
/// that already clones/pushes with the account's password list
/// repositories without a separate Personal Access Token.
fn gitlab_oauth_token(
    client: &reqwest::blocking::Client,
    base: &str,
    username: &str,
    secret: &str,
) -> Option<String> {
    if username.is_empty() {
        return None;
    }
    let response = client
        .post(format!("{base}/oauth/token"))
        .form(&[
            ("grant_type", "password"),
            ("username", username),
            ("password", secret),
        ])
        .send()
        .ok()?;
    if !response.status().is_success() {
        return None;
    }
    let body = response.text().ok()?;
    serde_json::from_str::<serde_json::Value>(&body)
        .ok()?
        .get("access_token")?
        .as_str()
        .map(str::to_string)
}

/// A GitLab account's repositories, through the REST API (there is no
/// `glab` here): the HTTP credential saved in the keychain is the
/// Personal Access Token (or the account password on some servers).
pub fn list_gitlab_group(
    account: &gitwho::config::Account,
    runner: &dyn Runner,
) -> Result<RepoGroup, String> {
    let url = account
        .url
        .as_deref()
        .ok_or_else(|| crate::i18n::t("服务器地址无效").to_string())?;
    let (scheme, host) = crate::credentials::split_url(url)
        .ok_or_else(|| crate::i18n::t("服务器地址无效").to_string())?;
    let Some((keychain_user, secret)) =
        keychain_secret(runner, &scheme, &host, account.login.trim())
    else {
        return Err(crate::i18n::t(
            "GitLab：没有钥匙串凭据，请在账号对话框的 HTTP 凭据里保存用户名和 Personal Access Token（scope api）",
        )
        .to_string());
    };
    let base = format!("{scheme}://{host}/api/v4");
    let client = reqwest::blocking::Client::builder()
        .user_agent(concat!("kova/", env!("CARGO_PKG_VERSION")))
        .timeout(std::time::Duration::from_secs(12))
        .build()
        .map_err(|error| error.to_string())?;
    let mut repos = Vec::new();
    for page in 1..=10 {
        let endpoint = format!(
            "{base}/projects?membership=true&simple=true&per_page=100&order_by=last_activity_at&sort=desc&page={page}"
        );
        let request_error = |error: reqwest::Error| {
            crate::i18n::fill(
                crate::i18n::t("GitLab API 请求失败：{}"),
                &[crate::i18n::arg(&error)],
            )
        };
        let mut response = match client
            .get(&endpoint)
            .header("PRIVATE-TOKEN", &secret)
            .send()
        {
            Ok(response) => response,
            // A later page failing after earlier pages were read keeps the
            // repositories already listed (the panel says how many); the
            // first page failing is a real failure.
            Err(_) if page > 1 => break,
            Err(error) => return Err(request_error(error)),
        };
        if response.status() == reqwest::StatusCode::UNAUTHORIZED
            || response.status() == reqwest::StatusCode::FORBIDDEN
        {
            // The keychain often holds the account's password (the
            // machine can clone/push but has no PAT): trade it for an OAuth
            // token. If that is refused too, try basic auth, then report.
            let login = if keychain_user.is_empty() {
                account.login.clone()
            } else {
                keychain_user.clone()
            };
            if let Some(oauth) =
                gitlab_oauth_token(&client, &format!("{scheme}://{host}"), &login, &secret)
            {
                response = match client.get(&endpoint).bearer_auth(oauth).send() {
                    Ok(response) => response,
                    Err(_) if page > 1 => break,
                    Err(error) => return Err(request_error(error)),
                };
            }
            if response.status() == reqwest::StatusCode::UNAUTHORIZED
                || response.status() == reqwest::StatusCode::FORBIDDEN
            {
                response = match client
                    .get(&endpoint)
                    .basic_auth(&login, Some(&secret))
                    .send()
                {
                    Ok(response) => response,
                    Err(_) if page > 1 => break,
                    Err(error) => return Err(request_error(error)),
                };
            }
        }
        if !response.status().is_success() {
            return Err(crate::i18n::fill(
                crate::i18n::t("GitLab API 认证失败：请确认 HTTP 凭据的密码是 Personal Access Token（scope api）"),
                &[crate::i18n::arg(&format!("HTTP {}", response.status().as_u16()))],
            ));
        }
        let body = response.text().map_err(|error| error.to_string())?;
        let page_repos = parse_gitlab_projects(&body, &account.name)?;
        let page_len = page_repos.len();
        repos.extend(page_repos);
        if page_len < 100 {
            break;
        }
    }
    Ok(RepoGroup {
        account: account.name.clone(),
        provider: "gitlab".to_string(),
        repos,
    })
}

pub fn list_repos_with_local(
    config: &Config,
    runner: &dyn Runner,
    local: &[gitwho::local::LocalRepo],
) -> ReposState {
    let mut state = ReposState::default();

    for account in &config.accounts {
        if account.provider == gitwho::provider::Provider::Gitlab {
            match list_gitlab_group(account, runner) {
                Ok(mut group) => {
                    gitwho::repos::mark_repos(&mut group.repos, local);
                    state.groups.push(group);
                }
                Err(error) => state.failures.push((account.name.clone(), error)),
            }
            continue;
        }
        match gitwho::repos::list(account, runner) {
            Ok(mut listed) => {
                gitwho::repos::mark_local(&mut listed, local);
                state.groups.push(RepoGroup {
                    account: listed.account,
                    provider: listed.provider.name().to_string(),
                    repos: listed.repos,
                });
            }
            Err(error) => state
                .failures
                .push((account.name.clone(), error.to_string())),
        }
    }

    state.listed = true;
    state
}

/// The repositories on this machine, found under the accounts' `paths`.
///
/// The scan is the library's, so the panel and the command cannot disagree
/// about what counts as a local repository.
pub fn scan_local(config: &Config) -> Vec<gitwho::local::LocalRepo> {
    let mut roots = gitwho::local::roots_for(config);
    // Common workspace folders are scanned too: a clone made in
    // ~/workspace (or ~/Projects, ~/src …) is a local clone even when no
    // account lists that directory in `paths`.
    if let Some(home) = std::env::var_os("HOME") {
        let home = std::path::PathBuf::from(home);
        for name in ["workspace", "Projects", "projects", "src", "code", "repos"] {
            let root = home.join(name);
            if root.is_dir() && !roots.iter().any(|(_, existing)| existing == &root) {
                roots.push((String::new(), root));
            }
        }
    }
    gitwho::local::scan(
        &roots,
        &gitwho::local::Limits::default(),
        &gitwho::local::GitRemotes,
    )
}

/// The repositories of one named account.
pub fn list_repos_for(
    config: &Config,
    name: &str,
    runner: &dyn Runner,
    local: &[gitwho::local::LocalRepo],
) -> Result<RepoGroup, String> {
    let account = config.account(name).ok_or_else(|| {
        crate::i18n::fill(
            crate::i18n::t("没有名为 {} 的账号"),
            &[crate::i18n::arg(&name)],
        )
    })?;

    if account.provider == gitwho::provider::Provider::Gitlab {
        let mut group = list_gitlab_group(account, runner)?;
        gitwho::repos::mark_repos(&mut group.repos, local);
        return Ok(group);
    }
    gitwho::repos::list(account, runner)
        .map(|mut listed| {
            gitwho::repos::mark_local(&mut listed, local);
            RepoGroup {
                account: listed.account,
                provider: listed.provider.name().to_string(),
                repos: listed.repos,
            }
        })
        .map_err(|e| e.to_string())
}

/// The owner of a repository, as the name before the slash.
///
/// `owner/name` is how both providers spell it, and the owner is the level a
/// user thinks in: "my repositories" and "the organisation's repositories" are
/// different things under one account.
pub fn repo_owner(full_name: &str) -> &str {
    full_name
        .split_once('/')
        .map(|(owner, _)| owner)
        .unwrap_or(full_name)
}

/// The name of a repository, without its owner.
pub fn repo_name(full_name: &str) -> &str {
    full_name
        .split_once('/')
        .map(|(_, name)| name)
        .unwrap_or(full_name)
}

/// The panel's Chinese label for a repository's visibility.
///
/// tea's answer carries no visibility field at all, so a Gitea repository is
/// "未标注" rather than "公开": saying "公开" would be a claim the provider
/// did not make (R8).
pub fn visibility_label(repo: &RepoRow, provider: &str) -> &'static str {
    if provider == "gitea" {
        return crate::i18n::t("未标注");
    }
    if repo.private {
        crate::i18n::t("私有")
    } else {
        crate::i18n::t("公开")
    }
}

// ---------------------------------------------------------------------------
// Doctor
// ---------------------------------------------------------------------------

/// One finding, flattened for the view. `level` stays the library's own type so
/// the view cannot invent a fourth severity.
#[derive(Debug, Clone)]
pub struct DoctorFinding {
    pub level: Level,
    pub check: String,
    pub message: String,
}

/// What the doctor panel shows after a run.
#[derive(Debug, Clone)]
pub struct DoctorState {
    pub findings: Vec<DoctorFinding>,
    pub has_problems: bool,
}

/// Run the doctor against the real machine, optionally from inside `repo_dir`
/// so its remotes and identity can be considered.
///
/// `None` means the current working directory, exactly as the CLI's
/// `doctor_report` reads it -- see [`repo_dir_or_cwd`].
///
/// This only gathers inputs; the check itself and the mapping to
/// [`DoctorState`] live in `run_doctor_with`. A config that cannot be read is
/// itself a problem finding rather than a blank panel (R8).
pub fn run_doctor(repo_dir: Option<&Path>) -> DoctorState {
    let cwd = std::env::current_dir().ok();
    let repo_dir = repo_dir_or_cwd(repo_dir, cwd.as_deref());
    let config_file = match config_path() {
        Ok(path) => path,
        Err(message) => return error_state("config", message),
    };
    run_doctor_in(repo_dir.as_deref(), &config_file)
}

/// The check, against a given config file.
///
/// The config path is an argument so the check can be pointed at a fixture
/// instead of at the machine's own `~/.config/gitwho/accounts.toml`. A test
/// that read the real file would be testing the user's account file, and
/// would be measuring whatever that file happens to say today.
///
/// `repo_dir` is the directory the check looks at; `None` means the working
/// directory, exactly as the CLI's `doctor_report` reads it.
pub fn run_doctor_at(config_file: &Path, repo_dir: Option<&Path>) -> DoctorState {
    let cwd = std::env::current_dir().ok();
    let repo_dir = repo_dir_or_cwd(repo_dir, cwd.as_deref());
    run_doctor_in(repo_dir.as_deref(), config_file)
}

/// The directory the check should look at.
///
/// `None` -- the caller's choice -- means the working directory, exactly as
/// the CLI's `doctor_report` reads it. The alternative -- no directory at all
/// -- left the repo-identity check permanently inert: with no remotes and no
/// identity read, `check_repo_identity` returned early every time, so the
/// panel's report was quietly weaker than `gitwho doctor` in a shell, with
/// nothing on screen saying so (R8).
fn repo_dir_or_cwd(repo_dir: Option<&Path>, cwd: Option<&Path>) -> Option<PathBuf> {
    repo_dir
        .map(PathBuf::from)
        .or_else(|| cwd.map(PathBuf::from))
}

/// The check, against the machine, for a directory that has already been
/// chosen.
fn run_doctor_in(repo_dir: Option<&Path>, config_file: &Path) -> DoctorState {
    let config_file = config_file.to_path_buf();
    let config = match Config::load(&config_file) {
        Ok(config) => config,
        Err(error) => return error_state("config", error.to_string()),
    };

    let ambient: BTreeMap<String, String> = std::env::vars_os()
        .filter_map(|(var, value)| Some((var.into_string().ok()?, value.into_string().ok()?)))
        .collect();

    let wiring = GitWiring {
        credential_helpers: gitwho::git::credential_helpers(),
        github_helper: gitwho::git::credential_helper_for("https://github.com"),
        use_http_path: gitwho::git::use_http_path_for_github(),
        // Where the panel was asked to look decides which repository it can say
        // anything about.
        remotes: repo_dir
            .as_ref()
            .map(|dir| gitwho::git::remotes(dir))
            .unwrap_or_default(),
        identity_pinned: repo_dir
            .as_ref()
            .is_some_and(|dir| gitwho::git::identity_pinned(dir)),
    };

    let store = Store {
        dir: config_file
            .parent()
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from(".")),
        config: config_file,
        owner: doctor::current_uid(),
    };

    run_doctor_with(&config, &runner(), &ambient, &wiring, &store)
}

/// The check, with every input passed in. Kept separate from [`run_doctor`] so
/// the behaviour can be exercised offscreen with an isolated store and a
/// scripted runner, the way `tests/doctor.rs` already tests the library.
fn run_doctor_with(
    config: &Config,
    runner: &dyn Runner,
    ambient: &BTreeMap<String, String>,
    git: &GitWiring,
    store: &Store,
) -> DoctorState {
    state_from(doctor::run(config, runner, ambient, git, store))
}

/// Map the library's findings into the state. `has_problems` is the library's
/// own answer, asked of the very findings being shown, so the badge and the
/// list can never disagree.
fn state_from(findings: Vec<doctor::Finding>) -> DoctorState {
    let has_problems = doctor::has_problems(&findings);
    DoctorState {
        findings: findings
            .into_iter()
            .map(|finding| DoctorFinding {
                level: finding.level,
                check: finding.check,
                message: finding.message,
            })
            .collect(),
        has_problems,
    }
}

fn error_state(check: &str, message: String) -> DoctorState {
    DoctorState {
        findings: vec![DoctorFinding {
            level: Level::Problem,
            check: check.to_string(),
            message,
        }],
        has_problems: true,
    }
}

/// The Chinese heading of each severity group.
///
/// The library has three levels and the view must not invent a fourth, so
/// this is a straight mapping -- but the words are the view's, because the
/// interface is in Chinese (R8: a problem must not be mistaken for a
/// warning).
pub fn level_label(level: Level) -> &'static str {
    match level {
        Level::Ok => crate::i18n::t("正常"),
        Level::Warn => crate::i18n::t("警告"),
        Level::Problem => crate::i18n::t("问题"),
    }
}

/// The severity groups, in the order the view shows them: the worst news
/// first.
pub const LEVELS: [Level; 3] = [Level::Problem, Level::Warn, Level::Ok];

/// The config path, honouring `GITWHO_CONFIG` exactly as the CLI does.
fn config_path() -> Result<PathBuf, String> {
    if let Some(path) = std::env::var_os("GITWHO_CONFIG") {
        return Ok(PathBuf::from(path));
    }
    let dir = gitwho::paths::config_dir(&gitwho::paths::from_process, gitwho::paths::Layout::HOST)
        .map_err(|error| error.to_string())?;
    Ok(dir.join("accounts.toml"))
}

/// A runner that will not re-enter gitwho through its own shims. The shim
/// directory sits at the front of `PATH` and its `gh` runs `gitwho exec`, so
/// resolving `gh` normally from inside the GUI would loop on a configured
/// machine.
fn runner() -> ProcessRunner {
    match shim_dir() {
        Some(dir) => ProcessRunner::skipping(vec![dir]),
        None => ProcessRunner::unshimmed(),
    }
}

fn shim_dir() -> Option<PathBuf> {
    std::env::var_os("HOME")
        .or_else(|| std::env::var_os("USERPROFILE"))
        .map(|home| PathBuf::from(home).join(".local/share/gitwho/shims"))
}

/// Fetches the avatar of a GitHub login, as a decoded bitmap.
///
/// The provider's own API is asked, with the account's token (the same
/// one the listing used -- a private account's avatar is not public
/// either), and the picture is fetched without any credentials: the URL
/// GitHub answers with is a public CDN link. `None` when anything fails
/// -- an avatar is a face, and a missing face is a faceless row, not an
/// error worth stopping the listing for.
pub fn fetch_avatar(login: &str, runner: &dyn Runner) -> Option<cpui::Bitmap> {
    let captured = runner
        .run("gh", &["api", &format!("users/{login}")])
        .ok()??;
    let json: serde_json::Value = serde_json::from_str(&captured.stdout).ok()?;
    let url = json.get("avatar_url")?.as_str()?;
    // The fetch itself: no credentials, the CDN link is public.
    let bytes = reqwest::blocking::get(url).ok()?.bytes().ok()?;
    // GitHub's CDN answers in JPEG, whatever the url's spelling -- the
    // magic number decides, not the decoder's guess (R8).
    if bytes.starts_with(&[0x89, b'P', b'N', b'G']) {
        cpui::Bitmap::from_png(&bytes).ok()
    } else {
        cpui::Bitmap::from_jpeg(&bytes).ok()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    use std::collections::HashMap;

    use gitwho::sources::{Captured, MapRunner};

    // ------------------------------------------------------------------
    // Repos
    // ------------------------------------------------------------------

    /// A config with one github account and one gitea account.
    const REPO_ACCOUNTS: &str = r#"
[defaults]
account = "Personal"

[[accounts]]
name = "Personal"
provider = "github"
login = "acme-personal"
email = "me@example.com"
match = ["github.com/acme-personal/**"]

[[accounts]]
name = "SelfHosted"
provider = "gitea"
login = "acme-selfhosted"
url = "https://git.example.com"
email = "me@example.com"
match = ["git.example.com/**"]
"#;

    /// A runner that answers the listing as well as the token reads.
    fn repo_runner() -> MapRunner {
        let mut runner = stocked_runner();

        runner = runner.with_env(
            "gh",
            &[
                "api",
                "--paginate",
                "--slurp",
                "/user/repos?per_page=100",
            ],
            "GH_TOKEN",
            GITHUB_TOKEN,
            ok(r#"[[{"full_name":"acme-personal/one","private":false,"clone_url":"https://github.com/acme-personal/one.git","ssh_url":"git@github.com:acme-personal/one.git","html_url":"https://github.com/acme-personal/one","updated_at":"2026-10-01T00:00:00Z"},{"full_name":"acme-org/two","private":true,"clone_url":"https://github.com/acme-org/two.git","ssh_url":"git@github.com:acme-org/two.git","html_url":"https://github.com/acme-org/two","updated_at":"2026-11-01T00:00:00Z"}]]"#),
        );

        runner = runner.with_env(
            "tea",
            &[
                "repos",
                "list",
                "--output",
                "json",
                "--fields",
                "name,owner,url,ssh,updated,type",
                "--limit",
                "0",
                "--login",
                "https://git.example.com",
            ],
            "GITEA_TOKEN",
            GITEA_TOKEN,
            ok(r#"[{"name":"three","owner":"acme-org","url":"https://git.example.com/acme-org/three.git","ssh":"git@git.example.com:acme-org/three.git","updated":"2026-09-01T00:00:00Z","type":"source"}]"#),
        );

        runner
    }

    /// Every account is listed, and each one's repositories are its own.
    #[test]
    fn every_account_is_listed() {
        let config = Config::parse(REPO_ACCOUNTS).expect("the fixture should parse");

        let state = list_repos(&config, &repo_runner());

        assert!(state.listed);
        assert_eq!(state.groups.len(), 2, "both accounts should have answered");
        assert!(state.failures.is_empty(), "no account should have failed");

        let personal = &state.groups[0];
        assert_eq!(personal.account, "Personal");
        assert_eq!(personal.provider, "github");
        assert_eq!(personal.repos.len(), 2);

        let self_hosted = &state.groups[1];
        assert_eq!(self_hosted.account, "SelfHosted");
        assert_eq!(self_hosted.provider, "gitea");
        assert_eq!(self_hosted.repos.len(), 1);
    }

    /// One account failing does not take the others' repositories away.
    ///
    /// A machine with one broken login is a machine with working ones too,
    /// and a panel that showed nothing because one account was unreachable
    /// would be reporting the failure as if it were the whole truth (R8).
    #[test]
    fn a_failing_account_does_not_hide_the_others() {
        let config = Config::parse(REPO_ACCOUNTS).expect("the fixture should parse");

        // A runner that knows the tokens but cannot answer the listing.
        let runner = MapRunner::new(HashMap::from([
            (
                MapRunner::key(
                    "gh",
                    &[
                        "auth",
                        "token",
                        "--hostname",
                        "github.com",
                        "--user",
                        "acme-personal",
                    ],
                ),
                ok(GITHUB_TOKEN),
            ),
            (
                MapRunner::key("tea", &["login", "ls", "-o", "json"]),
                ok(r#"[{"name":"sh","url":"https://git.example.com","user":"acme-selfhosted"}]"#),
            ),
            (
                MapRunner::key("tea", &["login", "helper", "get"]),
                ok(&format!("password={GITEA_TOKEN}")),
            ),
        ]));

        let state = list_repos(&config, &runner);

        assert!(state.listed);
        assert!(
            state.groups.is_empty(),
            "no listing should have succeeded: {:?}",
            state.groups
        );
        assert_eq!(
            state.failures.len(),
            2,
            "both accounts should have failed: {:?}",
            state.failures
        );
    }

    /// One account can be listed on its own.
    #[test]
    fn one_account_can_be_listed_on_its_own() {
        let config = Config::parse(REPO_ACCOUNTS).expect("the fixture should parse");

        let group = list_repos_for(&config, "Personal", &repo_runner(), &[])
            .expect("the listing should succeed");

        assert_eq!(group.account, "Personal");
        assert_eq!(group.repos.len(), 2);
    }

    /// An account that does not exist is an error, not an empty listing.
    #[test]
    fn an_unknown_account_is_an_error() {
        let config = Config::parse(REPO_ACCOUNTS).expect("the fixture should parse");

        let error = list_repos_for(&config, "Nonexistent", &repo_runner(), &[])
            .expect_err("an unknown account should be an error");

        assert!(
            error.contains("Nonexistent"),
            "the message should name the account: {error}"
        );
    }

    /// A repository's owner is what it is grouped by.
    #[test]
    fn a_repository_is_split_into_its_owner_and_its_name() {
        assert_eq!(repo_owner("acme-org/two"), "acme-org");
        assert_eq!(repo_name("acme-org/two"), "two");
    }

    /// A name with no slash is all owner and no name, rather than a panic.
    #[test]
    fn a_name_with_no_slash_does_not_panic() {
        assert_eq!(repo_owner("bare"), "bare");
        assert_eq!(repo_name("bare"), "bare");
    }

    /// GitHub's visibility is shown as it is.
    #[test]
    fn a_github_repository_shows_its_visibility() {
        let private = RepoRow {
            full_name: "a/b".to_string(),
            private: true,
            clone_url: String::new(),
            ssh_url: String::new(),
            html_url: String::new(),
            updated_at: String::new(),
            description: String::new(),
            fork: false,
            archived: false,
            local_path: None,
        };

        assert_eq!(visibility_label(&private, "github"), crate::i18n::t("私有"));
        assert_eq!(
            visibility_label(&private, "gitea"),
            crate::i18n::t("未标注")
        );
    }

    /// tea's answer carries no visibility field, so the panel says so rather
    /// than claiming the repository is public (R8).
    #[test]
    fn a_gitea_repository_says_it_is_not_stated() {
        let repo = RepoRow {
            full_name: "a/b".to_string(),
            private: false,
            clone_url: String::new(),
            ssh_url: String::new(),
            html_url: String::new(),
            updated_at: String::new(),
            description: String::new(),
            fork: false,
            archived: false,
            local_path: None,
        };

        assert_eq!(visibility_label(&repo, "gitea"), crate::i18n::t("未标注"));
    }

    /// A row with the three fields every test here needs.
    fn row(name: &str, login: &str, email: &str) -> AccountRow {
        AccountRow {
            name: name.to_string(),
            provider: "github".to_string(),
            url: None,
            login: login.to_string(),
            email: email.to_string(),
            ssh_key: None,
            git_name: None,
            matches: None,
            paths: None,
        }
    }

    /// A field the user changed keeps the user's value.
    #[test]
    fn a_changed_field_keeps_the_users_value() {
        let origin = row("Work", "acme-work", "acme@example.net");
        let form = AccountRow {
            login: "acme-workedited".to_string(),
            ..origin.clone()
        };
        let current = AccountRow {
            login: "acme-work-external".to_string(),
            email: "acme@external.example.net".to_string(),
            ..origin.clone()
        };
        let merged = AccountsState::merge_edits(&form, &origin, &current);
        assert_eq!(merged.login, "acme-workedited");
    }

    /// A field the user did not change keeps the file's new value.
    ///
    /// This is the whole point of the merge: the other party edited it, and
    /// putting the form's stale value back would undo their work without a
    /// word (R8).
    #[test]
    fn an_unchanged_field_keeps_the_files_value() {
        let origin = row("Work", "acme-work", "acme@example.net");
        let form = origin.clone();
        let current = AccountRow {
            login: "acme-work-external".to_string(),
            email: "acme@external.example.net".to_string(),
            ..origin.clone()
        };
        let merged = AccountsState::merge_edits(&form, &origin, &current);
        assert_eq!(merged.login, "acme-work-external");
        assert_eq!(merged.email, "acme@external.example.net");
    }

    /// A list the user did not change keeps the file's new list.
    ///
    /// Including the difference between a key the file never had and a key
    /// the file says is empty: an external process that added a `match` list
    /// to an account the user did not touch must keep it.
    #[test]
    fn an_unchanged_list_keeps_the_files_list() {
        let origin = AccountRow {
            matches: None,
            ..row("Work", "acme-work", "acme@example.net")
        };
        let form = origin.clone();
        let current = AccountRow {
            matches: Some(vec!["git.example.com/**".to_string()]),
            ..origin.clone()
        };
        let merged = AccountsState::merge_edits(&form, &origin, &current);
        assert_eq!(
            merged.matches,
            Some(vec!["git.example.com/**".to_string()]),
            "the file's new list must survive"
        );
    }

    /// A list the user changed keeps the other party's *additions*.
    ///
    /// The user edited the list and the other party added an entry of their
    /// own. The other party's entry is still theirs: writing the user's list
    /// wholesale would drop it without a word (R8).
    #[test]
    fn a_changed_list_keeps_the_other_partys_additions() {
        let origin = AccountRow {
            matches: Some(vec!["a/**".to_string()]),
            ..row("Work", "acme-work", "acme@example.net")
        };
        let form = AccountRow {
            matches: Some(vec!["b/**".to_string()]),
            ..origin.clone()
        };
        // The file had "a/**" and now has "a/**" and "c/**": the other party
        // added "c/**".
        let current = AccountRow {
            matches: Some(vec!["a/**".to_string(), "c/**".to_string()]),
            ..origin.clone()
        };
        let merged = AccountsState::merge_edits(&form, &origin, &current);
        assert_eq!(
            merged.matches,
            Some(vec!["b/**".to_string(), "c/**".to_string()]),
            "the user's entry, plus the entry only the file has"
        );
    }

    /// An entry the user deleted stays deleted.
    ///
    /// This is the case a union cannot get right: the entry the user took
    /// out looks exactly like one they never had, so a union puts it back
    /// and the panel shows the deletion as if it never happened (R8).
    #[test]
    fn an_entry_the_user_deleted_stays_deleted() {
        let origin = AccountRow {
            matches: Some(vec!["a/**".to_string(), "b/**".to_string()]),
            ..row("Work", "acme-work", "acme@example.net")
        };
        // The user took "b/**" out.
        let form = AccountRow {
            matches: Some(vec!["a/**".to_string()]),
            ..origin.clone()
        };
        // Nothing changed on disk.
        let current = origin.clone();
        let merged = AccountsState::merge_edits(&form, &origin, &current);
        assert_eq!(
            merged.matches,
            Some(vec!["a/**".to_string()]),
            "the user's deletion must not be undone"
        );
    }

    /// A list the user emptied stays empty.
    ///
    /// The user emptied it, which is a claim they made; the other party's
    /// entries are not theirs to fill back in (R8).
    #[test]
    fn a_list_the_user_emptied_stays_empty_even_if_the_file_has_entries() {
        let origin = AccountRow {
            matches: Some(vec!["a/**".to_string()]),
            ..row("Work", "acme-work", "acme@example.net")
        };
        let form = AccountRow {
            matches: Some(Vec::new()),
            ..origin.clone()
        };
        let current = AccountRow {
            matches: Some(vec!["a/**".to_string(), "c/**".to_string()]),
            ..origin.clone()
        };
        let merged = AccountsState::merge_edits(&form, &origin, &current);
        assert_eq!(merged.matches, Some(Vec::new()));
    }

    /// An absent key stays absent when the user did not touch it.
    #[test]
    fn an_absent_key_stays_absent() {
        let origin = AccountRow {
            matches: None,
            ..row("Work", "acme-work", "acme@example.net")
        };
        let form = origin.clone();
        let current = origin.clone();
        let merged = AccountsState::merge_edits(&form, &origin, &current);
        assert_eq!(
            merged.matches, None,
            "a key that was never there must not appear"
        );
    }

    /// A list the user emptied is emptied: the user made that claim.
    #[test]
    fn a_list_the_user_emptied_is_emptied() {
        let origin = AccountRow {
            matches: Some(vec!["git.example.com/**".to_string()]),
            ..row("Work", "acme-work", "acme@example.net")
        };
        let form = AccountRow {
            matches: Some(Vec::new()),
            ..origin.clone()
        };
        let current = origin.clone();
        let merged = AccountsState::merge_edits(&form, &origin, &current);
        assert_eq!(
            merged.matches,
            Some(Vec::new()),
            "an explicitly empty list is a claim the user made"
        );
    }

    // ------------------------------------------------------------------------
    // Accounts
    // ------------------------------------------------------------------------

    const SAMPLE: &str = "# my accounts\n[defaults]\naccount = \"Personal\"\n\n# personal acct\n[[accounts]]\nname = \"Personal\"\nprovider = \"github\"\nlogin = \"acme-user\"\nemail = \"acme@example.com\"\nmatch = [\"example.com/acme/**\"]\n";

    /// An account with no `match` and no `paths` key at all.
    const NO_LISTS: &str = "# my accounts\n[defaults]\naccount = \"Personal\"\n\n[[accounts]]\nname = \"Personal\"\nprovider = \"github\"\nlogin = \"acme-user\"\nemail = \"acme@example.com\"\n";

    /// An account whose `match` and `paths` are explicitly empty.
    const EMPTY_LISTS: &str = "# my accounts\n[defaults]\naccount = \"Personal\"\n\n[[accounts]]\nname = \"Personal\"\nprovider = \"github\"\nlogin = \"acme-user\"\nemail = \"acme@example.com\"\nmatch = []\npaths = []\n";

    /// Two accounts, so there is somewhere else to switch to.
    const TWO_ACCOUNTS: &str = "# my accounts\n[defaults]\naccount = \"Personal\"\n\n[[accounts]]\nname = \"Personal\"\nprovider = \"github\"\nlogin = \"acme-user\"\nemail = \"acme@example.com\"\nmatch = [\"example.com/acme/**\"]\n\n[[accounts]]\nname = \"Work\"\nprovider = \"gitea\"\nlogin = \"acme-work\"\nurl = \"https://git.example.com\"\nemail = \"acme@example.net\"\nmatch = [\"git.example.com/acme/**\"]\n";

    fn temp_file(contents: &str) -> (tempfile::TempDir, std::path::PathBuf) {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("accounts.toml");
        std::fs::write(&path, contents).expect("write sample");
        (dir, path)
    }

    fn temp_sample() -> (tempfile::TempDir, std::path::PathBuf) {
        temp_file(SAMPLE)
    }

    #[test]
    fn load_accounts_maps_the_sample() {
        let (_dir, path) = temp_sample();
        let (state, baseline) = load_accounts(&path).expect("load");
        assert_eq!(baseline, SAMPLE);
        assert_eq!(state.accounts.len(), 1);
        let row = &state.accounts[0];
        assert_eq!(row.name, "Personal");
        assert_eq!(row.provider, "github");
        assert_eq!(row.login, "acme-user");
        assert_eq!(row.email, "acme@example.com");
        assert_eq!(row.matches, Some(vec!["example.com/acme/**".to_string()]));
        assert!(row.ssh_key.is_none());
        assert!(row.git_name.is_none());
        assert!(row.url.is_none());
        // The file has no `paths` key, so the row must not claim one.
        assert_eq!(row.paths, None);
        assert_eq!(state.selected, Some(0));
    }

    /// The parsed config cannot tell an absent key from an empty one, so the
    /// row has to ask the document. This is the test that says which of the
    /// two it saw.
    #[test]
    fn an_absent_match_key_is_not_an_empty_one() {
        let (_dir, path) = temp_file(NO_LISTS);
        let (state, _) = load_accounts(&path).expect("load");
        let row = &state.accounts[0];
        assert_eq!(row.matches, None, "the file has no match key at all");
        assert_eq!(row.paths, None, "the file has no paths key at all");
    }

    #[test]
    fn an_explicitly_empty_match_key_is_an_empty_list() {
        let (_dir, path) = temp_file(EMPTY_LISTS);
        let (state, _) = load_accounts(&path).expect("load");
        let row = &state.accounts[0];
        assert_eq!(
            row.matches,
            Some(Vec::new()),
            "match = [] is a claim, and must not be read as an absent key"
        );
        assert_eq!(row.paths, Some(Vec::new()));
    }

    /// The rule the whole change exists for: a field that was absent and
    /// stayed absent must not be written to the file.
    #[test]
    fn saving_an_untouched_account_keeps_absent_keys_absent() {
        let (_dir, path) = temp_file(NO_LISTS);
        let (state, baseline) = load_accounts(&path).expect("load");
        let row = state.accounts[0].clone();
        write_account(&path, &baseline, 0, &row).expect("save");

        let text = std::fs::read_to_string(&path).expect("read");
        assert!(
            !text.contains("match"),
            "an absent match key was written: {text}"
        );
        assert!(
            !text.contains("paths"),
            "an absent paths key was written: {text}"
        );
    }

    /// The other half of the rule: a key the user explicitly emptied is
    /// written as an empty list, because that is what they said.
    #[test]
    fn saving_a_cleared_match_key_writes_an_empty_list() {
        let (_dir, path) = temp_sample();
        let (state, baseline) = load_accounts(&path).expect("load");
        let mut row = state.accounts[0].clone();
        row.matches = Some(Vec::new());
        write_account(&path, &baseline, 0, &row).expect("save");

        let text = std::fs::read_to_string(&path).expect("read");
        assert!(
            text.contains("match = []"),
            "an emptied match list was not written: {text}"
        );
        Config::parse(&text).expect("still parses");
    }

    /// An explicitly empty list in the file survives a save that did not
    /// touch it.
    #[test]
    fn saving_an_untouched_account_keeps_an_empty_list_empty() {
        let (_dir, path) = temp_file(EMPTY_LISTS);
        let (state, baseline) = load_accounts(&path).expect("load");
        let row = state.accounts[0].clone();
        write_account(&path, &baseline, 0, &row).expect("save");

        let text = std::fs::read_to_string(&path).expect("read");
        assert!(
            text.contains("match = []"),
            "an explicit empty match list was lost: {text}"
        );
        assert!(
            text.contains("paths = []"),
            "an explicit empty paths list was lost: {text}"
        );
    }

    #[test]
    fn save_round_trips_and_keeps_comments() {
        let (_dir, path) = temp_sample();
        let (state, baseline) = load_accounts(&path).expect("load");
        let mut row = state.accounts[0].clone();
        row.login = "acme-other".to_string();
        write_account(&path, &baseline, 0, &row).expect("save");

        let text = std::fs::read_to_string(&path).expect("read");
        assert!(text.contains("# personal acct"), "comment lost: {text}");
        let config = Config::parse(&text).expect("still parses");
        assert_eq!(config.accounts[0].login, "acme-other");

        let (reloaded, _) = load_accounts(&path).expect("reload");
        assert_eq!(reloaded.accounts[0].login, "acme-other");
    }

    #[test]
    fn save_reports_conflict_on_external_change() {
        let (_dir, path) = temp_sample();
        let (state, baseline) = load_accounts(&path).expect("load");
        let mut row = state.accounts[0].clone();
        row.login = "acme-other".to_string();

        std::fs::write(&path, SAMPLE.replace("acme-user", "acme-external")).expect("external edit");

        let err = write_account(&path, &baseline, 0, &row).expect_err("conflict expected");
        assert!(err.to_lowercase().contains("conflict"), "got {err}");

        let text = std::fs::read_to_string(&path).expect("read");
        assert!(text.contains("acme-external"), "external edit lost: {text}");
        assert!(!text.contains("acme-other"), "stale edit written: {text}");
    }

    /// A pattern the library cannot parse must be reported, not accepted.
    #[test]
    fn a_pattern_that_does_not_parse_is_reported() {
        let row = row_with_matches(vec!["example.com/acme/[".to_string()]);
        let errors = check_patterns(&row);
        assert_eq!(errors.len(), 1, "expected one bad pattern: {errors:?}");
        assert_eq!(errors[0].field, "match");
        assert_eq!(errors[0].pattern, "example.com/acme/[");
        assert!(
            errors[0].reason.contains("unclosed character class"),
            "the reason should say what is wrong: {}",
            errors[0].reason
        );
    }

    #[test]
    fn a_good_pattern_is_not_reported() {
        let row = row_with_matches(vec!["example.com/acme/**".to_string()]);
        assert!(check_patterns(&row).is_empty());
    }

    /// A pattern that parses on its own but not in the forms the library
    /// derives from it is still a bad pattern: the library matches against the
    /// forms, so this one fails at resolve time.
    #[test]
    fn a_pattern_whose_derived_forms_do_not_parse_is_reported() {
        let row = row_with_matches(vec!["example.com/acme/{a,b".to_string()]);
        assert!(
            !check_patterns(&row).is_empty(),
            "an unclosed alternate must be reported"
        );
    }

    /// A row with the given `match` patterns and nothing else set.
    fn row_with_matches(matches: Vec<String>) -> AccountRow {
        AccountRow {
            name: "Personal".to_string(),
            provider: "github".to_string(),
            login: "acme-user".to_string(),
            url: None,
            email: "acme@example.com".to_string(),
            ssh_key: None,
            git_name: None,
            matches: Some(matches),
            paths: None,
        }
    }

    /// Selecting another account while the form is dirty must be refused, and
    /// the selection must not move.
    ///
    /// The old behaviour reset the form from disk and set `dirty = false`,
    /// which threw the edit away and hid that it had.
    #[test]
    fn selecting_another_account_while_dirty_is_refused() {
        let (_dir, path) = temp_file(TWO_ACCOUNTS);
        let (mut state, _baseline) = load_accounts(&path).expect("load");
        let loaded = state.accounts[0].clone();
        let mut form = loaded.clone();
        form.login = "acme-edited".to_string();

        assert!(state.is_dirty(&form), "the edit must be visible as dirty");
        let error = state
            .select_account(1, &form)
            .expect_err("switching while dirty must be refused");
        assert!(
            error.contains("unsaved changes"),
            "the refusal must say why: {error}"
        );
        // The selection did not move.
        assert_eq!(state.selected, Some(0));
        // And the refusal did not pretend the form was clean.
        assert!(state.is_dirty(&form), "the edit is still unsaved");
    }

    /// The same for a reload: it must not silently drop the edit.
    #[test]
    fn reloading_while_dirty_is_refused() {
        let (_dir, path) = temp_file(TWO_ACCOUNTS);
        let (mut state, _baseline) = load_accounts(&path).expect("load");
        let mut form = state.accounts[0].clone();
        form.login = "acme-edited".to_string();

        let error = state
            .reload_accounts(&path, &form)
            .expect_err("reloading while dirty must be refused");
        assert!(
            error.contains("unsaved changes"),
            "the refusal must say why: {error}"
        );
        // The state is untouched: the account list is still the one that was
        // loaded, and the edit is still the user's to keep.
        assert_eq!(state.accounts[0].login, "acme-user");
    }

    /// A clean form switches and reloads as before: the guard must not make
    /// the panel unusable.
    #[test]
    fn selecting_another_account_when_clean_still_works() {
        let (_dir, path) = temp_file(TWO_ACCOUNTS);
        let (mut state, _baseline) = load_accounts(&path).expect("load");
        let form = state.accounts[0].clone();
        assert!(!state.is_dirty(&form), "a freshly loaded form is not dirty");

        state
            .select_account(1, &form)
            .expect("a clean form may switch");
        assert_eq!(state.selected, Some(1));
        assert_eq!(state.accounts[1].login, "acme-work");
    }

    /// The dirty answer must be right the moment the user types, not at the
    /// next render.
    ///
    /// The old code computed it only in `render`, so between the keystroke
    /// and the next frame the banner said "no unsaved changes" while the
    /// user's edit was already unsaved -- a wrong-and-quiet signal (R8).
    ///
    /// There is no stored flag any more: the answer is computed from the
    /// form every time it is asked, so it cannot lag a frame behind
    /// anything.
    #[test]
    fn the_dirty_answer_follows_the_form_the_moment_it_changes() {
        let (_dir, path) = temp_file(TWO_ACCOUNTS);
        let (state, _baseline) = load_accounts(&path).expect("load");
        let loaded = state.accounts[0].clone();

        let form = AccountRow {
            login: "acme-edited".to_string(),
            ..loaded.clone()
        };
        assert!(
            state.is_dirty(&form),
            "the edit must be visible as dirty the moment it is typed"
        );
    }

    /// And it must go back to clean when the user undoes the edit.
    #[test]
    fn the_dirty_answer_clears_when_the_edit_is_undone() {
        let (_dir, path) = temp_file(TWO_ACCOUNTS);
        let (state, _baseline) = load_accounts(&path).expect("load");
        let loaded = state.accounts[0].clone();

        let edited = AccountRow {
            login: "acme-edited".to_string(),
            ..loaded.clone()
        };
        assert!(state.is_dirty(&edited));

        // Putting the text back is what the user's undo does.
        assert!(
            !state.is_dirty(&loaded),
            "putting the text back must clear the dirty flag"
        );
    }

    /// Loading a row into the form must not look like an edit: the panel
    /// writes its own fields, and hearing its own writes as the user typing
    /// would mark a freshly loaded form dirty.
    #[test]
    fn loading_a_row_does_not_make_the_form_dirty() {
        let (_dir, path) = temp_file(TWO_ACCOUNTS);
        let (mut state, _baseline) = load_accounts(&path).expect("load");
        let form = state.accounts[0].clone();

        state
            .select_account(1, &form)
            .expect("switching is allowed when clean");

        // The form now holds the second row, which is what the file holds.
        let loaded = state.loaded_row().expect("a row is loaded").clone();
        assert!(
            !state.is_dirty(&loaded),
            "switching accounts must not make the form dirty"
        );
    }

    /// Switching to an account that is not there is refused, not silently
    /// ignored.
    #[test]
    fn selecting_an_account_that_does_not_exist_is_refused() {
        let (_dir, path) = temp_file(TWO_ACCOUNTS);
        let (mut state, _baseline) = load_accounts(&path).expect("load");
        let form = state.accounts[0].clone();

        let error = state
            .select_account(9, &form)
            .expect_err("there is no account 9");
        assert!(error.contains("no account at index 9"), "got {error}");
        assert_eq!(state.selected, Some(0));
    }

    /// A reload with a clean form does what it says: the file is read again.
    #[test]
    fn reloading_when_clean_reads_the_file_again() {
        let (_dir, path) = temp_file(TWO_ACCOUNTS);
        let (mut state, _baseline) = load_accounts(&path).expect("load");
        let form = state.accounts[0].clone();

        // Someone else edits the file.
        std::fs::write(&path, TWO_ACCOUNTS.replace("acme-work", "acme-changed")).expect("edit");

        state
            .reload_accounts(&path, &form)
            .expect("a clean form may reload");
        assert_eq!(state.accounts[1].login, "acme-changed");
    }

    /// The reload must hand back the new baseline.
    ///
    /// The caller keeps the baseline it will compare against at save time. A
    /// reload that replaced the file without handing back the new text would
    /// leave the caller comparing against the *old* file, and every later save
    /// would report a conflict against a file the caller itself had just
    /// replaced -- a refusal that looks like someone else's edit and is not.
    #[test]
    fn reloading_hands_back_the_new_baseline() {
        let (_dir, path) = temp_file(TWO_ACCOUNTS);
        let (mut state, _baseline) = load_accounts(&path).expect("load");
        let form = state.accounts[0].clone();

        let baseline = state
            .reload_accounts(&path, &form)
            .expect("a clean form may reload");

        assert_eq!(
            baseline,
            std::fs::read_to_string(&path).expect("read"),
            "the baseline must be the file as it is now"
        );
    }

    /// A rebase reads the file again for a new baseline, whatever the form
    /// holds.
    ///
    /// The plain reload refuses a dirty form, because it replaces the form.
    /// A rebase does not replace it, so there is nothing to lose and
    /// nothing to refuse: this is the way out of a conflict.
    #[test]
    fn rebasing_reads_the_file_again_even_with_a_dirty_form() {
        let (_dir, path) = temp_file(TWO_ACCOUNTS);
        let (mut state, _baseline) = load_accounts(&path).expect("load");
        let mut form = state.accounts[0].clone();
        form.login = "acme-edited".to_string();
        assert!(state.is_dirty(&form), "the edit starts out unsaved");

        // Someone else edits the file.
        std::fs::write(&path, TWO_ACCOUNTS.replace("acme-work", "acme-changed")).expect("edit");

        let baseline = state
            .rebase_accounts(&path, Some(0))
            .expect("a rebase must work with a dirty form");

        assert_eq!(
            baseline,
            std::fs::read_to_string(&path).expect("read"),
            "the baseline must be the file as it is now"
        );
        assert_eq!(
            state.accounts[1].login, "acme-changed",
            "the file must have been read again"
        );
        assert_eq!(
            state.selected,
            Some(0),
            "the selection must stay where it was"
        );
    }

    /// A rebase keeps the selection when the file still has that account, and
    /// falls back when it does not.
    #[test]
    fn rebasing_keeps_the_selection_when_the_account_is_still_there() {
        let (_dir, path) = temp_file(TWO_ACCOUNTS);
        let (mut state, _baseline) = load_accounts(&path).expect("load");

        state
            .rebase_accounts(&path, Some(1))
            .expect("a rebase must work");
        assert_eq!(state.selected, Some(1), "the selection must be kept");

        // A file that shrank to one account: the selection cannot point at
        // an account that is not there.
        std::fs::write(
            &path,
            "# my accounts\n[defaults]\naccount = \"Personal\"\n\n[[accounts]]\nname = \"Personal\"\nprovider = \"github\"\nlogin = \"acme-user\"\nemail = \"acme@example.com\"\n",
        )
        .expect("shrink");
        state
            .rebase_accounts(&path, Some(1))
            .expect("a rebase must work");
        assert_eq!(
            state.selected, None,
            "the account the form was editing is gone, so there is nothing to \
             edit -- falling back to another account would put the user's edit \
             on it"
        );
    }

    /// The save must hand back the new baseline.
    ///
    /// The caller keeps the baseline it will compare against at save time. A
    /// save that replaced the file without handing back the new text would
    /// leave the caller comparing against the *old* file, and the *second*
    /// save would report a conflict against a file the caller itself had just
    /// replaced -- a refusal that looks like someone else's edit and is not.
    #[test]
    fn saving_hands_back_the_new_baseline() {
        let (_dir, path) = temp_sample();
        let (mut state, baseline) = load_accounts(&path).expect("load");
        let mut form = state.accounts[0].clone();
        form.login = "acme-other".to_string();

        let baseline = state
            .save_accounts(&path, &baseline, &form)
            .expect("a save must succeed");

        assert_eq!(
            baseline,
            std::fs::read_to_string(&path).expect("read"),
            "the baseline must be the file as it is now"
        );
    }

    /// The false conflict: save twice with the baseline the first save
    /// returned, and the second save must succeed.
    ///
    /// This is the bug the reload had and the save inherited: the caller
    /// kept the baseline it already had, so the second save compared the
    /// file against the text *before* the first save -- and reported
    /// "conflict: accounts.toml changed on disk" against a file the caller
    /// itself had just written. A refusal that blames somebody else for your
    /// own write is a wrong-and-quiet answer (R8).
    #[test]
    fn saving_twice_with_the_returned_baseline_does_not_report_a_false_conflict() {
        let (_dir, path) = temp_sample();
        let (mut state, baseline) = load_accounts(&path).expect("load");
        let mut form = state.accounts[0].clone();
        form.login = "acme-other".to_string();

        let baseline = state
            .save_accounts(&path, &baseline, &form)
            .expect("the first save must succeed");

        // A second edit, saved against the baseline the first save returned.
        form.login = "acme-third".to_string();
        state
            .save_accounts(&path, &baseline, &form)
            .expect("the second save must not report a conflict against our own write");

        let text = std::fs::read_to_string(&path).expect("read");
        assert!(
            text.contains("acme-third"),
            "the second edit was not written: {text}"
        );
    }

    /// After a successful save the state is no longer dirty.
    ///
    /// Otherwise the panel keeps saying "unsaved changes" about edits that
    /// are already on disk, and every account switch is refused for edits
    /// that no longer exist.
    #[test]
    fn a_successful_save_leaves_the_state_clean() {
        let (_dir, path) = temp_file(TWO_ACCOUNTS);
        let (mut state, baseline) = load_accounts(&path).expect("load");
        let mut form = state.accounts[0].clone();
        form.login = "acme-edited".to_string();
        assert!(state.is_dirty(&form), "the edit starts out unsaved");

        state
            .save_accounts(&path, &baseline, &form)
            .expect("the save must succeed");

        assert!(
            !state.is_dirty(&form),
            "the edit is on disk now, so the form is not dirty any more"
        );
        // And the guard that uses it agrees: a clean form may switch.
        state
            .select_account(1, &form)
            .expect("a clean form may switch accounts");
        assert_eq!(state.selected, Some(1));
    }

    /// A save that failed must leave the edit unsaved.
    ///
    /// The other half of the rule above: if the write did not happen, the
    /// user's edit is still theirs to keep, and the panel must say so.
    #[test]
    fn a_failed_save_leaves_the_edit_unsaved() {
        let (_dir, path) = temp_sample();
        let (mut state, baseline) = load_accounts(&path).expect("load");
        let mut form = state.accounts[0].clone();
        form.login = "acme-edited".to_string();

        // Someone else changed the file, so the save is refused.
        std::fs::write(&path, SAMPLE.replace("acme-user", "acme-external")).expect("external edit");
        state
            .save_accounts(&path, &baseline, &form)
            .expect_err("the save must be refused");

        assert!(
            state.is_dirty(&form),
            "the edit was not written, so it is still unsaved"
        );
    }

    /// The two refusals say different things: a switch and a reload are
    /// different actions, and a message that names the wrong one sends the
    /// user to do the wrong thing.
    #[test]
    fn the_two_refusals_say_which_action_was_refused() {
        let (_dir, path) = temp_file(TWO_ACCOUNTS);
        let (mut state, _baseline) = load_accounts(&path).expect("load");
        let mut form = state.accounts[0].clone();
        form.login = "acme-edited".to_string();

        let switched = state
            .select_account(1, &form)
            .expect_err("switching while dirty must be refused");
        let reloaded = state
            .reload_accounts(&path, &form)
            .expect_err("reloading while dirty must be refused");

        assert!(
            switched.contains("switching accounts"),
            "the switch refusal must name the action: {switched}"
        );
        assert!(
            reloaded.contains("reloading"),
            "the reload refusal must name the action: {reloaded}"
        );
    }

    /// Reading a list field back keeps the difference between "absent" and
    /// "explicitly empty" -- the rule the whole absent-vs-empty business is
    /// about.
    #[test]
    fn reading_a_list_back_keeps_absent_and_empty_apart() {
        // The file had no key and the field is still empty: the key stays out.
        assert_eq!(read_list(None, ""), None);
        // The file had no key and the field has text: the key is written.
        assert_eq!(
            read_list(None, "example.com/acme/**"),
            Some(vec!["example.com/acme/**".to_string()])
        );
        // The file had `match = []` and the field is still empty: the explicit
        // empty list survives.
        assert_eq!(read_list(Some(&[]), ""), Some(Vec::new()));
        // The file had a key and the user emptied it: that is a statement they
        // made.
        assert_eq!(read_list(Some(&["a".to_string()]), ""), Some(Vec::new()));
    }

    /// The lines of a textarea: trimmed, and the empty ones dropped.
    #[test]
    fn the_lines_of_a_textarea_are_trimmed_and_empty_lines_dropped() {
        assert_eq!(
            lines("  example.com/acme/**  \n\n\t\n  git.example.com/acme/**\n"),
            vec![
                "example.com/acme/**".to_string(),
                "git.example.com/acme/**".to_string()
            ]
        );
    }

    /// An empty optional field is an absent field.
    #[test]
    fn an_empty_optional_field_is_absent() {
        assert_eq!(non_empty("  "), None);
        assert_eq!(non_empty(" acme "), Some("acme".to_string()));
    }

    // ------------------------------------------------------------------------
    // Resolve
    // ------------------------------------------------------------------------

    const RESOLVE_SAMPLE: &str = r#"
[defaults]
account = "Personal"

[[accounts]]
name = "Personal"
provider = "github"
login = "acme-user"
email = "acme@example.com"
match = ["example.com/acme/**"]
"#;

    /// An empty directory that is not a repo: no `.git`, no remote. Real git,
    /// real remotes, real resolution -- no mocking of the library.
    fn empty_dir() -> tempfile::TempDir {
        tempfile::tempdir().expect("tempdir")
    }

    fn git(dir: &Path, args: &[&str]) {
        let status = std::process::Command::new("git")
            .args(args)
            .current_dir(dir)
            .status()
            .expect("run git");
        assert!(status.success(), "git {args:?} failed in {}", dir.display());
    }

    fn repo_with_origin(dir: &Path, url: &str) {
        git(dir, &["init", "-q", "-b", "main"]);
        git(dir, &["remote", "add", "origin", url]);
    }

    #[test]
    fn a_matching_remote_resolves_to_its_account() {
        let dir = empty_dir();
        repo_with_origin(dir.path(), "https://example.com/acme/repo.git");
        let config = Config::parse(RESOLVE_SAMPLE).expect("sample parses");

        assert_eq!(
            resolve_dir(&config, dir.path()),
            ResolveOutcome::Resolved {
                account: "Personal".to_string(),
                reason: Reason::OriginUrl,
            }
        );
    }

    #[test]
    fn an_unclaimed_remote_is_unmatched_not_default() {
        // origin exists but the sample account only claims `example.com/acme/**`,
        // so this third-party clone is found-but-unclaimed: Unmatched, not the
        // declared Default.
        let dir = empty_dir();
        repo_with_origin(dir.path(), "https://example.com/other/repo.git");
        let config = Config::parse(RESOLVE_SAMPLE).expect("sample parses");

        assert_eq!(resolve_dir(&config, dir.path()), ResolveOutcome::Unmatched);
    }

    #[test]
    fn an_empty_path_is_an_error() {
        let config = Config::parse(RESOLVE_SAMPLE).expect("sample parses");

        assert_eq!(
            resolve_dir(&config, Path::new("")),
            ResolveOutcome::Error("no path entered".to_string())
        );
        assert_eq!(
            resolve_dir(&config, Path::new("   ")),
            ResolveOutcome::Error("no path entered".to_string())
        );
    }

    #[test]
    fn a_dir_with_no_remote_falls_back_to_the_declared_default() {
        // A directory that is not a repo has no origin remote and matches no
        // path rule, so the library returns the declared default with
        // Reason::Default -- not Unmatched, which requires a remote to exist
        // but be unclaimed.
        let dir = empty_dir();
        let config = Config::parse(RESOLVE_SAMPLE).expect("sample parses");

        assert_eq!(
            resolve_dir(&config, dir.path()),
            ResolveOutcome::Default {
                account: "Personal".to_string(),
            }
        );
    }

    #[test]
    fn a_nonexistent_path_is_an_error() {
        let parent = empty_dir();
        let missing = parent.path().join("does-not-exist");
        let config = Config::parse(RESOLVE_SAMPLE).expect("sample parses");

        assert!(
            matches!(resolve_dir(&config, &missing), ResolveOutcome::Error(_)),
            "a path that does not exist must not resolve to a default"
        );
    }

    #[test]
    fn lib_errors_pass_through_verbatim() {
        let dir = empty_dir();
        let config = Config::parse(
            r#"
[defaults]
account = "Nobody"

[[accounts]]
name = "Personal"
provider = "github"
login = "acme-user"
email = "acme@example.com"
match = ["example.com/acme/**"]
"#,
        )
        .expect("config parses; an unknown default is a resolve error, not a parse error");

        match resolve_dir(&config, dir.path()) {
            ResolveOutcome::Error(message) => assert!(
                message.contains("not a declared account"),
                "expected the library's message unchanged, got: {message}"
            ),
            other => panic!("expected Error, got {other:?}"),
        }
    }

    /// The four states must be tellable apart at a glance: no two may share a
    /// title or an explanation.
    #[test]
    fn the_four_states_have_distinct_labels_and_explanations() {
        let resolved = resolve_status_label(&ResolveOutcome::Resolved {
            account: "a".into(),
            reason: Reason::OriginUrl,
        });
        let unmatched = resolve_status_label(&ResolveOutcome::Unmatched);
        let default = resolve_status_label(&ResolveOutcome::Default {
            account: "a".into(),
        });
        let error = resolve_status_label(&ResolveOutcome::Error("e".into()));
        let all = [resolved, unmatched, default, error];
        for i in 0..all.len() {
            for j in i + 1..all.len() {
                assert_ne!(all[i].0, all[j].0, "标题必须两两不同");
                assert_ne!(all[i].1, all[j].1, "说明必须两两不同");
            }
        }
    }

    /// The two states that both end on the default account must say different
    /// things about it, and neither may imply that the other is allowed.
    ///
    /// Both are refused by the credential helper -- the library treats
    /// `Default` and `Unmatched` alike (`Reason::identifies_an_account`
    /// refuses both, and `credential::choose_account` returns the same
    /// `LowConfidence` error for each). So the explanation of each must name
    /// the refusal, and neither may say something that reads as "this one
    /// will work".
    ///
    /// What differs is the *basis*: `Unmatched` looked at a remote and found
    /// nobody claiming it, which is also what a forgotten pattern looks like;
    /// `Default` looked at everything and found nothing at all. A user who
    /// cannot tell those two apart cannot tell a forgotten pattern from a
    /// coincidence -- and a forgotten pattern is a bug in their config (R8).
    #[test]
    fn unmatched_and_default_say_different_things_about_the_default_account() {
        let (_, unmatched) = resolve_status_label(&ResolveOutcome::Unmatched);
        let (_, default) = resolve_status_label(&ResolveOutcome::Default {
            account: "Personal".into(),
        });

        assert!(
            unmatched.contains("默认账号"),
            "the unmatched explanation must name the default account: {unmatched}"
        );
        assert!(
            default.contains("默认账号"),
            "the default explanation must name the default account: {default}"
        );
        // Both are refused, so both must say so.
        assert!(
            unmatched.contains("拒绝"),
            "the unmatched explanation must say the credential helper will refuse: {unmatched}"
        );
        assert!(
            default.contains("拒绝"),
            "the default explanation must say the credential helper will refuse too: {default}"
        );
        // The basis is what differs: a remote nobody claimed, against
        // nothing at all.
        assert!(
            unmatched.contains("远程"),
            "the unmatched explanation must name the remote that was found: {unmatched}"
        );
        assert!(
            default.contains("依据"),
            "the default explanation must say there was no basis for the answer: {default}"
        );
        assert!(
            default.contains("没有远程"),
            "the default explanation must say no remote was found either: {default}"
        );
        // And the two must not say the same thing.
        assert_ne!(
            unmatched, default,
            "the unmatched and default explanations must differ: {unmatched} / {default}"
        );
    }

    /// Neither of the two low-confidence states may read as "this will work".
    ///
    /// The old copy said the credential helper would refuse `Unmatched` and
    /// said nothing of the sort about `Default` -- which reads as the
    /// opposite, and is wrong: the library refuses both, with the same error.
    /// A user who reads that the default account is fine will hand over a
    /// credential the helper is about to refuse.
    #[test]
    fn neither_low_confidence_state_reads_as_allowed() {
        for (outcome, name) in [
            (ResolveOutcome::Unmatched, "unmatched"),
            (
                ResolveOutcome::Default {
                    account: "Personal".into(),
                },
                "default",
            ),
        ] {
            let (title, explanation) = resolve_status_label(&outcome);
            assert!(
                explanation.contains("拒绝"),
                "the {name} explanation must say the credential helper refuses: {explanation}"
            );
            assert!(
                !explanation.contains("可靠"),
                "the {name} explanation must not claim the answer is reliable: {explanation}"
            );
            assert!(
                !title.contains("可靠"),
                "the {name} title must not claim the answer is reliable: {title}"
            );
        }
    }

    /// The titles are the words the status badge shows.
    #[test]
    fn the_titles_name_the_four_states() {
        assert_eq!(
            resolve_status_label(&ResolveOutcome::Resolved {
                account: "a".into(),
                reason: Reason::OriginUrl
            })
            .0,
            "已匹配"
        );
        assert_eq!(resolve_status_label(&ResolveOutcome::Unmatched).0, "未匹配");
        assert_eq!(
            resolve_status_label(&ResolveOutcome::Default {
                account: "a".into()
            })
            .0,
            "默认兜底"
        );
        assert_eq!(
            resolve_status_label(&ResolveOutcome::Error("e".into())).0,
            "错误"
        );
    }

    /// The config must be read again at resolve time, not once at start-up.
    ///
    /// The old code loaded the config once, in the constructor, so an account
    /// edited in the accounts panel did not change what Resolve resolved
    /// against until the app was restarted: two panels disagreeing about the
    /// same file.
    #[test]
    fn the_config_is_read_again_at_resolve_time() {
        let dir = tempfile::tempdir().expect("tempdir");
        let config_path = dir.path().join("accounts.toml");
        std::fs::write(&config_path, RESOLVE_SAMPLE).expect("write the config");

        let repo = dir.path().join("repo");
        std::fs::create_dir_all(&repo).expect("make the repo dir");
        git(&repo, &["init", "-q", "-b", "main"]);
        git(
            &repo,
            &[
                "remote",
                "add",
                "origin",
                "https://example.com/acme/repo.git",
            ],
        );

        // The first resolve sees the config as written.
        let config = load_config(&config_path).expect("load the config");
        assert!(
            matches!(resolve_dir(&config, &repo), ResolveOutcome::Resolved { .. }),
            "the first resolve should have matched"
        );

        // Now the account's pattern is changed on disk, so the same remote is
        // claimed by nobody.
        let changed = RESOLVE_SAMPLE.replace("example.com/acme/**", "git.example.com/other/**");
        std::fs::write(&config_path, changed).expect("rewrite the config");

        let config = load_config(&config_path).expect("load the config again");
        assert_eq!(
            resolve_dir(&config, &repo),
            ResolveOutcome::Unmatched,
            "the panel must resolve against the config as it is now"
        );
    }

    // ------------------------------------------------------------------------
    // Doctor
    // ------------------------------------------------------------------------
    // Placeholders kept to the example.com / acme-* convention. The two token
    // values deliberately carry real token prefixes so the leak check below has
    // something to catch if a raw value ever slips into a message.
    const GITHUB_TOKEN: &str = "ghp_placeholder_not_a_real_token";
    const GITEA_TOKEN: &str = "gitea_placeholder_not_a_real_token";

    const ACCOUNTS: &str = r#"
        [defaults]
        account = "Personal"
        gitName = "Test Person"

        [[accounts]]
        name = "Personal"
        provider = "github"
        login = "acme-personal"
        email = "acme@example.com"
        match = ["example.com/acme/**"]

        [[accounts]]
        name = "SelfHosted"
        provider = "gitea"
        login = "acme-selfhosted"
        url = "https://git.example.com"
        email = "acme@example.net"
        match = ["git.example.com/acme/**"]
    "#;

    fn ok(stdout: &str) -> Captured {
        Captured {
            success: true,
            stdout: stdout.to_string(),
            stderr: String::new(),
        }
    }

    /// gh and tea both holding the logins `ACCOUNTS` names, answering with the
    /// sentinel tokens above.
    fn stocked_runner() -> MapRunner {
        MapRunner::new(HashMap::from([
            (
                MapRunner::key(
                    "gh",
                    &[
                        "auth",
                        "token",
                        "--hostname",
                        "github.com",
                        "--user",
                        "acme-personal",
                    ],
                ),
                ok(GITHUB_TOKEN),
            ),
            (
                MapRunner::key("tea", &["login", "ls", "-o", "json"]),
                ok(r#"[{"name":"sh","url":"https://git.example.com","user":"acme-selfhosted"}]"#),
            ),
            (
                MapRunner::key("tea", &["login", "helper", "get"]),
                ok(&format!("password={GITEA_TOKEN}")),
            ),
        ]))
    }

    #[cfg(unix)]
    fn set_mode(path: &Path, mode: u32) {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(mode)).unwrap();
    }

    #[cfg(not(unix))]
    fn set_mode(_path: &Path, _mode: u32) {}

    /// A store whose permissions are already correct, so a test about another
    /// check is not quietly answering a permissions question it did not ask.
    fn hardened_store() -> tempfile::TempDir {
        let dir = tempfile::tempdir().expect("a temp dir");
        set_mode(dir.path(), 0o700);
        let path = dir.path().join("accounts.toml");
        std::fs::write(&path, b"# placeholder\n").unwrap();
        set_mode(&path, 0o600);
        dir
    }

    fn store_at(dir: &Path) -> Store {
        Store {
            dir: dir.to_path_buf(),
            config: dir.join("accounts.toml"),
            owner: doctor::current_uid(),
        }
    }

    fn healthy_wiring() -> GitWiring {
        GitWiring {
            credential_helpers: vec!["gitwho credential".to_string()],
            github_helper: Some("gitwho credential".to_string()),
            use_http_path: Some(true),
            ..GitWiring::default()
        }
    }

    /// The three levels must be tellable apart: three distinct headings, and
    /// the worst one first.
    #[test]
    fn the_three_levels_have_distinct_labels_worst_first() {
        let labels: Vec<&'static str> = LEVELS.iter().map(|level| level_label(*level)).collect();
        assert_eq!(labels, vec!["问题", "警告", "正常"]);
        for i in 0..labels.len() {
            for j in i + 1..labels.len() {
                assert_ne!(labels[i], labels[j], "levels {i} and {j} share a label");
            }
        }
    }

    #[test]
    fn doctor_state_agrees_with_the_library_on_has_problems() {
        // A config with a real problem in it, so `has_problems` is genuinely
        // exercised: a healthy config would let a hard-coded `false` pass.
        let config =
            Config::parse(&ACCOUNTS.replace("account = \"Personal\"", "account = \"Ghost\""))
                .expect("sample parses");
        let dir = hardened_store();
        let store = store_at(dir.path());

        let findings = doctor::run(
            &config,
            &stocked_runner(),
            &BTreeMap::new(),
            &healthy_wiring(),
            &store,
        );
        let state = run_doctor_with(
            &config,
            &stocked_runner(),
            &BTreeMap::new(),
            &healthy_wiring(),
            &store,
        );

        assert!(
            !state.findings.is_empty(),
            "a run against a real config should report something"
        );
        assert_eq!(
            state.findings.len(),
            findings.len(),
            "a finding was dropped"
        );
        assert!(
            doctor::has_problems(&findings),
            "the fixture must actually contain a problem for this test to mean anything"
        );
        assert_eq!(
            state.has_problems,
            doctor::has_problems(&findings),
            "the panel's badge must be the library's answer"
        );
    }

    /// Cheap defence in depth: the library already reports only fingerprints,
    /// but if a raw token ever reached a message it would carry one of these
    /// prefixes. This does not re-prove the library; it catches the day someone
    /// prints `token` instead of `fingerprint(&token)` here.
    #[test]
    fn doctor_findings_never_carry_a_raw_token() {
        let config = Config::parse(ACCOUNTS).expect("sample parses");
        let dir = hardened_store();
        let state = run_doctor_with(
            &config,
            &stocked_runner(),
            &BTreeMap::new(),
            &healthy_wiring(),
            &store_at(dir.path()),
        );

        for finding in &state.findings {
            assert!(
                !finding.message.contains("ghp_"),
                "a GitHub token value leaked into a finding: {}",
                finding.message
            );
            assert!(
                !finding.message.contains("gitea_"),
                "a Gitea token value leaked into a finding: {}",
                finding.message
            );
        }
        // The tokens really were in play, so the assertions above are not
        // vacuous.
        assert!(
            state.findings.iter().any(|f| f.check == "tokens"),
            "expected token findings to exist: {:?}",
            state
                .findings
                .iter()
                .map(|f| f.check.as_str())
                .collect::<Vec<_>>()
        );
    }

    /// A missing or broken config must surface as a problem finding through the
    /// public [`run_doctor`], not a blank panel that looks like a clean bill of
    /// health (R8). Pointing `GITWHO_CONFIG` at invalid TOML makes the load
    /// fail before any token is read, so no external program is spawned.
    ///
    /// `std::env::set_var` is unsafe in Rust 2024; this crate is edition
    /// 2021, so it compiles as it is. The environment variable is
    /// process-global, so only one test may write it at a time -- hence the
    /// one test here, and [`run_doctor_at`] for everything else.
    #[test]
    fn run_doctor_reports_a_config_it_cannot_load() {
        struct EnvGuard {
            previous: Option<std::ffi::OsString>,
        }
        impl Drop for EnvGuard {
            fn drop(&mut self) {
                match self.previous.take() {
                    Some(value) => std::env::set_var("GITWHO_CONFIG", value),
                    None => std::env::remove_var("GITWHO_CONFIG"),
                }
            }
        }

        let dir = tempfile::tempdir().expect("a temp dir");
        let broken = dir.path().join("broken.toml");
        std::fs::write(&broken, b"this is not = = valid toml").unwrap();

        let _guard = EnvGuard {
            previous: std::env::var_os("GITWHO_CONFIG"),
        };
        std::env::set_var("GITWHO_CONFIG", &broken);

        let state = run_doctor(None);

        assert!(state.has_problems, "an unreadable config is a problem");
        assert_eq!(state.findings.len(), 1);
        assert_eq!(state.findings[0].level, Level::Problem);
        assert_eq!(state.findings[0].check, "config");
    }

    /// The same broken config, pointed at by path rather than by environment
    /// variable.
    ///
    /// The env-var route is process-global, so a second test using it would
    /// race with the first for the variable. The path route touches nothing
    /// outside the test's own temporary directory, so the machine's own
    /// `~/.config/gitwho/accounts.toml` is never read.
    #[test]
    fn run_doctor_at_reports_a_config_it_cannot_load() {
        let dir = tempfile::tempdir().expect("a temp dir");
        let broken = dir.path().join("broken.toml");
        std::fs::write(&broken, b"this is not = = valid toml").unwrap();

        let state = run_doctor_at(&broken, None);

        assert!(state.has_problems, "an unreadable config is a problem");
        assert_eq!(state.findings.len(), 1);
        assert_eq!(state.findings[0].level, Level::Problem);
        assert_eq!(state.findings[0].check, "config");
    }

    /// The injected path is the one that is read -- not the machine's own.
    ///
    /// A test that read the real `~/.config/gitwho/accounts.toml` would be
    /// measuring whatever the user's own file happens to say today, and would
    /// pass or fail with the user's account file rather than with the code.
    #[test]
    fn run_doctor_at_reads_the_path_it_is_given() {
        let dir = tempfile::tempdir().expect("a temp dir");
        let config = dir.path().join("accounts.toml");
        std::fs::write(&config, ACCOUNTS).expect("write the config");

        let state = run_doctor_at(&config, None);

        // The permissions check names the file it checked, so the path in
        // the message is the proof that this file -- and not the user's own
        // -- is the one that was read.
        assert!(
            state
                .findings
                .iter()
                .any(|finding| finding.message.contains(&config.display().to_string())),
            "the check must have read the path it was given: {state:?}"
        );
    }

    /// `None` must mean the working directory, not "no directory".
    ///
    /// The old code read no remotes and no identity when no directory was
    /// given, so `check_repo_identity` returned early every time and the
    /// panel's report was quietly weaker than `gitwho doctor` in a shell --
    /// with nothing on screen saying so (R8).
    #[test]
    fn no_directory_given_means_the_working_directory() {
        let cwd = std::env::current_dir().expect("a working directory");
        let chosen = repo_dir_or_cwd(None, Some(&cwd)).expect("the working directory is used");
        assert_eq!(
            chosen, cwd,
            "None must mean the working directory, as in the CLI"
        );
    }

    /// An explicit directory is used as given.
    #[test]
    fn an_explicit_directory_is_used_as_given() {
        let chosen = repo_dir_or_cwd(Some(Path::new("/tmp")), None).expect("the given directory");
        assert_eq!(chosen, PathBuf::from("/tmp"));
    }

    /// The repo-identity check must actually be reachable: a repo whose remotes
    /// are claimed by two accounts has to produce the identity warning.
    ///
    /// This is the finding that the GUI's doctor panel was permanently unable
    /// to produce, because it always passed no remotes at all.
    #[test]
    fn a_remote_claimed_by_two_accounts_produces_the_identity_warning() {
        let config = Config::parse(
            r#"
[defaults]
account = "Personal"
gitName = "Test Person"

[[accounts]]
name = "Personal"
provider = "github"
login = "acme-personal"
email = "acme@example.com"
match = ["example.com/acme/**"]

[[accounts]]
name = "Work"
provider = "github"
login = "acme-work"
email = "acme@example.net"
match = ["git.example.com/acme/**"]
"#,
        )
        .expect("config parses");

        let mut wiring = healthy_wiring();
        // Two remotes, one claimed by each account: the library counts the
        // accounts that claim a remote, so one remote claimed by one account
        // is not a contest.
        wiring.remotes = vec![
            (
                "origin".to_string(),
                "https://example.com/acme/repo.git".to_string(),
            ),
            (
                "upstream".to_string(),
                "https://git.example.com/acme/other.git".to_string(),
            ),
        ];
        wiring.identity_pinned = false;

        let dir = hardened_store();
        let state = run_doctor_with(
            &config,
            &stocked_runner(),
            &BTreeMap::new(),
            &wiring,
            &store_at(dir.path()),
        );

        assert!(
            state
                .findings
                .iter()
                .any(|finding| finding.check == "identity"),
            "the identity check must report the two claimants: {:?}",
            state.findings
        );
    }
}

#[cfg(test)]
mod account_edit_tests {
    use super::*;

    const ACCOUNTS: &str = "# header comment\n[defaults]\naccount = \"Acme\"\n\n# acme account\n[[accounts]]\nname = \"Acme\"\nprovider = \"github\"\nlogin = \"acme-user\"\nemail = \"acme@example.com\"\nmatch = [\"github.com/acme/**\"]\n";

    fn row(name: &str, login: &str) -> AccountRow {
        AccountRow {
            name: name.to_string(),
            provider: "github".to_string(),
            login: login.to_string(),
            url: None,
            email: "acme@example.com".to_string(),
            ssh_key: None,
            git_name: None,
            matches: Some(vec![format!("github.com/{login}/**")]),
            paths: None,
        }
    }

    /// A new account is appended as its own table, comments kept.
    #[test]
    fn add_appends_an_account_and_keeps_comments() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("accounts.toml");
        std::fs::write(&path, ACCOUNTS).expect("write");
        add_account(&path, ACCOUNTS, &row("Work", "acme-work")).expect("add");
        let text = std::fs::read_to_string(&path).expect("read");
        assert!(text.contains("name = \"Work\""), "{text}");
        assert!(text.contains("login = \"acme-work\""), "{text}");
        assert!(
            text.contains("# header comment"),
            "the file comment stays: {text}"
        );
        assert!(
            text.contains("# acme account"),
            "the field comment stays: {text}"
        );
        let config = Config::parse(&text).expect("parses");
        assert_eq!(config.accounts.len(), 2);
    }

    /// Deleting an account removes its table; the others and the comments stay.
    #[test]
    fn delete_removes_the_account_and_keeps_the_rest() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("accounts.toml");
        std::fs::write(&path, ACCOUNTS).expect("write");
        delete_account(&path, ACCOUNTS, 0).expect("delete");
        let text = std::fs::read_to_string(&path).expect("read");
        assert!(!text.contains("acme-user"), "{text}");
        assert!(
            text.contains("# header comment"),
            "the file comment stays: {text}"
        );
    }

    /// An invalid account (bad glob, empty login) is refused and the file
    /// is left untouched.
    #[test]
    fn an_invalid_new_account_is_refused() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("accounts.toml");
        std::fs::write(&path, ACCOUNTS).expect("write");
        let mut bad = row("Work", "");
        bad.matches = Some(vec!["github.com/[".to_string()]);
        assert!(add_account(&path, ACCOUNTS, &bad).is_err());
        assert_eq!(std::fs::read_to_string(&path).expect("read"), ACCOUNTS);
    }
}

#[cfg(test)]
mod gitlab_project_tests {
    use super::*;

    #[test]
    fn gitlab_projects_become_repo_rows() {
        let body = r#"[
            {
                "path_with_namespace": "acme/backend",
                "visibility": "private",
                "http_url_to_repo": "http://gitlab.example.com/acme/backend.git",
                "ssh_url_to_repo": "git@gitlab.example.com:acme/backend.git",
                "web_url": "http://gitlab.example.com/acme/backend",
                "last_activity_at": "2026-12-01T10:00:00Z",
                "description": "The backend",
                "archived": false,
                "forked_from_project": {"id": 3}
            },
            {
                "path_with_namespace": "acme/site",
                "visibility": "public",
                "http_url_to_repo": "http://gitlab.example.com/acme/site.git",
                "ssh_url_to_repo": "git@gitlab.example.com:acme/site.git",
                "web_url": "http://gitlab.example.com/acme/site",
                "updated_at": "2026-11-01T09:00:00Z",
                "description": null,
                "archived": true
            }
        ]"#;
        let repos = parse_gitlab_projects(body, "Company").expect("parsed");
        assert_eq!(repos.len(), 2);
        let first = &repos[0];
        assert_eq!(first.full_name, "acme/backend");
        assert!(first.private);
        assert!(first.fork);
        assert!(!first.archived);
        assert_eq!(
            first.clone_url,
            "http://gitlab.example.com/acme/backend.git"
        );
        assert_eq!(first.ssh_url, "git@gitlab.example.com:acme/backend.git");
        assert_eq!(first.updated_at, "2026-12-01T10:00:00Z");
        assert_eq!(first.description, "The backend");
        let second = &repos[1];
        assert!(!second.private, "public visibility is not private");
        assert!(second.archived);
        assert!(!second.fork);
        assert_eq!(second.description, "");
    }

    #[test]
    fn unreadable_gitlab_data_is_an_error_not_an_empty_list() {
        assert!(parse_gitlab_projects("not json", "Company").is_err());
        assert!(parse_gitlab_projects(r#"{"message":"401 Unauthorized"}"#, "Company").is_err());
    }
}
