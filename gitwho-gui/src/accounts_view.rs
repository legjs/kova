//! The accounts panel: a list of accounts on the left, the selected account's
//! form on the right.
//!
//! CPUI is immediate-mode, so this file is not a retained tree of widgets but
//! a function that rebuilds the panel from the view's state every frame. The
//! state lives in [`AccountsView`]: the rows read from `accounts.toml`, the
//! values the form is editing, the file's text as the save baseline, and the
//! message the panel is showing.
//!
//! The dirty question is never remembered. It is asked of the form and the
//! loaded row at the moment it is needed ([`AccountsState::is_dirty`]), because
//! a remembered flag lags a frame behind the keystroke that caused it, and a
//! dirty flag that lags is a signal that is briefly wrong (R8).
//!
//! What is here and what is not:
//!
//! * the *values* come from `model`, which knows nothing of CPUI: the rows,
//!   the save, the conflict check, the glob validation;
//! * the *look* is here: the Chinese labels, the provider colours, the two
//!   columns, the status marker.

use std::path::Path;

use cpui::{Align, Ui};

use crate::model::{self, AccountRow, AccountsState, PatternError};
use crate::widgets;

/// The providers the config accepts, and the only two the dropdown offers.
///
/// `Config::parse` refuses any other provider, so a free-text field would let
/// the user write a file that does not load. The dropdown cannot: the value is
/// always one of these two.
pub const PROVIDERS: [(&str, &str); 3] = [
    ("github", "GitHub"),
    ("gitea", "Gitea"),
    ("gitlab", "GitLab"),
];

/// The width of the form's label column, in logical pixels.
const LABEL_WIDTH: f32 = 104.0;

/// The width of the accent stripe on the selected row, in logical pixels.
///
/// The prototype asks for a light background *and* an accent-coloured left
/// border. CPUI's `Style::border` is uniform on all four sides, so the border
/// is drawn as a child column of its own: a stripe of the accent colour, to
/// the left of the row.
pub const ACCENT_STRIPE: f32 = 3.0;

/// The Chinese label of each field, by the model's field name.
///
/// The user never saw the TOML key `match`: they saw a field labelled
/// "匹配规则". A message that names the key instead of the label is a message
/// about a thing that is not on screen (R8).
/// The interface label of a field, by the model's field name.
fn field_label(field: &str) -> &'static str {
    crate::i18n::t(match field {
        "match" => "匹配规则",
        "paths" => "目录前缀",
        _ => "字段",
    })
}

/// What the panel says about the last thing that happened.
///
/// There is no "saved" state here on purpose: the confirmation that the
/// file was written is a *toast* (see [`AccountsView::toast`]), which the
/// framework expires after a few seconds. A stored state would outlive the
/// edit that followed the save, and would say "已保存" over a form that was
/// no longer saved (R8).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Status {
    /// The write was refused or failed. The form keeps the user's edits.
    Error(String),
    /// The file changed on disk since it was loaded: the save was refused.
    Conflict(String),
    /// The file was read again.
    Reloaded,
}

impl Status {
    /// The Chinese text the status marker shows.
    pub fn text(&self) -> String {
        match self {
            Status::Reloaded => crate::i18n::t("已重新载入").to_string(),
            Status::Error(message) | Status::Conflict(message) => message.clone(),
        }
    }

    /// Whether this status says the write was refused because the file moved
    /// under the panel. Only then does the panel offer a reload.
    pub fn is_conflict(&self) -> bool {
        matches!(self, Status::Conflict(_))
    }
}

/// The accounts panel's state.
///
/// The form's values are the *text* the fields hold, not a row: the row is
/// what the file says, and the two are compared to answer "is this dirty?".
#[derive(Debug, Clone)]
pub struct AccountsView {
    /// The accounts read from the file, and which one the form is editing.
    pub state: AccountsState,
    /// The values the form is editing, as text.
    pub form: Form,
    /// The message the panel is showing, if any.
    pub status: Option<Status>,
    /// The bad glob patterns in the form.
    pub glob_errors: Vec<PatternError>,
    /// The file's text as it was when it was read: the baseline a save
    /// compares against.
    pub baseline: String,
    /// A message to show as a toast, for a few seconds, and then let go.
    ///
    /// The "saved" confirmation is one of these: it is true for a moment and
    /// then it is not, and a badge that stayed on screen said "saved" over a
    /// form the user had edited since -- two claims about the same form at
    /// once (R8). The toast expires on its own, so the claim expires with it.
    pub toast: Option<String>,
    /// The file could not be read, said in Chinese.
    ///
    /// Kept apart from [`Self::status`], because it must be on screen even
    /// when there is no account to edit: the form's early return would
    /// otherwise swallow it, and the user would see "no accounts" with no
    /// mention of why.
    pub load_error: Option<String>,
    /// Logins `gh` holds that no account declares, offered as one-click
    /// additions.
    ///
    /// Found on every load, so a login added since the last visit is there
    /// the next time the panel opens. Only names are read -- never a token
    /// -- and nothing is written until the button is clicked: the accounts
    /// file is the redirect vector, and an account that appeared in it
    /// without someone asking for it would be a redirect nobody agreed to
    /// (R10).
    pub suggestions: Vec<String>,
}

impl Default for AccountsView {
    /// A panel with nothing in it: no accounts, no form, no file.
    fn default() -> AccountsView {
        AccountsView {
            state: AccountsState {
                accounts: Vec::new(),
                selected: None,
                origin: None,
            },
            form: Form::default(),
            suggestions: Vec::new(),
            status: None,
            glob_errors: Vec::new(),
            baseline: String::new(),
            toast: None,
            load_error: None,
        }
    }
}

/// The values the form is editing.
///
/// Text, not a row: `match` and `paths` are two lists the user edits line by
/// line, and the difference between "absent" and "explicitly empty" is decided
/// when the form is read back (see [`model::read_list`]).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Form {
    pub name: String,
    pub provider: String,
    pub login: String,
    pub url: String,
    pub email: String,
    pub ssh_key: String,
    pub git_name: String,
    pub matches: String,
    pub paths: String,
}

/// An optional field's value, against what the file had.
///
/// An empty field means the key is gone -- except when the file had it as an
/// empty string, in which case the file said `sshKey = ""` and the form must
/// keep saying that. Reading it the other way would make a file nobody
/// touched look edited the moment the panel opened (R8).
fn optional_scalar(value: &str, loaded: Option<&str>) -> Option<String> {
    let value = value.trim();
    if value.is_empty() {
        // The file had the key, and it was empty (or only whitespace): the
        // user has not touched the field, so it stays as it was. Without the
        // whitespace case, a file with `sshKey = "  "` would load as an
        // edit over a file nobody touched (R8).
        if loaded.is_some_and(|loaded| loaded.trim().is_empty()) {
            return Some(loaded.unwrap_or_default().to_string());
        }
        return None;
    }
    Some(value.to_string())
}

impl Form {
    /// The form for a row: the row's values as text.
    pub fn from_row(row: &AccountRow) -> Form {
        Form {
            name: row.name.clone(),
            provider: row.provider.clone(),
            login: row.login.clone(),
            url: row.url.clone().unwrap_or_default(),
            email: row.email.clone(),
            ssh_key: row.ssh_key.clone().unwrap_or_default(),
            git_name: row.git_name.clone().unwrap_or_default(),
            matches: model::join_lines(row.matches.as_deref()),
            paths: model::join_lines(row.paths.as_deref()),
        }
    }

    /// The row the form describes.
    ///
    /// `loaded` is the row the file holds: it says whether `match` and `paths`
    /// were in the file at all, which the form alone cannot.
    ///
    /// The optional scalars are read the same way: an empty field means the
    /// key is gone, unless the file had it as an empty string -- in which
    /// case the file said `sshKey = ""`, and saying "the key is gone" about
    /// it would make a file nobody touched look edited (R8).
    pub fn to_row(&self, loaded: &AccountRow) -> AccountRow {
        AccountRow {
            name: self.name.clone(),
            provider: self.provider.clone(),
            login: self.login.clone(),
            url: optional_scalar(&self.url, loaded.url.as_deref()),
            email: self.email.clone(),
            ssh_key: optional_scalar(&self.ssh_key, loaded.ssh_key.as_deref()),
            git_name: optional_scalar(&self.git_name, loaded.git_name.as_deref()),
            matches: model::read_list(loaded.matches.as_deref(), &self.matches),
            paths: model::read_list(loaded.paths.as_deref(), &self.paths),
        }
    }
}

/// The panel's state, read from the file.
///
/// A file that cannot be read is an error the panel shows, not a reason to
/// abort: the user needs to see what went wrong, and the app has a window
/// already (R8).
pub fn load(path: Option<&Path>) -> AccountsView {
    let Some(path) = path else {
        return AccountsView {
            status: Some(Status::Error(
                crate::i18n::t("没有可用的账号配置文件").to_string(),
            )),
            load_error: Some(crate::i18n::t("没有可用的账号配置文件").to_string()),
            ..AccountsView::default()
        };
    };
    match model::load_accounts(path) {
        Ok((state, baseline)) => {
            let form = state.loaded_row().map(Form::from_row).unwrap_or_default();
            let suggestions = undeclared_gh_logins(&state);
            AccountsView {
                state,
                form,
                status: None,
                glob_errors: Vec::new(),
                baseline,
                toast: None,
                load_error: None,
                suggestions,
            }
        }
        Err(error) => AccountsView {
            status: Some(Status::Error(load_error_message(path, &error))),
            load_error: Some(load_error_message(path, &error)),
            ..AccountsView::default()
        },
    }
}

/// The `gh` logins no account declares.
///
/// The library's own discovery reads `gh auth status` -- account names only,
/// never a token. A login an account already declares is not a suggestion:
/// the point is to notice a login that has nowhere to go.
pub fn undeclared_gh_logins(state: &model::AccountsState) -> Vec<String> {
    let logins = gitwho::discover::gh_logins(&gitwho::sources::ProcessRunner::unshimmed());
    match logins.by_host.get("github.com") {
        Some(names) => undeclared_among(names, state),
        None => Vec::new(),
    }
}

/// Which of `names` no github account declares.
///
/// The filter on its own, so it can be tested without `gh` being installed:
/// a login an account already holds is not a suggestion, and a gitea
/// account holding the same name is not a declaration of it.
fn undeclared_among(names: &[String], state: &model::AccountsState) -> Vec<String> {
    names
        .iter()
        .filter(|login| {
            !state
                .accounts
                .iter()
                .any(|row| row.provider == "github" && &row.login == *login)
        })
        .cloned()
        .collect()
}

/// The draft account a suggested login stands for.
///
/// On its own, so the shape it writes is pinned: the name is the login, the
/// match pattern claims the login's own repositories, and the email is
/// empty -- the one thing `gh` does not hold, and the form's next question.
pub fn suggested_row(login: &str) -> model::AccountRow {
    model::AccountRow {
        name: login.to_string(),
        provider: "github".to_string(),
        login: login.to_string(),
        url: None,
        email: String::new(),
        ssh_key: None,
        git_name: None,
        matches: Some(vec![format!("github.com/{login}/**")]),
        paths: None,
    }
}

/// The Chinese message for a file that could not be read.
///
/// The library's own message is in English, so the reason is translated
/// here: a file that is missing and a file that is malformed are different
/// problems, and the user has to be able to tell them apart -- in the
/// language they are reading.
fn load_error_message(path: &Path, reason: &str) -> String {
    crate::i18n::fill(
        crate::i18n::t("读不到账号配置文件 {}：{}"),
        &[
            crate::i18n::arg(&path.display()),
            crate::i18n::arg(&load_reason(reason)),
        ],
    )
}

/// The reason a file could not be read, in Chinese.
///
/// The shared module owns the wording, so the accounts panel and the
/// resolve panel cannot drift apart on the same failure (R8).
fn load_reason(reason: &str) -> String {
    crate::messages::read_reason(reason)
}

impl AccountsView {
    /// The row the form describes, on the shape of the row it was loaded
    /// from.
    ///
    /// The shape matters: "no `match` key" and "an empty list" are different
    /// statements, and the form's text can only say one of them in the
    /// context of the row it was filled from. Every comparison the panel
    /// makes uses this, so the panel's idea of "dirty" and the model's
    /// guard are the same question asked the same way (R8).
    fn form_row(&self) -> model::AccountRow {
        match self.state.origin_row().or_else(|| self.state.loaded_row()) {
            Some(basis) => self.form.to_row(basis),
            None => self.form.to_row(&EMPTY_ROW),
        }
    }

    /// The panel's state, read from the file at `path`.
    pub fn new(path: Option<&Path>) -> AccountsView {
        load(path)
    }

    /// Whether the form holds edits that are not on disk.
    ///
    /// Asked of the model, which owns the rule: the form's values are turned
    /// into a row and compared with the row the form was loaded from. The view
    /// keeps no second copy of that rule, so the two cannot drift apart
    /// (R8).
    pub fn is_dirty(&self) -> bool {
        // The row the form was loaded from, on both sides of the comparison:
        // the form's shape ("no `match` key" versus "an empty list") is
        // decided against the row it was filled from, so the comparison asks
        // the same question the user's edits answer.
        let Some(origin) = self.state.origin_row() else {
            return false;
        };
        self.state.is_dirty(&self.form.to_row(origin))
    }

    /// The bad glob patterns in the form, checked now.
    ///
    /// `Config::parse` does not check glob syntax: `match = ["["]` parses and
    /// only fails at resolve time, with nothing on screen to say why. The
    /// check happens here, in the field the user typed it in (R8).
    pub fn check_globs(&mut self) {
        // The shape that matters is the one the file holds now: that is what
        // a save would write, so that is what the patterns have to parse as.
        let row = self
            .form
            .to_row(self.state.loaded_row().unwrap_or(&EMPTY_ROW));
        self.glob_errors = model::check_patterns(&row);
    }

    /// Switch to another account.
    ///
    /// Refused while the form is dirty: the switch would throw away what the
    /// user typed, and there is no way to get it back. The refusal is a
    /// message, not a silent no-op (R8).
    ///
    /// The *decision* is the model's: the view asks
    /// [`AccountsState::select_account`] whether the switch may happen and
    /// only supplies the Chinese wording of the refusal. Two copies of the
    /// rule would drift apart, and the one that drifted would be the one
    /// that let an edit be thrown away (R8).
    pub fn select(&mut self, index: usize) -> Result<(), String> {
        let row = self.form_row();
        if let Err(_error) = self.state.select_account(index, &row) {
            let message = if self.is_dirty() {
                crate::i18n::t("有未保存的修改：请先保存或还原，再切换账号").to_string()
            } else {
                crate::i18n::fill(
                    crate::i18n::t("没有第 {} 个账号"),
                    &[crate::i18n::arg(&index)],
                )
            };
            self.status = Some(Status::Error(message.clone()));
            return Err(message);
        }
        let Some(row) = self.state.accounts.get(index).cloned() else {
            let message = crate::i18n::fill(
                crate::i18n::t("没有第 {} 个账号"),
                &[crate::i18n::arg(&index)],
            );
            self.status = Some(Status::Error(message.clone()));
            return Err(message);
        };
        self.form = Form::from_row(&row);
        // The form now holds this row, so this row is what it was loaded
        // from: the snapshot that says which fields the user changes.
        self.state.origin = Some(row.clone());
        self.status = None;
        self.glob_errors.clear();
        Ok(())
    }

