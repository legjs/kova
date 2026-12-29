//! The repos panel: the repositories each account can reach.
//!
//! This is the browsing half of the tool. The listing itself is the
//! library's answer -- [`model::list_repos`] calls the same function
//! `kova repos` calls -- and this panel only decides how to show it.
//!
//! The shape follows how a user thinks about several accounts at once:
//! **account, then owner, then repository**. The account is the outermost
//! level because the same repository name under two accounts is two
//! different repositories, and a list that hid the account would make them
//! look like one (R8).
//!
//! The layout is two columns, the way a repository browser is usually
//! arranged: the accounts on the left, the repositories of the selected one
//! on the right. A single column of everything would put 82 repositories of
//! two accounts in one list, and the account -- the thing the user is
//! actually choosing between -- would be a column of repeated text.
//!
//! The provider's own visibility field is shown when it has one. tea's answer
//! carries none, so a Gitea repository says 未标注 rather than 公开 -- saying
//! "public" would be a claim the provider never made (R8).

use std::collections::HashMap;
use std::path::Path;

use cpui::{IconName, Theme, Ui};

use crate::model::{self, RepoGroup, ReposState};
use crate::widgets;

/// What a background clone reports.
pub enum CloneEvent {
    /// One line of the clone's progress, as git printed it.
    Progress(String),
    /// The clone finished, with the new repository's path or the reason it
    /// did not.
    Done(Result<std::path::PathBuf, String>),
}

/// What a repository card asked the app to open: a local working tree, or a
/// remote repository to browse read-only through its provider's API.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum OpenRepo {
    Local(std::path::PathBuf),
    Remote { account: String, full_name: String },
}

/// Whether `provider` can be browsed without cloning it.
fn remote_browsable(provider: &str) -> bool {
    provider == "github" || provider == "gitlab"
}

/// The clone running now.
///
/// One at a time: two clones writing the disk at once make two progress
/// lines that both look stuck, and there is no queue anyone asked for.
pub struct CloneJob {
    /// The repository being cloned, by `full_name`.
    pub repo: String,
    /// The last progress line, for the card to show.
    pub progress: String,
    receiver: std::sync::mpsc::Receiver<CloneEvent>,
}

impl CloneJob {
    /// A job with no worker behind it, for tests that only read its state.
    #[cfg(test)]
    pub fn for_tests(repo: &str, progress: &str) -> CloneJob {
        let (sender, receiver) = std::sync::mpsc::channel();
        drop(sender);
        CloneJob {
            repo: repo.to_string(),
            progress: progress.to_string(),
            receiver,
        }
    }
}

/// The repos panel's state.
///
/// The listing is not held here: it is fetched when the user asks for it and
/// kept in [`model::ReposState`], so a frame that draws the panel does not
/// read the network. That is the whole reason the state lives apart from the
/// view (R8).
#[derive(Default)]
pub struct ReposView {
    /// The last listing.
    pub state: ReposState,
    /// The account being listed, or `None` for all of them.
    pub account: Option<String>,
    /// The error of a listing that could not happen at all.
    pub error: Option<String>,
    /// Whether the local repositories are looked for.
    ///
    /// Off by default: the scan walks the disk, and a user who only wanted
    /// to see what is on the server should not have to wait for it.
    pub show_local: bool,
    /// The provider avatar of each account, fetched once when the listing
    /// runs: the account at the sidebar's foot is a person, and the
    /// person's picture is their own, not a provider's initials (R8).
    pub avatars: std::collections::HashMap<String, cpui::Bitmap>,
    /// The account shown in the repository column.
    ///
    /// `None` means all of them. The listing is per account, but the *view*
    /// is one account at a time, because 91 repositories of two accounts in
    /// one column is a list, not a browser.
    pub selected: Option<String>,
    /// The clone running now, if one is.
    pub clone: Option<CloneJob>,
    /// What the search box holds, filtering the cards by name or
    /// description.
    pub search: String,
    /// The visibility filter: all, private only, or public only.
    pub filter: RepoFilter,
    /// The repository a click is asking about cloning, as
    /// `(full_name, clone_url)`: the confirm dialog is open for it.
    pub confirm_clone: Option<(String, String)>,
    /// The repositories recently opened, newest first: what the right side
    /// shows when nothing is open. Kept to a handful, because "recent" is
    /// a short list or it is not recent.
    pub recent: Vec<String>,
    /// The account each recently opened remote repository belongs to: a
    /// name alone cannot say whose token browses it when two accounts own
    /// the same name (R8).
    recent_accounts: HashMap<String, String>,
    /// Whether a background refresh is running (the list shows a loading
    /// state instead of freezing the frame).
    pub refreshing: bool,
    /// The running refresh's outcome arrives here; the waker wakes `update`.
    refresh_rx: Option<std::sync::mpsc::Receiver<RefreshOutcome>>,
    /// Which account the running refresh was for (`None` = all accounts).
    refresh_for: Option<Option<String>>,
    /// Where the merged listing is saved when the refresh lands.
    refresh_cache: Option<std::path::PathBuf>,
    /// When each account's listing last came from the provider (in-memory
    /// freshness: switching back within a couple of minutes reuses it
    /// without another round of network requests).
    refreshed_at: std::collections::HashMap<String, std::time::Instant>,
}

/// What a background refresh produced: fresh avatars and the listing (or
/// its failure).
struct RefreshOutcome {
    avatars: Vec<(String, cpui::Bitmap)>,
    state: Result<ReposState, String>,
}

/// The visibility filter of the cards.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum RepoFilter {
    #[default]
    All,
    Private,
    Public,
    /// Only repositories already cloned on this machine.
    Cloned,
}

impl ReposView {
    /// A panel that has not listed anything yet.
    pub fn new() -> ReposView {
        ReposView::default()
    }

    /// Whether `account`'s listing was refreshed recently enough to reuse
    /// without asking the provider again (switching accounts back and forth
    /// should not wait on the network every time).
    pub fn is_fresh(&self, account: &str) -> bool {
        self.refreshed_at
            .get(account)
            .is_some_and(|at| at.elapsed() < std::time::Duration::from_secs(120))
    }

    /// Remembers `repo` as recently opened: newest first, no duplicates,
    /// a handful kept -- "recent" is a short list or it is not recent.
    pub fn remember(&mut self, repo: &str) {
        self.recent.retain(|name| name != repo);
        self.recent.insert(0, repo.to_string());
        self.recent.truncate(8);
        self.recent_accounts.remove(repo);
    }

    /// Remembers a remotely opened repository with the account whose
    /// credential browsed it, so the recent card can open it the same way.
    pub fn remember_remote(&mut self, account: &str, repo: &str) {
        self.remember(repo);
        self.recent_accounts
            .insert(repo.to_string(), account.to_string());
    }

    /// The account a recently opened remote repository belongs to.
    pub fn recent_account(&self, repo: &str) -> Option<String> {
        self.recent_accounts.get(repo).cloned()
    }

    /// The local path of a recently-opened repository, if it is still in
    /// the listing: the recent row opens it the same way the list does.
    pub fn recent_path(&self, repo: &str) -> Option<std::path::PathBuf> {
        self.state
            .groups
            .iter()
            .flat_map(|group| &group.repos)
            .find(|row| row.full_name == repo)
            .and_then(|row| row.local_path.clone())
    }

    /// A panel holding the last listing, restored from `cache`.
    ///
    /// The listing is what takes the network; a visit that can show the
    /// one from last time says something instead of asking again. Local
    /// marks are re-checked against the disk as the cache is read, so a
    /// clone deleted since is not claimed to be here (R8).
    pub fn restored(cache: Option<&std::path::Path>, config: Option<&Path>) -> ReposView {
        let mut view = ReposView::default();
        if let Some(state) = cache.and_then(crate::repos_cache::load) {
            view.state = state;
        }
        // The restored listing is re-marked against the disk, not trusted:
        // the cache is the network's answer, the local marks are this
        // machine's fact, and a sidebar of "not cloned" over a folder of
        // clones is wrong-and-quiet (R8) -- the bug this replaces.
        if let Some(config) = config {
            if let Ok(config) = kova::config::Config::load(config) {
                let found = model::scan_local(&config);
                for group in &mut view.state.groups {
                    kova::repos::mark_repos(&mut group.repos, &found);
                }
            }
        }
        view.show_local = true;
        view
    }

    /// The clone's news, if any: progress goes into the job, a finished
    /// clone becomes a local mark in the listing and the path to open.
    ///
    /// Called once per frame from the app's update, which is what the
    /// worker's waker wakes. Nothing here draws.
    pub fn poll(&mut self, cache: Option<&std::path::Path>) -> Option<std::path::PathBuf> {
        let job = self.clone.as_mut()?;
        let mut finished = None;
        loop {
            match job.receiver.try_recv() {
                Ok(CloneEvent::Progress(line)) => job.progress = line,
                Ok(CloneEvent::Done(result)) => {
                    finished = Some(result);
                    break;
                }
                Err(_) => break,
            }
        }
        let (result, repo) = (finished?, job.repo.clone());
        self.clone = None;
        match result {
            Ok(path) => {
                // The listing now holds a local clone: the card must say so
                // without a refresh, because the user just watched it happen.
                for group in &mut self.state.groups {
                    for row in &mut group.repos {
                        if row.full_name == repo {
                            row.local_path = Some(path.clone());
                        }
                    }
                }
                if let Some(cache) = cache {
                    let _ = crate::repos_cache::save(cache, &self.state);
                }
                Some(path)
            }
            Err(message) => {
                self.error = Some(message);
                None
            }
        }
    }

    /// The group the repository column is showing.
    ///
    /// The first group when none is chosen, so the panel is never empty just
    /// because the user has not clicked anything yet.
    fn shown<'a>(&'a self, groups: &'a [RepoGroup]) -> Option<&'a RepoGroup> {
        match &self.selected {
            Some(name) => groups.iter().find(|group| &group.account == name),
            None => groups.first(),
        }
    }
}

