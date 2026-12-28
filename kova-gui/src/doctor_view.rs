//! The doctor panel: what the library's read-only check found.
//!
//! The panel shows the findings grouped by severity, worst news first, and a
//! status bar that says at a glance whether anything is wrong. The check
//! itself changes nothing: the doctor only describes, and the panel describes
//! what it describes (R12).
//!
//! At the top sits the one thing this panel does change: the wiring preview.
//! It lists what an undo would remove, before anything is clicked, and the
//! button that removes it takes two clicks. It is a card of its own because
//! it is not part of the check: it edits the user's dotfiles, so it says
//! exactly what it would remove and what it did. The same card is drawn at
//! the top of the toolbar's doctor popover -- the surface the app actually
//! opens -- from the same `DoctorView`, so the two can never disagree.
//!
//! The check itself belongs to the library. This panel gathers the findings,
//! groups them and colours them; it does not decide what a finding means.

use std::path::Path;

use cpui::{Color, Theme, Ui};
use kova::doctor::Level;
use kova::installed::Journal;
use kova::uninstall::{Item, Outcome, Places};

use crate::model::{self, DoctorState};
use crate::widgets;

/// What the journal had to say about the undo preview.
///
/// A list of things to undo is judged from two sources -- the journal and the
/// files themselves -- and the two are not the same claim (Review Focus 5).
/// A machine with no journal was judged from the files; a machine whose
/// journal is damaged cannot be judged from it at all. Neither may read as
/// "there is nothing to undo" (R8).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum JournalState {
    /// No preview has been planned yet.
    #[default]
    Unplanned,
    /// There is no journal: the list was judged from the files themselves.
    NoJournal,
    /// The journal was read: it and the files are the list's sources.
    Recorded,
    /// The journal is there and unreadable.
    Damaged,
}

/// The doctor's findings, and which groups the user has opened.
///
/// The open state lives here rather than in the framework's own widget state,
/// so the panel can be drawn from a known state -- and so a test can say
/// which groups are open (R8).
#[derive(Debug, Clone, Default)]
pub struct DoctorView {
    /// What the last run found. `None` before the first run.
    pub state: Option<DoctorState>,
    /// Whether the 问题 group is open. Open to begin with: it is the news
    /// the user came for.
    pub problem_open: bool,
    /// Whether the 警告 group is open.
    pub warn_open: bool,
    /// Whether the 正常 group is open. Closed to begin with: it is the
    /// noise, and there is usually a lot of it.
    pub ok_open: bool,
    /// Whether the 提示 group is open.
    pub info_open: bool,
    /// The error of the last run, if it could not be run at all.
    pub error: Option<String>,
    /// What an undo would remove (and, after one, what it did).
    ///
    /// Planned by [`DoctorView::run`] on the config file's directory, the one
    /// `init`, `mcp` and `uninstall` all act on. A dry run: `plan` writes
    /// nothing, so the list can be shown before anything is clicked.
    pub preview: Vec<Item>,
    /// What the last undo did, item by item, with the outcome each had.
    ///
    /// Kept when the check is re-run after an apply: an outcome is a fact
    /// about the past and stays on the card, while the findings and the
    /// preview describe the machine as it now is (R8).
    pub applied: Vec<Item>,
    /// Whether the 撤销 button has been clicked once and is waiting for its
    /// second click.
    ///
    /// The two-step is the point: these are files kova does not own, and the
    /// first click must be undoable by not clicking again.
    pub confirm_undo: bool,
    /// What the journal said when the preview was planned.
    pub journal: JournalState,
    /// Whether the preview's fallback scan had a home to read.
    ///
    /// `Places::home` is the caller's -- the app passes what
    /// `Places::from_env` resolved, a test passes its fixture -- and when it
    /// is `None` the scan checked nothing. The card must say so rather than
    /// let an empty list read as "the files were checked and found clean"
    /// (R8).
    pub scanned: bool,
}

impl DoctorView {
    /// A panel that has not run yet.
    pub fn new() -> DoctorView {
        DoctorView {
            state: None,
            problem_open: true,
            warn_open: true,
            ok_open: false,
            info_open: true,
            error: None,
            preview: Vec::new(),
            applied: Vec::new(),
            confirm_undo: false,
            journal: JournalState::Unplanned,
            scanned: false,
        }
    }

    /// Run the check against the config at `config_file`, and plan the undo
    /// preview against `places`.
    ///
    /// Both are arguments so the panel can be pointed at a fixture: a test
    /// that ran against the user's own `accounts.toml` and home would be a
    /// test of the user's machine (R8). The app passes the config path it
    /// resolved (honouring `KOVA_CONFIG` as the CLI does) and the places the
    /// CLI's own `uninstall` would resolve -- `Places::from_env()` -- so the
    /// GUI and the CLI list the same undo set on the same machine.
    pub fn run(&mut self, config_file: Option<&Path>, places: &Places) {
        let Some(config_file) = config_file else {
            self.error = Some(crate::i18n::t("没有可用的账号配置文件").to_string());
            self.preview.clear();
            self.confirm_undo = false;
            self.journal = JournalState::Unplanned;
            self.scanned = false;
            return;
        };
        self.state = Some(model::run_doctor_at(config_file, None));
        self.error = None;

        // The undo preview is planned on the config file's directory, the same
        // one the journal lives in. `plan` is a dry run: it reads, and it
        // writes nothing, so what the card shows is what a write would do.
        let dir = config_file.parent().unwrap_or_else(|| Path::new("."));
        let journal = Journal::load(dir);
        self.journal = if journal.damaged() {
            JournalState::Damaged
        } else if journal.entries().is_empty() {
            JournalState::NoJournal
        } else {
            JournalState::Recorded
        };
        self.scanned = places.home.is_some();
        self.preview = kova::uninstall::plan(&journal, places);
        self.confirm_undo = false;
    }

