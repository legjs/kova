//! The settings dialog: appearance and the editor's display.
//!
//! The layout follows the reference's settings window: a category list on
//! the left (通用 / 外观 / 编辑器 / 关于), the chosen category's form on
//! the right. Every change is written to `gui.toml` at once and reported
//! back so the app applies it to the live interface; nothing waits for a
//! "save" button that can be forgotten (R8).

use std::path::PathBuf;

use cpui::{Appearance, IconName, Ui};

use crate::settings::{EditorSettings, Settings};

/// The categories on the left rail.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Category {
    General,
    Appearance,
    Editor,
    About,
}

impl Category {
    const ALL: [Category; 4] = [
        Category::General,
        Category::Appearance,
        Category::Editor,
        Category::About,
    ];

    fn title(self) -> &'static str {
        match self {
            Category::General => crate::i18n::t("通用"),
            Category::Appearance => crate::i18n::t("外观"),
            Category::Editor => crate::i18n::t("编辑器"),
            Category::About => crate::i18n::t("关于"),
        }
    }

    fn icon(self) -> IconName {
        match self {
            Category::General => IconName::Settings,
            Category::Appearance => IconName::Palette,
            Category::Editor => IconName::Code,
            Category::About => IconName::Info,
        }
    }
}

/// The dialog's state.
pub struct SettingsDialog {
    pub open: bool,
    pub category: Category,
    /// The pending settings, as the form shows them.
    settings: Settings,
    /// The file to save into (`gui.toml` beside accounts.toml).
    path: Option<PathBuf>,
    /// The last save's outcome, shown in the dialog's foot.
    pub status: Option<String>,
    /// Set when a change was written and the app should apply it.
    changed: bool,
    /// Set when the 关于 page's "检查更新" was clicked; the app takes it.
    check_update_requested: bool,
    /// Set when the 关于 page's "查看更新日志" was clicked; the app takes it.
    changelog_requested: bool,
}

impl Default for SettingsDialog {
    fn default() -> Self {
        SettingsDialog {
            open: false,
            category: Category::Editor,
            settings: Settings::default(),
            path: None,
            status: None,
            changed: false,
            check_update_requested: false,
            changelog_requested: false,
        }
    }
}

impl SettingsDialog {
    /// Opens the dialog over the current settings, saved at `path`.
    pub fn open_with(&mut self, settings: Settings, path: Option<PathBuf>) {
        self.open = true;
        self.settings = settings;
        self.path = path;
        self.status = None;
        self.changed = false;
        self.category = Category::Editor;
    }

    /// The settings as the form now holds them.
    pub fn settings(&self) -> &Settings {
        &self.settings
    }

    /// Takes the changed settings, if any change was saved since the last
    /// call.
    pub fn take_changed(&mut self) -> Option<Settings> {
        if self.changed {
            self.changed = false;
            Some(self.settings.clone())
        } else {
            None
        }
    }

    /// Takes the "check for updates" click from the 关于 page.
    pub fn take_check_update_requested(&mut self) -> bool {
        std::mem::take(&mut self.check_update_requested)
    }

    /// Takes the "view changelog" click from the 关于 page.
    pub fn take_changelog_requested(&mut self) -> bool {
        std::mem::take(&mut self.changelog_requested)
    }

    /// Edits the editor settings and writes them at once, as a form change
    /// does; returns whether anything actually changed.
    pub fn edit_editor(&mut self, edit: impl FnOnce(&mut EditorSettings)) -> bool {
        let before = self.settings.editor.clone();
        edit(&mut self.settings.editor);
        if self.settings.editor == before {
            return false;
        }
        self.persist();
        true
    }

    /// Writes `settings` to the file, recording the outcome.
    fn persist(&mut self) {
        self.changed = true;
        match &self.path {
            Some(path) => match self.settings.save(path) {
                Ok(()) => self.status = Some(crate::i18n::t("已保存").to_string()),
                Err(error) => {
                    self.status = Some(crate::i18n::fill(
                        crate::i18n::t("保存失败：{}"),
                        &[crate::i18n::arg(&error)],
                    ))
                }
            },
            None => self.status = Some(crate::i18n::t("没有可保存设置的位置").to_string()),
        }
    }
}

