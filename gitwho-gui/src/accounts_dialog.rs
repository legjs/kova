//! The account management dialog: every account in accounts.toml, editable
//! and deletable here, with new accounts made from the same form.
//!
//! Editing an existing account goes through [`AccountsView`]'s own save
//! path (validation, conflict handling, atomic write, comments kept) so the
//! dialog cannot diverge from the panel's rules. Adding and deleting go
//! through the library's toml_edit edits (`model::add_account` /
//! `model::delete_account`), which keep the rest of the file byte-for-byte
//! and validate the result with the library's own parser before writing.

use std::path::Path;

use cpui::{Color, IconName, Ui};

use crate::accounts_view::{AccountsView, Form};
use crate::model::{self, AccountRow};

/// The dialog's state.
pub struct AccountsDialog {
    /// Whether the dialog is on screen.
    pub open: bool,
    /// The accounts loaded from the file, and the edit state of the
    /// account being edited (when `editing.is_some()`).
    view: AccountsView,
    /// The new account's draft fields (used when `editing.is_none()`).
    pub(crate) draft: Form,
    /// Some(index) when editing the account at that index; None when
    /// composing a new one or when no form is open.
    editing: Option<usize>,
    /// Whether the new-account form is open. The dialog opens on the list
    /// alone: `＋ 新增账号` is what brings the blank form up (a form that
    /// was already there made the button look dead).
    adding: bool,
    /// Whether the advanced fields are shown on a new-account form (editing
    /// always shows them).
    show_advanced: bool,
    /// The result of the last action, shown under the form.
    pub status: Option<String>,
    /// The credential probe's result for the form's current provider/login.
    pub cred_status: Option<crate::credentials::CredentialStatus>,
    /// Whether the credential probe must run on the next update tick.
    pub needs_cred_check: bool,
    /// Whether a background credential probe is running.
    pub cred_checking: bool,
    /// Whether a new GitLab account has been connected (token verified and
    /// login/email fetched): identity fields show after that.
    pub gitlab_connected: bool,
    /// A GitLab connection request: (scheme, host, login hint, token).
    pending_gitlab_connect: Option<(String, String, String, String)>,
    /// Whether the one-time keychain server discovery ran.
    gitlab_discovery_started: bool,
    /// The (provider, url, login) the last status was checked for.
    cred_key: Option<(String, Option<String>, String)>,
    /// Whether save/delete changed accounts.toml (the app reloads its own
    /// account list).
    accounts_changed: bool,
    /// The accounts file changed and the generated wiring should be
    /// re-applied; the app takes this and runs the sync.
    wiring_sync_requested: bool,
    /// A saved account for the app to check in the background:
    /// (account name, provider, url, login).
    pending_account_check: Option<(String, String, Option<String>, String)>,
    /// Username/password for HTTP keychain credentials (memory only).
    pub http_user: String,
    pub http_secret: String,
    /// Outcome of the last keychain action, shown under the HTTP section.
    pub http_notice: Option<String>,
    pub http_notice_ok: bool,
    /// Outcome of the authorization/identity fetch, shown at the top.
    pub cred_notice: Option<String>,
    pub cred_notice_ok: bool,
    /// A CLI login request for app.update to spawn behind a pty.
    pending_auth: Option<(String, Vec<String>, bool)>,
    /// Whether the running session auto-opens the browser.
    pub auth_auto: bool,
    /// A keychain change for app.update to apply.
    pending_credential: Option<crate::credentials::CredentialAction>,
    /// The running/ended embedded CLI session.
    pub session: Option<crate::auth_session::AuthSession>,
    /// The label of the session being shown (e.g. `gh auth login`).
    pub auth_label: String,
    /// The dialog's input line for the session.
    pub session_input: String,
    /// Whether the finished session's re-check already ran.
    pub session_settled: bool,
}

impl Default for AccountsDialog {
    fn default() -> Self {
        AccountsDialog::new(None)
    }
}

impl AccountsDialog {
    /// A dialog over the accounts file at `path`.
    pub fn new(path: Option<&Path>) -> Self {
        let draft = Form {
            provider: "github".to_string(),
            ..Form::default()
        };
        AccountsDialog {
            open: false,
            view: AccountsView::new(path),
            draft,
            editing: None,
            adding: false,
            show_advanced: false,
            status: None,
            cred_status: None,
            needs_cred_check: false,
            cred_checking: false,
            gitlab_connected: false,
            pending_gitlab_connect: None,
            gitlab_discovery_started: false,
            cred_key: None,
            accounts_changed: false,
            wiring_sync_requested: false,
            pending_account_check: None,
            http_user: String::new(),
            http_secret: String::new(),
            http_notice: None,
            http_notice_ok: true,
            cred_notice: None,
            cred_notice_ok: true,
            pending_auth: None,
            auth_auto: false,
            pending_credential: None,
            session: None,
            auth_label: String::new(),
            session_input: String::new(),
            session_settled: false,
        }
    }

    /// Opens the dialog: the file is read again and the list is shown on
    /// its own; a form appears only when the user asks for one.
    pub fn open(&mut self, path: Option<&Path>) {
        self.open = true;
        self.status = None;
        self.editing = None;
        self.adding = false;
        self.show_advanced = false;
        self.draft = Form {
            provider: "github".to_string(),
            ..Form::default()
        };
        let _ = self.view.reload(path);
        self.reset_credential_state();
    }

    /// Starts composing a new account: the blank form comes up under the
    /// list.
    pub fn begin_new(&mut self) {
        self.adding = true;
        self.editing = None;
        self.show_advanced = false;
        self.draft = Form {
            provider: "github".to_string(),
            ..Form::default()
        };
        self.status = None;
        self.reset_credential_state();
    }

    fn reset_credential_state(&mut self) {
        self.cred_status = None;
        self.cred_notice = None;
        self.cred_notice_ok = true;
        self.http_notice = None;
        self.http_notice_ok = true;
        self.gitlab_connected = self.editing.is_some();
        self.pending_gitlab_connect = None;
        self.gitlab_discovery_started = false;
        self.http_secret.clear();
        self.needs_cred_check = true;
    }

    /// Starts editing the account at `index`.
    pub fn begin_edit(&mut self, index: usize) {
        if let Some(row) = self.view.state.accounts.get(index).cloned() {
            self.adding = false;
            self.editing = Some(index);
            self.show_advanced = true;
            // Fill AccountsView's own form (it is the one save() reads).
            let _ = self.view.select(index);
            let _ = row;
            self.reset_credential_state();
        }
    }

    /// The form's provider, url and login, as the credential probe sees
    /// them.
    fn credential_form(&self) -> (String, Option<String>, String) {
        let form = if self.editing.is_some() {
            &self.view.form
        } else {
            &self.draft
        };
        let url = form.url.trim();
        (
            form.provider.clone(),
            (!url.is_empty()).then(|| url.to_string()),
            form.login.trim().to_string(),
        )
    }

    /// The saved account's identity, captured before the form resets.
    fn current_account_check(&self) -> Option<(String, String, Option<String>, String)> {
        let form = if self.editing.is_some() {
            &self.view.form
        } else {
            &self.draft
        };
        let name = if form.name.trim().is_empty() {
            form.login.trim().to_string()
        } else {
            form.name.trim().to_string()
        };
        let url = form.url.trim();
        Some((
            name,
            form.provider.clone(),
            (!url.is_empty()).then(|| url.to_string()),
            form.login.trim().to_string(),
        ))
    }

    /// Runs the credential probe for the current form synchronously
    /// (tests and simple callers); the app uses begin/apply on a thread.
    pub fn sync_credentials(&mut self, run: &dyn crate::credentials::CommandRun) {
        let Some(key) = self.begin_credential_check() else {
            return;
        };
        let result = crate::credentials::check(&key.0, key.1.as_deref(), &key.2, run);
        self.apply_credential_result(key, result);
    }

    /// Prepares a probe for the current form: returns the (provider, url,
    /// login) key to check, or `None` when the login is empty.
    pub fn begin_credential_check(&mut self) -> Option<(String, Option<String>, String)> {
        let key = self.credential_form();
        if key.2.is_empty() {
            self.cred_status = None;
            self.cred_checking = false;
            self.cred_key = None;
            return None;
        }
        self.cred_checking = true;
        Some(key)
    }