/// Draw the panel, reporting the repository a card asked to open.
///
/// A cloned card opens its working tree; an uncloned GitHub/GitLab card
/// opens the remote browser; an uncloned Gitea card asks about cloning.
/// `None` means nothing was clicked and the panel stays.
pub fn render(
    ui: &mut Ui<'_>,
    view: &mut ReposView,
    config_file: Option<&Path>,
    waker: Option<&cpui::Waker>,
) -> Option<OpenRepo> {
    let theme = ui.theme();
    let mut opened = None;

    ui.column().w_fill().h_fill().gap(14).children(|ui| {
        render_toolbar(ui, view, config_file, waker);
        if view.refreshing {
            ui.row().w_fill().gap(8).items_center().children(|ui| {
                ui.button(crate::i18n::t("正在刷新仓库列表…"))
                    .loading(true)
                    .small()
                    .ghost();
            });
        }

        // The accounts that could not be listed are said above the list.
        // A panel that showed only the ones that worked would look like the
        // others do not exist, and a silent account is the failure this
        // project exists to prevent (R8).
        for (account, message) in &view.state.failures {
            crate::widgets::error_banner(
                ui,
                format!(
                    "{account}：{}",
                    crate::messages::repos_error(account, message)
                ),
            );
        }

        if let Some(path) = render_repositories(ui, view, &theme, config_file, waker) {
            opened = Some(path);
        }
    });

    opened
}

/// The bar across the top: the counts, and the actions.
///
/// The panel's name is in the head above; the head's 刷新 is the same
/// action as the one here, and both call [`refresh`] -- the action lives
/// once (R8).
fn render_toolbar(
    ui: &mut Ui<'_>,
    view: &mut ReposView,
    config_file: Option<&Path>,
    waker: Option<&cpui::Waker>,
) {
    // The compact toolbar: one row of controls on the panel's ground, no
    // card of its own. The account pills, the search, the filters and the
    // toggles are all one question -- "what am I looking at?" -- and one
    // question is one row, not a card the repository list has to scroll
    // past (R8).
    let theme = ui.theme();
    ui.column().w_fill().gap(8).children(|ui| {
        ui.row().w_fill().gap(8).items_center().children(|ui| {
            // The account pills, small: the same mark the nav uses for its
            // selection (R8).
            let groups: Vec<String> = view
                .state
                .groups
                .iter()
                .map(|g| g.account.clone())
                .collect();
            let chosen = view.selected.clone().or_else(|| groups.first().cloned());
            for account in &groups {
                let selected = chosen.as_deref() == Some(account.as_str());
                let mut item = ui.button(account.clone()).small();
                if selected {
                    item = item.primary();
                } else {
                    item = item.outline();
                }
                if item.clicked() {
                    view.selected = Some(account.clone());
                    request_refresh(view, config_file, waker);
                }
            }

            ui.spacer();

            // The search box: filters the cards by name or description as
            // it is typed, because a search that waited for Enter is a
            // search answering a question the user has moved past.
            ui.text_input(&mut view.search)
                .placeholder(crate::i18n::t("搜索仓库"))
                .small()
                .w(200.0);

            // The visibility filter, as a small segmented control.
            let mut filter = view.filter;
            ui.segmented(&mut filter).small().children(|group| {
                group.item(RepoFilter::All, crate::i18n::t("全部"));
                group.item(RepoFilter::Private, crate::i18n::t("私有"));
                group.item(RepoFilter::Public, crate::i18n::t("公开"));
                group.item(RepoFilter::Cloned, crate::i18n::t("已克隆"));
            });
            view.filter = filter;

            // The local-scan toggle, icon-only beside the pills: the tooltip
            // carries the words, the row carries its space back. The
            // checkbox holds the flag itself, and the marks follow it at
            // once (R8).
            let mut show_local = view.show_local;
            ui.checkbox(&mut show_local, crate::i18n::t("标记本地克隆"));
            if show_local != view.show_local {
                view.show_local = show_local;
                remark_local(view, config_file);
            }

            if ui
                .button(crate::i18n::t("刷新"))
                .icon(IconName::Refresh)
                .icon_only()
                .ghost()
                .tooltip(crate::i18n::t("刷新"))
                .small()
                .clicked()
            {
                request_refresh(view, config_file, waker);
            }
        });

        // The counts, as one muted line under the controls rather than a
        // badge taking row space.
        if view.state.listed {
            let (_accounts, repos, cloned) = counts(&view.state);
            let cloned_note = if view.show_local {
                crate::i18n::fill(
                    crate::i18n::t(" · {} 个已克隆"),
                    &[crate::i18n::arg(&cloned)],
                )
            } else {
                String::new()
            };
            ui.text(crate::i18n::fill(
                crate::i18n::t("共 {} 个仓库{}"),
                &[crate::i18n::arg(&repos), crate::i18n::arg(&cloned_note)],
            ))
            .muted()
            .text_size(11.5);
        }

        if let Some(error) = &view.error {
            crate::widgets::error_banner(ui, error.clone());
        }
    });
    let _ = theme;
}

/// The sidebar's order and filter, shared by the sidebar list and the
/// cards: the user's own repositories first by recency, then the
/// organisations' by recency -- "my work, then the rest" is the order a
/// dashboard reads in (R8) -- and the visibility filter on top.
///
/// One function, so the two places that list repositories cannot
/// disagree about what is shown and in what order (R8).
pub fn ordered_filtered(view: &ReposView, config_file: Option<&Path>) -> Vec<model::RepoRow> {
    ordered_filtered_with_accounts(view, config_file)
        .into_iter()
        .map(|(_, _, repo)| repo)
        .collect()
}

/// The sidebar's listing with each repository's account and provider: the
/// same repository name under two accounts is two repositories, and a
/// click needs the account whose token should browse it (R8).
pub fn ordered_filtered_with_accounts(
    view: &ReposView,
    config_file: Option<&Path>,
) -> Vec<(String, String, model::RepoRow)> {
    let login = config_file
        .and_then(|path| kova::config::Config::load(path).ok())
        .and_then(|config| {
            config
                .account(
                    &view
                        .selected
                        .clone()
                        .or_else(|| config.accounts.first().map(|a| a.name.clone()))
                        .unwrap_or_default(),
                )
                .map(|account| account.login.clone())
        });
    let mut repos: Vec<(String, String, model::RepoRow)> = view
        .state
        .groups
        .iter()
        // The chosen account's repositories only: switching accounts must
        // not keep showing another account's list (None means all accounts,
        // as the panel's own account pills define it).
        .filter(|group| {
            view.selected
                .as_ref()
                .is_none_or(|selected| &group.account == selected)
        })
        .flat_map(|group| {
            group
                .repos
                .iter()
                .map(|repo| (group.account.clone(), group.provider.clone(), repo.clone()))
        })
        .filter(|(_, _, repo)| match view.filter {
            RepoFilter::All => true,
            RepoFilter::Private => repo.private,
            RepoFilter::Public => !repo.private,
            RepoFilter::Cloned => repo.local_path.is_some(),
        })
        .filter(|(_, _, repo)| {
            view.search.is_empty()
                || repo
                    .full_name
                    .to_lowercase()
                    .contains(&view.search.to_lowercase())
                || repo
                    .description
                    .to_lowercase()
                    .contains(&view.search.to_lowercase())
        })
        .collect();
    repos.sort_by(|a, b| {
        let own = |repo: &model::RepoRow| {
            login
                .as_deref()
                .is_some_and(|login| model::repo_owner(&repo.full_name) == login)
        };
        // Cloned repositories first (the ones that can be opened right
        // away), then the account's own, then most recently updated.
        b.2.local_path
            .is_some()
            .cmp(&a.2.local_path.is_some())
            .then_with(|| own(&b.2).cmp(&own(&a.2)))
            .then_with(|| b.2.updated_at.cmp(&a.2.updated_at))
    });
    repos
}

/// Refreshes the listing: the head's 刷新 and the toolbar's are one action,
/// so the action lives once and cannot drift (R8).
pub fn refresh(view: &mut ReposView, config_file: Option<&Path>) {
    view.error = None;
    // The avatars of the accounts being listed: fetched once here, off
    // the frame loop. A miss leaves the row as the initials, which is a
    // face, not a failure (R8).
    if let Some(config_file) = config_file {
        if let Ok(config) = kova::config::Config::load(config_file) {
            let runner = kova::sources::ProcessRunner::unshimmed();
            for account in &config.accounts {
                if !view.avatars.contains_key(&account.name) {
                    if let Some(avatar) = model::fetch_avatar(&account.login, &runner) {
                        view.avatars.insert(account.name.clone(), avatar);
                    }
                }
            }
        }
    }
    match run_listing(config_file, view.selected.as_deref(), view.show_local) {
        Ok(state) => {
            // A selected account that has gone is no longer selected:
            // leaving it selected would show an empty column with no
            // explanation.
            if view
                .selected
                .as_ref()
                .is_some_and(|name| !state.groups.iter().any(|g| &g.account == name))
            {
                view.selected = None;
            }
            view.state = state;
            // The fresh listing is what the next start shows
            // without asking the network again.
            if let Some(cache) = config_file
                .and_then(|path| path.parent())
                .map(|dir| dir.join("repos.cache"))
            {
                if let Err(message) = crate::repos_cache::save(&cache, &view.state) {
                    view.error = Some(message);
                }
            }
        }
        Err(message) => view.error = Some(message),
    }
}

/// Starts the refresh on a thread of its own: the listing shells out to
/// `gh`/`tea` and fetches avatars, which froze the frame when done inline
/// (the "点击刷新卡死" bug). The frame shows [`ReposView::refreshing`] and
/// `update` polls the result through [`poll_refresh`].
pub fn begin_refresh(view: &mut ReposView, config_file: Option<&Path>, waker: cpui::Waker) {
    if view.refreshing {
        return;
    }
    view.error = None;
    view.refreshing = true;
    let config_path = config_file.map(Path::to_path_buf);
    let selected = view.selected.clone();
    let local = view.show_local;
    let have_avatars: Vec<String> = view.avatars.keys().cloned().collect();
    let (sender, receiver) = std::sync::mpsc::channel();
    view.refresh_rx = Some(receiver);
    view.refresh_for = Some(selected.clone());
    view.refresh_cache = config_path
        .as_deref()
        .and_then(Path::parent)
        .map(|dir| dir.join("repos.cache"));
    std::thread::spawn(move || {
        let runner = kova::sources::ProcessRunner::unshimmed();
        let mut avatars = Vec::new();
        if let Some(path) = &config_path {
            if let Ok(config) = kova::config::Config::load(path) {
                for account in &config.accounts {
                    if !have_avatars.contains(&account.name) {
                        if let Some(avatar) = model::fetch_avatar(&account.login, &runner) {
                            avatars.push((account.name.clone(), avatar));
                        }
                    }
                }
            }
        }
        let state = run_listing(config_path.as_deref(), selected.as_deref(), local);
        let _ = sender.send(RefreshOutcome { avatars, state });
        waker.wake();
    });
}

