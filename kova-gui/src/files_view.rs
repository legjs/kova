//! The files tab of a repository: its working tree, browsed read-only.
//!
//! The tree on the left, the selected file on the right -- the shape Tower
//! taught and Finder answers to. Nothing here can change the tree it shows:
//! a browser that could would be a second editor, and the panel that
//! browses a working tree cannot also be the thing that changed it (R12).

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

use cpui::{IconName, Ui};

use crate::files::{self, FileContent};

/// The width of the tree column, in logical pixels.
const TREE_WIDTH: f32 = 300.0;
/// The indent of one level of the tree, in logical pixels.
const INDENT: f32 = 14.0;
/// The height of a row in the tree or a line of a file.
const ROW_HEIGHT: f32 = 24.0;
/// The gutter column's minimum width (at the default 11.5px font,
/// `gutter_width_for` computes 52.5).
const GUTTER_WIDTH: f32 = 44.0;
/// The minimap column's width, in logical pixels.
const MINIMAP_WIDTH: f32 = 72.0;
/// The fold gutter's width (chevron column), in logical pixels.
const FOLD_WIDTH: f32 = 22.0;

/// The gutter column's width for a font size: five monospaced digits
/// (Menlo's advance is ~0.6em) plus 8px padding on each side.
fn gutter_width_for(font_size: f32) -> f32 {
    (font_size * 0.6 * 5.0 + 18.0).max(GUTTER_WIDTH)
}

/// The split diff's row tints, mixed the way winc mixes its diff shades:
/// the git colour at 0.21 over the editor paper in the dark theme, 0.16
/// in the light one. Added is green, modified blue, deleted grey.
fn diff_tints(dark: bool, paper: cpui::Color) -> (cpui::Color, cpui::Color, cpui::Color) {
    fn mix(fg: cpui::Color, bg: cpui::Color, t: f32) -> cpui::Color {
        cpui::Color {
            r: bg.r + (fg.r - bg.r) * t,
            g: bg.g + (fg.g - bg.g) * t,
            b: bg.b + (fg.b - bg.b) * t,
            a: 1.0,
        }
    }
    let t = if dark { 0.21 } else { 0.16 };
    let (added, modified, deleted) = if dark {
        (0x73bd79, 0x6c9fe8, 0x9da1a8)
    } else {
        (0x3e8f48, 0x3a6fd8, 0x70737d)
    };
    (
        mix(cpui::Color::hex(added), paper, t),
        mix(cpui::Color::hex(modified), paper, t),
        mix(cpui::Color::hex(deleted), paper, t),
    )
}

/// One gutter cell of the split diff: the line number right-aligned on
/// the gutter's ground.
fn diff_number_cell(
    ui: &mut Ui<'_>,
    number: Option<u32>,
    width: f32,
    font_size: f32,
    line_height: f32,
    dark: bool,
) {
    ui.column()
        .w(width)
        .h_fill()
        .bg(crate::theme::gutter(dark))
        .px(6)
        .justify_center()
        .children(|ui| {
            if let Some(number) = number {
                ui.text(number.to_string())
                    .mono()
                    .text_size(font_size)
                    .text_color(crate::theme::gutter_ink(dark))
                    .w_fill()
                    .text_align(cpui::Align::End)
                    .line_height(line_height);
            }
        });
}

/// One code cell of the split diff: its syntax-highlighted runs, or the
/// plain text in `fallback` when the highlighter has no language for it.
fn push_diff_cell(
    ui: &mut Ui<'_>,
    styled: Option<crate::highlight::StyledLine>,
    text: &str,
    weight: cpui::FontWeight,
    fallback: cpui::Color,
    font_size: f32,
    line_height: f32,
) {
    ui.rich_text::<()>(|t| match styled {
        Some(styled) => {
            for (part, colour) in styled.runs {
                t.text(part).mono().text_color(colour).font_weight(weight);
            }
        }
        None => {
            t.text(text.to_string())
                .mono()
                .text_color(fallback)
                .font_weight(weight);
        }
    })
    .text_size(font_size)
    .line_height(line_height);
}

/// The minimap's viewport slider: a translucent white veil on the dark
/// paper, a clearly visible blue-grey veil on the light one (at 6% black
/// it disappeared on white paper).
fn minimap_slider_color(dark: bool) -> cpui::Color {
    if dark {
        cpui::Color::hex(0xffffff).alpha(0.14)
    } else {
        cpui::Color::hex(0x3a6fd8).alpha(0.20)
    }
}

/// Dragging the minimap: the pointer's vertical fraction `frac` says where
/// the viewport's centre should land in the document; returns the main
/// scroll offset for it, clamped to the scrollable range.
fn minimap_target_scroll(frac: f32, content_height: f32, viewport_height: f32) -> f32 {
    let max = (content_height - viewport_height).max(0.0);
    (frac.clamp(0.0, 1.0) * content_height - viewport_height / 2.0).clamp(0.0, max)
}

/// The left panel's three views, switched where the tree's search box used
/// to be.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Panel {
    /// The repository's file tree.
    #[default]
    Files,
    /// Content search over the repository's text files.
    Search,
    /// The commit history with changed files and diffs.
    History,
}

/// The files tab's state: which repository, which of its directories are
/// open, and which file is being read.
#[derive(Default)]
pub struct FilesView {
    /// Which of the three left-panel views is showing.
    pub panel: Panel,
    /// The repository whose tree is shown: a local working tree, or a
    /// remote repository browsed through its provider's API.
    repo_data: Option<RepoData>,
    /// The directories whose children are shown.
    expanded: HashSet<String>,
    /// The open files, in the order they were opened: a row of tabs above
    /// the pane, as an editor has, so reading a second file does not
    /// throw the first away (R8).
    tabs: Vec<OpenTab>,
    /// Which open file is shown, as an index into `tabs`.
    active: Option<usize>,
    /// The search panel's query, as typed.
    pub search_query: String,
    /// The query `search_results` answered; a different box text re-runs
    /// the search on the next frame.
    search_loaded_for: String,
    /// The search panel's hits (`git ls-files` + case-insensitive line
    /// match), capped at 200 by the search itself.
    search_results: Vec<files::SearchHit>,
    /// The history panel's commits, loaded the first time it is shown.
    history: Vec<crate::history::Commit>,
    /// Whether the history was loaded for this repository.
    history_loaded: bool,
    /// Why loading the history failed, if it did.
    history_error: Option<String>,
    /// The selected commit, as an index into `history`.
    history_selected: Option<usize>,
    /// The selected file of that commit, as an index into its `files`.
    history_file: Option<usize>,
    /// The selected file's parsed diff for the right pane.
    history_diff: Vec<crate::history::DiffLine>,
    /// Why loading the diff failed, if it did.
    history_diff_error: Option<String>,
    /// Matching text from the repository search panel: occurrences in the
    /// preview are marked, the way an editor's find marks them.
    pub search_file: String,
    /// The row the repository search asked to scroll to, consumed where
    /// the code is drawn.
    pending_scroll: Option<usize>,
    /// Collapsed fold blocks per open file: (path, start line).
    folded: HashSet<(String, usize)>,
    /// The directory a new file is being made in, when the tree's context
    /// menu asked: the inline name row is open under the search box.
    new_file_in: Option<String>,
    /// The new file's name, as typed.
    new_file_name: String,
    /// Active tab changed: scroll the tab strip so it is visible on this
    /// frame (consumed where the tabs are drawn).
    pending_tab_scroll: Option<usize>,
    /// A drag-pan of the tab strip in progress.
    tab_drag: Option<TabDrag>,
    /// The tab strip's rect, from the last frame (hit testing a new press).
    tab_strip_rect: Option<cpui::Rect>,
    /// The tab strip's horizontal offset, from the last frame.
    tab_scroll_x: f32,
    /// The repository's git status, as `git status --porcelain` answered:
    /// each changed path and its two-letter state. Read once when the
    /// repository opens -- a tree that re-ran git every frame would be a
    /// tree that paid for what it already knows (R15).
    git_status: HashMap<String, String>,
}

/// Which repository is open: its working tree on this machine, or the
/// remote repository itself, browsed read-only through the provider.
enum RepoData {
    Local(PathBuf),
    Remote(Box<RemoteRepoState>),
}

/// One remote repository's browsing state: its worker session, its tree,
/// and the pieces the panels fill in as events land.
struct RemoteRepoState {
    account: String,
    full_name: String,
    session: Option<crate::remote_session::RemoteSession>,
    generation: u64,
    tree: TreeState,
    entries: Vec<crate::remote_repo::RemoteTreeEntry>,
    branch: Option<String>,
    truncated: bool,
    /// The query the running/last remote search was submitted with.
    search_submitted: String,
    /// Whether a remote search is waiting for its event.
    search_loading: bool,
    /// The last remote search's hits.
    search_results: Vec<crate::remote_repo::RemoteSearchHit>,
    /// Why the last remote search failed, if it did.
    search_error: Option<String>,
    /// Whether the provider said there were more results than shown.
    search_truncated: bool,
    /// A search hit waiting for its file to load: (path, query, the line
    /// the provider named, if it named one).
    search_jump: Option<(String, String, Option<usize>)>,
    /// Whether the commit list was asked for.
    history_requested: bool,
    /// Whether the commit list is waiting for its event.
    history_loading: bool,
    /// The commit detail being loaded, by sha.
    detail_loading: Option<String>,
    /// Why a commit's detail failed, by sha.
    detail_errors: HashMap<String, String>,
    /// Loaded commit details, by sha.
    detail_cache: HashMap<String, crate::remote_repo::RemoteCommitDetail>,
}

impl RemoteRepoState {
    fn open(
        session: crate::remote_session::RemoteSession,
        account: String,
        full_name: String,
    ) -> Self {
        let generation = session.generation();
        Self {
            account,
            full_name,
            session: Some(session),
            generation,
            tree: TreeState::Loading,
            entries: Vec::new(),
            branch: None,
            truncated: false,
            search_submitted: String::new(),
            search_loading: false,
            search_results: Vec::new(),
            search_error: None,
            search_truncated: false,
            search_jump: None,
            history_requested: false,
            history_loading: false,
            detail_loading: None,
            detail_errors: HashMap::new(),
            detail_cache: HashMap::new(),
        }
    }

    fn failed(account: String, full_name: String, message: String) -> Self {
        Self {
            account,
            full_name,
            session: None,
            generation: 0,
            tree: TreeState::Error(message),
            entries: Vec::new(),
            branch: None,
            truncated: false,
            search_submitted: String::new(),
            search_loading: false,
            search_results: Vec::new(),
            search_error: None,
            search_truncated: false,
            search_jump: None,
            history_requested: false,
            history_loading: false,
            detail_loading: None,
            detail_errors: HashMap::new(),
            detail_cache: HashMap::new(),
        }
    }
}

/// Where the remote tree stands.
enum TreeState {
    Loading,
    Loaded,
    Error(String),
}

/// A drag-pan of the file-tab strip: where the pointer started and the
/// scroll offset then, and whether it moved far enough to be a drag rather
/// than a click.
#[derive(Clone, Copy)]
struct TabDrag {
    start_x: f32,
    start_offset: f32,
    moved: bool,
}

/// What a tab holds: the file's content once it has arrived, or the
/// loading/error state until then.
#[derive(Clone, Debug, PartialEq)]
enum TabContent {
    Loading,
    Ready(FileContent),
    Error(String),
}

/// One open file: its path, its name, and its content as it was read.
#[derive(Clone)]
struct OpenTab {
    path: String,
    name: String,
    content: TabContent,
}

impl FilesView {
    /// A tab with no repository open.
    pub fn new() -> FilesView {
        FilesView::default()
    }

    /// The local repository whose tree is shown, if a local one is.
    ///
    /// A remote repository is open too -- [`Self::is_open`] answers that --
    /// but it has no path on this machine, and a caller that needs one is
    /// a caller that cannot be answered for it.
    pub fn repo(&self) -> Option<&Path> {
        match &self.repo_data {
            Some(RepoData::Local(root)) => Some(root.as_path()),
            _ => None,
        }
    }

    /// Whether any repository, local or remote, is open.
    pub fn is_open(&self) -> bool {
        self.repo_data.is_some()
    }

    /// Whether the open repository is browsed remotely rather than read
    /// from disk.
    pub fn is_remote(&self) -> bool {
        matches!(self.repo_data, Some(RepoData::Remote(_)))
    }

    /// Whether the remote repository `account`/`full_name` is the one
    /// open: the same repository name under another account is another
    /// repository, and a browser that could not tell them apart would
    /// browse one with the other's token (R8).
    pub fn is_repo(&self, account: &str, full_name: &str) -> bool {
        matches!(
            &self.repo_data,
            Some(RepoData::Remote(state))
                if state.account == account && state.full_name == full_name
        )
    }

    /// Clears everything the previous repository was showing. Called by
    /// both opens, so switching from local to remote (or between remotes)
    /// leaves nothing of the old one behind (R8).
    fn reset(&mut self) {
        self.repo_data = None;
        self.expanded.clear();
        self.tabs.clear();
        self.active = None;
        self.panel = Panel::Files;
        self.search_query.clear();
        self.search_loaded_for.clear();
        self.search_results.clear();
        self.history.clear();
        self.history_loaded = false;
        self.history_error = None;
        self.history_selected = None;
        self.history_file = None;
        self.history_diff.clear();
        self.history_diff_error = None;
        self.search_file.clear();
        self.folded.clear();
        self.pending_scroll = None;
        self.new_file_in = None;
        self.new_file_name.clear();
        self.pending_tab_scroll = None;
        self.tab_drag = None;
        self.tab_strip_rect = None;
        self.tab_scroll_x = 0.0;
        self.git_status.clear();
    }

    /// Opens `repo`'s working tree, starting from its top level.
    ///
    /// A repository opens on its README, as GitHub's own page does: the
    /// first question about a repository is "what is it?", and the README
    /// is where its author answered it. No README, no preselection -- the
    /// tree is the answer then.
    pub fn open(&mut self, repo: &Path) {
        self.reset();
        self.repo_data = Some(RepoData::Local(repo.to_path_buf()));
        self.git_status = git_status(repo);
        if let Some(readme) = files::find_readme(repo) {
            self.open_file(&readme);
        }
    }

    /// Opens a remote repository: its tree is asked for on the worker, and
    /// the README is opened when the tree lands. Nothing is cloned and
    /// nothing is written (R12).
    pub fn open_remote(
        &mut self,
        config_path: PathBuf,
        account: String,
        full_name: String,
        waker: Option<cpui::Waker>,
    ) {
        self.reset();
        let session = crate::remote_session::spawn_remote_session(
            config_path,
            account.clone(),
            full_name.clone(),
            waker,
        );
        self.begin_remote(session, account, full_name);
    }

    /// The test entry: the same open, over an injected transport and a
    /// scripted runner, so no network, gh or keychain is touched.
    #[cfg(test)]
    pub fn open_remote_with(
        &mut self,
        config_path: PathBuf,
        account: String,
        full_name: String,
        waker: Option<cpui::Waker>,
        transport: std::sync::Arc<dyn crate::remote_http::HttpTransport>,
    ) {
        self.reset();
        let session = crate::remote_session::spawn_test_session(
            config_path,
            account.clone(),
            full_name.clone(),
            waker,
            transport,
        );
        self.begin_remote(session, account, full_name);
    }

    /// A remote open with no accounts file to read: the tree is an error
    /// that says so, not an empty tree that pretends the repository has
    /// nothing in it (R8).
    pub fn open_remote_without_config(&mut self, account: String, full_name: String) {
        self.reset();
        self.repo_data = Some(RepoData::Remote(Box::new(RemoteRepoState::failed(
            account,
            full_name,
            crate::i18n::t("没有可用的账号配置文件").to_string(),
        ))));
    }

    fn begin_remote(
        &mut self,
        session: crate::remote_session::RemoteSession,
        account: String,
        full_name: String,
    ) {
        session.request(crate::remote_session::RemoteRequest::Tree);
        self.repo_data = Some(RepoData::Remote(Box::new(RemoteRepoState::open(
            session, account, full_name,
        ))));
    }

    /// Asks for the commit list the first time the history panel is shown
    /// for a remote repository. Local history stays synchronous git.
    fn request_remote_history_if_needed(&mut self) {
        if let Some(RepoData::Remote(state)) = &mut self.repo_data {
            if !state.history_requested {
                state.history_requested = true;
                state.history_loading = true;
                if let Some(session) = &state.session {
                    session.request(crate::remote_session::RemoteRequest::Commits);
                }
            }
        }
    }

    /// Whether the remote commit list is loading.
    fn remote_history_loading(&self) -> bool {
        matches!(
            &self.repo_data,
            Some(RepoData::Remote(state)) if state.history_loading
        )
    }

    /// The commit detail being loaded, when one is.
    fn remote_detail_loading(&self) -> Option<String> {
        match &self.repo_data {
            Some(RepoData::Remote(state)) => state.detail_loading.clone(),
            _ => None,
        }
    }

    /// Selects a commit: locally by reading its diff now, remotely by
    /// asking for (or reusing) its detail and then showing the first file.
    pub fn select_commit(&mut self, commit_index: usize) {
        if !self.is_remote() {
            self.select_history_file(commit_index, 0);
            return;
        }
        let Some(commit) = self.history.get(commit_index) else {
            return;
        };
        let sha = commit.sha.clone();
        self.history_selected = Some(commit_index);
        self.history_file = None;
        self.history_diff.clear();
        self.history_diff_error = None;
        let cached = match &mut self.repo_data {
            Some(RepoData::Remote(state)) => {
                if let Some(error) = state.detail_errors.get(&sha) {
                    self.history_diff_error = Some(error.clone());
                }
                state.detail_cache.get(&sha).cloned()
            }
            _ => None,
        };
        if let Some(detail) = cached {
            self.apply_commit_detail(&sha, &detail);
            return;
        }
        if self.history_diff_error.is_some() {
            return;
        }
        if let Some(RepoData::Remote(state)) = &mut self.repo_data {
            state.detail_loading = Some(sha.clone());
            if let Some(session) = &state.session {
                session.request(crate::remote_session::RemoteRequest::CommitDetail(sha));
            }
        }
    }

    /// Applies a loaded commit detail to the history list, and selects its
    /// first file when the commit it belongs to is the selected one.
    fn apply_commit_detail(&mut self, sha: &str, detail: &crate::remote_repo::RemoteCommitDetail) {
        let position = self.history.iter().position(|commit| commit.sha == sha);
        if let Some(index) = position {
            let commit = &mut self.history[index];
            commit.files = detail.files.clone();
            commit.detail_loaded = true;
            commit.truncated = detail.truncated;
            if self.history_selected == Some(index) {
                self.history_file = Some(0);
                self.set_remote_file_diff(sha, 0);
            }
        }
    }

