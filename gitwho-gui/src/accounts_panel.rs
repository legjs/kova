//! Accounts panel state and the comment-preserving load/save it is built on.
//!
//! The panel itself is a thin view over [`AccountsState`]: the list of accounts
//! read from `accounts.toml` and the row currently being edited. All of the
//! behaviour worth testing lives in [`load_accounts`] and [`save_accounts`],
//! which are pure (filesystem in, filesystem out) and run offscreen.
//!
//! Mapping [`AccountRow`] to `gitwho::config::Account`: the row carries the
//! editable fields plus `url`, which the design spec lists among the fields a
//! gitea account must expose (github rejects it). `provider` is rendered as the
//! config's own lowercase string (`github` / `gitea`), so no second spelling is
//! invented here.

use std::path::{Path, PathBuf};

use gpui::{
    div, px, AnyElement, App, AppContext, Context, Entity, InteractiveElement, IntoElement,
    ParentElement, Render, StatefulInteractiveElement, Styled, Subscription, Window,
};
use gpuikit::elements::{
    button::button,
    label::label,
    list::{List, ListEntry},
    text_field::text_field,
    textarea::textarea,
};
use gpuikit::input::{InputState, InputStateEvent};
use gpuikit::layout::{h_stack, v_stack};
use toml_edit::Item;

use crate::config_edit::{load_document, parse_document, save_document, update_account_fields};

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

/// Everything the list needs to render.
#[derive(Debug, Clone)]
pub struct AccountsState {
    pub accounts: Vec<AccountRow>,
    pub selected: Option<usize>,
    pub dirty: bool,
}

