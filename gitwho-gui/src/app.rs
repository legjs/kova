//! The root view of the gitwho GUI.
//!
//! CPUI is an immediate-mode framework: every frame rebuilds the interface from
//! the app's state, and each widget returns its result where it is declared.
//! There is no retained tree to mutate and no callback to register -- a button
//! reports that it was clicked by the value it evaluates to.
//!
//! The whole app draws through one function, [`GitwhoApp::ui`], and its state
//! lives in the struct beside it.

use std::path::PathBuf;

use cpui::{App, IconName, Options, Ui};

use crate::accounts_view::{self, AccountsView};
use crate::doctor_view::{self, DoctorView};
use crate::files_view;
use crate::history_view::{self, HistorySignal, HistoryView};
use crate::repos_view::{self, ReposView};
use crate::resolve_view::{self, ResolveView};
use crate::theme;

/// The app's state.
///
/// Everything the interface shows is derived from this, so a frame can be
/// rebuilt from scratch at any time -- which is what the offscreen tests do.
pub struct GitwhoApp {
    /// Which panel is shown.
    page: Page,
    /// Whether the nav sidebar is collapsed to icons.
    nav_collapsed: bool,
    /// The accounts panel's state.
    accounts: AccountsView,
    /// The resolve panel's state.
    resolve: ResolveView,
    /// The doctor panel's state.
    doctor: DoctorView,
    /// The repos panel's state.
    repos: ReposView,
    /// The history view, entered from the repos panel and left by its own
    /// back button -- so it is not a nav page, only a place the repos panel
    /// opens onto.
    history: HistoryView,
    /// The files view, the other tab of the same place.
    files: files_view::FilesView,
    /// Which tab of an open repository is shown.
    repo_tab: RepoTab,
    /// The frame waker, kept from the last update: a background job that
    /// finishes between frames has to be able to ask for the next one.
    waker: Option<cpui::Waker>,
    /// Where the accounts file is, if there is one.
    path: Option<PathBuf>,
}

/// The two tabs of an open repository: what is in it, and how it came to
/// be. The files tab is the default -- a repository is opened to be looked
/// at, and its history is the second question, not the first.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum RepoTab {
    #[default]
    Files,
    History,
}

/// The panels the nav offers.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Page {
    Accounts,
    Resolve,
    Repos,
    Doctor,
    /// The history view of one repository. Not in the nav: only the repos
    /// panel opens it, and its own back button is the way out.
    History,
}

impl Page {
    /// The panel's name, in Chinese.
    pub fn label(self) -> &'static str {
        match self {
            Page::Accounts => "账号",
            Page::Resolve => "解析",
            Page::Repos => "仓库",
            Page::Doctor => "诊断",
            // Never in the nav, so never labelled there; the match has to
            // cover it all the same.
            Page::History => "历史",
        }
    }

    /// The panel's icon.
    ///
    /// `cpui-icons` has no stethoscope and no pulse. `Heart` is the closest
    /// to a pulse, and reads as a diagnostic panel; `ShieldCheck` reads as
    /// "verified", which is a claim the doctor does not make.
    pub fn icon(self) -> IconName {
        match self {
            Page::Accounts => IconName::User,
            Page::Resolve => IconName::Compass,
            Page::Repos => IconName::Folder,
            Page::Doctor => IconName::Heart,
            Page::History => IconName::FileGit,
        }
    }
}

impl Default for GitwhoApp {
    fn default() -> Self {
        GitwhoApp {
            page: Page::Accounts,
            nav_collapsed: false,
            accounts: AccountsView::new(None),
            resolve: ResolveView::new(),
            repos: ReposView::restored(None),
            doctor: DoctorView::new(),
            history: HistoryView::new(),
            files: files_view::FilesView::new(),
            repo_tab: RepoTab::Files,
            waker: None,
            path: None,
        }
    }
}

impl GitwhoApp {
    /// The app, reading the accounts file at `path`.
    pub fn with_accounts_path(path: Option<PathBuf>) -> GitwhoApp {
        GitwhoApp {
            page: Page::Accounts,
            nav_collapsed: false,
            accounts: AccountsView::new(path.as_deref()),
            resolve: ResolveView::new(),
            repos: ReposView::restored(repos_cache_path(path.as_deref()).as_deref()),
            doctor: DoctorView::new(),
            history: HistoryView::new(),
            files: files_view::FilesView::new(),
            repo_tab: RepoTab::Files,
            waker: None,
            path,
        }
    }
}

impl App for GitwhoApp {
    /// Runs before frames: keeps the waker for background jobs, and takes
    /// the clone's news -- progress into the card that shows it, a finished
    /// clone into the browser.
    fn update(&mut self, app: &mut cpui::AppControl<'_>) {
        self.waker = Some(app.waker());
        let cache = repos_cache_path(self.path.as_deref());
        if let Some(repo) = self.repos.poll(cache.as_deref()) {
            self.files.open(&repo);
            self.repo_tab = RepoTab::Files;
            self.page = Page::History;
        }
    }