    /// Shows one file of a loaded remote commit: its patch parsed into the
    /// split diff, or the honest note that the provider gave no patch.
    fn set_remote_file_diff(&mut self, sha: &str, file_index: usize) {
        let patch = match &self.repo_data {
            Some(RepoData::Remote(state)) => state
                .detail_cache
                .get(sha)
                .and_then(|detail| detail.patches.get(file_index).cloned())
                .flatten(),
            _ => None,
        };
        match patch {
            Some(patch) => self.history_diff = crate::history::parse_diff(&patch),
            None => {
                self.history_diff = vec![crate::history::DiffLine::Note(
                    crate::i18n::t("这个文件在提交里没有文本差异").to_string(),
                )]
            }
        }
    }

    /// Submits the search panel's query to the remote worker. One request
    /// per submit, never one per keystroke: the search APIs are rate-limited
    /// endpoints of their own.
    fn submit_remote_search(&mut self) {
        let query = self.search_query.trim().to_string();
        if query.is_empty() {
            self.clear_remote_search();
            return;
        }
        if let Some(RepoData::Remote(state)) = &mut self.repo_data {
            state.search_submitted = query.clone();
            state.search_loading = true;
            state.search_error = None;
            state.search_results.clear();
            state.search_truncated = false;
            state.search_jump = None;
            if let Some(session) = &state.session {
                session.request(crate::remote_session::RemoteRequest::Search(query));
            }
        }
    }

    /// Clears the remote search state (an empty query, or a new repository).
    fn clear_remote_search(&mut self) {
        if let Some(RepoData::Remote(state)) = &mut self.repo_data {
            state.search_submitted.clear();
            state.search_loading = false;
            state.search_results.clear();
            state.search_error = None;
            state.search_truncated = false;
            state.search_jump = None;
        }
    }

    /// Applies every event the worker has produced. Returns whether
    /// anything changed, so the caller knows a frame is worth asking for.
    pub fn poll_remote(&mut self) -> bool {
        let events = match &self.repo_data {
            Some(RepoData::Remote(state)) => state
                .session
                .as_ref()
                .map(|session| session.drain_events())
                .unwrap_or_default(),
            _ => return false,
        };
        let mut changed = false;
        for event in events {
            changed |= self.apply_remote_event(event);
        }
        changed
    }

    /// Applies one worker event. An event from another session (the
    /// repository was switched before it landed) is discarded rather than
    /// applied to the new one (R8).
    fn apply_remote_event(&mut self, event: crate::remote_session::RemoteEvent) -> bool {
        let generation = event.generation();
        match event {
            crate::remote_session::RemoteEvent::Tree { result, .. } => {
                let mut readme = None;
                if let Some(RepoData::Remote(state)) = &mut self.repo_data {
                    if state.generation != generation {
                        return false;
                    }
                    match result {
                        Ok(tree) => {
                            state.branch = Some(tree.branch.clone());
                            state.truncated = tree.truncated;
                            state.entries = tree.entries.clone();
                            state.tree = TreeState::Loaded;
                            readme = crate::remote_repo::find_readme_in_entries(&state.entries);
                        }
                        Err(error) => state.tree = TreeState::Error(error.message),
                    }
                }
                if let Some(readme) = readme {
                    self.open_file(&readme);
                }
                true
            }
            crate::remote_session::RemoteEvent::File { path, result, .. } => {
                let jump = if let Some(RepoData::Remote(state)) = &mut self.repo_data {
                    if state.generation != generation {
                        return false;
                    }
                    state
                        .search_jump
                        .take()
                        .filter(|(jump_path, _, _)| *jump_path == path)
                } else {
                    return false;
                };
                let Some(index) = self.tabs.iter().position(|tab| tab.path == path) else {
                    return false;
                };
                match result {
                    Ok(content) => {
                        let target_line = jump.as_ref().and_then(|(_, query, line)| match line {
                            Some(line) => Some(line.saturating_sub(1)),
                            None => files::find_line_in_content(&content, query.as_str())
                                .map(|line| line.saturating_sub(1)),
                        });
                        self.tabs[index].content = TabContent::Ready(content);
                        if let Some((_, query, _)) = jump {
                            self.search_file = query;
                            self.pending_scroll = target_line;
                        }
                    }
                    Err(error) => self.tabs[index].content = TabContent::Error(error.message),
                }
                true
            }
            crate::remote_session::RemoteEvent::Search { query, result, .. } => {
                if let Some(RepoData::Remote(state)) = &mut self.repo_data {
                    if state.generation != generation || query != state.search_submitted {
                        return false;
                    }
                    state.search_loading = false;
                    match result {
                        Ok(result) => {
                            state.search_results = result.hits;
                            state.search_truncated = result.truncated;
                            state.search_error = None;
                        }
                        Err(error) => {
                            state.search_results.clear();
                            state.search_truncated = false;
                            state.search_error = Some(remote_search_error_message(&error));
                        }
                    }
                }
                true
            }
            crate::remote_session::RemoteEvent::Commits { result, .. } => {
                if let Some(RepoData::Remote(state)) = &mut self.repo_data {
                    if state.generation != generation {
                        return false;
                    }
                    state.history_loading = false;
                    match result {
                        Ok(commits) => {
                            self.history_error = None;
                            self.history = commits
                                .into_iter()
                                .map(|commit| crate::history::Commit {
                                    sha: commit.sha,
                                    short: commit.short,
                                    author: commit.author,
                                    when: commit.when,
                                    summary: commit.summary,
                                    files: Vec::new(),
                                    stats: commit.stats,
                                    detail_loaded: false,
                                    truncated: false,
                                })
                                .collect();
                        }
                        Err(error) => {
                            self.history.clear();
                            self.history_error = Some(error.message);
                        }
                    }
                }
                true
            }
            crate::remote_session::RemoteEvent::CommitDetail { sha, result, .. } => {
                let selected_sha = self
                    .history_selected
                    .and_then(|index| self.history.get(index))
                    .map(|commit| commit.sha.clone());
                let mut apply = None;
                let mut selected_error = None;
                if let Some(RepoData::Remote(state)) = &mut self.repo_data {
                    if state.generation != generation {
                        return false;
                    }
                    if state.detail_loading.as_deref() == Some(sha.as_str()) {
                        state.detail_loading = None;
                    }
                    match result {
                        Ok(detail) => {
                            state.detail_errors.remove(&sha);
                            state.detail_cache.insert(sha.clone(), detail.clone());
                            if selected_sha.as_deref() == Some(sha.as_str()) {
                                apply = Some(detail);
                            }
                        }
                        Err(error) => {
                            state
                                .detail_errors
                                .insert(sha.clone(), error.message.clone());
                            if selected_sha.as_deref() == Some(sha.as_str()) {
                                selected_error = Some(error.message);
                            }
                        }
                    }
                }
                if let Some(detail) = apply {
                    self.apply_commit_detail(&sha, &detail);
                }
                if let Some(error) = selected_error {
                    self.history_diff_error = Some(error);
                }
                true
            }
        }
    }

    /// Selects a commit's file and loads its diff: the history panel's
    /// single click action. A file index out of range keeps the commit
    /// selected with an empty diff message instead of panicking.
    pub fn select_history_file(&mut self, commit_index: usize, file_index: usize) {
        if self.is_remote() {
            let Some(commit) = self.history.get(commit_index) else {
                return;
            };
            let sha = commit.sha.clone();
            self.history_selected = Some(commit_index);
            self.history_diff.clear();
            self.history_diff_error = None;
            if commit.files.get(file_index).is_none() {
                self.history_file = None;
                return;
            }
            self.history_file = Some(file_index);
            self.set_remote_file_diff(&sha, file_index);
            return;
        }
        let Some(commit) = self.history.get(commit_index) else {
            return;
        };
        let sha = commit.sha.clone();
        let file = commit.files.get(file_index).cloned();
        self.history_selected = Some(commit_index);
        self.history_diff.clear();
        self.history_diff_error = None;
        let Some(file) = file else {
            self.history_file = None;
            return;
        };
        self.history_file = Some(file_index);
        let Some(repo) = self.repo().map(Path::to_path_buf) else {
            return;
        };
        match crate::history::file_diff(&repo, &sha, &file.path) {
            Ok(patch) => self.history_diff = crate::history::parse_diff(&patch),
            Err(error) => self.history_diff_error = Some(error),
        }
    }

    /// Opens `path` as a tab: the file's contents read now (local) or
    /// asked for on the worker (remote), the tab made active, and the
    /// tree's directories on the way to it expanded so the file is
    /// visible where it lives (as an editor reveals it).
    #[cfg(test)]
    pub fn open_file_for_test(&mut self, path: &str) {
        self.open_file(path);
    }

    fn open_file(&mut self, path: &str) {
        let name = path.rsplit('/').next().unwrap_or(path).to_string();
        // Already open: just bring its tab forward.
        if let Some(index) = self.tabs.iter().position(|tab| tab.path == path) {
            self.active = Some(index);
            self.pending_tab_scroll = Some(index);
            return;
        }
        let content = match &self.repo_data {
            Some(RepoData::Local(root)) => TabContent::Ready(files::read_file_at(root, path)),
            Some(RepoData::Remote(state)) => {
                if let Some(session) = &state.session {
                    session.request(crate::remote_session::RemoteRequest::File(path.to_string()));
                }
                TabContent::Loading
            }
            None => TabContent::Ready(FileContent::Text {
                lines: Vec::new(),
                truncated: false,
            }),
        };
        self.tabs.push(OpenTab {
            path: path.to_string(),
            name,
            content,
        });
        self.active = Some(self.tabs.len() - 1);
        self.pending_tab_scroll = self.active;
        self.reveal_in_tree(path);
    }

    /// Expands the directories from the repository's root down to `path`'s
    /// parent, so the tree shows the file.
    fn reveal_in_tree(&mut self, path: &str) {
        let mut parent = path.rsplit_once('/').map(|(parent, _)| parent);
        while let Some(dir) = parent {
            self.expanded.insert(dir.to_string());
            parent = dir.rsplit_once('/').map(|(parent, _)| parent);
        }
    }

    /// The active tab, if any.
    fn active_tab(&self) -> Option<&OpenTab> {
        self.active.and_then(|index| self.tabs.get(index))
    }

    /// Closes the tab at `index`; the neighbour becomes active when the
    /// closed one was.
    fn close_tab(&mut self, index: usize) {
        if index >= self.tabs.len() {
            return;
        }
        let was_active = self.active == Some(index);
        self.tabs.remove(index);
        if self.tabs.is_empty() {
            self.active = None;
        } else if was_active {
            self.active = Some(index.min(self.tabs.len() - 1));
        } else if let Some(active) = self.active {
            if active > index {
                self.active = Some(active - 1);
            }
        }
        self.pending_tab_scroll = self.active;
    }
}

/// The repository's git status, as `git status --porcelain` answered:
/// each changed path (from the repository's root) and its two-letter
/// state. Empty when git is not there or the directory is not a
/// repository -- a tree without git knowledge is a tree, not an error
/// (R8).
fn git_status(repo: &Path) -> HashMap<String, String> {
    let output = std::process::Command::new("git")
        .args(["status", "--porcelain"])
        .current_dir(repo)
        .output();
    let Ok(output) = output else {
        return HashMap::new();
    };
    if !output.status.success() {
        return HashMap::new();
    }
    let text = String::from_utf8_lossy(&output.stdout);
    let mut status = HashMap::new();
    for line in text.lines() {
        // `XY path`, or `XY orig -> path` for renames; the state is the
        // two letters, the path is the last word.
        if line.len() < 4 {
            continue;
        }
        let state = line[..2].to_string();
        let path = line[3..]
            .rsplit(" -> ")
            .next()
            .unwrap_or(&line[3..])
            .trim_matches('"');
        status.insert(path.to_string(), state);
    }
    status
}

/// The files panel: the repository tree, expandable and with its
/// context menu (new file / reveal in Finder / copy path), plus the
/// inline new-file row when the context menu asked for it.
fn render_file_tree(
    ui: &mut Ui<'_>,
    view: &mut FilesView,
    root: Option<&Path>,
    inspector: &mut crate::inspector::Inspector,
) {
    let theme = ui.theme();
    let rows = match root {
        Some(root) => files::flatten(root, &view.expanded),
        None => match &view.repo_data {
            Some(RepoData::Remote(state)) => {
                crate::remote_repo::flatten_remote_tree(&state.entries, &view.expanded)
            }
            _ => Vec::new(),
        },
    };
    // The new-file row, when the tree's context menu asked: the
    // name typed here, and the file made in the directory the
    // menu was on -- inline, where the file will be.
    if let (Some(repo), Some(dir)) = (root, view.new_file_in.clone()) {
        ui.row().w_fill().gap(4).items_center().children(|ui| {
            let submitted = ui
                .text_input(&mut view.new_file_name)
                .placeholder("新文件名")
                .small()
                .w_fill()
                .submitted();
            let create = ui.button("创建").small().primary().clicked() || submitted;
            let cancel = ui.button("取消").small().ghost().clicked();
            if create {
                let name = view.new_file_name.trim().to_string();
                if !name.is_empty() && !name.contains('/') {
                    let target = repo.join(&dir).join(&name);
                    if !target.exists() {
                        std::fs::write(&target, "").ok();
                    }
                    view.new_file_in = None;
                    view.new_file_name.clear();
                    let relative = if dir.is_empty() {
                        name.clone()
                    } else {
                        format!("{dir}/{name}")
                    };
                    view.open_file(&relative);
                }
            }
            if cancel {
                view.new_file_in = None;
                view.new_file_name.clear();
            }
        });
    }
    ui.list(rows.len())
        .row_height(ROW_HEIGHT)
        .w(TREE_WIDTH)
        .h_fill()
        .show(|ui, index| {
            let row = &rows[index];
            let selected = view
                .active_tab()
                .is_some_and(|tab| tab.path == row.entry.path);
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
                .hover(|s| {
                    if !selected {
                        s.bg(crate::theme::hover_row(theme.is_dark()))
                    } else {
                        s
                    }
                })
                .children_with_response(|ui| {
                    ui.column().w(row.depth as f32 * INDENT);
                    // The icon, by what the file is: a Rust file
                    // from a JSON one, a Dockerfile from a lock --
                    // the eye finds its file by shape before it
                    // reads the name (winc's own way of telling
                    // them apart).
                    let icon = if row.entry.is_dir {
                        if row.expanded {
                            crate::material_icons::MaterialIcon::FolderOpen
                        } else {
                            crate::material_icons::MaterialIcon::Folder
                        }
                    } else {
                        crate::file_icons::material_for(row.entry.name.as_str())
                    };
                    let ink = if row.entry.is_dir {
                        crate::file_icons::folder_color()
                    } else {
                        crate::file_icons::color_for(&row.entry.name)
                    };
                    crate::material_icons::paint_icon(ui, icon, 16.0, ink);
                    // The name, in the colour of its git state:
                    // changed orange, added green, untracked
                    // grey -- the tree answers "what have I
                    // touched?" before the file is even opened
                    // (winc's own way of marking the tree).
                    let state = view.git_status.get(&row.entry.path);
                    let name = ui.text(row.entry.name.as_str()).truncate();
                    match state.map(String::as_str) {
                        Some("M ") | Some(" M") | Some("MM") => name.text_color(theme.warning),
                        Some("A ") | Some("AM") => name.text_color(theme.success),
                        Some("??") => name.text_color(theme.muted_foreground),
                        _ => name,
                    };
                });
            inspector.add(
                if row.entry.is_dir {
                    crate::i18n::t("文件树目录")
                } else {
                    crate::i18n::t("文件树文件")
                },
                row.entry.name.clone(),
                response.rect(),
            );
            if response.clicked() {
                if row.entry.is_dir {
                    if !view.expanded.remove(&row.entry.path) {
                        view.expanded.insert(row.entry.path.clone());
                    }
                } else {
                    view.open_file(&row.entry.path);
                }
            }
            // The row's context menu, as winc's tree has: the
            // file's own actions, on the file. A remote tree has none of
            // them -- there is no working tree to make files in or reveal
            // (R12).
            if let Some(repo) = root {
                ui.context_menu(&response).children(|ui| {
                    if ui.menu_item(crate::i18n::t("新建文件")).clicked() {
                        let dir = if row.entry.is_dir {
                            row.entry.path.clone()
                        } else {
                            row.entry
                                .path
                                .rsplit_once('/')
                                .map(|(parent, _)| parent.to_string())
                                .unwrap_or_default()
                        };
                        view.new_file_in = Some(dir);
                        view.new_file_name.clear();
                    }
                    if ui.menu_item(crate::i18n::t("在访达中显示")).clicked() {
                        std::process::Command::new("open")
                            .arg("-R")
                            .arg(repo.join(&row.entry.path))
                            .spawn()
                            .ok();
                    }
                    if ui.menu_item(crate::i18n::t("复制路径")).clicked() {
                        if let Ok(mut child) = std::process::Command::new("pbcopy")
                            .stdin(std::process::Stdio::piped())
                            .spawn()
                        {
                            use std::io::Write;
                            if let Some(stdin) = child.stdin.as_mut() {
                                let _ = stdin.write_all(
                                    repo.join(&row.entry.path).display().to_string().as_bytes(),
                                );
                            }
                        }
                    }
                });
            }
        });
}

/// The search panel over a remote repository: submit on Enter or the
/// button, one request at a time, with the provider's answer, cap and
/// failures each said in its own words (R8).
fn render_remote_search(ui: &mut Ui<'_>, view: &mut FilesView, submitted: bool) {
    let theme = ui.theme();
    if submitted {
        view.submit_remote_search();
    }
    let query = view.search_query.trim().to_string();
    if query.is_empty() {
        view.clear_remote_search();
        ui.text(crate::i18n::t("输入关键词搜索仓库文件内容"))
            .muted()
            .text_sm();
        return;
    }
    let state = match &mut view.repo_data {
        Some(RepoData::Remote(state)) => state,
        _ => return,
    };
    if state.search_loading {
        ui.text(crate::i18n::t("搜索中…")).muted().text_sm();
        return;
    }
    if let Some(error) = state.search_error.clone() {
        ui.text(error).text_color(theme.danger).text_sm();
        return;
    }
    if state.search_submitted != query {
        ui.text(crate::i18n::t("输入关键词搜索仓库文件内容"))
            .muted()
            .text_sm();
        return;
    }
    if state.search_results.is_empty() {
        ui.text(crate::i18n::t("没有匹配的行")).muted().text_sm();
        return;
    }
    if state.search_truncated {
        ui.text(crate::i18n::fill(
            crate::i18n::t("仅显示前 {} 条结果"),
            &[crate::i18n::arg(&100)],
        ))
        .text_color(theme.warning)
        .text_size(11.0);
    }
    let hits = state.search_results.clone();
    ui.list(hits.len())
        .row_height(40.0)
        .w(TREE_WIDTH)
        .h_fill()
        .show(|ui, index| {
            let hit = &hits[index];
            let (_, response) = ui
                .row()
                .w_fill()
                .h_fill()
                .gap(6)
                .items_center()
                .px(4)
                .hover(|s| s.bg(crate::theme::hover_row(theme.is_dark())))
                .children_with_response(|ui| {
                    let name = hit.path.rsplit('/').next().unwrap_or(&hit.path).to_string();
                    crate::material_icons::paint_icon(
                        ui,
                        crate::file_icons::material_for(&name),
                        14.0,
                        crate::file_icons::color_for(&name),
                    );
                    ui.column().w_fill().gap(1).children(|ui| {
                        ui.row().w_fill().gap(4).items_center().children(|ui| {
                            ui.text(name).text_sm().truncate();
                            let line = hit
                                .line
                                .map(|line| line.to_string())
                                .unwrap_or_else(|| "-".to_string());
                            ui.text(format!("{}:{}", hit.path, line))
                                .muted()
                                .text_size(10.0)
                                .truncate();
                        });
                        ui.text(hit.snippet.clone())
                            .muted()
                            .text_size(11.0)
                            .truncate();
                    });
                });
            if response.clicked() {
                let path = hit.path.clone();
                let line = hit.line;
                let query = view.search_query.trim().to_string();
                if let Some(RepoData::Remote(state)) = &mut view.repo_data {
                    state.search_jump = Some((path.clone(), query.clone(), line));
                }
                view.search_file = query;
                view.folded.retain(|(folded, _)| folded != &path);
                view.pending_scroll = line.map(|line| line.saturating_sub(1));
                view.open_file(&path);
            }
        });
}