/// Applies a finished background refresh, if one landed. Returns whether
/// a refresh just completed.
pub fn poll_refresh(view: &mut ReposView) -> bool {
    let outcome = match view
        .refresh_rx
        .as_ref()
        .and_then(|receiver| receiver.try_recv().ok())
    {
        Some(outcome) => outcome,
        None => return false,
    };
    view.refresh_rx = None;
    view.refreshing = false;
    let scope = view.refresh_for.take();
    for (name, avatar) in outcome.avatars {
        view.avatars.insert(name, avatar);
    }
    match outcome.state {
        Ok(fresh) => {
            let full = matches!(scope, None | Some(None));
            if full {
                if view
                    .selected
                    .as_ref()
                    .is_some_and(|name| !fresh.groups.iter().any(|g| &g.account == name))
                {
                    view.selected = None;
                }
                view.state = fresh;
            } else if let Some(account) = scope.as_ref().and_then(|inner| inner.clone()) {
                // Merge one account's fresh result into the cached listing:
                // the other accounts' cached repositories stay (switching
                // accounts previously overwrote the cache with one group).
                if let Some(group) = fresh
                    .groups
                    .into_iter()
                    .find(|group| group.account == account)
                {
                    view.state.failures.retain(|(name, _)| name != &account);
                    match view
                        .state
                        .groups
                        .iter_mut()
                        .find(|group| group.account == account)
                    {
                        Some(existing) => *existing = group,
                        None => view.state.groups.push(group),
                    }
                    view.state.listed = true;
                }
                for (name, message) in fresh.failures {
                    view.state.failures.retain(|(seen, _)| seen != &name);
                    view.state.failures.push((name, message));
                }
            }
            if let Some(cache) = view.refresh_cache.take() {
                if let Err(message) = crate::repos_cache::save(&cache, &view.state) {
                    view.error = Some(message);
                }
            }
            if let Some(Some(account)) = &scope {
                view.refreshed_at
                    .insert(account.clone(), std::time::Instant::now());
            }
        }
        Err(message) => {
            view.refresh_cache = None;
            view.error = Some(message);
        }
    }
    true
}

/// Refreshes from a button: background when a waker is available (the app),
/// synchronously in tests without one.
fn request_refresh(view: &mut ReposView, config_file: Option<&Path>, waker: Option<&cpui::Waker>) {
    match waker {
        Some(waker) => begin_refresh(view, config_file, waker.clone()),
        None => refresh(view, config_file),
    }
}

/// Re-marks the listing against the disk, without asking any provider.
///
/// Called when the local-scan toggle flips: the scan is the library's and
/// the matching is the library's (`mark_repos`), so what the panel counts
/// as local is what `kova repos --local` counts (R8). Turning the scan
/// off clears the marks rather than leaving stale ones on screen -- a mark
/// that survives its own switch-off is a claim the checkbox no longer
/// backs (R8).
fn remark_local(view: &mut ReposView, config_file: Option<&Path>) {
    if !view.show_local {
        for group in &mut view.state.groups {
            for repo in &mut group.repos {
                repo.local_path = None;
            }
        }
        return;
    }
    let Some(config_file) = config_file else {
        return;
    };
    let config = match kova::config::Config::load(config_file) {
        Ok(config) => config,
        Err(message) => {
            view.error = Some(crate::messages::config_error(&message.to_string()));
            return;
        }
    };
    let found = model::scan_local(&config);
    for group in &mut view.state.groups {
        kova::repos::mark_repos(&mut group.repos, &found);
    }
}

/// The counts the toolbar shows.
fn counts(state: &ReposState) -> (usize, usize, usize) {
    let accounts = state.groups.len();
    let repos: usize = state.groups.iter().map(|g| g.repos.len()).sum();
    let cloned = state
        .groups
        .iter()
        .flat_map(|g| &g.repos)
        .filter(|r| r.local_path.is_some())
        .count();
    (accounts, repos, cloned)
}

/// The repository column: the selected account's repositories, by owner.
///
/// Returns the repository a card asked to open, if any.
fn render_repositories(
    ui: &mut Ui<'_>,
    view: &mut ReposView,
    theme: &Theme,
    config_file: Option<&Path>,
    waker: Option<&cpui::Waker>,
) -> Option<OpenRepo> {
    let Some(group) = view.shown(&view.state.groups).cloned() else {
        let theme = ui.theme();
        ui.column()
            .w_fill()
            .h_fill()
            .items_center()
            .justify_center()
            .children(|ui| {
                ui.column().gap(8).items_center().children(|ui| {
                    ui.icon(IconName::FolderOpen);
                    if view.state.listed {
                        ui.text(crate::i18n::t("这些账号下没有仓库")).muted();
                    } else {
                        ui.text(crate::i18n::t("点「刷新」列出仓库")).muted();
                        ui.text(crate::i18n::t("每个账号用自己的 token 列出，互相隔离"))
                            .muted()
                            .text_sm();
                    }
                });
            });
        let _ = theme;
        return None;
    };

    // A copy of the group, so the cards can be ordered and filtered
    // without borrowing the view while it is being drawn.
    let group = group.clone();

    let mut opened = None;

    // The cards, in the order the listing is asked for: the user's own
    // repositories by recency first, then everyone else's (an
    // organisation's, a team's) by recency -- "my work, then the rest" is
    // the order a dashboard reads in (R8). The provider's answer order is
    // not it: it is page order, whatever that was.
    //
    // "The user's own" is the owner equal to the login, so the card list
    // needs the login: it comes from the config, the same source the
    // listing itself used.
    let login = config_file
        .and_then(|path| kova::config::Config::load(path).ok())
        .and_then(|config| {
            config
                .account(&group.account)
                .map(|account| account.login.clone())
        });
    let mut repos: Vec<model::RepoRow> = group
        .repos
        .iter()
        .filter(|repo| match view.filter {
            RepoFilter::All => true,
            RepoFilter::Private => repo.private,
            RepoFilter::Public => !repo.private,
            RepoFilter::Cloned => repo.local_path.is_some(),
        })
        .filter(|repo| {
            view.search.is_empty()
                || repo
                    .full_name
                    .to_lowercase()
                    .contains(&view.search.to_lowercase())
                || repo
                    .description
                    .to_lowercase()
                    .contains(&view.search.to_lowercase())
        })
        .cloned()
        .collect();
    repos.sort_by(|a, b| {
        let own = |repo: &model::RepoRow| {
            login
                .as_deref()
                .is_some_and(|login| model::repo_owner(&repo.full_name) == login)
        };
        // Cloned repositories first (the ones that can be opened right
        // away), then the account's own, then most recently updated.
        b.local_path
            .is_some()
            .cmp(&a.local_path.is_some())
            .then_with(|| own(b).cmp(&own(a)))
            .then_with(|| b.updated_at.cmp(&a.updated_at))
    });

    // The repository cards in a two-column grid, as GitHub's own dashboard
    // lays them: a full-width list of small cards wastes the right half of
    // a wide window, and two to a row is the density a browsing list reads
    // at (R8).
    ui.scroll().w_fill().h_fill().gap(8).children(|ui| {
        ui.row().w_fill().gap(8).items_center().children(|ui| {
            widgets::dot(ui, crate::theme::account_color(&group.account));
            ui.text(group.account.clone()).font_semibold();
            ui.text(crate::i18n::fill(
                crate::i18n::t("{} 个仓库"),
                &[crate::i18n::arg(&repos.len())],
            ))
            .muted()
            .text_sm();
        });

        ui.grid(440.0).gap(8).children(|ui| {
            for repo in repos {
                opened = render_repo(
                    ui,
                    &repo,
                    &group.account,
                    &group.provider,
                    theme,
                    view,
                    config_file,
                    waker,
                )
                .or(opened.take());
            }
        });
    });

    opened
}

/// One repository, as a card.
///
/// Two lines: the name and what the provider says about it, then where it
/// lives -- on the server, and on this machine when it is there. The two
/// paths are on one line because they are the two answers to one question,
/// and a card with two full-width lines of path would leave the right half
/// of the panel empty.
///
/// The 打开方式 items, shared by the button's dropdown and the card's
/// context menu: one list of what "open" can mean, so the two menus cannot
/// drift apart (R8). Every item is about the folder that is here; the
/// browser item is about the server's page for it.
pub(crate) fn open_with_menu(ui: &mut Ui<'_>, repo: &model::RepoRow) {
    // The folder items need the folder: an uncloned repository offers
    // none of them rather than items that would do nothing (R8). The
    // browser item is about the server's page, which exists either way.
    let Some(_path) = &repo.local_path else {
        browser_item(ui, repo);
        return;
    };
    if ui
        .menu_item(crate::i18n::t("在终端打开"))
        .icon(IconName::Terminal)
        .clicked()
    {
        if let Some(path) = &repo.local_path {
            std::process::Command::new("open")
                .arg("-b")
                .arg("com.apple.Terminal")
                .arg(path)
                .spawn()
                .ok();
        }
    }
    if ui
        .menu_item(crate::i18n::t("在访达中显示"))
        .icon(IconName::FolderOpen)
        .clicked()
    {
        if let Some(path) = &repo.local_path {
            std::process::Command::new("open")
                .arg("-R")
                .arg(path)
                .spawn()
                .ok();
        }
    }
    // The editors are read from the machine, not named in advance: a
    // menu item for an app that is not installed is one that does nothing
    // (R8), and the machine's own list is the honest one.
    for app in crate::open_with::folder_editors() {
        if ui
            .menu_item(crate::i18n::fill(
                crate::i18n::t("用 {} 打开"),
                &[crate::i18n::arg(&app.name)],
            ))
            .icon(IconName::Code)
            .clicked()
        {
            if let Some(path) = &repo.local_path {
                std::process::Command::new("open")
                    .arg("-a")
                    .arg(&app.path)
                    .arg(path)
                    .spawn()
                    .ok();
            }
        }
    }
    ui.menu_separator();
    browser_item(ui, repo);
}