/// Sets a value and persists when it actually changed. Returns whether
/// the form changed.
fn apply<T: PartialEq>(slot: &mut T, value: T) -> bool {
    if *slot == value {
        false
    } else {
        *slot = value;
        true
    }
}

/// Draws the dialog when open.
pub fn show(ui: &mut Ui<'_>, dialog: &mut SettingsDialog) {
    if !dialog.open {
        return;
    }
    let theme = ui.theme();
    let (w, h) = ui.window_size();
    let card_w = 760.0_f32.min(w - 60.0);
    let card_h = (h - 90.0).min(580.0);
    let left = (w - card_w) / 2.0;
    let top = (h - card_h) / 2.0;

    let mut dirty = false;
    ui.column()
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
                            ui.text(crate::i18n::t("设置"))
                                .font_semibold()
                                .text_size(17.0);
                            ui.spacer();
                            if ui
                                .button(crate::i18n::t("关闭设置"))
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

                    // Body: the category rail, then the form.
                    ui.row().w_fill().h_fill().children(|ui| {
                        ui.column()
                            .w(170.0)
                            .h_fill()
                            .bg(theme.muted)
                            .pt(10.0)
                            .px(8)
                            .gap(2)
                            .children(|ui| {
                                let dark = theme.is_dark();
                                for category in Category::ALL {
                                    let selected = dialog.category == category;
                                    let (_, response) = ui
                                        .row()
                                        .w_fill()
                                        .gap(8)
                                        .items_center()
                                        .px(8)
                                        .py(6)
                                        .rounded(theme.radius)
                                        .bg(if selected {
                                            theme.surface
                                        } else {
                                            cpui::Color::hex(0).alpha(0.0)
                                        })
                                        .hover(|s| {
                                            if selected {
                                                s
                                            } else {
                                                s.bg(crate::theme::hover_row(dark))
                                            }
                                        })
                                        .children_with_response(|ui| {
                                            let ink = if selected {
                                                theme.foreground
                                            } else {
                                                theme.muted_foreground
                                            };
                                            let icon = category.icon();
                                            ui.canvas(16.0, 16.0).pointer_events_none().paint(
                                                move |p| {
                                                    p.icon(
                                                        icon,
                                                        cpui::Rect::new(0.0, 0.0, 16.0, 16.0),
                                                        ink,
                                                    );
                                                },
                                            );
                                            ui.text(category.title()).text_sm().text_color(ink);
                                        });
                                    if response.clicked() {
                                        dialog.category = category;
                                    }
                                }
                            });
                        ui.column().w_fill().h_fill().children(|ui| {
                            ui.column()
                                .w_fill()
                                .h_fill()
                                .px(20)
                                .py(14)
                                .gap(4)
                                .children(|ui| match dialog.category {
                                    Category::General => {
                                        dirty |= general_page(ui, dialog);
                                    }
                                    Category::Appearance => {
                                        dirty |= appearance_page(ui, dialog);
                                    }
                                    Category::Editor => {
                                        dirty |= editor_page(ui, dialog);
                                    }
                                    Category::About => {
                                        about_page(ui, dialog);
                                    }
                                });
                            // Foot: the last save's outcome.
                            if let Some(status) = &dialog.status {
                                ui.row()
                                    .w_fill()
                                    .px(20)
                                    .py(8)
                                    .bg(theme.muted)
                                    .children(|ui| {
                                        ui.text(status.clone()).text_sm().muted();
                                    });
                            }
                        });
                    });
                });
        });

    if dirty {
        dialog.persist();
    }
}

/// One settings row: the label and its explanation on the left, the
/// control on the right.
fn row(ui: &mut Ui<'_>, label: &str, help: &str, control: impl FnOnce(&mut Ui<'_>)) {
    ui.row()
        .w_fill()
        .py(7)
        .gap(12)
        .items_center()
        .children(|ui| {
            ui.column().w_fill().gap(2).children(|ui| {
                ui.text(label).text_sm();
                if !help.is_empty() {
                    ui.text(help).muted().text_size(11.0);
                }
            });
            control(ui);
        });
}