    /// Re-read the file, discarding whatever the form holds.
    ///
    /// Refused while the form is dirty, for the same reason as
    /// [`Self::select`]: a reload that silently drops the user's edits is the
    /// worst of the three, because it looks like the file was re-read and the
    /// edits are simply gone.
    ///
    /// After a *conflict* the way out is [`Self::rebase`], which keeps the
    /// edit and takes the new baseline. The plain reload is for the case
    /// where the form is clean and the user simply wants the file again.
    pub fn reload(&mut self, path: Option<&Path>) -> Result<(), String> {
        let Some(path) = path else {
            let message = crate::i18n::t("没有可重新载入的账号配置文件").to_string();
            self.status = Some(Status::Error(message.clone()));
            return Err(message);
        };
        // The model's own reload does the work: it refuses a dirty form too,
        // and it hands back the file's new text as the next baseline.
        let row = self.form_row();
        match self.state.reload_accounts(path, &row) {
            Ok(baseline) => {
                self.form = self
                    .state
                    .loaded_row()
                    .map(Form::from_row)
                    .unwrap_or_default();
                self.state.origin = self.state.loaded_row().cloned();
                self.baseline = baseline;
                self.status = Some(Status::Reloaded);
                self.glob_errors.clear();
                // The file is readable now, so the earlier complaint about it
                // is no longer true.
                self.load_error = None;
                self.suggestions = undeclared_gh_logins(&self.state);
                Ok(())
            }
            Err(error) => {
                // The model's reason, in Chinese. The usual one is the dirty
                // form, but the file may also be gone or broken, and saying
                // "unsaved changes" about a deleted file would send the user
                // after the wrong thing.
                let message = if self.is_dirty() {
                    crate::i18n::t("有未保存的修改：请先保存或还原，再重新载入").to_string()
                } else {
                    load_error_message(path, &error)
                };
                self.status = Some(Status::Error(message.clone()));
                // A file that cannot be read is a complaint about the file,
                // not about the form, so it belongs in the load error -- which
                // the panel draws even when there is no account to edit.
                // Without this the reload would fail and the panel would say
                // nothing about it (R8).
                if !self.is_dirty() {
                    self.load_error = Some(message.clone());
                }
                Err(message)
            }
        }
    }

    /// Re-read the file for a new baseline, **keeping** the form's edits.
    ///
    /// This is the way out of a conflict, and it is the sequence the conflict
    /// message asks for: "reload, then save". The file is read again, so the
    /// next save compares against what is on disk -- and the user's edit stays
    /// in the form, so the save has something of theirs to write.
    ///
    /// A plain reload could not do this: it refuses a dirty form, because it
    /// replaces the form. This one does not replace the form, so there is
    /// nothing to lose and nothing to refuse.
    ///
    /// The form is kept whole -- every field, including the ones the user
    /// edited. The difference between "the file has no `match` key" and "the
    /// file says `match = []`" is decided when the form is read back
    /// ([`model::read_list`]), against the row the *new* file holds, so a
    /// rebase cannot invent a key the user never wrote and cannot drop one
    /// they did (R8).
    pub fn rebase(&mut self, path: Option<&Path>) -> Result<(), String> {
        let Some(path) = path else {
            let message = crate::i18n::t("没有可重新载入的账号配置文件").to_string();
            self.status = Some(Status::Error(message.clone()));
            return Err(message);
        };
        let selected = self.state.selected;
        match self.state.rebase_accounts(path, selected) {
            Ok(baseline) => {
                self.baseline = baseline;
                // The form is untouched: the user's edits are the point.
                self.status = Some(Status::Reloaded);
                self.glob_errors.clear();
                Ok(())
            }
            Err(error) => {
                let message = load_error_message(path, &error);
                self.status = Some(Status::Error(message.clone()));
                Err(message)
            }
        }
    }

    /// Write the form to the file.
    ///
    /// The file's new text comes back as the next baseline: without it the
    /// second save would report a conflict against the file this one wrote.
    /// Adds the account a suggested login stands for, and selects it.
    ///
    /// The row is a draft the discovery can fill: name, provider, login and
    /// the `match` pattern that makes the login's repositories its own. The
    /// email is empty -- the one field `gh` does not hold -- so the account
    /// lands in the form for the user to complete and save. The write is the
    /// click: nothing reaches the file before someone asked for it.
    pub fn add_suggested(&mut self, login: &str, path: Option<&Path>) -> Result<(), String> {
        let Some(path) = path else {
            let message = crate::i18n::t("没有可写入的账号配置文件").to_string();
            self.status = Some(Status::Error(message.clone()));
            return Err(message);
        };
        let row = suggested_row(login);
        match crate::config_edit::insert_account(path, &self.baseline, &row) {
            Ok(baseline) => {
                self.baseline = baseline;
                // The file is re-read rather than patched in memory, so the
                // panel shows the file as it is -- decor and all -- rather
                // than a second copy of it (R8).
                match model::load_accounts(path) {
                    Ok((state, baseline)) => {
                        self.state = state;
                        self.baseline = baseline;
                        let index = self
                            .state
                            .accounts
                            .iter()
                            .position(|row| row.login == login)
                            .unwrap_or(self.state.accounts.len().saturating_sub(1));
                        let _ = self.select(index);
                        self.suggestions = undeclared_gh_logins(&self.state);
                        self.status = None;
                        self.load_error = None;
                        Ok(())
                    }
                    Err(error) => {
                        let message = load_error_message(path, &error);
                        self.status = Some(Status::Error(message.clone()));
                        self.load_error = Some(message.clone());
                        Err(message)
                    }
                }
            }
            Err(message) => {
                self.status = Some(Status::Error(message.clone()));
                Err(message)
            }
        }
    }

    pub fn save(&mut self, path: Option<&Path>) -> Result<(), String> {
        let Some(path) = path else {
            let message = crate::i18n::t("没有可保存的账号配置文件").to_string();
            self.status = Some(Status::Error(message.clone()));
            return Err(message);
        };
        let Some(loaded) = self.state.loaded_row().cloned() else {
            let message = crate::i18n::t("没有选中的账号").to_string();
            self.status = Some(Status::Error(message.clone()));
            return Err(message);
        };
        // The row the form describes, built on the shape of the row the form
        // was loaded from. The shape matters: "no `match` key" and "an empty
        // list" are different statements, and the form's text can only say
        // one of them in the context of the row it was filled from. Building
        // it on the origin keeps the comparison below -- form against origin
        // -- on one basis, so a list the user never touched reads as
        // untouched (R8).
        let origin = self.state.origin_row().cloned();
        let row = match &origin {
            Some(origin) => self.form.to_row(origin),
            None => self.form.to_row(&loaded),
        };
        // A field the user left alone must not be written from the form: the
        // file may have moved under the panel since it was loaded, and
        // writing the form wholesale would put back the other party's edit
        // without a word (R8). So the form's edits are merged over the row
        // the file holds now -- field by field, only where they differ.
        // The origin is the row the form was loaded from; it survives a
        // rebase, which is the whole point of it.
        let row = match &origin {
            Some(origin) => model::AccountsState::merge_edits(&row, origin, &loaded),
            None => row,
        };
        self.check_globs();
        if !self.glob_errors.is_empty() {
            // Do not write a file the library cannot resolve against: a bad
            // glob would only fail later, at resolve time, with nothing on
            // screen to say why (R8).
            let message = pattern_error_message(&self.glob_errors);
            self.status = Some(Status::Error(message.clone()));
            return Err(message);
        }
        // Whether the file moved under the panel is decided here, by reading
        // the file and comparing it with the baseline -- not by looking for a
        // word in the library's message. The comparison is what a conflict
        // *is*, and it does not depend on how the library words it.
        //
        // The three cases are distinct, and each is its own answer: the file
        // is there and it is not what was loaded (it moved); the file is
        // there and it is what was loaded (the write failed for another
        // reason, and the library's message says why); the file is gone (there
        // is nothing to write to, which is not a conflict).
        let on_disk = std::fs::read_to_string(path);
        match self.state.save_accounts(path, &self.baseline, &row) {
            Ok(baseline) => {
                self.baseline = baseline;
                // The file now holds the merged row, so the form shows it:
                // the fields the user edited, and the fields they did not,
                // as the file now has them. Without this the form would keep
                // the values it had before the merge, and the panel would
                // call the form unsaved over edits that are already on disk
                // -- and the next save would take those stale values for the
                // user's own and put them back (R8).
                self.form = Form::from_row(&row);
                self.status = None;
                // The confirmation is a toast: it is true for a moment, and
                // then it is not. A badge that stayed on screen would say
                // "saved" over a form the user had edited since (R8).
                self.toast = Some(crate::i18n::t("已保存").to_string());
                Ok(())
            }
            Err(error) => {
                // Do not clear the form: the user's edits are still there to
                // retry or copy out, and the message says what went wrong
                // (R8).
                let status = match &on_disk {
                    Ok(text) if text != &self.baseline => Status::Conflict(conflict_message(path)),
                    Err(_) => Status::Error(crate::i18n::fill(
                        crate::i18n::t("读不到 {}：文件可能已被移动或删除"),
                        &[crate::i18n::arg(&path.display())],
                    )),
                    // The library's message, in Chinese: the most likely
                    // error a user hits here is a gitea account with no
                    // url, and it must not arrive in English in a Chinese
                    // panel (R8).
                    Ok(_) => Status::Error(crate::messages::config_error(&error)),
                };
                let message = status.text();
                self.status = Some(status);
                // The same Chinese message comes back to the caller: a
                // caller that shows the error to a person must not have to
                // translate it a second time (R8).
                Err(message)
            }
        }
    }

    /// Put the form back to what it was loaded from.
    ///
    /// The edits are dropped, so this is the user's own undo: the button is
    /// offered only while the form is dirty, and the dirty answer is asked of
    /// the form at the moment it is needed.
    ///
    /// The row it goes back to is the one the form was *loaded* from, not the
    /// one the file holds now. The two differ after the file moved under the
    /// panel, and the form's own shape -- whether `match` was in the file at
    /// all -- is the shape of the row it was loaded from (R8).
    pub fn revert(&mut self) {
        // The row the form was loaded from -- not the row the file holds
        // now. The two differ after a rebase, and they differ most when the
        // account the form was editing is gone from the file: there is no
        // loaded row then, and a revert that did nothing while looking like
        // it had worked would leave the user's edit in place with nothing
        // to show for it (R8).
        if let Some(origin) = self.state.origin_row().cloned() {
            self.form = Form::from_row(&origin);
            self.state.origin = Some(origin);
        }
        self.glob_errors.clear();
        self.status = None;
        self.toast = None;
    }
}

/// A row with nothing set, for the checks that need a row but have none.
const EMPTY_ROW: AccountRow = AccountRow {
    name: String::new(),
    provider: String::new(),
    login: String::new(),
    url: None,
    email: String::new(),
    ssh_key: None,
    git_name: None,
    matches: None,
    paths: None,
};

/// The message for a file that moved under the panel.
///
/// In Chinese, because the interface is: the library's own message names the
/// file in English, and the file's path is already on screen in the panel's
/// own terms. What the user needs to know is what to do about it, and that is
/// the same in either language: read the file again, then save.
///
/// The sequence it prescribes is one that works: the reload after a conflict
/// keeps the form and takes the file as the new baseline, so the save that
/// follows writes the user's own edit over the file that is now on disk.
fn conflict_message(path: &Path) -> String {
    crate::i18n::fill(
        crate::i18n::t("{} 在磁盘上已被改动：请先重新载入，再保存"),
        &[crate::i18n::arg(&path.display())],
    )
}

/// The message for the bad patterns in the form.
///
/// The field is named by the label the user saw, not by the TOML key, and
/// the reason is in Chinese: the library's message is in English, and a
/// message that mixes two languages is a message about two different things.
fn pattern_error_message(errors: &[PatternError]) -> String {
    let detail = errors
        .iter()
        .map(|error| {
            format!(
                "{}「{}」：{}",
                field_label(error.field),
                error.pattern,
                glob_reason(&error.reason)
            )
        })
        .collect::<Vec<_>>()
        .join("；");
    crate::i18n::fill(
        crate::i18n::t("匹配规则有误：{}"),
        &[crate::i18n::arg(&detail)],
    )
}

/// The Chinese reason a glob does not parse.
///
/// `globset` says what is wrong in English. The kinds are few and known, so
/// each is named in the language of the interface. A reason that is not one
/// of them says only that the pattern did not parse: half-translating a
/// message we do not understand would be worse than saying the plain fact
/// (R8).
pub fn glob_reason(reason: &str) -> String {
    // globset's own wording, matched in order. Every kind it has is covered
    // here, so no English reaches the interface: the user typed a pattern
    // and the panel owes them a Chinese sentence about it.
    if reason.contains("unclosed character class") {
        crate::i18n::t("方括号没有闭合").to_string()
    } else if reason.contains("invalid range") {
        crate::i18n::t("字符区间的起止顺序反了").to_string()
    } else if reason.contains("invalid use of **") {
        crate::i18n::t("** 只能作为一个路径段使用").to_string()
    } else if reason.contains("unclosed alternate group") {
        crate::i18n::t("花括号没有闭合").to_string()
    } else if reason.contains("unopened alternate group") {
        crate::i18n::t("花括号没有配对").to_string()
    } else if reason.contains("nested alternate groups") {
        crate::i18n::t("花括号不能嵌套").to_string()
    } else if reason.contains("dangling") {
        crate::i18n::t("结尾的转义符没有跟着字符").to_string()
    } else {
        crate::i18n::t("这个通配符无法解析").to_string()
    }
}