/// The server's page for the repository: the one action that is about
/// the server rather than the folder, so it is offered for an uncloned
/// repository too.
fn browser_item(ui: &mut Ui<'_>, repo: &model::RepoRow) {
    if ui
        .menu_item(crate::i18n::t("在浏览器打开仓库页"))
        .icon(IconName::Globe)
        .clicked()
    {
        std::process::Command::new("open")
            .arg(&repo.html_url)
            .spawn()
            .ok();
    }
}

/// Returns the repository the card asked to open.
#[allow(clippy::too_many_arguments)]
fn render_repo(
    ui: &mut Ui<'_>,
    repo: &model::RepoRow,
    account: &str,
    provider: &str,
    theme: &Theme,
    view: &mut ReposView,
    config_file: Option<&Path>,
    waker: Option<&cpui::Waker>,
) -> Option<OpenRepo> {
    let local = repo.local_path.is_some();
    let mut opened = None;

    // A GitHub-style card: the full name with its owner, the description,
    // and a footer of what the provider says. The whole card is one click
    // -- browsed when it is here, and asked about cloning when it is not --
    // because the card *is* the thing, and a button only on its right edge
    // is a target the size of a word (R8).
    //
    // The card's clickable surface and the icon buttons in it must not
    // fight: the buttons take the clicks that land on them, the card takes
    // the rest.
    let card_clicked = ui
        .column()
        .w_fill()
        .gap(4)
        .px(12)
        .py(10)
        .bg(theme.surface)
        .border(1.0, theme.border)
        .rounded(theme.radius)
        .hover(|s| s.bg(theme.muted))
        .children_with_response(|ui| {
            ui.row().w_fill().gap(8).items_center().children(|ui| {
                ui.icon(IconName::FileGit);
                ui.text(repo.full_name.clone()).font_semibold().text_sm();

                if repo.fork {
                    widgets::tag(ui, "fork", widgets::TagTone::Neutral);
                }
                if repo.archived {
                    widgets::tag(ui, crate::i18n::t("已归档"), widgets::TagTone::Warn);
                }
                widgets::tag(
                    ui,
                    model::visibility_label(repo, provider),
                    if repo.private {
                        widgets::TagTone::Neutral
                    } else {
                        widgets::TagTone::Info
                    },
                );

                ui.spacer();

                // The local mark: a check in the prototype's green, not a
                // word -- the whole row of marks should read as marks.
                if local {
                    ui.icon(IconName::Check)
                        .tooltip(crate::i18n::t("已克隆"))
                        .text_color(theme.success);
                }

                // The action buttons, icon-only: browse when it is here,
                // clone when it is not, and "open with" always -- the tool
                // the user works in is a question only they can answer.
                if let Some(path) = &repo.local_path {
                    if ui
                        .button(crate::i18n::t("浏览"))
                        .icon(IconName::FolderOpen)
                        .icon_only()
                        .ghost()
                        .tooltip(crate::i18n::t("浏览"))
                        .clicked()
                    {
                        opened = Some(OpenRepo::Local(path.clone()));
                    }
                } else if view
                    .clone
                    .as_ref()
                    .is_some_and(|job| job.repo == repo.full_name)
                {
                    let progress = view
                        .clone
                        .as_ref()
                        .map(|job| job.progress.clone())
                        .unwrap_or_default();
                    ui.text(crate::i18n::fill(
                        crate::i18n::t("克隆中 · {}"),
                        &[crate::i18n::arg(&progress)],
                    ))
                    .muted()
                    .text_sm();
                } else if view.clone.is_some() {
                    ui.text(crate::i18n::t("等待克隆")).muted().text_sm();
                } else if ui
                    .button(crate::i18n::t("克隆"))
                    .icon(IconName::Download)
                    .icon_only()
                    .ghost()
                    .tooltip(crate::i18n::t("克隆"))
                    .clicked()
                {
                    // The question, before any folder is picked: the dialog
                    // names the repository, and confirming opens the folder
                    // picker -- the same flow the sidebar's clone button
                    // uses, so one card cannot have two answers to "what
                    // does clone mean?" (R8).
                    view.confirm_clone = Some((repo.full_name.clone(), repo.clone_url.clone()));
                }

                // Open with: a labelled button with a menu of the tools a
                // repository is opened in. "Which app" is a question with
                // more than one answer, and the button says what the menu
                // is for before it is opened -- an icon alone made the user
                // hover to find out (R8).
                let open_with = ui
                    .button(crate::i18n::t("打开方式"))
                    .icon_end(IconName::ChevronDown)
                    .outline()
                    .small()
                    .response();
                ui.dropdown_menu(&open_with)
                    .children(|ui| open_with_menu(ui, repo));
            });

            // The description, when the provider gave one: the question a
            // dashboard is asked second, after "which one is it?".
            if !repo.description.is_empty() {
                ui.text(repo.description.clone())
                    .muted()
                    .text_sm()
                    .line_clamp(2);
            }

            // The footer: when it changed, and where it is when it is here.
            ui.row().w_fill().gap(8).items_center().children(|ui| {
                ui.text(crate::i18n::fill(
                    crate::i18n::t("更新于 {}"),
                    &[crate::i18n::arg(&repo.updated_at)],
                ))
                .muted()
                .text_size(11.0);
                if let Some(path) = &repo.local_path {
                    ui.icon(IconName::FolderOpen);
                    ui.text(path.display().to_string())
                        .muted()
                        .text_size(11.0)
                        .truncate();
                }
            });
        });

    // The card's context menu, for a cloned repository only: the actions
    // a right-click asks for ("open with my editor", "show me the folder")
    // are about the folder that is here, so an uncloned card offers none
    // rather than items that would do nothing (R8). The same items as the
    // 打开方式 menu, from one place.
    ui.context_menu(&card_clicked.1)
        .children(|ui| open_with_menu(ui, repo));

    // The card as a whole: browse when it is here, ask about cloning when
    // it is not. A click that landed on one of the buttons above was taken
    // by it and never reaches here.
    if card_clicked.1.clicked() {
        if let Some(path) = &repo.local_path {
            opened = Some(OpenRepo::Local(path.clone()));
        } else if remote_browsable(provider) {
            opened = Some(OpenRepo::Remote {
                account: account.to_string(),
                full_name: repo.full_name.clone(),
            });
        } else if view.clone.is_none() {
            // The question, before any folder is picked: the dialog names
            // the repository, and confirming opens the folder picker.
            view.confirm_clone = Some((repo.full_name.clone(), repo.clone_url.clone()));
        }
    }

    // The clone-confirmation dialog, shared by every card: one at a time,
    // named by the repository the click was on.
    if view
        .confirm_clone
        .as_ref()
        .is_some_and(|(name, _)| *name == repo.full_name)
    {
        if !ui.is_dialog_open("confirm-clone") {
            ui.open_dialog("confirm-clone");
        }
        let dialog = ui
            .alert_dialog(
                "confirm-clone",
                crate::i18n::fill(
                    crate::i18n::t("克隆 {}？"),
                    &[crate::i18n::arg(&repo.full_name)],
                ),
            )
            .description(crate::i18n::t(
                "选择存放位置后开始克隆；token 按需读取，不写入配置。",
            ))
            .confirm(crate::i18n::t("选择位置并克隆"))
            .cancel(crate::i18n::t("取消"));
        if dialog.confirmed() {
            view.confirm_clone = None;
            let key = ("clone", repo.full_name.clone());
            ui.show_file_dialog(key, cpui::FileDialog::open_folder());
        } else if !ui.is_dialog_open("confirm-clone") {
            view.confirm_clone = None;
        }
        let key = ("clone", repo.full_name.clone());
        if let Some(cpui::FileDialogOutcome::Chosen(paths)) = ui.file_dialog_outcome(key) {
            if let Some(dir) = paths.first() {
                let account = view
                    .shown(&view.state.groups)
                    .map(|group| group.account.clone())
                    .unwrap_or_default();
                let repo_row = repo.clone();
                let dir = dir.clone();
                let config = config_file.map(Path::to_path_buf);
                let account_for_clone = account;
                spawn_clone(
                    view,
                    config.as_deref(),
                    waker,
                    &account_for_clone,
                    &repo_row,
                    dir,
                );
            }
        }
    }

    opened
}

/// Starts cloning `repo` into `dir` in the background (the app's sidebar
/// uses this after its folder picker returned a directory).
pub fn start_clone(
    view: &mut ReposView,
    config_file: Option<&Path>,
    waker: Option<&cpui::Waker>,
    account: &str,
    repo: &model::RepoRow,
    dir: std::path::PathBuf,
) {
    spawn_clone(view, config_file, waker, account, repo, dir);
}

/// Starts cloning `repo` into `dir`, in the background.
///
/// Everything that can be slow happens on the worker: reading the account's
/// token from its CLI, and the clone itself. The token travels in the
/// worker's environment only -- never on a command line, where `ps` would
/// hold it -- and the credential helper reads it from there (R10).
///
/// The clone writes into `<dir>/<repo name>`; a directory that already
/// exists is refused rather than written into, because a clone over
/// someone's files is the one undoable mistake on this path.
fn spawn_clone(
    view: &mut ReposView,
    config_file: Option<&Path>,
    waker: Option<&cpui::Waker>,
    account: &str,
    repo: &model::RepoRow,
    dir: std::path::PathBuf,
) {
    let (sender, receiver) = std::sync::mpsc::channel();
    view.clone = Some(CloneJob {
        repo: repo.full_name.clone(),
        progress: crate::i18n::t("准备中").to_string(),
        receiver,
    });

    let config_path = config_file.map(Path::to_path_buf);
    let account = account.to_string();
    let clone_url = repo.clone_url.clone();
    let full_name = repo.full_name.clone();
    let name = model::repo_name(&repo.full_name).to_string();
    let waker = waker.cloned();

    std::thread::spawn(move || {
        let report = |event: CloneEvent| {
            let _ = sender.send(event);
            if let Some(waker) = &waker {
                waker.wake();
            }
        };
        let progress = |line: String| report(CloneEvent::Progress(line));

        let destination = dir.join(&name);
        let result = clone_into(
            config_path.as_deref(),
            &account,
            &clone_url,
            &destination,
            &progress,
        );
        report(CloneEvent::Done(
            result
                .map(|()| destination)
                .map_err(|error| format!("{full_name}：{error}")),
        ));
    });
}