    /// Undo the previewed items: the one place in this panel that writes.
    ///
    /// The button calls this, and so do the tests. It refuses to write until
    /// `confirm_undo` has been set -- by the first click -- so a stray call
    /// cannot edit the user's dotfiles, and a run that cannot be undone at
    /// all says so through `error` rather than reporting success (R8).
    ///
    /// After a successful apply the check is re-run and the preview
    /// re-planned, because the machine changed: findings that still
    /// described the undone wiring would be a stale claim about it (R8).
    /// What the undo did is kept -- in [`Self::applied`] -- because an
    /// outcome is a fact about the past, not a description of the machine.
    pub fn apply_undo(&mut self, dir: &Path, config_file: Option<&Path>, places: &Places) {
        if !self.confirm_undo {
            return;
        }
        self.confirm_undo = false;
        match kova::uninstall::apply(&mut self.preview, dir, true) {
            Ok(()) => {
                self.applied = std::mem::take(&mut self.preview);
                self.run(config_file, places);
            }
            Err(error) => {
                self.error = Some(crate::i18n::fill(
                    crate::i18n::t("撤销失败：{}"),
                    &[crate::i18n::arg(&error)],
                ));
            }
        }
    }
}

/// Draw the panel.
pub fn render(ui: &mut Ui<'_>, view: &mut DoctorView, config_file: Option<&Path>) {
    let theme = ui.theme();
    ui.column().w_fill().h_fill().gap(14).children(|ui| {
        // The panel's name is in the head above; its one primary action,
        // 重新检查, is there too -- the panel below shows what a run found,
        // and says when there has not been one. A run that could not happen
        // is the one thing the head cannot say.
        if let Some(error) = &view.error {
            ui.alert(error.clone()).danger();
        }

        // Before a run there is nothing to say, and saying nothing looks
        // like a panel that failed to load. A card that says what the check
        // is for is the difference between "not run" and "broken" (R8).
        if view.state.is_none() {
            ui.column()
                .w_fill()
                .gap(6)
                .p(20)
                .items_center()
                .bg(theme.muted)
                .rounded(theme.radius_lg)
                .children(|ui| {
                    ui.icon(cpui::IconName::ShieldCheck);
                    ui.text(crate::i18n::t(
                        "点右上角的「重新检查」检查账号配置和 git 接线是否一致。",
                    ))
                    .muted();
                });
            return;
        }

        // The wiring preview, at the top: what an undo would remove, and the
        // two-step button that removes it. It is a card of its own rather than
        // part of the check, because it is the one thing this panel does.
        render_undo_card(ui, view, config_file);

        let state = view.state.as_ref().expect("checked above");

        // The summary card: the prototype's four numbers, at a glance.
        render_summary(ui, state);

        // The findings, worst news first, every one a row with its mark.
        for level in model::LEVELS {
            let findings: Vec<&model::DoctorFinding> =
                state.findings.iter().filter(|f| f.level == level).collect();
            if findings.is_empty() {
                continue;
            }
            let label = format!("{} {}", model::level_label(level), findings.len());
            let colour = level_color(level, &theme);
            // The group header is drawn here rather than by the
            // framework's own collapsible, because the framework's
            // header takes a plain title and the severity's colour is
            // the point of the group: a 问题 that looked like a 正常
            // would make the grouping a lie (R8).
            ui.row().w_fill().gap(6).children(|ui| {
                ui.text(label.clone())
                    .font_weight(cpui::FontWeight::SEMIBOLD);
                mark(ui, level);
                let _ = colour;
            });
            let mut open = match level {
                Level::Problem => view.problem_open,
                Level::Warn => view.warn_open,
                Level::Ok => view.ok_open,
                Level::Info => view.info_open,
            };
            ui.collapsible("　").open(&mut open).children(|ui| {
                for finding in findings {
                    render_finding(ui, finding, &theme);
                }
            });
            let state_open = match level {
                Level::Problem => &mut view.problem_open,
                Level::Warn => &mut view.warn_open,
                Level::Ok => &mut view.ok_open,
                Level::Info => &mut view.info_open,
            };
            *state_open = open;
        }

        // The read-only note: what this panel refuses to do, and where the
        // fixes are. The prototype's last line of the doctor page.
        widgets::note(
            ui,
            crate::i18n::t(
                "体检只报告问题；撤销接线需两次确认，只删除 kova 自己写的段落 · 保存账号时接线会自动应用 · 全流程非零退出，可进 CI",
            ),
        );
    });
}

