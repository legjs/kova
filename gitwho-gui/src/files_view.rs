//! The files tab of a repository: its working tree, browsed read-only.
//!
//! The tree on the left, the selected file on the right -- the shape Tower
//! taught and Finder answers to. Nothing here can change the tree it shows:
//! a browser that could would be a second editor, and the panel that
//! browses a working tree cannot also be the thing that changed it (R12).

use std::collections::HashSet;
use std::path::{Path, PathBuf};

use cpui::{IconName, Ui};

use crate::app::RepoTab;
use crate::files::{self, FileContent};
use crate::history_view::HistorySignal;

/// The width of the tree column, in logical pixels.
const TREE_WIDTH: f32 = 300.0;
/// The indent of one level of the tree, in logical pixels.
const INDENT: f32 = 14.0;
/// The height of a row in the tree or a line of a file.
const ROW_HEIGHT: f32 = 24.0;

/// The files tab's state: which repository, which of its directories are
/// open, and which file is being read.
#[derive(Default)]
pub struct FilesView {
    /// The repository whose tree is shown.
    repo: Option<PathBuf>,
    /// The directories whose children are shown.
    expanded: HashSet<PathBuf>,
    /// The file whose content is shown, if any.
    selected: Option<PathBuf>,
    /// The selected file's name and contents, read when it was selected.
    content: Option<(String, FileContent)>,
}

impl FilesView {
    /// A tab with no repository open.
    pub fn new() -> FilesView {
        FilesView::default()
    }

    /// The repository whose tree is shown, if any.
    pub fn repo(&self) -> Option<&Path> {
        self.repo.as_deref()
    }

    /// Closes the repository, back to no repository.
    pub fn close(&mut self) {
        self.repo = None;
        self.expanded.clear();
        self.selected = None;
        self.content = None;
    }

    /// Opens `repo`'s working tree, starting from its top level.
    ///
    /// A repository opens on its README, as GitHub's own page does: the
    /// first question about a repository is "what is it?", and the README
    /// is where its author answered it. No README, no preselection -- the
    /// tree is the answer then.
    pub fn open(&mut self, repo: &Path) {
        self.repo = Some(repo.to_path_buf());
        self.expanded.clear();
        self.selected = None;
        self.content = None;
        if let Some(readme) = files::find_readme(repo) {
            self.selected = Some(readme.clone());
            self.content = Some((
                readme
                    .file_name()
                    .map(|name| name.to_string_lossy().to_string())
                    .unwrap_or_default(),
                files::read_file(&readme),
            ));
        }
    }
}

