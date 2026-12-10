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

use cpui::{Align, Theme, Ui};

use crate::model::{self, AccountRow, AccountsState, PatternError};

/// The providers the config accepts, and the only two the dropdown offers.
///
/// `Config::parse` refuses any other provider, so a free-text field would let
/// the user write a file that does not load. The dropdown cannot: the value is
/// always one of these two.
pub const PROVIDERS: [(&str, &str); 2] = [("github", "GitHub"), ("gitea", "Gitea")];

/// The width of the account list, in logical pixels.
const LIST_WIDTH: f32 = 268.0;

/// The width of the form's label column, in logical pixels.
const LABEL_WIDTH: f32 = 104.0;

/// What the panel says about the last thing that happened.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Status {
    /// The account was written to the file.
    Saved,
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
            Status::Saved => "已保存".to_string(),
            Status::Reloaded => "已重新载入".to_string(),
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
}

impl Default for AccountsView {
    /// A panel with nothing in it: no accounts, no form, no file.
    fn default() -> AccountsView {
        AccountsView {
            state: AccountsState {
                accounts: Vec::new(),
                selected: None,
            },
            form: Form::default(),
            status: None,
            glob_errors: Vec::new(),
            baseline: String::new(),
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
    pub fn to_row(&self, loaded: &AccountRow) -> AccountRow {
        AccountRow {
            name: self.name.clone(),
            provider: self.provider.clone(),
            login: self.login.clone(),
            url: model::non_empty(&self.url),
            email: self.email.clone(),
            ssh_key: model::non_empty(&self.ssh_key),
            git_name: model::non_empty(&self.git_name),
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
            status: Some(Status::Error("没有可用的账号配置文件".to_string())),
            ..AccountsView::default()
        };
    };
    match model::load_accounts(path) {
        Ok((state, baseline)) => {
            let form = state.loaded_row().map(Form::from_row).unwrap_or_default();
            AccountsView {
                state,
                form,
                status: None,
                glob_errors: Vec::new(),
                baseline,
            }
        }
        Err(error) => AccountsView {
            status: Some(Status::Error(error)),
            ..AccountsView::default()
        },
    }
}

impl AccountsView {
    /// The panel's state, read from the file at `path`.
    pub fn new(path: Option<&Path>) -> AccountsView {
        load(path)
    }

    /// Whether the form holds edits that are not on disk.
    pub fn is_dirty(&self) -> bool {
        match self.state.loaded_row() {
            Some(loaded) => self.form.to_row(loaded) != *loaded,
            None => false,
        }
    }

    /// The bad glob patterns in the form, checked now.
    ///
    /// `Config::parse` does not check glob syntax: `match = ["["]` parses and
    /// only fails at resolve time, with nothing on screen to say why. The
    /// check happens here, in the field the user typed it in (R8).
    pub fn check_globs(&mut self) {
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
    pub fn select(&mut self, index: usize) -> Result<(), String> {
        if self.is_dirty() {
            let message = "有未保存的修改：请先保存或还原，再切换账号".to_string();
            self.status = Some(Status::Error(message.clone()));
            return Err(message);
        }
        let Some(row) = self.state.accounts.get(index).cloned() else {
            let message = format!("没有第 {index} 个账号");
            self.status = Some(Status::Error(message.clone()));
            return Err(message);
        };
        self.state.selected = Some(index);
        self.form = Form::from_row(&row);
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
    pub fn reload(&mut self, path: Option<&Path>) -> Result<(), String> {
        if self.is_dirty() {
            let message = "有未保存的修改：请先保存或还原，再重新载入".to_string();
            self.status = Some(Status::Error(message.clone()));
            return Err(message);
        }
        let Some(path) = path else {
            let message = "没有可重新载入的账号配置文件".to_string();
            self.status = Some(Status::Error(message.clone()));
            return Err(message);
        };
        // The model's own reload does the work: it refuses a dirty form too,
        // and it hands back the file's new text as the next baseline.
        let row = self
            .form
            .to_row(self.state.loaded_row().unwrap_or(&EMPTY_ROW));
        match self.state.reload_accounts(path, &row) {
            Ok(baseline) => {
                self.form = self
                    .state
                    .loaded_row()
                    .map(Form::from_row)
                    .unwrap_or_default();
                self.baseline = baseline;
                self.status = Some(Status::Reloaded);
                self.glob_errors.clear();
                Ok(())
            }
            Err(error) => {
                self.status = Some(Status::Error(error.clone()));
                Err(error)
            }
        }
    }

    /// Write the form to the file.
    ///
    /// The file's new text comes back as the next baseline: without it the
    /// second save would report a conflict against the file this one wrote.
    pub fn save(&mut self, path: Option<&Path>) -> Result<(), String> {
        let Some(path) = path else {
            let message = "没有可保存的账号配置文件".to_string();
            self.status = Some(Status::Error(message.clone()));
            return Err(message);
        };
        let Some(loaded) = self.state.loaded_row().cloned() else {
            let message = "没有选中的账号".to_string();
            self.status = Some(Status::Error(message.clone()));
            return Err(message);
        };
        let row = self.form.to_row(&loaded);
        self.glob_errors = model::check_patterns(&row);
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
                self.status = Some(Status::Saved);
                Ok(())
            }
            Err(error) => {
                // Do not clear the form: the user's edits are still there to
                // retry or copy out, and the message says what went wrong
                // (R8).
                let status = match &on_disk {
                    Ok(text) if text != &self.baseline => Status::Conflict(conflict_message(path)),
                    Err(_) => {
                        Status::Error(format!("读不到 {}：文件可能已被移动或删除", path.display()))
                    }
                    Ok(_) => Status::Error(error.clone()),
                };
                self.status = Some(status);
                Err(error)
            }
        }
    }

    /// Put the form back to what the file holds.
    ///
    /// The edits are dropped, so this is the user's own undo: the button is
    /// offered only while the form is dirty, and the dirty answer is asked of
    /// the form at the moment it is needed.
    pub fn revert(&mut self) {
        if let Some(loaded) = self.state.loaded_row() {
            self.form = Form::from_row(loaded);
        }
        self.glob_errors.clear();
        self.status = None;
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
fn conflict_message(path: &Path) -> String {
    format!("{} 在磁盘上已被改动：请先重新载入，再保存", path.display())
}

/// The message for the bad patterns in the form.
fn pattern_error_message(errors: &[PatternError]) -> String {
    let detail = errors
        .iter()
        .map(|error| format!("{}「{}」：{}", error.field, error.pattern, error.reason))
        .collect::<Vec<_>>()
        .join("；");
    format!("匹配规则有误：{detail}")
}

/// The colour of a provider's dot.
///
/// The colours are the theme's own, or the provider's own: a provider is a
/// *semantic* choice, so its colour must mean the same thing in both themes.
/// github is the purple it is everywhere else, gitea the green of its own
/// logo, and an unknown provider the muted grey.
fn provider_color(provider: &str, theme: &Theme) -> cpui::Color {
    match provider {
        "github" => cpui::Color::hex(0x6e40c9),
        "gitea" => cpui::Color::hex(0x609926),
        _ => theme.muted_foreground,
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
    ui.row()
        .w_fill()
        .h_fill()
        .gap(16)
        .p(16)
        .items_start()
        .children(|ui| {
            render_list(ui, view);
            render_form(ui, view, path);
        });
}

/// The account list, on the left.
fn render_list(ui: &mut Ui<'_>, view: &mut AccountsView) {
    let theme = ui.theme();
    let count = view.state.accounts.len();
    let selected = view.state.selected;

    ui.column().w(LIST_WIDTH).h_fill().gap(8).children(|ui| {
        ui.text(format_args!("{count} 个账号")).muted().text_sm();
        if count == 0 {
            ui.text("配置里没有账号").muted();
            return;
        }
        let rows: Vec<(usize, AccountRow)> =
            view.state.accounts.iter().cloned().enumerate().collect();
        ui.column().w_fill().gap(4).children(|ui| {
            for (index, row) in rows {
                let is_selected = selected == Some(index);
                let dot = provider_color(&row.provider, &theme);
                let (_, clicked) = ui
                    .row()
                    .w_fill()
                    .gap(8)
                    .px(8)
                    .py(6)
                    .rounded(theme.radius_sm)
                    .bg(if is_selected {
                        theme.muted
                    } else {
                        theme.background.alpha(0.0)
                    })
                    .children_with_response(|ui| {
                        // The provider's dot: a filled circle, drawn as a
                        // rounded square with a full radius.
                        ui.canvas(8.0, 8.0).pointer_events_none().paint(|p| {
                            p.rounded(cpui::Rect::new(0.0, 0.0, 8.0, 8.0), 4.0, dot);
                        });
                        ui.column().gap(0).children(|ui| {
                            ui.text(&row.name).font_medium();
                            ui.text(format_args!("{} · {}", row.provider, row.login))
                                .muted()
                                .text_sm();
                        });
                    });
                if clicked.clicked() {
                    let _ = view.select(index);
                }
            }
        });
    });
}

/// The form, on the right.
///
/// The fields are declared first and the state they hold is read back after,
/// so the marker below them describes the values the fields hold *now*.
fn render_form(ui: &mut Ui<'_>, view: &mut AccountsView, path: Option<&Path>) {
    let selected = view.state.selected.is_some();

    ui.column().w_fill().h_fill().gap(12).children(|ui| {
        if !selected {
            ui.text("请选择一个账号").muted();
            return;
        }
        // The fields, drawn into the form the panel holds. The panel writes
        // them back after this, so what the user typed is what the panel
        // knows.
        let mut form = view.form.clone();
        render_fields(ui, &mut form);
        view.form = form;

        // Now that the fields have been drawn, the panel knows what they say.
        // Everything below reads the panel's own state, not a copy of it
        // taken before the fields were drawn.
        view.check_globs();
        let dirty = view.is_dirty();

        if let Some(status) = view.status.clone() {
            render_status(ui, &status);
        }
        let danger = ui.theme().danger;
        for error in &view.glob_errors {
            ui.text(format_args!(
                "{}「{}」无效：{}",
                error.field, error.pattern, error.reason
            ))
            .text_color(danger)
            .text_sm();
        }
        render_actions(ui, view, path, dirty);
    });
}

/// The form's fields.
fn render_fields(ui: &mut Ui<'_>, form: &mut Form) {
    render_field(ui, "名称", &mut form.name, |ui, value| {
        ui.text_input(value).w_fill();
    });
    render_provider(ui, &mut form.provider);
    render_field(ui, "登录名", &mut form.login, |ui, value| {
        ui.text_input(value).w_fill();
    });
    // A github account means github.com, and the config refuses a `url` on
    // one, so the field is not offered where it cannot be used -- and the
    // value is dropped, not just hidden. A hidden field with a value in it
    // would write that value back: `Config::parse` rejects a github account
    // with a `url`, so the save would fail with a message about a field the
    // user cannot even see (R8).
    if form.provider == "gitea" {
        render_field(ui, "服务器地址", &mut form.url, |ui, value| {
            ui.text_input(value)
                .placeholder("https://git.example.com")
                .w_fill();
        });
    } else {
        form.url.clear();
    }
    render_field(ui, "邮箱", &mut form.email, |ui, value| {
        ui.text_input(value).w_fill();
    });
    render_field(ui, "SSH 私钥", &mut form.ssh_key, |ui, value| {
        ui.text_input(value)
            .placeholder("~/.ssh/id_ed25519")
            .w_fill();
    });
    render_field(ui, "git 姓名", &mut form.git_name, |ui, value| {
        ui.text_input(value).w_fill();
    });
    render_field(ui, "匹配规则", &mut form.matches, |ui, value| {
        ui.text_input(value).multiline(4).w_fill();
    });
    render_field(ui, "目录前缀", &mut form.paths, |ui, value| {
        ui.text_input(value).multiline(3).w_fill();
    });
}

/// The status marker: the message the panel is showing.
///
/// A badge for the states that are not a complaint -- saved, reloaded,
/// unsaved -- and an alert for the two that are: the write failed, or the
/// file moved under the panel.
fn render_status(ui: &mut Ui<'_>, status: &Status) {
    match status {
        Status::Saved => {
            ui.badge("已保存").success();
        }
        Status::Reloaded => {
            ui.badge("已重新载入").success();
        }
        Status::Error(message) => {
            ui.alert(message).danger();
        }
        Status::Conflict(message) => {
            ui.alert(message).warning();
        }
    }
}

/// The status marker at the bottom of the form.
///
/// The same states as [`render_status`], but quieter: the marker by the
/// buttons says how the form stands, and a complaint here would say it
/// twice.
fn render_marker(ui: &mut Ui<'_>, status: &Status) {
    let theme = ui.theme();
    match status {
        Status::Saved => {
            ui.badge("已保存").success();
        }
        Status::Reloaded => {
            ui.badge("已重新载入").success();
        }
        Status::Error(message) => {
            ui.text(message).text_color(theme.danger).text_sm();
        }
        Status::Conflict(message) => {
            ui.text(message).text_color(theme.warning).text_sm();
        }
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
        ui.text("提供方")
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
/// reload discards the form, and the panel refuses one while the form is
/// dirty. A conflict is the exception -- the file moved under the panel, so
/// the reload is the way out -- and it is offered even then, because the
/// user's own edit is kept by the refusal that follows it.
fn render_actions(ui: &mut Ui<'_>, view: &mut AccountsView, path: Option<&Path>, dirty: bool) {
    let conflict = view.status.as_ref().is_some_and(Status::is_conflict);
    ui.row().w_fill().gap(8).items_center().children(|ui| {
        if ui.button("保存").primary().clicked() {
            let _ = view.save(path);
        }
        if ui.button("还原").outline().disabled(!dirty).clicked() {
            view.revert();
        }
        if ui
            .button("重新载入")
            .ghost()
            .disabled(dirty && !conflict)
            .clicked()
        {
            let _ = view.reload(path);
        }
        ui.spacer();
        if dirty {
            ui.badge("有未保存的修改").primary();
        } else if let Some(status) = &view.status {
            render_marker(ui, status);
        }
    });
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
        assert_eq!(view.status, Some(Status::Saved));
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
    /// button must not be greyed out there. The reload itself is still
    /// refused -- the user's edit is kept -- but the way out is offered
    /// (R8).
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
    fn the_provider_dropdown_offers_only_the_two_legal_providers() {
        let values: Vec<&str> = PROVIDERS.iter().map(|(value, _)| *value).collect();
        assert_eq!(values, vec!["github", "gitea"]);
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

    /// The panel shows the account's name and the provider's label.
    #[test]
    fn the_panel_shows_the_accounts() {
        let (_dir, path, mut view) = view_over(TWO_ACCOUNTS);
        let tree = render_tree(&mut view, Some(&path));
        assert!(
            tree_has_text(&tree, "Personal"),
            "the list must name the account"
        );
        assert!(
            tree_has_text(&tree, "github · acme-user"),
            "the list must show the provider and the login"
        );
        assert!(
            tree_has_text(&tree, "2 个账号"),
            "the list must count the accounts"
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
}