/// The clone itself, on the worker: the account's token into the child's
/// environment, then git.
fn clone_into(
    config_path: Option<&Path>,
    account: &str,
    clone_url: &str,
    destination: &Path,
    progress: &dyn Fn(String),
) -> Result<(), String> {
    use std::io::{BufRead, BufReader};

    let config_path = config_path.ok_or(crate::i18n::t("没有账号配置文件，无法取到凭据"))?;
    let config = kova::config::Config::load(config_path).map_err(|e| e.to_string())?;
    let account = config.account(account).ok_or_else(|| {
        crate::i18n::fill(
            crate::i18n::t("账号 {} 不在配置里"),
            &[crate::i18n::arg(&account)],
        )
    })?;
    let plan = kova::exec::plan_env(&kova::sources::ProcessRunner::unshimmed(), account)
        .map_err(|e| e.to_string())?;

    if destination.exists() {
        return Err(crate::i18n::fill(
            crate::i18n::t("{} 已存在，未覆盖"),
            &[crate::i18n::arg(&destination.display())],
        ));
    }

    // The credential helper reads the token from the child's environment,
    // where it never appears on a command line (R10).
    let helper = match account.provider {
        kova::provider::Provider::Github => Some(("GH_TOKEN", "x-access-token".to_string())),
        kova::provider::Provider::Gitea => Some(("GITEA_TOKEN", account.login.clone())),
        // A gitlab account's credential is the system keychain's: no
        // helper override, the normal credential lookup answers.
        kova::provider::Provider::Gitlab => None,
    };

    let mut command = std::process::Command::new("git");
    if let Some((token_var, user)) = helper {
        let helper =
            format!("!f() {{ echo username={user}; echo {{PASSWORD_k7m2q8}}=${token_var}; }}; f");
        command.arg("-c").arg(format!("credential.helper={helper}"));
    }
    command
        .args(["clone", "--progress"])
        .arg(clone_url)
        .arg(destination);
    for variable in &plan.remove {
        command.env_remove(variable);
    }
    for (variable, value) in &plan.set {
        command.env(variable, value);
    }
    // A prompt would go unanswered into a pipe and hang the worker forever.
    command
        .env("GIT_TERMINAL_PROMPT", "0")
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::piped());

    let mut child = command.spawn().map_err(|error| {
        crate::i18n::fill(
            crate::i18n::t("无法运行 git：{}"),
            &[crate::i18n::arg(&error)],
        )
    })?;
    if let Some(stderr) = child.stderr.take() {
        for line in BufReader::new(stderr).lines().map_while(Result::ok) {
            let line = line.trim();
            // git's progress lines end in carriage returns and escapes;
            // the card shows one line, so only its content is kept.
            if !line.is_empty() {
                progress(line.to_string());
            }
        }
    }
    let status = child.wait().map_err(|error| {
        crate::i18n::fill(
            crate::i18n::t("等待 git 失败：{}"),
            &[crate::i18n::arg(&error)],
        )
    })?;
    if status.success() {
        Ok(())
    } else {
        Err(crate::i18n::fill(
            crate::i18n::t("git clone 失败（退出码 {}）"),
            &[crate::i18n::arg(&status.code().unwrap_or(-1))],
        ))
    }
}

