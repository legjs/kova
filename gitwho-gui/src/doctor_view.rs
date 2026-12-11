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
use gitwho::doctor::Level;

use crate::model::{self, DoctorState};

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
            self.error = Some("没有可用的账号配置文件".to_string());
            return;
        };
        self.state = Some(model::run_doctor_at(config_file, None));
        self.error = None;
    }
}

/// Draw the panel.
pub fn render(ui: &mut Ui<'_>, view: &mut DoctorView, config_file: Option<&Path>) {
    let theme = ui.theme();
    ui.column().w_fill().h_fill().gap(14).children(|ui| {
        // The bar across the top, so the panel reads as the same kind of
        // thing as the others (R8).
        ui.row().w_fill().gap(10).items_center().children(|ui| {
            ui.icon(cpui::IconName::Heart);
            ui.text("诊断").font_semibold();
            ui.text("检查接线是否一致").muted().text_sm();
        });

        // The run button, and the error of a run that could not happen.
        ui.row().w_fill().gap(8).items_center().children(|ui| {
            if ui
                .button("运行诊断")
                .icon(cpui::IconName::Heart)
                .primary()
                .clicked()
            {
                view.run(config_file);
            }
            if let Some(error) = &view.error {
                ui.alert(error.clone()).danger();
            }
        });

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
                    ui.text("点「运行诊断」检查账号配置和 git 接线是否一致。")
                        .muted();
                });
            return;
        }

        // The status bar: what the run found, at a glance.
        if let Some(state) = &view.state {
            render_status_bar(ui, state);
        }

        // The findings, worst news first.
        if let Some(state) = &view.state {
            for level in model::LEVELS {
                let findings: Vec<&model::DoctorFinding> =
                    state.findings.iter().filter(|f| f.level == level).collect();
                if findings.is_empty() {
                    continue;
                }
                let open = match level {
                    Level::Problem => &mut view.problem_open,
                    Level::Warn => &mut view.warn_open,
                    Level::Ok => &mut view.ok_open,
                };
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
                    // The severity's dot: a filled circle, drawn as a
                    // rounded square with a full radius.
                    ui.canvas(8.0, 8.0).pointer_events_none().paint(|p| {
                        p.rounded(cpui::Rect::new(0.0, 0.0, 8.0, 8.0), 4.0, colour);
                    });
                });
                ui.collapsible("　").open(open).children(|ui| {
                    for finding in findings {
                        render_finding(ui, finding, &theme);
                    }
                });
            }
        }
    });
}

/// The bar that says what the run found.
fn render_status_bar(ui: &mut Ui<'_>, state: &DoctorState) {
    let problems = state
        .findings
        .iter()
        .filter(|f| f.level == Level::Problem)
        .count();
    let warnings = state
        .findings
        .iter()
        .filter(|f| f.level == Level::Warn)
        .count();

    let (text, tone) = if problems > 0 {
        (format!("{problems} 个问题"), cpui::Tone::Danger)
    } else if warnings > 0 {
        (format!("{warnings} 个警告"), cpui::Tone::Warning)
    } else {
        ("全部检查通过".to_string(), cpui::Tone::Success)
    };

    // The bar is a badge, so the framework tints the severity's colour into
    // the background and picks a text colour that can be read on it. A bar
    // painted with the full-strength colour and the ordinary foreground was
    // measured at 1.95:1 in the dark theme -- below the floor for readable
    // text, on the one bar a user most needs to read (R8).
    ui.badge(text).tone(tone);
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
        for theme in [Theme::light(), Theme::dark()] {
            let ok = level_color(Level::Ok, &theme);
            let warn = level_color(Level::Warn, &theme);
            let problem = level_color(Level::Problem, &theme);
            assert_ne!(ok, warn, "正常 and 警告 must look different");
            assert_ne!(warn, problem, "警告 and 问题 must look different");
            assert_ne!(ok, problem, "正常 and 问题 must look different");
        }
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
            [Level::Problem, Level::Warn, Level::Ok],
            "the worst news comes first"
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
        assert!(
            text.contains("1 个问题"),
            "the bar must count the problems: {text}"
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