fn general_page(ui: &mut Ui<'_>, dialog: &mut SettingsDialog) -> bool {
    let theme = ui.theme();
    ui.text(crate::i18n::t("通用")).font_semibold();
    let before = dialog.settings.language;
    let cli_before = dialog.settings.cli_language;
    ui.column().w_fill().gap(2).children(|ui| {
        row(
            ui,
            crate::i18n::t("界面语言"),
            crate::i18n::t("界面显示语言；CLI 输出为英文"),
            |ui| {
                let mut language = dialog.settings.language;
                ui.select(
                    &mut language,
                    &[
                        (None, crate::i18n::t("跟随系统")),
                        (Some(crate::i18n::Lang::En), "English"),
                        (Some(crate::i18n::Lang::ZhCn), "简体中文"),
                        (Some(crate::i18n::Lang::ZhTw), "繁體中文"),
                    ],
                );
                if language != before {
                    dialog.settings.language = language;
                }
            },
        );
        row(
            ui,
            crate::i18n::t("CLI 输出语言"),
            crate::i18n::t("kova / kv 命令行的输出语言"),
            |ui| {
                let mut language = dialog.settings.cli_language;
                ui.select(
                    &mut language,
                    &[
                        (None, crate::i18n::t("跟随系统")),
                        (Some(crate::i18n::Lang::En), "English"),
                        (Some(crate::i18n::Lang::ZhCn), "简体中文"),
                        (Some(crate::i18n::Lang::ZhTw), "繁體中文"),
                    ],
                );
                if language != cli_before {
                    dialog.settings.cli_language = language;
                }
            },
        );
        row(
            ui,
            crate::i18n::t("更新源"),
            if crate::update_check::DEFAULT_FEED.is_some() {
                crate::i18n::t("构建时配置了 KOVA_UPDATE_FEED")
            } else {
                crate::i18n::t("未配置 KOVA_UPDATE_FEED，检查更新会如实报告未配置")
            },
            |ui| {
                let (text, colour) = if crate::update_check::DEFAULT_FEED.is_some() {
                    (crate::i18n::t("已配置"), theme.success)
                } else {
                    (crate::i18n::t("未配置"), theme.muted_foreground)
                };
                ui.text(text).text_sm().text_color(colour);
            },
        );
        row(
            ui,
            crate::i18n::t("账号配置"),
            crate::i18n::t("由 kova 读写 accounts.toml"),
            |ui| {
                ui.text("accounts.toml").muted().text_sm();
            },
        );
    });
    dialog.settings.language != before || dialog.settings.cli_language != cli_before
}

fn appearance_page(ui: &mut Ui<'_>, dialog: &mut SettingsDialog) -> bool {
    ui.text(crate::i18n::t("外观")).font_semibold();
    let mut current = dialog.settings.appearance.unwrap_or(Appearance::System);
    let before = current;
    row(
        ui,
        crate::i18n::t("主题"),
        crate::i18n::t("跟随系统，或固定浅色 / 深色"),
        |ui| {
            ui.select(
                &mut current,
                &[
                    (Appearance::System, crate::i18n::t("跟随系统")),
                    (Appearance::Light, crate::i18n::t("浅色")),
                    (Appearance::Dark, crate::i18n::t("深色")),
                ],
            );
        },
    );
    if current != before {
        dialog.settings.appearance = Some(current);
        true
    } else {
        false
    }
}

