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
    draft: Form,
    /// Some(index) when editing the account at that index; None when
    /// composing a new one or when no form is open.
    editing: Option<usize>,
    /// Whether the new-account form is open. The dialog opens on the list
    /// alone: `＋ 新增账号` is what brings the blank form up (a form that
    /// was already there made the button look dead).
    adding: bool,
    /// The result of the last action, shown under the form.
    pub status: Option<String>,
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
            status: None,
        }
    }

    /// Opens the dialog: the file is read again and the list is shown on
    /// its own; a form appears only when the user asks for one.
    pub fn open(&mut self, path: Option<&Path>) {
        self.open = true;
        self.status = None;
        self.editing = None;
        self.adding = false;
        self.draft = Form {
            provider: "github".to_string(),
            ..Form::default()
        };
        let _ = self.view.reload(path);
    }

    /// Starts composing a new account: the blank form comes up under the
    /// list.
    pub fn begin_new(&mut self) {
        self.adding = true;
        self.editing = None;
        self.draft = Form {
            provider: "github".to_string(),
            ..Form::default()
        };
        self.status = None;
    }

    /// Starts editing the account at `index`.
    pub fn begin_edit(&mut self, index: usize) {
        if let Some(row) = self.view.state.accounts.get(index).cloned() {
            self.adding = false;
            self.editing = Some(index);
            // Fill AccountsView's own form (it is the one save() reads).
            let _ = self.view.select(index);
            let _ = row;
        }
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
        let _ = self.view.reload(Some(path));
        self.editing = None;
        self.adding = false;
        self.draft = Form {
            provider: "github".to_string(),
            ..Form::default()
        };
        self.status = Some(crate::i18n::t("已保存，运行 gitwho sync 生效").to_string());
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
        self.status = Some(crate::i18n::t("已删除，运行 gitwho sync 生效").to_string());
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
                        let form = dialog.form_mut();
                        let label = |ui: &mut Ui<'_>, text: &str| {
                            ui.text(text).muted().text_sm().w(80.0);
                        };
                        ui.column().w_fill().gap(10).children(|ui| {
                            ui.text(title).muted().text_sm();
                            ui.row().w_fill().gap(8).items_center().children(|ui| {
                                label(ui, crate::i18n::t("名称"));
                                ui.text_input(&mut form.name).small().w_fill();
                            });
                            ui.row().w_fill().gap(8).items_center().children(|ui| {
                                label(ui, crate::i18n::t("提供方"));
                                let options: Vec<(String, &str)> = crate::accounts_view::PROVIDERS
                                    .iter()
                                    .map(|(v, l)| (v.to_string(), *l))
                                    .collect();
                                ui.combobox(&mut form.provider, &options).w(180.0);
                            });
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
                            ui.row().w_fill().gap(8).items_center().children(|ui| {
                                label(ui, crate::i18n::t("登录名"));
                                ui.text_input(&mut form.login).small().w_fill();
                            });
                            ui.row().w_fill().gap(8).items_center().children(|ui| {
                                label(ui, crate::i18n::t("邮箱"));
                                ui.text_input(&mut form.email).small().w_fill();
                            });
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
            "SSH 私钥",
            "git 姓名",
            "gh auth login",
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