    /// Applies a probe's outcome; a stale result (the form changed while
    /// it ran) is dropped and a fresh check is requested.
    pub fn apply_credential_result(
        &mut self,
        key: (String, Option<String>, String),
        result: Result<crate::credentials::CredentialStatus, String>,
    ) {
        if self.credential_form() != key {
            self.cred_checking = false;
            self.needs_cred_check = true;
            return;
        }
        self.cred_checking = false;
        self.cred_key = Some(key);
        match result {
            Ok(status) => self.cred_status = Some(status),
            Err(error) => {
                self.cred_status = Some(crate::credentials::CredentialStatus {
                    authorized: false,
                    detail: crate::i18n::fill(
                        crate::i18n::t("读取凭据状态失败：{}"),
                        &[crate::i18n::arg(&error)],
                    ),
                })
            }
        }
    }

    /// Whether save/delete changed the accounts file (taken once).
    pub fn take_accounts_changed(&mut self) -> bool {
        std::mem::take(&mut self.accounts_changed)
    }
    /// Takes the request to re-apply the generated git wiring after an
    /// accounts change.
    pub fn take_wiring_sync_requested(&mut self) -> bool {
        std::mem::take(&mut self.wiring_sync_requested)
    }

    /// Records the background wiring sync's outcome in the status line.
    pub fn note_wiring_sync(&mut self, result: Result<String, String>) {
        self.status = Some(match result {
            Ok(detail) => detail,
            Err(error) => crate::i18n::fill(
                crate::i18n::t("应用接线失败：{}"),
                &[crate::i18n::arg(&error)],
            ),
        });
    }

    /// Takes the account saved last, for the app to check in the background.
    pub fn take_account_check(&mut self) -> Option<(String, String, Option<String>, String)> {
        self.pending_account_check.take()
    }

    /// Records the background check's outcome in the dialog's foot.
    pub fn set_account_check(&mut self, result: Result<String, String>) {
        self.status = Some(match result {
            Ok(detail) => crate::i18n::fill(
                crate::i18n::t("已保存：检查通过 · {}"),
                &[crate::i18n::arg(&detail)],
            ),
            Err(error) => crate::i18n::fill(
                crate::i18n::t("已保存，但检查未通过：{}"),
                &[crate::i18n::arg(&error)],
            ),
        });
    }

    /// Queues the provider's CLI login to run in the embedded session.
    /// GitHub is fully automatic: gh copies the one-time code to the
    /// clipboard (--clipboard), answers its git-credential question Yes
    /// and presses Enter so the browser opens by itself; the user only
    /// authorizes the device in the browser and gh stores the token.
    pub fn request_login(&mut self, provider: &str) {
        self.cred_notice = None;
        match provider {
            "github" => {
                self.auth_label = "gh auth login".to_string();
                self.auth_auto = true;
                self.pending_auth = Some((
                    "gh".to_string(),
                    vec![
                        "auth".to_string(),
                        "login".to_string(),
                        "--hostname".to_string(),
                        "github.com".to_string(),
                        "--git-protocol".to_string(),
                        "https".to_string(),
                        "--web".to_string(),
                        "--clipboard".to_string(),
                    ],
                    true,
                ));
            }
            "gitea" => {
                self.auth_label = "tea login add".to_string();
                self.auth_auto = false;
                self.pending_auth =
                    Some(("tea".to_string(), vec!["login".into(), "add".into()], false));
            }
            _ => {}
        }
    }

    /// Takes the pending CLI login request for app.update to spawn.
    pub fn take_pending_auth(&mut self) -> Option<(String, Vec<String>, bool)> {
        self.pending_auth.take()
    }

    /// Validates the HTTP credential form and queues a keychain store/erase.
    pub fn queue_http_action(&mut self, store: bool) {
        let (_, url, login) = self.credential_form();
        let Some((scheme, host)) = url.as_deref().and_then(crate::credentials::split_url) else {
            self.http_notice = Some(crate::i18n::t("服务器地址无效").to_string());
            self.http_notice_ok = false;
            return;
        };
        let username = if self.http_user.trim().is_empty() {
            login
        } else {
            self.http_user.trim().to_string()
        };
        if username.is_empty() {
            self.http_notice = Some(crate::i18n::t("用户名不能为空").to_string());
            self.http_notice_ok = false;
            return;
        }
        let action = if store {
            if self.http_secret.is_empty() {
                self.http_notice = Some(crate::i18n::t("密码不能为空").to_string());
                self.http_notice_ok = false;
                return;
            }
            crate::credentials::CredentialAction::Store {
                scheme,
                host,
                username,
                secret: self.http_secret.clone(),
            }
        } else {
            crate::credentials::CredentialAction::Erase {
                scheme,
                host,
                username,
            }
        };
        self.pending_credential = Some(action);
    }

    /// Requests connecting a GitLab account with the token in the form:
    /// the app verifies it against /api/v4/user, stores it in the keychain
    /// and fills the identity fields.
    pub fn request_gitlab_connect(&mut self) {
        let (_, url, _) = self.credential_form();
        let Some((scheme, host)) = url.as_deref().and_then(crate::credentials::split_url) else {
            self.http_notice = Some(crate::i18n::t("服务器地址无效").to_string());
            self.http_notice_ok = false;
            return;
        };
        if self.http_secret.trim().is_empty() {
            self.http_notice =
                Some(crate::i18n::t("请填写 GitLab Access Token 或密码").to_string());
            self.http_notice_ok = false;
            return;
        }
        let login_hint = if self.http_user.trim().is_empty() {
            self.credential_form().2
        } else {
            self.http_user.trim().to_string()
        };
        self.pending_gitlab_connect = Some((
            scheme,
            host,
            login_hint,
            self.http_secret.trim().to_string(),
        ));
    }

    /// Takes the pending GitLab connection request.
    pub fn take_gitlab_connect(&mut self) -> Option<(String, String, String, String)> {
        self.pending_gitlab_connect.take()
    }

    /// Applies a GitLab connection: fills login/email/name/matches from the
    /// token's user, marks the account connected and reports the reason on
    /// failure.
    pub fn apply_gitlab_connect(
        &mut self,
        scheme: &str,
        host: &str,
        result: Result<crate::credentials::GitlabUser, String>,
    ) {
        match result {
            Ok(user) => {
                let (login, email, name) = (user.username, user.email, user.name);
                let form = self.form_mut();
                form.url = format!("{scheme}://{host}");
                form.login = login.clone();
                if form.email.trim().is_empty() {
                    if let Some(email) = email {
                        form.email = email;
                    }
                }
                if form.git_name.trim().is_empty() {
                    if let Some(name) = name {
                        form.git_name = name;
                    }
                }
                if form.name.trim().is_empty() {
                    form.name = login.clone();
                }
                if form.matches.trim().is_empty() {
                    form.matches = format!("{host}/{login}/**");
                }
                self.http_secret.clear();
                self.gitlab_connected = true;
                self.needs_cred_check = true;
                self.http_notice = Some(crate::i18n::fill(
                    crate::i18n::t("GitLab 已连接：{}"),
                    &[crate::i18n::arg(&login)],
                ));
                self.http_notice_ok = true;
            }
            Err(error) => {
                self.http_notice = Some(error);
                self.http_notice_ok = false;
            }
        }
    }

    /// Whether the form is a new GitLab account with no server yet, so the
    /// keychain discovery should run once.
    pub fn wants_gitlab_discovery(&self) -> bool {
        let form = if self.editing.is_some() {
            &self.view.form
        } else {
            &self.draft
        };
        form.provider == "gitlab"
            && form.url.trim().is_empty()
            && self.adding
            && !self.gitlab_discovery_started
    }

