//! The read-only history panel: virtual graph rows and a selected commit.

// `loaded()` and `open_error()` exist for the app's tests, so a non-test
// build sees them as dead code.
#![allow(dead_code)]

use std::path::{Path as RepoPath, PathBuf};

use cpui::{Color, FillRule, Key, LineCap, Path, StrokeStyle, Ui};

use crate::history::{self, CommitDetail, DiffKind, History, MAX_COMMITS};

const LANE_W: f32 = 14.0;
const ROW_H: f32 = 26.0;
const MAX_LANES: usize = 18;
use crate::theme::LANE_PALETTE;

const PALETTE: [u32; 8] = LANE_PALETTE;

/// The navigation requested by this frame.
pub enum HistorySignal {
    None,
    Back,
}

/// Repository data and interaction state, retained between frames.
#[derive(Default)]
pub struct HistoryView {
    repo: Option<PathBuf>,
    history: Option<History>,
    error: Option<String>,
    selected: Option<usize>,
    detail_selection: Option<usize>,
    detail: Option<CommitDetail>,
    jump: Option<usize>,
    /// The query used to jump between matching commits on submission.
    query: String,
}

impl HistoryView {
    /// The loaded history, when a repository is open and its `git log`
    /// succeeded. The app's tests look at it rather than at pixels.
    pub fn loaded(&self) -> Option<&History> {
        self.history.as_ref()
    }

    /// The open failure, when `open` was refused. A view with an error has
    /// no history and shows the message instead.
    pub fn open_error(&self) -> Option<&str> {
        self.error.as_deref()
    }

    /// Whether `repo` is the repository already open -- loaded or failed
    /// alike, so a failed load is not retried every frame.
    pub fn is_open_for(&self, repo: &RepoPath) -> bool {
        self.repo.as_deref() == Some(repo)
    }

    /// Moves the selection by `step` rows, wrapping at the ends, and asks
    /// the list to scroll it into view. The detail pane follows the
    /// selection, so the keyboard walks the whole view.
    pub fn move_selection(&mut self, step: isize) {
        let Some(history) = &self.history else {
            return;
        };
        let count = history.commits.len();
        if count == 0 {
            return;
        }
        let next = match self.selected {
            Some(row) => (row as isize + step).rem_euclid(count as isize) as usize,
            None if step > 0 => 0,
            None => count - 1,
        };
        self.selected = Some(next);
        self.jump = Some(next);
    }

    /// A panel with no repository open.
    pub fn new() -> Self {
        Self::default()
    }

    /// Load a repository once, clearing state belonging to the previous one.
    pub fn open(&mut self, repo: &RepoPath) {
        self.repo = Some(repo.to_path_buf());
        self.selected = None;
        self.detail_selection = None;
        self.detail = None;
        self.jump = None;
        self.query.clear();
        self.error = None;
        self.history = match history::load(repo, MAX_COMMITS) {
            Ok(history) => Some(history),
            Err(error) => {
                self.error = Some(error.to_string());
                None
            }
        };
    }
}

/// Find the first case-insensitive subject, author or hash-prefix match from
/// `from` (inclusive), wrapping to row zero. Empty queries never match.
pub fn find_next(query: &str, from: usize, history: &History) -> Option<usize> {
    if query.is_empty() {
        return None;
    }
    let query = query.to_lowercase();
    let start = from.min(history.commits.len());
    (start..history.commits.len()).chain(0..start).find(|&row| {
        let commit = &history.commits[row];
        commit.subject.to_lowercase().contains(&query)
            || commit.author.to_lowercase().contains(&query)
            || commit.hash.to_lowercase().starts_with(&query)
    })
}