fn editor_page(ui: &mut Ui<'_>, dialog: &mut SettingsDialog) -> bool {
    let mut changed = false;
    let editor = &mut dialog.settings.editor;

    ui.row().w_fill().items_center().children(|ui| {
        ui.text(crate::i18n::t("编辑器")).font_semibold();
        ui.spacer();
        if ui
            .button(crate::i18n::t("恢复默认"))
            .small()
            .ghost()
            .clicked()
        {
            changed |= apply(editor, EditorSettings::default());
        }
    });

    // 字体与缩进
    ui.text(crate::i18n::t("字体与缩进"))
        .muted()
        .text_size(11.0);
    let fonts = ["Menlo", "Monaco", "SF Mono", "JetBrains Mono", "Fira Code"];
    let before_font = editor.font.clone();
    row(
        ui,
        crate::i18n::t("字体"),
        crate::i18n::t("等宽字体，下次启动生效（CPUI 启动时固定字体集）"),
        |ui| {
            let current = fonts
                .iter()
                .copied()
                .find(|font| *font == before_font.as_str())
                .unwrap_or("Menlo");
            let options: Vec<(&str, &str)> = fonts.iter().map(|font| (*font, *font)).collect();
            let mut picked = current;
            ui.select(&mut picked, &options);
            if picked != current {
                editor.font = picked.to_string();
            }
        },
    );
    let mut inputs_changed = false;

    inputs_changed |= number_row(
        ui,
        crate::i18n::t("字号"),
        crate::i18n::t("代码与行号的字号，单位像素"),
        &mut editor.font_size,
        8.0,
        24.0,
        0.5,
        "px",
    );
    inputs_changed |= number_row(
        ui,
        crate::i18n::t("行高"),
        crate::i18n::t("每一行的高度，行号与代码共用"),
        &mut editor.line_height,
        14.0,
        48.0,
        1.0,
        "px",
    );
    {
        let mut weight = editor.font_weight;
        let before = weight;
        row(
            ui,
            crate::i18n::t("字重"),
            crate::i18n::t("代码的字重"),
            |ui| {
                ui.select(
                    &mut weight,
                    &[
                        (300u16, crate::i18n::t("300 细")),
                        (400u16, crate::i18n::t("400 常规")),
                        (500u16, crate::i18n::t("500 中等")),
                        (600u16, crate::i18n::t("600 半粗")),
                    ],
                );
            },
        );
        if weight != before {
            editor.font_weight = weight;
            inputs_changed = true;
        }
    }
    inputs_changed |= number_row(
        ui,
        crate::i18n::t("制表符长度"),
        crate::i18n::t("一个制表符显示为几个空格宽"),
        &mut editor.tab_size,
        1.0,
        8.0,
        1.0,
        "",
    );

    // 显示
    ui.text(crate::i18n::t("显示")).muted().text_size(11.0);
    row(
        ui,
        crate::i18n::t("行号"),
        crate::i18n::t("在代码左侧显示行号"),
        |ui| {
            if ui.switch(&mut editor.line_numbers, "").changed() {
                inputs_changed = true;
            }
        },
    );
    row(
        ui,
        crate::i18n::t("小地图"),
        crate::i18n::t("在代码右侧显示代码缩略图"),
        |ui| {
            if ui.switch(&mut editor.minimap, "").changed() {
                inputs_changed = true;
            }
        },
    );

    changed |= inputs_changed;
    changed |= editor.font != before_font;
    changed
}

/// A number a stepper can adjust: f32 for sizes, u8 for tab width.
trait Steppable: Copy {
    fn to_f32(self) -> f32;
    fn from_f32(value: f32) -> Self;
}

impl Steppable for f32 {
    fn to_f32(self) -> f32 {
        self
    }
    fn from_f32(value: f32) -> Self {
        value
    }
}

impl Steppable for u8 {
    fn to_f32(self) -> f32 {
        f32::from(self)
    }
    fn from_f32(value: f32) -> Self {
        value.round() as u8
    }
}

/// The stepper row: label, help, `− value +`.
#[allow(clippy::too_many_arguments)]
fn number_row<T: Steppable>(
    ui: &mut Ui<'_>,
    label: &str,
    help: &str,
    value: &mut T,
    min: f32,
    max: f32,
    step: f32,
    suffix: &str,
) -> bool {
    let mut current = value.to_f32();
    let before = current;
    row(ui, label, help, |ui| {
        if ui
            .button("−")
            .small()
            .ghost()
            .tooltip(crate::i18n::fill(
                crate::i18n::t("减小{}"),
                &[crate::i18n::arg(&label)],
            ))
            .clicked()
        {
            current = (current - step).max(min);
        }
        ui.text(format!("{}{suffix}", trim_number(current)))
            .w(52.0)
            .text_sm();
        if ui
            .button("+")
            .small()
            .ghost()
            .tooltip(crate::i18n::fill(
                crate::i18n::t("增加{}"),
                &[crate::i18n::arg(&label)],
            ))
            .clicked()
        {
            current = (current + step).min(max);
        }
    });
    if current != before {
        *value = T::from_f32(current);
        true
    } else {
        false
    }
}

fn trim_number(value: f32) -> String {
    if (value - value.round()).abs() < f32::EPSILON {
        crate::i18n::arg(&(value as i64))
    } else {
        format!("{value}")
    }
}