    /// Fills the server (and username hint) from the keychain discovery.
    pub fn apply_discovered_servers(&mut self, servers: Vec<crate::credentials::DiscoveredServer>) {
        if self.editing.is_some() {
            return;
        }
        let Some(server) = servers.into_iter().next() else {
            return;
        };
        let form = self.form_mut();
        if form.provider == "gitlab" && form.url.trim().is_empty() {
            form.url = format!("{}://{}", server.scheme, server.host);
            if self.http_user.trim().is_empty() {
                self.http_user = server.username.clone();
            }
            self.http_notice = Some(crate::i18n::fill(
                crate::i18n::t("已自动发现 GitLab：{}（用户 {}）"),
                &[
                    crate::i18n::arg(&format!("{}://{}", server.scheme, server.host)),
                    crate::i18n::arg(&server.username),
                ],
            ));
            self.http_notice_ok = true;
        }
    }

    /// Marks the one-time discovery as started (the app runs it).
    pub fn start_gitlab_discovery(&mut self) {
        self.gitlab_discovery_started = true;
    }

    /// Takes the pending keychain action for app.update to apply.
    pub fn take_pending_credential(&mut self) -> Option<crate::credentials::CredentialAction> {
        self.pending_credential.take()
    }

    /// Applies a keychain action and records the outcome.
    pub fn apply_credential(
        &mut self,
        action: crate::credentials::CredentialAction,
        run: &dyn crate::credentials::CommandRun,
    ) {
        let storing = matches!(action, crate::credentials::CredentialAction::Store { .. });
        match crate::credentials::apply_keychain(&action, run) {
            Ok(()) => {
                self.http_notice = Some(if storing {
                    self.http_secret.clear();
                    crate::i18n::t("凭据已保存到钥匙串").to_string()
                } else {
                    crate::i18n::t("已清除钥匙串凭据").to_string()
                });
                self.http_notice_ok = true;
            }
            Err(error) => {
                let template = if storing {
                    crate::i18n::t("保存凭据失败：{}")
                } else {
                    crate::i18n::t("清除凭据失败：{}")
                };
                self.http_notice = Some(crate::i18n::fill(template, &[crate::i18n::arg(&error)]));
                self.http_notice_ok = false;
            }
        }
        self.needs_cred_check = true;
    }

    /// Marks a finished auth session once so the credential probe runs
    /// again; returns true exactly once when it finished successfully.
    /// A successful authorization closes the overlay by itself.
    pub fn poll_auth_finished(&mut self) -> bool {
        if self.session_settled {
            return false;
        }
        if let Some(session) = &self.session {
            if session.finished() {
                self.session_settled = true;
                self.needs_cred_check = true;
                if session.exit_code() == Some(0) {
                    self.session = None;
                    return true;
                }
            }
        }
        false
    }

    /// Fills the form from what GitHub answered after the browser
    /// authorization: login, email/git name when empty, account name and
    /// a default match pattern.
    pub fn apply_github_identity(&mut self, identity: crate::credentials::GithubIdentity) {
        let form = self.form_mut();
        form.login = identity.login.clone();
        if form.email.trim().is_empty() {
            if let Some(email) = identity.email {
                form.email = email;
            }
        }
        if form.git_name.trim().is_empty() {
            if let Some(name) = identity.name {
                form.git_name = name;
            }
        }
        if form.name.trim().is_empty() {
            form.name = identity.login.clone();
        }
        if form.provider == "github" && form.matches.trim().is_empty() {
            form.matches = format!("github.com/{}/**", identity.login);
        }
        self.cred_notice = Some(crate::i18n::fill(
            crate::i18n::t("已授权 GitHub：{}，请确认后保存"),
            &[crate::i18n::arg(&identity.login)],
        ));
        self.cred_notice_ok = true;
        self.needs_cred_check = true;
    }

    /// The form currently on screen: the existing account's form or the
    /// new-account draft.
    fn form_mut(&mut self) -> &mut Form {
        if self.editing.is_some() {
            &mut self.view.form
        } else {
            &mut self.draft
        }
    }

    /// The draft as an account row.
    fn draft_row(&self) -> AccountRow {
        let nonempty = |s: &str| {
            let t = s.trim();
            (!t.is_empty()).then(|| t.to_string())
        };
        AccountRow {
            name: self.draft.name.trim().to_string(),
            provider: self.draft.provider.clone(),
            login: self.draft.login.trim().to_string(),
            url: nonempty(&self.draft.url),
            email: self.draft.email.trim().to_string(),
            ssh_key: nonempty(&self.draft.ssh_key),
            git_name: nonempty(&self.draft.git_name),
            matches: model::read_list(None, &self.draft.matches),
            paths: model::read_list(None, &self.draft.paths),
        }
    }

    /// Saves the form: the AccountsView save for an existing account, the
    /// library's add for a new one. On success the dialog reloads the
    /// list and starts a fresh draft.
    pub fn save(&mut self, path: Option<&Path>) -> Result<(), String> {
        let Some(path) = path else {
            let message = crate::i18n::t("没有可保存的账号配置文件").to_string();
            self.status = Some(message.clone());
            return Err(message);
        };
        if self.editing.is_some() {
            if let Err(message) = self.view.save(Some(path)) {
                self.status = Some(message.clone());
                return Err(message);
            }
        } else {
            let row = self.draft_row();
            let problems = model::check_patterns(&row);
            if let Some(problem) = problems.first() {
                let message = crate::i18n::fill(
                    crate::i18n::t("匹配规则「{}」无效"),
                    &[crate::i18n::arg(&problem.pattern)],
                );
                self.status = Some(message.clone());
                return Err(message);
            }
            let baseline = std::fs::read_to_string(path).unwrap_or_default();
            if let Err(message) = model::add_account(path, &baseline, &row) {
                self.status = Some(message.clone());
                return Err(message);
            }
        }
        let check = self.current_account_check();
        let _ = self.view.reload(Some(path));
        self.editing = None;
        self.adding = false;
        self.show_advanced = false;
        self.draft = Form {
            provider: "github".to_string(),
            ..Form::default()
        };
        self.pending_account_check = check;
        self.status = Some(crate::i18n::t("已保存，正在应用接线…").to_string());
        self.accounts_changed = true;
        self.wiring_sync_requested = true;
        Ok(())
    }

    /// Deletes the account at `index` from the file and reloads the list.
    pub fn delete(&mut self, path: Option<&Path>, index: usize) -> Result<(), String> {
        let Some(path) = path else {
            let message = crate::i18n::t("没有可保存的账号配置文件").to_string();
            self.status = Some(message.clone());
            return Err(message);
        };
        let baseline = std::fs::read_to_string(path).unwrap_or_default();
        if let Err(message) = model::delete_account(path, &baseline, index) {
            self.status = Some(message.clone());
            return Err(message);
        }
        let _ = self.view.reload(Some(path));
        self.editing = None;
        self.adding = false;
        self.status = Some(crate::i18n::t("已删除，正在应用接线…").to_string());
        self.accounts_changed = true;
        self.wiring_sync_requested = true;
        Ok(())
    }
}