/// Draw the header, virtual graph list and cached read-only commit details.
pub fn render(
    ui: &mut Ui<'_>,
    view: &mut HistoryView,
    tab: &mut crate::app::RepoTab,
    inspector: &mut crate::inspector::Inspector,
) -> HistorySignal {
    let theme = ui.theme();
    let mut signal = HistorySignal::None;

    let (_, pane) = ui.column().w_fill().h_fill().children_with_response(|ui| {
        ui.row()
            .w_fill()
            .gap(8)
            .items_center()
            .px(12)
            .py(8)
            .bg(theme.surface)
            .border(1.0, theme.border)
            .children(|ui| {
                if ui.button("返回").clicked() {
                    signal = HistorySignal::Back;
                }
                crate::files_view::render_tabs(ui, tab);
                if let Some(repo) = &view.repo {
                    let name = repo.file_name().unwrap_or(repo.as_os_str());
                    ui.text(name.to_string_lossy()).font_medium();
                }
                if let Some(history) = &view.history {
                    ui.text(format!("{} 提交", history.commits.len()))
                        .muted()
                        .text_sm();
                    if history.truncated {
                        let mut max = MAX_COMMITS.to_string();
                        let mut i = max.len();
                        while i > 3 {
                            i -= 3;
                            max.insert(i, ',');
                        }
                        ui.text(format!("已截断，仅显示最近 {max} 个提交"))
                            .text_sm()
                            .text_color(theme.warning);
                    }
                }
                let search = ui
                    .text_input(&mut view.query)
                    .placeholder("搜索提交、作者或哈希，回车跳到下一个")
                    .w_fill()
                    .response();
                let search_focused = search.focused();
                let submitted = search.submitted();
                if submitted {
                    if let Some(row) = view.history.as_ref().and_then(|history| {
                        find_next(&view.query, view.selected.map_or(0, |row| row + 1), history)
                    }) {
                        view.selected = Some(row);
                        view.jump = Some(row);
                    }
                }

                // The keys a macOS hand reaches for on a list: the arrows
                // walk it, and Escape leaves by the same door it entered.
                // The arrows yield to the search field -- a caret that jumps
                // rows while someone is typing is a caret that lies.
                if ui.key_pressed(Key::Escape) {
                    signal = HistorySignal::Back;
                } else if !search_focused && (ui.key_pressed(Key::Up) || ui.key_pressed(Key::Down))
                {
                    view.move_selection(if ui.key_pressed(Key::Down) { 1 } else { -1 });
                }
            });

        if view.repo.is_none() {
            ui.text("从仓库面板打开历史").muted();
            return;
        }
        if let Some(error) = &view.error {
            ui.alert(error).danger();
            return;
        }
        let Some(history) = &view.history else {
            ui.text("尚未加载提交历史").muted();
            return;
        };
        if history.commits.is_empty() {
            ui.text("空仓库，没有提交").muted();
            return;
        }

        ui.row().w_fill().h_fill().children(|ui| {
            let list = ui
                .list(history.commits.len())
                .row_height(ROW_H)
                .fill()
                .show(|ui, row| {
                    let commit = &history.commits[row];
                    let (_, response) = ui
                        .row()
                        .w_fill()
                        .h_fill()
                        .gap(8)
                        .items_center()
                        .px(4)
                        .bg(if view.selected == Some(row) {
                            theme.selection
                        } else {
                            Color::hex(0).alpha(0.0)
                        })
                        .hover(|s| {
                            if view.selected != Some(row) {
                                s.bg(theme.muted)
                            } else {
                                s
                            }
                        })
                        .children_with_response(|ui| {
                            let width = history.lanes.min(MAX_LANES) as f32 * LANE_W + 12.0;
                            ui.canvas(width, ROW_H).paint(|p| draw_row(p, history, row));
                            for name in &commit.refs {
                                ui.badge(name);
                            }
                            ui.text(&commit.hash[..7.min(commit.hash.len())])
                                .mono()
                                .muted()
                                .text_sm();
                            ui.text(&commit.subject).truncate().w_fill();
                            ui.text(&commit.author).muted().text_sm();
                        });
                    if response.clicked() {
                        view.selected = Some(row);
                        view.jump = Some(row);
                    }
                });
            if let Some(row) = view.jump.take() {
                ui.scroll_to_row(&list, row);
            }

            if view.detail_selection != view.selected {
                view.detail = view.selected.and_then(|row| {
                    let commit = history.commits.get(row)?;
                    Some(history::show_detail(view.repo.as_deref()?, commit))
                });
                view.detail_selection = view.selected;
            }

            ui.column()
                .w(320.0)
                .h_fill()
                .gap(8)
                .px(12)
                .py(10)
                .bg(theme.surface)
                .border(1.0, theme.border)
                .children(|ui| {
                    if let Some(commit) = view.selected.and_then(|i| history.commits.get(i)) {
                        ui.text("提交").font_medium();
                        ui.text(&commit.subject);
                        ui.text(&commit.hash).mono().muted().text_sm();
                        ui.text(format!("{} · {}", commit.author, commit.date))
                            .muted()
                            .text_sm();
                        for name in &commit.refs {
                            ui.badge(name);
                        }
                        if let Some(detail) = &view.detail {
                            if detail.merge {
                                ui.text("合并提交：不显示 diff").muted().text_sm();
                                return;
                            }
                            ui.text("改动文件").font_medium();
                            ui.list(detail.files.len())
                                .row_height(22.0)
                                .h(detail.files.len().min(6) as f32 * 22.0)
                                .show(|ui, row| {
                                    let (status, path) = &detail.files[row];
                                    let text =
                                        ui.text(format!("{status}  {path}")).mono().text_sm();
                                    match status {
                                        'A' => {
                                            text.text_color(theme.success);
                                        }
                                        'D' => {
                                            text.text_color(theme.danger);
                                        }
                                        _ => {}
                                    }
                                });
                            ui.text("只读 diff").font_medium();
                            ui.list(detail.diff.len())
                                .estimated_row_height(20.0)
                                .fill()
                                .show(|ui, row| {
                                    let line = &detail.diff[row];
                                    let text = ui.text(&line.text).mono().text_sm().w_fill();
                                    match line.kind {
                                        DiffKind::Add => {
                                            text.text_color(theme.success);
                                        }
                                        DiffKind::Del => {
                                            text.text_color(theme.danger);
                                        }
                                        _ => {}
                                    }
                                });
                        }
                    } else {
                        ui.text("点一行选中一个提交").muted();
                    }
                });
        });
    });
    inspector.add("仓库历史区", "提交历史", pane.rect());
    signal
}

