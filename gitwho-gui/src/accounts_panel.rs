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
    ParentElement, Render, StatefulInteractiveElement, Styled, Window,
};
use gpuikit::elements::{
    button::button,
    label::label,
    list::{List, ListEntry},
    text_field::text_field,
    textarea::textarea,
};
use gpuikit::input::InputState;
use gpuikit::layout::{h_stack, v_stack};
use toml_edit::Item;

use crate::config_edit::{load_document, save_document, update_account_fields, EditError};

/// One editable account, as the list and form show it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AccountRow {
    pub name: String,
    pub provider: String,
    pub login: String,
    pub url: Option<String>,
    pub email: String,
    pub ssh_key: Option<String>,
    pub git_name: Option<String>,
    pub matches: Vec<String>,
    pub paths: Vec<String>,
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
pub fn load_accounts(path: &Path) -> Result<(AccountsState, String), String> {
    let text = std::fs::read_to_string(path)
        .map_err(|error| format!("cannot read {}: {error}", path.display()))?;
    let config = gitwho::config::Config::parse(&text).map_err(|error| error.to_string())?;
    let accounts: Vec<AccountRow> = config.accounts.iter().map(row_from_account).collect();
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

fn row_from_account(account: &gitwho::config::Account) -> AccountRow {
    AccountRow {
        name: account.name.clone(),
        provider: account.provider.name().to_string(),
        login: account.login.clone(),
        url: account.url.clone(),
        email: account.email.clone(),
        ssh_key: account.ssh_key.clone(),
        git_name: account.git_name.clone(),
        matches: account.match_patterns.clone(),
        paths: account.paths.clone(),
    }
}

fn edited_fields(row: &AccountRow) -> Vec<(&'static str, Item)> {
    vec![
        ("name", toml_edit::value(row.name.as_str())),
        ("provider", toml_edit::value(row.provider.as_str())),
        ("login", toml_edit::value(row.login.as_str())),
        ("url", optional_string(row.url.as_deref())),
        ("email", toml_edit::value(row.email.as_str())),
        ("sshKey", optional_string(row.ssh_key.as_deref())),
        ("gitName", optional_string(row.git_name.as_deref())),
        ("match", string_array(&row.matches)),
        ("paths", string_array(&row.paths)),
    ]
}

/// `Item::None` is omitted on serialization, which is how an optional field is
/// cleared without inventing an empty string (`url = ""` would make a github
/// account invalid).
fn optional_string(value: Option<&str>) -> Item {
    match value {
        Some(value) => toml_edit::value(value),
        None => Item::None,
    }
}

fn string_array(values: &[String]) -> Item {
    let mut array = toml_edit::Array::new();
    for value in values {
        array.push(value.as_str());
    }
    Item::Value(toml_edit::Value::Array(array))
}

fn edit_error(error: EditError) -> String {
    match error {
        EditError::Parse(error) => format!("accounts.toml is not valid: {error}"),
        EditError::Io(error) => format!("cannot read or write accounts.toml: {error}"),
        EditError::Conflict => {
            "conflict: accounts.toml changed on disk since it was loaded; reload before saving"
                .to_string()
        }
        EditError::NotFound => "account not found in accounts.toml".to_string(),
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

fn lines(value: &str) -> Vec<String> {
    value
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty())
        .map(str::to_string)
        .collect()
}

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
        field.update(cx, |state, cx| state.set_content(value, cx));
    }

    fn load(&self, row: &AccountRow, cx: &mut Context<AccountsPanel>) {
        self.set(&self.name, &row.name, cx);
        self.set(&self.provider, &row.provider, cx);
        self.set(&self.login, &row.login, cx);
        self.set(&self.url, row.url.as_deref().unwrap_or(""), cx);
        self.set(&self.email, &row.email, cx);
        self.set(&self.ssh_key, row.ssh_key.as_deref().unwrap_or(""), cx);
        self.set(&self.git_name, row.git_name.as_deref().unwrap_or(""), cx);
        self.set(&self.matches, &row.matches.join("\n"), cx);
        self.set(&self.paths, &row.paths.join("\n"), cx);
    }

    fn clear(&self, cx: &mut Context<AccountsPanel>) {
        for field in self.all() {
            self.set(field, "", cx);
        }
    }

    fn to_row(&self, cx: &App) -> AccountRow {
        let read = |field: &Entity<InputState>| field.read(cx).content().to_string();
        AccountRow {
            name: read(&self.name),
            provider: read(&self.provider),
            login: read(&self.login),
            url: non_empty(&read(&self.url)),
            email: read(&self.email),
            ssh_key: non_empty(&read(&self.ssh_key)),
            git_name: non_empty(&read(&self.git_name)),
            matches: lines(&read(&self.matches)),
            paths: lines(&read(&self.paths)),
        }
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
                },
                Err(error) => Self {
                    path: Some(path),
                    baseline: String::new(),
                    state: AccountsState::empty(),
                    fields,
                    error: Some(error),
                    status: None,
                },
            },
            Err(error) => Self {
                path: None,
                baseline: String::new(),
                state: AccountsState::empty(),
                fields,
                error: Some(error),
                status: None,
            },
        };
        panel.fill_form(cx);
        panel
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

    fn select(&mut self, index: usize, cx: &mut Context<Self>) {
        let Some(row) = self.state.accounts.get(index).cloned() else {
            return;
        };
        self.state.selected = Some(index);
        self.state.dirty = false;
        self.error = None;
        self.status = None;
        self.fields.load(&row, cx);
        cx.notify();
    }

    fn refresh_dirty(&mut self, cx: &App) {
        let dirty = match self
            .state
            .selected
            .and_then(|index| self.state.accounts.get(index))
        {
            Some(row) => self.fields.to_row(cx) != *row,
            None => false,
        };
        self.state.dirty = dirty;
    }

    fn save(&mut self, cx: &mut Context<Self>) {
        let (Some(path), Some(selected)) = (self.path.clone(), self.state.selected) else {
            return;
        };
        let row = self.fields.to_row(cx);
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

    fn reload(&mut self, cx: &mut Context<Self>) {
        let Some(path) = self.path.clone() else {
            return;
        };
        match load_accounts(&path) {
            Ok((state, baseline)) => {
                self.state = state;
                self.baseline = baseline;
                self.error = None;
                self.status = Some("Reloaded from disk.".to_string());
                self.fill_form(cx);
            }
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
                .on_click(cx.listener(move |this, _event, _window, cx| this.select(index, cx)))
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
                            .on_click(cx.listener(|this, _event, _window, cx| this.reload(cx))),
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
        self.refresh_dirty(cx);

        let mut root = v_stack().p_4().gap_3().size_full();
        if let Some(error) = &self.error {
            root = root.child(banner(true, &format!("Error: {error}")));
        }
        if let Some(status) = &self.status {
            root = root.child(banner(false, status));
        }
        if self.state.dirty {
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

    fn temp_sample() -> (tempfile::TempDir, std::path::PathBuf) {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("accounts.toml");
        std::fs::write(&path, SAMPLE).expect("write sample");
        (dir, path)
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
        assert_eq!(row.matches, vec!["example.com/acme/**".to_string()]);
        assert!(row.ssh_key.is_none());
        assert!(row.git_name.is_none());
        assert!(row.url.is_none());
        assert!(row.paths.is_empty());
        assert_eq!(state.selected, Some(0));
        assert!(!state.dirty);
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
}