/// Draws the dialog over the window (absolute, modal: the scrim takes the
/// click so nothing underneath is pressed). Call last.
pub fn show(ui: &mut Ui<'_>, dialog: &mut AccountsDialog, path: Option<&Path>) {
    if !dialog.open {
        return;
    }
    let theme = ui.theme();
    let (w, h) = ui.window_size();
    let card_w = 620.0_f32.min(w - 60.0);
    let card_h = (h - 90.0).min(620.0);
    let left = (w - card_w) / 2.0;
    let top = (h - card_h) / 2.0;

    let layer = ui
        .column()
        .absolute()
        .left(0.0)
        .top(0.0)
        .w(w)
        .h(h)
        .children_with_response(|ui| {
            ui.canvas(w, h)
                .pointer_events_none()
                .paint(|p| p.rect(cpui::Rect::new(0.0, 0.0, w, h), theme.scrim));
            ui.column()
                .absolute()
                .left(left)
                .top(top)
                .w(card_w)
                .h(card_h)
                .bg(theme.surface)
                .border(1.0, theme.border_strong)
                .rounded(theme.radius_lg)
                .children(|ui| {
                    // Header.
                    ui.row()
                        .w_fill()
                        .px(16)
                        .py(12)
                        .items_center()
                        .children(|ui| {
                            ui.text(crate::i18n::t("管理账号")).font_semibold().text_size(17.0);
                            ui.spacer();
                            if ui
                                .button(crate::i18n::t("关闭管理账号"))
                                .icon(IconName::Close)
                                .icon_only()
                                .ghost()
                                .tooltip(crate::i18n::t("关闭"))
                                .clicked()
                            {
                                dialog.open = false;
                            }
                        });
                    ui.row().w_fill().h(1.0).bg(theme.border);

                    // The account list.
                    let accounts = dialog.view.state.accounts.clone();
                    ui.column().w_fill().px(16).py(8).gap(2).children(|ui| {
                        for (index, row) in accounts.iter().enumerate() {
                            let editing = dialog.editing == Some(index);
                            let ground = if editing {
                                theme.selection
                            } else {
                                Color::hex(0).alpha(0.0)
                            };
                            ui.row()
                                .w_fill()
                                .px(8)
                                .py(5)
                                .rounded(theme.radius)
                                .bg(ground)
                                .gap(8)
                                .items_center()
                                .children(|ui| {
                                    ui.text(row.name.clone()).font_semibold().text_sm();
                                    ui.text(format!(
                                        "{} · {} · {}",
                                        row.provider, row.login, row.email
                                    ))
                                    .muted()
                                    .text_sm()
                                    .truncate();
                                    ui.spacer();
                                    if ui.button(crate::i18n::fill(crate::i18n::t("编辑 {}"), &[crate::i18n::arg(&row.name)])).small().clicked() {
                                        dialog.begin_edit(index);
                                    }
                                    if ui
                                        .button(crate::i18n::fill(crate::i18n::t("删除 {}"), &[crate::i18n::arg(&row.name)]))
                                        .small()
                                        .ghost()
                                        .clicked()
                                    {
                                        let _ = dialog.delete(path, index);
                                    }
                                });
                        }
                        if ui.button(crate::i18n::t("＋ 新增账号")).small().outline().clicked() {
                            dialog.begin_new();
                        }
                    });
                    ui.row().w_fill().h(1.0).bg(theme.border);

                    // The form (existing account or new draft); closed,
                    // the space says how to open one.
                    let show_form = dialog.adding || dialog.editing.is_some();
                    ui.scroll().w_fill().h_fill().px(16).py(10).children(|ui| {
                        if !show_form {
                            ui.text(crate::i18n::t("点击「＋ 新增账号」新建账号，或点「编辑」修改已有账号"))
                                .muted()
                                .text_sm();
                            return;
                        }
                        let title = match dialog.editing {
                            Some(index) => dialog
                                .view
                                .state
                                .accounts
                                .get(index)
                                .map(|row| crate::i18n::fill(crate::i18n::t("编辑 {}"), &[crate::i18n::arg(&row.name)]))
                                .unwrap_or_else(|| crate::i18n::t("编辑账号").to_string()),
                            None => crate::i18n::t("新增账号").to_string(),
                        };
                        ui.column().w_fill().gap(10).children(|ui| {
                            ui.text(title).muted().text_sm();
                            // The provider comes first: the authorization
                            // actions below belong to it, so switching type
                            // must not be buried under the form.
                            let provider_before = dialog.form_mut().provider.clone();
                            ui.row().w_fill().gap(8).items_center().children(|ui| {
                                ui.text(crate::i18n::t("提供方"))
                                    .muted()
                                    .text_sm()
                                    .w(80.0);
                                let form = dialog.form_mut();
                                let options: Vec<(String, &str)> = crate::accounts_view::PROVIDERS
                                    .iter()
                                    .map(|(v, l)| (v.to_string(), *l))
                                    .collect();
                                ui.combobox(&mut form.provider, &options).w(180.0);
                            });
                            if dialog.form_mut().provider != provider_before {
                                dialog.gitlab_connected = false;
                                dialog.gitlab_discovery_started = false;
                                dialog.cred_notice = None;
                                dialog.http_notice = None;
                            }
                            ui.text(crate::i18n::t("授权与凭据")).font_semibold().text_sm();
                            // Authorize first: GitHub/Gitea login opens the
                            // browser and fills the account details when it
                            // succeeds, so the form need not be filled in
                            // before the authorization button can be used.
                            ui.row().w_fill().gap(8).items_center().children(|ui| {
                                let (label, color) = if dialog.cred_checking {
                                    (crate::i18n::t("检查中…"), theme.muted_foreground)
                                } else {
                                    match &dialog.cred_status {
                                        Some(status) if status.authorized => {
                                            (crate::i18n::t("已授权"), theme.success)
                                        }
                                        Some(_) => (crate::i18n::t("未授权"), theme.warning),
                                        None => (
                                            crate::i18n::t("检查凭据状态"),
                                            theme.muted_foreground,
                                        ),
                                    }
                                };
                                ui.text(label).text_sm().text_color(color);
                                if !dialog.cred_checking {
                                    if let Some(status) = &dialog.cred_status {
                                        ui.text(status.detail.clone())
                                            .muted()
                                            .text_size(11.0)
                                            .truncate();
                                    }
                                }
                                ui.spacer();
                                if ui
                                    .button(crate::i18n::t("重新检查"))
                                    .small()
                                    .ghost()
                                    .clicked()
                                {
                                    dialog.cred_notice = None;
                                    dialog.needs_cred_check = true;
                                }
                            });
                            let (auth_provider, _, auth_login) = dialog.credential_form();
                            match auth_provider.as_str() {
                                "github" | "gitea" => {
                                    ui.row().w_fill().gap(8).items_center().children(|ui| {
                                        let label = if auth_provider == "github" {
                                            crate::i18n::t("登录 GitHub（gh）")
                                        } else {
                                            crate::i18n::t("登录 Gitea（tea）")
                                        };
                                        if ui.button(label).small().primary().clicked() {
                                            dialog.request_login(&auth_provider);
                                        }
                                        if auth_login.is_empty() {
                                            ui.text(crate::i18n::t(
                                                "点击授权后将自动填写登录名和邮箱",
                                            ))
                                            .muted()
                                            .text_size(11.0);
                                        }
                                    });
                                }
                                "gitlab" => {
                                    ui.text(crate::i18n::t(
                                        "GitLab：请在下方填写服务器地址并保存 HTTP 凭据",
                                    ))
                                    .muted()
                                    .text_size(11.0);
                                }
                                _ => {}
                            }
                            if let Some(notice) = &dialog.cred_notice {
                                let color = if dialog.cred_notice_ok {
                                    theme.success
                                } else {
                                    theme.danger
                                };
                                ui.text(notice.clone()).text_size(11.0).text_color(color);
                            }
                            if auth_provider == "gitlab" {
                                ui.row().w_fill().gap(8).items_center().children(|ui| {
                                    ui.text(crate::i18n::t("用户名"))
                                        .muted()
                                        .text_sm()
                                        .w(80.0);
                                    let placeholder = if dialog.http_user.is_empty() {
                                        crate::i18n::t("用户名").to_string()
                                    } else {
                                        dialog.http_user.clone()
                                    };
                                    ui.text_input(&mut dialog.http_user)
                                        .placeholder(placeholder)
                                        .small()
                                        .w_fill();
                                });
                                ui.text(crate::i18n::t("GitLab Access Token（scope api）"))
                                    .muted()
                                    .text_sm();
                                ui.row().w_fill().gap(8).items_center().children(|ui| {
                                    ui.text_input(&mut dialog.http_secret)
                                        .password()
                                        .placeholder("glpat-…")
                                        .small()
                                        .w_fill();
                                    if ui
                                        .button(crate::i18n::t("连接 GitLab"))
                                        .small()
                                        .primary()
                                        .clicked()
                                    {
                                        dialog.request_gitlab_connect();
                                    }
                                });
                                if !dialog.gitlab_connected {
                                    ui.text(crate::i18n::t(
                                        "可填 Access Token（推荐）或账号密码（未启用两步验证时）；连接后自动填写登录名和邮箱",
                                    ))
                                    .muted()
                                    .text_size(11.0);
                                }
                                if let Some(notice) = &dialog.http_notice {
                                    let color = if dialog.http_notice_ok {
                                        theme.success
                                    } else {
                                        theme.danger
                                    };
                                    ui.text(notice.clone()).text_size(11.0).text_color(color);
                                }
                            }
                            ui.row().w_fill().h(1.0).bg(theme.border);
                            let show_advanced =
                                dialog.editing.is_some() || dialog.show_advanced;
                            let provider_now = dialog.credential_form().0;
                            let identity_visible = dialog.editing.is_some()
                                || provider_now != "gitlab"
                                || dialog.gitlab_connected;
                            {
                            let form = dialog.form_mut();
                            let label = |ui: &mut Ui<'_>, text: &str| {
                                ui.text(text).muted().text_sm().w(80.0);
                            };
                            if identity_visible {
                                ui.row().w_fill().gap(8).items_center().children(|ui| {
                                    label(ui, crate::i18n::t("名称"));
                                    ui.text_input(&mut form.name).small().w_fill();
                                });
                            }
                            if form.provider != "github" {
                                ui.row().w_fill().gap(8).items_center().children(|ui| {
                                    label(ui, crate::i18n::t("服务器"));
                                    ui.text_input(&mut form.url)
                                        .placeholder("https://git.example.com")
                                        .small()
                                        .w_fill();
                                });
                            } else {
                                form.url.clear();
                            }
                            if identity_visible {
                                ui.row().w_fill().gap(8).items_center().children(|ui| {
                                    label(ui, crate::i18n::t("登录名"));
                                    ui.text_input(&mut form.login).small().w_fill();
                                });
                                ui.row().w_fill().gap(8).items_center().children(|ui| {
                                    label(ui, crate::i18n::t("邮箱"));
                                    ui.text_input(&mut form.email).small().w_fill();
                                });
                            }
                            if show_advanced {
                            ui.row().w_fill().gap(8).items_center().children(|ui| {
                                label(ui, crate::i18n::t("SSH 私钥"));
                                ui.text_input(&mut form.ssh_key)
                                    .placeholder("~/.ssh/id_ed25519")
                                    .small()
                                    .w_fill();
                            });
                            ui.row().w_fill().gap(8).items_center().children(|ui| {
                                label(ui, crate::i18n::t("git 姓名"));
                                ui.text_input(&mut form.git_name).small().w_fill();
                            });
                            ui.row().w_fill().gap(8).items_start().children(|ui| {
                                ui.text(crate::i18n::t("匹配规则")).muted().text_sm().w(80.0);
                                ui.text_input(&mut form.matches)
                                    .placeholder("github.com/org/**")
                                    .small()
                                    .multiline(3)
                                    .w_fill();
                            });
                            ui.row().w_fill().gap(8).items_start().children(|ui| {
                                ui.text(crate::i18n::t("目录前缀")).muted().text_sm().w(80.0);
                                ui.text_input(&mut form.paths)
                                    .placeholder("~/workspace")
                                    .small()
                                    .multiline(2)
                                    .w_fill();
                            });
                            // Where credentials and their scopes live:
                            // kova stores none of them (R10).
                            ui.text(crate::i18n::t("凭据与权限由各平台管理：GitHub 用 gh auth login --scopes …，Gitea 用 tea login add，GitLab 用系统钥匙串"))
                                .muted()
                                .text_size(11.0);
                            }
                            }
                            if dialog.editing.is_none() {
                                let label = if show_advanced {
                                    crate::i18n::t("收起高级设置")
                                } else {
                                    crate::i18n::t(
                                        "高级设置（SSH 私钥 / git 姓名 / 匹配规则 / 目录前缀）",
                                    )
                                };
                                if ui.button(label).small().ghost().clicked() {
                                    dialog.show_advanced = !show_advanced;
                                }
                            }
                            // HTTP credentials for the http(s) server.
                            let (provider, url, login) = dialog.credential_form();
                            if provider == "gitea" {
                                if let Some((scheme, host)) =
                                    url.as_deref().and_then(crate::credentials::split_url)
                                {
                                    ui.text(format!(
                                        "{}：{}://{}",
                                        crate::i18n::t("HTTP 凭据（写入系统钥匙串）"),
                                        scheme,
                                        host
                                    ))
                                    .muted()
                                    .text_size(11.0);
                                    ui.row().w_fill().gap(8).items_center().children(|ui| {
                                        ui.text(crate::i18n::t("用户名"))
                                            .muted()
                                            .text_sm()
                                            .w(80.0);
                                        let placeholder = if login.is_empty() {
                                            crate::i18n::t("用户名").to_string()
                                        } else {
                                            login.clone()
                                        };
                                        ui.text_input(&mut dialog.http_user)
                                            .placeholder(placeholder)
                                            .small()
                                            .w_fill();
                                    });
                                    ui.row().w_fill().gap(8).items_center().children(|ui| {
                                        ui.text(crate::i18n::t("密码"))
                                            .muted()
                                            .text_sm()
                                            .w(80.0);
                                        ui.text_input(&mut dialog.http_secret)
                                            .password()
                                            .small()
                                            .w_fill();
                                    });
                                    ui.row().w_fill().gap(8).children(|ui| {
                                        if ui
                                            .button(crate::i18n::t("保存到钥匙串"))
                                            .small()
                                            .primary()
                                            .clicked()
                                        {
                                            dialog.queue_http_action(true);
                                        }
                                        if ui
                                            .button(crate::i18n::t("清除钥匙串凭据"))
                                            .small()
                                            .ghost()
                                            .clicked()
                                        {
                                            dialog.queue_http_action(false);
                                        }
                                    });
                                }
                            }
                            if let Some(notice) = &dialog.http_notice {
                                let color = if dialog.http_notice_ok {
                                    theme.success
                                } else {
                                    theme.danger
                                };
                                ui.text(notice.clone()).text_size(11.0).text_color(color);
                            }
                        });
                    });

                    // Actions: save/cancel while a form is open, and the
                    // last outcome whenever there is one.
                    ui.row().w_fill().h(1.0).bg(theme.border);
                    ui.row()
                        .w_fill()
                        .px(16)
                        .py(10)
                        .gap(8)
                        .items_center()
                        .children(|ui| {
                            if show_form {
                                if ui.button(crate::i18n::t("保存")).primary().clicked() {
                                    let _ = dialog.save(path);
                                }
                                if ui.button(crate::i18n::t("取消")).ghost().clicked() {
                                    dialog.open = false;
                                }
                            }
                            if let Some(status) = &dialog.status {
                                ui.text(status.clone()).muted().text_sm().truncate();
                            }
                        });
                });
            // The embedded CLI authorization session, on top of the dialog.
            if let Some(session) = dialog.session.clone() {
                let term_w = 660.0_f32.min(w - 80.0);
                let term_h = 460.0_f32.min(h - 120.0);
                let term_left = (w - term_w) / 2.0;
                let term_top = (h - term_h) / 2.0;
                ui.column()
                    .absolute()
                    .left(term_left)
                    .top(term_top)
                    .w(term_w)
                    .h(term_h)
                    .bg(theme.surface)
                    .border(1.0, theme.border_strong)
                    .rounded(theme.radius_lg)
                    .children(|ui| {
                        ui.row()
                            .w_fill()
                            .px(16)
                            .py(10)
                            .gap(8)
                            .items_center()
                            .children(|ui| {
                                ui.text(format!(
                                    "{} · {}",
                                    crate::i18n::t("授权"),
                                    dialog.auth_label
                                ))
                                .font_semibold()
                                .text_size(15.0)
                                .truncate();
                                ui.spacer();
                                if ui
                                    .button(crate::i18n::t("关闭授权窗口"))
                                    .icon(IconName::Close)
                                    .icon_only()
                                    .ghost()
                                    .tooltip(crate::i18n::t("关闭"))
                                    .clicked()
                                {
                                    session.kill();
                                    dialog.session = None;
                                    dialog.session_settled = true;
                                    dialog.needs_cred_check = true;
                                }
                            });
                        ui.row().w_fill().h(1.0).bg(theme.border);
                        ui.column()
                            .w_fill()
                            .h_fill()
                            .bg(theme.muted)
                            .px(12)
                            .py(8)
                            .children(|ui| {
                                ui.scroll().w_fill().h_fill().children(|ui| {
                                    ui.text(session.output())
                                        .mono()
                                        .text_size(11.0)
                                        .selectable();
                                });
                            });
                        ui.row()
                            .w_fill()
                            .px(12)
                            .py(8)
                            .gap(8)
                            .items_center()
                            .children(|ui| {
                                let submitted = ui
                                    .text_input(&mut dialog.session_input)
                                    .placeholder(crate::i18n::t("输入"))
                                    .small()
                                    .w_fill()
                                    .response()
                                    .submitted();
                                let send = ui
                                    .button(crate::i18n::t("发送"))
                                    .small()
                                    .primary()
                                    .clicked();
                                if (submitted || send) && !session.finished() {
                                    let line = dialog.session_input.clone();
                                    session.write_line(&line);
                                    dialog.session_input.clear();
                                }
                            });
                        if dialog.auth_auto {
                            ui.row().w_fill().px(16).children(|ui| {
                                ui.text(crate::i18n::t(
                                    "已在浏览器打开授权页面；设备码已复制到剪贴板，等待授权…",
                                ))
                                .text_size(11.0)
                                .muted();
                            });
                        }
                        ui.row().w_fill().px(16).pb(10).children(|ui| {
                            ui.text(crate::auth_session::session_status(&session))
                                .text_size(11.0)
                                .muted();
                        });
                    });
            }
        });
    // The scrim takes clicks so nothing under the dialog is pressed.
    let _ = layer.1.clicked();
}

