//! The doctor panel: what the library's read-only check found.
//!
//! The panel shows the findings grouped by severity, worst news first, and a
//! status bar that says at a glance whether anything is wrong. It changes
//! nothing: the doctor only describes, and the panel describes what it
//! describes (R12).
//!
//! The check itself belongs to the library. This panel gathers the findings,
//! groups them and colours them; it does not decide what a finding means.

use std::path::Path;

use cpui::{Color, Theme, Ui};
use kova::doctor::Level;

use crate::model::{self, DoctorState};
use crate::widgets;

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
        }
    }

    /// Run the check against the config at `config_file`.
    ///
    /// The config path is an argument so the panel can be pointed at a
    /// fixture: a test that ran against the user's own `accounts.toml` would
    /// be a test of the user's machine (R8).
    pub fn run(&mut self, config_file: Option<&Path>) {
        let Some(config_file) = config_file else {
            self.error = Some(crate::i18n::t("没有可用的账号配置文件").to_string());
            return;
        };
        self.state = Some(model::run_doctor_at(config_file, None));
        self.error = None;
    }
}

/// Draw the panel.
pub fn render(ui: &mut Ui<'_>, view: &mut DoctorView, _config_file: Option<&Path>) {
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
                "本面板只报告问题，不修改接线 · 保存账号时接线会自动应用 · 全流程非零退出，可进 CI",
            ),
        );
    });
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
                crate::i18n::t("不修改任何接线 · 有问题只报告，不修复"),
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
            text.contains("本面板只报告问题"),
            "the read-only note must be the panel's last line: {text}"
        );
    }

    /// A run against a config that cannot be read says so.
    #[test]
    fn a_run_that_cannot_happen_says_so() {
        let mut view = DoctorView::new();
        view.run(None);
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
        view.run(Some(&path));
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