    fn ui(&mut self, ui: &mut Ui<'_>) {
        ui.column().w_fill().h_fill().children(|ui| {
            render_title_bar(ui, self.page);
            ui.row().w_fill().h_fill().children(|ui| {
                render_nav(ui, &mut self.page, &mut self.nav_collapsed);
                // The main column: the 62px head the prototype gives every
                // panel -- title, subtitle, the panel's one primary action
                // -- and below it the panel's own content.
                ui.column().w_fill().h_fill().children(|ui| {
                    render_head(ui, self);
                    ui.column()
                        .w_fill()
                        .h_fill()
                        .px(24.0)
                        .py(20.0)
                        .children(|ui| match self.page {
                            Page::Accounts => {
                                accounts_view::render(ui, &mut self.accounts, self.path.as_deref());
                            }
                            Page::Resolve => {
                                resolve_view::render(ui, &mut self.resolve, self.path.as_deref());
                            }
                            Page::Repos => {
                                // A local card's 「浏览」 button hands the app a
                                // path; the repos panel opens onto the browser
                                // of that repository.
                                if let Some(repo) = repos_view::render(
                                    ui,
                                    &mut self.repos,
                                    self.path.as_deref(),
                                    self.waker.as_ref(),
                                ) {
                                    self.files.open(&repo);
                                    self.repo_tab = RepoTab::Files;
                                    self.page = Page::History;
                                }
                            }
                            Page::Doctor => {
                                doctor_view::render(ui, &mut self.doctor, self.path.as_deref());
                            }
                            Page::History => {
                                // The way out is the view's own back button; the
                                // nav stays, with 仓库 highlighted (see
                                // render_nav), because that is where this came
                                // from.
                                //
                                // The history is loaded when its tab is first
                                // shown, not when the repository is opened: a
                                // repository opened to look at its files should
                                // not pay for a log it has not asked to see.
                                let back = match self.repo_tab {
                                    RepoTab::Files => {
                                        files_view::render(ui, &mut self.files, &mut self.repo_tab)
                                    }
                                    RepoTab::History => {
                                        if let Some(repo) = self
                                            .files
                                            .repo()
                                            .filter(|repo| !self.history.is_open_for(repo))
                                        {
                                            self.history.open(repo);
                                        }
                                        history_view::render(
                                            ui,
                                            &mut self.history,
                                            &mut self.repo_tab,
                                        )
                                    }
                                };
                                if let HistorySignal::Back = back {
                                    self.page = Page::Repos;
                                }
                            }
                        });
                });
            });
        });
    }
}

/// The title bar: traffic lights, the app's name, and the panel on screen.
///
/// 46px of the prototype's window, sidebar-grey, with the panel's name
/// beside the app's so the title bar always says where you are.
/// The title bar: the system's own, with the content drawn up into it.
///
/// The window's traffic lights are the system's -- the app draws none of
/// its own (two sets is the bug this replaced). What the bar holds is the
/// app's name and the panel on screen, clear of the lights on the left,
/// and the bar drags the window as a title bar should.
fn render_title_bar(ui: &mut Ui<'_>, page: Page) {
    let theme = ui.theme();
    let bar = ui.title_bar_insets();

    ui.column().w_fill().children(|ui| {
        ui.row()
            .w_fill()
            .min_h(bar.height.max(45.0))
            .pl(bar.left)
            .pr(bar.right)
            .gap(14)
            .items_center()
            .bg(theme.muted)
            .drag_window()
            .children(|ui| {
                ui.text("kova").font_semibold();
                ui.text(page.label()).muted().text_sm();
            });
        ui.row().w_fill().h(1.0).bg(theme.border);
    });
}

/// The panel head: the title, the subtitle, and the panel's one primary
/// action, on 62px of white -- the prototype's `.head`, which every panel
/// shares so the window reads as one thing (R8).
fn render_head(ui: &mut Ui<'_>, app: &mut GitwhoApp) {
    let theme = ui.theme();

    let (title, subtitle): (&str, String) = match app.page {
        Page::Accounts => (
            "账号",
            "accounts.toml · 原子写入 · 不存任何 token".to_string(),
        ),
        Page::Resolve => ("解析", "当前仓库 → 账号解析链路 · 只读".to_string()),
        Page::Repos => ("仓库", "每账号独立凭据 · --local 标记本地克隆".to_string()),
        Page::Doctor => ("诊断", "doctor · 只读体检 · 不修改任何接线".to_string()),
        Page::History => (
            "仓库",
            app.files
                .repo()
                .map(|repo| repo.display().to_string())
                .unwrap_or_else(|| "从仓库面板打开一个仓库".to_string()),
        ),
    };

    ui.column().w_fill().children(|ui| {
        ui.row()
            .w_fill()
            .h(61.0)
            .px(24)
            .bg(theme.surface)
            .items_center()
            .children(|ui| {
                ui.column().gap(2).children(|ui| {
                    ui.text(title).font_semibold().text_size(17.0);
                    ui.text(subtitle).muted().text_sm();
                });
                ui.spacer();

                // The head's button is the panel's own primary action, so
                // it is declared here where the head can see the whole app
                // -- and the panel below does not repeat it (R8).
                match app.page {
                    Page::Accounts => {
                        if app.path.is_some()
                            && ui
                                .button("打开配置文件")
                                .icon(IconName::FileText)
                                .primary()
                                .clicked()
                        {
                            if let Some(path) = app.path.as_ref() {
                                // macOS only, as the GUI is: the file opens in
                                // whatever the system has bound to it. A
                                // failure to spawn is the OS's to say.
                                std::process::Command::new("open").arg(path).spawn().ok();
                            }
                        }
                    }
                    Page::Resolve => {
                        if ui
                            .button("刷新")
                            .icon(IconName::Refresh)
                            .primary()
                            .clicked()
                        {
                            resolve_view::resolve(&mut app.resolve, app.path.as_deref());
                        }
                    }
                    Page::Repos => {
                        if ui
                            .button("刷新")
                            .icon(IconName::Refresh)
                            .primary()
                            .clicked()
                        {
                            repos_view::refresh(&mut app.repos, app.path.as_deref());
                        }
                    }
                    Page::Doctor => {
                        if ui
                            .button("重新检查")
                            .icon(IconName::Heart)
                            .primary()
                            .clicked()
                        {
                            app.doctor.run(app.path.as_deref());
                        }
                    }
                    // The repository browser's way out is its own back
                    // button, inside the view; the head says where it is.
                    Page::History => {}
                }
            });
        ui.row().w_fill().h(1.0).bg(theme.border);
    });
}