fn lane_color(lane: usize) -> Color {
    Color::hex(PALETTE[lane % PALETTE.len()])
}

/// Draw straight, incoming and outgoing edges before the commit's dot.
fn draw_row(p: &mut cpui::Painter<'_>, history: &History, row: usize) {
    let layout = &history.rows[row];
    let h = ROW_H;
    let x = |lane: usize| 6.0 + lane.min(MAX_LANES - 1) as f32 * LANE_W + LANE_W / 2.0;

    for &(from, to) in &layout.edges {
        let color = lane_color(from);
        let (x1, x2) = (x(from), x(to));
        if from == to {
            let top = if from == layout.lane { h * 0.5 } else { 0.0 };
            p.line((x1, top), (x1, h), 2.0, color);
        } else if to == layout.lane {
            let mut path = Path::new();
            path.move_to(x1, 0.0)
                .quad_to((x1 + x2) / 2.0, h * 0.25, x2, h * 0.5);
            p.stroke_path(&path, StrokeStyle::new(2.0).cap(LineCap::Round), color);
        } else {
            let mut path = Path::new();
            path.move_to(x1, h * 0.5)
                .quad_to((x1 + x2) / 2.0, h * 0.75, x2, h);
            p.stroke_path(&path, StrokeStyle::new(2.0).cap(LineCap::Round), color);
        }
    }

    // Layout edges describe outgoing lanes; roots still need their incoming half.
    let enters_lane = row.checked_sub(1).is_some_and(|previous| {
        let previous = &history.rows[previous];
        previous
            .edges
            .iter()
            .any(|&(from, to)| to == layout.lane && (from == to || from == previous.lane))
    });
    if enters_lane {
        let lane_x = x(layout.lane);
        p.line(
            (lane_x, 0.0),
            (lane_x, h * 0.5),
            2.0,
            lane_color(layout.lane),
        );
    }

    let mut dot = Path::new();
    dot.arc((x(layout.lane), h * 0.5), 4.5, 0.0, std::f32::consts::TAU);
    p.fill_path(&dot, FillRule::NonZero, lane_color(layout.lane));
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::history::{self, Commit};
    use cpui::accesskit::{Node, Role};
    use cpui::{Context, Offscreen, Theme, Ui};
    use std::path::{Path, PathBuf};

    struct App {
        view: HistoryView,
        tab: crate::app::RepoTab,
        signal: HistorySignal,
        inspector: crate::inspector::Inspector,
    }

    impl cpui::App for App {
        fn ui(&mut self, ui: &mut Ui<'_>) {
            // CPUI rebuilds until stable; retain an event from an earlier pass.
            if let HistorySignal::Back =
                render(ui, &mut self.view, &mut self.tab, &mut self.inspector)
            {
                self.signal = HistorySignal::Back;
            }
        }
    }

    fn offscreen(view: HistoryView) -> (Context, Offscreen, App) {
        (
            Context::new(Theme::light()),
            Offscreen::new(1100.0, 720.0, 1.0).expect("an offscreen target"),
            App {
                tab: crate::app::RepoTab::History,
                view,
                signal: HistorySignal::None,
                inspector: crate::inspector::Inspector::new(),
            },
        )
    }

    fn commit(hash: &str, parents: &[&str], subject: &str) -> Commit {
        Commit {
            hash: hash.into(),
            parents: parents.iter().map(|p| (*p).into()).collect(),
            author: "acme-author".into(),
            date: "2026-12-11T12:00:00+08:00".into(),
            subject: subject.into(),
            refs: vec!["main".into(), "v1.0".into()],
        }
    }

    fn populated_view() -> HistoryView {
        let mut view = HistoryView::new();
        view.repo = Some(PathBuf::from("/example/acme-repo"));
        // The four rows exercise straight, outgoing and incoming edges.
        view.history = Some(history::layout(vec![
            commit("abcdef0123456789", &["A", "B"], "合并分支 🦀"),
            commit("A", &["P"], "主线提交"),
            commit("B", &["P"], "侧支提交"),
            commit("P", &[], "初始提交"),
        ]));
        view
    }

    #[test]
    fn find_next_matches_subject_author_and_hash_prefix() {
        let mut author_match = commit("22222222", &[], "另一个提交");
        author_match.author = "acme-Élodie".into();
        let history = history::layout(vec![
            commit("11111111", &[], "修复 ÉTUDE 提交 🦀"),
            author_match,
            commit("aBcDef0123456789", &[], "最后一个提交"),
        ]);

        assert_eq!(find_next("étude", 0, &history), Some(0));
        assert_eq!(find_next("ÉtUdE", 1, &history), Some(0));
        assert_eq!(find_next("ÉLODIE", 0, &history), Some(1));
        assert_eq!(find_next("élodie", 2, &history), Some(1));
        assert_eq!(find_next("ABCd", 0, &history), Some(2));
        assert_eq!(find_next("abcd", 3, &history), Some(2));
        assert_eq!(find_next("提交", 0, &history), Some(0));
        assert_eq!(find_next("提交", 1, &history), Some(1));
        assert_eq!(find_next("提交", 2, &history), Some(2));
        assert_eq!(find_next("提交", 3, &history), Some(0));
        assert_eq!(find_next("bcdef", 0, &history), None);
        assert_eq!(find_next("无匹配", 1, &history), None);
        assert_eq!(find_next("提交", 0, &history::layout(vec![])), None);
    }

    /// The arrows walk the list end to end and wrap; from nothing, Down
    /// enters at the top and Up at the bottom. The jump is consumed by the
    /// next frame, so the selection stays where it landed.
    #[test]
    fn move_selection_walks_and_wraps() {
        let mut view = HistoryView::new();
        view.history = Some(history::layout(vec![
            commit("1", &[], "之一"),
            commit("2", &[], "之二"),
            commit("3", &[], "之三"),
        ]));

        view.move_selection(1);
        assert_eq!(view.selected, Some(0), "Down enters at the top");
        view.move_selection(1);
        view.move_selection(1);
        assert_eq!(view.selected, Some(2));

        view.move_selection(1);
        assert_eq!(view.selected, Some(0), "Down wraps past the end");

        view.move_selection(-1);
        assert_eq!(view.selected, Some(2), "Up wraps back to the end");

        view.move_selection(-4);
        view.move_selection(-1);
        assert_eq!(view.selected, Some(0), "Up wraps past the top");
    }

    #[test]
    fn empty_query_does_not_move() {
        let view = populated_view();
        let history = view.history.as_ref().unwrap();
        assert_eq!(find_next("", 0, history), None);
        assert_eq!(find_next("", 2, history), None);
        assert_eq!(find_next("", 0, &history::layout(vec![])), None);
    }

    #[test]
    fn submitting_search_jumps_to_the_next_match_and_updates_details() {
        let mut view = populated_view();
        view.query = "提交".into();
        let (mut ctx, mut target, mut app) = offscreen(view);
        ctx.frame(&mut target, &mut app);
        let search = find(&ctx, Role::TextInput, "提交");
        press(&mut ctx, &mut target, &mut app, search);
        assert_eq!(app.view.selected, None, "typing must not select a match");

        for expected in [1, 2, 3, 1] {
            ctx.input.push_key(cpui::Key::Enter);
            ctx.frame(&mut target, &mut app);
            assert_eq!(app.view.selected, Some(expected));
            assert_eq!(app.view.detail_selection, Some(expected));
            assert!(app.view.jump.is_none(), "the scroll must be consumed");
        }

        for query in ["无匹配", ""] {
            app.view.query = query.into();
            ctx.frame(&mut target, &mut app);
            ctx.input.push_key(cpui::Key::Enter);
            ctx.frame(&mut target, &mut app);
            assert_eq!(app.view.selected, Some(1));
            assert_eq!(app.view.detail_selection, Some(1));
            assert!(app.view.jump.is_none());
        }
    }

    fn has_text(ctx: &Context, text: &str) -> bool {
        ctx.accessibility().nodes.iter().any(|(_, node)| {
            node.label().is_some_and(|s| s.contains(text))
                || node.value().is_some_and(|s| s.contains(text))
        })
    }

    fn find(ctx: &Context, role: Role, text: &str) -> Node {
        ctx.accessibility()
            .nodes
            .iter()
            .map(|(_, node)| node)
            .find(|node| {
                node.role() == role && (node.label() == Some(text) || node.value() == Some(text))
            })
            .unwrap_or_else(|| panic!("no {role:?} {text}"))
            .clone()
    }

    fn press(ctx: &mut Context, target: &mut Offscreen, app: &mut App, node: Node) {
        let bounds = node.bounds().expect("the node has bounds");
        ctx.input.pointer = Some((
            (bounds.x0 + bounds.x1) as f32 / 2.0,
            (bounds.y0 + bounds.y1) as f32 / 2.0,
        ));
        (ctx.input.pressed, ctx.input.down) = (true, true);
        ctx.frame(target, app);
        (ctx.input.released, ctx.input.down) = (true, false);
        ctx.frame(target, app);
    }

    fn git(repo: &Path, args: &[&str]) {
        let output = std::process::Command::new("git")
            .arg("-C")
            .arg(repo)
            .args(args)
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .env("GIT_CONFIG_SYSTEM", "/dev/null")
            .env("GIT_AUTHOR_NAME", "acme-author")
            .env("GIT_AUTHOR_EMAIL", "acme-author@example.com")
            .env("GIT_COMMITTER_NAME", "acme-author")
            .env("GIT_COMMITTER_EMAIL", "acme-author@example.com")
            .output()
            .expect("run git");
        assert!(
            output.status.success(),
            "git {args:?}: {}",
            String::from_utf8_lossy(&output.stderr)
        );
    }

    fn graph_pixels(history: History) -> Vec<u32> {
        struct Graph(History);
        impl cpui::App for Graph {
            fn ui(&mut self, ui: &mut Ui<'_>) {
                ui.column().gap(0).children(|ui| {
                    for row in 0..self.0.commits.len() {
                        ui.canvas(40.0, ROW_H).paint(|p| draw_row(p, &self.0, row));
                    }
                });
            }
        }
        let mut ctx = Context::new(Theme::light());
        let mut target = Offscreen::new(40.0, ROW_H * history.commits.len() as f32, 1.0)
            .expect("an offscreen graph");
        assert!(ctx.frame(&mut target, &mut Graph(history)).drawn);
        target.snapshot().pixels.clone()
    }

    #[test]
    fn a_root_keeps_the_incoming_half_of_its_lane() {
        let pixels = graph_pixels(history::layout(vec![
            commit("A", &["P"], "子提交"),
            commit("P", &[], "根提交"),
        ]));
        assert_eq!(pixels[29 * 40 + 13] & 0xffffff, PALETTE[0]);
        assert_ne!(pixels[48 * 40 + 13] & 0xffffff, PALETTE[0]);
    }

    #[test]
    fn a_head_has_no_lane_above_its_dot() {
        let pixels = graph_pixels(history::layout(vec![
            commit("A", &["P"], "子提交"),
            commit("P", &[], "根提交"),
        ]));
        assert_ne!(pixels[3 * 40 + 13] & 0xffffff, PALETTE[0]);
        assert_eq!(pixels[22 * 40 + 13] & 0xffffff, PALETTE[0]);
    }

    #[test]
    fn unrelated_roots_do_not_gain_a_connection() {
        let pixels = graph_pixels(history::layout(vec![
            commit("A", &[], "独立提交"),
            commit("B", &[], "另一个独立提交"),
        ]));
        assert_ne!(pixels[29 * 40 + 13] & 0xffffff, PALETTE[0]);
        assert_eq!(pixels[39 * 40 + 13] & 0xffffff, PALETTE[0]);
    }

    #[test]
    fn an_open_repository_renders_offscreen() {
        let dir = tempfile::tempdir().expect("tempdir");
        git(dir.path(), &["init", "-q", "-b", "main"]);
        git(
            dir.path(),
            &[
                "-c",
                "commit.gpgsign=false",
                "commit",
                "-q",
                "--allow-empty",
                "-m",
                "初始提交 🦀",
            ],
        );
        let mut view = HistoryView::new();
        view.open(dir.path());
        assert!(view.error.is_none());
        assert_eq!(
            view.history.as_ref().expect("loaded history").commits.len(),
            1
        );
        let (mut ctx, mut target, mut app) = offscreen(view);
        assert!(ctx.frame(&mut target, &mut app).drawn);
        assert!(has_text(&ctx, "1 提交"));
        assert!(has_text(&ctx, "初始提交 🦀"));
    }

    #[test]
    fn selecting_a_row_fills_the_detail_pane() {
        let (mut ctx, mut target, mut app) = offscreen(populated_view());
        assert!(ctx.frame(&mut target, &mut app).drawn);
        assert!(app.view.selected.is_none());
        assert!(has_text(&ctx, "点一行选中一个提交"));
        app.view.selected = Some(0);
        assert!(ctx.frame(&mut target, &mut app).drawn);
        assert!(!has_text(&ctx, "点一行选中一个提交"));
        assert!(has_text(&ctx, "提交"));
        assert!(has_text(&ctx, "合并分支 🦀"));
        assert!(has_text(&ctx, "abcdef0123456789"));
        assert!(has_text(&ctx, "acme-author"));
        assert!(has_text(&ctx, "2026-12-11T12:00:00+08:00"));
        assert!(has_text(&ctx, "v1.0"));
    }

    #[test]
    fn a_failed_repository_shows_the_error() {
        let dir = tempfile::tempdir().expect("tempdir");
        let mut view = populated_view();
        view.selected = Some(2);
        view.jump = Some(2);
        view.query = "旧搜索".into();
        view.open(dir.path());
        assert!(view.history.is_none());
        assert!(view.selected.is_none());
        assert!(view.jump.is_none());
        assert!(view.query.is_empty());
        assert_eq!(view.repo.as_deref(), Some(dir.path()));
        assert!(view
            .error
            .as_deref()
            .is_some_and(|s| s.contains("不是 Git 仓库")));
        let (mut ctx, mut target, mut app) = offscreen(view);
        assert!(ctx.frame(&mut target, &mut app).drawn);
        assert!(has_text(&ctx, "不是 Git 仓库"));
        let back = find(&ctx, Role::Button, "返回");
        press(&mut ctx, &mut target, &mut app, back);
        assert!(matches!(app.signal, HistorySignal::Back));
    }

    #[test]
    fn the_title_bar_names_a_truncated_history() {
        let mut view = populated_view();
        view.history.as_mut().unwrap().truncated = true;
        let (mut ctx, mut target, mut app) = offscreen(view);
        assert!(ctx.frame(&mut target, &mut app).drawn);
        assert!(has_text(&ctx, "acme-repo"));
        assert!(has_text(&ctx, "4 提交"));
        assert!(has_text(&ctx, "已截断，仅显示最近 100,000 个提交"));
    }

    #[test]
    fn row_click_selects() {
        let (mut ctx, mut target, mut app) = offscreen(populated_view());
        ctx.frame(&mut target, &mut app);
        let row = find(&ctx, Role::Label, "合并分支 🦀");
        press(&mut ctx, &mut target, &mut app, row);
        assert_eq!(app.view.selected, Some(0));
        assert!(has_text(&ctx, "abcdef0123456789"));
        assert!(
            app.view.jump.is_none(),
            "the pending scroll must be consumed"
        );
        let row = find(&ctx, Role::Label, "侧支提交");
        press(&mut ctx, &mut target, &mut app, row);
        assert_eq!(app.view.selected, Some(2));
    }

    #[test]
    fn an_unopened_view_names_the_missing_repository() {
        let (mut ctx, mut target, mut app) = offscreen(HistoryView::new());
        assert!(ctx.frame(&mut target, &mut app).drawn);
        assert!(has_text(&ctx, "从仓库面板打开历史"));
    }

    #[test]
    fn opening_an_empty_repository_clears_the_previous_state() {
        let dir = tempfile::tempdir().expect("tempdir");
        git(dir.path(), &["init", "-q", "-b", "main"]);
        let mut view = populated_view();
        view.selected = Some(3);
        view.jump = Some(3);
        view.query = "旧搜索".into();
        view.error = Some("旧错误".into());
        view.open(dir.path());
        assert!(view.error.is_none());
        assert!(view.selected.is_none());
        assert!(view.jump.is_none());
        assert!(view.query.is_empty());
        let (mut ctx, mut target, mut app) = offscreen(view);
        assert!(ctx.frame(&mut target, &mut app).drawn);
        assert!(has_text(&ctx, "空仓库，没有提交"));
        assert!(!has_text(&ctx, "旧错误"));
        let back = find(&ctx, Role::Button, "返回");
        press(&mut ctx, &mut target, &mut app, back);
        assert!(matches!(app.signal, HistorySignal::Back));
    }

    #[test]
    fn the_detail_pane_renders_offscreen() {
        let dir = tempfile::tempdir().expect("tempdir");
        git(dir.path(), &["init", "-q", "-b", "main"]);
        git(dir.path(), &["config", "commit.gpgsign", "false"]);
        let long_added = format!("+new {}", "acme-change ".repeat(12));
        for content in [
            "unchanged\nold\n".to_owned(),
            format!("unchanged\n{}\n", &long_added[1..]),
        ] {
            std::fs::write(dir.path().join("f.txt"), content).expect("write fixture");
            git(dir.path(), &["add", "f.txt"]);
            git(dir.path(), &["commit", "-q", "-m", "修改文件"]);
        }
        let mut view = HistoryView::new();
        view.open(dir.path());
        let (mut ctx, mut target, mut app) = offscreen(view);
        ctx.frame(&mut target, &mut app);
        let row = find(&ctx, Role::Label, "修改文件");
        press(&mut ctx, &mut target, &mut app, row);
        assert_eq!(app.view.selected, Some(0));
        assert!(has_text(&ctx, "改动文件"));
        assert!(has_text(&ctx, "f.txt"));
        assert!(has_text(&ctx, "+new"));
        assert!(has_text(&ctx, "-old"));
        let bounds = find(&ctx, Role::Label, &long_added)
            .bounds()
            .expect("the patch line has bounds");
        assert!(
            bounds.height() > 20.0,
            "long patch lines must wrap to stay readable"
        );
        assert!(app.view.detail.as_ref().is_some_and(|d| !d.diff.is_empty()));

        // Repainting retains the cached detail even if the repository is unavailable.
        std::fs::rename(dir.path().join(".git"), dir.path().join("saved-git"))
            .expect("hide Git data");
        assert!(ctx.frame(&mut target, &mut app).drawn);
        assert!(has_text(&ctx, "+new"));

        let mut merge_view = populated_view();
        merge_view.selected = Some(0);
        let (mut ctx, mut target, mut app) = offscreen(merge_view);
        assert!(ctx.frame(&mut target, &mut app).drawn);
        assert!(has_text(&ctx, "合并提交：不显示 diff"));
        assert!(!has_text(&ctx, "改动文件"));
    }
}