/// The wiring preview: what an undo would remove, and the button that does it.
///
/// Drawn twice, from one state object and one write path: at the top of the
/// doctor panel, and at the top of the toolbar's doctor popover -- the two
/// surfaces the app shows, sharing `DoctorView` so they can never disagree.
///
/// A dry run first -- the list is shown before anything is clicked -- and a
/// two-step confirm, because these are files kova does not own. After a write
/// every outcome is shown as it happened, so an item that needs a person is
/// never counted as undone (R8); and the check is re-run, so the findings the
/// card sits above describe the machine as it now is, not the wiring the undo
/// removed.
pub(crate) fn render_undo_card(ui: &mut Ui<'_>, view: &mut DoctorView, config_file: Option<&Path>) {
    let theme = ui.theme();
    let pending = view
        .preview
        .iter()
        .any(|item| item.outcome == Outcome::Pending);
    ui.column()
        .w_fill()
        .bg(theme.surface)
        .border(1.0, theme.border)
        .rounded(theme.radius_lg)
        .children(|ui| {
            widgets::card_header(
                ui,
                crate::i18n::t("接线预览"),
                crate::i18n::t("撤销只删除 kova 自己写的段落，不恢复备份"),
            );
            widgets::card_body(ui, |ui| {
                // What the list is judged from. A machine with no journal was
                // judged from the files themselves, and a damaged journal
                // cannot be judged from at all; saying neither would make an
                // empty list read as "nothing to undo" (Review Focus 5).
                // A run whose places had no home scanned nothing, and must
                // say that rather than let the empty list read as "checked
                // and clean" (R8).
                match view.journal {
                    JournalState::NoJournal if view.scanned => {
                        ui.text(crate::i18n::t(
                            "没有记账：下面的清单按文件内容判断，不是按记账判断",
                        ))
                        .text_sm();
                    }
                    JournalState::NoJournal => {
                        ui.text(crate::i18n::t(
                            "没有记账，也没有可用的主目录：未检查 gitconfig 与 shell rc 文件",
                        ))
                        .text_sm()
                        .text_color(theme.warning);
                    }
                    JournalState::Recorded if !view.scanned => {
                        ui.text(crate::i18n::t(
                            "没有可用的主目录：未检查 gitconfig 与 shell rc 文件，下面的清单只按记账判断",
                        ))
                        .text_sm()
                        .text_color(theme.warning);
                    }
                    JournalState::Damaged => {
                        // `plan` refuses to read the files when the journal is
                        // damaged: a damaged ledger is not an empty one, and
                        // scanning would replace the record kova promised not
                        // to overwrite. So the card says nothing can be listed
                        // here, not that the files were read and found clean.
                        ui.text(crate::i18n::t(
                            "记账文件损坏：读不了 kova 写过什么，因此这里列不出可撤销的项；请手动检查 gitconfig、shell rc 与 MCP 配置",
                        ))
                        .text_sm()
                        .text_color(theme.warning);
                    }
                    JournalState::Recorded | JournalState::Unplanned => {}
                }

                if view.preview.is_empty() {
                    match view.journal {
                        JournalState::Recorded => {
                            ui.text(crate::i18n::t("没有需要撤销的接线"))
                                .muted()
                                .text_sm();
                        }
                        // Only a run that actually scanned may say the files
                        // were checked: without a home the scan read nothing,
                        // and "found nothing in the files checked" would be
                        // a claim about a check that never happened (R8).
                        JournalState::NoJournal if view.scanned => {
                            ui.text(crate::i18n::t("在检查过的文件里没有找到 kova 写的段落"))
                                .muted()
                                .text_sm();
                        }
                        JournalState::NoJournal | JournalState::Damaged
                        | JournalState::Unplanned => {}
                    }
                }

                for item in view.preview.iter().chain(view.applied.iter()) {
                    ui.row().w_fill().gap(8).items_center().children(|ui| {
                        ui.text(item.what.clone());
                        ui.spacer();
                        render_outcome(ui, &item.outcome, &theme);
                    });
                }

                // The summary counts what the last undo did -- `applied`, not
                // `preview`: after a write the preview is re-planned against
                // the machine as it now is, and counting it instead would
                // report the outcomes as if they were still pending (R8).
                let removed = view
                    .applied
                    .iter()
                    .filter(|item| item.outcome == Outcome::Removed)
                    .count();
                let manual = view
                    .applied
                    .iter()
                    .filter(|item| matches!(item.outcome, Outcome::NeedsManual(_)))
                    .count();
                if removed > 0 || manual > 0 {
                    ui.row().w_fill().gap(8).children(|ui| {
                        if removed > 0 {
                            ui.text(crate::i18n::fill(
                                crate::i18n::t("已撤销 {} 项"),
                                &[crate::i18n::arg(&removed)],
                            ))
                            .text_sm()
                            .text_color(theme.success);
                        }
                        if manual > 0 {
                            ui.text(crate::i18n::fill(
                                crate::i18n::t("{} 项需要手动处理"),
                                &[crate::i18n::arg(&manual)],
                            ))
                            .text_sm()
                            .text_color(theme.warning);
                        }
                    });
                }

                if !pending {
                    return;
                }
                ui.row().w_fill().gap(8).items_center().children(|ui| {
                    if view.confirm_undo {
                        if ui.button(crate::i18n::t("确认撤销")).danger().small().clicked() {
                            if let Some(config_file) = config_file {
                                let dir =
                                    config_file.parent().unwrap_or_else(|| Path::new("."));
                                view.apply_undo(
                                    dir,
                                    Some(config_file),
                                    &kova::uninstall::Places::from_env(),
                                );
                            }
                        }
                        if ui.button(crate::i18n::t("取消")).small().clicked() {
                            view.confirm_undo = false;
                        }
                        ui.text(crate::i18n::t(
                            "再点一次确认：会改写 gitconfig、shell rc 与 MCP 配置",
                        ))
                        .muted()
                        .text_size(11.5);
                    } else if ui.button(crate::i18n::t("撤销…")).small().clicked() {
                        view.confirm_undo = true;
                    }
                });
            });
        });
}