/// The search panel: a query box over the repository's tracked and
/// untracked-but-not-ignored text files, listing matching lines; clicking
/// a hit opens the file at that line in the preview (the match is marked
/// by the preview's own find).
fn render_search_panel(
    ui: &mut Ui<'_>,
    view: &mut FilesView,
    root: Option<&Path>,
    inspector: &mut crate::inspector::Inspector,
) {
    let theme = ui.theme();
    let mut submitted = false;
    ui.row().w_fill().gap(4).items_center().children(|ui| {
        submitted = ui
            .text_input(&mut view.search_query)
            .placeholder(crate::i18n::t("搜索仓库内容"))
            .small()
            .w_fill()
            .submitted();
        if ui.button(crate::i18n::t("搜索")).small().clicked() {
            submitted = true;
        }
    });
    let Some(repo) = root else {
        render_remote_search(ui, view, submitted);
        return;
    };
    if view.search_loaded_for != view.search_query {
        view.search_results = files::search(repo, &view.search_query, 200);
        view.search_loaded_for = view.search_query.clone();
    }
    if view.search_query.trim().is_empty() {
        ui.text(crate::i18n::t("输入关键词搜索仓库文件内容"))
            .muted()
            .text_sm();
        return;
    }
    if view.search_results.is_empty() {
        ui.text(crate::i18n::t("没有匹配的行")).muted().text_sm();
        return;
    }
    let hits = view.search_results.clone();
    ui.text(crate::i18n::fill(
        crate::i18n::t("{} 条匹配"),
        &[crate::i18n::arg(&hits.len())],
    ))
    .muted()
    .text_size(11.0);
    ui.list(hits.len())
        .row_height(40.0)
        .w(TREE_WIDTH)
        .h_fill()
        .show(|ui, index| {
            let hit = &hits[index];
            let (_, response) = ui
                .row()
                .w_fill()
                .h_fill()
                .gap(6)
                .items_center()
                .px(4)
                .hover(|s| s.bg(crate::theme::hover_row(theme.is_dark())))
                .children_with_response(|ui| {
                    let name = hit
                        .relative
                        .rsplit('/')
                        .next()
                        .unwrap_or(&hit.relative)
                        .to_string();
                    crate::material_icons::paint_icon(
                        ui,
                        crate::file_icons::material_for(&name),
                        14.0,
                        crate::file_icons::color_for(&name),
                    );
                    ui.column().w_fill().gap(1).children(|ui| {
                        ui.row().w_fill().gap(4).items_center().children(|ui| {
                            ui.text(name).text_sm().truncate();
                            ui.text(format!("{}:{}", hit.relative, hit.line))
                                .muted()
                                .text_size(10.0)
                                .truncate();
                        });
                        ui.text(hit.text.clone()).muted().text_size(11.0).truncate();
                    });
                });
            inspector.add(
                crate::i18n::t("搜索结果"),
                format!("{}:{}", hit.relative, hit.line),
                response.rect(),
            );
            if response.clicked() {
                view.open_file(&hit.relative);
                view.search_file = view.search_query.trim().to_string();
                view.folded.retain(|(path, _)| path != &hit.relative);
                view.pending_scroll = Some(hit.line.saturating_sub(1));
            }
        });
}

/// One row of the history panel's list: a commit, or (under the selected
/// commit) one of its changed files.
#[derive(Clone, Copy)]
enum HistoryRow {
    Commit(usize),
    File(usize, usize),
}

/// The history panel: the last commits, the selected commit's changed
/// files with their line counts; clicking a file loads its diff for the
/// right pane.
fn render_history_panel(
    ui: &mut Ui<'_>,
    view: &mut FilesView,
    root: Option<&Path>,
    inspector: &mut crate::inspector::Inspector,
) {
    let theme = ui.theme();
    if let Some(repo) = root {
        if !view.history_loaded {
            view.history_loaded = true;
            match crate::history::log(repo, 60) {
                Ok(commits) => {
                    view.history = commits;
                    view.history_error = None;
                }
                Err(error) => {
                    view.history.clear();
                    view.history_error = Some(error);
                }
            }
        }
    } else {
        // The remote commit list is asked for the first time the panel is
        // shown; it lands through the worker's event, never on the frame
        // loop (R15).
        view.request_remote_history_if_needed();
        if view.remote_history_loading() {
            ui.text(crate::i18n::t("加载中…")).muted().text_sm();
            return;
        }
    }
    if let Some(error) = &view.history_error {
        ui.text(error.clone()).text_color(theme.danger).text_sm();
        return;
    }
    if view.history.is_empty() {
        ui.text(crate::i18n::t("没有提交历史")).muted().text_sm();
        return;
    }
    let mut rows = Vec::new();
    for (ci, commit) in view.history.iter().enumerate() {
        rows.push(HistoryRow::Commit(ci));
        if view.history_selected == Some(ci) {
            for fi in 0..commit.files.len() {
                rows.push(HistoryRow::File(ci, fi));
            }
        }
    }
    ui.list(rows.len())
        .row_height(38.0)
        .w(TREE_WIDTH)
        .h_fill()
        .show(|ui, index| match rows[index] {
            HistoryRow::Commit(ci) => {
                let commit = &view.history[ci];
                let selected = view.history_selected == Some(ci);
                let (_, response) = ui
                    .row()
                    .w_fill()
                    .h_fill()
                    .gap(6)
                    .items_center()
                    .px(4)
                    .bg(if selected {
                        theme.selection
                    } else {
                        cpui::Color::hex(0).alpha(0.0)
                    })
                    .hover(|s| {
                        if selected {
                            s
                        } else {
                            s.bg(crate::theme::hover_row(theme.is_dark()))
                        }
                    })
                    .children_with_response(|ui| {
                        ui.column().w_fill().gap(1).children(|ui| {
                            ui.text(commit.summary.clone()).text_sm().truncate();
                            ui.row().gap(6).children(|ui| {
                                ui.text(commit.short.clone())
                                    .mono()
                                    .text_size(10.0)
                                    .text_color(theme.muted_foreground);
                                ui.text(format!("{} · {}", commit.author, commit.when))
                                    .muted()
                                    .text_size(10.0)
                                    .truncate();
                                ui.spacer();
                                if commit.added() > 0 {
                                    ui.text(format!("+{}", commit.added()))
                                        .text_size(10.0)
                                        .text_color(theme.success);
                                }
                                if commit.deleted() > 0 {
                                    ui.text(format!("-{}", commit.deleted()))
                                        .text_size(10.0)
                                        .text_color(theme.danger);
                                }
                            });
                        });
                    });
                inspector.add(
                    crate::i18n::t("历史提交"),
                    commit.short.clone(),
                    response.rect(),
                );
                if response.clicked() && view.history_selected != Some(ci) {
                    view.select_commit(ci);
                }
            }
            HistoryRow::File(ci, fi) => {
                let commit = &view.history[ci];
                let file = &commit.files[fi];
                let selected = view.history_file == Some(fi);
                let (_, response) = ui
                    .row()
                    .w_fill()
                    .h_fill()
                    .gap(6)
                    .items_center()
                    .pl(18.0)
                    .pr(4)
                    .bg(if selected {
                        theme.selection
                    } else {
                        cpui::Color::hex(0).alpha(0.0)
                    })
                    .hover(|s| {
                        if selected {
                            s
                        } else {
                            s.bg(crate::theme::hover_row(theme.is_dark()))
                        }
                    })
                    .children_with_response(|ui| {
                        let name = file
                            .path
                            .rsplit('/')
                            .next()
                            .unwrap_or(&file.path)
                            .to_string();
                        crate::material_icons::paint_icon(
                            ui,
                            crate::file_icons::material_for(&name),
                            14.0,
                            crate::file_icons::color_for(&name),
                        );
                        ui.text(file.path.clone()).text_sm().truncate();
                        ui.spacer();
                        if file.added > 0 {
                            ui.text(format!("+{}", file.added))
                                .text_size(10.0)
                                .text_color(theme.success);
                        }
                        if file.deleted > 0 {
                            ui.text(format!("-{}", file.deleted))
                                .text_size(10.0)
                                .text_color(theme.danger);
                        }
                    });
                inspector.add(
                    crate::i18n::t("历史文件"),
                    file.path.clone(),
                    response.rect(),
                );
                if response.clicked() {
                    view.select_history_file(ci, fi);
                }
            }
        });
}

/// The right pane for the history panel: the selected commit's header,
/// the file path and line counts, and the file's diff with old/new line
/// numbers -- added lines green, removed red, hunk headers blue, context
/// plain.
fn render_history_diff(
    ui: &mut Ui<'_>,
    view: &mut FilesView,
    inspector: &mut crate::inspector::Inspector,
    editor: &crate::settings::EditorSettings,
) {
    let theme = ui.theme();
    let Some(ci) = view.history_selected else {
        ui.text(crate::i18n::t("在左侧选择一次提交查看改动"))
            .muted();
        return;
    };
    let Some(commit) = view.history.get(ci).cloned() else {
        return;
    };
    let file = view
        .history_file
        .and_then(|fi| commit.files.get(fi))
        .cloned();
    if let Some(loading) = view.remote_detail_loading() {
        if loading == commit.sha {
            ui.text(crate::i18n::t("加载中…")).muted().text_sm();
            return;
        }
    }
    if commit.truncated {
        ui.text(crate::i18n::t("提交的改动文件超过上限，仅显示前 300 个"))
            .text_color(theme.warning)
            .text_sm();
    }
    ui.row().w_fill().gap(8).items_center().children(|ui| {
        ui.text(commit.short.clone())
            .mono()
            .text_sm()
            .text_color(theme.muted_foreground);
        ui.text(commit.summary.clone())
            .text_sm()
            .font_semibold()
            .truncate();
        if let Some(file) = &file {
            ui.spacer();
            ui.text(format!("+{}", file.added))
                .text_sm()
                .text_color(theme.success);
            ui.text(format!("-{}", file.deleted))
                .text_sm()
                .text_color(theme.danger);
        }
    });
    if let Some(file) = &file {
        ui.text(file.path.clone()).text_sm().muted().truncate();
    }
    if let Some(error) = &view.history_diff_error {
        ui.text(error.clone()).text_color(theme.danger).text_sm();
        return;
    }
    if view.history_diff.is_empty() {
        ui.text(if file.is_some() {
            crate::i18n::t("这个文件在提交里没有文本差异")
        } else {
            crate::i18n::t("在左侧选择文件查看差异")
        })
        .muted()
        .text_sm();
        return;
    }
    let dark = theme.is_dark();
    let paper = crate::highlight::background(dark);
    let font_size = editor.font_size;
    let line_height = (editor.line_height - 4.0).max(16.0);
    let weight = cpui::FontWeight(editor.font_weight);
    let rows = crate::history::split_rows(&view.history_diff);
    let file_name = file
        .as_ref()
        .map(|file| file.path.clone())
        .unwrap_or_default();
    // One text per row per side (blank where the side has no cell), so the
    // syntax highlighter's row index lines up with the aligned rows.
    let left_lines: Vec<String> = rows
        .iter()
        .map(|row| match row {
            crate::history::DiffRow::Pair {
                left: Some(cell), ..
            } => cell.text.clone(),
            _ => String::new(),
        })
        .collect();
    let right_lines: Vec<String> = rows
        .iter()
        .map(|row| match row {
            crate::history::DiffRow::Pair {
                right: Some(cell), ..
            } => cell.text.clone(),
            _ => String::new(),
        })
        .collect();
    let char_w = font_size * 0.6;
    let gutter_width = gutter_width_for(font_size);
    let max_left = rows
        .iter()
        .filter_map(|row| match row {
            crate::history::DiffRow::Pair {
                left: Some(cell), ..
            } => Some(cell.text.chars().count()),
            _ => None,
        })
        .max()
        .unwrap_or(0);
    let max_right = rows
        .iter()
        .filter_map(|row| match row {
            crate::history::DiffRow::Pair {
                right: Some(cell), ..
            } => Some(cell.text.chars().count()),
            _ => None,
        })
        .max()
        .unwrap_or(0);
    let half_left = (max_left as f32 * char_w + 20.0).max(180.0);
    let half_right = (max_right as f32 * char_w + 20.0).max(180.0);
    let row_width = gutter_width + half_left + 1.0 + gutter_width + half_right;
    let (added_tint, modified_tint, deleted_tint) = diff_tints(dark, paper);
    let (_, response) = ui
        .scroll()
        .both_axes()
        .w_fill()
        .h_fill()
        .rounded(theme.radius)
        .bg(paper)
        .scrollbar(cpui::Scrollbar::Auto)
        .children_with_response(|ui| {
            ui.column().w(row_width).children(|ui| {
                for (index, row) in rows.iter().enumerate() {
                    match row {
                        crate::history::DiffRow::Fold(count) => {
                            ui.row()
                                .w(row_width)
                                .h(22.0)
                                .bg(theme.muted)
                                .justify_center()
                                .items_center()
                                .children(|ui| {
                                    ui.text(crate::i18n::fill(
                                        crate::i18n::t("{} 行未改动"),
                                        &[crate::i18n::arg(&count)],
                                    ))
                                    .text_size(11.0)
                                    .muted();
                                });
                        }
                        crate::history::DiffRow::Hunk(header) => {
                            ui.row()
                                .w(row_width)
                                .h(20.0)
                                .bg(theme.muted)
                                .px(8)
                                .items_center()
                                .children(|ui| {
                                    ui.text(header.clone())
                                        .mono()
                                        .text_size(10.0)
                                        .text_color(theme.muted_foreground);
                                });
                        }
                        crate::history::DiffRow::Note(text) => {
                            ui.row()
                                .w(row_width)
                                .h(line_height)
                                .px(8)
                                .items_center()
                                .children(|ui| {
                                    ui.text(text.clone())
                                        .text_size(font_size)
                                        .text_color(theme.muted_foreground);
                                });
                        }
                        crate::history::DiffRow::Pair { left, right } => {
                            // A removed line paired with an added one is a
                            // modification (blue); a pure addition is green,
                            // a pure deletion grey -- winc's own shades.
                            let modified = left
                                .as_ref()
                                .is_some_and(|c| c.kind == crate::history::CellKind::Removed)
                                && right
                                    .as_ref()
                                    .is_some_and(|c| c.kind == crate::history::CellKind::Added);
                            let left_bg = match left.as_ref().map(|c| c.kind) {
                                Some(crate::history::CellKind::Removed) if modified => {
                                    modified_tint
                                }
                                Some(crate::history::CellKind::Removed) => deleted_tint,
                                _ => paper,
                            };
                            let right_bg = match right.as_ref().map(|c| c.kind) {
                                Some(crate::history::CellKind::Added) if modified => modified_tint,
                                Some(crate::history::CellKind::Added) => added_tint,
                                _ => paper,
                            };
                            ui.row()
                                .w(row_width)
                                .h(line_height)
                                .items_center()
                                .children(|ui| {
                                    diff_number_cell(
                                        ui,
                                        left.as_ref().map(|c| c.number),
                                        gutter_width,
                                        font_size,
                                        line_height,
                                        dark,
                                    );
                                    ui.column()
                                        .w(half_left)
                                        .h_fill()
                                        .bg(left_bg)
                                        .px(6)
                                        .justify_center()
                                        .children(|ui| {
                                            if let Some(cell) = left {
                                                let styled = crate::highlight::line_for(
                                                    dark,
                                                    &file_name,
                                                    index,
                                                    &left_lines,
                                                );
                                                push_diff_cell(
                                                    ui,
                                                    styled,
                                                    &cell.text,
                                                    weight,
                                                    theme.foreground,
                                                    font_size,
                                                    line_height,
                                                );
                                            }
                                        });
                                    ui.column().w(1.0).h_fill().bg(theme.border);
                                    diff_number_cell(
                                        ui,
                                        right.as_ref().map(|c| c.number),
                                        gutter_width,
                                        font_size,
                                        line_height,
                                        dark,
                                    );
                                    ui.column()
                                        .w(half_right)
                                        .h_fill()
                                        .bg(right_bg)
                                        .px(6)
                                        .justify_center()
                                        .children(|ui| {
                                            if let Some(cell) = right {
                                                let styled = crate::highlight::line_for(
                                                    dark,
                                                    &file_name,
                                                    index,
                                                    &right_lines,
                                                );
                                                push_diff_cell(
                                                    ui,
                                                    styled,
                                                    &cell.text,
                                                    weight,
                                                    theme.foreground,
                                                    font_size,
                                                    line_height,
                                                );
                                            }
                                        });
                                });
                        }
                    }
                }
            });
        });
    crate::widgets::boost_wheel_scroll(ui, &response, 3.0);
    inspector.add(
        crate::i18n::t("历史差异区"),
        file.map(|f| f.path.clone()).unwrap_or(commit.short),
        response.rect(),
    );
}

/// The message a failed remote search shows, by why it failed: an
/// unsupported server and a rate limit are actionable on their own, and
/// neither may be reported as "no matches" (R8).
fn remote_search_error_message(error: &crate::remote_http::RemoteError) -> String {
    match error.kind {
        crate::remote_http::RemoteErrorKind::Unsupported => {
            crate::i18n::t("此服务器不支持内容搜索").to_string()
        }
        crate::remote_http::RemoteErrorKind::RateLimit => {
            crate::i18n::t("API 限流，请稍后重试").to_string()
        }
        _ => crate::i18n::fill(
            crate::i18n::t("远程搜索失败：{}"),
            &[crate::i18n::arg(&error.message)],
        ),
    }
}