#[cfg(test)]
mod tests {
    use super::*;
    use cpui::{Context, Offscreen};

    const ACCOUNTS: &str = "# my accounts\n[defaults]\naccount = \"Acme\"\n\n# acme account\n[[accounts]]\nname = \"Acme\"\nprovider = \"github\"\nlogin = \"acme-user\"\nemail = \"acme@example.com\"\nmatch = [\"github.com/acme/**\"]\n";

    fn temp_file() -> (tempfile::TempDir, std::path::PathBuf) {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("accounts.toml");
        std::fs::write(&path, ACCOUNTS).expect("write");
        (dir, path)
    }

    struct Host {
        dialog: AccountsDialog,
        path: Option<std::path::PathBuf>,
    }

    impl cpui::App for Host {
        fn ui(&mut self, ui: &mut Ui<'_>) {
            let p = self.path.clone();
            show(ui, &mut self.dialog, p.as_deref());
        }
    }

    /// Adding a new account through the dialog writes it, keeps the file's
    /// comments, and reloads the list.
    /// Saving queues an automatic wiring sync: the status says so, and the
    /// app will apply the generated gitconfig without a terminal visit.
    #[test]
    fn saving_a_new_account_queues_the_wiring_sync() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("accounts.toml");
        std::fs::write(&path, ACCOUNTS).expect("write");
        let mut dialog = AccountsDialog::new(Some(&path));
        dialog.begin_new();
        dialog.draft.name = "NewAccount".to_string();
        dialog.draft.login = "acme-new".to_string();
        dialog.draft.email = "new@example.net".to_string();
        dialog.draft.matches = "github.com/acme-new/**".to_string();
        dialog.save(Some(&path)).expect("save");
        assert!(
            dialog
                .status
                .as_deref()
                .is_some_and(|status| status.contains("正在应用")),
            "the status should say the wiring is being applied: {:?}",
            dialog.status
        );
        assert!(
            dialog.take_wiring_sync_requested(),
            "the dialog must ask the app to sync the wiring"
        );
        assert!(!dialog.take_wiring_sync_requested(), "asked once");
    }

    #[test]
    fn the_dialog_adds_an_account_and_keeps_comments() {
        let (_dir, path) = temp_file();
        let mut dialog = AccountsDialog::new(Some(&path));
        dialog.open(Some(&path));
        dialog.draft.name = "Work".to_string();
        dialog.draft.login = "acme-work".to_string();
        dialog.draft.email = "acme@example.net".to_string();
        dialog.draft.matches = "github.com/acme-corp/**".to_string();
        dialog.save(Some(&path)).expect("save the new account");

        let text = std::fs::read_to_string(&path).expect("read");
        assert!(text.contains("name = \"Work\""), "{text}");
        assert!(text.contains("# my accounts"), "comments stay: {text}");
        assert_eq!(dialog.view.state.accounts.len(), 2, "the list reloads");
    }

    /// Deleting an account removes it from the file and the list.
    #[test]
    fn the_dialog_deletes_an_account() {
        let (_dir, path) = temp_file();
        let mut dialog = AccountsDialog::new(Some(&path));
        dialog.open(Some(&path));
        dialog.delete(Some(&path), 0).expect("delete");
        let text = std::fs::read_to_string(&path).expect("read");
        assert!(!text.contains("acme-user"), "{text}");
        assert_eq!(dialog.view.state.accounts.len(), 0);
    }

    /// A bad glob in a new account is refused and the file is untouched.
    #[test]
    fn the_dialog_refuses_a_bad_glob() {
        let (_dir, path) = temp_file();
        let mut dialog = AccountsDialog::new(Some(&path));
        dialog.open(Some(&path));
        dialog.draft.name = "Work".to_string();
        dialog.draft.login = "acme-work".to_string();
        dialog.draft.matches = "github.com/[".to_string();
        assert!(dialog.save(Some(&path)).is_err());
        assert_eq!(
            std::fs::read_to_string(&path).expect("read"),
            ACCOUNTS,
            "the file must be untouched"
        );
        assert!(dialog.status.is_some(), "the refusal must be said");
    }

    /// The dialog renders: its title and the accounts are on screen.
    #[test]
    fn the_dialog_renders() {
        let (_dir, path) = temp_file();
        let mut dialog = AccountsDialog::new(Some(&path));
        dialog.open(Some(&path));
        let mut ctx = Context::new(crate::theme::kova());
        let mut target = Offscreen::new(1120.0, 740.0, 1.0).expect("o");
        let mut app = Host {
            dialog,
            path: Some(path),
        };
        ctx.frame(&mut target, &mut app);
        let text = ctx
            .accessibility()
            .nodes
            .iter()
            .filter_map(|(_, n)| n.value().or(n.label()))
            .collect::<Vec<_>>()
            .join(" | ");
        for expected in ["管理账号", "Acme", "点击「＋ 新增账号」"] {
            assert!(
                text.contains(expected),
                "the dialog must show {expected}: {text}"
            );
        }
        assert!(
            !text.contains("提供方"),
            "the form stays closed until asked for: {text}"
        );
    }

    /// Clicking ＋ 新增账号 opens the blank form; its provider picker
    /// offers every provider the library supports.
    #[test]
    fn clicking_add_account_opens_the_form() {
        let (_dir, path) = temp_file();
        let mut dialog = AccountsDialog::new(Some(&path));
        dialog.open(Some(&path));
        let mut ctx = Context::new(crate::theme::kova());
        let mut target = Offscreen::new(1120.0, 740.0, 1.0).expect("o");
        let mut app = Host {
            dialog,
            path: Some(path),
        };
        ctx.frame(&mut target, &mut app);
        let bounds = ctx
            .accessibility()
            .nodes
            .iter()
            .find(|(_, n)| n.label() == Some("＋ 新增账号") || n.value() == Some("＋ 新增账号"))
            .and_then(|(_, n)| n.bounds())
            .expect("the add button is on screen");
        let at = (
            (bounds.x0 + bounds.x1) as f32 / 2.0,
            (bounds.y0 + bounds.y1) as f32 / 2.0,
        );
        ctx.input.pointer = Some(at);
        (ctx.input.pressed, ctx.input.down) = (true, true);
        ctx.frame(&mut target, &mut app);
        (ctx.input.released, ctx.input.down) = (true, false);
        ctx.frame(&mut target, &mut app);

        assert!(app.dialog.adding, "the add button must open the new form");
        assert_eq!(app.dialog.editing, None);
        let text = ctx
            .accessibility()
            .nodes
            .iter()
            .filter_map(|(_, n)| n.value().or(n.label()))
            .collect::<Vec<_>>()
            .join(" | ");
        for expected in [
            "新增账号",
            "名称",
            "提供方",
            "登录名",
            "邮箱",
            "高级设置（SSH 私钥 / git 姓名 / 匹配规则 / 目录前缀）",
            "登录 GitHub（gh）",
            "保存",
        ] {
            assert!(
                text.contains(expected),
                "the opened form must show {expected}: {text}"
            );
        }
        let providers: Vec<&str> = crate::accounts_view::PROVIDERS
            .iter()
            .map(|(value, _)| *value)
            .collect();
        assert_eq!(providers, vec!["github", "gitea", "gitlab"]);
    }
}

