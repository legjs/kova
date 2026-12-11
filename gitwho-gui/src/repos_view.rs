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

/// The width of the account column, in logical pixels.
const ACCOUNTS_WIDTH: f32 = 236.0;

/// The repos panel's state.
///
/// The listing is not held here: it is fetched when the user asks for it and
/// kept in [`model::ReposState`], so a frame that draws the panel does not
/// read the network. That is the whole reason the state lives apart from the
/// view (R8).
#[derive(Debug, Clone, Default)]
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
}

impl ReposView {
    /// A panel that has not listed anything yet.
    pub fn new() -> ReposView {
        ReposView::default()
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
) -> Option<std::path::PathBuf> {
    let theme = ui.theme();
    let mut opened = None;

    ui.column().w_fill().h_fill().gap(14).children(|ui| {
        render_toolbar(ui, view, config_file);

        // The two columns. The account column is fixed, so the repository
        // column keeps its shape while the accounts are being picked over.
        ui.row().w_fill().h_fill().gap(14).children(|ui| {
            render_accounts(ui, view, &theme);
            if let Some(path) = render_repositories(ui, view, &theme) {
                opened = Some(path);
            }
        });
    });

    opened
}

/// The bar across the top: the title, the counts, and the actions.
fn render_toolbar(ui: &mut Ui<'_>, view: &mut ReposView, config_file: Option<&Path>) {
    ui.row().w_fill().gap(10).items_center().children(|ui| {
        ui.icon(IconName::Folder);
        ui.text("仓库").font_semibold();

        let (accounts, repos, cloned) = counts(&view.state);
        if view.state.listed {
            ui.text(format!("{accounts} 个账号 · {repos} 个仓库"))
                .muted()
                .text_sm();
            if view.show_local {
                ui.badge(format!("{cloned} 个已 clone"))
                    .tone(cpui::Tone::Success);
            }
        }

        ui.spacer();

        // The local scan walks the disk, so it is opt-in: a user who only
        // wanted to see what is on the server should not have to wait for a
        // walk of their home directory.
        //
        // The checkbox holds the flag itself, so the click is the flag
        // changing -- there is no second copy to keep in step.
        let mut show_local = view.show_local;
        ui.checkbox(&mut show_local, "显示本地已 clone");
        view.show_local = show_local;

        let label = match &view.selected {
            Some(account) => format!("刷新 {account}"),
            None => "刷新".to_string(),
        };
        if ui.button(label).icon(IconName::Refresh).clicked() {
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
                }
                Err(message) => view.error = Some(message),
            }
        }

        if let Some(error) = &view.error {
            ui.alert(error.clone()).danger();
        }
    });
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