/// The remote repository's header: the badge that says this is not on the
/// disk, the repository's name, its default branch, and where its tree
/// stands -- loading, partial, or failed. A local repository shows none of
/// this (there is nothing to say).
fn render_remote_header(ui: &mut Ui<'_>, view: &FilesView) {
    let theme = ui.theme();
    let Some(RepoData::Remote(state)) = &view.repo_data else {
        return;
    };
    ui.row()
        .w_fill()
        .gap(8)
        .items_center()
        .px(8)
        .py(6)
        .bg(theme.muted)
        .rounded(theme.radius)
        .children(|ui| {
            ui.text(crate::i18n::t("远程"))
                .text_sm()
                .text_color(theme.foreground);
            ui.text(state.full_name.clone())
                .font_semibold()
                .text_sm()
                .truncate();
            if let Some(branch) = &state.branch {
                ui.text(crate::i18n::fill(
                    crate::i18n::t("默认分支 {}"),
                    &[crate::i18n::arg(branch)],
                ))
                .muted()
                .text_sm();
            }
            ui.spacer();
            match &state.tree {
                TreeState::Loading => {
                    ui.text(crate::i18n::t("加载中…")).muted().text_sm();
                }
                TreeState::Error(message) => {
                    ui.text(message.clone())
                        .text_color(theme.danger)
                        .text_sm()
                        .truncate();
                }
                TreeState::Loaded => {
                    if state.truncated {
                        ui.text(crate::i18n::t("文件树仅显示部分内容"))
                            .text_color(theme.warning)
                            .text_sm();
                    }
                }
            }
        });
}

/// Draws the tab: the header, the tree, and the selected file.
pub fn render(
    ui: &mut Ui<'_>,
    view: &mut FilesView,
    inspector: &mut crate::inspector::Inspector,
    editor: &crate::settings::EditorSettings,
) {
    let theme = ui.theme();

    ui.column().w_fill().h_fill().children(|ui| {
        let local_root = match view.repo_data.as_ref() {
            None => {
                ui.text(crate::i18n::t("从仓库面板打开浏览")).muted();
                return;
            }
            Some(RepoData::Local(root)) => Some(root.clone()),
            Some(RepoData::Remote(_)) => None,
        };
        if view.is_remote() {
            render_remote_header(ui, view);
        }
        let local_root = local_root.as_deref();

        ui.row().w_fill().h_fill().gap(10).children(|ui| {
            // The left panel's three views, switched by the three icon
            // buttons where the tree's search box used to be: the files
            // (tree), the search (its box appears directly below), and the
            // history (the commit list below). The right pane follows the
            // choice. The active icon keeps the outlined treatment so the
            // chosen view is visible before anything is read.
            ui.column()
                .w(TREE_WIDTH)
                .h_fill()
                .pt(6)
                .gap(6)
                .children(|ui| {
                    ui.row()
                        .w_fill()
                        .h(32.0)
                        .pl(6)
                        .pr(6)
                        .gap(8)
                        .items_center()
                        .children(|ui| {
                            for (panel, label, icon) in [
                                (Panel::Files, crate::i18n::t("文件"), IconName::Files),
                                (Panel::Search, crate::i18n::t("搜索"), IconName::Search),
                                (Panel::History, crate::i18n::t("历史"), IconName::History),
                            ] {
                                let button = ui.button(label).icon(icon).icon_only().tooltip(label);
                                let button = if view.panel == panel {
                                    button.outline()
                                } else {
                                    button.ghost()
                                };
                                if button.clicked() {
                                    view.panel = panel;
                                }
                            }
                            ui.spacer();
                        });
                    match view.panel {
                        Panel::Files => render_file_tree(ui, view, local_root, inspector),
                        Panel::Search => render_search_panel(ui, view, local_root, inspector),
                        Panel::History => render_history_panel(ui, view, local_root, inspector),
                    }
                });

            // The tab bar over the pane, as an editor has: one tab per
            // open file, the active one marked -- the tree and the tabs
            // answer the same question ("what am I looking at?") on the
            // two sides of one pane.
            ui.column().w_fill().h_fill().gap(8).children(|ui| {
                if view.panel == Panel::History {
                    render_history_diff(ui, view, inspector, editor);
                } else {
                    if !view.tabs.is_empty() {
                        ui.row().w_fill().gap(2).items_center().children(|ui| {
                            let tabs: Vec<(usize, String, bool)> = view
                                .tabs
                                .iter()
                                .enumerate()
                                .map(|(index, tab)| {
                                    (index, tab.name.clone(), view.active == Some(index))
                                })
                                .collect();
                            let mut closed_this_frame = false;
                            let mut tab_rects: Vec<(f32, f32, f32)> = Vec::new();
                            // Drag-pan on the tab strip: pressing inside the
                            // strip (from the last frame's rect) starts a
                            // drag; moving more than 4px pans the strip and
                            // suppresses the tab click on release.
                            let pointer_now = ui.pointer();
                            let (pressed_now, down_now) = {
                                let input = ui.input();
                                (input.pressed, input.down)
                            };
                            if pressed_now {
                                if let (Some((px, py)), Some(rect)) =
                                    (pointer_now, view.tab_strip_rect)
                                {
                                    if px >= rect.x
                                        && px <= rect.x + rect.w
                                        && py >= rect.y
                                        && py <= rect.y + rect.h
                                    {
                                        view.tab_drag = Some(TabDrag {
                                            start_x: px,
                                            start_offset: view.tab_scroll_x,
                                            moved: false,
                                        });
                                    }
                                }
                            }
                            if down_now {
                                if let (Some(drag), Some((px, _))) =
                                    (view.tab_drag.as_mut(), pointer_now)
                                {
                                    if (px - drag.start_x).abs() > 4.0 {
                                        drag.moved = true;
                                    }
                                }
                            }
                            let drag_moved = view.tab_drag.as_ref().is_some_and(|drag| drag.moved);
                            let (_, scroller) = ui
                                .scroll()
                                .both_axes()
                                .w_fill()
                                .h(36.0)
                                .scrollbar(cpui::Scrollbar::Auto)
                                .children_with_response(|ui| {
                                    ui.row().gap(2).items_center().children(|ui| {
                                        for (index, name, active) in tabs {
                                            // winc's tabs: the active tab wears the
                                            // editor's own paper with normal text, the
                                            // inactive ones are muted on the strip. A
                                            // flat selected-blue block read nothing
                                            // like it.
                                            let paper =
                                                crate::highlight::background(theme.is_dark());
                                            let ground = if active {
                                                paper
                                            } else {
                                                cpui::Color::hex(0).alpha(0.0)
                                            };
                                            let tab = ui
                                                .row()
                                                .gap(6)
                                                .items_center()
                                                .px(8)
                                                .py(4)
                                                .rounded(theme.radius)
                                                .bg(ground)
                                                .hover(|s| {
                                                    if active {
                                                        s
                                                    } else {
                                                        s.bg(crate::theme::hover_row(
                                                            theme.is_dark(),
                                                        ))
                                                    }
                                                })
                                                .children_with_response(|ui| {
                                                    crate::material_icons::paint_icon(
                                                        ui,
                                                        crate::file_icons::material_for(&name),
                                                        14.0,
                                                        crate::file_icons::color_for(&name),
                                                    );
                                                    if active {
                                                        ui.text(name.clone()).text_sm();
                                                    } else {
                                                        ui.text(name.clone()).text_sm().muted();
                                                    }
                                                    if active
                                                        && !drag_moved
                                                        && ui
                                                            .button(crate::i18n::fill(
                                                                crate::i18n::t("关闭 {}"),
                                                                &[crate::i18n::arg(&name)],
                                                            ))
                                                            .icon(IconName::Close)
                                                            .icon_only()
                                                            .ghost()
                                                            .small()
                                                            .tooltip(crate::i18n::t("关闭"))
                                                            .clicked()
                                                    {
                                                        view.close_tab(index);
                                                        closed_this_frame = true;
                                                    }
                                                });
                                            tab_rects.push((
                                                tab.1.rect().x,
                                                tab.1.rect().x + tab.1.rect().w,
                                                tab.1.rect().y,
                                            ));
                                            inspector.add(
                                                crate::i18n::t("标签页"),
                                                name.clone(),
                                                tab.1.rect(),
                                            );
                                            // A click that closed a tab must not also select
                                            // its (now shifted) index -- close_tab already
                                            // picked the neighbour (R8).
                                            if !drag_moved
                                                && !closed_this_frame
                                                && tab.1.clicked()
                                                && view.active != Some(index)
                                            {
                                                view.active = Some(index);
                                                view.pending_tab_scroll = Some(index);
                                            }
                                        }
                                    });
                                });
                            // The scroll response's rect is zero on the
                            // first frame, so use the scroll metrics for
                            // the viewport and the first tab's rect for the
                            // content origin.
                            let metrics = ui.scroll_metrics_x(&scroller);
                            let viewport = metrics.map(|m| m.viewport).unwrap_or(0.0);
                            let current = metrics
                                .map(|m| m.offset)
                                .unwrap_or_else(|| ui.scroll_offset_x(&scroller));
                            let mut scroll_x = current;
                            if let Some(&(first_x, _, first_y)) = tab_rects.first() {
                                let origin_x = first_x + current;
                                if viewport > 0.0 {
                                    view.tab_strip_rect =
                                        Some(cpui::Rect::new(origin_x, first_y, viewport, 36.0));
                                    if let Some(target) = view.pending_tab_scroll.take() {
                                        if let Some(&(x0, x1, _)) = tab_rects.get(target) {
                                            let content_left = x0 + current;
                                            let content_right = x1 + current;
                                            if content_left < current {
                                                scroll_x = (content_left - 4.0).max(0.0);
                                            } else if content_right > current + viewport {
                                                scroll_x =
                                                    (content_right - viewport + 4.0).max(0.0);
                                            }
                                            ui.set_scroll_offset_x(&scroller, scroll_x);
                                        }
                                    }
                                }
                            }
                            let max_x = ui
                                .scroll_metrics_x(&scroller)
                                .map(|metrics| metrics.max_offset())
                                .unwrap_or(f32::INFINITY)
                                .max(0.0);
                            // Wheel over the tab strip scrolls it sideways:
                            // a mouse wheel's vertical notch pans the tabs,
                            // and a trackpad's horizontal delta is followed.
                            let pointer_in_strip = pointer_now.is_some_and(|(px, py)| {
                                view.tab_strip_rect.is_some_and(|bounds| {
                                    px >= bounds.x
                                        && px <= bounds.x + bounds.w
                                        && py >= bounds.y
                                        && py <= bounds.y + bounds.h
                                })
                            });
                            if pointer_in_strip && !drag_moved {
                                let (notch, horizontal) = {
                                    let input = ui.input();
                                    (
                                        if input.scroll_notches {
                                            input.scroll
                                        } else {
                                            0.0
                                        },
                                        input.scroll_x,
                                    )
                                };
                                let delta = -notch * 3.0 - horizontal;
                                if delta != 0.0 {
                                    scroll_x = (scroll_x + delta).clamp(0.0, max_x);
                                    ui.set_scroll_offset_x(&scroller, scroll_x);
                                }
                            }
                            // Drag-pan: the strip follows the pointer.
                            if let Some(drag) = view.tab_drag {
                                if down_now {
                                    if drag.moved {
                                        if let Some((px, _)) = pointer_now {
                                            scroll_x = (drag.start_offset - (px - drag.start_x))
                                                .clamp(0.0, max_x);
                                            ui.set_scroll_offset_x(&scroller, scroll_x);
                                        }
                                    }
                                } else {
                                    view.tab_drag = None;
                                }
                            }
                            view.tab_scroll_x = scroll_x;
                            if matches!(
                                view.active_tab().map(|tab| &tab.content),
                                Some(TabContent::Ready(FileContent::Text {
                                    truncated: true,
                                    ..
                                }))
                            ) {
                                ui.badge(crate::i18n::t("已截断")).tone(cpui::Tone::Warning);
                                ui.column().w(8.0);
                            }
                        });
                    }
                    // The active file, or the invitation to pick one.
                    match view.active_tab().cloned() {
                        None => {
                            ui.text(crate::i18n::t("点一个文件查看内容")).muted();
                        }
                        Some(OpenTab {
                            name,
                            content: TabContent::Loading,
                            ..
                        }) => {
                            ui.text(name).font_semibold();
                            ui.text(crate::i18n::t("加载中…")).muted();
                        }
                        Some(OpenTab {
                            name,
                            content: TabContent::Error(message),
                            ..
                        }) => {
                            ui.text(name).font_semibold();
                            ui.text(message).text_color(theme.danger).text_sm();
                        }
                        Some(OpenTab {
                            name,
                            content: TabContent::Ready(FileContent::Binary),
                            ..
                        }) => {
                            ui.text(name).font_semibold();
                            ui.text(crate::i18n::t("二进制文件")).muted();
                        }
                        Some(OpenTab {
                            path,
                            name,
                            content:
                                TabContent::Ready(FileContent::Text {
                                    lines,
                                    truncated: _,
                                }),
                            ..
                        }) => {
                            // A README (or any markdown) renders, as GitHub's own
                            // page does; everything else is code, highlighted.
                            let is_markdown = {
                                let lower = name.to_lowercase();
                                lower.ends_with(".md") || lower.ends_with(".markdown")
                            };
                            if is_markdown {
                                // A relative link in the README opens inside
                                // the app, as GitHub's own READMEs navigate.
                                let local_root = view.repo().map(Path::to_path_buf);
                                if let Some(path) =
                                    crate::markdown::render(ui, &lines, local_root.as_deref())
                                {
                                    view.open_file(&path);
                                }
                                return;
                            }
                            let file_name = name.clone();
                            // The preview's ground is the highlight theme's own
                            // paper, so the colours are read as they were tuned
                            // to be (R8).
                            let dark = ui.theme().is_dark();
                            let paper = crate::highlight::background(dark);
                            // The code pane scrolls both ways: vertically by
                            // the wheel, horizontally when a line outruns the
                            // pane -- both bars at the pane's own edges (the
                            // vertical at the right, the horizontal at the
                            // bottom), shown as soon as the content overflows
                            // (Scrollbar::Auto). No wrap, no ellipsis.
                            //
                            // One rich text carries every line: a selection can
                            // then cross lines, which per-line texts could not
                            // (the "I can only select a few letters" bug). The
                            // gutter is one multi-line text beside it, both on
                            // the same 24px line rhythm.
                            // The widest line sets the code column's width: the
                            // one rich text is told not to wrap (truncate with
                            // wrap off), so the column must be wide enough for
                            // its longest line or the ellipsis would eat code.
                            // Monospace 11.5px Menlo is ~7.8px a Latin column;
                            // a CJK glyph is two. The estimate errs wide -- the
                            // pane scrolls sideways to whatever overflows.
                            // Tabs become spaces at the configured width before
                            // anything is measured or coloured, so the columns,
                            // the highlight runs and the line numbers all see the
                            // same text.
                            let shown: Vec<String> = lines
                                .iter()
                                .map(|line| expand_tabs(line, editor.tab_size))
                                .collect();
                            let line_height = editor.line_height;
                            let font_size = editor.font_size;
                            let weight = cpui::FontWeight(editor.font_weight);
                            let width_of_column = font_size * 0.713;
                            // Folding: foldable blocks come from braces (or
                            // indentation when a file has no braces); the
                            // collapsed ranges hide their inner lines. The
                            // displayed lines are the original line indices
                            // that remain.
                            let folds = fold_ranges(&shown);
                            let path_key = path.clone();
                            let collapsed: Vec<(usize, usize)> = folds
                                .iter()
                                .copied()
                                .filter(|(start, _)| {
                                    view.folded.contains(&(path_key.clone(), *start))
                                })
                                .collect();
                            let display_indices: Vec<usize> = (0..shown.len())
                                .filter(|index| {
                                    !collapsed
                                        .iter()
                                        .any(|(start, end)| *index > *start && *index <= *end)
                                })
                                .collect();
                            let columns = display_indices
                                .iter()
                                .map(|&index| {
                                    shown[index]
                                        .chars()
                                        .map(|c| {
                                            if (c as u32) > 0x2e7f && (c as u32) < 0xa000 {
                                                2.0
                                            } else {
                                                1.0
                                            }
                                        })
                                        .sum::<f32>()
                                })
                                .fold(0.0f32, f32::max);
                            let content_width = (columns * width_of_column + 24.0).max(200.0);
                            // The gutter must be at least as wide as its
                            // five digits at this font size plus padding: at
                            // 44px an 11.5px gutter's text ran into the code
                            // (the overlap the user saw).
                            let gutter_width = if editor.line_numbers {
                                gutter_width_for(font_size)
                            } else {
                                0.0
                            };
                            let gutter_text = display_indices
                                .iter()
                                .map(|index| format!("{:>5}", index + 1))
                                .collect::<Vec<_>>()
                                .join("\n");
                            let content_height =
                                (display_indices.len() as f32 * line_height).max(line_height);
                            let pending_scroll = view.pending_scroll.take();
                            // The preview: the scrolling code pane, and --
                            // beside it, outside the scroll -- the minimap
                            // pinned to the right edge. It does not scroll
                            // sideways with the code and its width does not
                            // depend on the longest line.
                            ui.row().w_fill().h_fill().gap(6).children(|ui| {
                                let pane = ui
                                    .scroll()
                                    .both_axes()
                                    .w_fill()
                                    .h_fill()
                                    .rounded(theme.radius)
                                    .bg(paper)
                                    .scrollbar(cpui::Scrollbar::Auto)
                                    .children_with_response(|ui| {
                                        ui.row()
                                            .w(FOLD_WIDTH + gutter_width + content_width)
                                            .py(8)
                                            .items_start()
                                            .children(|ui| {
                                                // The fold gutter: a chevron
                                                // on every foldable start
                                                // line, click to collapse or
                                                // expand the block.
                                                let dark_ink = crate::theme::gutter_ink(dark);
                                                let gutter_bg = crate::theme::gutter(dark);
                                                ui.column().w(FOLD_WIDTH).bg(gutter_bg).children(
                                                    |ui| {
                                                        for &index in &display_indices {
                                                            let marker = folds
                                                                .iter()
                                                                .filter(|(start, _)| {
                                                                    *start == index
                                                                })
                                                                .max_by_key(|(_, end)| *end)
                                                                .copied();
                                                            let is_folded =
                                                                marker.is_some_and(|(start, _)| {
                                                                    view.folded.contains(&(
                                                                        path_key.clone(),
                                                                        start,
                                                                    ))
                                                                });
                                                            let response = ui
                                                                .canvas(FOLD_WIDTH, line_height)
                                                                .aria_label(format!(
                                                                    "{} {}",
                                                                    crate::i18n::t("折叠代码"),
                                                                    index + 1
                                                                ))
                                                                .paint(move |p| {
                                                                    if marker.is_some() {
                                                                        let icon = if is_folded {
                                                                            IconName::ChevronRight
                                                                        } else {
                                                                            IconName::ChevronDown
                                                                        };
                                                                        let size = 14.0;
                                                                        let y = (line_height
                                                                            - size)
                                                                            / 2.0;
                                                                        p.icon(
                                                                            icon,
                                                                            cpui::Rect::new(
                                                                                (FOLD_WIDTH - size)
                                                                                    / 2.0,
                                                                                y,
                                                                                size,
                                                                                size,
                                                                            ),
                                                                            dark_ink,
                                                                        );
                                                                    }
                                                                });
                                                            if response.clicked() {
                                                                if let Some((start, _)) = marker {
                                                                    let key =
                                                                        (path_key.clone(), start);
                                                                    if !view.folded.remove(&key) {
                                                                        view.folded.insert(key);
                                                                    }
                                                                }
                                                            }
                                                        }
                                                    },
                                                );
                                                if editor.line_numbers {
                                                    ui.column()
                                                        .w(gutter_width)
                                                        .bg(crate::theme::gutter(dark))
                                                        .px(8)
                                                        .children(|ui| {
                                                            ui.text(gutter_text)
                                                                .mono()
                                                                .text_size(font_size)
                                                                .text_color(
                                                                    crate::theme::gutter_ink(dark),
                                                                )
                                                                .line_height(line_height);
                                                        });
                                                }
                                                let search = view.search_file.clone();
                                                ui.column().w(content_width).children(|ui| {
                                                    ui.rich_text::<()>(|t| {
                                                        for (row, &index) in
                                                            display_indices.iter().enumerate()
                                                        {
                                                            match crate::highlight::line_for(
                                                                dark, &file_name, index, &shown,
                                                            ) {
                                                                Some(styled) => push_runs(
                                                                    t,
                                                                    styled.runs,
                                                                    &search,
                                                                    theme.selection,
                                                                    weight,
                                                                ),
                                                                None => {
                                                                    t.text(shown[index].clone())
                                                                        .mono()
                                                                        .font_weight(weight);
                                                                }
                                                            }
                                                            if row + 1 < display_indices.len() {
                                                                t.text("\n").font_weight(weight);
                                                            }
                                                        }
                                                    })
                                                    // No truncate(): that is the
                                                    // single-line widget. The column
                                                    // is wide enough for the longest
                                                    // line, so wrapping never triggers
                                                    // and every \n stays one line.
                                                    .selectable()
                                                    .text_size(font_size)
                                                    .line_height(line_height);
                                                });
                                            });
                                    });
                                inspector.add(
                                    crate::i18n::t("代码预览区"),
                                    file_name.clone(),
                                    pane.1.rect(),
                                );
                                crate::widgets::boost_wheel_scroll(ui, &pane.1, 3.0);
                                if let Some(row) = pending_scroll {
                                    let position = display_indices
                                        .iter()
                                        .position(|&index| index == row)
                                        .or_else(|| {
                                            display_indices.iter().position(|&index| index > row)
                                        })
                                        .unwrap_or(display_indices.len().saturating_sub(1));
                                    ui.set_scroll_offset(&pane.1, position as f32 * line_height);
                                }
                                // The minimap: pinned right, whole file
                                // scaled in, viewport slider and drag to
                                // scroll -- the same behaviour winc's
                                // minimap has.
                                if editor.minimap {
                                    render_minimap(
                                        ui,
                                        &pane.1,
                                        &shown,
                                        &display_indices,
                                        content_height,
                                        dark,
                                        &file_name,
                                    );
                                }
                            });
                        }
                    }
                }
            });
        });
    });
}