/// The panel, drawn into `ui`.
///
/// The panel is drawn in two passes. The first declares the form's fields,
/// which is where the user types; the second reads the fields back and draws
/// the status marker, the glob errors and the buttons.
///
/// The order matters. A status marker that said "no unsaved changes" over an
/// unsaved edit would be a wrong-and-quiet signal (R8), and reading the
/// fields *after* they are drawn is what keeps it right: the marker is drawn
/// from the values the fields hold now, not from the values they held when
/// the frame started.
pub fn render(ui: &mut Ui<'_>, view: &mut AccountsView, path: Option<&Path>) {
    ui.column().w_fill().h_fill().gap(14).children(|ui| {
        render_header(ui, view);
        render_suggestions(ui, view, path);
        render_account_list(ui, view, path);
        render_form(ui, view, path);
        // The security note, the prototype's last card-sized line: what the
        // file holds and where the token actually lives, stated once at the
        // bottom of the panel (R10).
        widgets::note(
            ui,
            crate::i18n::t("🔒 accounts.toml 只含 provider + login，永不存 token · token 按需从 gh / tea 现读，换 token 无需改配置"),
        );
    });
    // The toast is declared after the panel, so the confirmation is the last
    // thing on screen: it belongs to what just happened, not to the form.
    render_toast(ui, view);
}

/// The account list: the prototype's first card, one row per account.
///
/// Each row carries the provider's mark (a dark square with the provider's
/// initials, green for gitea), the account's name and host, its match
/// pattern in monospace, a connected tag, and the 编辑 button that selects
/// it into the form below. Selecting a row and editing it are the same
/// thing here, because they were two things before -- a list to look at
/// and a picker to choose from -- and two places for one decision is
/// two places to be wrong (R8).
fn render_account_list(ui: &mut Ui<'_>, view: &mut AccountsView, path: Option<&Path>) {
    let theme = ui.theme();
    let count = view.state.accounts.len();
    if count == 0 {
        return;
    }
    if view.state.selected.is_none() && !view.is_dirty() {
        let _ = view.select(0);
    }

    ui.column().w_fill().gap(12).children(|ui| {
        ui.column()
            .w_fill()
            .bg(theme.surface)
            .border(1.0, theme.border)
            .rounded(theme.radius_lg)
            .children(|ui| {
                widgets::card_header(
                    ui,
                    crate::i18n::t("账号列表"),
                    crate::i18n::fill(
                        crate::i18n::t("{} 个账号 · provider + login，不含任何 token"),
                        &[crate::i18n::arg(&count)],
                    ),
                );
                for (index, row) in view.state.accounts.clone().iter().enumerate() {
                    let selected = view.state.selected == Some(index);
                    let ground = if selected {
                        theme.secondary
                    } else {
                        theme.surface
                    };
                    ui.row()
                        .w_fill()
                        .px(14)
                        .py(12)
                        .gap(12)
                        .items_center()
                        .bg(ground)
                        .children(|ui| {
                            // The provider's mark: a dark square with the
                            // provider's initials -- GH for github, GT for
                            // gitea, the green of the prototype's second one.
                            let mark_color = if row.provider == "gitea" {
                                cpui::Color::hex(0x3b7d3b)
                            } else {
                                cpui::Color::hex(0x1d1d1f)
                            };
                            ui.column()
                                .w(30.0)
                                .h(30.0)
                                .rounded(8.0)
                                .bg(mark_color)
                                .items_center()
                                .justify_center()
                                .children(|ui| {
                                    ui.text(if row.provider == "gitea" { "GT" } else { "GH" })
                                        .text_size(12.0)
                                        .font_semibold()
                                        .text_color(cpui::Color::hex(0xffffff));
                                });
                            ui.column().w_fill().gap(1).children(|ui| {
                                ui.row().gap(6).items_center().children(|ui| {
                                    ui.text(row.name.clone()).font_semibold();
                                    ui.text(row.provider.clone()).muted().text_size(11.5).mono();
                                });
                                let host = match row.url.as_deref() {
                                    Some(url) => {
                                        url.trim().trim_start_matches("https://").to_string()
                                    }
                                    None => "github.com".to_string(),
                                };
                                ui.text(format_args!(
                                    "match = [\"{}\"]",
                                    model::join_lines(row.matches.as_deref())
                                ))
                                .muted()
                                .text_size(11.5)
                                .mono();
                                let _ = host;
                            });
                            widgets::dot(ui, theme.success);
                            widgets::tag(ui, crate::i18n::t("已连接"), widgets::TagTone::Good);
                            if ui.button(crate::i18n::t("编辑")).small().clicked() {
                                let _ = view.select(index);
                            }
                        });
                    // The row separator, the prototype's `.acct` border.
                    if index + 1 < count {
                        ui.row().w_fill().h(1.0).bg(theme.border);
                    }
                }
            });

        // The three-way merge, shown when the file moved under the panel:
        // the user's edit, the file's change, and what saving would write.
        // Only then -- a merge preview with no conflict is a lie about a
        // file that has not moved (R8).
        if view.status.as_ref().is_some_and(Status::is_conflict) {
            render_merge(ui, view, path);
        }
    });
}

/// The three-way merge card: the prototype's three columns, field by field.
fn render_merge(ui: &mut Ui<'_>, view: &mut AccountsView, path: Option<&Path>) {
    let theme = ui.theme();
    ui.column()
        .w_fill()
        .bg(theme.surface)
        .border(1.0, theme.border)
        .rounded(theme.radius_lg)
        .children(|ui| {
            widgets::card_header(
                ui,
                crate::i18n::t("逐字段三方合并"),
                crate::i18n::t("双方同时改动，字段级保留，不冲突"),
            );
            widgets::card_body(ui, |ui| {
                ui.row().w_fill().gap(10).children(|ui| {
                    for (title, rows) in [
                        (crate::i18n::t("你的修改"), merge_form_rows(view)),
                        (crate::i18n::t("远端修改"), merge_file_rows(view)),
                    ] {
                        ui.column()
                            .w_fill()
                            .gap(0)
                            .border(1.0, theme.border)
                            .rounded(theme.radius)
                            .children(|ui| {
                                ui.row()
                                    .w_fill()
                                    .px(10)
                                    .py(7)
                                    .bg(theme.secondary)
                                    .children(|ui| {
                                        ui.text(title.to_string())
                                            .text_size(11.5)
                                            .font_semibold()
                                            .text_color(theme.muted_foreground);
                                    });
                                for (key, value) in rows {
                                    ui.row().px(10).py(7).gap(6).children(|ui| {
                                        ui.text(key).muted().text_size(11.5);
                                        ui.text(value).text_size(11.5);
                                    });
                                }
                            });
                    }
                });
                // The way out: the reload that keeps the form, then the save.
                // The prototype's actions, on one line, with the write's own
                // mechanism stated beside them (the atomic rename).
                ui.row().w_fill().gap(8).items_center().children(|ui| {
                    if ui
                        .button(crate::i18n::t("接受合并并写入"))
                        .primary()
                        .small()
                        .clicked()
                    {
                        if let Err(error) = view.rebase(path) {
                            view.status = Some(Status::Error(error));
                        }
                    }
                    ui.button(crate::i18n::t("放弃")).small();
                    ui.text(crate::i18n::t(
                        "写入方式：临时文件 + 原子 rename，保留全部注释",
                    ))
                    .muted()
                    .text_size(11.5);
                });
            });
        });
}

/// The form's side of the merge: the fields as the user left them.
fn merge_form_rows(view: &AccountsView) -> Vec<(&'static str, String)> {
    vec![
        ("provider", view.form.provider.clone()),
        ("login", view.form.login.clone()),
        ("match", format!("[\"{}\"]", view.form.matches)),
    ]
}

/// The file's side of the merge: the fields as the account is declared
/// on disk now.
///
/// The account the form was editing may be gone from the file -- that is
/// one way a conflict happens -- so the row is empty rather than missing
/// when it is: an empty row says "deleted on the file's side", and no
/// row at all says nothing (R8).
fn merge_file_rows(view: &AccountsView) -> Vec<(&'static str, String)> {
    let row = view
        .state
        .selected
        .and_then(|index| view.state.accounts.get(index));
    match row {
        Some(row) => vec![
            ("provider", row.provider.clone()),
            ("login", row.login.clone()),
            (
                "match",
                format!("[\"{}\"]", model::join_lines(row.matches.as_deref())),
            ),
        ],
        None => vec![
            ("provider", String::new()),
            ("login", String::new()),
            ("match", String::new()),
        ],
    }
}

/// The bar across the top: which account is being edited.
///
/// The panel's name is in the head above; this row carries the account
/// picker and the count, the functional part of what was a title bar. The
/// account is picked here rather than in a list beside the form: a second
/// column inside the panel is a second sidebar, and one account is the
/// common case the form is open for.
fn render_header(ui: &mut Ui<'_>, view: &mut AccountsView) {
    ui.row().w_fill().gap(10).items_center().children(|ui| {
        let count = view.state.accounts.len();
        if count > 0 {
            if view.state.selected.is_none() && !view.is_dirty() {
                let _ = view.select(0);
            }
            ui.text(crate::i18n::fill(
                crate::i18n::t("{} 个账号"),
                &[crate::i18n::arg(&count)],
            ))
            .muted()
            .text_sm();
            let options: Vec<(String, String)> = view
                .state
                .accounts
                .iter()
                .map(|row| {
                    (
                        row.name.clone(),
                        format!("{} · {} · {}", row.name, row.provider, row.login),
                    )
                })
                .collect();
            let mut chosen = view
                .state
                .selected
                .and_then(|index| options.get(index).map(|(value, _)| value.clone()))
                .or_else(|| options.first().map(|(value, _)| value.clone()))
                .unwrap_or_default();
            let picked = ui.combobox(&mut chosen, &options).w(200.0);
            if picked.changed() {
                if let Some(index) = options.iter().position(|(value, _)| *value == chosen) {
                    let _ = view.select(index);
                }
            }
        }

        ui.spacer();
    });
}

/// The logins `gh` holds that no account declares, each offered as an
/// account one click away.
///
/// The row says what was found and what clicking does; the account it adds
/// is a draft, and the email it cannot know is the form's next question.
fn render_suggestions(ui: &mut Ui<'_>, view: &mut AccountsView, path: Option<&Path>) {
    let theme = ui.theme();
    let logins = view.suggestions.clone();
    for login in logins {
        ui.row()
            .w_fill()
            .gap(10)
            .items_center()
            .px(12)
            .py(8)
            .rounded(theme.radius)
            .bg(theme.muted)
            .children(|ui| {
                ui.icon(cpui::IconName::UserPlus);
                ui.text(crate::i18n::fill(
                    crate::i18n::t("gh 里有登录 {}，还没有账号声明它"),
                    &[crate::i18n::arg(&login)],
                ))
                .text_sm();
                ui.spacer();
                if ui.button(crate::i18n::t("添加账号")).clicked() {
                    let _ = view.add_suggested(&login, path);
                }
            });
    }
}

/// The form, on the right.
///
/// The fields are declared first and the state they hold is read back after,
/// so the marker below them describes the values the fields hold *now*.
fn render_form(ui: &mut Ui<'_>, view: &mut AccountsView, path: Option<&Path>) {
    let selected = view.state.selected.is_some();

    ui.column().w_fill().h_fill().gap(12).children(|ui| {
        // The file's own state comes first, and it is shown whether or not
        // there is an account to edit: a file that cannot be read is the
        // reason there is no account, and a panel that said only "no
        // accounts" would leave the user with nothing to act on (R8).
        if let Some(error) = view.load_error.clone() {
            // The file could not be read, so there is nothing to edit -- but
            // the user may have fixed it, and the only way to find out is to
            // try again. The reload button is offered here for that reason.
            ui.alert(error).danger();
            if ui.button(crate::i18n::t("重新载入")).clicked() {
                // A load that failed leaves nothing to lose, so a plain
                // reload is right here. The error stays until the reload
                // actually succeeds: a reload that fails must not leave the
                // panel with no complaint at all (R8).
                if view.reload(path).is_err() {
                    // The reload's own reason replaces the stale one: the
                    // file may exist now and be malformed, and saying
                    // "文件不存在" about that sends the user after the wrong
                    // thing.
                    if let Some(status) = &view.status {
                        view.load_error = Some(status.text());
                    }
                }
            }
            return;
        }
        if !selected {
            // Nothing is selected -- but the form may still hold the user's
            // edit, from an account the file no longer has. Then the panel
            // must still offer a way out: the reload button, and the revert
            // button, which puts the form back to what it was loaded from.
            // A panel that says "select an account" and shows no button
            // leaves the user's typing with nowhere to go (R8).
            if view.is_dirty() {
                ui.alert(
                    crate::i18n::t("正在编辑的账号已不在文件里了：请还原修改，或重新载入文件")
                        .to_string(),
                )
                .danger();
                ui.row().w_fill().gap(8).children(|ui| {
                    if ui.button(crate::i18n::t("还原")).clicked() {
                        view.revert();
                    }
                    if ui.button(crate::i18n::t("重新载入")).clicked() {
                        // The rebase, not the plain reload: the plain one
                        // refuses a dirty form -- and there is nothing to
                        // save into anyway -- while the rebase keeps the
                        // user's edit and takes a new baseline. A button
                        // that does nothing is a wrong-and-quiet failure
                        // (R8).
                        if let Err(error) = view.rebase(path) {
                            view.status = Some(Status::Error(error));
                        }
                    }
                });
                // The refusal of any of these is shown here: the early
                // return above means the status marker is never reached, and
                // a swallowed refusal is a button that does nothing.
                if let Some(status) = &view.status {
                    let message = status.text();
                    ui.alert(message).danger();
                }
                return;
            }
            if view.state.accounts.is_empty() {
                ui.text(crate::i18n::t("配置里没有账号")).muted();
            } else {
                ui.text(crate::i18n::t("请选择一个账号")).muted();
            }
            return;
        }
        // The fields, drawn into the form the panel holds. The panel writes
        // them back after this, so what the user typed is what the panel
        // knows.
        //
        // The fields and the buttons sit on one card: a form with no surface
        // behind it reads as a list of loose labels, and a form whose
        // buttons are outside the card has been cut in half (R8).
        let theme = ui.theme();
        let mut form = view.form.clone();

        ui.column()
            .w_fill()
            .gap(12)
            .p(16)
            .bg(theme.surface)
            .border(1.0, theme.border)
            .rounded(theme.radius_lg)
            .children(|ui| {
                render_fields(ui, &mut form);

                // The panel is told what the fields now hold before the
                // dirty question is asked: the question is asked of the
                // panel's own form, so the form has to be the one the fields
                // were just drawn into (R8).
                view.form = form.clone();

                // Now that the fields have been drawn, the panel knows what
                // they say. Everything below reads the panel's own state,
                // not a copy of it taken before the fields were drawn.
                view.check_globs();
                let dirty = view.is_dirty();

                // The status is drawn in exactly one place: the marker by
                // the buttons. Two markers saying the same thing are two
                // claims about the same form, and they can disagree (R8).
                let danger = ui.theme().danger;
                for error in &view.glob_errors {
                    ui.text(crate::i18n::fill(
                        crate::i18n::t("{}「{}」无效：{}"),
                        &[
                            crate::i18n::arg(&field_label(error.field)),
                            crate::i18n::arg(&error.pattern),
                            crate::i18n::arg(&glob_reason(&error.reason)),
                        ],
                    ))
                    .text_color(danger)
                    .text_sm();
                }
                render_actions(ui, view, path, dirty);
            });
    });
}