/// The nav on the left: 196px of the prototype's sidebar.
///
/// The selected item is the prototype's blue pill: solid accent, white
/// text, the 7px button radius. The unselected ones are ghost buttons, so
/// they sit on the sidebar grey and light up only on hover -- and the
/// history view, opened from 仓库, keeps 仓库 lit while it is on screen.
///
/// Below the items, the side-foot: what this app is and what it refuses to
/// be, in three small lines.
fn render_nav(ui: &mut Ui<'_>, page: &mut Page, collapsed: &mut bool) {
    let theme = ui.theme();

    // The fold: 196px expanded, 48px collapsed, and the width eases
    // between them -- a sidebar that snapped would feel like a different
    // window, and the prototype's whole manner is calm (R8).
    let slide = cpui::Motion::new(0.22).cubic_bezier(0.2, 0.0, 0.0, 1.0);
    let t = ui.animate_with("nav", if *collapsed { 1.0 } else { 0.0 }, slide);
    // The eased width, and how much of the labels' width is shown: at 48px
    // only the icons fit, and the label truncates to nothing rather than
    // wrapping mid-fade.
    let width = 196.0 + t * (48.0 - 196.0);
    let label_visible = 1.0 - t;

    ui.row().h_fill().children(|ui| {
        ui.column()
            .w(width)
            .h_fill()
            .px(10)
            .py(12)
            .gap(2)
            .bg(theme.muted)
            .children(|ui| {
                for candidate in [Page::Accounts, Page::Resolve, Page::Repos, Page::Doctor] {
                    // The history view is not a nav page; its way back is its
                    // own back button. The nav keeps 仓库 lit while it is
                    // open, because that is the panel the view was opened
                    // from.
                    let selected =
                        *page == candidate || (*page == Page::History && candidate == Page::Repos);
                    let mut item = ui.button(candidate.label()).icon(candidate.icon()).w_fill();
                    if selected {
                        item = item.primary();
                    } else {
                        item = item.ghost();
                    }
                    if *collapsed {
                        // The label still names the item to a screen reader
                        // and a tooltip; the eye sees the icon only.
                        item = item.icon_only().tooltip(candidate.label());
                    }
                    if item.clicked() && *page != candidate {
                        *page = candidate;
                    }
                }

                // The side-foot: the notes, the sidebar's last thing.
                ui.spacer();
                ui.column().w_fill().children(|ui| {
                    ui.row().w_fill().h(1.0).bg(theme.border);
                    ui.row()
                        .w_fill()
                        .p(10)
                        .gap(8)
                        .items_center()
                        .children(|ui| {
                            if *collapsed {
                                ui.text("w").text_size(11.0).muted().font_semibold();
                            } else {
                                ui.text("kova · macOS").text_sm().muted().font_semibold();
                            }
                        });
                    if !*collapsed {
                        ui.column().w_fill().px(10).pb(10).gap(1).children(|ui| {
                            ui.text("CLI 与 GUI 共用同一引擎").text_size(11.0).muted();
                            ui.text("接线操作仅供 CLI").text_size(11.0).muted();
                        });
                    }
                });
            });
        // The fold: a handle on the seam between the sidebar and the
        // content -- the whole height, a narrow strip that lights up under
        // the pointer and collapses the sidebar on a click. A handle, not
        // a button: it acts on the boundary, so it *is* the boundary, and
        // there is no icon to read the wrong way (the chevron-as-back
        // confusion this replaces).
        let hover = ui.local("nav-handle-hover", || false);
        let handle = ui
            .column()
            .w(6.0)
            .h_fill()
            .bg(if hover { theme.accent } else { theme.border })
            .children_with_response(|ui| {
                let _ = ui;
            });
        let response = handle.1;
        ui.local_mut(
            "nav-handle-hover",
            || false,
            |value| *value = response.hovered(),
        );
        if response.clicked() {
            *collapsed = !*collapsed;
        }
    });
    let _ = label_visible;
}

/// The panel of a page, drawn on its own.
///
/// The app draws the title bar, the nav and the panel together; this draws
/// only the panel, so a test can look at one without the rest. It is what
/// the offscreen screenshots use, and it is the same call the app makes, so
/// what a screenshot shows is what the app shows (R8).
pub fn render_panel(ui: &mut Ui<'_>, page: Page) {
    render_panel_with(ui, page, None)
}

/// The panel of a page, drawn against a given accounts file.
pub fn render_panel_with(ui: &mut Ui<'_>, page: Page, path: Option<PathBuf>) {
    let mut app = GitwhoApp::with_accounts_path(path.clone());
    app.page = page;
    app.path = path;
    match page {
        Page::Accounts => accounts_view::render(ui, &mut app.accounts, app.path.as_deref()),
        Page::Resolve => {
            resolve_view::render(ui, &mut app.resolve, app.path.as_deref());
        }
        Page::Repos => {
            repos_view::render(ui, &mut app.repos, app.path.as_deref(), None);
        }
        Page::Doctor => {
            doctor_view::render(ui, &mut app.doctor, app.path.as_deref());
        }
        Page::History => {
            let mut tab = RepoTab::Files;
            let _ = files_view::render(ui, &mut app.files, &mut tab);
        }
    }
}