/// The foldable blocks of a file, as inclusive 0-based (start, end) row
/// pairs: a `{` line paired with its matching `}` (strings, char literals
/// and comments are skipped), or -- for brace-less files such as Python
/// and YAML -- a line with the deeper-indented block that follows it.
fn fold_ranges(lines: &[String]) -> Vec<(usize, usize)> {
    let mut ranges = Vec::new();
    let mut stack: Vec<usize> = Vec::new();
    let mut in_block_comment = false;
    for (li, line) in lines.iter().enumerate() {
        let chars: Vec<char> = line.chars().collect();
        let mut i = 0;
        let mut in_string: Option<char> = None;
        while i < chars.len() {
            let c = chars[i];
            if in_block_comment {
                if c == '*' && chars.get(i + 1) == Some(&'/') {
                    in_block_comment = false;
                    i += 2;
                    continue;
                }
                i += 1;
                continue;
            }
            if let Some(quote) = in_string {
                if c == '\\' {
                    i += 2;
                    continue;
                }
                if c == quote {
                    in_string = None;
                }
                i += 1;
                continue;
            }
            if c == '/' && chars.get(i + 1) == Some(&'/') {
                break;
            }
            if c == '/' && chars.get(i + 1) == Some(&'*') {
                in_block_comment = true;
                i += 2;
                continue;
            }
            if c == '"' || c == '`' {
                in_string = Some(c);
                i += 1;
                continue;
            }
            if c == '\'' {
                if chars.get(i + 1) == Some(&'\\') {
                    if chars.get(i + 3) == Some(&'\'') {
                        i += 4;
                        continue;
                    }
                } else if chars.get(i + 2) == Some(&'\'') {
                    i += 3;
                    continue;
                }
                i += 1;
                continue;
            }
            if c == '{' {
                stack.push(li);
            } else if c == '}' {
                if let Some(start) = stack.pop() {
                    if li > start {
                        ranges.push((start, li));
                    }
                }
            }
            i += 1;
        }
    }
    if ranges.is_empty() {
        let indent = |line: &str| line.chars().take_while(|c| *c == ' ' || *c == '\t').count();
        for (li, line) in lines.iter().enumerate() {
            if line.trim().is_empty() {
                continue;
            }
            let base = indent(line);
            let mut end = li;
            let mut j = li + 1;
            while j < lines.len() {
                if lines[j].trim().is_empty() {
                    j += 1;
                    continue;
                }
                if indent(&lines[j]) <= base {
                    break;
                }
                end = j;
                j += 1;
            }
            if end > li {
                ranges.push((li, end));
            }
        }
    }
    ranges.sort_by_key(|(start, end)| (*start, std::cmp::Reverse(*end)));
    ranges
}

/// The preview's minimap, pinned to the right of `pane`: one thin bar per
/// code line (indented and sized to the line's text), a translucent slider
/// for the visible range, and drag-to-scroll -- pressing and moving on it
/// centres the viewport where the pointer points.
fn render_minimap(
    ui: &mut Ui<'_>,
    pane: &cpui::Response,
    shown: &[String],
    display_indices: &[usize],
    content_height: f32,
    dark: bool,
    file_name: &str,
) {
    let scroll = ui.scroll_offset(pane);
    let paper = crate::highlight::background(dark);
    let fallback_ink = crate::theme::gutter_ink(dark);
    let slider = minimap_slider_color(dark);
    let lines: Vec<String> = shown.to_vec();
    let display: Vec<usize> = display_indices.to_vec();
    let file_name = file_name.to_string();
    ui.column()
        .w(MINIMAP_WIDTH)
        .h_fill()
        .bg(paper)
        .children(|ui| {
            let map = ui
                .canvas(MINIMAP_WIDTH, cpui::Sizing::FILL)
                .aria_label(crate::i18n::t("小地图"))
                .paint(move |p| {
                    let (_, viewport_h) = p.size();
                    if viewport_h <= 0.0 {
                        return;
                    }
                    let max_scroll = (content_height - viewport_h).max(0.0);
                    let line_count = display.len().max(1);
                    // The minimap's glyph rows: 2.4px tall like winc's
                    // miniature text, fitting the whole document when it
                    // can, otherwise scrolling in proportion to the editor.
                    let row_h = 2.4_f32;
                    let map_content = line_count as f32 * row_h;
                    let map_scroll = if map_content > viewport_h {
                        let range = map_content - viewport_h;
                        let ratio = if max_scroll > 0.0 {
                            (scroll / max_scroll).clamp(0.0, 1.0)
                        } else {
                            0.0
                        };
                        range * ratio
                    } else {
                        0.0
                    };
                    const COLUMN: f32 = 0.62;
                    const PAD: f32 = 4.0;
                    for (row, &index) in display.iter().enumerate() {
                        let y = row as f32 * row_h - map_scroll;
                        if y + row_h < 0.0 || y > viewport_h {
                            continue;
                        }
                        // Syntax colours per run, like winc's glyph minimap:
                        // each run draws a thin bar at its column position.
                        let runs: Vec<(String, cpui::Color)> =
                            match crate::highlight::line_for(dark, &file_name, index, &lines) {
                                Some(styled) => styled.runs,
                                None => vec![(lines[index].clone(), fallback_ink)],
                            };
                        let mut column = 0usize;
                        for (text, colour) in runs {
                            let chars: Vec<char> = text.chars().collect();
                            if chars.is_empty() {
                                continue;
                            }
                            // Skip leading whitespace columns, draw the
                            // non-space body, then advance past trailing
                            // whitespace too.
                            let leading = chars
                                .iter()
                                .take_while(|c| **c == ' ' || **c == '\t')
                                .count();
                            let trailing = chars
                                .iter()
                                .rev()
                                .take_while(|c| **c == ' ' || **c == '\t')
                                .count();
                            column += leading;
                            let body = chars.len().saturating_sub(leading + trailing);
                            if body > 0 {
                                let x = PAD + column as f32 * COLUMN;
                                if x < MINIMAP_WIDTH - 2.0 {
                                    let width =
                                        (body as f32 * COLUMN).clamp(1.0, MINIMAP_WIDTH - x - 1.0);
                                    p.rect(
                                        cpui::Rect::new(x, y, width, (row_h - 0.5).max(1.0)),
                                        colour,
                                    );
                                }
                            }
                            column += chars.len() - leading;
                        }
                    }
                    // The viewport slider: where the visible range sits.
                    let slider_h = (viewport_h / content_height * viewport_h)
                        .clamp(12.0_f32.min(viewport_h), viewport_h);
                    let slider_top = if max_scroll > 0.0 {
                        (scroll / max_scroll).clamp(0.0, 1.0) * (viewport_h - slider_h)
                    } else {
                        0.0
                    };
                    p.rounded(
                        cpui::Rect::new(0.0, slider_top, MINIMAP_WIDTH, slider_h),
                        4.0,
                        slider,
                    );
                });
            let map_rect = map.rect();
            if map.pressed() {
                if let Some((_, pointer_y)) = ui.pointer() {
                    let viewport_h = map_rect.h.max(1.0);
                    let local = (pointer_y - map_rect.y).clamp(0.0, viewport_h);
                    let target =
                        minimap_target_scroll(local / viewport_h, content_height, viewport_h);
                    ui.set_scroll_offset(pane, target);
                }
            }
        });
}

/// A line with its tabs expanded to spaces at `tab_size` columns, each tab
/// reaching the next multiple of the width (an editor's own tab stops).
pub fn expand_tabs(line: &str, tab_size: u8) -> String {
    let tab_size = usize::from(tab_size.max(1));
    if !line.contains('\t') {
        return line.to_string();
    }
    let mut out = String::with_capacity(line.len());
    let mut column = 0usize;
    for ch in line.chars() {
        if ch == '\t' {
            let spaces = tab_size - (column % tab_size);
            out.extend(std::iter::repeat_n(' ', spaces));
            column += spaces;
        } else {
            out.push(ch);
            column += if (ch as u32) > 0x2e7f && (ch as u32) < 0xa000 {
                2
            } else {
                1
            };
        }
    }
    out
}