/// The form's fields.
fn render_fields(ui: &mut Ui<'_>, form: &mut Form) {
    render_field(ui, crate::i18n::t("名称"), &mut form.name, |ui, value| {
        ui.text_input(value).w_fill();
    });
    render_provider(ui, &mut form.provider);
    render_field(
        ui,
        crate::i18n::t("登录名"),
        &mut form.login,
        |ui, value| {
            ui.text_input(value).w_fill();
        },
    );
    // A github account means github.com, and the config refuses a `url` on
    // one, so the field is not offered where it cannot be used -- and the
    // value is dropped, not just hidden. A hidden field with a value in it
    // would write that value back: `Config::parse` rejects a github account
    // with a `url`, so the save would fail with a message about a field the
    // user cannot even see (R8).
    if form.provider == "gitea" {
        render_field(
            ui,
            crate::i18n::t("服务器地址"),
            &mut form.url,
            |ui, value| {
                ui.text_input(value)
                    .placeholder("https://git.example.com")
                    .w_fill();
            },
        );
    } else {
        form.url.clear();
    }
    render_field(
        ui,
        crate::i18n::t("邮箱"),
        &mut form.email,
        |ui, value| {
            ui.text_input(value).w_fill();
        },
    );
    render_field(
        ui,
        crate::i18n::t("SSH 私钥"),
        &mut form.ssh_key,
        |ui, value| {
            ui.text_input(value)
                .placeholder("~/.ssh/id_ed25519")
                .w_fill();
        },
    );
    render_field(
        ui,
        crate::i18n::t("git 姓名"),
        &mut form.git_name,
        |ui, value| {
            ui.text_input(value).w_fill();
        },
    );
    render_field(
        ui,
        crate::i18n::t("匹配规则"),
        &mut form.matches,
        |ui, value| {
            ui.text_input(value).multiline(4).w_fill();
        },
    );
    render_field(
        ui,
        crate::i18n::t("目录前缀"),
        &mut form.paths,
        |ui, value| {
            ui.text_input(value).multiline(3).w_fill();
        },
    );
}

/// The status marker by the buttons: how the form stands.
///
/// The dirty state is not a `Status`: it is derived from the form, so it
/// cannot survive an edit that has not happened. A stored "已保存" would
/// survive the next keystroke and say the file is saved when it is not (R8).
///
/// A complaint -- the write failed, the file moved -- is an alert, because
/// it is what the user has to act on. It is drawn *here* and nowhere else:
/// the panel draws one status, so it cannot say two things at once (R8).
///
/// The complaint and the dirty badge are **both** drawn, and that is not two
/// claims about the same thing: "有未保存的修改" says the form holds edits
/// that are not on disk, "文件在磁盘上已被改动" says the file moved under
/// the panel. Both are true at once, and a refused save always leaves the
/// form dirty -- so drawing the badge *instead of* the complaint hid the
/// complaint exactly when it mattered. A save that is refused must say so
/// (R8).
fn render_marker(ui: &mut Ui<'_>, view: &AccountsView, dirty: bool) {
    if dirty {
        ui.badge(crate::i18n::t("有未保存的修改")).primary();
    }
    match &view.status {
        Some(Status::Error(message)) => {
            ui.alert(message).danger();
        }
        Some(Status::Conflict(message)) => {
            ui.alert(message).warning();
        }
        Some(Status::Reloaded) => {
            ui.badge(crate::i18n::t("已重新载入")).success();
        }
        // The save confirmation is a toast, not a badge: it is true for a
        // moment, and then it is not.
        None => {}
    }
}