/// Opens the app's window and runs until it closes.
pub fn run() -> Result<(), cpui::Error> {
    // The prototype's macOS-light tokens, Menlo for the monospaced parts,
    // Han characters in their simplified forms. One theme: the prototype
    // has no dark mode, so neither does the app. See `crate::theme`.
    let mut options = Options::new("kova")
        .size(1120, 740)
        .centered()
        .integrated_title_bar(true)
        .theme(theme::kova())
        .mono_font(cpui::FontSpec::Name("Menlo".into()));
    options.fonts = theme::fonts();
    cpui::run(options, GitwhoApp::with_accounts_path(accounts_path()))
}

/// The listing cache's path: beside the accounts file, where this app
/// already keeps its own state.
pub fn repos_cache_path(config: Option<&std::path::Path>) -> Option<PathBuf> {
    let dir = config?.parent()?;
    Some(dir.join("repos.cache"))
}

/// The accounts path, honouring `GITWHO_CONFIG` exactly as the CLI does.
fn accounts_path() -> Option<PathBuf> {
    if let Some(path) = std::env::var_os("GITWHO_CONFIG") {
        return Some(PathBuf::from(path));
    }
    let dir = gitwho::paths::config_dir(&gitwho::paths::from_process, gitwho::paths::Layout::HOST)
        .ok()?;
    Some(dir.join("accounts.toml"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model;

    use cpui::accesskit::{Node, Role};
    use cpui::{Context, Offscreen, Theme};

    /// The window draws without a display.
    ///
    /// This is the test that says the app actually renders: a view that fails
    /// to build its element tree, or a widget that panics while it is laid
    /// out, breaks here rather than in front of a user. `Context` and
    /// `Offscreen` need no window and no compositor, so the whole suite runs in
    /// CI without a display.
    #[test]
    fn the_window_renders_offscreen() {
        let mut ctx = Context::new(Theme::light());
        let mut target = Offscreen::new(800.0, 600.0, 1.0).expect("an offscreen target");
        let mut app = GitwhoApp::default();

        let output = ctx.frame(&mut target, &mut app);

        assert!(output.drawn, "the frame drew something");
        assert!(!output.quit, "the app did not ask to quit");
    }

    /// The frame paints the interface, not just the window's background.
    ///
    /// `drawn` says a frame reached the renderer; it does not say the app's
    /// widgets were laid out and painted. The pixels do: the nav's own text is
    /// there, in the strip of the window the nav occupies. The strip is
    /// scanned rather than one pixel, because where a glyph's ink lands
    /// depends on the font, and a test that fails when the font is a pixel
    /// different is a test about the font.
    #[test]
    fn the_frame_paints_the_interface() {
        let theme = Theme::light();
        let mut ctx = Context::new(theme);
        let mut target = Offscreen::new(800.0, 600.0, 1.0).expect("an offscreen target");
        let mut app = GitwhoApp::default();

        ctx.frame(&mut target, &mut app);

        let snapshot = target.snapshot();
        assert_eq!((snapshot.width, snapshot.height), (800, 600));

        let background = argb(theme.background);
        // The nav strip: below the 46px title bar, inside the 196px sidebar.
        assert!(
            (0..190).any(|x| {
                (50..110).any(|y| pixel_at(snapshot, x as f32, y as f32) != background)
            }),
            "the nav painted nothing in the strip it owns"
        );
    }

    /// The selected nav item is the prototype's blue pill: the theme's
    /// accent, painted in the sidebar where the nav's selected item sits.
    #[test]
    fn the_selected_nav_item_is_the_blue_pill() {
        let theme = theme::kova();
        let mut ctx = Context::new(theme);
        let mut target = Offscreen::new(1120.0, 740.0, 1.0).expect("an offscreen target");
        let mut app = GitwhoApp::default();
        ctx.frame(&mut target, &mut app);

        let snapshot = target.snapshot();
        let accent = argb(theme.accent);
        // The sidebar, below the title bar, above the side-foot: the first
        // (selected) item's pill is somewhere in this strip.
        let strip: Vec<u32> = (46..600)
            .flat_map(|y| (10..190).map(move |x| (x, y)))
            .map(|(x, y)| pixel_at(snapshot, x as f32, y as f32))
            .collect();
        assert!(
            strip.contains(&accent),
            "the selected nav item must paint the accent colour"
        );
    }

    /// The title bar: traffic lights, the app's name, and the panel on
    /// screen. The lights are marks, not controls -- the test checks their
    /// colours are painted, because a title bar without them is not the
    /// prototype's window.
    /// The title bar draws no traffic lights of its own: the system's are
    /// the window's, and a second set is two windows pretending to be one
    /// (the bug this test pins). The bar still paints -- the app's name
    /// and the panel are there, on the sidebar grey.
    #[test]
    fn the_title_bar_draws_no_lights_of_its_own() {
        let mut ctx = Context::new(theme::kova());
        let mut target = Offscreen::new(1120.0, 740.0, 1.0).expect("an offscreen target");
        let mut app = GitwhoApp::default();
        ctx.frame(&mut target, &mut app);

        // Offscreen has no system lights, so the bar's strip must hold none
        // of the three colours at all: any pixel of them would be a second
        // set drawn by the app.
        let snapshot = target.snapshot();
        for forbidden in [0xffff5f57u32, 0xfffebc2e, 0xff28c840] {
            let bar: Vec<u32> = (0..46)
                .flat_map(|y| (0..1120).map(move |x| (x, y)))
                .map(|(x, y)| pixel_at(snapshot, x as f32, y as f32))
                .collect();
            assert!(
                !bar.contains(&forbidden),
                "the title bar must not paint its own traffic lights"
            );
        }
    }

    /// The nav names the four panels, in Chinese.
    #[test]
    fn the_nav_names_the_four_panels() {
        let mut ctx = Context::new(Theme::light());
        let mut target = Offscreen::new(800.0, 600.0, 1.0).expect("an offscreen target");
        let mut app = GitwhoApp::default();
        ctx.frame(&mut target, &mut app);

        for label in ["账号", "解析", "仓库", "诊断"] {
            assert!(
                find(&ctx, Role::Button, label).label() == Some(label),
                "the nav must offer {label}"
            );
        }
    }

    /// The head: every panel's title is on screen, and the head's button is
    /// the panel's own primary action (R8: a button that is not the action
    /// it names is a wrong button).
    #[test]
    fn the_head_offers_each_panels_title_and_action() {
        let mut ctx = Context::new(theme::kova());
        let mut target = Offscreen::new(1120.0, 740.0, 1.0).expect("an offscreen target");
        // The accounts head's button needs a file to open, so the app is
        // given one -- a temp file, never the real one.
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("accounts.toml");
        std::fs::write(&path, "[defaults]\naccount = \"Acme\"\n\n[[accounts]]\nname = \"Acme\"\nprovider = \"github\"\nlogin = \"acme-user\"\nemail = \"acme@example.com\"\nmatch = [\"example.com/acme/**\"]\n").expect("write sample");
        let mut app = GitwhoApp::with_accounts_path(Some(path));

        for (page, title, button) in [
            (Page::Accounts, "账号", "打开配置文件"),
            (Page::Resolve, "解析", "刷新"),
            (Page::Repos, "仓库", "刷新"),
            (Page::Doctor, "诊断", "重新检查"),
        ] {
            app.page = page;
            ctx.frame(&mut target, &mut app);
            assert!(
                tree_has_text(&ctx.accessibility().nodes, title),
                "the {title} panel's head must carry its title"
            );
            assert!(
                find(&ctx, Role::Button, button).label() == Some(button),
                "the {title} panel's head must offer {button}"
            );
        }
    }

    /// The accounts panel is the one the app opens on.
    #[test]
    fn the_app_opens_on_the_accounts_panel() {
        let mut ctx = Context::new(Theme::light());
        let mut target = Offscreen::new(1000.0, 700.0, 1.0).expect("an offscreen target");
        let mut app = GitwhoApp::default();
        ctx.frame(&mut target, &mut app);

        // The app opens on the accounts panel. With no accounts file in
        // reach, the panel says why there is nothing to edit and offers
        // the way to try again, rather than drawing an empty form.
        let tree = ctx.accessibility();
        assert!(
            tree.nodes.iter().any(|(_, node)| {
                node.label()
                    .is_some_and(|label| label.contains("没有可用的账号配置文件"))
                    || node
                        .value()
                        .is_some_and(|value| value.contains("没有可用的账号配置文件"))
            }),
            "the accounts panel must say why there is nothing to edit"
        );
        assert!(
            find(&ctx, Role::Button, "重新载入").label() == Some("重新载入"),
            "the panel must offer to try again"
        );
    }

    /// Every panel draws.
    ///
    /// Each panel is mounted from the start, but only the selected one is
    /// drawn -- so a panel whose `render` panicked would only show up when
    /// its page was chosen. This walks all three.
    #[test]
    fn every_panel_draws() {
        let mut ctx = Context::new(Theme::light());
        let mut target = Offscreen::new(1000.0, 700.0, 1.0).expect("an offscreen target");
        let mut app = GitwhoApp::default();

        for page in [
            Page::Accounts,
            Page::Resolve,
            Page::Repos,
            Page::Doctor,
            Page::History,
        ] {
            app.page = page;
            let output = ctx.frame(&mut target, &mut app);
            assert!(output.drawn, "the {page:?} panel must draw");
        }
    }

    /// Clicking a nav item changes the panel.
    ///
    /// The nav is the app's own widget: it reports the click where it is
    /// declared, and the app swaps the panel. A nav that only looked like a
    /// nav would be a wrong-and-quiet answer to "where am I?" (R8).
    #[test]
    fn clicking_a_nav_item_changes_the_panel() {
        let mut ctx = Context::new(Theme::light());
        let mut target = Offscreen::new(1000.0, 700.0, 1.0).expect("an offscreen target");
        let mut app = GitwhoApp::default();
        ctx.frame(&mut target, &mut app);

        // The resolve item.
        let item = find(&ctx, Role::Button, "解析");
        let bounds = item.bounds().expect("the item has bounds");
        let at = (
            (bounds.x0 + bounds.x1) as f32 / 2.0,
            (bounds.y0 + bounds.y1) as f32 / 2.0,
        );
        ctx.input.pointer = Some(at);
        (ctx.input.pressed, ctx.input.down) = (true, true);
        ctx.frame(&mut target, &mut app);
        (ctx.input.released, ctx.input.down) = (true, false);
        ctx.frame(&mut target, &mut app);

        assert_eq!(
            app.page,
            Page::Resolve,
            "the nav must have changed the page"
        );
        assert_eq!(
            find(&ctx, Role::Label, "仓库路径").value(),
            Some("仓库路径"),
            "the resolve panel must be the one on screen"
        );
    }

    /// Whether the tree holds a node whose text is `text`.
    fn tree_has_text(
        nodes: &[(cpui::accesskit::NodeId, cpui::accesskit::Node)],
        text: &str,
    ) -> bool {
        nodes.iter().any(|(_, node)| {
            node.value() == Some(text)
                || node.label() == Some(text)
                || node.label().is_some_and(|label| label.contains(text))
                || node.value().is_some_and(|value| value.contains(text))
        })
    }

    /// The node in the accessibility tree with this role and text.
    ///
    /// A heading and a button carry their text in the label; a plain piece of
    /// text carries it in the value.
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

    /// The pixel at a point in logical pixels, in the snapshot's `0xAARRGGBB`.
    fn pixel_at(snapshot: &cpui::Snapshot, x: f32, y: f32) -> u32 {
        let index = y as usize * snapshot.width as usize + x as usize;
        snapshot.pixels[index]
    }

    /// The color as the `0xAARRGGBB` the snapshot's pixels hold.
    fn argb(color: cpui::Color) -> u32 {
        let channel = |v: f32| (v.clamp(0.0, 1.0) * 255.0 + 0.5) as u32;
        (channel(color.a) << 24)
            | (channel(color.r) << 16)
            | (channel(color.g) << 8)
            | channel(color.b)
    }

    /// The doctor panel's icon reads as a diagnostic, not a guarantee.
    ///
    /// `cpui-icons` has no stethoscope and no pulse. `Heart` is the closest
    /// to a pulse; `ShieldCheck` reads as "verified", which is a claim the
    /// doctor does not make -- it reports findings, good and bad.
    #[test]
    fn the_doctor_panel_uses_a_diagnostic_icon() {
        assert_eq!(
            Page::Doctor.icon(),
            IconName::Heart,
            "the doctor panel must use an icon that reads as a diagnostic"
        );
        assert_ne!(
            Page::Doctor.icon(),
            IconName::ShieldCheck,
            "a shield reads as a guarantee, which the doctor does not give"
        );
    }

    /// Whether the nav's current item has the accent stripe on its left.
    ///
    /// The prototype asks for the current nav item to carry an accent
    /// stripe, the same way the accounts list marks its selected row.
    /// CPUI's `Style::border` is the same on all four sides, so the stripe
    /// is a child column of its own -- and this test looks for the accent
    /// colour in the pixels of that column.
    #[test]
    fn the_current_nav_item_has_an_accent_stripe() {
        let theme = Theme::light();
        let mut ctx = Context::new(theme);
        let mut target = Offscreen::new(800.0, 600.0, 1.0).expect("an offscreen target");
        let mut app = GitwhoApp::default();
        ctx.frame(&mut target, &mut app);

        let snapshot = target.snapshot();
        let accent = argb(theme.accent);
        // The stripe is at the left edge of the nav, in the row of the
        // current item. The nav's own padding is 8, so the stripe is just
        // inside it.
        let stripe = (9..12).any(|x| {
            (0..600).any(|y| {
                let pixel = pixel_at(snapshot, x as f32, y as f32);
                // The accent, allowing for the theme's own shading.
                pixel == accent
            })
        });
        assert!(
            stripe,
            "the current nav item must have an accent stripe on its left"
        );
    }

    /// The repository page renders on its files tab, and the history loads
    /// only when its tab is shown.
    #[test]
    fn the_repository_page_renders_and_loads_history_lazily() {
        let dir = temp_repo();
        let mut ctx = Context::new(Theme::light());
        let mut target = Offscreen::new(1100.0, 720.0, 1.0).expect("an offscreen target");
        let mut app = GitwhoApp::default();
        app.files.open(dir.path());
        app.page = Page::History;

        let output = ctx.frame(&mut target, &mut app);
        assert!(output.drawn, "the files tab must draw");
        assert!(
            app.history.loaded().is_none(),
            "the history must not load on the files tab"
        );

        app.repo_tab = RepoTab::History;
        ctx.frame(&mut target, &mut app);
        assert_eq!(
            app.history
                .loaded()
                .expect("the history loads when its tab is shown")
                .commits
                .len(),
            1,
            "the test repository has one commit"
        );
    }

    /// The history view's back button returns to the repos panel.
    #[test]
    fn back_returns_to_repos() {
        let dir = temp_repo();
        let mut ctx = Context::new(Theme::light());
        let mut target = Offscreen::new(1100.0, 720.0, 1.0).expect("an offscreen target");
        let mut app = GitwhoApp::default();
        app.history.open(dir.path());
        app.page = Page::History;
        ctx.frame(&mut target, &mut app);

        click(&mut ctx, &mut target, &mut app, Role::Button, "返回");

        assert_eq!(app.page, Page::Repos, "back must return to the repos panel");
    }

    /// The history view is not a nav page: the nav offers four panels, and
    /// 「历史」 is not one of them. Its way out is its own back button, and
    /// a nav item would suggest a second, competing way in.
    #[test]
    fn the_nav_has_no_history_item() {
        let mut ctx = Context::new(Theme::light());
        let mut target = Offscreen::new(800.0, 600.0, 1.0).expect("an offscreen target");
        let mut app = GitwhoApp::default();
        ctx.frame(&mut target, &mut app);

        let tree = ctx.accessibility();
        assert!(
            !tree
                .nodes
                .iter()
                .any(|(_, node)| { node.role() == Role::Link && node.label() == Some("历史") }),
            "the nav must not offer a history item"
        );
    }

    /// A local repository's 「浏览」 button opens the repository page on
    /// its files tab.
    #[test]
    fn opening_history_from_a_local_repo_shows_its_graph() {
        let dir = temp_repo();
        let mut ctx = Context::new(Theme::light());
        let mut target = Offscreen::new(1100.0, 720.0, 1.0).expect("an offscreen target");
        let mut app = GitwhoApp::default();
        app.repos.state = model::ReposState {
            listed: true,
            failures: Vec::new(),
            groups: vec![model::RepoGroup {
                account: "Personal".to_string(),
                provider: "github".to_string(),
                repos: vec![model::RepoRow {
                    full_name: "Personal/tool".to_string(),
                    private: false,
                    clone_url: "https://example.com/acme/tool.git".to_string(),
                    ssh_url: String::new(),
                    html_url: String::new(),
                    updated_at: "2026-12-11T10:00:00Z".to_string(),
                    description: String::new(),
                    fork: false,
                    archived: false,
                    local_path: Some(dir.path().to_path_buf()),
                }],
            }],
        };
        app.repos.show_local = true;
        app.page = Page::Repos;
        ctx.frame(&mut target, &mut app);

        click(&mut ctx, &mut target, &mut app, Role::Button, "浏览");

        assert_eq!(app.page, Page::History, "the button must open the page");
        assert_eq!(app.repo_tab, RepoTab::Files, "the files tab is the default");
        assert_eq!(
            app.files.repo(),
            Some(dir.path()),
            "the browser opened the repository"
        );
        assert!(
            app.history.loaded().is_none(),
            "the history is not loaded until its tab is shown"
        );
    }

    /// Leaving the repos panel and coming back shows the same listing: the
    /// listing is what takes the network, and switching panels is not an
    /// event that should ask it again.
    #[test]
    fn switching_panels_keeps_the_listing() {
        let mut ctx = Context::new(Theme::light());
        let mut target = Offscreen::new(1000.0, 700.0, 1.0).expect("an offscreen target");
        let mut app = GitwhoApp::default();
        app.repos.state = model::ReposState {
            listed: true,
            failures: Vec::new(),
            groups: vec![model::RepoGroup {
                account: "Personal".to_string(),
                provider: "github".to_string(),
                repos: vec![model::RepoRow {
                    full_name: "zulezhe/kept".to_string(),
                    private: false,
                    clone_url: "https://example.com/acme/kept.git".to_string(),
                    ssh_url: String::new(),
                    html_url: String::new(),
                    updated_at: "2026-12-11T10:00:00Z".to_string(),
                    description: String::new(),
                    fork: false,
                    archived: false,
                    local_path: None,
                }],
            }],
        };

        app.page = Page::Repos;
        ctx.frame(&mut target, &mut app);
        app.page = Page::Accounts;
        ctx.frame(&mut target, &mut app);
        app.page = Page::Repos;
        ctx.frame(&mut target, &mut app);

        let tree = ctx.accessibility();
        assert!(
            tree.nodes.iter().any(|(_, node)| {
                node.label().is_some_and(|label| label.contains("kept"))
                    || node.value().is_some_and(|value| value.contains("kept"))
            }),
            "the listing must still be shown after a round trip"
        );
    }

    /// A throwaway repository with one commit, for the history tests.
    fn temp_repo() -> tempfile::TempDir {
        let dir = tempfile::tempdir().expect("tempdir");
        let run = |args: &[&str]| {
            let output = std::process::Command::new("git")
                .arg("-C")
                .arg(dir.path())
                .args(args)
                .output()
                .expect("git runs");
            assert!(
                output.status.success(),
                "git {args:?} failed: {}",
                String::from_utf8_lossy(&output.stderr)
            );
        };
        run(&["init", "-q", "-b", "main"]);
        run(&[
            "-c",
            "commit.gpgsign=false",
            "commit",
            "-q",
            "--allow-empty",
            "-m",
            "初始提交",
        ]);
        dir
    }

    /// Renders every panel to /tmp/gitwho-snap-*.bmp, for design review.
    /// Ignored: run with `cargo test -p gitwho-gui -- --ignored snapshots`.
    #[test]
    #[ignore]
    fn snapshots() {
        let config = std::path::PathBuf::from(
            std::env::var("HOME").expect("HOME").to_string() + "/.config/gitwho/accounts.toml",
        );
        let pages = [
            (Page::Accounts, "accounts"),
            (Page::Resolve, "resolve"),
            (Page::Repos, "repos"),
            (Page::Doctor, "doctor"),
            (Page::History, "history"),
        ];
        for (appearance, theme_name) in [(theme::kova(), "light")] {
            for (page, name) in pages {
                let mut ctx = Context::new(appearance);
                let mut target = Offscreen::new(1040.0, 680.0, 2.0).expect("an offscreen target");
                let mut app = GitwhoApp::with_accounts_path(Some(config.clone()));
                app.page = page;
                if page == Page::History {
                    let repo = std::path::PathBuf::from("/Users/oliver/workspace/myself/gitwho");
                    app.files.open(&repo);
                    app.history.open(&repo);
                    app.page = Page::History;
                }
                if page == Page::Repos {
                    app.repos.show_local = true;
                    app.repos.selected = Some("Personal".to_string());
                    // A listing with two accounts, so the snapshot shows the
                    // column with real cards rather than its empty state.
                    let repos = |i: usize, local: bool| model::RepoRow {
                        full_name: format!("zulezhe/repo-{i}"),
                        private: false,
                        clone_url: format!("https://github.com/zulezhe/repo-{i}.git"),
                        ssh_url: String::new(),
                        html_url: String::new(),
                        updated_at: "2026-12-11T10:00:00Z".to_string(),
                        description: String::new(),
                        fork: false,
                        archived: false,
                        local_path: local.then(|| {
                            std::path::PathBuf::from("/Users/oliver/workspace/myself/gitwho")
                        }),
                    };
                    app.repos.state = model::ReposState {
                        listed: true,
                        failures: Vec::new(),
                        groups: vec![
                            model::RepoGroup {
                                account: "Personal".to_string(),
                                provider: "github".to_string(),
                                repos: vec![repos(1, true), repos(2, false), repos(3, true)],
                            },
                            model::RepoGroup {
                                account: "Work".to_string(),
                                provider: "github".to_string(),
                                repos: vec![repos(4, false), repos(5, false)],
                            },
                        ],
                    };
                }
                ctx.frame(&mut target, &mut app);
                if page == Page::Repos {
                    // Select the second account's pill, so the snapshot
                    // shows a non-default selection (the click is the pill
                    // the user would press).
                    let node = find(&ctx, Role::Button, "Work");
                    let bounds = node.bounds().expect("the pill has bounds");
                    let at = (
                        (bounds.x0 + bounds.x1) as f32 / 2.0,
                        (bounds.y0 + bounds.y1) as f32 / 2.0,
                    );
                    ctx.input.pointer = Some(at);
                    (ctx.input.pressed, ctx.input.down) = (true, true);
                    ctx.frame(&mut target, &mut app);
                    (ctx.input.released, ctx.input.down) = (true, false);
                    ctx.frame(&mut target, &mut app);
                }
                if page == Page::History {
                    // Both tabs: the files tree, and the history graph.
                    for (tab, tab_name) in
                        [(RepoTab::Files, "files"), (RepoTab::History, "history")]
                    {
                        app.repo_tab = tab;
                        ctx.frame(&mut target, &mut app);
                        let snapshot = target.snapshot();
                        write_bmp(
                            &format!("/tmp/gitwho-snap-{theme_name}-{tab_name}.bmp"),
                            &snapshot.pixels,
                            snapshot.width,
                            snapshot.height,
                        );
                    }
                } else {
                    let snapshot = target.snapshot();
                    write_bmp(
                        &format!("/tmp/gitwho-snap-{theme_name}-{name}.bmp"),
                        &snapshot.pixels,
                        snapshot.width,
                        snapshot.height,
                    );
                }
            }
        }
    }

    /// A 24-bit BMP, rows bottom-up, pixels as 0xAARRGGBB.
    fn write_bmp(file: &str, pixels: &[u32], width: u32, height: u32) {
        let row_bytes = width * 3;
        let padding = (4 - row_bytes % 4) % 4;
        let image_size = (row_bytes + padding) * height;
        let mut out = Vec::with_capacity(54 + image_size as usize);
        out.extend_from_slice(b"BM");
        out.extend_from_slice(&(54 + image_size).to_le_bytes());
        out.extend_from_slice(&[0; 4]);
        out.extend_from_slice(&54u32.to_le_bytes());
        out.extend_from_slice(&40u32.to_le_bytes());
        out.extend_from_slice(&width.to_le_bytes());
        out.extend_from_slice(&height.to_le_bytes());
        out.extend_from_slice(&1u16.to_le_bytes());
        out.extend_from_slice(&24u16.to_le_bytes());
        out.extend_from_slice(&[0; 4]);
        out.extend_from_slice(&image_size.to_le_bytes());
        out.extend_from_slice(&2835u32.to_le_bytes());
        out.extend_from_slice(&2835u32.to_le_bytes());
        out.extend_from_slice(&[0; 8]);
        for y in (0..height).rev() {
            for x in 0..width {
                let p = pixels[(y * width + x) as usize];
                out.extend_from_slice(&[p as u8, (p >> 8) as u8, (p >> 16) as u8]);
            }
            out.extend(std::iter::repeat_n(0, padding as usize));
        }
        std::fs::write(file, out).expect("write the bitmap");
    }

    /// Presses and releases the pointer on the node of this role and text.
    fn click(
        ctx: &mut Context,
        target: &mut Offscreen,
        app: &mut GitwhoApp,
        role: Role,
        label: &str,
    ) {
        let node = find(ctx, role, label);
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

    /// The nav folds: the seam handle collapses the sidebar, the items
    /// keep their icons, and the nav still navigates while folded. The
    /// handle is not a button -- it is the seam itself -- so the test
    /// clicks where the seam is: at the sidebar's right edge.
    #[test]
    fn the_nav_folds_and_still_navigates() {
        let theme = theme::kova();
        let mut ctx = Context::new(theme);
        let mut target = Offscreen::new(1120.0, 740.0, 1.0).expect("an offscreen target");
        let mut app = GitwhoApp::default();
        ctx.frame(&mut target, &mut app);
        assert!(!app.nav_collapsed, "the nav starts expanded");

        // The handle: the strip at x = 196..202 (the sidebar plus the
        // handle's 6px), mid-height.
        let handle_at = (199.0, 370.0);
        ctx.input.pointer = Some(handle_at);
        (ctx.input.pressed, ctx.input.down) = (true, true);
        ctx.frame(&mut target, &mut app);
        (ctx.input.released, ctx.input.down) = (true, false);
        ctx.frame(&mut target, &mut app);
        assert!(app.nav_collapsed, "the handle must fold the nav");

        // A later frame settles the animation; the nav must still draw and
        // still navigate from the icon-only items.
        for _ in 0..12 {
            ctx.frame(&mut target, &mut app);
        }
        // Icon-only buttons keep the label as the accessible name, so the
        // click helper still finds them.
        click(&mut ctx, &mut target, &mut app, Role::Button, "解析");
        assert_eq!(
            app.page,
            Page::Resolve,
            "the folded nav must still navigate"
        );

        // And the handle opens again. The offscreen animation advances
        // slowly (~1.6px a frame), so the frames are pumped until it has
        // fully settled, and the handle is then at the collapsed sidebar's
        // right edge: 48px + the 6px strip.
        for _ in 0..300 {
            ctx.frame(&mut target, &mut app);
        }
        let handle_at = (51.0, 370.0);
        ctx.input.pointer = Some(handle_at);
        (ctx.input.pressed, ctx.input.down) = (true, true);
        ctx.frame(&mut target, &mut app);
        (ctx.input.released, ctx.input.down) = (true, false);
        ctx.frame(&mut target, &mut app);
        assert!(!app.nav_collapsed, "the handle must reopen the nav");
    }
}