impl AccountsState {
    fn empty() -> Self {
        Self {
            accounts: Vec::new(),
            selected: None,
            dirty: false,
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
    let config = gitwho::config::Config::parse(&text).map_err(|error| error.to_string())?;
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
    Ok((
        AccountsState {
            accounts,
            selected,
            dirty: false,
        },
        text,
    ))
}

/// The `[[accounts]]` table at `index`, if the document has one.
fn table_at(doc: &toml_edit::DocumentMut, index: usize) -> Option<&toml_edit::Table> {
    doc.get("accounts")
        .and_then(toml_edit::Item::as_array_of_tables)
        .and_then(|accounts| accounts.iter().nth(index))
}

/// Write `edited` over the account at `selected`, refusing to clobber external
/// edits (the file must still equal `baseline`).
pub fn save_accounts(
    path: &Path,
    baseline: &str,
    selected: usize,
    edited: &AccountRow,
) -> Result<(), String> {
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
    gitwho::config::Config::parse(&doc.to_string()).map_err(|error| error.to_string())?;

    save_document(&doc, path, baseline).map_err(edit_error)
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
fn edited_fields(row: &AccountRow) -> Vec<(&'static str, Item)> {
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

fn edit_error(error: crate::config_edit::EditError) -> String {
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

fn non_empty(value: &str) -> Option<String> {
    let value = value.trim();
    if value.is_empty() {
        None
    } else {
        Some(value.to_string())
    }
}

/// The non-empty, trimmed lines of a textarea field.
fn lines(value: &str) -> Vec<String> {
    value
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty())
        .map(str::to_string)
        .collect()
}

/// The same lines, joined for display in a textarea.
fn join_lines(values: Option<&[String]>) -> String {
    values.map(|values| values.join("\n")).unwrap_or_default()
}

/// A glob the user typed that does not parse.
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

/// The editable widgets, and what they currently say.
struct FormFields {
    name: Entity<InputState>,
    provider: Entity<InputState>,
    login: Entity<InputState>,
    url: Entity<InputState>,
    email: Entity<InputState>,
    ssh_key: Entity<InputState>,
    git_name: Entity<InputState>,
    matches: Entity<InputState>,
    paths: Entity<InputState>,
    /// Subscriptions to the inputs' `TextChanged` events.
    ///
    /// Held so the subscriptions live as long as the panel: dropping one
    /// unsubscribes it.
    _subscriptions: Vec<Subscription>,
}

impl FormFields {
    fn new(cx: &mut Context<AccountsPanel>) -> Self {
        Self {
            name: cx.new(InputState::new_singleline),
            provider: cx.new(InputState::new_singleline),
            login: cx.new(InputState::new_singleline),
            url: cx.new(InputState::new_singleline),
            email: cx.new(InputState::new_singleline),
            ssh_key: cx.new(InputState::new_singleline),
            git_name: cx.new(InputState::new_singleline),
            matches: cx.new(InputState::new_multiline),
            paths: cx.new(InputState::new_multiline),
            _subscriptions: Vec::new(),
        }
    }

    fn all(&self) -> [&Entity<InputState>; 9] {
        [
            &self.name,
            &self.provider,
            &self.login,
            &self.url,
            &self.email,
            &self.ssh_key,
            &self.git_name,
            &self.matches,
            &self.paths,
        ]
    }

    fn set(&self, field: &Entity<InputState>, value: &str, cx: &mut Context<AccountsPanel>) {
        // `set_content_silent`, not `set_content`: loading a row into the form
        // is the panel writing its own field, not the user typing. The panel
        // subscribes to `TextChanged` so it can recompute the dirty flag the
        // moment the user types; hearing its own writes back would make every
        // load look like an edit.
        field.update(cx, |state, cx| state.set_content_silent(value, cx));
    }

    fn load(&self, row: &AccountRow, cx: &mut Context<AccountsPanel>) {
        self.set(&self.name, &row.name, cx);
        self.set(&self.provider, &row.provider, cx);
        self.set(&self.login, &row.login, cx);
        self.set(&self.url, row.url.as_deref().unwrap_or(""), cx);
        self.set(&self.email, &row.email, cx);
        self.set(&self.ssh_key, row.ssh_key.as_deref().unwrap_or(""), cx);
        self.set(&self.git_name, row.git_name.as_deref().unwrap_or(""), cx);
        self.set(&self.matches, &join_lines(row.matches.as_deref()), cx);
        self.set(&self.paths, &join_lines(row.paths.as_deref()), cx);
    }

    fn clear(&self, cx: &mut Context<AccountsPanel>) {
        for field in self.all() {
            self.set(field, "", cx);
        }
    }

    /// Read the form back into a row.
    ///
    /// `matches` and `paths` are read as `Option<Vec<String>>` by asking the
    /// *loaded row* what the file said, and comparing it with what the field
    /// says now:
    ///
    /// * the file had no key, and the field is still empty -> `None`, so the
    ///   key stays out of the file;
    /// * the file had no key, and the field now has text -> `Some(..)`, so the
    ///   key is written;
    /// * the file had `match = []`, and the field is still empty -> `Some([])`,
    ///   so the explicit empty list survives;
    /// * the file had a key, and the field is now empty -> `Some([])`, because
    ///   the user emptied it, which is a statement they made.
    fn to_row(&self, loaded: &AccountRow, cx: &App) -> AccountRow {
        let read = |field: &Entity<InputState>| field.read(cx).content().to_string();
        AccountRow {
            name: read(&self.name),
            provider: read(&self.provider),
            login: read(&self.login),
            url: non_empty(&read(&self.url)),
            email: read(&self.email),
            ssh_key: non_empty(&read(&self.ssh_key)),
            git_name: non_empty(&read(&self.git_name)),
            matches: read_list(loaded.matches.as_ref(), &read(&self.matches)),
            paths: read_list(loaded.paths.as_ref(), &read(&self.paths)),
        }
    }
}

/// Read a list field back, keeping the difference between "absent" and
/// "explicitly empty".
fn read_list(loaded: Option<&Vec<String>>, current: &str) -> Option<Vec<String>> {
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

/// The accounts editor: a list on the left, the selected row's form on the
/// right. Loading and saving is delegated to [`load_accounts`] /
/// [`save_accounts`]; the only state kept here is what the widgets need.
pub struct AccountsPanel {
    path: Option<PathBuf>,
    baseline: String,
    state: AccountsState,
    fields: FormFields,
    error: Option<String>,
    status: Option<String>,
    /// The bad glob patterns in the form, by field.
    pattern_errors: Vec<PatternError>,
}

impl AccountsPanel {
    /// `path` is a `Result` so a home-directory lookup failure shows in the
    /// panel instead of aborting the app before its window exists.
    pub fn new(path: Result<PathBuf, String>, cx: &mut Context<Self>) -> Self {
        let fields = FormFields::new(cx);
        let mut panel = match path {
            Ok(path) => match load_accounts(&path) {
                Ok((state, baseline)) => Self {
                    path: Some(path),
                    baseline,
                    state,
                    fields,
                    error: None,
                    status: None,
                    pattern_errors: Vec::new(),
                },
                Err(error) => Self {
                    path: Some(path),
                    baseline: String::new(),
                    state: AccountsState::empty(),
                    fields,
                    error: Some(error),
                    status: None,
                    pattern_errors: Vec::new(),
                },
            },
            Err(error) => Self {
                path: None,
                baseline: String::new(),
                state: AccountsState::empty(),
                fields,
                error: Some(error),
                status: None,
                pattern_errors: Vec::new(),
            },
        };
        panel.subscribe_to_inputs(cx);
        panel.fill_form(cx);
        panel
    }

    /// Watch the form's inputs, so the dirty flag is right the moment the
    /// user types rather than at the next render.
    ///
    /// The flag gates the user's sense of whether their edit is safe. A
    /// banner that appears a frame late is a banner that is briefly wrong,
    /// and a wrong-and-quiet signal is worse than no signal (R8).
    fn subscribe_to_inputs(&mut self, cx: &mut Context<Self>) {
        let fields = self.fields.all().into_iter().cloned().collect::<Vec<_>>();
        for field in fields {
            let subscription = cx.subscribe(&field, |this, _field, event: &InputStateEvent, cx| {
                if matches!(event, InputStateEvent::TextChanged) {
                    this.refresh_dirty(cx);
                    cx.notify();
                }
            });
            self.fields._subscriptions.push(subscription);
        }
    }

    fn fill_form(&mut self, cx: &mut Context<Self>) {
        match self
            .state
            .selected
            .and_then(|index| self.state.accounts.get(index))
            .cloned()
        {
            Some(row) => self.fields.load(&row, cx),
            None => self.fields.clear(cx),
        }
    }

    /// The row the form is editing, if there is one.
    fn loaded_row(&self) -> Option<&AccountRow> {
        self.state
            .selected
            .and_then(|index| self.state.accounts.get(index))
    }

    /// Switch to another account.
    ///
    /// Refused while the form is dirty: switching would throw away what the
    /// user typed, and there is no way to get it back. The refusal is a
    /// message in the panel, not a silent no-op (R8).
    pub fn select(&mut self, index: usize, cx: &mut Context<Self>) -> Result<(), String> {
        // The dirty flag is recomputed here rather than trusted from the last
        // render: this is the moment the user's edits would be thrown away, so
        // it is the moment the flag has to be right.
        self.refresh_dirty(cx);
        if self.state.dirty {
            let message = "unsaved changes: save or discard them before switching accounts";
            self.status = None;
            self.error = Some(message.to_string());
            cx.notify();
            return Err(message.to_string());
        }
        let Some(row) = self.state.accounts.get(index).cloned() else {
            return Err(format!("no account at index {index}"));
        };
        self.state.selected = Some(index);
        self.state.dirty = false;
        self.error = None;
        self.status = None;
        self.fields.load(&row, cx);
        cx.notify();
        Ok(())
    }

    /// Re-read the file, discarding whatever the form holds.
    ///
    /// Refused while the form is dirty, for the same reason as [`Self::select`]:
    /// a reload that silently drops the user's edits is the worst of the
    /// three, because it looks like the file was re-read and the edits are
    /// simply gone.
    pub fn reload(&mut self, cx: &mut Context<Self>) -> Result<(), String> {
        self.refresh_dirty(cx);
        if self.state.dirty {
            let message = "unsaved changes: save or discard them before reloading";
            self.status = None;
            self.error = Some(message.to_string());
            cx.notify();
            return Err(message.to_string());
        }
        let Some(path) = self.path.clone() else {
            return Err("no accounts file to reload".to_string());
        };
        match load_accounts(&path) {
            Ok((state, baseline)) => {
                self.state = state;
                self.baseline = baseline;
                self.error = None;
                self.status = Some("Reloaded from disk.".to_string());
                self.fill_form(cx);
                cx.notify();
                Ok(())
            }
            Err(error) => {
                self.status = None;
                self.error = Some(error.clone());
                cx.notify();
                Err(error)
            }
        }
    }

    /// Recompute the dirty flag from what the form says now.
    ///
    /// The flag is never merely remembered from an earlier frame: it is
    /// recomputed from the form at every point it is read -- here, in
    /// [`Self::select`], in [`Self::reload`] and in [`Self::save`] -- so it
    /// cannot lag behind the edit it is meant to describe. The subscription
    /// to the inputs' `TextChanged` event exists to *notify* the moment the
    /// flag changes, not to keep it correct.
    fn refresh_dirty(&mut self, cx: &App) {
        let Some(loaded) = self.loaded_row().cloned() else {
            self.state.dirty = false;
            self.pattern_errors.clear();
            return;
        };
        let row = self.fields.to_row(&loaded, cx);
        self.pattern_errors = check_patterns(&row);
        self.state.dirty = row != loaded;
    }

    /// Whether the form holds edits that are not on disk.
    ///
    /// Recomputed from the form at the moment it is asked, so the answer
    /// cannot be stale.
    pub fn is_dirty(&self, cx: &App) -> bool {
        match self.loaded_row() {
            Some(loaded) => self.fields.to_row(loaded, cx) != *loaded,
            None => false,
        }
    }

    /// The message the panel is showing, if any.
    pub fn message(&self) -> Option<&str> {
        self.error.as_deref().or(self.status.as_deref())
    }

    /// Write the form to the file.
    pub fn save(&mut self, cx: &mut Context<Self>) {
        let (Some(path), Some(selected)) = (self.path.clone(), self.state.selected) else {
            return;
        };
        let Some(loaded) = self.loaded_row().cloned() else {
            return;
        };
        let row = self.fields.to_row(&loaded, cx);
        self.pattern_errors = check_patterns(&row);
        if !self.pattern_errors.is_empty() {
            // Do not write a file the library cannot resolve against: a bad
            // glob would only fail later, at resolve time, with nothing on
            // screen to say why (R8).
            self.status = None;
            self.error = Some(pattern_error_message(&self.pattern_errors));
            cx.notify();
            return;
        }
        match save_accounts(&path, &self.baseline, selected, &row) {
            Ok(()) => {
                if let Some(slot) = self.state.accounts.get_mut(selected) {
                    *slot = row;
                }
                self.state.dirty = false;
                match std::fs::read_to_string(&path) {
                    Ok(text) => {
                        self.baseline = text;
                        self.error = None;
                        self.status = Some("Saved.".to_string());
                    }
                    // The write landed, but the new baseline is unknown, so the
                    // next save will report a conflict rather than guess.
                    Err(error) => {
                        self.status = None;
                        self.error = Some(format!(
                            "saved, but re-reading {} failed: {error}",
                            path.display()
                        ));
                    }
                }
            }
            // Do not clear the form: the user's edits are still there to retry
            // or copy out, and the message says what went wrong (R8).
            Err(error) => {
                self.status = None;
                self.error = Some(error);
            }
        }
        cx.notify();
    }

    fn render_list(&self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        if self.state.accounts.is_empty() {
            return div()
                .p_2()
                .child("No accounts in accounts.toml.")
                .into_any_element();
        }
        let entries: Vec<ListEntry> = self
            .state
            .accounts
            .iter()
            .enumerate()
            .map(|(index, row)| {
                let title = format!("{}  ·  {}", row.name, row.provider);
                ListEntry::item(format!("account-{index}"), move |_window, _cx| {
                    div().px_2().child(title.clone()).into_any_element()
                })
                .selected(self.state.selected == Some(index))
                .on_click(cx.listener(move |this, _event, _window, cx| {
                    let _ = this.select(index, cx);
                }))
            })
            .collect();
        List::new("accounts-list", entries)
            .render(window, cx)
            .into_any_element()
    }

    fn render_form(&self, cx: &mut Context<Self>) -> AnyElement {
        if self.state.selected.is_none() {
            return div()
                .p_2()
                .child("Select an account to edit.")
                .into_any_element();
        }

        v_stack()
            .gap_3()
            .child(
                h_stack()
                    .gap_2()
                    .child(
                        button("save-account", "Save")
                            .disabled(self.state.selected.is_none())
                            .on_click(cx.listener(|this, _event, _window, cx| this.save(cx))),
                    )
                    .child(
                        button("reload-accounts", "Reload")
                            .disabled(self.path.is_none())
                            .on_click(cx.listener(|this, _event, _window, cx| {
                                let _ = this.reload(cx);
                            })),
                    ),
            )
            .child(field_block("Name", text_field(&self.fields.name, cx)))
            .child(field_block(
                "Provider (github / gitea)",
                text_field(&self.fields.provider, cx),
            ))
            .child(field_block("Login", text_field(&self.fields.login, cx)))
            .child(field_block(
                "URL (gitea only)",
                text_field(&self.fields.url, cx),
            ))
            .child(field_block("Email", text_field(&self.fields.email, cx)))
            .child(field_block(
                "SSH key (optional)",
                text_field(&self.fields.ssh_key, cx),
            ))
            .child(field_block(
                "git name (optional)",
                text_field(&self.fields.git_name, cx),
            ))
            .child(field_block(
                "Match globs (one per line)",
                textarea(&self.fields.matches, cx),
            ))
            .child(field_block(
                "Path prefixes (one per line)",
                textarea(&self.fields.paths, cx),
            ))
            .into_any_element()
    }
}

impl Render for AccountsPanel {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        // The banner is computed here, at the point it is read, rather than
        // remembered from an earlier frame: the flag is recomputed from the
        // form every time, so it cannot describe an edit that has already
        // been changed. The `TextChanged` subscription exists so the frame
        // that shows the new value happens immediately, not on the next
        // unrelated redraw.
        self.refresh_dirty(cx);
        let dirty = self.state.dirty;

        let mut root = v_stack().p_4().gap_3().size_full();
        if let Some(error) = &self.error {
            root = root.child(banner(true, &format!("Error: {error}")));
        }
        if let Some(status) = &self.status {
            root = root.child(banner(false, status));
        }
        if !self.pattern_errors.is_empty() {
            root = root.child(banner(true, &pattern_error_message(&self.pattern_errors)));
        }
        if dirty {
            root = root.child(banner(false, "Unsaved changes"));
        }
        root.child(
            h_stack()
                .gap_4()
                .flex_1()
                .items_start()
                .child(
                    div()
                        .w(px(260.))
                        .h_full()
                        .id("accounts-list-scroll")
                        .overflow_y_scroll()
                        .child(self.render_list(window, cx)),
                )
                .child(div().flex_1().child(self.render_form(cx))),
        )
    }
}

/// The message shown for the bad patterns in the form.
fn pattern_error_message(errors: &[PatternError]) -> String {
    let detail = errors
        .iter()
        .map(|error| {
            format!(
                "{} pattern {:?}: {}",
                error.field, error.pattern, error.reason
            )
        })
        .collect::<Vec<_>>()
        .join("; ");
    format!("invalid glob pattern: {detail}")
}

fn field_block(label_text: &str, input: impl IntoElement) -> impl IntoElement {
    v_stack()
        .gap_1()
        .child(label(label_text.to_string()))
        .child(input)
}

fn banner(is_error: bool, text: &str) -> impl IntoElement {
    let color = if is_error {
        gpui::rgb(0xcc3333)
    } else {
        gpui::rgb(0x338833)
    };
    div()
        .p_2()
        .rounded_md()
        .border_1()
        .text_color(color)
        .child(text.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    const SAMPLE: &str = "# my accounts\n[defaults]\naccount = \"Personal\"\n\n# personal acct\n[[accounts]]\nname = \"Personal\"\nprovider = \"github\"\nlogin = \"acme-user\"\nemail = \"acme@example.com\"\nmatch = [\"example.com/acme/**\"]\n";

    /// An account with no `match` and no `paths` key at all.
    const NO_LISTS: &str = "# my accounts\n[defaults]\naccount = \"Personal\"\n\n[[accounts]]\nname = \"Personal\"\nprovider = \"github\"\nlogin = \"acme-user\"\nemail = \"acme@example.com\"\n";

    /// An account whose `match` and `paths` are explicitly empty.
    const EMPTY_LISTS: &str = "# my accounts\n[defaults]\naccount = \"Personal\"\n\n[[accounts]]\nname = \"Personal\"\nprovider = \"github\"\nlogin = \"acme-user\"\nemail = \"acme@example.com\"\nmatch = []\npaths = []\n";

    fn temp_file(contents: &str) -> (tempfile::TempDir, std::path::PathBuf) {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("accounts.toml");
        std::fs::write(&path, contents).expect("write sample");
        (dir, path)
    }

    fn temp_sample() -> (tempfile::TempDir, std::path::PathBuf) {
        temp_file(SAMPLE)
    }

    #[gpui::test]
    async fn load_accounts_maps_the_sample(_cx: &gpui::TestAppContext) {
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
        assert!(!state.dirty);
    }

    /// The parsed config cannot tell an absent key from an empty one, so the
    /// row has to ask the document. This is the test that says which of the
    /// two it saw.
    #[gpui::test]
    async fn an_absent_match_key_is_not_an_empty_one(_cx: &gpui::TestAppContext) {
        let (_dir, path) = temp_file(NO_LISTS);
        let (state, _) = load_accounts(&path).expect("load");
        let row = &state.accounts[0];
        assert_eq!(row.matches, None, "the file has no match key at all");
        assert_eq!(row.paths, None, "the file has no paths key at all");
    }

    #[gpui::test]
    async fn an_explicitly_empty_match_key_is_an_empty_list(_cx: &gpui::TestAppContext) {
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
    #[gpui::test]
    async fn saving_an_untouched_account_keeps_absent_keys_absent(_cx: &gpui::TestAppContext) {
        let (_dir, path) = temp_file(NO_LISTS);
        let (state, baseline) = load_accounts(&path).expect("load");
        let row = state.accounts[0].clone();
        save_accounts(&path, &baseline, 0, &row).expect("save");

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
    #[gpui::test]
    async fn saving_a_cleared_match_key_writes_an_empty_list(_cx: &gpui::TestAppContext) {
        let (_dir, path) = temp_file(SAMPLE);
        let (state, baseline) = load_accounts(&path).expect("load");
        let mut row = state.accounts[0].clone();
        row.matches = Some(Vec::new());
        save_accounts(&path, &baseline, 0, &row).expect("save");

        let text = std::fs::read_to_string(&path).expect("read");
        assert!(
            text.contains("match = []"),
            "an emptied match list was not written: {text}"
        );
        gitwho::config::Config::parse(&text).expect("still parses");
    }

    /// An explicitly empty list in the file survives a save that did not
    /// touch it.
    #[gpui::test]
    async fn saving_an_untouched_account_keeps_an_empty_list_empty(_cx: &gpui::TestAppContext) {
        let (_dir, path) = temp_file(EMPTY_LISTS);
        let (state, baseline) = load_accounts(&path).expect("load");
        let row = state.accounts[0].clone();
        save_accounts(&path, &baseline, 0, &row).expect("save");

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

    #[gpui::test]
    async fn save_round_trips_and_keeps_comments(_cx: &gpui::TestAppContext) {
        let (_dir, path) = temp_sample();
        let (state, baseline) = load_accounts(&path).expect("load");
        let mut row = state.accounts[0].clone();
        row.login = "acme-other".to_string();
        save_accounts(&path, &baseline, 0, &row).expect("save");

        let text = std::fs::read_to_string(&path).expect("read");
        assert!(text.contains("# personal acct"), "comment lost: {text}");
        let config = gitwho::config::Config::parse(&text).expect("still parses");
        assert_eq!(config.accounts[0].login, "acme-other");

        let (reloaded, _) = load_accounts(&path).expect("reload");
        assert_eq!(reloaded.accounts[0].login, "acme-other");
    }

    #[gpui::test]
    async fn save_reports_conflict_on_external_change(_cx: &gpui::TestAppContext) {
        let (_dir, path) = temp_sample();
        let (state, baseline) = load_accounts(&path).expect("load");
        let mut row = state.accounts[0].clone();
        row.login = "acme-other".to_string();

        std::fs::write(&path, SAMPLE.replace("acme-user", "acme-external")).expect("external edit");

        let err = save_accounts(&path, &baseline, 0, &row).expect_err("conflict expected");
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

    /// Two accounts, so there is somewhere else to switch to.
    const TWO_ACCOUNTS: &str = "# my accounts\n[defaults]\naccount = \"Personal\"\n\n[[accounts]]\nname = \"Personal\"\nprovider = \"github\"\nlogin = \"acme-user\"\nemail = \"acme@example.com\"\nmatch = [\"example.com/acme/**\"]\n\n[[accounts]]\nname = \"Work\"\nprovider = \"gitea\"\nlogin = \"acme-work\"\nurl = \"https://git.example.com\"\nemail = \"acme@example.net\"\nmatch = [\"git.example.com/acme/**\"]\n";

    /// The panel, built offscreen: an entity with no window attached.
    ///
    /// `App::new` builds an entity without a window, so the panel's state can
    /// be driven without anything being drawn.
    fn panel(cx: &gpui::TestAppContext, path: &Path) -> gpui::Entity<AccountsPanel> {
        let path = path.to_path_buf();
        cx.update(|cx| cx.new(|cx| AccountsPanel::new(Ok(path), cx)))
    }

    /// Type into a field of the panel, the way the user would.
    ///
    /// `set_content` emits `TextChanged`, so this also exercises the
    /// subscription that keeps the dirty flag current.
    fn type_into(
        cx: &gpui::TestAppContext,
        panel: &gpui::Entity<AccountsPanel>,
        field: fn(&AccountsPanel) -> &gpui::Entity<InputState>,
        text: &str,
    ) {
        cx.update(|cx| {
            panel.update(cx, |panel, cx| {
                let entity = field(panel).clone();
                entity.update(cx, |state, cx| state.set_content(text, cx));
            })
        });
    }

    /// The login field of the panel.
    fn login_field(panel: &AccountsPanel) -> &gpui::Entity<InputState> {
        &panel.fields.login
    }

    /// Selecting another account while the form is dirty must be refused, and
    /// the form must keep what the user typed.
    ///
    /// The old behaviour reset the form from disk and set `dirty = false`,
    /// which threw the edit away and hid that it had.
    #[gpui::test]
    async fn selecting_another_account_while_dirty_is_refused(cx: &mut gpui::TestAppContext) {
        let (_dir, path) = temp_file(TWO_ACCOUNTS);
        let panel = panel(cx, &path);

        type_into(cx, &panel, login_field, "acme-edited");

        cx.update(|cx| {
            panel.update(cx, |panel, cx| {
                assert!(panel.is_dirty(cx), "the edit must be visible as dirty");
                let error = panel
                    .select(1, cx)
                    .expect_err("switching while dirty must be refused");
                assert!(
                    error.contains("unsaved changes"),
                    "the refusal must say why: {error}"
                );
                // The form still holds what the user typed.
                assert_eq!(
                    panel.fields.login.read(cx).content(),
                    "acme-edited",
                    "the user's edit was thrown away"
                );
                // And the selection did not move.
                assert_eq!(panel.state.selected, Some(0));
                // And the refusal is visible, not silent.
                let message = panel.message().expect("a message must be shown");
                assert!(
                    message.contains("unsaved changes"),
                    "the panel must show why the switch was refused: {message}"
                );
            })
        });
    }

    /// The same for a reload: it must not silently drop the edit.
    #[gpui::test]
    async fn reloading_while_dirty_is_refused(cx: &mut gpui::TestAppContext) {
        let (_dir, path) = temp_file(TWO_ACCOUNTS);
        let panel = panel(cx, &path);

        type_into(cx, &panel, login_field, "acme-edited");

        cx.update(|cx| {
            panel.update(cx, |panel, cx| {
                assert!(panel.is_dirty(cx));
                let error = panel
                    .reload(cx)
                    .expect_err("reloading while dirty must be refused");
                assert!(
                    error.contains("unsaved changes"),
                    "the refusal must say why: {error}"
                );
                assert_eq!(
                    panel.fields.login.read(cx).content(),
                    "acme-edited",
                    "the user's edit was thrown away by the reload"
                );
            })
        });
    }

    /// A clean form switches and reloads as before: the guard must not make
    /// the panel unusable.
    #[gpui::test]
    async fn selecting_another_account_when_clean_still_works(cx: &mut gpui::TestAppContext) {
        let (_dir, path) = temp_file(TWO_ACCOUNTS);
        let panel = panel(cx, &path);

        cx.update(|cx| {
            panel.update(cx, |panel, cx| {
                assert!(!panel.is_dirty(cx), "a freshly loaded form is not dirty");
                panel.select(1, cx).expect("a clean form may switch");
                assert_eq!(panel.state.selected, Some(1));
                assert_eq!(panel.fields.login.read(cx).content(), "acme-work");
            })
        });
    }

    /// The dirty flag must be right the moment the user types, not at the
    /// next render.
    ///
    /// The old code computed it only in `render`, so between the keystroke
    /// and the next frame the banner said "no unsaved changes" while the
    /// user's edit was already unsaved -- a wrong-and-quiet signal (R8).
    #[gpui::test]
    async fn the_dirty_flag_is_set_by_the_keystroke_that_causes_it(cx: &mut gpui::TestAppContext) {
        let (_dir, path) = temp_file(TWO_ACCOUNTS);
        let panel = panel(cx, &path);

        cx.update(|cx| {
            panel.update(cx, |panel, cx| {
                assert!(!panel.is_dirty(cx), "the form starts clean");
                assert!(!panel.state.dirty, "the stored flag starts clean");
            })
        });

        // The typing happens in its own update, exactly as a keystroke would.
        type_into(cx, &panel, login_field, "acme-edited");

        cx.update(|cx| {
            panel.update(cx, |panel, _cx| {
                assert!(
                    panel.state.dirty,
                    "the stored dirty flag must already be set by the input event, \
                     without waiting for a render"
                );
            })
        });
    }

    /// And it must go back to clean when the user undoes the edit.
    #[gpui::test]
    async fn the_dirty_flag_clears_when_the_edit_is_undone(cx: &mut gpui::TestAppContext) {
        let (_dir, path) = temp_file(TWO_ACCOUNTS);
        let panel = panel(cx, &path);

        type_into(cx, &panel, login_field, "acme-edited");
        cx.update(|cx| {
            panel.update(cx, |panel, _cx| {
                assert!(panel.state.dirty);
            })
        });

        type_into(cx, &panel, login_field, "acme-user");
        cx.update(|cx| {
            panel.update(cx, |panel, _cx| {
                assert!(
                    !panel.state.dirty,
                    "putting the text back must clear the dirty flag"
                );
            })
        });
    }

    /// Loading a row into the form must not look like an edit: the panel
    /// writes its own fields, and hearing its own writes as the user typing
    /// would mark a freshly loaded form dirty.
    #[gpui::test]
    async fn loading_a_row_does_not_make_the_form_dirty(cx: &mut gpui::TestAppContext) {
        let (_dir, path) = temp_file(TWO_ACCOUNTS);
        let panel = panel(cx, &path);

        cx.update(|cx| {
            panel.update(cx, |panel, cx| {
                panel
                    .select(1, cx)
                    .expect("switching is allowed when clean");
            })
        });

        cx.update(|cx| {
            panel.update(cx, |panel, _cx| {
                assert!(
                    !panel.state.dirty,
                    "switching accounts must not make the form dirty"
                );
            })
        });
    }
}