fn about_page(ui: &mut Ui<'_>, dialog: &mut SettingsDialog) {
    ui.text(crate::i18n::t("关于")).font_semibold();
    row(
        ui,
        "kova",
        crate::i18n::t("多账号 git 身份与凭据管理（本地 GitLab / GitHub）"),
        |ui| {
            ui.text(format!("v{}", gitwho::VERSION)).muted().text_sm();
        },
    );
    row(
        ui,
        crate::i18n::t("检查更新"),
        crate::i18n::t("从 GitHub Releases 比对最新版本"),
        |ui| {
            if ui.button(crate::i18n::t("检查更新")).small().clicked() {
                dialog.check_update_requested = true;
            }
        },
    );
    row(
        ui,
        crate::i18n::t("更新日志"),
        crate::i18n::t("查看每个版本的更新内容（中英文）"),
        |ui| {
            if ui.button(crate::i18n::t("查看更新日志")).small().clicked() {
                dialog.changelog_requested = true;
            }
        },
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_editor_change_is_saved_and_reported() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("gui.toml");
        let mut dialog = SettingsDialog::default();
        dialog.open_with(Settings::default(), Some(path.clone()));

        assert!(dialog.edit_editor(|editor| {
            editor.font_size = 14.0;
            editor.line_numbers = false;
        }));
        assert_eq!(dialog.status.as_deref(), Some("已保存"));
        let changed = dialog.take_changed().expect("the change is reported");
        assert_eq!(changed.editor.font_size, 14.0);
        assert!(!changed.editor.line_numbers);
        assert!(dialog.take_changed().is_none(), "reported once");
        assert_eq!(Settings::load(&path).editor.font_size, 14.0);

        // The same value is not a change and writes nothing new.
        assert!(!dialog.edit_editor(|editor| editor.font_size = 14.0));
    }

    #[test]
    fn the_categories_are_the_references_rail() {
        let titles: Vec<&str> = Category::ALL.iter().map(|c| c.title()).collect();
        assert_eq!(titles, vec!["通用", "外观", "编辑器", "关于"]);
    }
}

#[cfg(test)]
mod language_page_tests {
    use super::*;
    use cpui::{App, Context, Offscreen, Ui};

    struct Host {
        dialog: SettingsDialog,
    }

    impl App for Host {
        fn ui(&mut self, ui: &mut Ui<'_>) {
            show(ui, &mut self.dialog);
        }
    }

    /// The General page shows the interface-language picker: the saved
    /// default follows the system locale, with English / 简体中文 / 繁體中文
    /// as explicit choices.
    #[test]
    fn the_general_page_offers_the_cli_language_picker() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("gui.toml");
        let mut dialog = SettingsDialog::default();
        dialog.open_with(Settings::default(), Some(path.clone()));
        dialog.category = Category::General;
        let mut app = Host { dialog };
        let mut ctx = Context::new(crate::theme::kova());
        let mut target = Offscreen::new(1120.0, 740.0, 1.0).expect("an offscreen target");
        ctx.frame(&mut target, &mut app);
        let text = ctx
            .accessibility()
            .nodes
            .iter()
            .filter_map(|(_, node)| node.value().or_else(|| node.label()))
            .collect::<Vec<_>>()
            .join(" | ");
        assert!(
            text.contains("CLI 输出语言"),
            "the CLI language row must be on the General page: {text}"
        );