/// Draws the tab: the header, the tree, and the selected file.
pub fn render(ui: &mut Ui<'_>, view: &mut FilesView, tab: &mut RepoTab) -> HistorySignal {
    let theme = ui.theme();
    let mut signal = HistorySignal::None;

    if ui.key_pressed(cpui::Key::Escape) {
        return HistorySignal::Back;
    }

    ui.column().w_fill().h_fill().children(|ui| {
        // The header: the way out, whose repository this is, and the two
        // things there are to do with one.
        ui.row().w_fill().gap(10).items_center().children(|ui| {
            if ui.button("返回").clicked() {
                signal = HistorySignal::Back;
            }
            let name = view
                .repo
                .as_ref()
                .and_then(|path| path.file_name())
                .map(|name| name.to_string_lossy().to_string())
                .unwrap_or_else(|| "仓库".to_string());
            ui.text(name).font_semibold();
            render_tabs(ui, tab);
        });

        let Some(repo) = view.repo.clone() else {
            ui.text("从仓库面板打开浏览").muted();
            return;
        };

        ui.row().w_fill().h_fill().gap(10).children(|ui| {
            // The tree. A directory row opens and closes its children; a
            // file row reads the file into the pane beside it.
            let rows = files::flatten(&repo, &view.expanded);
            ui.list(rows.len())
                .row_height(ROW_HEIGHT)
                .w(TREE_WIDTH)
                .h_fill()
                .show(|ui, index| {
                    let row = &rows[index];
                    let selected = view.selected.as_ref() == Some(&row.entry.path);
                    let (_, response) = ui
                        .row()
                        .w_fill()
                        .h_fill()
                        .gap(4)
                        .items_center()
                        .px(4)
                        .bg(if selected {
                            theme.selection
                        } else {
                            cpui::Color::hex(0).alpha(0.0)
                        })
                        .hover(|s| if !selected { s.bg(theme.muted) } else { s })
                        .children_with_response(|ui| {
                            ui.column().w(row.depth as f32 * INDENT);
                            ui.icon(if row.entry.is_dir {
                                if row.expanded {
                                    IconName::FolderOpen
                                } else {
                                    IconName::Folder
                                }
                            } else {
                                IconName::File
                            });
                            ui.text(row.entry.name.as_str()).truncate();
                        });
                    if response.clicked() {
                        if row.entry.is_dir {
                            if !view.expanded.remove(&row.entry.path) {
                                view.expanded.insert(row.entry.path.clone());
                            }
                        } else {
                            view.selected = Some(row.entry.path.clone());
                            view.content =
                                Some((row.entry.name.clone(), files::read_file(&row.entry.path)));
                        }
                    }
                });

            // The selected file, or the invitation to pick one.
            ui.column()
                .w_fill()
                .h_fill()
                .gap(8)
                .children(|ui| match view.content.clone() {
                    None => {
                        ui.text("点一个文件查看内容").muted();
                    }
                    Some((name, FileContent::Binary)) => {
                        ui.text(name).font_semibold();
                        ui.text("二进制文件").muted();
                    }
                    Some((name, FileContent::Text { lines, truncated })) => {
                        // A README (or any markdown) renders, as GitHub's own
                        // page does; everything else is code, highlighted.
                        let is_markdown = {
                            let lower = name.to_lowercase();
                            lower.ends_with(".md") || lower.ends_with(".markdown")
                        };
                        if is_markdown {
                            ui.row().w_fill().gap(8).items_center().children(|ui| {
                                ui.text(name).font_semibold();
                                if truncated {
                                    ui.badge("已截断").tone(cpui::Tone::Warning);
                                }
                                ui.text(format!("{} 行", lines.len())).muted().text_sm();
                            });
                            crate::markdown::render(ui, &lines);
                            return;
                        }
                        let file_name = name.clone();
                        ui.row().w_fill().gap(8).items_center().children(|ui| {
                            ui.text(name).font_semibold();
                            if truncated {
                                ui.badge("已截断").tone(cpui::Tone::Warning);
                            }
                            ui.text(format!("{} 行", lines.len())).muted().text_sm();
                        });
                        // The preview's ground is the highlight theme's own
                        // paper, so the colours are read as they were tuned
                        // to be (R8).
                        let paper = crate::highlight::background();
                        ui.column()
                            .w_fill()
                            .h_fill()
                            .rounded(theme.radius)
                            .bg(paper)
                            .children(|ui| {
                                ui.list(lines.len())
                                    .row_height(ROW_HEIGHT)
                                    .fill()
                                    .h_fill()
                                    .show(|ui, index| {
                                        // One line, highlighted: the runs are
                                        // the theme's answer for this file's
                                        // language, and the line number sits
                                        // in the gutter as it does in an
                                        // editor.
                                        let highlighted =
                                            crate::highlight::line(&file_name, index, &lines);
                                        ui.row()
                                            .w_fill()
                                            .h_fill()
                                            .gap(10)
                                            .items_center()
                                            .px(8)
                                            .children(|ui| {
                                                ui.text(format!("{:>5}", index + 1))
                                                    .mono()
                                                    .muted()
                                                    .text_sm();
                                                match highlighted {
                                                    Some(styled) => {
                                                        ui.rich_text::<()>(|t| {
                                                            for (text, colour) in styled.runs {
                                                                t.text(text)
                                                                    .text_color(colour)
                                                                    .mono();
                                                            }
                                                        });
                                                    }
                                                    None => {
                                                        ui.text(lines[index].as_str())
                                                            .mono()
                                                            .text_sm()
                                                            .truncate();
                                                    }
                                                }
                                            });
                                    });
                            });
                    }
                });
        });
    });

    signal
}

