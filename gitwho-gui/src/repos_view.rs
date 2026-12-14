//! The repos panel: the repositories each account can reach.
//!
//! This is the browsing half of the tool. The listing itself is the
//! library's answer -- [`model::list_repos`] calls the same function
//! `gitwho repos` calls -- and this panel only decides how to show it.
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
    /// The account shown in the repository column.
    ///
    /// `None` means all of them. The listing is per account, but the *view*
    /// is one account at a time, because 91 repositories of two accounts in
    /// one column is a list, not a browser.
    pub selected: Option<String>,
    /// The clone running now, if one is.
    pub clone: Option<CloneJob>,
}

impl ReposView {
    /// A panel that has not listed anything yet.
    pub fn new() -> ReposView {
        ReposView::default()
    }

    /// A panel holding the last listing, restored from `cache`.
    ///
    /// The listing is what takes the network; a visit that can show the
    /// one from last time says something instead of asking again. Local
    /// marks are re-checked against the disk as the cache is read, so a
    /// clone deleted since is not claimed to be here (R8).
    pub fn restored(cache: Option<&std::path::Path>) -> ReposView {
        let mut view = ReposView::default();
        if let Some(state) = cache.and_then(crate::repos_cache::load) {
            view.state = state;
        }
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

/// Draw the panel, reporting the local repository whose history to open.
///
/// A local card carries a 「历史」 button; clicking it hands the app the
/// path to open, and the app swaps to the history view. `None` means
/// nothing was clicked and the panel stays.
pub fn render(
    ui: &mut Ui<'_>,
    view: &mut ReposView,
    config_file: Option<&Path>,
    waker: Option<&cpui::Waker>,
) -> Option<std::path::PathBuf> {
    let theme = ui.theme();
    let mut opened = None;

    ui.column().w_fill().h_fill().gap(14).children(|ui| {
        render_toolbar(ui, view, config_file);

        // The accounts that could not be listed are said above the list.
        // A panel that showed only the ones that worked would look like the
        // others do not exist, and a silent account is the failure this
        // project exists to prevent (R8).
        for (account, message) in &view.state.failures {
            ui.alert(format!(
                "{account}：{}",
                crate::messages::repos_error(message)
            ))
            .danger();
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
fn render_toolbar(ui: &mut Ui<'_>, view: &mut ReposView, config_file: Option<&Path>) {
    let theme = ui.theme();
    // The account filter, the prototype's first card: pill tabs, one per
    // account, plus the counts and the local-scan toggle beside them. A
    // pill is the selected state the nav already uses, so the same mark
    // means the same thing everywhere (R8).
    ui.column()
        .w_fill()
        .bg(theme.surface)
        .border(1.0, theme.border)
        .rounded(theme.radius_lg)
        .children(|ui| {
            widgets::card_header(ui, "账号筛选", "repos --local 标记本地已有克隆");
            widgets::card_body(ui, |ui| {
                ui.row().w_fill().gap(10).items_center().children(|ui| {
                    let groups: Vec<String> = view
                        .state
                        .groups
                        .iter()
                        .map(|g| g.account.clone())
                        .collect();
                    let chosen = view.selected.clone().or_else(|| groups.first().cloned());
                    for account in &groups {
                        let selected = chosen.as_deref() == Some(account.as_str());
                        let mut item = ui.button(account.clone()).w_fill().small();
                        // The pill look: the dark ground of the prototype's
                        // .tab.on, or a bordered one.
                        if selected {
                            item = item.primary();
                        } else {
                            item = item.outline();
                        }
                        if item.clicked() {
                            view.selected = Some(account.clone());
                        }
                    }
                    let (accounts, repos, cloned) = counts(&view.state);
                    if view.state.listed {
                        let _ = accounts;
                        ui.text(format!("共 {repos} 个仓库"))
                            .muted()
                            .text_size(11.5);
                        if view.show_local {
                            widgets::tag(ui, format!("{cloned} 个已克隆"), widgets::TagTone::Good);
                        }
                    }

                    ui.spacer();

                    // The local scan walks the disk, so it is opt-in: a user
                    // who only wanted to see what is on the server should not
                    // have to wait for a walk of their home directory.
                    //
                    // The checkbox holds the flag itself, so the click is the
                    // flag changing -- and the marks follow it at once: a
                    // toggle that left the list as it was would say "nothing
                    // is local" over a checkbox that says "mark them"
                    // (R8). The re-mark is disk-only: no provider is asked.
                    let mut show_local = view.show_local;
                    ui.checkbox(&mut show_local, "标记本地克隆");
                    if show_local != view.show_local {
                        view.show_local = show_local;
                        remark_local(view, config_file);
                    }

                    if ui.button("刷新").outline().small().clicked() {
                        refresh(view, config_file);
                    }
                });
            });
        });
}

/// Refreshes the listing: the head's 刷新 and the toolbar's are one action,
/// so the action lives once and cannot drift (R8).
pub fn refresh(view: &mut ReposView, config_file: Option<&Path>) {
    view.error = None;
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

/// Re-marks the listing against the disk, without asking any provider.
///
/// Called when the local-scan toggle flips: the scan is the library's and
/// the matching is the library's (`mark_repos`), so what the panel counts
/// as local is what `gitwho repos --local` counts (R8). Turning the scan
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
    let config = match gitwho::config::Config::load(config_file) {
        Ok(config) => config,
        Err(message) => {
            view.error = Some(crate::messages::config_error(&message.to_string()));
            return;
        }
    };
    let found = model::scan_local(&config);
    for group in &mut view.state.groups {
        gitwho::repos::mark_repos(&mut group.repos, &found);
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
/// Returns the local repository whose 「历史」 button was clicked, if any.
fn render_repositories(
    ui: &mut Ui<'_>,
    view: &mut ReposView,
    theme: &Theme,
    config_file: Option<&Path>,
    waker: Option<&cpui::Waker>,
) -> Option<std::path::PathBuf> {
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
                        ui.text("这些账号下没有仓库").muted();
                    } else {
                        ui.text("点「刷新」列出仓库").muted();
                        ui.text("每个账号用自己的 token 列出，互相隔离")
                            .muted()
                            .text_sm();
                    }
                });
            });
        let _ = theme;
        return None;
    };

    // A copy of the group, so the owners can be gathered without borrowing
    // the view while it is being drawn.
    let group = group.clone();

    let mut opened = None;

    // The repository column scrolls too, for the same reason as the
    // account column: a card below the fold is a repository the user cannot
    // open the history of.
    ui.scroll().w_fill().h_fill().gap(10).children(|ui| {
        ui.row().w_fill().gap(8).items_center().children(|ui| {
            widgets::dot(ui, crate::theme::account_color(&group.account));
            ui.text(group.account.clone()).font_semibold();
            ui.badge(format!("{} 个仓库", group.repos.len()))
                .tone(cpui::Tone::Accent);
        });

        // The owners, in the order the provider answered in.
        let mut owners: Vec<String> = Vec::new();
        for repo in &group.repos {
            let owner = model::repo_owner(&repo.full_name).to_string();
            if !owners.contains(&owner) {
                owners.push(owner);
            }
        }

        for owner in owners {
            let repos: Vec<model::RepoRow> = group
                .repos
                .iter()
                .filter(|repo| model::repo_owner(&repo.full_name) == owner)
                .cloned()
                .collect();

            ui.column().w_fill().gap(6).children(|ui| {
                ui.row().w_fill().gap(6).items_center().children(|ui| {
                    ui.icon(IconName::Folder);
                    ui.text(owner).font_medium();
                    ui.text(format!("{}", repos.len())).muted().text_sm();
                });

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
        }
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
/// Returns the repository's local path when its 「历史」 button was clicked.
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
) -> Option<std::path::PathBuf> {
    let local = repo.local_path.is_some();
    let mut opened = None;

    ui.column()
        .w_fill()
        .gap(6)
        .px(12)
        .py(10)
        .bg(theme.surface)
        .border(1.0, theme.border)
        .rounded(theme.radius)
        .hover(|s| s.bg(theme.muted))
        .children(|ui| {
            ui.row().w_fill().gap(8).items_center().children(|ui| {
                ui.icon(IconName::FileGit);

                // The name, and what the provider says about it.
                ui.text(model::repo_name(&repo.full_name)).font_medium();

                if repo.fork {
                    ui.badge("fork").tone(cpui::Tone::Warning);
                }
                if repo.archived {
                    ui.badge("已归档").tone(cpui::Tone::Warning);
                }

                ui.text(model::visibility_label(repo, provider))
                    .muted()
                    .text_sm();

                ui.spacer();

                // The local mark. A repository that is on this machine is
                // shown differently, because "do I already have this?" is the
                // question the listing is asked for (R8).
                if local {
                    ui.badge("已 clone").tone(cpui::Tone::Success);
                } else {
                    ui.text("未 clone").muted().text_sm();
                }

                // What the card can do: a clone that is here can be
                // browsed; one that is not can be brought here. A clone of
                // this very repository says how far it has got.
                if let Some(path) = &repo.local_path {
                    if ui.button("浏览").clicked() {
                        opened = Some(path.clone());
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
                    ui.text(format!("克隆中 · {progress}")).muted().text_sm();
                } else if view.clone.is_some() {
                    ui.text("等待上一个克隆完成").muted().text_sm();
                } else if ui.button("克隆").clicked() {
                    // The destination is picked before anything is written:
                    // a clone that landed somewhere unasked for is a
                    // surprise nobody wants, and the folder picker is the
                    // question the tool cannot answer for the user.
                    let key = ("clone", repo.full_name.clone());
                    ui.show_file_dialog(key.clone(), cpui::FileDialog::open_folder());
                } else {
                    let key = ("clone", repo.full_name.clone());
                    if let Some(cpui::FileDialogOutcome::Chosen(paths)) =
                        ui.file_dialog_outcome(key)
                    {
                        if let Some(dir) = paths.first() {
                            spawn_clone(view, config_file, waker, account, repo, dir.clone());
                        }
                    }
                }

                ui.text(repo.updated_at.clone()).muted().text_sm();
            });

            // Where it is: on the server, and here when it is here.
            ui.row().w_fill().gap(8).items_center().children(|ui| {
                ui.icon(IconName::Link);
                ui.text(repo.clone_url.clone()).muted().text_sm().truncate();

                if let Some(path) = &repo.local_path {
                    ui.icon(IconName::FolderOpen);
                    ui.text(path.display().to_string())
                        .muted()
                        .text_sm()
                        .truncate();
                }
            });
        });

    opened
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
        progress: "准备中".to_string(),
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

    let config_path = config_path.ok_or("没有账号配置文件，无法取到凭据")?;
    let config = gitwho::config::Config::load(config_path).map_err(|e| e.to_string())?;
    let account = config
        .account(account)
        .ok_or_else(|| format!("账号 {account} 不在配置里"))?;
    let plan = gitwho::exec::plan_env(&gitwho::sources::ProcessRunner::unshimmed(), account)
        .map_err(|e| e.to_string())?;

    if destination.exists() {
        return Err(format!("{} 已存在，未覆盖", destination.display()));
    }

    // The credential helper reads the token from the child's environment,
    // where it never appears on a command line (R10).
    let (token_var, user) = match account.provider {
        gitwho::provider::Provider::Github => ("GH_TOKEN", "x-access-token".to_string()),
        gitwho::provider::Provider::Gitea => ("GITEA_TOKEN", account.login.clone()),
    };
    let helper =
        format!("!f() {{ echo username={user}; echo {{PASSWORD_k7m2q8}}=${token_var}; }}; f");

    let mut command = std::process::Command::new("git");
    command
        .arg("-c")
        .arg(format!("credential.helper={helper}"))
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

    let mut child = command
        .spawn()
        .map_err(|error| format!("无法运行 git：{error}"))?;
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
    let status = child
        .wait()
        .map_err(|error| format!("等待 git 失败：{error}"))?;
    if status.success() {
        Ok(())
    } else {
        Err(format!(
            "git clone 失败（退出码 {}）",
            status.code().unwrap_or(-1)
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
        return Err("没有可用的账号配置文件".to_string());
    };

    let config = gitwho::config::Config::load(config_file)
        .map_err(|e| crate::messages::config_error(&e.to_string()))?;

    let runner = gitwho::sources::ProcessRunner::unshimmed();

    // The scan happens once, and every account's listing is marked against
    // it: the same repository on disk is the same repository for all of them.
    let found = if local {
        model::scan_local(&config)
    } else {
        Vec::new()
    };

    match account {
        Some(name) => {
            let group = model::list_repos_for(&config, name, &runner, &found)?;
            Ok(ReposState {
                groups: vec![group],
                failures: Vec::new(),
                listed: true,
            })
        }
        None => Ok(model::list_repos_with_local(&config, &runner, &found)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use cpui::accesskit::Role;
    use cpui::{App, Context, Offscreen, Theme};

    /// A host that draws only the panel, the way the app's own offscreen
    /// tests do.
    struct Host {
        view: ReposView,
        config: Option<std::path::PathBuf>,
    }

    impl App for Host {
        fn ui(&mut self, ui: &mut Ui<'_>) {
            let _ = render(ui, &mut self.view, self.config.as_deref(), None);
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
        let config = std::path::PathBuf::from(format!("{home}/.config/gitwho/accounts.toml"));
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
        let theme = crate::theme::whami();
        let mut view = many_repos(3);
        view.state.groups.push(model::RepoGroup {
            account: "Work".to_string(),
            provider: "github".to_string(),
            repos: Vec::new(),
        });
        view.selected = Some("Work".to_string());

        let mut ctx = Context::new(theme);
        let mut target = Offscreen::new(1000.0, 700.0, 1.0).expect("an offscreen target");
        let mut app = Host { view, config: None };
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
        let mut app = Host { view, config: None };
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
            .args(["remote", "add", "origin", "https://github.com/zulezhe/repo-0.git"])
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
}