#[cfg(test)]
mod auth_tests {
    use super::*;
    use crate::credentials::{CommandRun, CredentialAction};
    use cpui::{Context, Offscreen};
    use gitwho::sources::Captured;
    use std::cell::RefCell;
    use std::collections::HashMap;

    struct FakeRun {
        replies: HashMap<String, (bool, String)>,
        inputs: RefCell<Vec<(String, String)>>,
    }

    impl FakeRun {
        fn new() -> FakeRun {
            FakeRun {
                replies: HashMap::new(),
                inputs: RefCell::new(Vec::new()),
            }
        }
        fn reply(mut self, program: &str, args: &[&str], success: bool, stdout: &str) -> FakeRun {
            self.replies.insert(
                format!("{program} {}", args.join(" ")),
                (success, stdout.to_string()),
            );
            self
        }
    }

    impl CommandRun for FakeRun {
        fn run(&self, program: &str, args: &[&str]) -> Result<Option<Captured>, String> {
            let key = format!("{program} {}", args.join(" "));
            Ok(self.replies.get(&key).map(|(success, stdout)| Captured {
                success: *success,
                stdout: stdout.clone(),
                stderr: String::new(),
            }))
        }
        fn run_input(
            &self,
            program: &str,
            args: &[&str],
            input: &str,
        ) -> Result<Option<Captured>, String> {
            let key = format!("{program} {}", args.join(" "));
            self.inputs
                .borrow_mut()
                .push((key.clone(), input.to_string()));
            Ok(self.replies.get(&key).map(|(success, stdout)| Captured {
                success: *success,
                stdout: stdout.clone(),
                stderr: String::new(),
            }))
        }
    }