/// The account column: one card per account, the selected one marked.
fn render_accounts(ui: &mut Ui<'_>, view: &mut ReposView, theme: &Theme) {
    // The account column scrolls: an account a user cannot reach is an
    // account they cannot pick, and a column that overflows hides exactly
    // that (R8).
    ui.scroll()
        .w(ACCOUNTS_WIDTH)
        .h_fill()
        .gap(8)
        .children(|ui| {
            ui.text("账号").font_medium();
            ui.text("选择要浏览的账号").muted().text_sm();

            if !view.state.listed {
                ui.text("还没有列出仓库").muted().text_sm();
                return;
            }

            // The accounts that could not be listed are shown too. A column that
            // showed only the ones that worked would look like the others do not
            // exist, and a silent account is the failure this project exists to
            // prevent (R8).
            for (account, message) in &view.state.failures {
                ui.column()
                    .w_fill()
                    .gap(2)
                    .px(10)
                    .py(8)
                    .rounded(theme.radius)
                    .bg(theme.background.alpha(0.0))
                    .border(1.0, theme.danger)
                    .children(|ui| {
                        ui.row().w_fill().gap(6).items_center().children(|ui| {
                            widgets::square(ui, theme.danger);
                            ui.text(account.clone()).font_medium();
                        });
                        ui.text(crate::messages::repos_error(message))
                            .muted()
                            .text_sm();
                    });
            }

            for group in &view.state.groups {
                let selected = view.selected.as_deref() == Some(group.account.as_str())
                    || (view.selected.is_none() && view.state.groups.len() == 1);

                let colour = widgets::provider_color(&group.provider, theme);
                let cloned = group
                    .repos
                    .iter()
                    .filter(|r| r.local_path.is_some())
                    .count();
                let count = group.repos.len();
                let name = group.account.clone();

                let (_, clicked) = ui
                    .row()
                    .w_fill()
                    .gap(8)
                    .px(10)
                    .py(8)
                    .rounded(theme.radius)
                    .bg(if selected {
                        theme.surface
                    } else {
                        theme.background.alpha(0.0)
                    })
                    .border(1.0, if selected { colour } else { theme.border })
                    .children_with_response(|ui| {
                        widgets::dot(ui, colour);
                        ui.column().w_fill().gap(1).children(|ui| {
                            ui.text(name.clone()).font_medium();
                            ui.text(format!(
                                "{count} 个仓库{}",
                                if cloned > 0 {
                                    format!(" · {cloned} 个已 clone")
                                } else {
                                    String::new()
                                }
                            ))
                            .muted()
                            .text_sm();
                        });
                    });

                if clicked.clicked() {
                    view.selected = Some(name);
                }
            }
        });
}

/// The repository column: the selected account's repositories, by owner.
///
/// Returns the local repository whose 「历史」 button was clicked, if any.
fn render_repositories(
    ui: &mut Ui<'_>,
    view: &mut ReposView,
    theme: &Theme,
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
            widgets::dot(ui, widgets::provider_color(&group.provider, theme));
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
                    opened = render_repo(ui, &repo, &group.provider, theme).or(opened.take());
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
fn render_repo(
    ui: &mut Ui<'_>,
    repo: &model::RepoRow,
    provider: &str,
    theme: &Theme,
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

                // The drill-down: a local repository can be browsed. A card
                // without a local path has nothing to browse, so it gets no
                // button rather than a disabled one to wonder about.
                if let Some(path) = &repo.local_path {
                    if ui.button("历史").clicked() {
                        opened = Some(path.clone());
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
    use cpui::{App, Context, Offscreen, Theme};

    /// A host that draws only the panel, the way the app's own offscreen
    /// tests do.
    struct Host {
        view: ReposView,
    }

    impl App for Host {
        fn ui(&mut self, ui: &mut Ui<'_>) {
            let _ = render(ui, &mut self.view, None);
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

    /// The wheel scrolls the repository column: a card below the fold is a
    /// repository the user cannot reach, least of all open the history of
    /// (R8).
    #[test]
    fn the_repository_column_scrolls() {
        let mut ctx = Context::new(Theme::light());
        let mut target = Offscreen::new(1000.0, 700.0, 1.0).expect("an offscreen target");
        let mut app = Host {
            view: many_repos(40),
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

    /// The account column scrolls for the same reason.
    #[test]
    fn the_account_column_scrolls() {
        let mut ctx = Context::new(Theme::light());
        let mut target = Offscreen::new(1000.0, 700.0, 1.0).expect("an offscreen target");
        let mut view = many_repos(3);
        for i in 0..30 {
            view.state.groups.push(model::RepoGroup {
                account: format!("account-{i}"),
                provider: "github".to_string(),
                repos: Vec::new(),
            });
        }
        let mut app = Host { view };
        ctx.frame(&mut target, &mut app);

        let before = text_top(&ctx, "account-20");
        ctx.input.pointer = Some((120.0, 350.0));
        ctx.input.scroll = 400.0;
        ctx.frame(&mut target, &mut app);
        let after = text_top(&ctx, "account-20");

        assert!(
            after < before - 100.0,
            "the wheel must scroll the account column: {before} -> {after}"
        );
    }
}