/// What became of one previewed item, in words a person can act on.
fn render_outcome(ui: &mut Ui<'_>, outcome: &Outcome, theme: &Theme) {
    match outcome {
        Outcome::Pending => {
            ui.text(crate::i18n::t("将撤销")).muted().text_size(11.5);
        }
        Outcome::Removed => {
            ui.text(crate::i18n::t("已撤销"))
                .text_size(11.5)
                .text_color(theme.success);
        }
        Outcome::AlreadyGone => {
            ui.text(crate::i18n::t("已经不在了"))
                .text_size(11.5)
                .text_color(theme.muted_foreground);
        }
        Outcome::NeedsManual(reason) => {
            ui.text(crate::i18n::fill(
                crate::i18n::t("需要手动处理：{}"),
                &[crate::i18n::arg(reason)],
            ))
            .text_size(11.5)
            .text_color(theme.warning);
        }
    }
}

/// The summary card: the prototype's four numbers.
///
/// 检查项 / 通过 / 警告 / 错误, the through line the findings below are
/// the detail of. A summary that counted something other than the findings
/// below would be two claims about one run (R8).
fn render_summary(ui: &mut Ui<'_>, state: &DoctorState) {
    let theme = ui.theme();
    let ok = state
        .findings
        .iter()
        .filter(|f| f.level == Level::Ok)
        .count();
    let warn = state
        .findings
        .iter()
        .filter(|f| f.level == Level::Warn)
        .count();
    let problem = state
        .findings
        .iter()
        .filter(|f| f.level == Level::Problem)
        .count();
    let info = state
        .findings
        .iter()
        .filter(|f| f.level == Level::Info)
        .count();
    let total = state.findings.len();

    ui.column()
        .w_fill()
        .bg(theme.surface)
        .border(1.0, theme.border)
        .rounded(theme.radius_lg)
        .children(|ui| {
            widgets::card_header(
                ui,
                crate::i18n::t("doctor 只读体检"),
                crate::i18n::t("检查本身不修改接线 · 有问题只报告，不修复"),
            );
            widgets::card_body(ui, |ui| {
                ui.row().w_fill().gap(26).children(|ui| {
                    for (label, value, color) in [
                        (crate::i18n::t("检查项"), total, theme.foreground),
                        (crate::i18n::t("通过"), ok, theme.success),
                        (crate::i18n::t("警告"), warn, theme.warning),
                        (crate::i18n::t("错误"), problem, theme.danger),
                        (crate::i18n::t("提示"), info, theme.muted),
                    ] {
                        ui.column().gap(2).children(|ui| {
                            ui.text(label).muted().text_size(11.0);
                            ui.text(value.to_string())
                                .text_size(19.0)
                                .font_semibold()
                                .text_color(color);
                        });
                    }
                });
            });
        });
}

/// The finding's mark: the prototype's round ✓ / !, in the severity's
/// colour.
fn mark(ui: &mut Ui<'_>, level: Level) {
    let theme = ui.theme();
    let color = level_color(level, &theme);
    ui.canvas(17.0, 17.0).pointer_events_none().paint(move |p| {
        p.rounded(cpui::Rect::new(0.0, 0.0, 17.0, 17.0), 17.0 / 2.0, color);
    });
}

/// One finding: the check's name, and what it said.
fn render_finding(ui: &mut Ui<'_>, finding: &model::DoctorFinding, theme: &Theme) {
    ui.column().w_fill().gap(2).py(6).children(|ui| {
        ui.text(finding.check.clone()).muted().text_sm();
        // The library's messages are English and the interface is Chinese.
        // The doctor has its own wording for most of what it reports, but a
        // config it could not read is the library's -- and it must not reach
        // the screen in English (R8).
        ui.text(crate::messages::config_error(&finding.message));
    });
    let _ = theme;
}