/// Pushes a line's highlighted runs into the rich text, marking every
/// occurrence of `search` with `mark` -- the editor's own find, on the
/// preview: the matching text keeps its syntax colour and gains the
/// selection's ground, so it reads as found without stopping being code.
fn push_runs(
    t: &mut cpui::RichTextUi<'_, '_, ()>,
    runs: Vec<(String, cpui::Color)>,
    search: &str,
    mark: cpui::Color,
    weight: cpui::FontWeight,
) {
    if search.is_empty() {
        for (text, colour) in runs {
            t.text(text).text_color(colour).mono().font_weight(weight);
        }
        return;
    }
    let needle = search.to_lowercase();
    for (text, colour) in runs {
        let lower = text.to_lowercase();
        // Byte offsets stay aligned while the lowercase keeps the byte
        // length (ASCII, the common case); any mismatch falls back to
        // the run unmarked rather than cutting a character in half.
        if lower.len() != text.len() {
            t.text(text).text_color(colour).mono().font_weight(weight);
            continue;
        }
        let mut at = 0;
        while let Some(found) = lower[at..].find(&needle) {
            let start = at + found;
            let end = start + needle.len();
            if start > at {
                t.text(text[at..start].to_string())
                    .text_color(colour)
                    .mono()
                    .font_weight(weight);
            }
            t.text(text[start..end].to_string())
                .text_color(colour)
                .mono()
                .font_weight(weight)
                .bg(mark);
            at = end;
        }
        if at < text.len() {
            t.text(text[at..].to_string())
                .text_color(colour)
                .mono()
                .font_weight(weight);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    use cpui::{App, Context, Offscreen, Theme};

    /// A host that draws only the view, the way the panel tests do.
    pub(super) struct Host {
        pub(super) view: FilesView,
        pub(super) inspector: crate::inspector::Inspector,
    }

    impl App for Host {
        fn ui(&mut self, ui: &mut Ui<'_>) {
            render(
                ui,
                &mut self.view,
                &mut self.inspector,
                &crate::settings::EditorSettings::default(),
            );
        }
    }

    /// A throwaway repository with a file in a directory.
    pub(super) fn repo() -> tempfile::TempDir {
        let dir = tempfile::tempdir().expect("tempdir");
        std::fs::create_dir(dir.path().join("src")).expect("mkdir");
        std::fs::write(dir.path().join("src/main.rs"), "fn main() {}\n").expect("write");
        std::fs::write(dir.path().join("README.md"), "# hello\n").expect("write");
        dir
    }

    pub(super) fn host(view: FilesView) -> (Context, Offscreen, Host) {
        (
            Context::new(Theme::light()),
            Offscreen::new(1100.0, 720.0, 1.0).expect("an offscreen target"),
            Host {
                view,
                inspector: crate::inspector::Inspector::new(),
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

        assert!(!app.view.expanded.contains("src"), "nothing is open yet");

        // Clicking the directory row opens it.
        let node = find(&ctx, "src");
        click(&mut ctx, &mut target, &mut app, &node);
        assert!(app.view.expanded.contains("src"), "the directory opened");

        // Its file is in the tree now.
        let node = find(&ctx, "main.rs");
        click(&mut ctx, &mut target, &mut app, &node);
        assert_eq!(
            app.view.active_tab().map(|tab| tab.path.clone()),
            Some("src/main.rs".to_string()),
            "the file was selected"
        );
        match &app.view.active_tab().expect("the file was read").content {
            TabContent::Ready(FileContent::Text { lines, truncated }) => {
                assert_eq!(lines, &["fn main() {}".to_string()]);
                assert!(!truncated);
            }
            other => panic!("a text file read as {other:?}"),
        }

        // Clicking the directory again closes it.
        let node = find(&ctx, "src");
        click(&mut ctx, &mut target, &mut app, &node);
        assert!(!app.view.expanded.contains("src"), "the directory closed");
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

    #[test]
    fn local_file_open_reads_relative_tab_path() {
        let dir = repo();
        let mut view = FilesView::new();
        view.open(dir.path());
        view.open_file("src/main.rs");
        let tab = view.active_tab().expect("the file opened");
        assert_eq!(tab.path, "src/main.rs");
        assert_eq!(tab.name, "main.rs");
        match &tab.content {
            TabContent::Ready(FileContent::Text { lines, truncated }) => {
                assert_eq!(lines, &["fn main() {}".to_string()]);
                assert!(!truncated);
            }
            other => panic!("a text file read as {other:?}"),
        }
        assert!(view.expanded.contains("src"));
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
                .active_tab()
                .and_then(|tab| tab.path.rsplit('/').next().map(str::to_string)),
            Some("README.md".to_string()),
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

#[cfg(test)]
mod panel_tests {
    use super::tests::{host, repo};
    use super::{FilesView, Panel};

    fn screen_text(ctx: &cpui::Context) -> String {
        ctx.accessibility()
            .nodes
            .iter()
            .filter_map(|(_, node)| node.value().or_else(|| node.label()))
            .collect::<Vec<_>>()
            .join(" | ")
    }

    /// The left panel's top is the segmented switch 文件 / 搜索 / 历史 --
    /// where the old search box was -- and the file tree is what 文件 shows.
    #[test]
    fn the_panel_switcher_offers_files_search_and_history() {
        let dir = repo();
        let mut view = FilesView::new();
        view.open(dir.path());
        let (mut ctx, mut target, mut app) = host(view);
        ctx.frame(&mut target, &mut app);
        let text = screen_text(&ctx);
        for tab in ["文件", "搜索", "历史"] {
            assert!(text.contains(tab), "the switch must offer {tab}: {text}");
        }
        assert!(text.contains("src"), "the file panel is the tree: {text}");
    }

    /// The search panel searches the repository's content and lists the
    /// matching lines.
    #[test]
    fn the_search_panel_finds_lines_in_the_repository() {
        let dir = repo();
        let mut view = FilesView::new();
        view.open(dir.path());
        view.panel = Panel::Search;
        view.search_query = "hello".to_string();
        let (mut ctx, mut target, mut app) = host(view);
        ctx.frame(&mut target, &mut app);
        let text = screen_text(&ctx);
        assert!(text.contains("README.md"), "the hit names its file: {text}");
        assert!(text.contains("hello"), "the hit shows the line: {text}");
    }

    /// The history panel lists commits; selecting a commit loads its
    /// changed files and their diff into the right pane.
    #[test]
    fn the_history_panel_lists_commits_and_shows_a_diff() {
        let dir = repo();
        for args in [
            vec!["init", "-q"],
            vec!["add", "."],
            vec![
                "-c",
                "user.email=acme@example.com",
                "-c",
                "user.name=Acme",
                "commit",
                "-q",
                "-m",
                "Add greeting",
            ],
        ] {
            let status = std::process::Command::new("git")
                .arg("-C")
                .arg(dir.path())
                .args(&args)
                .status()
                .expect("run git");
            assert!(status.success(), "git {args:?} works");
        }
        std::fs::write(dir.path().join("README.md"), "# hello\n# again\n").expect("write");
        let status = std::process::Command::new("git")
            .arg("-C")
            .arg(dir.path())
            .args([
                "-c",
                "user.email=acme@example.com",
                "-c",
                "user.name=Acme",
                "commit",
                "-q",
                "-am",
                "Second line",
            ])
            .status()
            .expect("run git");
        assert!(status.success());

        let mut view = FilesView::new();
        view.open(dir.path());
        view.panel = Panel::History;
        let (mut ctx, mut target, mut app) = host(view);
        ctx.frame(&mut target, &mut app);
        let text = screen_text(&ctx);
        assert!(
            text.contains("Second line"),
            "the commits are listed: {text}"
        );
        assert!(text.contains("Add greeting"), "older commits too: {text}");

        // The newest commit is index 0; its first changed file is the README.
        app.view.select_history_file(0, 0);
        ctx.frame(&mut target, &mut app);
        let text = screen_text(&ctx);
        assert!(
            text.contains("+ # again") || text.contains("# again"),
            "the diff shows the added line: {text}"
        );
    }
}

#[cfg(test)]
mod tab_tests {
    use super::tests::repo;
    use super::FilesView;

    /// Open files become tabs: a second file does not throw the first
    /// away, the tabs switch the pane, and closing one leaves the
    /// neighbour active.
    #[test]
    fn open_files_become_tabs() {
        let dir = repo();
        let mut view = FilesView::new();
        view.open(dir.path());
        // The README opened as the first tab.
        assert_eq!(view.tabs.len(), 1, "the README is the first tab");

        // Open another file: a second tab, active.
        view.open_file("src/main.rs");
        assert_eq!(view.tabs.len(), 2, "the second file is a second tab");
        assert_eq!(
            view.active_tab().map(|tab| tab.name.as_str()),
            Some("main.rs"),
            "the new tab is active"
        );
        // Its parent directory was revealed in the tree.
        assert!(
            view.expanded.contains("src"),
            "the tree revealed the file's directory"
        );

        // Switching back keeps both.
        view.active = Some(0);
        assert_eq!(
            view.active_tab().map(|tab| tab.name.as_str()),
            Some("README.md")
        );

        // Closing the active tab leaves the neighbour active.
        view.close_tab(0);
        assert_eq!(view.tabs.len(), 1);
        assert_eq!(
            view.active_tab().map(|tab| tab.name.as_str()),
            Some("main.rs"),
            "the neighbour becomes active"
        );

        // Re-opening an already-open file activates its tab, no duplicate.
        view.open_file("src/main.rs");
        assert_eq!(view.tabs.len(), 1, "no duplicate tab");
        assert_eq!(view.active, Some(0), "its tab comes forward");
    }
}

#[cfg(test)]
mod ui_regression_tests {
    use super::tests::{host, repo};
    use super::FilesView;
    use cpui::{Context, Offscreen};

    /// The tree row's hover is visible: the same colour the repository
    /// sidebar's rows hover with, clearly darker than the ground -- the
    /// framework's own default (muted) was 6% off the background and
    /// invisible (the bug this pins).
    #[test]
    fn the_tree_hover_is_visible() {
        let dir = repo();
        let mut view = FilesView::new();
        view.open(dir.path());
        let (mut ctx, mut target, mut app) = host(view);
        ctx.frame(&mut target, &mut app);

        // Hover the README row (second row of the tree: after the search box).
        // A non-selected tree row (x < TREE_WIDTH): the README is the
        // active tab's row and paints the selection colour, so the hover
        // is read on `src` -- a row that is hovered only.
        let node = ctx
            .accessibility()
            .nodes
            .iter()
            .find(|(_, node)| {
                node.bounds().is_some_and(|b| b.x0 < 300.0)
                    && (node.label().is_some_and(|l| l == "src")
                        || node.value().is_some_and(|v| v == "src"))
            })
            .map(|(_, node)| node.clone())
            .expect("the src tree row is on screen");
        let bounds = node.bounds().expect("the row has bounds");
        let at = (
            (bounds.x0 + bounds.x1) as f32 / 2.0,
            (bounds.y0 + bounds.y1) as f32 / 2.0,
        );
        ctx.input.pointer = Some(at);
        // The hover is a transition: drive the clock explicitly (the
        // offscreen frames run in microseconds of wall time, so an
        // unscheduled clock never finishes it).
        let start = std::time::Instant::now();
        for step in 0..30 {
            ctx.input.time = Some(start + std::time::Duration::from_millis(step * 16));
            ctx.frame(&mut target, &mut app);
        }
        let snapshot = target.snapshot();
        let hover = crate::theme::hover_row(false);
        let want = (a(hover.a) << 24) | (a(hover.r) << 16) | (a(hover.g) << 8) | a(hover.b);
        let painted = (0..720)
            .flat_map(|y| (0..320).map(move |x| (x, y)))
            .any(|(x, y)| snapshot.pixels[(y * 1100 + x) as usize] == want);
        assert!(
            painted,
            "the hovered tree row must paint the visible hover colour"
        );

        fn a(v: f32) -> u32 {
            (v.clamp(0.0, 1.0) * 255.0 + 0.5) as u32
        }
    }

    /// The tab click switches the preview: open two files, both tabs are
    /// on screen, clicking the first brings it back.
    #[test]
    fn the_tab_click_switches() {
        let dir = repo();
        let mut view = FilesView::new();
        view.open(dir.path());
        view.open_file("src/main.rs");
        assert_eq!(view.active, Some(1), "the second opened file is active");

        let mut ctx = Context::new(cpui::Theme::light());
        let mut target = Offscreen::new(1100.0, 720.0, 1.0).expect("an offscreen target");
        let mut app = super::tests::Host {
            view,
            inspector: crate::inspector::Inspector::new(),
        };
        ctx.frame(&mut target, &mut app);

        // The first tab (README.md): click it.
        let node = ctx
            .accessibility()
            .nodes
            .iter()
            .find(|(_, node)| {
                node.label().is_some_and(|l| l.contains("README.md"))
                    || node.value().is_some_and(|v| v.contains("README.md"))
            })
            .map(|(_, node)| node.clone())
            .expect("the README tab is on screen");
        let bounds = node.bounds().expect("the tab has bounds");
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
            app.view.active,
            Some(0),
            "clicking the README tab switches to it"
        );
    }

    /// The tab row no longer carries a line count or a per-file find box:
    /// searching lives in the Search panel.
    #[test]
    fn the_preview_header_has_no_line_count_or_find_box() {
        let dir = repo();
        let mut view = FilesView::new();
        view.open(dir.path());
        view.open_file("src/main.rs");
        let (mut ctx, mut target, mut app) = host(view);
        ctx.frame(&mut target, &mut app);
        let text = ctx
            .accessibility()
            .nodes
            .iter()
            .filter_map(|(_, node)| node.value().or(node.label()))
            .collect::<Vec<_>>()
            .join(" | ");
        for gone in ["查找", "在文件中查找", "行匹配"] {
            assert!(
                !text.contains(gone),
                "the preview must not offer {gone}: {text}"
            );
        }
    }
}

#[cfg(test)]
mod find_and_new_file_tests {
    use super::tests::{host, repo};
    use super::FilesView;

    /// The new-file row opens on request and names its input.
    #[test]
    fn the_new_file_row_opens() {
        let dir = repo();
        let mut view = FilesView::new();
        view.open(dir.path());
        view.new_file_in = Some("".to_string());
        let (mut ctx, mut target, mut app) = host(view);
        ctx.frame(&mut target, &mut app);

        let text = ctx
            .accessibility()
            .nodes
            .iter()
            .filter_map(|(_, node)| node.value().or(node.label()))
            .collect::<Vec<_>>()
            .join(" | ");
        assert!(
            text.contains("新文件名") || text.contains("创建"),
            "the new-file row must be on screen: {text}"
        );
    }
}

#[cfg(test)]
mod no_wrap_tests {
    use super::tests::host;
    use super::FilesView;

    /// A long line is one line, and the pane scrolls sideways to it: the
    /// line is not wrapped (the next line's number is one row height
    /// down), not cut, and a horizontal scroll moves the code.
    #[test]
    fn a_long_line_does_not_wrap_and_scrolls_sideways() {
        let dir = tempfile::tempdir().expect("tempdir");
        let long_line = format!("let x = \"{}\";", "a".repeat(500));
        std::fs::write(
            dir.path().join("long.rs"),
            format!("{long_line}\nlet y = 2;\n"),
        )
        .expect("write");

        let mut view = FilesView::new();
        view.open(dir.path());
        view.open_file("long.rs");
        let (mut ctx, mut target, mut app) = host(view);
        ctx.frame(&mut target, &mut app);

        let line_x = |ctx: &cpui::Context| {
            ctx.accessibility()
                .nodes
                .iter()
                .find(|(_, n)| n.value().is_some_and(|v| v.contains("let y")))
                .and_then(|(_, n)| n.bounds())
                .map(|b| b.x0)
                .expect("the second line is on screen")
        };
        let x_before = line_x(&ctx);

        // Two source lines, each 24px tall: the code block is 48px tall
        // (a wrapped long line would make it taller), and the gutter text
        // spans the same 48px.
        let block = ctx
            .accessibility()
            .nodes
            .iter()
            .find(|(_, n)| n.value().is_some_and(|v| v.contains("let y")))
            .and_then(|(_, n)| n.bounds())
            .expect("the code block is on screen");
        assert!(
            ((block.y1 - block.y0) - 48.0).abs() < 2.0,
            "two unwrapped lines must be 48px tall, got {}",
            block.y1 - block.y0
        );
        let gutter = ctx
            .accessibility()
            .nodes
            .iter()
            .find(|(_, n)| {
                n.value()
                    .is_some_and(|v| v.contains("    1") && v.contains("    2"))
            })
            .and_then(|(_, n)| n.bounds())
            .expect("the gutter text is on screen");
        assert!(
            ((gutter.y1 - gutter.y0) - 48.0).abs() < 2.0,
            "the gutter must align with the code lines, got {}",
            gutter.y1 - gutter.y0
        );

        // Scroll sideways: the code moves left (the content is wider than
        // the pane and the horizontal scroll reaches it). One frame
        // registers the scroll area, the next applies the offset.
        ctx.input.pointer = Some((320.0, 120.0));
        ctx.input.scroll_x = 300.0;
        for _ in 0..3 {
            ctx.frame(&mut target, &mut app);
        }
        ctx.input.scroll_x = 0.0;
        ctx.frame(&mut target, &mut app);
        let x_after = line_x(&ctx);
        assert!(
            x_after < x_before - 50.0,
            "the horizontal scroll must move the code: {x_before} -> {x_after}"
        );
    }
}

#[cfg(test)]
mod header_cleanup_tests {
    use super::tests::host;
    use super::FilesView;

    /// The active file's name appears once in the content area (the tab):
    /// the old file header row repeated it underneath.
    #[test]
    fn the_file_name_is_not_repeated_under_the_tab() {
        let dir = tempfile::tempdir().expect("tempdir");
        std::fs::write(dir.path().join("context.ts"), "export const x = 1;\n").expect("write");
        let mut view = FilesView::new();
        view.open(dir.path());
        view.open_file("context.ts");
        let (mut ctx, mut target, mut app) = host(view);
        ctx.frame(&mut target, &mut app);

        let named = ctx
            .accessibility()
            .nodes
            .iter()
            .filter(|(_, node)| {
                node.bounds().is_some_and(|b| b.x0 > 300.0)
                    && node.value().is_some_and(|v| v.contains("context.ts"))
            })
            .count();
        assert_eq!(
            named, 1,
            "the name must appear once in the content area (the tab), found {named}"
        );
    }
}

#[cfg(test)]
mod gutter_tests {
    use super::tests::host;
    use super::FilesView;

    fn ch(v: f32) -> i32 {
        (v.clamp(0.0, 1.0) * 255.0 + 0.5) as i32
    }

    /// The gutter is told apart from the code: its ground differs from
    /// the code's paper by at least 6/255 on some channel, and its ink
    /// from the body text by at least 40/255.
    #[test]
    fn the_gutter_is_told_apart_from_the_code() {
        let theme = crate::theme::kova();
        let gutter = crate::theme::gutter(false);
        let ink = crate::theme::gutter_ink(false);
        let paper = crate::highlight::background(false);
        let body = theme.foreground;
        let ground_delta = [
            (ch(gutter.r) - ch(paper.r)).abs(),
            (ch(gutter.g) - ch(paper.g)).abs(),
            (ch(gutter.b) - ch(paper.b)).abs(),
        ]
        .into_iter()
        .max()
        .unwrap_or(0);
        assert!(
            ground_delta >= 6,
            "the gutter ground must differ from the paper: {ground_delta}"
        );
        let ink_delta = [
            (ch(ink.r) - ch(body.r)).abs(),
            (ch(ink.g) - ch(body.g)).abs(),
            (ch(ink.b) - ch(body.b)).abs(),
        ]
        .into_iter()
        .max()
        .unwrap_or(0);
        assert!(
            ink_delta >= 40,
            "the gutter ink must differ from the body text: {ink_delta}"
        );

        // And the drawn gutter column actually paints that ground.
        let dir = tempfile::tempdir().expect("tempdir");
        std::fs::write(dir.path().join("a.rs"), "let a = 1;\nlet b = 2;\n").expect("write");
        let mut view = FilesView::new();
        view.open(dir.path());
        view.open_file("a.rs");
        let (mut ctx, mut target, mut app) = host(view);
        ctx.frame(&mut target, &mut app);
        let snapshot = target.snapshot();
        let want = (ch(gutter.a) as u32) << 24
            | (ch(gutter.r) as u32) << 16
            | (ch(gutter.g) as u32) << 8
            | ch(gutter.b) as u32;
        let painted = snapshot.pixels.contains(&want);
        assert!(painted, "the gutter ground must be painted");
    }
}

#[cfg(test)]
mod spike_single_rich_text {
    use cpui::{App, Context, Offscreen, Ui};

    /// A pane shaped like the planned one: one gutter text and one rich
    /// text for all the code, in a both-axes scroll. Timing this decides
    /// whether the cross-line selection plan is affordable.
    struct Pane {
        lines: Vec<String>,
    }

    impl App for Pane {
        fn ui(&mut self, ui: &mut Ui<'_>) {
            let n = self.lines.len();
            let rows = self
                .lines
                .iter()
                .map(|l| format!("{l}\n"))
                .collect::<String>();
            let gutter = (1..=n)
                .map(|i| format!("{i:>5}"))
                .collect::<Vec<_>>()
                .join("\n");
            ui.scroll().both_axes().w_fill().h_fill().children(|ui| {
                ui.row().w(1400.0).children(|ui| {
                    ui.text(gutter).mono().text_sm().line_height(24.0);
                    let _ = rows;
                    // The real shape: one rich text carrying every line as
                    // its own run, exactly what the cross-line selection
                    // plan needs.
                    let lines = &self.lines;
                    ui.rich_text::<()>(|t| {
                        for (i, line) in lines.iter().enumerate() {
                            let colour = if i % 3 == 0 {
                                cpui::Color::hex(0x0033b3)
                            } else if i % 3 == 1 {
                                cpui::Color::hex(0x057414)
                            } else {
                                cpui::Color::hex(0x080808)
                            };
                            t.text(format!("{line}\n")).text_color(colour).mono();
                        }
                    })
                    .selectable()
                    .text_sm()
                    .line_height(24.0);
                });
            });
        }
    }

    #[test]
    #[ignore = "timing spike; run with --release --ignored"]
    fn measure_single_rich_text_frame_cost() {
        for n in [2000usize] {
            let lines: Vec<String> = (0..n)
                .map(|i| format!("let x{i} = compute({i}, \"value\", compute_more({i}));"))
                .collect();
            let mut ctx = Context::new(crate::theme::kova());
            let mut target = Offscreen::new(1120.0, 740.0, 1.0).expect("o");
            let mut app = Pane { lines };
            ctx.frame(&mut target, &mut app);
            let t = std::time::Instant::now();
            for _ in 0..5 {
                ctx.frame(&mut target, &mut app);
            }
            println!("{n}-line single-text frame avg: {:?}", t.elapsed() / 5);
        }
    }
}

#[cfg(test)]
mod selection_tests {
    use super::tests::host;
    use super::FilesView;

    /// Drag selection spans lines: press on line 1, drag to line 12,
    /// release, copy — the clipboard carries both lines' text. This is
    /// what "I can only select a few letters" was about: one rich text
    /// per line could not cross its own line.
    #[test]
    fn drag_selecting_spans_lines() {
        let dir = tempfile::tempdir().expect("tempdir");
        let body: String = (0..20)
            .map(|i| format!("line{i:02} some content here\n"))
            .collect();
        std::fs::write(dir.path().join("a.rs"), body).expect("write");
        let mut view = FilesView::new();
        view.open(dir.path());
        view.open_file("a.rs");
        let (mut ctx, mut target, mut app) = host(view);
        ctx.frame(&mut target, &mut app);

        // One rich text holds the whole file: its bounds are the block,
        // and line N sits at y0 + N * 24.
        let block = ctx
            .accessibility()
            .nodes
            .iter()
            .find(|(_, n)| n.value().is_some_and(|v| v.contains("line00")))
            .and_then(|(_, n)| n.bounds())
            .expect("the code block is on screen");
        let line_y = |row: usize| block.y0 + row as f64 * 24.0 + 12.0;

        // Press at the start of line 1 (a pixel into the block's edge).
        ctx.input.pointer = Some(((block.x0 + 1.0) as f32, line_y(0) as f32));
        (ctx.input.pressed, ctx.input.down) = (true, true);
        ctx.frame(&mut target, &mut app);
        // Drag to the middle of line 12.
        (ctx.input.pressed, ctx.input.down) = (false, true);
        ctx.input.pointer = Some(((block.x0 + 40.0) as f32, line_y(11) as f32));
        ctx.frame(&mut target, &mut app);
        // Release.
        (ctx.input.released, ctx.input.down) = (true, false);
        ctx.frame(&mut target, &mut app);
        // Copy the selection.
        ctx.input.keys.push(cpui::Key::Copy);
        let output = ctx.frame(&mut target, &mut app);
        let copied = output.clipboard.expect("the selection must be copyable");
        assert!(
            copied.contains("line00") && copied.contains("line11"),
            "the selection must span from line 1 to line 12: {copied}"
        );
    }
}

#[cfg(test)]
mod dark_render_tests {
    use super::tests::Host;
    use super::FilesView;
    use cpui::{Context, Offscreen};

    /// Under the dark theme the preview paints winc's dark syntax colours
    /// (a keyword CF8E6D on screen), not the light ones.
    #[test]
    fn the_dark_theme_previews_in_dark_colours() {
        let dir = tempfile::tempdir().expect("tempdir");
        let body: String = (0..12)
            .map(|i| format!("fn work_{i}() {{ let x_{i} = {i}; }}\n"))
            .collect();
        std::fs::write(dir.path().join("d.rs"), body).expect("write");
        let mut view = FilesView::new();
        view.open(dir.path());
        view.open_file("d.rs");
        let mut ctx = Context::new(crate::theme::kova_dark());
        let mut target = Offscreen::new(1100.0, 720.0, 1.0).expect("offscreen");
        let mut app = Host {
            view,
            inspector: crate::inspector::Inspector::new(),
        };
        ctx.frame(&mut target, &mut app);

        let snapshot = target.snapshot();
        let dark_paper = 0xff181a1eu32;
        // The dark keyword colour CF8E6D (as painted) is present.
        let mut any = false;
        for p in &snapshot.pixels {
            let (r, g, b) = (
                ((*p >> 16) & 0xff) as i32,
                ((*p >> 8) & 0xff) as i32,
                (*p & 0xff) as i32,
            );
            if (r - 0xcf).abs() < 24 && (g - 0x8e).abs() < 24 && (b - 0x6d).abs() < 24 {
                any = true;
                break;
            }
        }
        assert!(
            any,
            "the dark keyword colour must appear in the dark preview"
        );
        // And the pane's ground is the dark paper (0x181A1E), not white.
        assert!(
            snapshot.pixels.contains(&dark_paper),
            "the dark paper must be painted"
        );
    }
}

#[cfg(test)]
mod editor_settings_tests {
    use super::expand_tabs;

    #[test]
    fn tabs_expand_to_the_configured_tab_stops() {
        assert_eq!(expand_tabs("\tx", 4), "    x");
        assert_eq!(expand_tabs("a\tb", 4), "a   b");
        assert_eq!(expand_tabs("abcd\te", 4), "abcd    e");
        assert_eq!(expand_tabs("a\tb", 2), "a b");
        assert_eq!(expand_tabs("汉字\tx", 4), "汉字    x");
        assert_eq!(expand_tabs("no tabs", 4), "no tabs");
    }

    /// The gutter is wide enough for five digits at any font size: the
    /// overlap the user saw came from a fixed 44px gutter.
    #[test]
    fn the_gutter_width_covers_its_digits_and_grows_with_the_font() {
        let width = super::gutter_width_for(11.5);
        assert!(
            width >= 11.5 * 0.6 * 5.0 + 16.0,
            "five digits plus padding must fit: {width}"
        );
        assert!(super::gutter_width_for(16.0) > width);
        assert!(super::gutter_width_for(6.0) >= 44.0);
    }

    /// Dragging the minimap maps the pointer's fraction to a clamped
    /// scroll offset with the viewport centred on it.
    #[test]
    fn the_minimap_drag_centres_the_viewport_and_clamps() {
        // 1000px of content in a 200px viewport: max scroll 800.
        assert_eq!(super::minimap_target_scroll(0.0, 1000.0, 200.0), 0.0);
        assert_eq!(super::minimap_target_scroll(1.0, 1000.0, 200.0), 800.0);
        // The middle of the document puts the viewport centre on 500.
        assert_eq!(super::minimap_target_scroll(0.5, 1000.0, 200.0), 400.0);
        // A document that fits does not scroll.
        assert_eq!(super::minimap_target_scroll(0.5, 100.0, 200.0), 0.0);
    }

    /// The minimap's slider is visible in both themes; the light one is
    /// no longer a 6% black that vanished on paper.
    #[test]
    fn the_minimap_slider_is_visible_in_both_themes() {
        let light = super::minimap_slider_color(false);
        let dark = super::minimap_slider_color(true);
        assert!(
            light.a >= 0.15,
            "the light slider must be visible: {light:?}"
        );
        assert!(dark.a >= 0.12, "the dark slider must be visible: {dark:?}");
        assert_ne!(light, cpui::Color::hex(0x3a6fd8));
    }
}

#[cfg(test)]
mod folding_tests {
    use super::tests::host;
    use super::{fold_ranges, FilesView};

    #[test]
    fn braces_make_fold_ranges_and_strings_are_ignored() {
        let lines: Vec<String> = [
            "fn a() {",
            "    let x = \"{\";",
            "    if x {",
            "        y();",
            "    }",
            "}",
        ]
        .iter()
        .map(|s| s.to_string())
        .collect();
        let ranges = fold_ranges(&lines);
        assert!(ranges.contains(&(0, 5)), "outer block: {ranges:?}");
        assert!(ranges.contains(&(2, 4)), "inner block: {ranges:?}");
        assert_eq!(ranges.len(), 2, "{ranges:?}");
    }

    #[test]
    fn brace_less_files_fold_by_indentation() {
        let lines: Vec<String> = [
            "def f():",
            "    a = 1",
            "    if a:",
            "        b = 2",
            "    return a",
            "done = True",
        ]
        .iter()
        .map(|s| s.to_string())
        .collect();
        let ranges = fold_ranges(&lines);
        assert!(ranges.contains(&(0, 4)), "{ranges:?}");
        assert!(ranges.contains(&(2, 3)), "{ranges:?}");
    }

    /// Many open tabs in a narrow pane: the tab strip scrolls the active
    /// tab into view instead of letting it fall off the edge.
    #[test]
    fn opening_many_tabs_scrolls_the_active_one_into_view() {
        let dir = tempfile::tempdir().expect("tempdir");
        for index in 0..10 {
            std::fs::write(
                dir.path().join(format!("very-long-file-name-{index}.txt")),
                format!("line {index}\n"),
            )
            .expect("write");
        }
        let mut view = FilesView::new();
        view.open(dir.path());
        for index in 0..10 {
            view.open_file_for_test(&format!("very-long-file-name-{index}.txt"));
        }
        assert_eq!(view.active, Some(9));
        assert_eq!(view.pending_tab_scroll, Some(9));
        let mut ctx = cpui::Context::new(cpui::Theme::light());
        let mut target = cpui::Offscreen::new(700.0, 500.0, 1.0).expect("offscreen");
        let mut app = super::tests::Host {
            view,
            inspector: crate::inspector::Inspector::new(),
        };
        ctx.frame(&mut target, &mut app);
        ctx.frame(&mut target, &mut app);
        assert!(
            app.view.pending_tab_scroll.is_none(),
            "the scroll request is consumed"
        );
        let has_close = ctx.accessibility().nodes.iter().any(|(_, node)| {
            node.label()
                .is_some_and(|label| label.contains("very-long-file-name-9"))
        });
        assert!(has_close, "the active tab is on screen after scrolling");
    }

    /// Clicking a fold chevron hides the block's inner lines and clicking
    /// it again brings them back.
    #[test]
    fn clicking_a_fold_chevron_collapses_and_expands_the_block() {
        let dir = tempfile::tempdir().expect("tempdir");
        std::fs::write(
            dir.path().join("main.rs"),
            "fn a() {\n    let secret = 1;\n    let other = 2;\n}\nfn b() {}\n",
        )
        .expect("write");
        let mut view = FilesView::new();
        view.open(dir.path());
        view.open_file("main.rs");
        let (mut ctx, mut target, mut app) = host(view);
        ctx.frame(&mut target, &mut app);
        let has = |ctx: &cpui::Context, text: &str| {
            ctx.accessibility().nodes.iter().any(|(_, node)| {
                node.label().is_some_and(|label| label.contains(text))
                    || node.value().is_some_and(|value| value.contains(text))
            })
        };
        assert!(has(&ctx, "secret"), "the body is visible before folding");

        let click_fold = |ctx: &mut cpui::Context,
                          target: &mut cpui::Offscreen,
                          app: &mut super::tests::Host| {
            let bounds = ctx
                .accessibility()
                .nodes
                .iter()
                .find(|(_, node)| {
                    node.label()
                        .or_else(|| node.value())
                        .is_some_and(|label| label.starts_with("折叠代码"))
                })
                .and_then(|(_, node)| node.bounds())
                .expect("a fold chevron is on screen");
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

        click_fold(&mut ctx, &mut target, &mut app);
        assert!(has(&ctx, "fn a()"), "the opening line stays visible");
        assert!(!has(&ctx, "secret"), "the folded body must be hidden");

        click_fold(&mut ctx, &mut target, &mut app);
        assert!(has(&ctx, "secret"), "expanding brings the body back");
    }
}

#[cfg(test)]
mod tab_scroll_tests {
    use super::tests::Host;
    use super::FilesView;

    fn wide_tabs() -> (tempfile::TempDir, FilesView) {
        let dir = tempfile::tempdir().expect("tempdir");
        for index in 0..10 {
            std::fs::write(
                dir.path().join(format!("very-long-file-name-{index}.txt")),
                format!("line {index}\n"),
            )
            .expect("write");
        }
        let mut view = FilesView::new();
        view.open(dir.path());
        for index in 0..10 {
            view.open_file_for_test(&format!("very-long-file-name-{index}.txt"));
        }
        (dir, view)
    }

    /// The tab strip pans with the mouse wheel and with a click-drag; a
    /// drag does not select the tab it started on.
    #[test]
    fn the_tab_strip_scrolls_with_the_wheel_and_by_dragging() {
        let (_dir, view) = wide_tabs();
        let mut ctx = cpui::Context::new(cpui::Theme::light());
        let mut target = cpui::Offscreen::new(700.0, 500.0, 1.0).expect("offscreen");
        let mut app = Host {
            view,
            inspector: crate::inspector::Inspector::new(),
        };
        ctx.frame(&mut target, &mut app);
        ctx.frame(&mut target, &mut app);
        let strip = app.view.tab_strip_rect.expect("the tab strip drew");
        assert!(app.view.tab_scroll_x > 0.0, "the active tab was revealed");
        let before_wheel = app.view.tab_scroll_x;

        // A discrete mouse wheel notch pans the tabs sideways.
        ctx.input.pointer = Some((strip.x + 40.0, strip.y + strip.h / 2.0));
        ctx.input.scroll_notches = true;
        ctx.input.scroll = 3.0;
        ctx.frame(&mut target, &mut app);
        let after_wheel = app.view.tab_scroll_x;
        assert!(
            after_wheel < before_wheel,
            "a wheel pan changes the tab offset: {before_wheel} -> {after_wheel}"
        );
        ctx.input.scroll = 0.0;
        ctx.input.scroll_notches = false;

        // Press on the strip, drag left, release: the strip follows the
        // pointer and the drag does not switch tabs.
        let before_drag = app.view.tab_scroll_x;
        let active_before = app.view.active;
        let start = (strip.x + 80.0, strip.y + strip.h / 2.0);
        ctx.input.pointer = Some(start);
        (ctx.input.pressed, ctx.input.down) = (true, true);
        ctx.frame(&mut target, &mut app);
        (ctx.input.pressed, ctx.input.down) = (false, true);
        // Dragging right pans back toward the start of the strip (we are
        // already at the right end after revealing the active tab).
        ctx.input.pointer = Some((start.0 + 50.0, start.1));
        ctx.frame(&mut target, &mut app);
        ctx.frame(&mut target, &mut app);
        let after_drag = app.view.tab_scroll_x;
        assert!(
            after_drag < before_drag,
            "dragging right pans the strip back: {before_drag} -> {after_drag}"
        );
        (ctx.input.released, ctx.input.down) = (true, false);
        ctx.frame(&mut target, &mut app);
        assert!(app.view.tab_drag.is_none(), "the drag ends on release");
        assert_eq!(
            app.view.active, active_before,
            "a drag must not select another tab"
        );
    }
}

#[cfg(test)]
mod remote_view_tests {
    use super::tests::{host, repo, Host};
    use super::{FilesView, Panel, RepoData, TabContent, TREE_WIDTH};
    use std::collections::VecDeque;
    use std::sync::{Arc, Mutex};
    use std::time::{Duration, Instant};

    use crate::files::FileContent;
    use crate::remote_http::{HttpRequest, HttpResponse};
    use crate::remote_repo::{RemoteSearchHit, RemoteTreeEntry};
    use crate::remote_session::RemoteEvent;

    struct FakeTransport {
        replies: Mutex<VecDeque<HttpResponse>>,
        requests: Mutex<Vec<HttpRequest>>,
        delay: Duration,
    }

    impl FakeTransport {
        fn requests(&self) -> Vec<HttpRequest> {
            self.requests.lock().unwrap().clone()
        }

        fn new(replies: Vec<HttpResponse>) -> Arc<Self> {
            Arc::new(Self {
                replies: Mutex::new(replies.into()),
                requests: Mutex::new(Vec::new()),
                delay: Duration::ZERO,
            })
        }
        fn slow(replies: Vec<HttpResponse>) -> Arc<Self> {
            Arc::new(Self {
                replies: Mutex::new(replies.into()),
                requests: Mutex::new(Vec::new()),
                delay: Duration::from_millis(80),
            })
        }
    }

    impl crate::remote_http::HttpTransport for FakeTransport {
        fn send(&self, request: &HttpRequest) -> Result<HttpResponse, String> {
            if self.delay > Duration::ZERO {
                std::thread::sleep(self.delay);
            }
            self.requests.lock().unwrap().push(request.clone());
            self.replies
                .lock()
                .unwrap()
                .pop_front()
                .ok_or_else(|| "no fake reply".to_string())
        }
    }

    fn response(status: u16, headers: &[(&str, &str)], body: &str) -> HttpResponse {
        HttpResponse {
            status,
            headers: headers
                .iter()
                .map(|(name, value)| (name.to_string(), value.to_string()))
                .collect(),
            body: body.as_bytes().to_vec(),
            truncated: false,
        }
    }

    fn github_config(dir: &std::path::Path) -> std::path::PathBuf {
        let path = dir.join("accounts.toml");
        std::fs::write(
            &path,
            "[defaults]\naccount = \"Acct\"\n\n[[accounts]]\nname = \"Acct\"\nprovider = \"github\"\nlogin = \"acme\"\nemail = \"acme@example.test\"\n",
        )
        .expect("write config");
        path
    }

    fn metadata() -> HttpResponse {
        response(200, &[], r#"{"default_branch":"main"}"#)
    }

    fn tree(readme: bool, truncated: bool) -> HttpResponse {
        let entries = if readme {
            r#"[{"path":"README.md","type":"blob","size":4},{"path":"src","type":"tree"},{"path":"src/lib.rs","type":"blob","size":8}]"#
        } else {
            r#"[{"path":"src","type":"tree"},{"path":"src/lib.rs","type":"blob","size":8}]"#
        };
        response(
            200,
            &[],
            &format!(r#"{{"truncated":{truncated},"tree":{entries}}}"#),
        )
    }

    fn open_remote(
        dir: &std::path::Path,
        transport: Arc<dyn crate::remote_http::HttpTransport>,
    ) -> FilesView {
        let mut view = FilesView::new();
        view.open_remote_with(
            github_config(dir),
            "Acct".to_string(),
            "acme/app".to_string(),
            None,
            transport,
        );
        view
    }

    fn settle(view: &mut FilesView) {
        let deadline = Instant::now() + Duration::from_secs(3);
        loop {
            let changed = view.poll_remote();
            let settled = view
                .active_tab()
                .is_some_and(|tab| !matches!(tab.content, TabContent::Loading))
                || (changed && view.active_tab().is_none());
            if settled {
                return;
            }
            if Instant::now() > deadline {
                panic!("the remote repository never finished loading");
            }
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    fn screen_text(ctx: &cpui::Context) -> String {
        ctx.accessibility()
            .nodes
            .iter()
            .filter_map(|(_, node)| node.value().or_else(|| node.label()))
            .collect::<Vec<_>>()
            .join(" | ")
    }

    fn right_click(
        ctx: &mut cpui::Context,
        target: &mut cpui::Offscreen,
        app: &mut Host,
        label: &str,
    ) {
        let node = ctx
            .accessibility()
            .nodes
            .iter()
            .find(|(_, node)| {
                node.bounds()
                    .is_some_and(|bounds| bounds.x0 < TREE_WIDTH as f64)
                    && (node.label() == Some(label) || node.value() == Some(label))
            })
            .map(|(_, node)| node.clone())
            .unwrap_or_else(|| panic!("the {label} tree row is on screen"));
        let bounds = node.bounds().expect("the row has bounds");
        let at = (
            (bounds.x0 + bounds.x1) as f32 / 2.0,
            (bounds.y0 + bounds.y1) as f32 / 2.0,
        );
        ctx.input.pointer = Some(at);
        ctx.input.secondary = true;
        ctx.frame(target, app);
        ctx.input.secondary = false;
        ctx.frame(target, app);
    }

    #[test]
    fn a_remote_repository_is_identified_by_account_and_name() {
        let dir = tempfile::tempdir().expect("tempdir");
        let view = open_remote_provider(dir.path(), "github", FakeTransport::new(Vec::new()));
        assert!(view.is_repo("Acct", "acme/app"));
        assert!(
            !view.is_repo("Other", "acme/app"),
            "the same repository name under another account is another repository"
        );
        assert!(!view.is_repo("Acct", "other/repo"));
    }

    #[test]
    fn remote_header_shows_remote_badge_and_branch_and_hides_local_actions() {
        let dir = tempfile::tempdir().expect("tempdir");
        let view = open_remote(
            dir.path(),
            FakeTransport::new(vec![
                metadata(),
                tree(true, false),
                response(200, &[], "# hi\n"),
            ]),
        );
        let (mut ctx, mut target, mut app) = host(view);
        ctx.frame(&mut target, &mut app);
        settle(&mut app.view);
        ctx.frame(&mut target, &mut app);
        let text = screen_text(&ctx);
        for expected in ["远程", "acme/app", "main"] {
            assert!(
                text.contains(expected),
                "the remote header must show {expected}: {text}"
            );
        }
        right_click(&mut ctx, &mut target, &mut app, "README.md");
        let text = screen_text(&ctx);
        assert!(
            !text.contains(crate::i18n::t("新建文件")),
            "remote mode must not offer local file creation: {text}"
        );
        assert!(
            !text.contains(crate::i18n::t("在访达中显示")),
            "remote mode must not offer Finder actions: {text}"
        );
    }

    #[test]
    fn remote_tree_opens_readme_tab_and_file_content_loads_async() {
        let dir = tempfile::tempdir().expect("tempdir");
        let view = open_remote(
            dir.path(),
            FakeTransport::slow(vec![
                metadata(),
                tree(true, true),
                response(200, &[], "# hi\n"),
            ]),
        );
        let (mut ctx, mut target, mut app) = host(view);
        ctx.frame(&mut target, &mut app);
        assert!(
            screen_text(&ctx).contains(crate::i18n::t("加载中…")),
            "the tree is loading before any event lands"
        );
        settle(&mut app.view);
        ctx.frame(&mut target, &mut app);
        let text = screen_text(&ctx);
        assert!(
            text.contains("hi") && !text.contains("# hi"),
            "the README's markdown is rendered: {text}"
        );
        assert!(
            text.contains(crate::i18n::t("文件树仅显示部分内容")),
            "a truncated tree says so: {text}"
        );
        let tab = app.view.active_tab().expect("the README opened");
        assert_eq!(tab.path, "README.md");
        assert_eq!(tab.name, "README.md");
        assert_eq!(
            tab.content,
            TabContent::Ready(FileContent::Text {
                lines: vec!["# hi".to_string()],
                truncated: false
            })
        );

        // A failed tree is an error on screen, not an empty tree.
        let dir = tempfile::tempdir().expect("tempdir");
        let view = open_remote(
            dir.path(),
            FakeTransport::new(vec![metadata(), response(500, &[], "boom")]),
        );
        let (mut ctx, mut target, mut app) = host(view);
        settle(&mut app.view);
        ctx.frame(&mut target, &mut app);
        let text = screen_text(&ctx);
        assert!(
            text.contains("HTTP 500") && text.contains("boom"),
            "a failed tree shows its reason: {text}"
        );
    }

    #[test]
    fn remote_file_error_and_switch_discards_stale_events() {
        let dir = tempfile::tempdir().expect("tempdir");
        let view = open_remote(
            dir.path(),
            FakeTransport::new(vec![
                metadata(),
                tree(true, false),
                response(404, &[], "missing"),
            ]),
        );
        let (mut ctx, mut target, mut app) = host(view);
        settle(&mut app.view);
        ctx.frame(&mut target, &mut app);
        match &app.view.active_tab().expect("the README tab").content {
            TabContent::Error(message) => {
                assert!(
                    message.contains("HTTP 404"),
                    "the error names it: {message}"
                );
            }
            other => panic!("a failed file read is an error, got {other:?}"),
        }

        // Open a second remote repository; a late event from the first one
        // must not land in the new one's state.
        let dir2 = tempfile::tempdir().expect("tempdir");
        app.view.open_remote_with(
            github_config(dir2.path()),
            "Acct".to_string(),
            "other/repo".to_string(),
            None,
            FakeTransport::new(vec![metadata(), tree(false, false)]),
        );
        app.view.apply_remote_event(RemoteEvent::File {
            generation: 0,
            path: "README.md".to_string(),
            result: Ok(FileContent::Text {
                lines: vec!["stale".to_string()],
                truncated: false,
            }),
        });
        let tab = app.view.active_tab();
        assert!(
            tab.is_none_or(|tab| !matches!(tab.content, TabContent::Ready(_))),
            "a stale event from the old repository is discarded"
        );
    }

    #[test]
    fn local_open_still_sets_local_ready_content() {
        let dir = repo();
        let mut view = FilesView::new();
        view.open(dir.path());
        let tab = view.active_tab().expect("the README opened");
        assert!(matches!(tab.content, TabContent::Ready(_)));
        assert!(!view.is_remote());
        let _ = RemoteTreeEntry {
            path: String::new(),
            is_dir: false,
            size: None,
        };
    }

    fn provider_config(dir: &std::path::Path, provider: &str) -> std::path::PathBuf {
        let path = dir.join("accounts.toml");
        let url = match provider {
            "gitlab" => "\nurl = \"https://gitlab.example.test\"\n",
            _ => "\n",
        };
        std::fs::write(
            &path,
            format!(
                "[defaults]\naccount = \"Acct\"\n\n[[accounts]]\nname = \"Acct\"\nprovider = \"{provider}\"\nlogin = \"acme\"\nemail = \"acme@example.test\"\n{url}"
            ),
        )
        .expect("write config");
        path
    }

    fn open_remote_provider(
        dir: &std::path::Path,
        provider: &str,
        transport: Arc<dyn crate::remote_http::HttpTransport>,
    ) -> FilesView {
        let mut view = FilesView::new();
        view.open_remote_with(
            provider_config(dir, provider),
            "Acct".to_string(),
            "acme/app".to_string(),
            None,
            transport,
        );
        view
    }

    fn remote_generation(view: &FilesView) -> u64 {
        match &view.repo_data {
            Some(RepoData::Remote(state)) => state.generation,
            _ => panic!("a remote repository is open"),
        }
    }

    fn search_state(view: &FilesView) -> (&Vec<RemoteSearchHit>, bool, Option<&String>) {
        match &view.repo_data {
            Some(RepoData::Remote(state)) => (
                &state.search_results,
                state.search_truncated,
                state.search_error.as_ref(),
            ),
            _ => panic!("a remote repository is open"),
        }
    }

    fn click_text(
        ctx: &mut cpui::Context,
        target: &mut cpui::Offscreen,
        app: &mut Host,
        text: &str,
    ) {
        let node = ctx
            .accessibility()
            .nodes
            .iter()
            .find(|(_, node)| {
                node.label().is_some_and(|label| label.contains(text))
                    || node.value().is_some_and(|value| value.contains(text))
            })
            .map(|(_, node)| node.clone())
            .unwrap_or_else(|| panic!("a node holding {text} is on screen"));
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

    #[test]
    fn remote_search_waits_for_submit_and_shows_results() {
        let dir = tempfile::tempdir().expect("tempdir");
        let items: Vec<String> = (0..100)
            .map(|index| {
                if index == 0 {
                    r#"{"path":"src/lib.rs","startline":12,"data":"needle line"}"#.to_string()
                } else {
                    format!(
                        r#"{{"path":"src/other{index}.rs","startline":{},"data":"other {index}"}}"#,
                        index + 1
                    )
                }
            })
            .collect();
        let search_body = format!("[{}]", items.join(","));
        let transport = FakeTransport::new(vec![
            response(200, &[], r#"{"id":42,"default_branch":"main"}"#),
            tree(false, false),
            response(200, &[], &search_body),
        ]);
        let view = open_remote_provider(dir.path(), "gitlab", transport.clone());
        let (mut ctx, mut target, mut app) = host(view);
        settle(&mut app.view);
        app.view.panel = Panel::Search;

        // Typing alone asks nothing: the search API is not a per-keystroke
        // endpoint (and GitHub's search is rate-limited on its own).
        app.view.search_query = "needle".to_string();
        ctx.frame(&mut target, &mut app);
        assert!(
            !transport
                .requests()
                .iter()
                .any(|request| request.url.contains("/search")),
            "no search request before submit"
        );

        app.view.submit_remote_search();
        ctx.frame(&mut target, &mut app);
        assert!(
            screen_text(&ctx).contains(crate::i18n::t("搜索中…")),
            "the search says it is running"
        );
        settle(&mut app.view);
        ctx.frame(&mut target, &mut app);
        let text = screen_text(&ctx);
        assert!(text.contains("src/lib.rs"), "the hit's path: {text}");
        assert!(text.contains("needle line"), "the snippet: {text}");
        assert!(
            text.contains(&crate::i18n::fill(
                crate::i18n::t("仅显示前 {} 条结果"),
                &[crate::i18n::arg(&100)],
            )),
            "the cap is said, not silent: {text}"
        );

        click_text(&mut ctx, &mut target, &mut app, "src/lib.rs");
        let tab = app.view.active_tab().expect("the hit opened the file");
        assert_eq!(tab.path, "src/lib.rs");
        assert_eq!(app.view.pending_scroll, Some(11), "line 12 is 0-based 11");
    }

    #[test]
    fn github_search_without_line_number_jumps_after_file_loads() {
        let dir = tempfile::tempdir().expect("tempdir");
        let transport = FakeTransport::new(vec![
            metadata(),
            tree(false, false),
            response(
                200,
                &[],
                r#"{"total_count":1,"incomplete_results":false,"items":[{"path":"src/lib.rs","text_matches":[{"fragment":"needle line"}]}]}"#,
            ),
            response(200, &[], "one\ntwo\nneedle here\nfour\n"),
        ]);
        let view = open_remote_provider(dir.path(), "github", transport);
        let (mut ctx, mut target, mut app) = host(view);
        settle(&mut app.view);
        app.view.panel = Panel::Search;
        app.view.search_query = "needle".to_string();
        app.view.submit_remote_search();
        settle(&mut app.view);
        ctx.frame(&mut target, &mut app);
        click_text(&mut ctx, &mut target, &mut app, "src/lib.rs");
        settle(&mut app.view);
        assert_eq!(
            app.view.active_tab().map(|tab| tab.path.as_str()),
            Some("src/lib.rs")
        );
        assert_eq!(app.view.search_file, "needle");
        assert_eq!(app.view.pending_scroll, Some(2), "needle is line 3");

        // No line in the file: the tab still opens, at the top rather than
        // at a guessed position.
        let dir = tempfile::tempdir().expect("tempdir");
        let transport = FakeTransport::new(vec![
            metadata(),
            tree(false, false),
            response(
                200,
                &[],
                r#"{"total_count":1,"incomplete_results":false,"items":[{"path":"src/lib.rs","text_matches":[{"fragment":"needle line"}]}]}"#,
            ),
            response(200, &[], "one\ntwo\nthree\n"),
        ]);
        let view = open_remote_provider(dir.path(), "github", transport);
        let (mut ctx, mut target, mut app) = host(view);
        settle(&mut app.view);
        app.view.panel = Panel::Search;
        app.view.search_query = "needle".to_string();
        app.view.submit_remote_search();
        settle(&mut app.view);
        ctx.frame(&mut target, &mut app);
        click_text(&mut ctx, &mut target, &mut app, "src/lib.rs");
        settle(&mut app.view);
        assert_eq!(
            app.view.active_tab().map(|tab| tab.path.as_str()),
            Some("src/lib.rs")
        );
        assert_eq!(app.view.pending_scroll, None, "nothing to jump to");
    }

    #[test]
    fn remote_search_unsupported_and_rate_limit_show_messages_not_empty() {
        let dir = tempfile::tempdir().expect("tempdir");
        let transport = FakeTransport::new(vec![metadata(), tree(false, false)]);
        let view = open_remote_provider(dir.path(), "github", transport);
        let (mut ctx, mut target, mut app) = host(view);
        settle(&mut app.view);
        app.view.panel = Panel::Search;
        app.view.search_query = "needle".to_string();
        app.view.submit_remote_search();
        let generation = remote_generation(&app.view);

        app.view.apply_remote_event(RemoteEvent::Search {
            generation,
            query: "needle".to_string(),
            result: Err(crate::remote_http::RemoteError::new(
                crate::remote_http::RemoteErrorKind::Unsupported,
                "unsupported",
            )),
        });
        ctx.frame(&mut target, &mut app);
        let text = screen_text(&ctx);
        assert!(
            text.contains(crate::i18n::t("此服务器不支持内容搜索")),
            "the unsupported case names itself: {text}"
        );
        assert!(!text.contains(crate::i18n::t("没有匹配的行")));

        app.view.apply_remote_event(RemoteEvent::Search {
            generation,
            query: "needle".to_string(),
            result: Err(crate::remote_http::RemoteError::new(
                crate::remote_http::RemoteErrorKind::RateLimit,
                "rate limited",
            )),
        });
        ctx.frame(&mut target, &mut app);
        let text = screen_text(&ctx);
        assert!(
            text.contains(crate::i18n::t("API 限流，请稍后重试")),
            "the rate-limit case names itself: {text}"
        );
        assert!(!text.contains(crate::i18n::t("没有匹配的行")));
    }

    #[test]
    fn stale_remote_search_result_is_ignored_after_query_change() {
        let dir = tempfile::tempdir().expect("tempdir");
        let transport = FakeTransport::new(vec![metadata(), tree(false, false)]);
        let view = open_remote_provider(dir.path(), "github", transport);
        let (mut _ctx, mut _target, mut app) = host(view);
        settle(&mut app.view);
        let generation = remote_generation(&app.view);

        app.view.search_query = "a".to_string();
        app.view.submit_remote_search();
        app.view.search_query = "b".to_string();
        app.view.submit_remote_search();

        let stale = crate::remote_repo::RemoteSearchResult {
            hits: vec![RemoteSearchHit {
                path: "a.rs".to_string(),
                line: Some(1),
                snippet: "stale".to_string(),
            }],
            truncated: false,
        };
        app.view.apply_remote_event(RemoteEvent::Search {
            generation,
            query: "a".to_string(),
            result: Ok(stale),
        });
        let (results, _, _) = search_state(&app.view);
        assert!(
            results.is_empty(),
            "a result for the old query is discarded"
        );

        let fresh = crate::remote_repo::RemoteSearchResult {
            hits: vec![RemoteSearchHit {
                path: "b.rs".to_string(),
                line: Some(2),
                snippet: "fresh".to_string(),
            }],
            truncated: false,
        };
        app.view.apply_remote_event(RemoteEvent::Search {
            generation,
            query: "b".to_string(),
            result: Ok(fresh),
        });
        let (results, _, error) = search_state(&app.view);
        assert_eq!(results.len(), 1);
        assert_eq!(results[0].path, "b.rs");
        assert!(error.is_none());
    }

    fn gitlab_metadata() -> HttpResponse {
        response(200, &[], r#"{"id":42,"default_branch":"main"}"#)
    }

    fn gitlab_commits() -> HttpResponse {
        response(
            200,
            &[],
            r#"[{"id":"1234567890","short_id":"1234567","author_name":"Ada","authored_date":"2026-12-02T01:00:00Z","title":"feat: two","stats":{"additions":7,"deletions":2,"total":9}}]"#,
        )
    }

    fn github_commits() -> HttpResponse {
        response(
            200,
            &[],
            r#"[{"sha":"abcdef123456","commit":{"author":{"name":"Ada","date":"2026-12-01T10:02:03Z"},"message":"fix: one"}}]"#,
        )
    }

    #[test]
    fn remote_history_loads_on_panel_open_and_shows_gitlab_stats() {
        let dir = tempfile::tempdir().expect("tempdir");
        let transport = FakeTransport::slow(vec![
            gitlab_metadata(),
            tree(false, false),
            gitlab_commits(),
        ]);
        let view = open_remote_provider(dir.path(), "gitlab", transport.clone());
        let (mut ctx, mut target, mut app) = host(view);
        settle(&mut app.view);
        app.view.panel = Panel::History;
        ctx.frame(&mut target, &mut app);
        assert!(
            matches!(
                &app.view.repo_data,
                Some(RepoData::Remote(state)) if state.history_requested
            ),
            "switching to the history panel asks for the commits"
        );
        assert!(
            screen_text(&ctx).contains(crate::i18n::t("加载中…")),
            "the commits are loading"
        );
        settle(&mut app.view);
        ctx.frame(&mut target, &mut app);
        let text = screen_text(&ctx);
        for expected in ["1234567", "Ada", "2026-12-02", "feat: two", "+7", "-2"] {
            assert!(
                text.contains(expected),
                "the commit row must show {expected}: {text}"
            );
        }
    }

    #[test]
    fn github_commit_list_shows_no_fake_zero_stats_until_detail() {
        let dir = tempfile::tempdir().expect("tempdir");
        let transport = FakeTransport::new(vec![
            metadata(),
            tree(false, false),
            github_commits(),
            response(
                200,
                &[],
                r#"{"sha":"abcdef123456","files":[
                    {"filename":"src/a.rs","additions":3,"deletions":1,"patch":"@@ -1 +1,2 @@\n-old\n+new"},
                    {"filename":"assets/logo.png","additions":0,"deletions":0}
                ]}"#,
            ),
        ]);
        let view = open_remote_provider(dir.path(), "github", transport);
        let (mut ctx, mut target, mut app) = host(view);
        settle(&mut app.view);
        app.view.panel = Panel::History;
        ctx.frame(&mut target, &mut app);
        settle(&mut app.view);
        ctx.frame(&mut target, &mut app);
        let text = screen_text(&ctx);
        assert!(
            !text.contains("+0") && !text.contains(" -0"),
            "a commit without detail must not fake zero stats: {text}"
        );

        click_text(&mut ctx, &mut target, &mut app, "fix: one");
        settle(&mut app.view);
        ctx.frame(&mut target, &mut app);
        let text = screen_text(&ctx);
        assert!(
            text.contains("+3") && text.contains("-1"),
            "the detail's counts show once it lands: {text}"
        );
        assert!(app.view.history[0].detail_loaded);
        let rows = crate::history::split_rows(&app.view.history_diff);
        assert!(
            rows.iter()
                .any(|row| matches!(row, crate::history::DiffRow::Pair { .. })),
            "the patch renders as split rows"
        );

        click_text(&mut ctx, &mut target, &mut app, "assets/logo.png");
        ctx.frame(&mut target, &mut app);
        let text = screen_text(&ctx);
        assert!(
            text.contains(crate::i18n::t("这个文件在提交里没有文本差异")),
            "a file without a patch says so: {text}"
        );
    }

    #[test]
    fn gitlab_remote_history_detail_maps_too_large_and_truncated_note() {
        let dir = tempfile::tempdir().expect("tempdir");
        let items: Vec<String> = (0..301)
            .map(|index| {
                if index == 0 {
                    r#"{"old_path":"big.bin","new_path":"big.bin","too_large":true,"diff":""}"#
                        .to_string()
                } else {
                    format!(
                        r#"{{"old_path":"f{index}.rs","new_path":"f{index}.rs","diff":"@@ -1 +1 @@\n-a\n+b"}}"#
                    )
                }
            })
            .collect();
        let transport = FakeTransport::new(vec![
            gitlab_metadata(),
            tree(false, false),
            gitlab_commits(),
            response(200, &[], &format!("[{}]", items.join(","))),
        ]);
        let view = open_remote_provider(dir.path(), "gitlab", transport);
        let (mut ctx, mut target, mut app) = host(view);
        settle(&mut app.view);
        app.view.panel = Panel::History;
        ctx.frame(&mut target, &mut app);
        settle(&mut app.view);
        ctx.frame(&mut target, &mut app);
        click_text(&mut ctx, &mut target, &mut app, "feat: two");
        settle(&mut app.view);
        ctx.frame(&mut target, &mut app);
        let text = screen_text(&ctx);
        assert!(
            text.contains(crate::i18n::t("提交的改动文件超过上限，仅显示前 300 个")),
            "the file cap is said, not silent: {text}"
        );
        click_text(&mut ctx, &mut target, &mut app, "big.bin");
        ctx.frame(&mut target, &mut app);
        let text = screen_text(&ctx);
        assert!(
            text.contains(crate::i18n::t("这个文件在提交里没有文本差异")),
            "a too-large file says it has no textual diff: {text}"
        );
    }

    #[test]
    fn remote_history_detail_loading_ignores_stale_commit_selection() {
        let dir = tempfile::tempdir().expect("tempdir");
        let commits = r#"[
            {"id":"aaaa1111111","short_id":"aaaa111","author_name":"Ada","authored_date":"2026-12-01T00:00:00Z","title":"first"},
            {"id":"bbbb2222222","short_id":"bbbb222","author_name":"Grace","authored_date":"2026-12-02T00:00:00Z","title":"second"}
        ]"#;
        let transport = FakeTransport::new(vec![
            gitlab_metadata(),
            tree(false, false),
            response(200, &[], commits),
        ]);
        let view = open_remote_provider(dir.path(), "gitlab", transport);
        let (mut ctx, mut target, mut app) = host(view);
        settle(&mut app.view);
        app.view.panel = Panel::History;
        ctx.frame(&mut target, &mut app);
        settle(&mut app.view);
        let generation = remote_generation(&app.view);

        app.view.select_commit(1);
        app.view.apply_remote_event(RemoteEvent::CommitDetail {
            generation,
            sha: "aaaa1111111".to_string(),
            result: Ok(crate::remote_repo::RemoteCommitDetail {
                files: vec![crate::history::ChangedFile {
                    path: "a.rs".to_string(),
                    added: 1,
                    deleted: 0,
                }],
                patches: vec![Some("@@ -1 +1 @@\n-a\n+b".to_string())],
                truncated: false,
            }),
        });
        assert_eq!(app.view.history_selected, Some(1), "the selection stays");
        assert!(
            !app.view.history[1].detail_loaded,
            "the selected commit is still waiting for its own detail"
        );
        assert!(
            app.view.history_file.is_none(),
            "another commit's detail did not select a file here"
        );
    }
}