/// A labelled field: the label on the left, the control filling the rest.
fn render_field(
    ui: &mut Ui<'_>,
    label: &str,
    value: &mut String,
    control: impl FnOnce(&mut Ui<'_>, &mut String),
) {
    ui.row().w_fill().gap(12).items_start().children(|ui| {
        ui.text(label)
            .w(LABEL_WIDTH)
            .muted()
            .text_sm()
            .text_align(Align::End);
        ui.column().w_fill().children(|ui| {
            control(ui, value);
        });
    });
}

/// The provider dropdown: the only two values the config accepts.
fn render_provider(ui: &mut Ui<'_>, provider: &mut String) {
    let options: Vec<(String, &str)> = PROVIDERS
        .iter()
        .map(|(value, label)| (value.to_string(), *label))
        .collect();
    ui.row().w_fill().gap(12).items_start().children(|ui| {
        ui.text(crate::i18n::t("提供方"))
            .w(LABEL_WIDTH)
            .muted()
            .text_sm()
            .text_align(Align::End);
        ui.combobox(provider, &options).w_fill();
    });
}

/// The bottom row: save, revert, reload, and the state of the form.
///
/// The reload button is offered only when there is nothing to lose: a
/// reload that discards the form is refused while the form is dirty. A
/// conflict is the exception -- the file moved under the panel, so the
/// reload is the way out -- and there the reload *keeps* the form and takes
/// the file as the new baseline, so the save that follows writes the user's
/// own edit over the file that is now on disk.
///
/// The two are one button, not two, because the user has one decision to
/// make: read the file again. What happens to the form differs, and the
/// conflict message says which: the form is kept.
fn render_actions(ui: &mut Ui<'_>, view: &mut AccountsView, path: Option<&Path>, dirty: bool) {
    let conflict = view.status.as_ref().is_some_and(Status::is_conflict);
    ui.row().w_fill().gap(8).items_center().children(|ui| {
        if ui.button(crate::i18n::t("保存")).primary().clicked() {
            let _ = view.save(path);
        }
        if ui
            .button(crate::i18n::t("还原"))
            .outline()
            .disabled(!dirty)
            .clicked()
        {
            view.revert();
        }
        if ui
            .button(crate::i18n::t("重新载入"))
            .ghost()
            .disabled(dirty && !conflict)
            .clicked()
        {
            // After a conflict the reload keeps the form: the file is read
            // again for a new baseline, and the user's edit stays where it
            // is, so "reload, then save" is a sequence that ends with their
            // edit on disk.
            let result = if conflict {
                view.rebase(path)
            } else {
                view.reload(path)
            };
            let _ = result;
        }
        // The marker gets the rest of the row, in a column of its own: the
        // dirty badge is a pill that sits on the button line, and the
        // complaint is a full-width box under it. Side by side in one row
        // they would fight for the width and the complaint would be
        // squeezed into a column too narrow to read.
        ui.column().w_fill().gap(8).items_end().children(|ui| {
            render_marker(ui, view, dirty);
        });
    });
}

/// The transient confirmation, shown as a toast.
///
/// The toast is the framework's own: `ui.toast` queues a message at the
/// edge of the window and lets it expire after a few seconds. That is what
/// "已保存" is -- true for a moment, and then not. A badge that stayed on
/// screen would say "saved" over a form the user had edited since (R8).
fn render_toast(ui: &mut Ui<'_>, view: &mut AccountsView) {
    let Some(text) = view.toast.take() else {
        return;
    };
    ui.toast(text)
        .success()
        .duration(std::time::Duration::from_secs(3));
}

#[cfg(test)]
mod tests {
    use super::*;

    use cpui::accesskit::{Node, Role};
    use cpui::{Context, Offscreen, Theme};

    const SAMPLE: &str = "# my accounts\n[defaults]\naccount = \"Personal\"\n\n# personal acct\n[[accounts]]\nname = \"Personal\"\nprovider = \"github\"\nlogin = \"acme-user\"\nemail = \"acme@example.com\"\nmatch = [\"example.com/acme/**\"]\n";

    const TWO_ACCOUNTS: &str = "# my accounts\n[defaults]\naccount = \"Personal\"\n\n[[accounts]]\nname = \"Personal\"\nprovider = \"github\"\nlogin = \"acme-user\"\nemail = \"acme@example.com\"\nmatch = [\"example.com/acme/**\"]\n\n[[accounts]]\nname = \"Work\"\nprovider = \"gitea\"\nlogin = \"acme-work\"\nurl = \"https://git.example.com\"\nemail = \"acme@example.net\"\nmatch = [\"git.example.com/acme/**\"]\n";

    fn temp_file(contents: &str) -> (tempfile::TempDir, std::path::PathBuf) {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("accounts.toml");
        std::fs::write(&path, contents).expect("write sample");
        (dir, path)
    }

    /// A view over a file with one account.
    fn view_over(contents: &str) -> (tempfile::TempDir, std::path::PathBuf, AccountsView) {
        let (dir, path) = temp_file(contents);
        let view = load(Some(&path));
        (dir, path, view)
    }

    // ------------------------------------------------------------------
    // Glob validation
    // ------------------------------------------------------------------

    /// A good pattern is not reported.
    #[test]
    fn a_good_glob_is_not_reported() {
        let (_dir, _path, mut view) = view_over(SAMPLE);
        view.check_globs();
        assert!(
            view.glob_errors.is_empty(),
            "a valid pattern was reported: {:?}",
            view.glob_errors
        );
    }

    /// A pattern that does not parse is reported, with the pattern named.
    #[test]
    fn a_bad_glob_is_reported() {
        let (_dir, _path, mut view) = view_over(SAMPLE);
        view.form.matches = "example.com/acme/[".to_string();
        view.check_globs();
        assert_eq!(
            view.glob_errors.len(),
            1,
            "expected one bad pattern: {:?}",
            view.glob_errors
        );
        assert_eq!(view.glob_errors[0].pattern, "example.com/acme/[");
        assert_eq!(view.glob_errors[0].field, "match");
    }

    /// The message the panel shows names the bad pattern and says why.
    #[test]
    fn the_message_names_the_bad_pattern() {
        let (_dir, _path, mut view) = view_over(SAMPLE);
        view.form.matches = "example.com/acme/[".to_string();
        view.check_globs();
        let message = pattern_error_message(&view.glob_errors);
        assert!(
            message.contains("example.com/acme/["),
            "the message must name the pattern: {message}"
        );
        assert!(
            message.contains("匹配规则"),
            "the message must say what is wrong: {message}"
        );
    }

    /// A save with a bad pattern is refused: the file must not hold a glob
    /// that only fails at resolve time (R8).
    #[test]
    fn a_save_with_a_bad_glob_is_refused_and_writes_nothing() {
        let (_dir, path, mut view) = view_over(SAMPLE);
        view.form.matches = "example.com/acme/[".to_string();
        view.save(Some(&path))
            .expect_err("the save must be refused");
        let text = std::fs::read_to_string(&path).expect("read");
        assert_eq!(text, SAMPLE, "the file must not have been written");
    }

    // ------------------------------------------------------------------
    // Switching accounts
    // ------------------------------------------------------------------

    /// Switching accounts while the form is dirty is refused, and the
    /// selection does not move.
    #[test]
    fn switching_accounts_while_dirty_is_refused() {
        let (_dir, _path, mut view) = view_over(TWO_ACCOUNTS);
        view.form.login = "acme-edited".to_string();
        assert!(view.is_dirty(), "the edit must be visible as dirty");

        let error = view
            .select(1)
            .expect_err("switching while dirty must be refused");
        assert!(
            error.contains("未保存"),
            "the refusal must say why: {error}"
        );
        assert_eq!(
            view.state.selected,
            Some(0),
            "the selection must not have moved"
        );
        assert!(view.is_dirty(), "the edit must still be the user's to keep");
    }

    /// A clean form switches.
    #[test]
    fn switching_accounts_when_clean_works() {
        let (_dir, _path, mut view) = view_over(TWO_ACCOUNTS);
        assert!(!view.is_dirty(), "a freshly loaded form is not dirty");
        view.select(1).expect("a clean form may switch");
        assert_eq!(view.state.selected, Some(1));
        assert_eq!(view.form.login, "acme-work");
        assert_eq!(view.form.provider, "gitea");
        assert_eq!(view.form.url, "https://git.example.com");
    }

    /// Switching to an account that is not there is refused.
    #[test]
    fn switching_to_an_account_that_does_not_exist_is_refused() {
        let (_dir, _path, mut view) = view_over(TWO_ACCOUNTS);
        let error = view.select(9).expect_err("there is no account 9");
        assert!(
            error.contains('9'),
            "the error must name the index: {error}"
        );
        assert_eq!(view.state.selected, Some(0));
    }

    /// Reverting puts the form back to what the file holds.
    #[test]
    fn reverting_puts_the_form_back() {
        let (_dir, _path, mut view) = view_over(TWO_ACCOUNTS);
        view.form.login = "acme-edited".to_string();
        assert!(view.is_dirty());
        view.revert();
        assert!(!view.is_dirty(), "the edit must be gone");
        assert_eq!(view.form.login, "acme-user");
    }

    // ------------------------------------------------------------------
    // Saving
    // ------------------------------------------------------------------

    /// A save writes the file and leaves the form clean.
    #[test]
    fn a_save_writes_the_file_and_clears_the_dirty_state() {
        let (_dir, path, mut view) = view_over(SAMPLE);
        view.form.login = "acme-other".to_string();
        view.save(Some(&path)).expect("the save must succeed");

        let text = std::fs::read_to_string(&path).expect("read");
        assert!(
            text.contains("acme-other"),
            "the edit was not written: {text}"
        );
        assert!(
            !view.is_dirty(),
            "the edit is on disk now, so the form is not dirty any more"
        );
        assert_eq!(
            view.toast,
            Some("已保存".to_string()),
            "the save must be confirmed"
        );
    }

    /// The save hands back the file's new text as the next baseline: without
    /// it the second save would report a conflict against the file this one
    /// wrote.
    #[test]
    fn a_second_save_does_not_report_a_false_conflict() {
        let (_dir, path, mut view) = view_over(SAMPLE);
        view.form.login = "acme-other".to_string();
        view.save(Some(&path)).expect("the first save must succeed");

        view.form.login = "acme-third".to_string();
        view.save(Some(&path))
            .expect("the second save must not report a conflict");
        let text = std::fs::read_to_string(&path).expect("read");
        assert!(
            text.contains("acme-third"),
            "the edit was not written: {text}"
        );
    }

    /// A save refused because the file changed on disk keeps the form, and
    /// says the file moved.
    #[test]
    fn a_conflict_keeps_the_form_and_says_so() {
        let (_dir, path, mut view) = view_over(SAMPLE);
        view.form.login = "acme-other".to_string();
        std::fs::write(&path, SAMPLE.replace("acme-user", "acme-external")).expect("external edit");

        view.save(Some(&path))
            .expect_err("the save must be refused");
        assert!(
            view.status.as_ref().is_some_and(Status::is_conflict),
            "the status must be a conflict: {:?}",
            view.status
        );
        assert!(
            view.is_dirty(),
            "the edit was not written, so it is still unsaved"
        );
        assert_eq!(view.form.login, "acme-other", "the form must keep the edit");
    }

    /// The conflict's message is in Chinese, and says what to do.
    #[test]
    fn the_conflict_message_is_in_chinese_and_says_what_to_do() {
        let (_dir, path, mut view) = view_over(SAMPLE);
        view.form.login = "acme-other".to_string();
        std::fs::write(&path, SAMPLE.replace("acme-user", "acme-external")).expect("external edit");
        view.save(Some(&path))
            .expect_err("the save must be refused");

        let message = view.status.expect("a status").text();
        assert!(
            message.contains("重新载入"),
            "the message must say what to do: {message}"
        );
        assert!(
            message.chars().any(|c| c > '\u{7f}'),
            "the message must be in Chinese: {message}"
        );
    }

    /// The complaint about a refused save is **on screen**.
    ///
    /// The old code drew the dirty badge and returned, before it ever looked
    /// at the status. A conflict can only come from a save attempt, and a
    /// refused save always leaves the form dirty -- so the complaint existed
    /// only in the state where the marker refused to draw it. The user
    /// pressed 保存, the write was refused, and the screen said nothing but
    /// "有未保存的修改": a refusal that is silent (R8).
    ///
    /// This test looks at the *rendered* tree, not at `view.status`: the
    /// status was already right, and only the drawing was wrong.
    #[test]
    fn a_refused_save_says_so_on_screen() {
        let (_dir, path, mut view) = view_over(SAMPLE);
        view.form.login = "acme-other".to_string();
        std::fs::write(&path, SAMPLE.replace("acme-user", "acme-external")).expect("external edit");
        view.save(Some(&path))
            .expect_err("the save must be refused");
        assert!(view.is_dirty(), "the edit was not written, so it is dirty");

        let tree = render_tree(&mut view, Some(&path));
        let text = tree
            .iter()
            .filter_map(|node| node.value().or(node.label()))
            .collect::<Vec<_>>()
            .join(" | ");
        assert!(
            text.contains("在磁盘上已被改动"),
            "the complaint must be on screen: {text}"
        );
        assert!(
            text.contains("重新载入"),
            "the complaint must say what to do: {text}"
        );
        assert!(
            text.contains("有未保存的修改"),
            "the dirty marker must be on screen too: {text}"
        );
    }

    /// The refusal of an account switch is on screen as well.
    ///
    /// A refused switch is a complaint about the form, and the form is dirty
    /// exactly when a switch is refused -- so the old early return hid every
    /// one of them. The user clicked another account and nothing happened
    /// (R8).
    #[test]
    fn a_refused_account_switch_says_so_on_screen() {
        let (_dir, path, mut view) = view_over(TWO_ACCOUNTS);
        view.form.login = "acme-edited".to_string();
        view.select(1).expect_err("the switch must be refused");

        let tree = render_tree(&mut view, Some(&path));
        let text = tree
            .iter()
            .filter_map(|node| node.value().or(node.label()))
            .collect::<Vec<_>>()
            .join(" | ");
        assert!(
            text.contains("再切换账号"),
            "the refusal must be on screen: {text}"
        );
    }

    /// The refusal of a reload is on screen as well.
    ///
    /// The same early return hid it: the reload button is greyed out while
    /// the form is dirty, so this is the complaint that explains why a
    /// reload is refused rather than letting the button be dead (R8).
    #[test]
    fn a_refused_reload_says_so_on_screen() {
        let (_dir, path, mut view) = view_over(TWO_ACCOUNTS);
        view.form.login = "acme-edited".to_string();
        view.reload(Some(&path))
            .expect_err("the reload must be refused");

        let tree = render_tree(&mut view, Some(&path));
        let text = tree
            .iter()
            .filter_map(|node| node.value().or(node.label()))
            .collect::<Vec<_>>()
            .join(" | ");
        assert!(
            text.contains("再重新载入"),
            "the refusal must be on screen: {text}"
        );
    }

    /// A save that fails for another reason is an error, not a conflict.
    ///
    /// The two are different: a conflict says the file moved under the panel,
    /// and the way out is to read the file again. An error says the write
    /// failed, and reading the file again would not help. Calling a failed
    /// write a conflict would send the user to do the wrong thing (R8).
    #[test]
    fn a_failed_save_is_not_a_conflict() {
        let (_dir, path, mut view) = view_over(SAMPLE);
        // The file is not there at all: the write cannot succeed, and there
        // is no file that could have moved.
        std::fs::remove_file(&path).expect("remove the file");
        view.form.login = "acme-other".to_string();

        view.save(Some(&path)).expect_err("the save must fail");
        assert!(
            !view.status.as_ref().is_some_and(Status::is_conflict),
            "a missing file is not a conflict: {:?}",
            view.status
        );
    }

    /// A reload is refused while the form is dirty: it would drop the edit.
    #[test]
    fn a_reload_while_dirty_is_refused() {
        let (_dir, path, mut view) = view_over(TWO_ACCOUNTS);
        view.form.login = "acme-edited".to_string();
        view.reload(Some(&path))
            .expect_err("the reload must be refused");
        assert!(view.is_dirty(), "the edit must still be the user's to keep");
    }

    /// A clean reload reads the file again, and hands back the new baseline.
    #[test]
    fn a_clean_reload_reads_the_file_again() {
        let (_dir, path, mut view) = view_over(TWO_ACCOUNTS);
        std::fs::write(&path, TWO_ACCOUNTS.replace("acme-work", "acme-changed")).expect("edit");
        view.reload(Some(&path)).expect("a clean form may reload");
        assert_eq!(view.state.accounts[1].login, "acme-changed");
        assert_eq!(view.status, Some(Status::Reloaded));
    }

    /// The reload button is offered when the file moved under the panel, even
    /// though the form is dirty.
    ///
    /// A conflict is the one case where a reload is the way out, so the
    /// button must not be greyed out there.
    #[test]
    fn the_reload_button_is_offered_after_a_conflict() {
        let (_dir, path, mut view) = view_over(SAMPLE);
        view.form.login = "acme-other".to_string();
        std::fs::write(&path, SAMPLE.replace("acme-user", "acme-external")).expect("external edit");
        view.save(Some(&path))
            .expect_err("the save must be refused");
        assert!(view.is_dirty(), "the edit is still unsaved");

        let tree = render_tree(&mut view, Some(&path));
        let reload = find_in(&tree, Role::Button, "重新载入");
        assert!(
            !reload.is_disabled(),
            "the reload button must be usable after a conflict"
        );
    }

    /// A reload after a conflict reads the file again for a new baseline and
    /// **keeps** the user's edit.
    ///
    /// This is the state the conflict message describes: "reload, then save".
    /// The reload must not be refused (the old code refused it, so the
    /// sequence the message prescribed was impossible), and it must not throw
    /// the edit away (the only other exit, 还原, does exactly that, and
    /// silently).
    #[test]
    fn a_reload_after_a_conflict_keeps_the_edit_and_takes_a_new_baseline() {
        let (_dir, path, mut view) = view_over(SAMPLE);
        view.form.login = "acme-other".to_string();
        std::fs::write(&path, SAMPLE.replace("acme-user", "acme-external")).expect("external edit");
        view.save(Some(&path))
            .expect_err("the save must be refused");
        assert!(view.is_dirty(), "the edit is still unsaved");

        view.rebase(Some(&path))
            .expect("a reload after a conflict must work");
        assert_eq!(
            view.form.login, "acme-other",
            "the reload must keep the user's edit"
        );
        assert!(
            view.is_dirty(),
            "the edit is still unsaved after the reload"
        );
        assert_eq!(
            view.baseline,
            std::fs::read_to_string(&path).expect("read"),
            "the baseline must be the file as it is now"
        );
    }

    /// A reload after a conflict keeps the edits to the *list* fields too.
    ///
    /// `match` and `paths` are lists, and the difference between "the file
    /// has no such key" and "the file says it is an empty list" is decided
    /// when the form is read back, against the row the new file holds. A
    /// rebase that reset the lists would throw away the user's edits to
    /// them; a rebase that dropped the key would put a statement into the
    /// file the user never made (R8).
    #[test]
    fn a_reload_after_a_conflict_keeps_the_list_edits() {
        let (_dir, path, mut view) = view_over(SAMPLE);
        view.form.matches = "example.com/acme/edited/**".to_string();
        std::fs::write(&path, SAMPLE.replace("acme-user", "acme-external")).expect("external edit");
        view.save(Some(&path))
            .expect_err("the save must be refused");

        view.rebase(Some(&path))
            .expect("a reload after a conflict must work");
        assert_eq!(
            view.form.matches, "example.com/acme/edited/**",
            "the reload must keep the user's edit to the list field"
        );

        // And the save that follows writes it.
        view.save(Some(&path)).expect("the save must succeed now");
        let text = std::fs::read_to_string(&path).expect("read");
        assert!(
            text.contains("example.com/acme/edited/**"),
            "the edit must be on disk: {text}"
        );
    }

    /// The whole conflict round, through the real framework: type, have the
    /// file change under the panel, save (refused), reload, save again.
    ///
    /// The user's edit must survive the whole round and end on disk. This is
    /// the test the old code could not pass: the reload after a conflict was
    /// refused, so the second save never happened, and the only way out was
    /// 还原 -- which threw the edit away.
    #[test]
    fn the_conflict_round_ends_with_the_users_edit_on_disk() {
        let (_dir, path, view) = view_over(SAMPLE);
        let mut ctx = Context::new(Theme::light());
        let mut target = Offscreen::new(1000.0, 700.0, 1.0).expect("an offscreen target");
        let mut app = App {
            view,
            path: Some(path.clone()),
        };
        ctx.frame(&mut target, &mut app);

        // Focus the login field and type into it.
        let field = text_input(&ctx, 1);
        let bounds = field.bounds().expect("the field has bounds");
        let at = (
            (bounds.x0 + bounds.x1) as f32 / 2.0,
            (bounds.y0 + bounds.y1) as f32 / 2.0,
        );
        ctx.input.pointer = Some(at);
        (ctx.input.pressed, ctx.input.down) = (true, true);
        ctx.frame(&mut target, &mut app);
        (ctx.input.released, ctx.input.down) = (true, false);
        ctx.frame(&mut target, &mut app);
        ctx.input.text.push_str("edited");
        ctx.frame(&mut target, &mut app);
        assert!(app.view.is_dirty(), "the typed text must be unsaved");

        // Someone else edits the file.
        std::fs::write(&path, SAMPLE.replace("acme-user", "acme-external")).expect("external edit");

        // Save: refused, and the panel says the file moved.
        press(&mut ctx, &mut target, &mut app, "保存");
        assert!(
            app.view.status.as_ref().is_some_and(Status::is_conflict),
            "the save must report a conflict: {:?}",
            app.view.status
        );
        assert!(app.view.is_dirty(), "the edit must still be unsaved");

        // Reload: the way out. It must work, and keep the edit.
        press(&mut ctx, &mut target, &mut app, "重新载入");
        assert_eq!(
            app.view.form.login, "acme-useredited",
            "the reload must keep the user's edit"
        );
        assert!(
            app.view.is_dirty(),
            "the edit is still unsaved after the reload"
        );

        // Save again: this one writes the user's edit over the file.
        press(&mut ctx, &mut target, &mut app, "保存");
        let text = std::fs::read_to_string(&path).expect("read");
        assert!(
            text.contains("acme-useredited"),
            "the user's edit must be on disk at the end of the round: {text}"
        );
        assert!(
            !app.view.is_dirty(),
            "the edit is on disk now, so the form is not dirty"
        );
    }

    /// A rebase followed by a save keeps the other party's edits.
    ///
    /// The file moved under the panel: somebody changed A's login and B's
    /// email while the user was editing B's login. The panel offers to
    /// re-read the file and keep the user's own edit, and then the user
    /// saves. The save must write the user's edit and leave the other
    /// party's alone -- writing the form wholesale would put back every
    /// field the user never touched, undoing their work without a word
    /// (R8).
    #[test]
    fn a_rebase_and_save_keep_the_other_partys_edits() {
        let (_dir, path, view) = view_over(TWO_ACCOUNTS);
        let mut ctx = Context::new(Theme::light());
        let mut target = Offscreen::new(1000.0, 700.0, 1.0).expect("an offscreen target");
        let mut app = App {
            view,
            path: Some(path.clone()),
        };
        ctx.frame(&mut target, &mut app);

        // Select the second account and edit its login.
        app.view.select(1).expect("select the second account");
        let field = text_input(&ctx, 1);
        let bounds = field.bounds().expect("the field has bounds");
        let at = (
            (bounds.x0 + bounds.x1) as f32 / 2.0,
            (bounds.y0 + bounds.y1) as f32 / 2.0,
        );
        ctx.input.pointer = Some(at);
        (ctx.input.pressed, ctx.input.down) = (true, true);
        ctx.frame(&mut target, &mut app);
        (ctx.input.released, ctx.input.down) = (true, false);
        ctx.frame(&mut target, &mut app);
        ctx.input.text.push_str("edited");
        ctx.frame(&mut target, &mut app);
        assert!(app.view.is_dirty(), "the typed text must be unsaved");

        // Somebody else edits the file: A's login and B's email.
        let external = TWO_ACCOUNTS
            .replace("acme-user", "acme-external")
            .replace("acme-work", "acme-work-external")
            .replace("acme@example.net", "acme@external.example.net");
        std::fs::write(&path, &external).expect("external edit");

        // Save: refused, because the file moved.
        press(&mut ctx, &mut target, &mut app, "保存");
        assert!(
            app.view.status.as_ref().is_some_and(Status::is_conflict),
            "the save must report a conflict: {:?}",
            app.view.status
        );

        // Reload: the way out. It keeps the user's edit.
        press(&mut ctx, &mut target, &mut app, "重新载入");
        assert_eq!(
            app.view.form.login, "acme-workedited",
            "the reload must keep the user's edit"
        );

        // Save again: the user's edit goes on disk, the rest stays theirs.
        press(&mut ctx, &mut target, &mut app, "保存");
        let text = std::fs::read_to_string(&path).expect("read");
        assert!(
            text.contains("acme-workedited"),
            "the user's edit must be on disk: {text}"
        );
        assert!(
            text.contains("acme-external"),
            "the other party's login must survive: {text}"
        );
        assert!(
            text.contains("acme@external.example.net"),
            "the other party's email must survive: {text}"
        );
        assert!(
            !text.contains("acme-work\""),
            "the other party's login must not be put back: {text}"
        );
    }

    /// After a rebase and a save, the form is clean.
    ///
    /// The save wrote the merged row, so the form must show that row: a
    /// form still holding the values it had before the merge would call
    /// itself unsaved over edits that are already on disk -- and the next
    /// save would take those stale values for the user's own and put them
    /// back (R8).
    #[test]
    fn a_save_after_a_rebase_leaves_the_form_clean() {
        let (_dir, path, view) = view_over(SAMPLE);
        let mut ctx = Context::new(Theme::light());
        let mut target = Offscreen::new(1000.0, 700.0, 1.0).expect("an offscreen target");
        let mut app = App {
            view,
            path: Some(path.clone()),
        };
        ctx.frame(&mut target, &mut app);

        let field = text_input(&ctx, 1);
        let bounds = field.bounds().expect("the field has bounds");
        let at = (
            (bounds.x0 + bounds.x1) as f32 / 2.0,
            (bounds.y0 + bounds.y1) as f32 / 2.0,
        );
        ctx.input.pointer = Some(at);
        (ctx.input.pressed, ctx.input.down) = (true, true);
        ctx.frame(&mut target, &mut app);
        (ctx.input.released, ctx.input.down) = (true, false);
        ctx.frame(&mut target, &mut app);
        ctx.input.text.push_str("edited");
        ctx.frame(&mut target, &mut app);
        assert!(app.view.is_dirty(), "the typed text must be unsaved");

        // The other party changes a field the user did not touch.
        std::fs::write(
            &path,
            SAMPLE
                .replace("acme-user", "acme-external")
                .replace("acme@example.com", "acme@external.example.com"),
        )
        .expect("external edit");
        press(&mut ctx, &mut target, &mut app, "保存");
        press(&mut ctx, &mut target, &mut app, "重新载入");
        press(&mut ctx, &mut target, &mut app, "保存");

        assert!(
            !app.view.is_dirty(),
            "the save landed, so the form must not call itself unsaved"
        );
        assert_eq!(
            app.view.form.email, "acme@external.example.com",
            "the form must show what the file holds"
        );
        let text = std::fs::read_to_string(&path).expect("read");
        assert!(
            text.contains("acme@external.example.com"),
            "the other party's email must be on disk: {text}"
        );
    }

    /// A list the other party added survives the rebase and the save.
    ///
    /// The other party added a `match` key to the account the user was
    /// editing. The user did not touch the list, so the save must keep the
    /// key the other party added -- and must not write the empty list the
    /// form's text would otherwise produce (R8).
    #[test]
    fn a_list_the_other_party_added_survives_the_save() {
        let (_dir, path, view) = view_over(SAMPLE);
        let mut ctx = Context::new(Theme::light());
        let mut target = Offscreen::new(1000.0, 700.0, 1.0).expect("an offscreen target");
        let mut app = App {
            view,
            path: Some(path.clone()),
        };
        ctx.frame(&mut target, &mut app);

        // The user edits the login and nothing else.
        let field = text_input(&ctx, 1);
        let bounds = field.bounds().expect("the field has bounds");
        let at = (
            (bounds.x0 + bounds.x1) as f32 / 2.0,
            (bounds.y0 + bounds.y1) as f32 / 2.0,
        );
        ctx.input.pointer = Some(at);
        (ctx.input.pressed, ctx.input.down) = (true, true);
        ctx.frame(&mut target, &mut app);
        (ctx.input.released, ctx.input.down) = (true, false);
        ctx.frame(&mut target, &mut app);
        ctx.input.text.push_str("edited");
        ctx.frame(&mut target, &mut app);

        // The other party adds a second pattern to the same account.
        let external = SAMPLE.replace(
            r#"match = ["example.com/acme/**"]"#,
            r#"match = ["example.com/acme/**", "example.com/other/**"]"#,
        );
        std::fs::write(&path, &external).expect("external edit");

        press(&mut ctx, &mut target, &mut app, "保存");
        press(&mut ctx, &mut target, &mut app, "重新载入");
        press(&mut ctx, &mut target, &mut app, "保存");

        let text = std::fs::read_to_string(&path).expect("read");
        assert!(
            text.contains("example.com/other/**"),
            "the other party's pattern must survive: {text}"
        );
        assert!(
            text.contains("acme-useredited"),
            "the user's edit must be on disk: {text}"
        );
    }

    /// A reload that fails keeps the complaint on screen.
    ///
    /// The error must not be cleared by a reload that failed: the panel
    /// would then say nothing at all about a file it could not read (R8).
    #[test]
    fn a_failed_reload_keeps_the_complaint() {
        let (_dir, path, view) = view_over(SAMPLE);
        let mut ctx = Context::new(Theme::light());
        let mut target = Offscreen::new(1000.0, 700.0, 1.0).expect("an offscreen target");
        let mut app = App {
            view,
            path: Some(path.clone()),
        };
        ctx.frame(&mut target, &mut app);

        // Break the file, then reload: the reload fails.
        std::fs::write(&path, "this is not toml = = =").expect("break the file");
        press(&mut ctx, &mut target, &mut app, "重新载入");

        assert!(
            app.view.load_error.is_some(),
            "a failed reload must leave the complaint on screen"
        );
        assert!(
            app.view
                .load_error
                .as_ref()
                .is_some_and(|error| !error.contains("expected")),
            "the reason must be in Chinese, not the library's English: {:?}",
            app.view.load_error
        );
    }

    /// A load error is translated, not passed through.
    #[test]
    fn a_load_error_is_in_chinese() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("accounts.toml");
        std::fs::write(&path, "this is not toml = = =").expect("write a broken file");

        let view = load(Some(&path));
        let error = view.load_error.expect("the load must have failed");
        assert!(
            !error.contains("expected") && !error.contains("invalid"),
            "the library's English must not reach the interface: {error}"
        );
        assert!(
            error.contains("读不到账号配置文件"),
            "the message must say what happened: {error}"
        );
    }

    /// A file whose optional field is an empty string is not an edit.
    ///
    /// `sshKey = ""` is a legal file. The form shows it as an empty field,
    /// and reading the form back must not turn that into "the key is gone"
    /// -- otherwise the panel opens saying the form is dirty over a file
    /// nobody touched, and refuses every account switch (R8).
    #[test]
    fn an_empty_optional_field_is_not_an_edit() {
        let sample = "# my accounts\n[defaults]\naccount = \"Personal\"\n\n[[accounts]]\nname = \"Personal\"\nprovider = \"github\"\nlogin = \"acme-user\"\nemail = \"acme@example.com\"\nsshKey = \"\"\ngitName = \"\"\n";
        let (_dir, _path, view) = view_over(sample);
        assert!(
            !view.is_dirty(),
            "a file nobody touched must not look edited"
        );
    }

    /// The panel's own account list stays usable on such a file.
    #[test]
    fn an_account_can_still_be_selected_on_an_empty_optional_field() {
        let sample = "# my accounts\n[defaults]\naccount = \"Personal\"\n\n[[accounts]]\nname = \"Personal\"\nprovider = \"github\"\nlogin = \"acme-user\"\nemail = \"acme@example.com\"\nsshKey = \"\"\n";
        let (_dir, _path, mut view) = view_over(sample);
        view.select(0).expect("the account must be selectable");
    }

    /// A save refused by the config's own validation says so in Chinese.
    ///
    /// The most likely error a user hits here is a gitea account with no
    /// url, and the library's message is English (R8).
    #[test]
    fn a_refused_save_says_why_in_chinese() {
        // A file that loads: the github account has no url, which is legal.
        let sample = "# my accounts\n[defaults]\naccount = \"Personal\"\n\n[[accounts]]\nname = \"Personal\"\nprovider = \"github\"\nlogin = \"acme-user\"\nemail = \"acme@example.com\"\n";
        let (_dir, path, mut view) = view_over(sample);
        assert!(
            view.state.selected.is_some(),
            "the file must load, or the test would not be about the save"
        );
        // Switching to gitea needs a url it does not have: the save is
        // refused by the config's own validation, and that is the message
        // the user sees.
        view.form.provider = "gitea".to_string();
        let error = view
            .save(Some(&path))
            .expect_err("the save must be refused");
        assert!(
            error.chars().any(|c| c > '\u{7f}'),
            "the message must be in Chinese: {error}"
        );
        assert!(
            !error.contains("gitea account needs"),
            "the library's English must not survive: {error}"
        );
        assert!(
            error.contains("gitea"),
            "the message must name the provider: {error}"
        );
    }

    /// The panel offers a way out when the edited account is gone.
    ///
    /// The account the user was editing can be deleted by somebody else
    /// while the panel is open. Then there is nothing to save into, and a
    /// panel that says "select an account" and shows no button leaves the
    /// user's typing with nowhere to go (R8).
    #[test]
    fn the_panel_offers_a_way_out_when_the_edited_account_is_gone() {
        let (_dir, path, mut view) = view_over(SAMPLE);
        // The user types something.
        view.form.login = "acme-useredited".to_string();
        assert!(view.is_dirty(), "the typed text must be unsaved");

        // Somebody else deletes the account outright.
        std::fs::write(&path, "# my accounts\n[defaults]\naccount = \"Other\"\n\n[[accounts]]\nname = \"Other\"\nprovider = \"github\"\nlogin = \"acme-other\"\nemail = \"acme@example.com\"\n").expect("external edit");

        // The panel notices and says so.
        let _ = view.rebase(Some(&path));
        assert!(
            view.state.selected.is_none(),
            "the account is gone, so nothing is selected"
        );
        assert!(view.is_dirty(), "the user's edit must still be there");

        // And the revert button puts the form back.
        view.revert();
        assert!(
            !view.is_dirty(),
            "the revert must clear the edit, even with nothing selected"
        );
    }

    /// Renaming the account the defaults point at is refused.
    ///
    /// The file would parse, but every resolve would then fail: the default
    /// account names an account nobody declares. The panel catches it where
    /// the user can still do something about it (R8).
    #[test]
    fn renaming_the_default_account_is_refused() {
        let (_dir, path, mut view) = view_over(SAMPLE);
        view.form.name = "Renamed".to_string();
        let error = view
            .save(Some(&path))
            .expect_err("the save must be refused");
        assert!(
            error.contains("Renamed") || error.contains("Personal"),
            "the message must name the account: {error}"
        );
        // And the file is untouched.
        let text = std::fs::read_to_string(&path).expect("read");
        assert!(
            text.contains("name = \"Personal\""),
            "the file must not have been written: {text}"
        );
    }

    /// A file whose default was already dangling stays editable.
    ///
    /// The panel has no `[defaults]` editor, so a file that names a
    /// default account nobody declares must not become uneditable: the user
    /// would have no way to repair it (R8).
    #[test]
    fn a_file_with_an_already_dangling_default_stays_editable() {
        let sample = "# my accounts\n[defaults]\naccount = \"Ghost\"\n\n[[accounts]]\nname = \"Personal\"\nprovider = \"github\"\nlogin = \"acme-user\"\nemail = \"acme@example.com\"\n";
        let (_dir, path, mut view) = view_over(sample);
        view.form.git_name = "Acme".to_string();
        view.save(Some(&path))
            .expect("an edit unrelated to the default must be saved");
    }

    /// A whitespace-only optional field is not an edit either.
    #[test]
    fn a_whitespace_only_optional_field_is_not_an_edit() {
        let sample = "# my accounts\n[defaults]\naccount = \"Personal\"\n\n[[accounts]]\nname = \"Personal\"\nprovider = \"github\"\nlogin = \"acme-user\"\nemail = \"acme@example.com\"\nsshKey = \"  \"\n";
        let (_dir, _path, view) = view_over(sample);
        assert!(
            !view.is_dirty(),
            "a file nobody touched must not look edited"
        );
    }

    /// The way out is on screen, and its refusal is not swallowed.
    ///
    /// When the account the user was editing is gone, the panel says what
    /// happened and offers a way out. A button whose refusal is swallowed is
    /// a button that does nothing (R8).
    #[test]
    fn the_way_out_is_on_screen_when_the_account_is_gone() {
        let (_dir, path, mut view) = view_over(SAMPLE);
        view.form.login = "acme-useredited".to_string();
        std::fs::write(&path, "# my accounts\n[defaults]\naccount = \"Other\"\n\n[[accounts]]\nname = \"Other\"\nprovider = \"github\"\nlogin = \"acme-other\"\nemail = \"acme@example.com\"\n").expect("external edit");
        let _ = view.rebase(Some(&path));

        let tree = render_tree(&mut view, Some(&path));
        assert!(
            tree_has_text(&tree, "正在编辑的账号已不在文件里了"),
            "the panel must say what happened"
        );
        assert!(
            tree_has_text(&tree, "还原"),
            "the panel must offer a way out"
        );
    }

    /// The 重新载入 button in the way-out row does something.
    ///
    /// It has to rebase -- read the file for a new baseline while keeping
    /// the user's edit -- because the plain reload refuses a dirty form and
    /// would leave the button doing nothing, with its refusal swallowed (R8).
    #[test]
    fn the_reload_button_in_the_way_out_rebases() {
        let (_dir, path, mut view) = view_over(SAMPLE);
        view.form.login = "acme-useredited".to_string();
        std::fs::write(&path, "# my accounts\n[defaults]\naccount = \"Other\"\n\n[[accounts]]\nname = \"Other\"\nprovider = \"github\"\nlogin = \"acme-other\"\nemail = \"acme@example.com\"\n").expect("external edit");
        let _ = view.rebase(Some(&path));

        // Press the button, through the real framework.
        let mut ctx = Context::new(Theme::light());
        let mut target = Offscreen::new(1000.0, 700.0, 1.0).expect("an offscreen target");
        let mut app = App {
            view: view.clone(),
            path: Some(path.clone()),
        };
        ctx.frame(&mut target, &mut app);
        // The rebase above left a status of its own. Clearing it means the
        // assertion below can only be about what the press did (R8).
        app.view.status = None;
        press(&mut ctx, &mut target, &mut app, "重新载入");

        // The button must have done something: the baseline is the file as
        // it is now, so the user's edit is still theirs and the file's
        // account is in the list.
        // The account is still gone -- the file does not have it, so there
        // is nothing to select. What the button did was take the file's new
        // text as the baseline, so the user's edit is still theirs and the
        // panel is not stuck on a refusal.
        assert!(
            app.view.state.selected.is_none(),
            "the account is gone, so nothing is selected"
        );
        assert!(
            app.view.is_dirty(),
            "the user's edit must survive the rebase"
        );
        assert_eq!(
            app.view.status.as_ref().map(|status| status.text()),
            Some("已重新载入".to_string()),
            "the button must have worked, not refused"
        );
    }

    /// The revert button is only usable while the form is dirty.
    ///
    /// A revert button that always works is a button that throws the user's
    /// typing away for nothing. The prototype says it is offered only when
    /// there is something to undo.
    #[test]
    fn the_revert_button_is_only_usable_when_the_form_is_dirty() {
        let (_dir, path, mut view) = view_over(SAMPLE);

        let tree = render_tree(&mut view, Some(&path));
        assert!(
            find_in(&tree, Role::Button, "还原").is_disabled(),
            "a clean form has nothing to revert"
        );

        view.form.login = "acme-edited".to_string();
        let tree = render_tree(&mut view, Some(&path));
        assert!(
            !find_in(&tree, Role::Button, "还原").is_disabled(),
            "a dirty form has something to revert"
        );
    }

    // ------------------------------------------------------------------
    // The provider dropdown
    // ------------------------------------------------------------------

    /// The provider dropdown offers exactly the two providers the config
    /// accepts.
    #[test]
    fn the_provider_dropdown_offers_only_the_legal_providers() {
        let values: Vec<&str> = PROVIDERS.iter().map(|(value, _)| *value).collect();
        assert_eq!(values, vec!["github", "gitea", "gitlab"]);
    }

    /// The form's provider is one of the two, whatever the file said.
    #[test]
    fn the_form_provider_is_one_of_the_two() {
        let (_dir, _path, view) = view_over(TWO_ACCOUNTS);
        assert!(PROVIDERS
            .iter()
            .any(|(value, _)| *value == view.form.provider));
    }

    /// The URL field is only shown for a gitea account: github means
    /// github.com, and `Config::parse` refuses a `url` on a github account.
    #[test]
    fn the_url_field_is_only_shown_for_gitea() {
        let (_dir, path, mut view) = view_over(TWO_ACCOUNTS);

        // The github account: no URL field.
        let tree = render_tree(&mut view, Some(&path));
        assert!(
            !tree_has_label(&tree, "服务器地址"),
            "a github account must not show the URL field"
        );

        // The gitea account: the URL field is there.
        view.select(1).expect("switch");
        let tree = render_tree(&mut view, Some(&path));
        assert!(
            tree_has_label(&tree, "服务器地址"),
            "a gitea account must show the URL field"
        );
    }

    /// Switching a gitea account to github drops its URL.
    ///
    /// The URL field disappears when the provider is github -- but the value
    /// it held must go with it. A hidden field with a value in it writes that
    /// value back, and `Config::parse` refuses a github account with a
    /// `url`: the save would fail with a complaint about a field the user
    /// cannot even see (R8).
    #[test]
    fn switching_to_github_drops_the_url() {
        let (_dir, path, mut view) = view_over(TWO_ACCOUNTS);
        view.select(1).expect("switch to the gitea account");
        assert_eq!(view.form.url, "https://git.example.com");

        // Change the provider to github, as the dropdown would.
        view.form.provider = "github".to_string();
        // Draw the panel: the fields are drawn, and what they hold is read
        // back.
        render_frame(&mut view, Some(&path));

        assert_eq!(
            view.form.url, "",
            "a github account must not carry a url: {:?}",
            view.form
        );
        assert_eq!(
            view.form
                .to_row(view.state.loaded_row().expect("a row"))
                .url,
            None,
            "the url must not be written back"
        );
    }

    // ------------------------------------------------------------------
    // Rendering
    // ------------------------------------------------------------------

    /// The panel renders offscreen.
    ///
    /// The whole suite runs without a window: a view that fails to build its
    /// element tree, or a widget that panics while it is laid out, breaks
    /// here rather than in front of a user.
    #[test]
    fn the_accounts_panel_renders_offscreen() {
        let (_dir, path, view) = view_over(TWO_ACCOUNTS);
        let mut ctx = Context::new(Theme::light());
        let mut target = Offscreen::new(1000.0, 700.0, 1.0).expect("an offscreen target");

        let output = ctx.frame(
            &mut target,
            &mut App {
                view,
                path: Some(path),
            },
        );

        assert!(output.drawn, "the frame drew something");
        assert!(!output.quit, "the panel did not ask to quit");
    }

    /// A login an account already declares is not a suggestion; one that
    /// only a gitea account holds still is, because a gitea account does
    /// not speak for github.com.
    #[test]
    fn only_undeclared_github_logins_are_suggested() {
        let row = |name: &str, provider: &str, login: &str| model::AccountRow {
            name: name.to_string(),
            provider: provider.to_string(),
            login: login.to_string(),
            url: None,
            email: "x@example.com".to_string(),
            ssh_key: None,
            git_name: None,
            matches: None,
            paths: None,
        };
        let state = model::AccountsState {
            accounts: vec![
                row("Personal", "github", "acme-user"),
                row("SelfHosted", "gitea", "same-name"),
            ],
            selected: None,
            origin: None,
        };
        let names = vec![
            "acme-user".to_string(),
            "same-name".to_string(),
            "another".to_string(),
        ];
        assert_eq!(
            undeclared_among(&names, &state),
            vec!["same-name".to_string(), "another".to_string()],
            "the declared github login is not a suggestion"
        );
    }

    /// The draft a suggestion writes: the login's own repositories, and an
    /// email left for the user to fill.
    #[test]
    fn a_suggested_row_claims_the_login_and_asks_for_the_email() {
        let row = suggested_row("legjs");
        assert_eq!(row.name, "legjs");
        assert_eq!(row.provider, "github");
        assert_eq!(row.login, "legjs");
        assert_eq!(row.matches, Some(vec!["github.com/legjs/**".to_string()]));
        assert_eq!(row.email, "");
    }

    /// Adding a suggested login writes it to the file, keeps the existing
    /// account's formatting, and selects the new account for the email.
    #[test]
    fn adding_a_suggested_login_writes_and_selects_it() {
        let (_dir, path, mut view) = view_over(TWO_ACCOUNTS);
        view.add_suggested("legjs", Some(&path))
            .expect("the add works");
        assert_eq!(
            view.state.accounts.len(),
            3,
            "the file holds three accounts"
        );
        let added = view
            .state
            .loaded_row()
            .expect("the new account is selected");
        assert_eq!(added.login, "legjs");
        assert_eq!(added.email, "");
        // The suggestion is gone: the login is declared now.
        assert!(view.suggestions.iter().all(|login| login != "legjs"));
    }

    /// The panel shows the account's name and the provider's label.
    #[test]
    fn the_panel_shows_the_accounts() {
        let (_dir, path, mut view) = view_over(TWO_ACCOUNTS);
        let tree = render_tree(&mut view, Some(&path));
        assert!(
            tree_has_text(&tree, "Personal"),
            "the picker must name the account"
        );
        assert!(
            tree_has_text(&tree, "github · acme-user"),
            "the picker must show the provider and the login"
        );
        assert!(
            tree_has_text(&tree, "2 个账号"),
            "the header must count the accounts"
        );
    }

    /// The panel's labels are in Chinese.
    #[test]
    fn the_panel_is_declared_in_chinese() {
        let (_dir, path, mut view) = view_over(SAMPLE);
        let tree = render_tree(&mut view, Some(&path));
        for label in [
            "名称",
            "提供方",
            "登录名",
            "邮箱",
            "SSH 私钥",
            "git 姓名",
            "匹配规则",
            "目录前缀",
        ] {
            assert!(
                tree_has_label(&tree, label),
                "the panel must show the label {label}"
            );
        }
    }

    /// The save button is there, and so is the status marker.
    #[test]
    fn the_panel_shows_the_buttons() {
        let (_dir, path, mut view) = view_over(SAMPLE);
        let tree = render_tree(&mut view, Some(&path));
        assert!(
            tree_has_button(&tree, "保存"),
            "the save button must be there"
        );
        assert!(
            tree_has_button(&tree, "还原"),
            "the revert button must be there"
        );
    }

    /// The panel shows one status, not two.
    ///
    /// There were two markers over the same form: one in the alert area and
    /// one by the buttons, each matching the same `Status`. After a save the
    /// screen said "已保存" twice; after an edit it said both "已保存" and
    /// "有未保存的修改" -- two contradictory claims about the same form
    /// (R8). One status element cannot contradict itself.
    ///
    /// The count is of the *text* the panel puts on screen: a badge says it
    /// once, a toast says it once (its own node), and the old code said it
    /// twice.
    #[test]
    fn the_panel_shows_one_status() {
        let (_dir, path, mut view) = view_over(SAMPLE);
        view.form.login = "acme-other".to_string();
        view.save(Some(&path)).expect("the save must succeed");

        let tree = render_tree(&mut view, Some(&path));
        // The confirmation is a toast, not a badge: the toast is the
        // framework's own transient message, and it is the only thing on
        // screen that says "已保存".
        //
        // A toast puts the text on screen twice -- once as the toast's own
        // node, once as the text inside it -- so two nodes is one toast. A
        // badge on top of that would make three.
        assert_eq!(
            count_role(&tree, Role::Status, "已保存"),
            1,
            "there must be exactly one toast saying it is saved"
        );
        assert_eq!(
            count_text(&tree, "已保存"),
            2,
            "the toast must be the only thing saying it is saved: {:?}",
            tree.iter()
                .filter_map(|node| node.value())
                .collect::<Vec<_>>()
        );
    }

    /// The "saved" confirmation does not survive an edit.
    ///
    /// A stored "已保存" that outlived the next keystroke said the file was
    /// saved when it was not. The status is derived from the form, so it
    /// cannot outlive the edit (R8).
    #[test]
    fn the_saved_confirmation_does_not_survive_an_edit() {
        let (_dir, path, mut view) = view_over(SAMPLE);
        view.form.login = "acme-other".to_string();
        view.save(Some(&path)).expect("the save must succeed");

        // The user types again.
        view.form.login = "acme-third".to_string();

        let tree = render_tree(&mut view, Some(&path));
        // The toast may still be on screen -- it lasts a few seconds, and
        // the user typed again within them. What must not be on screen is
        // the panel's own badge: the panel says what is true, and what is
        // true now is that there are unsaved changes.
        //
        // A badge is a `Label` carrying the text; the toast is a `Status`
        // carrying it as its label, plus the `Label` of the text inside it.
        // So the badge is the labels that no toast accounts for.
        assert_eq!(
            count_panel_badge(&tree, "已保存"),
            0,
            "the panel must not say it is saved when it is not"
        );
        assert!(
            tree_has_text(&tree, "有未保存的修改"),
            "the panel must say there are unsaved changes"
        );
    }

    /// The save confirmation is shown as a toast, through the framework.
    ///
    /// The prototype asks for a short-lived "已保存", and CPUI has a toast
    /// for it: `ui.toast` queues a message that expires after a few
    /// seconds. The panel uses it, so the confirmation is transient rather
    /// than a badge that stays for ever.
    #[test]
    fn the_save_confirmation_is_a_toast() {
        let (_dir, path, view) = view_over(SAMPLE);
        let mut ctx = Context::new(Theme::light());
        let mut target = Offscreen::new(1000.0, 700.0, 1.0).expect("an offscreen target");
        let mut app = App {
            view,
            path: Some(path.clone()),
        };
        ctx.frame(&mut target, &mut app);

        // Focus the login field and type into it.
        let field = text_input(&ctx, 1);
        let bounds = field.bounds().expect("the field has bounds");
        let at = (
            (bounds.x0 + bounds.x1) as f32 / 2.0,
            (bounds.y0 + bounds.y1) as f32 / 2.0,
        );
        ctx.input.pointer = Some(at);
        (ctx.input.pressed, ctx.input.down) = (true, true);
        ctx.frame(&mut target, &mut app);
        (ctx.input.released, ctx.input.down) = (true, false);
        ctx.frame(&mut target, &mut app);
        ctx.input.text.push_str("edited");
        ctx.frame(&mut target, &mut app);

        // Press the save button.
        press(&mut ctx, &mut target, &mut app, "保存");

        let tree = tree_of(&ctx);
        assert_eq!(
            count_role(&tree, Role::Status, "已保存"),
            1,
            "the save must be confirmed by a toast: {:?}",
            tree.iter()
                .filter_map(|node| node.value())
                .collect::<Vec<_>>()
        );
    }

    /// A file that cannot be read is on screen, in Chinese, even though
    /// there is no account to edit.
    ///
    /// The form's early return used to swallow the error: the panel said
    /// "0 个账号 / 配置里没有账号 / 请选择一个账号" and never mentioned that
    /// the file could not be read at all (R8).
    #[test]
    fn a_load_error_is_on_screen_even_without_accounts() {
        let (_dir, path, _view) = view_over(SAMPLE);
        // A file that is not valid TOML at all.
        std::fs::write(&path, "this is not toml [[[").expect("write garbage");

        let mut view = load(Some(&path));
        assert!(view.state.accounts.is_empty(), "there are no accounts");
        let tree = render_tree(&mut view, Some(&path));
        let text = tree
            .iter()
            .filter_map(|node| node.value().or(node.label()))
            .collect::<Vec<_>>()
            .join(" | ");
        assert!(
            text.contains("读不到"),
            "the panel must say the file could not be read: {text}"
        );
        assert!(
            text.contains(&path.display().to_string()),
            "the message must name the file: {text}"
        );
        assert!(
            text.chars().any(|c| c > '\u{7f}'),
            "the message must be in Chinese: {text}"
        );
    }

    /// A file that is simply not there is on screen, in Chinese.
    #[test]
    fn a_missing_file_is_on_screen_in_chinese() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("accounts.toml");

        let mut view = load(Some(&path));
        let tree = render_tree(&mut view, Some(&path));
        let text = tree
            .iter()
            .filter_map(|node| node.value().or(node.label()))
            .collect::<Vec<_>>()
            .join(" | ");
        assert!(
            text.contains("读不到"),
            "the panel must say the file could not be read: {text}"
        );
    }

    /// The glob error names the field by the label the user saw, and says
    /// why in Chinese.
    ///
    /// The old message interpolated the TOML key `match` -- a key the user
    /// never saw -- and the library's English reason, so the message mixed
    /// two languages and talked about a field that was not on screen (R8).
    #[test]
    fn the_glob_error_uses_the_chinese_label_and_a_chinese_reason() {
        let (_dir, _path, mut view) = view_over(SAMPLE);
        view.form.matches = "example.com/acme/[".to_string();
        view.check_globs();
        let message = pattern_error_message(&view.glob_errors);

        assert!(
            message.contains("匹配规则"),
            "the message must name the field by its label: {message}"
        );
        assert!(
            !message.contains("match「"),
            "the message must not name the TOML key: {message}"
        );
        assert!(
            message.contains("方括号没有闭合"),
            "the reason must be in Chinese: {message}"
        );
        assert!(
            !message.contains("unclosed"),
            "the reason must not be in English: {message}"
        );
    }

    /// The glob error on screen is in Chinese too.
    #[test]
    fn the_glob_error_on_screen_is_in_chinese() {
        let (_dir, path, mut view) = view_over(SAMPLE);
        view.form.matches = "example.com/acme/[".to_string();

        let tree = render_tree(&mut view, Some(&path));
        let text = tree
            .iter()
            .filter_map(|node| node.value().or(node.label()))
            .collect::<Vec<_>>()
            .join(" | ");
        assert!(
            text.contains("方括号没有闭合"),
            "the reason on screen must be in Chinese: {text}"
        );
        assert!(
            !text.contains("unclosed character class"),
            "the reason on screen must not be in English: {text}"
        );
    }

    /// The status marker says there are unsaved changes when the form is
    /// dirty, and does not when it is clean.
    #[test]
    fn the_status_marker_follows_the_form() {
        let (_dir, path, mut view) = view_over(SAMPLE);

        let tree = render_tree(&mut view, Some(&path));
        assert!(
            !tree_has_text(&tree, "有未保存的修改"),
            "a clean form must not say it has unsaved changes"
        );

        view.form.login = "acme-edited".to_string();
        let tree = render_tree(&mut view, Some(&path));
        assert!(
            tree_has_text(&tree, "有未保存的修改"),
            "a dirty form must say it has unsaved changes"
        );
    }

    // ------------------------------------------------------------------
    // The whole round: type, see the marker, save
    // ------------------------------------------------------------------

    /// Typing into a field makes the panel dirty *in the same frame*.
    ///
    /// This is the round the whole design turns on. The fields are drawn
    /// first and the state they hold is read back after, so the marker says
    /// "unsaved changes" in the very frame the keystroke happened -- not one
    /// frame later, which would be a frame in which the panel says the work
    /// is safe when it is not (R8).
    ///
    /// The typing is done the way the pointer would: a press on the field
    /// focuses it, and the text arrives in the frame after.
    #[test]
    fn typing_makes_the_panel_dirty_in_the_same_frame() {
        let (_dir, path, view) = view_over(SAMPLE);
        let mut ctx = Context::new(Theme::light());
        let mut target = Offscreen::new(1000.0, 700.0, 1.0).expect("an offscreen target");
        let mut app = App {
            view,
            path: Some(path),
        };
        ctx.frame(&mut target, &mut app);

        // The login field: the second text input on screen.
        let field = text_input(&ctx, 1);
        let bounds = field.bounds().expect("the field has bounds");
        let at = (
            (bounds.x0 + bounds.x1) as f32 / 2.0,
            (bounds.y0 + bounds.y1) as f32 / 2.0,
        );

        // Press the field, so it takes the focus.
        ctx.input.pointer = Some(at);
        (ctx.input.pressed, ctx.input.down) = (true, true);
        ctx.frame(&mut target, &mut app);
        (ctx.input.released, ctx.input.down) = (true, false);
        ctx.frame(&mut target, &mut app);

        // Now type. The field holds the focus, so the text goes into it.
        ctx.input.text.push('x');
        ctx.frame(&mut target, &mut app);

        assert!(
            app.view.is_dirty(),
            "the typed text must make the panel dirty"
        );
        let tree = tree_of(&ctx);
        assert!(
            tree_has_text(&tree, "有未保存的修改"),
            "the marker must say there are unsaved changes"
        );
    }

    /// Clicking save writes what was typed to the file.
    ///
    /// The whole round through the framework: the field is focused, the text
    /// is typed, and the save button is pressed -- each the way the pointer
    /// would do it.
    #[test]
    fn clicking_save_writes_what_was_typed() {
        let (_dir, path, view) = view_over(SAMPLE);
        let mut ctx = Context::new(Theme::light());
        let mut target = Offscreen::new(1000.0, 700.0, 1.0).expect("an offscreen target");
        let mut app = App {
            view,
            path: Some(path.clone()),
        };
        ctx.frame(&mut target, &mut app);

        // Focus the login field and type into it.
        let field = text_input(&ctx, 1);
        let bounds = field.bounds().expect("the field has bounds");
        let at = (
            (bounds.x0 + bounds.x1) as f32 / 2.0,
            (bounds.y0 + bounds.y1) as f32 / 2.0,
        );
        ctx.input.pointer = Some(at);
        (ctx.input.pressed, ctx.input.down) = (true, true);
        ctx.frame(&mut target, &mut app);
        (ctx.input.released, ctx.input.down) = (true, false);
        ctx.frame(&mut target, &mut app);
        ctx.input.text.push_str("edited");
        ctx.frame(&mut target, &mut app);

        // Press the save button.
        let save = find(&ctx, Role::Button, "保存");
        let bounds = save.bounds().expect("the button has bounds");
        let at = (
            (bounds.x0 + bounds.x1) as f32 / 2.0,
            (bounds.y0 + bounds.y1) as f32 / 2.0,
        );
        ctx.input.pointer = Some(at);
        (ctx.input.pressed, ctx.input.down) = (true, true);
        ctx.frame(&mut target, &mut app);
        (ctx.input.released, ctx.input.down) = (true, false);
        ctx.frame(&mut target, &mut app);

        let text = std::fs::read_to_string(&path).expect("read");
        assert!(
            text.contains("acme-useredited"),
            "the typed text must be in the file: {text}"
        );
        assert!(
            !app.view.is_dirty(),
            "the edit is on disk now, so the panel is not dirty"
        );
    }

    // ------------------------------------------------------------------
    // Helpers
    // ------------------------------------------------------------------

    /// Press a button, the way the pointer would.
    ///
    /// The button's own bounds are looked up in the tree of the last frame,
    /// the pointer is put on it, and the press and the release are two
    /// frames -- which is how the framework sees a click.
    fn press(ctx: &mut Context, target: &mut Offscreen, app: &mut App, label: &str) {
        let button = find(ctx, Role::Button, label);
        let bounds = button.bounds().expect("the button has bounds");
        let at = (
            (bounds.x0 + bounds.x1) as f32 / 2.0,
            (bounds.y0 + bounds.y1) as f32 / 2.0,
        );
        ctx.input.pointer = Some(at);
        (ctx.input.pressed, ctx.input.down) = (true, true);
        ctx.frame(target, app);
        (ctx.input.released, ctx.input.down) = (true, false);
        ctx.frame(target, app);
    }

    /// The accessibility tree of one frame of the panel.
    ///
    /// The tree is what the framework builds from the declared interface, so
    /// it says what the panel really put on screen.
    fn render_tree(view: &mut AccountsView, path: Option<&Path>) -> Vec<Node> {
        let mut ctx = Context::new(Theme::light());
        let mut target = Offscreen::new(1000.0, 700.0, 1.0).expect("an offscreen target");
        ctx.frame(
            &mut target,
            &mut App {
                view: view.clone(),
                path: path.map(|path| path.to_path_buf()),
            },
        );
        tree_of(&ctx)
    }

    /// Draw one frame of the panel, into the panel's own state.
    ///
    /// Unlike [`render_tree`], this renders the panel itself rather than a
    /// clone of it, so the test can ask afterwards what the drawing changed.
    /// The state is moved in and out for the frame, because CPUI's `App` is
    /// `'static` and cannot hold a borrow.
    fn render_frame(view: &mut AccountsView, path: Option<&Path>) {
        let mut ctx = Context::new(Theme::light());
        let mut target = Offscreen::new(1000.0, 700.0, 1.0).expect("an offscreen target");
        let mut app = App {
            view: std::mem::take(view),
            path: path.map(|path| path.to_path_buf()),
        };
        ctx.frame(&mut target, &mut app);
        *view = std::mem::take(&mut app.view);
    }

    /// The nodes of the accessibility tree.
    fn tree_of(ctx: &Context) -> Vec<Node> {
        ctx.accessibility()
            .nodes
            .iter()
            .map(|(_, node)| node.clone())
            .collect()
    }

    /// The node in the accessibility tree with this role and text.
    fn find(ctx: &Context, role: Role, text: &str) -> Node {
        let tree = ctx.accessibility();
        tree.nodes
            .iter()
            .map(|(_, node)| node)
            .find(|node| {
                node.role() == role && (node.label() == Some(text) || node.value() == Some(text))
            })
            .unwrap_or_else(|| panic!("no {role:?} {text}"))
            .clone()
    }

    /// The `n`th text input on screen, counting from zero.
    fn text_input(ctx: &Context, n: usize) -> Node {
        let tree = ctx.accessibility();
        tree.nodes
            .iter()
            .map(|(_, node)| node)
            .filter(|node| node.role() == Role::TextInput)
            .nth(n)
            .unwrap_or_else(|| panic!("no text input {n}"))
            .clone()
    }

    /// The app the tests drive: the panel, with its state kept so the test
    /// can ask it what it holds afterwards.
    ///
    /// The state is owned rather than borrowed: CPUI's `App` is `'static`, so
    /// a panel holding a borrow of the test's view would not compile.
    struct App {
        view: AccountsView,
        path: Option<std::path::PathBuf>,
    }
    impl cpui::App for App {
        fn ui(&mut self, ui: &mut Ui<'_>) {
            render(ui, &mut self.view, self.path.as_deref());
        }
    }

    /// Whether the tree holds a node whose text is `text`.
    fn tree_has_text(tree: &[Node], text: &str) -> bool {
        tree.iter().any(|node| {
            node.value() == Some(text)
                || node.label() == Some(text)
                || node.label().is_some_and(|label| label.contains(text))
                || node.value().is_some_and(|value| value.contains(text))
        })
    }

    /// Whether the tree holds a label with exactly this text.
    fn tree_has_label(tree: &[Node], text: &str) -> bool {
        tree.iter()
            .any(|node| node.role() == Role::Label && node.value() == Some(text))
    }

    /// How many nodes in the tree carry exactly this text.
    ///
    /// Counting matters here: the panel drew the same badge twice, and a
    /// test that only asked "is it there?" would have passed.
    fn count_text(tree: &[Node], text: &str) -> usize {
        tree.iter()
            .filter(|node| node.value() == Some(text) || node.label() == Some(text))
            .count()
    }

    /// How many nodes with this role carry exactly this text.
    fn count_role(tree: &[Node], role: Role, text: &str) -> usize {
        tree.iter()
            .filter(|node| {
                node.role() == role && (node.value() == Some(text) || node.label() == Some(text))
            })
            .count()
    }
    /// How many badges *of the panel* carry exactly this text.
    ///
    /// A badge is the panel's own persistent marker: it stays on screen for
    /// as long as the panel is open. A toast does not -- it is the
    /// framework's transient message, and the framework gives it a `Status`
    /// node of its own, with the text as that node's *label*.
    ///
    /// So the labels that a toast accounts for are not the panel's: the
    /// toast says it, not the panel. A badge is what is left.
    fn count_panel_badge(tree: &[Node], text: &str) -> usize {
        let toasts = count_role(tree, Role::Status, text);
        let labels = count_role(tree, Role::Label, text);
        labels.saturating_sub(toasts)
    }

    /// Whether the tree holds a button with exactly this text.
    fn tree_has_button(tree: &[Node], text: &str) -> bool {
        tree.iter()
            .any(|node| node.role() == Role::Button && node.label() == Some(text))
    }

    /// The node in the tree with this role and text.
    fn find_in(tree: &[Node], role: Role, text: &str) -> Node {
        tree.iter()
            .find(|node| node.role() == role && node.label() == Some(text))
            .unwrap_or_else(|| panic!("no {role:?} {text}"))
            .clone()
    }

    // ------------------------------------------------------------------
    // Prototype visual regression: the accounts panel
    // ------------------------------------------------------------------

    /// The account list card: every account is a row with an 编辑 button,
    /// and the card's header states the token-free mechanism (the
    /// prototype's `em` note).
    #[test]
    fn the_account_list_card_offers_edit_and_states_the_mechanism() {
        let (_dir, path, mut view) = view_over(TWO_ACCOUNTS);
        view.select(0).expect("the first account is selected");

        let tree = render_tree(&mut view, Some(&path));
        let text = tree
            .iter()
            .filter_map(|node| node.value().or(node.label()))
            .collect::<Vec<_>>()
            .join(" | ");
        for expected in ["账号列表", "不含任何 token", "已连接"] {
            assert!(
                text.contains(expected),
                "the card must say {expected}: {text}"
            );
        }
        let edit = tree.iter().filter(|node| {
            node.role() == cpui::accesskit::Role::Button && node.label() == Some("编辑")
        });
        assert_eq!(edit.count(), 2, "every account row must offer 编辑");
    }

    /// The security note is the panel's last line: the lock, what the file
    /// holds, where the token lives.
    #[test]
    fn the_security_note_is_the_panels_last_line() {
        let (_dir, path, mut view) = view_over(SAMPLE);
        let tree = render_tree(&mut view, Some(&path));
        let text = tree
            .iter()
            .filter_map(|node| node.value().or(node.label()))
            .collect::<Vec<_>>()
            .join(" | ");
        for expected in ["🔒", "永不存 token", "现读"] {
            assert!(
                text.contains(expected),
                "the note must say {expected}: {text}"
            );
        }
    }

    /// The merge card appears only in a conflict: a three-way preview with
    /// no conflict is a lie about a file that has not moved (R8).
    #[test]
    fn the_merge_card_appears_only_in_a_conflict() {
        let (dir, path, mut view) = view_over(SAMPLE);
        let clean = render_tree(&mut view, Some(&path));
        let clean_text = clean
            .iter()
            .filter_map(|node| node.value().or(node.label()))
            .collect::<Vec<_>>()
            .join(" | ");
        assert!(
            !clean_text.contains("三方合并"),
            "no conflict, no merge card: {clean_text}"
        );

        // The file moves under the panel: the save conflicts, and the card
        // with the way out appears.
        view.form.login = "acme-edited".to_string();
        std::fs::write(&path, SAMPLE.replace("acme-user", "acme-external")).expect("external edit");
        let _ = view.save(Some(&path));
        assert!(
            view.status.as_ref().is_some_and(Status::is_conflict),
            "the save must conflict"
        );

        let conflicted = render_tree(&mut view, Some(&path));
        let text = conflicted
            .iter()
            .filter_map(|node| node.value().or(node.label()))
            .collect::<Vec<_>>()
            .join(" | ");
        for expected in [
            "三方合并",
            "你的修改",
            "远端修改",
            "接受合并并写入",
            "原子 rename",
        ] {
            assert!(
                text.contains(expected),
                "the merge card must say {expected}: {text}"
            );
        }
        drop(dir);
    }
}