        // Choosing 简体中文 persists it under [cli] for the CLI to read.
        // The page has two selects with the same option labels (界面语言 and
        // CLI 输出语言); the CLI one is the second, so the click targets
        // the matching entry below the CLI row's own y position.
        let cli_row_y = {
            let bounds = ctx
                .accessibility()
                .nodes
                .iter()
                .find(|(_, node)| {
                    node.label().is_some_and(|label| label.contains("CLI"))
                        || node.value().is_some_and(|value| value.contains("CLI"))
                })
                .and_then(|(_, node)| node.bounds())
                .expect("a CLI language node is on screen");
            (bounds.y0 + bounds.y1) as f32 / 2.0
        };
        let click_below =
            |ctx: &mut Context, target: &mut Offscreen, app: &mut Host, label: &str, min_y: f64| {
                let bounds = ctx
                    .accessibility()
                    .nodes
                    .iter()
                    .filter(|(_, node)| {
                        node.bounds().is_some_and(|b| b.y0 >= min_y)
                            && (node.label() == Some(label) || node.value() == Some(label))
                    })
                    .find_map(|(_, node)| node.bounds())
                    .unwrap_or_else(|| panic!("{label} is below y={min_y}"));
                let at = (
                    (bounds.x0 + bounds.x1) as f32 / 2.0,
                    (bounds.y0 + bounds.y1) as f32 / 2.0,
                );
                ctx.input.pointer = Some(at);
                (ctx.input.pressed, ctx.input.down) = (true, true);
                ctx.frame(target, app);
                (ctx.input.released, ctx.input.down) = (true, false);
                ctx.frame(target, app);
            };
        click_below(
            &mut ctx,
            &mut target,
            &mut app,
            "跟随系统",
            cli_row_y as f64 - 1.0,
        );
        click_below(
            &mut ctx,
            &mut target,
            &mut app,
            "简体中文",
            cli_row_y as f64 - 1.0,
        );
        let saved = std::fs::read_to_string(&path).expect("saved");
        assert!(
            saved.contains("[cli]") && saved.contains("language = \"zh-CN\""),
            "the CLI language choice lands in [cli]: {saved}"
        );
        // The choice is reportable to the app: the dirty flag was raised
        // during the frame that rendered it (consumed by show itself).
        let reloaded = Settings::load(&path);
        assert_eq!(reloaded.cli_language, Some(crate::i18n::Lang::ZhCn));
    }

    #[test]
    fn the_general_page_offers_the_language_picker() {
        let mut dialog = SettingsDialog::default();
        dialog.open_with(Settings::default(), None);
        dialog.category = Category::General;
        let mut app = Host { dialog };
        let mut ctx = Context::new(crate::theme::kova());
        let mut target = Offscreen::new(1120.0, 740.0, 1.0).expect("an offscreen target");
        ctx.frame(&mut target, &mut app);
        let text = ctx
            .accessibility()
            .nodes
            .iter()
            .filter_map(|(_, node)| node.value().or_else(|| node.label()))
            .collect::<Vec<_>>()
            .join(" | ");
        for expected in ["界面语言", "跟随系统"] {
            assert!(
                text.contains(expected),
                "the General page must show {expected}: {text}"
            );
        }
        assert_eq!(
            app.dialog.settings.language, None,
            "default follows the system"
        );
    }

    /// Clicking the picker and choosing English persists the choice and
    /// reports it to the app (take_changed).
    #[test]
    fn choosing_a_language_in_the_picker_saves_it() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("gui.toml");
        let mut dialog = SettingsDialog::default();
        dialog.open_with(Settings::default(), Some(path.clone()));
        dialog.category = Category::General;
        let mut app = Host { dialog };
        let mut ctx = Context::new(crate::theme::kova());
        let mut target = Offscreen::new(1120.0, 740.0, 1.0).expect("an offscreen target");
        ctx.frame(&mut target, &mut app);

        let click = |ctx: &mut Context, target: &mut Offscreen, app: &mut Host, label: &str| {
            let bounds = ctx
                .accessibility()
                .nodes
                .iter()
                .find(|(_, node)| node.label() == Some(label) || node.value() == Some(label))
                .and_then(|(_, node)| node.bounds())
                .unwrap_or_else(|| panic!("{label} is on screen"));
            let at = (
                (bounds.x0 + bounds.x1) as f32 / 2.0,
                (bounds.y0 + bounds.y1) as f32 / 2.0,
            );
            ctx.input.pointer = Some(at);
            (ctx.input.pressed, ctx.input.down) = (true, true);
            ctx.frame(target, app);
            (ctx.input.released, ctx.input.down) = (true, false);
            ctx.frame(target, app);
        };

        click(&mut ctx, &mut target, &mut app, "跟随系统");
        click(&mut ctx, &mut target, &mut app, "English");
        let changed = app
            .dialog
            .take_changed()
            .expect("the picker reports the change");
        assert_eq!(changed.language, Some(crate::i18n::Lang::En));
        let saved = Settings::load(&path);
        assert_eq!(saved.language, Some(crate::i18n::Lang::En));
    }
}