    struct Host {
        dialog: AccountsDialog,
        path: Option<std::path::PathBuf>,
    }
    impl cpui::App for Host {
        fn ui(&mut self, ui: &mut Ui<'_>) {
            let path = self.path.clone();
            show(ui, &mut self.dialog, path.as_deref());
        }
    }

    #[test]
    fn the_form_shows_credential_status_and_queues_gh_login() {
        let mut dialog = AccountsDialog::new(None);
        dialog.open(None);
        dialog.begin_new();
        dialog.draft.name = "Work".to_string();
        dialog.draft.login = "acme-user".to_string();
        let run = FakeRun::new().reply(
            "gh",
            &[
                "auth",
                "token",
                "--user",
                "acme-user",
                "--hostname",
                "github.com",
            ],
            true,
            "tok\n",
        );
        dialog.sync_credentials(&run);
        assert!(
            dialog.cred_status.as_ref().is_some_and(|s| s.authorized),
            "gh login is recognized"
        );

        let mut app = Host { dialog, path: None };
        let mut ctx = Context::new(crate::theme::kova());
        let mut target = Offscreen::new(1120.0, 740.0, 1.0).expect("offscreen");
        ctx.frame(&mut target, &mut app);
        let text = ctx
            .accessibility()
            .nodes
            .iter()
            .filter_map(|(_, n)| n.value().or(n.label()))
            .collect::<Vec<_>>()
            .join(" | ");
        for expected in ["授权与凭据", "已授权", "登录 GitHub（gh）"] {
            assert!(
                text.contains(expected),
                "the form must show {expected}: {text}"
            );
        }

        app.dialog.request_login("github");
        let (program, args, auto) = app.dialog.take_pending_auth().expect("login request");
        assert_eq!(program, "gh");
        assert!(auto, "GitHub login answers its prompts itself");
        assert!(args.iter().any(|a| a == "--clipboard"), "{args:?}");
        assert!(args.iter().any(|a| a == "--web"), "{args:?}");
        assert!(app.dialog.take_pending_auth().is_none(), "taken once");
    }

    #[test]
    fn authorization_is_offered_before_the_form_is_filled_and_fills_it() {
        let mut dialog = AccountsDialog::new(None);
        dialog.open(None);
        dialog.begin_new();
        assert!(dialog.draft.login.is_empty());
        let mut app = Host { dialog, path: None };
        let mut ctx = Context::new(crate::theme::kova());
        let mut target = Offscreen::new(1120.0, 740.0, 1.0).expect("offscreen");
        ctx.frame(&mut target, &mut app);
        let text = ctx
            .accessibility()
            .nodes
            .iter()
            .filter_map(|(_, n)| n.value().or(n.label()))
            .collect::<Vec<_>>()
            .join(" | ");
        for expected in ["登录 GitHub（gh）", "点击授权后将自动填写登录名和邮箱"]
        {
            assert!(
                text.contains(expected),
                "an empty form must offer {expected}: {text}"
            );
        }

        // After the browser authorization, GitHub's answer fills the form.
        app.dialog
            .apply_github_identity(crate::credentials::GithubIdentity {
                login: "acme-user".to_string(),
                email: Some("acme@example.com".to_string()),
                name: Some("Acme User".to_string()),
            });
        assert_eq!(app.dialog.draft.login, "acme-user");
        assert_eq!(app.dialog.draft.email, "acme@example.com");
        assert_eq!(app.dialog.draft.git_name, "Acme User");
        assert_eq!(app.dialog.draft.name, "acme-user");
        assert_eq!(app.dialog.draft.matches, "github.com/acme-user/**");
        assert!(app.dialog.cred_notice_ok);
        assert!(
            app.dialog
                .cred_notice
                .as_deref()
                .is_some_and(|n| n.contains("acme-user")),
            "{:?}",
            app.dialog.cred_notice
        );
        // Values already typed are kept; empty ones are filled.
        app.dialog.draft.email = "typed@example.com".to_string();
        app.dialog
            .apply_github_identity(crate::credentials::GithubIdentity {
                login: "acme-two".to_string(),
                email: Some("other@example.com".to_string()),
                name: None,
            });
        assert_eq!(app.dialog.draft.login, "acme-two");
        assert_eq!(app.dialog.draft.email, "typed@example.com");
        assert_eq!(app.dialog.draft.git_name, "Acme User");
    }

    #[test]
    fn a_credential_check_can_run_off_thread_and_ignores_stale_results() {
        let mut dialog = AccountsDialog::new(None);
        dialog.open(None);
        dialog.begin_new();
        dialog.draft.login = "acme-user".to_string();
        let key = dialog.begin_credential_check().expect("a key to check");
        assert!(dialog.cred_checking);
        // The form changes before the probe answers: the stale answer is
        // dropped and a fresh check is requested.
        dialog.draft.login = "other-user".to_string();
        dialog.apply_credential_result(
            key,
            Ok(crate::credentials::CredentialStatus {
                authorized: true,
                detail: "stale".to_string(),
            }),
        );
        assert!(dialog.cred_status.is_none(), "stale result dropped");
        assert!(dialog.needs_cred_check, "a fresh check is asked for");
        // The right answer lands.
        let key = dialog.begin_credential_check().expect("key");
        dialog.apply_credential_result(
            key,
            Ok(crate::credentials::CredentialStatus {
                authorized: true,
                detail: "ok".to_string(),
            }),
        );
        assert!(!dialog.cred_checking);
        assert_eq!(
            dialog.cred_status.as_ref().map(|s| s.detail.as_str()),
            Some("ok")
        );
    }