/// The listing itself.
///
/// The library does the work; this only says where the config is. A config
/// that cannot be read is the panel's own error rather than the library's
/// English, because the interface is Chinese (R8).
fn run_listing(
    config_file: Option<&Path>,
    account: Option<&str>,
    local: bool,
) -> Result<ReposState, String> {
    let Some(config_file) = config_file else {
        return Err(crate::i18n::t("没有可用的账号配置文件").to_string());
    };

    let config = kova::config::Config::load(config_file)
        .map_err(|e| crate::messages::config_error(&e.to_string()))?;

    let runner = kova::sources::ProcessRunner::unshimmed();

    // The scan happens once, and every account's listing is marked against
    // it: the same repository on disk is the same repository for all of them.
    let found = if local {
        model::scan_local(&config)
    } else {
        Vec::new()
    };

    match account {
        Some(name) => match model::list_repos_for(&config, name, &runner, &found) {
            Ok(group) => Ok(ReposState {
                groups: vec![group],
                failures: Vec::new(),
                listed: true,
            }),
            // A failure for the selected account is a fact about that
            // account, shown beside the empty list -- not a silent empty
            // column and not the previous account's stale groups (R8).
            Err(error) => Ok(ReposState {
                groups: Vec::new(),
                failures: vec![(name.to_string(), error)],
                listed: true,
            }),
        },
        None => Ok(model::list_repos_with_local(&config, &runner, &found)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use cpui::accesskit::Role;
    use cpui::{App, Context, Offscreen, Theme};

    /// A host that draws only the panel, the way the app's own offscreen
    /// tests do. The repository a card click opened is kept for the test
    /// to read, as the app would.
    struct Host {
        view: ReposView,
        config: Option<std::path::PathBuf>,
        opened: Option<OpenRepo>,
    }

    impl App for Host {
        fn ui(&mut self, ui: &mut Ui<'_>) {
            if let Some(opened) = render(ui, &mut self.view, self.config.as_deref(), None) {
                self.opened = Some(opened);
            }
        }
    }

    /// A listing of `count` repositories under one account, none of them
    /// local: enough cards to overflow any panel.
    fn many_repos(count: usize) -> ReposView {
        let repos = (0..count)
            .map(|i| model::RepoRow {
                full_name: format!("zulezhe/repo-{i}"),
                private: false,
                clone_url: format!("https://github.com/zulezhe/repo-{i}.git"),
                ssh_url: String::new(),
                html_url: String::new(),
                updated_at: "2026-12-11T10:00:00Z".to_string(),
                description: String::new(),
                fork: false,
                archived: false,
                local_path: None,
            })
            .collect();
        let mut view = ReposView::new();
        view.state = model::ReposState {
            listed: true,
            failures: Vec::new(),
            groups: vec![model::RepoGroup {
                account: "Personal".to_string(),
                provider: "github".to_string(),
                repos,
            }],
        };
        view
    }

    /// The top of the first node whose text contains `text`, in logical
    /// pixels from the window's top.
    fn text_top(ctx: &Context, text: &str) -> f64 {
        let tree = ctx.accessibility();
        tree.nodes
            .iter()
            .map(|(_, node)| node)
            .find(|node| {
                node.label().is_some_and(|label| label.contains(text))
                    || node.value().is_some_and(|value| value.contains(text))
            })
            .and_then(|node| node.bounds())
            .map(|bounds| bounds.y0)
            .unwrap_or_else(|| panic!("no node holding {text}"))
    }

    /// A clone's news: progress lands in the card, a finished clone marks
    /// the repository local and hands back the path to open.
    #[test]
    fn poll_moves_progress_into_the_card_and_a_done_clone_into_the_listing() {
        let mut view = many_repos(3);
        let (sender, receiver) = std::sync::mpsc::channel();
        view.clone = Some(CloneJob {
            repo: "zulezhe/repo-1".to_string(),
            progress: "准备中".to_string(),
            receiver,
        });

        sender
            .send(CloneEvent::Progress("Receiving objects: 42%".to_string()))
            .expect("send");
        assert_eq!(view.poll(None), None, "progress alone finishes nothing");
        assert_eq!(
            view.clone.as_ref().expect("still cloning").progress,
            "Receiving objects: 42%"
        );

        let path = std::path::PathBuf::from("/tmp/cloned/repo-1");
        sender
            .send(CloneEvent::Done(Ok(path.clone())))
            .expect("send");
        assert_eq!(view.poll(None), Some(path.clone()));
        assert!(view.clone.is_none(), "the job is gone");
        assert_eq!(
            view.state.groups[0].repos[1].local_path,
            Some(path),
            "the card is local without a refresh"
        );
    }

    /// A failed clone is the panel's error, and nothing is marked local.
    #[test]
    fn a_failed_clone_is_an_error() {
        let mut view = many_repos(1);
        let (sender, receiver) = std::sync::mpsc::channel();
        view.clone = Some(CloneJob {
            repo: "zulezhe/repo-0".to_string(),
            progress: String::new(),
            receiver,
        });
        sender
            .send(CloneEvent::Done(Err("git clone 失败".to_string())))
            .expect("send");
        assert_eq!(view.poll(None), None);
        assert!(view.clone.is_none());
        assert!(view
            .error
            .as_deref()
            .is_some_and(|e| e.contains("克隆") || e.contains("失败")));
        assert_eq!(view.state.groups[0].repos[0].local_path, None);
    }

    /// An un-cloned card offers the clone, and the button is there to click
    /// (no dialog can open offscreen, so the card is checked, not the
    /// clone).
    #[test]
    fn an_un_cloned_card_offers_the_clone() {
        let mut ctx = Context::new(Theme::light());
        let mut target = Offscreen::new(1000.0, 700.0, 1.0).expect("an offscreen target");
        let mut app = Host {
            view: many_repos(1),
            config: None,
            opened: None,
        };
        ctx.frame(&mut target, &mut app);
        let tree = ctx.accessibility();
        assert!(
            tree.nodes
                .iter()
                .any(|(_, node)| { node.role() == Role::Button && node.label() == Some("克隆") }),
            "the card must offer the clone"
        );
    }

    /// The whole clone path against the real network and the real account:
    /// token read from gh by the worker, the credential helper answering
    /// git from the child's environment, the repository on disk after.
    /// Ignored because it needs the network and a configured account.
    #[test]
    #[ignore]
    fn clones_a_real_repository_with_the_accounts_token() {
        let home = std::env::var("HOME").expect("HOME");
        let config = std::path::PathBuf::from(format!("{home}/.config/kova/accounts.toml"));
        let dir = tempfile::tempdir().expect("tempdir");
        let destination = dir.path().join("blog");
        let lines: std::sync::Mutex<Vec<String>> = std::sync::Mutex::new(Vec::new());

        clone_into(
            Some(&config),
            "Personal",
            "https://github.com/zulezhe/zulezhe.github.io.git",
            &destination,
            &|line| lines.lock().expect("lock").push(line),
        )
        .expect("the clone works");

        assert!(
            destination.join(".git").exists(),
            "the repository is on disk"
        );
        assert!(
            lines
                .lock()
                .expect("lock")
                .iter()
                .any(|line| line.contains("Receiving")),
            "progress lines reached the card: {:?}",
            lines.lock().expect("lock")
        );
    }

    /// The wheel scrolls the repository column: a card below the fold is a
    /// repository the user cannot reach, least of all open the history of
    /// (R8).
    #[test]
    fn the_repository_column_scrolls() {
        let mut ctx = Context::new(Theme::light());
        let mut target = Offscreen::new(1000.0, 700.0, 1.0).expect("an offscreen target");
        let mut app = Host {
            view: many_repos(40),
            config: None,
            opened: None,
        };
        ctx.frame(&mut target, &mut app);

        let before = text_top(&ctx, "repo-30");
        // The pointer sits over the repository column, where the wheel turns.
        ctx.input.pointer = Some((620.0, 350.0));
        ctx.input.scroll = 400.0;
        ctx.frame(&mut target, &mut app);
        let after = text_top(&ctx, "repo-30");

        assert!(
            after < before - 100.0,
            "the wheel must scroll the repository column: {before} -> {after}"
        );
    }

    // ------------------------------------------------------------------
    // Prototype visual regression: the repos panel
    // ------------------------------------------------------------------

    /// The filter card: one pill per account, and the header's mechanism
    /// note; the selected account's pill paints the accent colour.
    #[test]
    fn the_filter_card_offers_one_pill_per_account() {
        let theme = crate::theme::kova();
        let mut view = many_repos(3);
        view.state.groups.push(model::RepoGroup {
            account: "Work".to_string(),
            provider: "github".to_string(),
            repos: Vec::new(),
        });
        view.selected = Some("Work".to_string());

        let mut ctx = Context::new(theme);
        let mut target = Offscreen::new(1000.0, 700.0, 1.0).expect("an offscreen target");
        let mut app = Host {
            view,
            config: None,
            opened: None,
        };
        ctx.frame(&mut target, &mut app);

        let tree = ctx.accessibility();
        for account in ["Personal", "Work"] {
            assert!(
                tree.nodes
                    .iter()
                    .any(|(_, node)| node.role() == Role::Button && node.label() == Some(account)),
                "the filter must offer {account}"
            );
        }

        // The selected pill is the accent colour, painted somewhere in the
        // filter card's strip. The whole window is scanned for the accent:
        // only the selected pill and the panel's primary buttons can hold
        // it, and the pill is the only one of those in the top 120px.
        let snapshot = target.snapshot();
        let accent = ((theme.accent.a.clamp(0.0, 1.0) * 255.0 + 0.5) as u32) << 24
            | ((theme.accent.r.clamp(0.0, 1.0) * 255.0 + 0.5) as u32) << 16
            | ((theme.accent.g.clamp(0.0, 1.0) * 255.0 + 0.5) as u32) << 8
            | (theme.accent.b.clamp(0.0, 1.0) * 255.0 + 0.5) as u32;
        let top: Vec<u32> = (0..120)
            .flat_map(|y| (0..1000).map(move |x| (x, y)))
            .map(|(x, y)| snapshot.pixels[y * snapshot.width as usize + x])
            .collect();
        assert!(
            top.contains(&accent),
            "the selected account's pill must paint the accent colour"
        );
    }

    /// The toolbar offers the local-scan toggle and the refresh, named as
    /// the prototype names them.
    #[test]
    fn the_toolbar_offers_the_toggle_and_the_refresh() {
        let view = many_repos(3);
        let mut ctx = Context::new(Theme::light());
        let mut target = Offscreen::new(1000.0, 700.0, 1.0).expect("an offscreen target");
        let mut app = Host {
            view,
            config: None,
            opened: None,
        };
        ctx.frame(&mut target, &mut app);

        let tree = ctx.accessibility();
        for (role, label) in [(Role::Button, "刷新"), (Role::CheckBox, "标记本地克隆")] {
            assert!(
                tree.nodes
                    .iter()
                    .any(|(_, node)| node.role() == role && node.label() == Some(label)),
                "the toolbar must offer {label}"
            );
        }
    }

    /// Turning the local scan on marks the already-listed repositories at
    /// once, without asking any provider; turning it off clears the marks.
    ///
    /// This is the regression test for the bug the user met: the checkbox
    /// changed the flag and nothing else, so the marks only ever appeared
    /// after a network refresh -- over a cached listing, never (R8).
    #[test]
    fn toggling_the_local_scan_remarks_the_listing_at_once() {
        // A config whose `paths` root is a temp dir holding one real
        // repository, and a listing that already holds the same repository,
        // unmarked.
        let dir = tempfile::tempdir().expect("tempdir");
        let repo = dir.path().join("acme");
        std::fs::create_dir(&repo).expect("mkdir");
        let git = std::process::Command::new("git")
            .args(["init", "-q"])
            .current_dir(&repo)
            .status()
            .expect("git init");
        assert!(git.success(), "git init must succeed");
        let remote = std::process::Command::new("git")
            .args([
                "remote",
                "add",
                "origin",
                "https://github.com/zulezhe/repo-0.git",
            ])
            .current_dir(&repo)
            .status()
            .expect("git remote");
        assert!(remote.success(), "git remote must succeed");

        let config = dir.path().join("accounts.toml");
        std::fs::write(
            &config,
            format!(
                "[defaults]\naccount = \"Personal\"\n\n[[accounts]]\nname = \"Personal\"\nprovider = \"github\"\nlogin = \"acme-user\"\nemail = \"acme@example.com\"\nmatch = [\"github.com/zulezhe/**\"]\npaths = [\"{}\"]\n",
                dir.path().display()
            ),
        )
        .expect("write config");

        let mut view = many_repos(3);
        view.state.listed = true;

        let mut ctx = Context::new(Theme::light());
        let mut target = Offscreen::new(1000.0, 700.0, 1.0).expect("an offscreen target");
        let mut app = Host {
            view,
            config: Some(config),
            opened: None,
        };
        ctx.frame(&mut target, &mut app);
        assert!(
            app.view.state.groups[0]
                .repos
                .iter()
                .all(|repo| repo.local_path.is_none()),
            "nothing is marked before the toggle"
        );

        // Click the checkbox.
        let node = ctx
            .accessibility()
            .nodes
            .iter()
            .find(|(_, node)| node.role() == Role::CheckBox)
            .map(|(_, node)| node.clone())
            .expect("the checkbox is on screen");
        let bounds = node.bounds().expect("the checkbox has bounds");
        let at = (
            (bounds.x0 + bounds.x1) as f32 / 2.0,
            (bounds.y0 + bounds.y1) as f32 / 2.0,
        );
        ctx.input.pointer = Some(at);
        (ctx.input.pressed, ctx.input.down) = (true, true);
        ctx.frame(&mut target, &mut app);
        (ctx.input.released, ctx.input.down) = (true, false);
        ctx.frame(&mut target, &mut app);

        let marked = &app.view.state.groups[0].repos[0];
        assert_eq!(
            marked.local_path.as_deref(),
            Some(repo.as_path()),
            "the on-disk repository must be marked the moment the toggle flips"
        );

        // Toggle back off: the mark goes with it.
        ctx.input.pointer = Some(at);
        (ctx.input.pressed, ctx.input.down) = (true, true);
        ctx.frame(&mut target, &mut app);
        (ctx.input.released, ctx.input.down) = (true, false);
        ctx.frame(&mut target, &mut app);
        assert!(
            app.view.state.groups[0]
                .repos
                .iter()
                .all(|repo| repo.local_path.is_none()),
            "the marks must clear when the scan turns off"
        );
        drop(dir);
    }

    // ------------------------------------------------------------------
    // Card list: order, search, click-to-ask
    // ------------------------------------------------------------------

    /// The cards are ordered: the user's own repositories first by
    /// recency, then the organisations' by recency. The login comes from
    /// the config, so the test gives the view one.
    #[test]
    fn own_repositories_first_then_the_organisations_by_recency() {
        let dir = tempfile::tempdir().expect("tempdir");
        let config = dir.path().join("accounts.toml");
        std::fs::write(
            &config,
            "[defaults]\naccount = \"Personal\"\n\n[[accounts]]\nname = \"Personal\"\nprovider = \"github\"\nlogin = \"zulezhe\"\nemail = \"acme@example.com\"\nmatch = [\"github.com/zulezhe/**\"]\n",
        )
        .expect("write config");

        let mut view = ReposView::default();
        view.state.listed = true;
        view.state.groups.push(model::RepoGroup {
            account: "Personal".to_string(),
            provider: "github".to_string(),
            repos: vec![
                repo_row("chuangzhiwei/old", "2020-01-01T00:00:00Z"),
                repo_row("zulezhe/old", "2021-01-01T00:00:00Z"),
                repo_row("zulezhe/new", "2026-12-01T00:00:00Z"),
                repo_row("chuangzhiwei/new", "2026-12-02T00:00:00Z"),
            ],
        });

        let mut ctx = Context::new(Theme::light());
        let mut target = Offscreen::new(1000.0, 700.0, 1.0).expect("an offscreen target");
        let mut app = Host {
            view,
            config: Some(config),
            opened: None,
        };
        ctx.frame(&mut target, &mut app);

        // The grid's order: the user's own two on the first row (newest
        // to the left), the organisation's two on the second row. Same row
        // means the same top; left means the smaller x.
        let position = |ctx: &Context, name: &str| {
            let node = ctx
                .accessibility()
                .nodes
                .iter()
                .find(|(_, node)| {
                    node.value().is_some_and(|value| value.contains(name))
                        || node.label().is_some_and(|label| label.contains(name))
                })
                .map(|(_, node)| node.clone())
                .unwrap_or_else(|| panic!("{name} is on screen"));
            let bounds = node.bounds().expect("the card has bounds");
            (bounds.x0, bounds.y0)
        };
        let own_new = position(&ctx, "zulezhe/new");
        let own_old = position(&ctx, "zulezhe/old");
        let org_new = position(&ctx, "chuangzhiwei/new");
        let org_old = position(&ctx, "chuangzhiwei/old");

        assert_eq!(
            own_new.1, own_old.1,
            "the own repositories share the first row"
        );
        assert!(
            own_new.0 < own_old.0,
            "the newer own repository sits left: {own_new:?} vs {own_old:?}"
        );
        assert_eq!(
            org_new.1, org_old.1,
            "the organisation's repositories share the second row"
        );
        assert!(
            own_new.1 < org_new.1,
            "the own row sits above the organisation's"
        );
    }

    /// The search box filters the cards as it is typed.
    #[test]
    fn the_search_box_filters_the_cards() {
        let mut view = many_repos(3);
        view.search = "repo-1".to_string();
        let mut ctx = Context::new(Theme::light());
        let mut target = Offscreen::new(1000.0, 700.0, 1.0).expect("an offscreen target");
        let mut app = Host {
            view,
            config: None,
            opened: None,
        };
        ctx.frame(&mut target, &mut app);

        let text = ctx
            .accessibility()
            .nodes
            .iter()
            .filter_map(|(_, node)| node.value().or(node.label()))
            .collect::<Vec<_>>()
            .join(" ");
        assert!(text.contains("repo-1"), "the match must be shown: {text}");
        assert!(!text.contains("repo-0"), "the others must be gone: {text}");
        assert!(!text.contains("repo-2"), "the others must be gone: {text}");
    }

    /// Clicking an un-cloned card asks whether to clone it; clicking a
    /// cloned one opens it.
    #[test]
    fn clicking_a_card_asks_or_opens() {
        let mut view = many_repos(2);
        // Gitea: the provider whose uncloned cards still ask about cloning.
        view.state.groups[0].provider = "gitea".to_string();
        view.state.groups[0].repos[0].local_path = Some(std::path::PathBuf::from("/tmp/a"));
        let mut ctx = Context::new(Theme::light());
        let mut target = Offscreen::new(1000.0, 700.0, 1.0).expect("an offscreen target");
        let mut app = Host {
            view,
            config: None,
            opened: None,
        };
        ctx.frame(&mut target, &mut app);

        // Click the cloned card (repo-0, at the top of the list): the panel
        // reports the opened path through the host -- here, the card's
        // bounds are clicked and the effect is the view's confirm state
        // staying empty (it opened instead of asking).
        let node = ctx
            .accessibility()
            .nodes
            .iter()
            .find(|(_, node)| {
                node.value().is_some_and(|value| value.contains("repo-0"))
                    || node.label().is_some_and(|label| label.contains("repo-0"))
            })
            .map(|(_, node)| node.clone())
            .expect("the card is on screen");
        let bounds = node.bounds().expect("the card has bounds");
        let at = (
            (bounds.x0 + bounds.x1) as f32 / 2.0,
            (bounds.y0 + bounds.y1) as f32 / 2.0,
        );
        ctx.input.pointer = Some(at);
        (ctx.input.pressed, ctx.input.down) = (true, true);
        ctx.frame(&mut target, &mut app);
        (ctx.input.released, ctx.input.down) = (true, false);
        ctx.frame(&mut target, &mut app);
        assert!(
            app.view.confirm_clone.is_none(),
            "a cloned card must open, not ask"
        );

        // Click the un-cloned card (repo-1): the confirm question appears.
        let node = ctx
            .accessibility()
            .nodes
            .iter()
            .find(|(_, node)| {
                node.value().is_some_and(|value| value.contains("repo-1"))
                    || node.label().is_some_and(|label| label.contains("repo-1"))
            })
            .map(|(_, node)| node.clone())
            .expect("the card is on screen");
        let bounds = node.bounds().expect("the card has bounds");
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
            app.view
                .confirm_clone
                .as_ref()
                .map(|(name, _)| name.as_str()),
            Some("zulezhe/repo-1"),
            "an un-cloned card must ask about cloning"
        );
    }

    /// A one-repository listing under one account, for the card-click tests.
    fn one_repo(provider: &str, local: Option<&str>) -> ReposView {
        let mut view = ReposView::new();
        view.state = model::ReposState {
            listed: true,
            failures: Vec::new(),
            groups: vec![model::RepoGroup {
                account: "Acct".to_string(),
                provider: provider.to_string(),
                repos: vec![model::RepoRow {
                    full_name: "acme/app".to_string(),
                    private: false,
                    clone_url: "https://example.test/acme/app.git".to_string(),
                    ssh_url: String::new(),
                    html_url: String::new(),
                    updated_at: "2026-12-11T10:00:00Z".to_string(),
                    description: String::new(),
                    fork: false,
                    archived: false,
                    local_path: local.map(std::path::PathBuf::from),
                }],
            }],
        };
        view
    }

    fn click_card(
        ctx: &mut Context,
        target: &mut Offscreen,
        app: &mut Host,
        name: &str,
    ) -> Option<OpenRepo> {
        let node = ctx
            .accessibility()
            .nodes
            .iter()
            .find(|(_, node)| {
                node.value().is_some_and(|value| value.contains(name))
                    || node.label().is_some_and(|label| label.contains(name))
            })
            .map(|(_, node)| node.clone())
            .unwrap_or_else(|| panic!("the {name} card is on screen"));
        let bounds = node.bounds().expect("the card has bounds");
        let at = (
            (bounds.x0 + bounds.x1) as f32 / 2.0,
            (bounds.y0 + bounds.y1) as f32 / 2.0,
        );
        ctx.input.pointer = Some(at);
        (ctx.input.pressed, ctx.input.down) = (true, true);
        ctx.frame(target, app);
        (ctx.input.released, ctx.input.down) = (true, false);
        ctx.frame(target, app);
        app.opened.clone()
    }

    #[test]
    fn the_sidebar_listing_keeps_each_repositorys_account() {
        let mut view = ReposView::new();
        view.state.listed = true;
        for (account, provider) in [("One", "github"), ("Two", "gitlab")] {
            view.state.groups.push(model::RepoGroup {
                account: account.to_string(),
                provider: provider.to_string(),
                repos: vec![model::RepoRow {
                    full_name: "acme/shared".to_string(),
                    private: false,
                    clone_url: String::new(),
                    ssh_url: String::new(),
                    html_url: String::new(),
                    updated_at: "2026-12-01T00:00:00Z".to_string(),
                    description: String::new(),
                    fork: false,
                    archived: false,
                    local_path: None,
                }],
            });
        }
        let rows = ordered_filtered_with_accounts(&view, None);
        assert_eq!(
            rows.iter()
                .map(|(account, _, repo)| (account.as_str(), repo.full_name.as_str()))
                .collect::<Vec<_>>(),
            vec![("One", "acme/shared"), ("Two", "acme/shared")],
            "two accounts can own the same name; each row must remember whose it is"
        );
    }

    #[test]
    fn uncloned_github_and_gitlab_cards_return_remote_open() {
        for provider in ["github", "gitlab"] {
            let view = one_repo(provider, None);
            let mut ctx = Context::new(Theme::light());
            let mut target = Offscreen::new(1000.0, 700.0, 1.0).expect("an offscreen target");
            let mut app = Host {
                view,
                config: None,
                opened: None,
            };
            ctx.frame(&mut target, &mut app);
            let opened = click_card(&mut ctx, &mut target, &mut app, "acme/app");
            assert_eq!(
                opened,
                Some(OpenRepo::Remote {
                    account: "Acct".to_string(),
                    full_name: "acme/app".to_string()
                }),
                "an uncloned {provider} card opens the remote browser"
            );
            assert!(
                app.view.confirm_clone.is_none(),
                "browsing remotely is not a clone question"
            );
        }
    }

    #[test]
    fn local_cards_still_open_locally_and_gitea_keeps_the_clone_flow() {
        let view = one_repo("github", Some("/tmp/a"));
        let mut ctx = Context::new(Theme::light());
        let mut target = Offscreen::new(1000.0, 700.0, 1.0).expect("an offscreen target");
        let mut app = Host {
            view,
            config: None,
            opened: None,
        };
        ctx.frame(&mut target, &mut app);
        assert_eq!(
            click_card(&mut ctx, &mut target, &mut app, "acme/app"),
            Some(OpenRepo::Local(std::path::PathBuf::from("/tmp/a")))
        );

        let view = one_repo("gitea", None);
        let mut app = Host {
            view,
            config: None,
            opened: None,
        };
        ctx.frame(&mut target, &mut app);
        let opened = click_card(&mut ctx, &mut target, &mut app, "acme/app");
        assert_eq!(opened, None, "Gitea has no remote browsing yet");
        assert_eq!(
            app.view
                .confirm_clone
                .as_ref()
                .map(|(name, _)| name.as_str()),
            Some("acme/app"),
            "an uncloned Gitea card still asks about cloning"
        );
    }

    #[test]
    fn the_clone_button_still_opens_the_clone_question_on_supported_cards() {
        let view = one_repo("github", None);
        let mut ctx = Context::new(Theme::light());
        let mut target = Offscreen::new(1000.0, 700.0, 1.0).expect("an offscreen target");
        let mut app = Host {
            view,
            config: None,
            opened: None,
        };
        ctx.frame(&mut target, &mut app);
        let node = ctx
            .accessibility()
            .nodes
            .iter()
            .find(|(_, node)| {
                node.role() == Role::Button && node.label() == Some(crate::i18n::t("克隆"))
            })
            .map(|(_, node)| node.clone())
            .expect("the clone button is on the card");
        let bounds = node.bounds().expect("the button has bounds");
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
            app.view
                .confirm_clone
                .as_ref()
                .map(|(name, _)| name.as_str()),
            Some("acme/app"),
            "the clone button still asks where to clone"
        );
    }

    /// A repository row for the ordering test.
    fn repo_row(full_name: &str, updated: &str) -> model::RepoRow {
        model::RepoRow {
            full_name: full_name.to_string(),
            private: false,
            clone_url: format!("https://github.com/{full_name}.git"),
            ssh_url: String::new(),
            html_url: format!("https://github.com/{full_name}"),
            updated_at: updated.to_string(),
            description: String::new(),
            fork: false,
            archived: false,
            local_path: None,
        }
    }
}