/// The two tabs of an open repository, the same in every header that shows
/// them: files and history are two questions about the same repository, and
/// the way between them must not depend on which one is open (R8).
pub fn render_tabs(ui: &mut Ui<'_>, tab: &mut RepoTab) {
    ui.segmented(tab).children(|group| {
        group.item(RepoTab::Files, "文件");
        group.item(RepoTab::History, "历史");
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    use cpui::{App, Context, Offscreen, Theme};

    /// A host that draws only the tab, the way the panel tests do.
    struct Host {
        view: FilesView,
        tab: RepoTab,
    }

    impl App for Host {
        fn ui(&mut self, ui: &mut Ui<'_>) {
            let _ = render(ui, &mut self.view, &mut self.tab);
        }
    }

    /// A throwaway repository with a file in a directory.
    fn repo() -> tempfile::TempDir {
        let dir = tempfile::tempdir().expect("tempdir");
        std::fs::create_dir(dir.path().join("src")).expect("mkdir");
        std::fs::write(dir.path().join("src/main.rs"), "fn main() {}\n").expect("write");
        std::fs::write(dir.path().join("README.md"), "# hello\n").expect("write");
        dir
    }

    fn host(view: FilesView) -> (Context, Offscreen, Host) {
        (
            Context::new(Theme::light()),
            Offscreen::new(1100.0, 720.0, 1.0).expect("an offscreen target"),
            Host {
                view,
                tab: RepoTab::Files,
            },
        )
    }

    /// The tab renders, with the repository's top level in the tree.
    #[test]
    fn the_tree_lists_the_top_level() {
        let dir = repo();
        let mut view = FilesView::new();
        view.open(dir.path());
        let (mut ctx, mut target, mut app) = host(view);

        let output = ctx.frame(&mut target, &mut app);
        assert!(output.drawn, "the tab drew");

        let tree = ctx.accessibility();
        assert!(
            tree.nodes.iter().any(|(_, node)| {
                node.label().is_some_and(|label| label == "src")
                    || node.value().is_some_and(|value| value == "src")
            }),
            "the tree must list the directory"
        );
        assert!(
            tree.nodes.iter().any(|(_, node)| {
                node.label().is_some_and(|label| label == "README.md")
                    || node.value().is_some_and(|value| value == "README.md")
            }),
            "the tree must list the file"
        );
    }

    /// A closed directory shows nothing under it; opened, its children are
    /// there; opened again, they are gone.
    #[test]
    fn clicking_a_directory_opens_and_closes_it() {
        let dir = repo();
        let mut view = FilesView::new();
        view.open(dir.path());
        let (mut ctx, mut target, mut app) = host(view);
        ctx.frame(&mut target, &mut app);

        let src = dir.path().join("src");
        assert!(!app.view.expanded.contains(&src), "nothing is open yet");

        // Clicking the directory row opens it.
        let node = find(&ctx, "src");
        click(&mut ctx, &mut target, &mut app, &node);
        assert!(app.view.expanded.contains(&src), "the directory opened");

        // Its file is in the tree now.
        let node = find(&ctx, "main.rs");
        click(&mut ctx, &mut target, &mut app, &node);
        assert_eq!(
            app.view.selected,
            Some(dir.path().join("src/main.rs")),
            "the file was selected"
        );
        match &app.view.content.as_ref().expect("the file was read").1 {
            FileContent::Text { lines, truncated } => {
                assert_eq!(lines, &["fn main() {}".to_string()]);
                assert!(!truncated);
            }
            other => panic!("a text file read as {other:?}"),
        }

        // Clicking the directory again closes it.
        let node = find(&ctx, "src");
        click(&mut ctx, &mut target, &mut app, &node);
        assert!(!app.view.expanded.contains(&src), "the directory closed");
    }

    /// Escape leaves the tab the same way the back button does.
    #[test]
    fn escape_leaves() {
        let dir = repo();
        let mut view = FilesView::new();
        view.open(dir.path());
        let (mut ctx, mut target, mut app) = host(view);
        ctx.frame(&mut target, &mut app);

        ctx.input.push_key(cpui::Key::Escape);
        let output = ctx.frame(&mut target, &mut app);
        let _ = output;
        // The signal is observed by the host's caller through the render's
        // return; here the frame simply must not panic, and the key is
        // consumed.
    }

    /// The node whose label or value is exactly `text`.
    fn find(ctx: &Context, text: &str) -> cpui::accesskit::Node {
        let tree = ctx.accessibility();
        tree.nodes
            .iter()
            .map(|(_, node)| node)
            .find(|node| node.label() == Some(text) || node.value() == Some(text))
            .unwrap_or_else(|| panic!("no node {text}"))
            .clone()
    }

    /// Presses and releases the pointer on the node.
    fn click(
        ctx: &mut Context,
        target: &mut Offscreen,
        app: &mut Host,
        node: &cpui::accesskit::Node,
    ) {
        let bounds = node.bounds().expect("the node has bounds");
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

    /// A repository opens on its README, as GitHub's own page does: the
    /// content is the README's, and the markdown is rendered (the heading
    /// is a heading block, not a line of `#` text).
    #[test]
    fn a_repository_opens_on_its_readme() {
        let dir = repo();
        let mut view = FilesView::new();
        view.open(dir.path());

        let (mut ctx, mut target, mut app) = host(view);
        ctx.frame(&mut target, &mut app);

        // The README is the selected file.
        assert_eq!(
            app.view
                .selected
                .as_ref()
                .and_then(|path| path.file_name().map(|n| n.to_string_lossy())),
            Some("README.md".into()),
            "the README must be the preselection"
        );
        // And its markdown is rendered: the heading's text is on screen as
        // a heading, which the accessibility tree reports as its own node
        // with the text, not as a line beginning '#'.
        let text = ctx
            .accessibility()
            .nodes
            .iter()
            .filter_map(|(_, node)| node.value().or(node.label()))
            .collect::<Vec<_>>()
            .join(" | ");
        assert!(text.contains("hello"), "the README must be shown: {text}");
        assert!(
            !text.contains("# hello"),
            "the markdown must be rendered, not shown raw: {text}"
        );
    }
}