    #[test]
    fn a_gitlab_token_fills_the_account_fields() {
        let mut dialog = AccountsDialog::new(None);
        dialog.open(None);
        dialog.begin_new();
        dialog.draft.provider = "gitlab".to_string();
        dialog.draft.url = "http://192.168.13.168".to_string();
        dialog.http_secret = "glpat-secret".to_string();
        dialog.request_gitlab_connect();
        let (scheme, host, _login, token) = dialog.take_gitlab_connect().expect("connect request");
        assert_eq!(scheme, "http");
        assert_eq!(host, "192.168.13.168");
        assert_eq!(token, "glpat-secret");
        assert!(!dialog.gitlab_connected);
        assert!(
            dialog.draft.login.is_empty(),
            "identity waits for the connection"
        );

        dialog.apply_gitlab_connect(
            &scheme,
            &host,
            Ok(crate::credentials::GitlabUser {
                username: "acme-gl".to_string(),
                email: Some("acme@example.net".to_string()),
                name: Some("Acme GL".to_string()),
            }),
        );
        assert!(dialog.gitlab_connected);
        assert!(dialog.http_secret.is_empty(), "the token does not linger");
        assert_eq!(dialog.draft.login, "acme-gl");
        assert_eq!(dialog.draft.email, "acme@example.net");
        assert_eq!(dialog.draft.git_name, "Acme GL");
        assert_eq!(dialog.draft.name, "acme-gl");
        assert_eq!(dialog.draft.matches, "192.168.13.168/acme-gl/**");
        assert!(dialog.http_notice_ok, "{:?}", dialog.http_notice);

        // A refused token is reported and the account stays unconnected.
        let mut dialog = AccountsDialog::new(None);
        dialog.open(None);
        dialog.begin_new();
        dialog.draft.provider = "gitlab".to_string();
        dialog.draft.url = "http://192.168.13.168".to_string();
        dialog.http_secret = "bad".to_string();
        dialog.request_gitlab_connect();
        let (scheme, host, _login, _token) = dialog.take_gitlab_connect().unwrap();
        dialog.apply_gitlab_connect(&scheme, &host, Err("401 Unauthorized".to_string()));
        assert!(!dialog.gitlab_connected);
        assert!(!dialog.http_notice_ok);
    }

    #[test]
    fn http_credentials_are_stored_and_cleared_through_the_keychain() {
        let mut dialog = AccountsDialog::new(None);
        dialog.open(None);
        dialog.begin_new();
        dialog.draft.provider = "gitlab".to_string();
        dialog.draft.url = "http://192.168.13.168".to_string();
        dialog.draft.login = "acme-user".to_string();

        // Empty password is refused before anything is queued.
        dialog.queue_http_action(true);
        assert!(dialog.take_pending_credential().is_none());
        assert_eq!(dialog.http_notice.as_deref(), Some("密码不能为空"));

        dialog.http_secret = "s3cret".to_string();
        dialog.queue_http_action(true);
        let action = dialog.take_pending_credential().expect("store queued");
        assert!(matches!(action, CredentialAction::Store { .. }));
        let store_run = FakeRun::new().reply("git", &["credential-osxkeychain", "store"], true, "");
        dialog.apply_credential(action, &store_run);
        assert!(dialog.http_notice_ok);
        assert_eq!(dialog.http_notice.as_deref(), Some("凭据已保存到钥匙串"));
        assert!(
            dialog.http_secret.is_empty(),
            "the password does not linger in the form"
        );
        assert!(dialog.needs_cred_check);
        let seen = store_run.inputs.borrow();
        assert!(seen[0].1.contains("s3cret"));
        assert!(seen[0].1.contains("protocol=http\n"));
        assert!(seen[0].1.contains("host=192.168.13.168\n"));
        assert!(seen[0].1.contains("username=acme-user\n"));

        dialog.queue_http_action(false);
        let action = dialog.take_pending_credential().expect("erase queued");
        assert!(matches!(action, CredentialAction::Erase { .. }));
        let erase_run = FakeRun::new().reply("git", &["credential-osxkeychain", "erase"], true, "");
        dialog.apply_credential(action, &erase_run);
        assert_eq!(dialog.http_notice.as_deref(), Some("已清除钥匙串凭据"));

        // A failing helper reports the failure, not success.
        dialog.queue_http_action(false);
        let action = dialog.take_pending_credential().expect("erase queued");
        let failing = FakeRun::new().reply("git", &["credential-osxkeychain", "erase"], false, "");
        dialog.apply_credential(action, &failing);
        assert!(!dialog.http_notice_ok);
        assert!(
            dialog
                .http_notice
                .as_deref()
                .is_some_and(|n| n.starts_with("清除凭据失败")),
            "{:?}",
            dialog.http_notice
        );
    }

    /// The embedded authorization session renders its output over the
    /// dialog, with an input line and a status.
    #[cfg(target_os = "macos")]
    #[test]
    fn the_auth_session_overlay_shows_output_and_input() {
        let waker = cpui::Waker::new(|| {});
        let session = crate::auth_session::spawn(
            "/bin/sh",
            &["-c", "printf 'ready-auth\\n'; sleep 1"],
            waker,
        )
        .expect("pty session");
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(3);
        while !session.output().contains("ready-auth") && std::time::Instant::now() < deadline {
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        let mut dialog = AccountsDialog::new(None);
        dialog.open(None);
        dialog.begin_new();
        dialog.auth_label = "gh auth login".to_string();
        dialog.session = Some(session);
        let mut app = Host { dialog, path: None };
        let mut ctx = Context::new(crate::theme::kova());
        let mut target = Offscreen::new(1120.0, 740.0, 1.0).expect("offscreen");
        ctx.frame(&mut target, &mut app);
        let text = ctx
            .accessibility()
            .nodes
            .iter()
            .filter_map(|(_, n)| n.value().or(n.label()))
            .collect::<Vec<_>>()
            .join(" | ");
        for expected in ["gh auth login", "ready-auth", "发送"] {
            assert!(
                text.contains(expected),
                "the session overlay must show {expected}: {text}"
            );
        }
        if let Some(session) = &app.dialog.session {
            session.kill();
        }
    }
}

#[cfg(test)]
mod gitlab_save_tests {
    use super::*;
    use cpui::{App, Context, Offscreen, Ui};

    struct Host {
        dialog: AccountsDialog,
        path: std::path::PathBuf,
    }
    impl App for Host {
        fn ui(&mut self, ui: &mut Ui<'_>) {
            show(ui, &mut self.dialog, Some(&self.path));
        }
    }

    #[test]
    fn saving_a_new_gitlab_account_lists_it() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("accounts.toml");
        std::fs::write(&path, "[defaults]\naccount = \"Acme\"\n\n[[accounts]]\nname = \"Acme\"\nprovider = \"github\"\nlogin = \"acme-user\"\nemail = \"acme@example.com\"\nmatch = [\"github.com/acme/**\"]\n").unwrap();
        let mut dialog = AccountsDialog::new(Some(&path));
        dialog.open(Some(&path));
        dialog.begin_new();
        dialog.draft.name = "LocalGitLab".to_string();
        dialog.draft.provider = "gitlab".to_string();
        dialog.draft.url = "http://192.168.13.168".to_string();
        dialog.draft.login = "acme-gl".to_string();
        dialog.draft.email = "acme@example.net".to_string();
        dialog.draft.matches = "192.168.13.168/**".to_string();
        dialog.save(Some(&path)).expect("save gitlab account");
        assert!(
            dialog.take_accounts_changed(),
            "the app is told to reload its list"
        );
        let text = std::fs::read_to_string(&path).unwrap();
        eprintln!("FILE:\n{text}");
        let mut app = Host { dialog, path };
        let mut ctx = Context::new(crate::theme::kova());
        let mut target = Offscreen::new(1120.0, 740.0, 1.0).unwrap();
        ctx.frame(&mut target, &mut app);
        let screen = ctx
            .accessibility()
            .nodes
            .iter()
            .filter_map(|(_, n)| n.value().or(n.label()))
            .collect::<Vec<_>>()
            .join(" | ");
        eprintln!("SCREEN: {screen}");
        assert!(
            screen.contains("LocalGitLab"),
            "the new account must be listed"
        );
    }
}