#[cfg(test)]
mod async_refresh_tests {
    use super::*;
    use cpui::{App, Context, Offscreen, Ui};

    struct Host {
        view: ReposView,
    }
    impl App for Host {
        fn ui(&mut self, ui: &mut Ui<'_>) {
            let _ = render(ui, &mut self.view, None, None);
        }
    }

    #[test]
    fn the_selected_account_hides_other_accounts_repositories() {
        let mut view = ReposView::default();
        let row = |name: &str| model::RepoRow {
            full_name: name.to_string(),
            private: false,
            clone_url: String::new(),
            ssh_url: String::new(),
            html_url: String::new(),
            updated_at: String::new(),
            description: String::new(),
            fork: false,
            archived: false,
            local_path: None,
        };
        view.state.groups = vec![
            model::RepoGroup {
                account: "One".to_string(),
                provider: "github".to_string(),
                repos: vec![row("one/a")],
            },
            model::RepoGroup {
                account: "Two".to_string(),
                provider: "gitlab".to_string(),
                repos: vec![row("two/b")],
            },
        ];
        view.selected = Some("Two".to_string());
        let shown = ordered_filtered(&view, None);
        assert_eq!(shown.len(), 1);
        assert_eq!(shown[0].full_name, "two/b");
        view.selected = None;
        assert_eq!(
            ordered_filtered(&view, None).len(),
            2,
            "None is all accounts"
        );
    }