/// The colour of a severity.
///
/// The three are the theme's semantic colours, and they are pairwise
/// distinct in both themes: a severity that looked like another one would
/// make the grouping a lie (R8).
pub fn level_color(level: Level, theme: &Theme) -> Color {
    match level {
        Level::Ok => theme.success,
        Level::Warn => theme.warning,
        Level::Problem => theme.danger,
        // Info is a note, not a verdict: neutral, never a semantic colour.
        Level::Info => theme.muted,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    use cpui::accesskit::Node;
    use cpui::{Context, Offscreen, Ui};
    use kova::uninstall::Outcome;

    /// A frame of the panel, into the panel's own state.
    ///
    /// The panel is not an `App` -- it is a view -- so a small wrapper
    /// hosts it, exactly as the accounts panel's tests do.
    struct App {
        view: DoctorView,
        config_file: Option<std::path::PathBuf>,
    }

    impl cpui::App for App {
        fn ui(&mut self, ui: &mut Ui<'_>) {
            render(ui, &mut self.view, self.config_file.as_deref());
        }
    }

    /// The nodes of the drawn frame.
    fn tree_of(ctx: &Context) -> Vec<Node> {
        ctx.accessibility()
            .nodes
            .iter()
            .map(|(_, node)| node)
            .cloned()
            .collect()
    }

    /// Every piece of text on the drawn frame, joined.
    fn text_of(ctx: &Context) -> String {
        tree_of(ctx)
            .iter()
            .filter_map(|node| node.value().or(node.label()))
            .collect::<Vec<_>>()
            .join(" | ")
    }

    /// The three severities have three different colours.
    ///
    /// The GPUI version of this panel had this test; it was dropped when the
    /// logic moved to the framework-free layer, because colour belongs to the
    /// view -- so it is here, where the colour is.
    #[test]
    fn the_three_levels_have_distinct_colours() {
        let theme = crate::theme::kova();
        let ok = level_color(Level::Ok, &theme);
        let warn = level_color(Level::Warn, &theme);
        let problem = level_color(Level::Problem, &theme);
        assert_ne!(ok, warn, "正常 and 警告 must look different");
        assert_ne!(warn, problem, "警告 and 问题 must look different");
        assert_ne!(ok, problem, "正常 and 问题 must look different");
    }

    /// The panel renders before anything has been run.
    #[test]
    fn the_panel_renders_before_a_run() {
        let mut ctx = Context::new(Theme::light());
        let mut target = Offscreen::new(1000.0, 700.0, 1.0).expect("an offscreen target");
        let mut app = App {
            view: DoctorView::new(),
            config_file: None,
        };
        let output = ctx.frame(&mut target, &mut app);
        assert!(output.drawn, "the panel must draw");
    }

    /// The groups come in the order the panel shows them: worst news first.
    #[test]
    fn the_groups_are_in_severity_order() {
        assert_eq!(
            model::LEVELS,
            [Level::Problem, Level::Warn, Level::Info, Level::Ok],
            "the worst news comes first"
        );
    }

    /// An Info finding is counted and has a row behind the count.
    #[test]
    fn the_info_finding_is_drawn_in_the_panel() {
        let mut ctx = Context::new(Theme::light());
        let mut target = Offscreen::new(1000.0, 700.0, 1.0).expect("an offscreen target");

        let mut view = DoctorView::new();
        view.state = Some(DoctorState {
            findings: vec![model::DoctorFinding {
                level: Level::Info,
                check: "scope".to_string(),
                message: "no shims are installed".to_string(),
            }],
            has_problems: false,
        });
        let mut app = App {
            view,
            config_file: None,
        };
        let output = ctx.frame(&mut target, &mut app);
        assert!(output.drawn, "the panel must draw");

        let text = text_of(&ctx);
        assert!(
            text.contains("提示")
                && text.contains("scope")
                && text.contains("no shims are installed"),
            "an Info finding must be counted and listed: {text}"
        );
    }

    /// The 正常 group starts closed; the other two start open.
    #[test]
    fn the_ok_group_starts_closed() {
        let view = DoctorView::new();
        assert!(view.problem_open, "问题 must be open to begin with");
        assert!(view.warn_open, "警告 must be open to begin with");
        assert!(!view.ok_open, "正常 is noise, and starts closed");
    }

    /// The status bar says what the run found.
    ///
    /// The counts are what the bar shows, so they are what the test reads
    /// off the drawn panel.
    #[test]
    fn the_status_bar_counts_the_findings() {
        let mut ctx = Context::new(Theme::light());
        let mut target = Offscreen::new(1000.0, 700.0, 1.0).expect("an offscreen target");

        let state = DoctorState {
            findings: vec![
                model::DoctorFinding {
                    level: Level::Problem,
                    check: "credential.helper".to_string(),
                    message: "no helper".to_string(),
                },
                model::DoctorFinding {
                    level: Level::Warn,
                    check: "identity".to_string(),
                    message: "mismatch".to_string(),
                },
                model::DoctorFinding {
                    level: Level::Ok,
                    check: "config".to_string(),
                    message: "readable".to_string(),
                },
            ],
            has_problems: true,
        };
        let mut view = DoctorView::new();
        view.state = Some(state);
        let mut app = App {
            view,
            config_file: None,
        };
        let output = ctx.frame(&mut target, &mut app);
        assert!(output.drawn, "the panel must draw");

        let text = text_of(&ctx);
        // The summary counts all four: total, ok, warn, problem -- the
        // numbers the findings below are the detail of.
        for (label, count) in [("检查项", "3"), ("通过", "1"), ("警告", "1"), ("错误", "1")]
        {
            assert!(
                text.contains(label) && text.contains(count),
                "the summary must count {label} {count}: {text}"
            );
        }
        assert!(
            text.contains("体检只报告问题"),
            "the read-only note must be the panel's last line: {text}"
        );
    }

    /// A run against a config that cannot be read says so.
    #[test]
    fn a_run_that_cannot_happen_says_so() {
        let mut view = DoctorView::new();
        view.run(None, &Places::default());
        assert!(
            view.error.is_some(),
            "a run with no config must leave a complaint"
        );
    }

    /// A run against a broken config leaves a finding, not an error.
    #[test]
    fn a_run_against_a_broken_config_leaves_a_finding() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("accounts.toml");
        std::fs::write(&path, "this is not toml = = =").expect("write a broken file");

        let mut view = DoctorView::new();
        view.run(Some(&path), &Places::default());
        assert!(
            view.error.is_none(),
            "a broken config is a finding, not a failure to run"
        );
        let state = view.state.as_ref().expect("the run produced a state");
        assert!(
            !state.findings.is_empty(),
            "the broken config must produce a finding"
        );
    }

    /// Draws a frame of the panel and returns the text it showed.
    ///
    /// The view is handed in and out again, so a test can read `preview` and
    /// `confirm_undo` after the frame the way a person reads the screen.
    fn draw(view: &mut DoctorView, config_file: Option<&Path>) -> String {
        let mut ctx = Context::new(Theme::light());
        let mut target = Offscreen::new(1000.0, 700.0, 1.0).expect("an offscreen target");
        let mut app = App {
            view: std::mem::take(view),
            config_file: config_file.map(Path::to_path_buf),
        };
        let output = ctx.frame(&mut target, &mut app);
        assert!(output.drawn, "the panel must draw");
        *view = app.view;
        text_of(&ctx)
    }

    /// A home with kova's `[include]` block in its gitconfig, and the config
    /// file under it.
    ///
    /// The home is the fixture's own, handed to `run` as the `Places` it
    /// scans: a preview that read the developer's own `~/.gitconfig` would
    /// be a test of the developer's machine (R8).
    struct Fixture {
        _root: tempfile::TempDir,
        home: std::path::PathBuf,
        gitconfig: std::path::PathBuf,
        config_file: std::path::PathBuf,
    }

    fn fixture() -> Fixture {
        let root = tempfile::tempdir().expect("tempdir");
        let home = root.path().to_path_buf();
        let config_dir = home.join(".config").join("kova");
        std::fs::create_dir_all(&config_dir).expect("config dir");
        // The doctor checks these permissions, and a finding about the fixture's
        // own mode would be noise in every test that renders the panel.
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&config_dir, std::fs::Permissions::from_mode(0o700))
                .expect("config dir mode");
        }
        let config_file = config_dir.join("accounts.toml");
        std::fs::write(
            &config_file,
            "[defaults]\naccount = \"me\"\ngitName = \"Me\"\n\n[[accounts]]\nname = \"me\"\n\
             provider = \"github\"\nlogin = \"me\"\nemail = \"me@example.com\"\n",
        )
        .expect("write the config");
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&config_file, std::fs::Permissions::from_mode(0o600))
                .expect("config file mode");
        }

        let includes = config_dir.join("includes.gitconfig");
        let snippet = kova::init::Snippet::gitconfig_include(&includes, &home);
        let gitconfig = home.join(".gitconfig");
        std::fs::write(
            &gitconfig,
            format!("[user]\n\tname = Me\n{}", snippet.contents),
        )
        .expect("write the gitconfig");

        Fixture {
            _root: root,
            home,
            gitconfig,
            config_file,
        }
    }

    /// The fixture's places: its own home, and no `XDG_CONFIG_HOME` override.
    fn places(fixture: &Fixture) -> Places {
        Places {
            home: Some(fixture.home.clone()),
            xdg_git_config: None,
        }
    }

    /// The preview lists what an undo would remove, before anything is
    /// clicked.
    #[test]
    fn the_panel_shows_what_undo_would_remove_before_anything_is_clicked() {
        let fixture = fixture();
        let mut view = DoctorView::new();
        view.run(Some(&fixture.config_file), &places(&fixture));

        let text = draw(&mut view, Some(&fixture.config_file));
        assert!(text.contains("撤销"), "{text}");
        assert!(
            view.preview
                .iter()
                .any(|item| item.what.contains("gitconfig")),
            "the preview must list the gitconfig block: {:?}",
            view.preview
        );
        assert!(
            std::fs::read_to_string(&fixture.gitconfig)
                .unwrap()
                .contains("kova"),
            "showing the preview must not have written anything"
        );
    }

    /// The first click only arms the button; the second one writes.
    #[test]
    fn undo_needs_a_second_click() {
        let fixture = fixture();
        let mut view = DoctorView::new();
        view.run(Some(&fixture.config_file), &places(&fixture));
        let dir = fixture.config_file.parent().unwrap();
        let before = std::fs::read_to_string(&fixture.gitconfig).unwrap();

        view.confirm_undo = true; // 第一次点击只做这件事
        assert_eq!(std::fs::read_to_string(&fixture.gitconfig).unwrap(), before);

        view.apply_undo(dir, Some(&fixture.config_file), &places(&fixture)); // 第二次点击
        assert!(!std::fs::read_to_string(&fixture.gitconfig)
            .unwrap()
            .contains("kova"));
    }

    /// Without the first click, `apply_undo` writes nothing either.
    #[test]
    fn apply_undo_without_the_confirmation_writes_nothing() {
        let fixture = fixture();
        let mut view = DoctorView::new();
        view.run(Some(&fixture.config_file), &places(&fixture));
        let before = std::fs::read_to_string(&fixture.gitconfig).unwrap();

        view.apply_undo(
            fixture.config_file.parent().unwrap(),
            Some(&fixture.config_file),
            &places(&fixture),
        );

        assert_eq!(std::fs::read_to_string(&fixture.gitconfig).unwrap(), before);
    }

    /// Review Focus 5: with no journal the card says the list was judged from
    /// the files themselves, and never claims there was nothing to undo.
    #[test]
    fn no_journal_still_says_how_the_plan_was_reached() {
        let fixture = fixture();
        let mut view = DoctorView::new();
        view.run(Some(&fixture.config_file), &places(&fixture));

        let text = draw(&mut view, Some(&fixture.config_file));
        assert!(text.contains("没有记账"), "{text}");
        assert!(!text.contains("没有东西要撤销"), "{text}");
    }

    /// A journal that cannot be read is named, not read as "nothing to undo".
    #[test]
    fn a_damaged_journal_is_named_not_read_as_nothing_to_undo() {
        let fixture = fixture();
        let dir = fixture.config_file.parent().unwrap();
        std::fs::write(dir.join("installed.toml"), "this is not = = toml")
            .expect("write a damaged journal");

        let mut view = DoctorView::new();
        view.run(Some(&fixture.config_file), &places(&fixture));

        let text = draw(&mut view, Some(&fixture.config_file));
        assert!(text.contains("记账文件损坏"), "{text}");
        assert!(!text.contains("没有东西要撤销"), "{text}");
        // `plan` refuses to read the files when the journal is damaged, so the
        // card must not claim the files were checked and found clean (R8).
        assert!(
            !text.contains("在检查过的文件里没有找到"),
            "the files are not read when the journal is damaged: {text}"
        );
    }

    /// A step that only a person can take is shown as such, never as undone
    /// (R8).
    #[test]
    fn a_manual_step_is_shown_rather_than_reported_as_undone() {
        let fixture = fixture();
        let dir = fixture.config_file.parent().unwrap();
        // Nothing else to undo: the hook is the whole list.
        std::fs::write(&fixture.gitconfig, "[user]\n\tname = Me\n").expect("plain gitconfig");
        let hook = dir.join("pre-commit");
        std::fs::write(&hook, "#!/bin/sh\n").expect("write a hook");
        std::fs::write(
            dir.join("installed.toml"),
            format!(
                "[[entry]]\nkind = \"hook\"\npath = \"{}\"\n",
                hook.display()
            ),
        )
        .expect("write the journal");

        let mut view = DoctorView::new();
        view.run(Some(&fixture.config_file), &places(&fixture));
        assert!(
            view.preview
                .iter()
                .any(|item| matches!(item.outcome, Outcome::NeedsManual(_))),
            "the hook must be a manual step: {:?}",
            view.preview
        );

        view.confirm_undo = true;
        view.apply_undo(dir, Some(&fixture.config_file), &places(&fixture));
        let text = draw(&mut view, Some(&fixture.config_file));
        assert!(text.contains("需要手动处理"), "{text}");
        assert!(hook.exists(), "a repository's hook is guard's to remove");
        assert!(
            !text.contains("已撤销"),
            "nothing was undone, so nothing may say it was: {text}"
        );
    }

    /// After the write the card reports each outcome, and the button is gone.
    #[test]
    fn after_the_undo_the_card_says_what_happened() {
        let fixture = fixture();
        let mut view = DoctorView::new();
        view.run(Some(&fixture.config_file), &places(&fixture));

        view.confirm_undo = true;
        view.apply_undo(
            fixture.config_file.parent().unwrap(),
            Some(&fixture.config_file),
            &places(&fixture),
        );
        let text = draw(&mut view, Some(&fixture.config_file));

        assert!(text.contains("已撤销"), "{text}");
        assert!(
            !text.contains("确认撤销"),
            "nothing is left pending, so there is nothing left to confirm: {text}"
        );
    }

    /// Fix wave (whole-branch review, Important 1): after the second click
    /// the check is re-run, so the findings describe the machine as it now
    /// is. A finding that still named the undone wiring would be a stale
    /// claim sitting next to the card that just removed it (R8).
    #[test]
    fn after_the_undo_the_findings_no_longer_describe_the_undone_wiring() {
        let fixture = fixture();
        let dir = fixture.config_file.parent().unwrap();
        // A recorded shim, installed: the scope check reports its directory
        // as wiring that is not on PATH -- the finding that describes the
        // wiring the undo removes.
        let shims = dir.join("shims");
        std::fs::create_dir(&shims).expect("shim dir");
        std::fs::write(shims.join("gh"), "#!/bin/sh\n").expect("write the shim");
        std::fs::write(
            dir.join("installed.toml"),
            format!(
                "[[entry]]\nkind = \"shim\"\npath = \"{}\"\n",
                shims.join("gh").display()
            ),
        )
        .expect("write the journal");

        let mut view = DoctorView::new();
        view.run(Some(&fixture.config_file), &places(&fixture));
        let before = view.state.as_ref().expect("a run").findings.clone();
        assert!(
            before.iter().any(|finding| finding.check == "scope"
                && finding.level == Level::Problem
                && finding.message.contains(&shims.display().to_string())),
            "before the undo the scope check must describe the wiring: {before:?}"
        );

        view.confirm_undo = true;
        view.apply_undo(dir, Some(&fixture.config_file), &places(&fixture));

        assert!(!shims.join("gh").exists(), "the shim must be gone");
        let after = view.state.as_ref().expect("a re-run").findings.clone();
        assert!(
            !after
                .iter()
                .any(|finding| finding.message.contains(&shims.display().to_string())),
            "the findings must not still describe the removed wiring: {after:?}"
        );
        // The outcome report stays: what the undo did is a fact about the
        // past, kept on the card beside the fresh findings.
        assert!(
            view.applied
                .iter()
                .any(|item| item.outcome == Outcome::Removed),
            "the undo report must stay visible: {:?}",
            view.applied
        );
    }

    /// A run whose places had no home scanned nothing, and the card must
    /// say that rather than let the empty list read as "checked and
    /// clean" (R8).
    #[test]
    fn without_a_home_the_card_says_the_files_were_not_scanned() {
        let fixture = fixture();
        let mut view = DoctorView::new();
        view.run(Some(&fixture.config_file), &Places::default());
        assert!(!view.scanned, "no home means nothing was scanned");
        assert!(
            view.preview.is_empty(),
            "with no home and no journal there is nothing to list: {:?}",
            view.preview
        );

        let text = draw(&mut view, Some(&fixture.config_file));
        assert!(
            text.contains("未检查 gitconfig 与 shell rc 文件"),
            "the card must say the files were not scanned: {text}"
        );
        assert!(
            !text.contains("在检查过的文件里没有找到"),
            "no check happened, so none may be claimed: {text}"
        );
    }

    /// A journal that was read still says which of its two sources the list
    /// came from when no home could be scanned.
    #[test]
    fn a_recorded_journal_without_a_home_says_the_files_were_not_scanned() {
        let fixture = fixture();
        let dir = fixture.config_file.parent().unwrap();
        std::fs::write(
            dir.join("installed.toml"),
            "[[entry]]\nkind = \"shim\"\npath = \"/usr/local/bin/kv\"\n",
        )
        .expect("write the journal");

        let mut view = DoctorView::new();
        view.run(Some(&fixture.config_file), &Places::default());

        let text = draw(&mut view, Some(&fixture.config_file));
        assert!(
            text.contains("未检查 gitconfig 与 shell rc 文件"),
            "the card must say the files were not scanned: {text}"
        );
        assert!(
            text.contains("只按记账判断"),
            "the list is the ledger's alone and must say so: {text}"
        );
    }

    /// An Info finding is drawn, and is not counted among the problems.
    #[test]
    fn an_info_finding_is_rendered_and_not_counted_as_a_problem() {
        let mut view = DoctorView::new();
        view.state = Some(DoctorState {
            findings: vec![model::DoctorFinding {
                level: Level::Info,
                check: "scope".to_string(),
                message: "no shims are installed".to_string(),
            }],
            has_problems: false,
        });

        let text = draw(&mut view, None);
        assert!(
            text.contains("no shims are installed"),
            "an Info finding must be on screen: {text}"
        );
        let nodes: Vec<&str> = text.split(" | ").collect();
        let count_after = |label: &str| -> String {
            let at = nodes
                .iter()
                .position(|node| *node == label)
                .unwrap_or_else(|| panic!("the summary must name {label}: {text}"));
            nodes[at + 1].to_string()
        };
        assert_eq!(
            count_after("错误"),
            "0",
            "an Info finding is not a problem: {text}"
        );
        assert_eq!(
            count_after("提示"),
            "1",
            "an Info finding is counted where it belongs: {text}"
        );
    }

    /// The panel draws the findings, grouped.
    #[test]
    fn the_findings_are_drawn() {
        let mut ctx = Context::new(Theme::light());
        let mut target = Offscreen::new(1000.0, 700.0, 1.0).expect("an offscreen target");

        let mut view = DoctorView::new();
        view.state = Some(DoctorState {
            findings: vec![model::DoctorFinding {
                level: Level::Problem,
                check: "credential.helper".to_string(),
                message: "git resolves no helper".to_string(),
            }],
            has_problems: true,
        });
        let mut app = App {
            view,
            config_file: None,
        };
        let output = ctx.frame(&mut target, &mut app);
        assert!(output.drawn, "the panel must draw");

        let text = text_of(&ctx);
        assert!(
            text.contains("credential.helper"),
            "the check's name must be on screen: {text}"
        );
        assert!(
            text.contains("git resolves no helper"),
            "the message must be on screen: {text}"
        );
    }
}