    /// The cloned filter keeps only repositories present on disk, and the
    /// shared ordering puts cloned ones first.
    #[test]
    fn cloned_repos_filter_and_sort_first() {
        let mut view = ReposView::default();
        let row = |name: &str, local: bool| model::RepoRow {
            full_name: name.to_string(),
            private: false,
            clone_url: String::new(),
            ssh_url: String::new(),
            html_url: String::new(),
            updated_at: "2026-12-01T00:00:00Z".to_string(),
            description: String::new(),
            fork: false,
            archived: false,
            local_path: local.then(|| std::path::PathBuf::from("/tmp/clone")),
        };
        view.state.groups = vec![model::RepoGroup {
            account: "One".to_string(),
            provider: "github".to_string(),
            repos: vec![row("one/remote", false), row("one/local", true)],
        }];
        view.selected = Some("One".to_string());
        let all = ordered_filtered(&view, None);
        assert_eq!(
            all[0].full_name, "one/local",
            "cloned repositories sort first"
        );
        assert_eq!(all[1].full_name, "one/remote");

        view.filter = RepoFilter::Cloned;
        let cloned = ordered_filtered(&view, None);
        assert_eq!(cloned.len(), 1);
        assert_eq!(cloned[0].full_name, "one/local");
    }

    /// One account's refresh merges into the cached listing (the other
    /// accounts' repositories stay) and marks the account fresh.
    #[test]
    fn a_selected_account_refresh_merges_into_the_cache() {
        let mut view = ReposView::default();
        let row = |name: &str| model::RepoRow {
            full_name: name.to_string(),
            private: false,
            clone_url: String::new(),
            ssh_url: String::new(),
            html_url: String::new(),
            updated_at: String::new(),
            description: String::new(),
            fork: false,
            archived: false,
            local_path: None,
        };
        view.state.groups = vec![
            model::RepoGroup {
                account: "One".to_string(),
                provider: "github".to_string(),
                repos: vec![row("one/cached")],
            },
            model::RepoGroup {
                account: "Two".to_string(),
                provider: "gitlab".to_string(),
                repos: vec![row("two/old")],
            },
        ];
        view.refreshing = true;
        view.refresh_for = Some(Some("Two".to_string()));
        let (sender, receiver) = std::sync::mpsc::channel();
        view.refresh_rx = Some(receiver);
        sender
            .send(RefreshOutcome {
                avatars: Vec::new(),
                state: Ok(ReposState {
                    groups: vec![model::RepoGroup {
                        account: "Two".to_string(),
                        provider: "gitlab".to_string(),
                        repos: vec![row("two/new")],
                    }],
                    failures: Vec::new(),
                    listed: true,
                }),
            })
            .expect("send");
        assert!(poll_refresh(&mut view));
        assert!(!view.refreshing);
        assert_eq!(
            view.state.groups.len(),
            2,
            "the other account's cache stays"
        );
        let one = view
            .state
            .groups
            .iter()
            .find(|group| group.account == "One")
            .unwrap();
        assert_eq!(one.repos[0].full_name, "one/cached");
        let two = view
            .state
            .groups
            .iter()
            .find(|group| group.account == "Two")
            .unwrap();
        assert_eq!(two.repos[0].full_name, "two/new");
        assert!(view.is_fresh("Two"), "the refreshed account is fresh");
        assert!(!view.is_fresh("One"));
    }

    /// A refresh starts on a thread, the view is marked refreshing at once
    /// (so the frame can show a loading state), and the outcome lands
    /// through poll_refresh.
    #[test]
    fn refresh_runs_in_the_background_with_a_loading_state() {
        let mut view = ReposView::default();
        let waker = cpui::Waker::new(|| {});
        begin_refresh(&mut view, None, waker);
        assert!(
            view.refreshing,
            "refreshing flag set before the worker runs"
        );

        // The loading state is on screen while the worker runs.
        let mut app = Host { view };
        let mut ctx = Context::new(cpui::Theme::light());
        let mut target = Offscreen::new(900.0, 600.0, 1.0).expect("offscreen");
        ctx.frame(&mut target, &mut app);
        let text = ctx
            .accessibility()
            .nodes
            .iter()
            .filter_map(|(_, n)| n.value().or(n.label()))
            .collect::<Vec<_>>()
            .join(" | ");
        assert!(
            text.contains("正在刷新仓库列表…"),
            "the loading state must be visible: {text}"
        );

        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(3);
        while app.view.refreshing && std::time::Instant::now() < deadline {
            poll_refresh(&mut app.view);
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        assert!(!app.view.refreshing, "the worker finishes");
        assert!(
            app.view.error.is_some(),
            "no config file is reported as an error, not silence"
        );
    }
}

#[cfg(test)]
mod context_menu_tests {
    use super::*;
    use crate::model::{RepoGroup, RepoRow};
    use cpui::{App, Context, Offscreen, Ui};

    struct Host {
        view: ReposView,
    }
    impl App for Host {
        fn ui(&mut self, ui: &mut Ui<'_>) {
            let _ = render(ui, &mut self.view, None, None);
        }
    }

    fn row(local: Option<std::path::PathBuf>) -> RepoRow {
        RepoRow {
            full_name: "acme/app".to_string(),
            private: false,
            clone_url: "https://example.com/acme/app.git".to_string(),
            ssh_url: String::new(),
            html_url: "https://example.com/acme/app".to_string(),
            updated_at: String::new(),
            description: String::new(),
            fork: false,
            archived: false,
            local_path: local,
        }
    }

    fn view_with(local: Option<std::path::PathBuf>) -> Host {
        let mut view = ReposView::default();
        view.state.groups = vec![RepoGroup {
            account: "Acct".to_string(),
            provider: "github".to_string(),
            repos: vec![row(local)],
        }];
        view.state.listed = true;
        Host { view }
    }

    /// Every piece of text on the drawn frame, joined.
    fn text_of(ctx: &Context) -> String {
        ctx.accessibility()
            .nodes
            .iter()
            .map(|(_, node)| node)
            .filter_map(|node| node.value().or(node.label()))
            .collect::<Vec<_>>()
            .join("")
    }

    /// A secondary press at the middle of the card, then the frame that
    /// follows it: the two frames the popup needs to open.
    fn right_click_card(ctx: &mut Context, target: &mut Offscreen, app: &mut Host) {
        let node = ctx
            .accessibility()
            .nodes
            .iter()
            .find(|(_, node)| {
                node.bounds()
                    .is_some_and(|bounds| bounds.x0 >= 0.0 && bounds.y0 >= 0.0)
                    && (node.value() == Some("acme/app") || node.label() == Some("acme/app"))
            })
            .map(|(_, node)| node.clone())
            .unwrap_or_else(|| panic!("the acme/app card is on screen"));
        let bounds = node.bounds().expect("the card has bounds");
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

    /// A cloned card's context menu offers the open-with actions: the
    /// folder is here, so "open with my editor" and "show me the folder"
    /// are the questions a right-click asks.
    #[test]
    fn a_cloned_card_right_click_offers_open_with_and_finder() {
        let mut app = view_with(Some(std::path::PathBuf::from("/tmp/acme-app")));
        let mut ctx = Context::new(crate::theme::kova());
        let mut target = Offscreen::new(1000.0, 700.0, 1.0).expect("an offscreen target");
        ctx.frame(&mut target, &mut app);
        right_click_card(&mut ctx, &mut target, &mut app);

        let text = text_of(&ctx);
        assert!(
            text.contains("在访达中显示"),
            "the Finder action must be offered: {text}"
        );
        // The open-with items are the machine's own editors, so the honest
        // assertion is that the menu offers the first of them by name.
        let first = crate::open_with::folder_editors()
            .first()
            .expect("the machine has at least one folder editor")
            .name
            .clone();
        assert!(
            text.contains(&format!("用 {first} 打开")),
            "the machine's editors must be offered: {text}"
        );
    }

    /// An uncloned card's menu holds the server's page and none of the
    /// folder actions: there is no folder to reveal or open with, and
    /// items that do nothing are worse than no items (R8).
    #[test]
    fn an_uncloned_card_right_click_offers_the_server_page_only() {
        let mut app = view_with(None);
        let mut ctx = Context::new(crate::theme::kova());
        let mut target = Offscreen::new(1000.0, 700.0, 1.0).expect("an offscreen target");
        ctx.frame(&mut target, &mut app);
        right_click_card(&mut ctx, &mut target, &mut app);

        let text = text_of(&ctx);
        assert!(
            text.contains("在浏览器打开仓库页"),
            "the server's page exists whether or not the folder does: {text}"
        );
        assert!(
            !text.contains("在访达中显示"),
            "there is no folder to reveal: {text}"
        );
    }
}
