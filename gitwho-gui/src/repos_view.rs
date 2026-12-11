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
//! The provider's own visibility field is shown when it has one. tea's answer
//! carries none, so a Gitea repository says 未标注 rather than 公开 -- saying
//! "public" would be a claim the provider never made (R8).

use std::path::Path;

use cpui::Ui;

use crate::model::{self, RepoGroup, ReposState};

/// The width of the owner column, in logical pixels.
const OWNER_WIDTH: f32 = 132.0;

/// The width of the visibility column, in logical pixels.
const VISIBILITY_WIDTH: f32 = 64.0;

/// The width of the updated column, in logical pixels.
const UPDATED_WIDTH: f32 = 148.0;

/// The width of the local path column, in logical pixels.
const LOCAL_WIDTH: f32 = 200.0;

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
}

impl ReposView {
    /// A panel that has not listed anything yet.
    pub fn new() -> ReposView {
        ReposView::default()
    }
}

/// Draw the panel.
pub fn render(ui: &mut Ui<'_>, view: &mut ReposView, config_file: Option<&Path>) {
    ui.column().w_fill().h_fill().gap(12).children(|ui| {
        // The listing button, the account it is for, and any error.
        ui.row().w_fill().gap(8).children(|ui| {
            let label = match &view.account {
                Some(account) => format!("列出 {account} 的仓库"),
                None => "列出所有账号的仓库".to_string(),
            };

            if ui.button(label.clone()).clicked() {
                view.error = None;
                match run_listing(config_file, view.account.as_deref(), view.show_local) {
                    Ok(state) => view.state = state,
                    Err(message) => view.error = Some(message),
                }
            }

            // The local scan walks the disk, so it is opt-in: a user who
            // only wanted to see what is on the server should not have to
            // wait for a walk of their home directory.
            //
            // The checkbox holds the flag itself, so the click is the flag
            // changing -- there is no second copy to keep in step.
            let mut show_local = view.show_local;
            ui.checkbox(&mut show_local, "显示本地已 clone 的仓库");
            view.show_local = show_local;

            if let Some(error) = &view.error {
                ui.alert(error.clone()).danger();
            }
        });

        // What the listing found. Nothing is said about a panel that has not
        // listed yet: silence is better than an empty table that looks like
        // an answer (R8).
        if view.state.listed {
            render_summary(ui, &view.state);

            for failure in &view.state.failures {
                // The account is named once, here. The library's message
                // carries its own name, and putting both on screen would say
                // two different account names for one failure (R8).
                ui.alert(format!(
                    "账号 {}：{}",
                    failure.0,
                    crate::messages::repos_error(&failure.1)
                ))
                .danger();
            }

            for group in &view.state.groups {
                render_group(ui, group);
            }
        }
    });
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

/// The summary line: how many repositories, under how many accounts.
fn render_summary(ui: &mut Ui<'_>, state: &ReposState) {
    let repos: usize = state.groups.iter().map(|g| g.repos.len()).sum();
    let accounts = state.groups.len();

    if repos == 0 && state.failures.is_empty() {
        ui.text("没有仓库").muted();
        return;
    }

    let mut text = format!("{accounts} 个账号，{repos} 个仓库");
    if !state.failures.is_empty() {
        text.push_str(&format!("，{} 个账号没有列出", state.failures.len()));
    }
    ui.text(text).muted().text_sm();
}

/// One account's repositories: the account's name, then its owners, then the
/// repositories under each owner.
fn render_group(ui: &mut Ui<'_>, group: &RepoGroup) {
    ui.column().w_fill().gap(6).children(|ui| {
        ui.row().w_fill().gap(8).children(|ui| {
            ui.text(group.account.clone()).font_medium();
            ui.badge(format!("{} 个仓库", group.repos.len()))
                .tone(cpui::Tone::Accent);
        });

        // Grouped by owner, in the order the owners appear, so the list
        // reads as the account's own repositories first and its
        // organisations' after -- which is the order the provider answered
        // in, and the order a user expects.
        let mut owners: Vec<&str> = Vec::new();
        for repo in &group.repos {
            let owner = model::repo_owner(&repo.full_name);
            if !owners.contains(&owner) {
                owners.push(owner);
            }
        }

        for owner in owners {
            let repos: Vec<&model::RepoRow> = group
                .repos
                .iter()
                .filter(|repo| model::repo_owner(&repo.full_name) == owner)
                .collect();

            ui.text(format!("{owner}（{}）", repos.len()))
                .muted()
                .text_sm();

            for repo in repos {
                render_repo(ui, repo, &group.provider);
            }
        }
    });
}

/// One repository: its name, its visibility, when it changed, and where to
/// clone it.
fn render_repo(ui: &mut Ui<'_>, repo: &model::RepoRow, provider: &str) {
    ui.row().w_fill().gap(12).items_start().children(|ui| {
        ui.text(model::repo_name(&repo.full_name))
            .w(OWNER_WIDTH)
            .text_sm();
        ui.text(model::visibility_label(repo, provider))
            .w(VISIBILITY_WIDTH)
            .muted()
            .text_sm();
        ui.text(repo.updated_at.clone())
            .w(UPDATED_WIDTH)
            .muted()
            .text_sm();

        // The local path is the column that answers "do I already have
        // this?". A repository that is not on the machine says so rather
        // than showing an empty cell, which would be read as a path that
        // happens to be blank (R8).
        match &repo.local_path {
            Some(path) => {
                ui.text(path.display().to_string())
                    .w(LOCAL_WIDTH)
                    .mono()
                    .text_sm();
            }
            None => {
                ui.text("未 clone").w(LOCAL_WIDTH).muted().text_sm();
            }
        }

        ui.text(repo.clone_url.clone()).w_fill().mono().text_sm();
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    use cpui::accesskit::Role;
    use cpui::{Context, Offscreen, Theme};

    use std::path::PathBuf;

    /// A repository, as the model would produce it.
    fn repo(full_name: &str, private: bool) -> model::RepoRow {
        model::RepoRow {
            full_name: full_name.to_string(),
            private,
            clone_url: format!("https://github.com/{full_name}.git"),
            ssh_url: format!("git@github.com:{full_name}.git"),
            html_url: format!("https://github.com/{full_name}"),
            updated_at: "2026-10-01T00:00:00Z".to_string(),
            description: String::new(),
            fork: false,
            archived: false,
            local_path: None,
        }
    }

    /// A state with one account and two repositories under two owners.
    fn listed_state() -> ReposState {
        ReposState {
            groups: vec![RepoGroup {
                account: "Personal".to_string(),
                provider: "github".to_string(),
                repos: vec![repo("acme-user/one", false), repo("acme-org/two", true)],
            }],
            failures: Vec::new(),
            listed: true,
        }
    }

    /// A frame of the panel, into the panel's own state.
    ///
    /// The panel is not an `App` -- it is a view -- so a small wrapper hosts
    /// it, exactly as the other panels' tests do.
    struct App {
        view: ReposView,
        config_file: Option<PathBuf>,
    }

    impl cpui::App for App {
        fn ui(&mut self, ui: &mut Ui<'_>) {
            render(ui, &mut self.view, self.config_file.as_deref());
        }
    }

    /// Every piece of text on the drawn frame, joined.
    fn text_of(ctx: &Context) -> String {
        ctx.accessibility()
            .nodes
            .iter()
            .map(|(_, node)| node)
            .filter_map(|node| node.value().or(node.label()))
            .collect::<Vec<_>>()
            .join(" | ")
    }

    /// The panel renders before anything has been listed.
    #[test]
    fn the_panel_renders_before_a_listing() {
        let mut ctx = Context::new(Theme::light());
        let mut target = Offscreen::new(1000.0, 700.0, 1.0).expect("an offscreen target");
        let mut app = App {
            view: ReposView::new(),
            config_file: None,
        };
        let output = ctx.frame(&mut target, &mut app);
        assert!(output.drawn, "the panel must draw");
    }

    /// The panel is in Chinese.
    #[test]
    fn the_panel_is_in_chinese() {
        let mut ctx = Context::new(Theme::light());
        let mut target = Offscreen::new(1000.0, 700.0, 1.0).expect("an offscreen target");
        let mut app = App {
            view: ReposView::new(),
            config_file: None,
        };
        ctx.frame(&mut target, &mut app);

        let text = text_of(&ctx);
        assert!(
            text.contains("列出所有账号的仓库"),
            "the button must say what it does: {text}"
        );
    }

    /// A listing shows the account, the owners and the repositories.
    #[test]
    fn a_listing_shows_the_accounts_owners_and_repositories() {
        let mut ctx = Context::new(Theme::light());
        let mut target = Offscreen::new(1000.0, 700.0, 1.0).expect("an offscreen target");
        let mut app = App {
            view: ReposView {
                state: listed_state(),
                ..ReposView::new()
            },
            config_file: None,
        };
        ctx.frame(&mut target, &mut app);

        let text = text_of(&ctx);

        assert!(
            text.contains("Personal"),
            "the account must be named: {text}"
        );
        assert!(
            text.contains("acme-user"),
            "the owner must be named: {text}"
        );
        assert!(text.contains("acme-org"), "the owner must be named: {text}");
        assert!(text.contains("one"), "the repository must be named: {text}");
        assert!(text.contains("two"), "the repository must be named: {text}");
    }

    /// The account is shown for every repository, because the same
    /// repository name under two accounts is two different repositories.
    #[test]
    fn the_account_is_shown() {
        let mut ctx = Context::new(Theme::light());
        let mut target = Offscreen::new(1000.0, 700.0, 1.0).expect("an offscreen target");
        let mut app = App {
            view: ReposView {
                state: listed_state(),
                ..ReposView::new()
            },
            config_file: None,
        };
        ctx.frame(&mut target, &mut app);

        let text = text_of(&ctx);
        assert!(
            text.contains("Personal"),
            "the account must be named: {text}"
        );
    }

    /// A repository's visibility is shown, in Chinese.
    #[test]
    fn the_visibility_is_shown_in_chinese() {
        let mut ctx = Context::new(Theme::light());
        let mut target = Offscreen::new(1000.0, 700.0, 1.0).expect("an offscreen target");
        let mut app = App {
            view: ReposView {
                state: listed_state(),
                ..ReposView::new()
            },
            config_file: None,
        };
        ctx.frame(&mut target, &mut app);

        let text = text_of(&ctx);
        assert!(
            text.contains("公开"),
            "a public repository must say so: {text}"
        );
        assert!(
            text.contains("私有"),
            "a private repository must say so: {text}"
        );
    }

    /// A gitea repository says its visibility was not stated.
    ///
    /// tea's answer carries no visibility field, and saying "公开" would be a
    /// claim the provider never made (R8).
    #[test]
    fn a_gitea_repository_does_not_claim_to_be_public() {
        let mut ctx = Context::new(Theme::light());
        let mut target = Offscreen::new(1000.0, 700.0, 1.0).expect("an offscreen target");
        let mut app = App {
            view: ReposView {
                state: ReposState {
                    groups: vec![RepoGroup {
                        account: "SelfHosted".to_string(),
                        provider: "gitea".to_string(),
                        repos: vec![repo("acme-org/three", false)],
                    }],
                    failures: Vec::new(),
                    listed: true,
                },
                ..ReposView::new()
            },
            config_file: None,
        };
        ctx.frame(&mut target, &mut app);

        let text = text_of(&ctx);
        assert!(
            text.contains("未标注"),
            "a gitea repository must say its visibility was not stated: {text}"
        );
        assert!(
            !text.contains("公开"),
            "a gitea repository must not claim to be public: {text}"
        );
    }

    /// An account that could not be listed is said so, on screen.
    #[test]
    fn a_failed_account_is_on_screen() {
        let mut ctx = Context::new(Theme::light());
        let mut target = Offscreen::new(1000.0, 700.0, 1.0).expect("an offscreen target");
        let mut app = App {
            view: ReposView {
                state: ReposState {
                    groups: Vec::new(),
                    failures: vec![(
                        "Personal".to_string(),
                        "Personal: gh is not installed".to_string(),
                    )],
                    listed: true,
                },
                ..ReposView::new()
            },
            config_file: None,
        };
        ctx.frame(&mut target, &mut app);

        let text = text_of(&ctx);
        assert!(
            text.contains("Personal"),
            "the failed account must be named: {text}"
        );
    }

    /// The summary says how much was listed.
    #[test]
    fn the_summary_says_how_much_was_listed() {
        let mut ctx = Context::new(Theme::light());
        let mut target = Offscreen::new(1000.0, 700.0, 1.0).expect("an offscreen target");
        let mut app = App {
            view: ReposView {
                state: listed_state(),
                ..ReposView::new()
            },
            config_file: None,
        };
        ctx.frame(&mut target, &mut app);

        let text = text_of(&ctx);
        assert!(
            text.contains("1 个账号") && text.contains("2 个仓库"),
            "the summary must count what was listed: {text}"
        );
    }

    /// A repository that is on this machine shows its path.
    ///
    /// This is the column that answers "do I already have this?", which is
    /// the question a list of 82 repositories is really asking (R8).
    #[test]
    fn a_local_repository_shows_its_path() {
        let mut ctx = Context::new(Theme::light());
        let mut target = Offscreen::new(1000.0, 700.0, 1.0).expect("an offscreen target");

        let mut repo = repo("acme-user/one", false);
        repo.local_path = Some(PathBuf::from("/tmp/src/one"));

        let mut app = App {
            view: ReposView {
                state: ReposState {
                    groups: vec![RepoGroup {
                        account: "Personal".to_string(),
                        provider: "github".to_string(),
                        repos: vec![repo],
                    }],
                    failures: Vec::new(),
                    listed: true,
                },
                ..ReposView::new()
            },
            config_file: None,
        };
        ctx.frame(&mut target, &mut app);

        let text = text_of(&ctx);
        assert!(
            text.contains("/tmp/src/one"),
            "the local path must be on screen: {text}"
        );
    }

    /// A repository that is not on this machine says so.
    ///
    /// An empty cell would be read as a path that happens to be blank, so
    /// the answer is written out (R8).
    #[test]
    fn a_repository_that_is_not_local_says_so() {
        let mut ctx = Context::new(Theme::light());
        let mut target = Offscreen::new(1000.0, 700.0, 1.0).expect("an offscreen target");
        let mut app = App {
            view: ReposView {
                state: listed_state(),
                ..ReposView::new()
            },
            config_file: None,
        };
        ctx.frame(&mut target, &mut app);

        let text = text_of(&ctx);
        assert!(
            text.contains("未 clone"),
            "a repository that is not here must say so: {text}"
        );
    }

    /// The panel offers a way out: a button that lists.
    ///
    /// Every state the panel can be in must have a way forward, or the user
    /// is stuck looking at it (R8).
    #[test]
    fn there_is_always_a_way_to_list() {
        let mut ctx = Context::new(Theme::light());
        let mut target = Offscreen::new(1000.0, 700.0, 1.0).expect("an offscreen target");
        let mut app = App {
            view: ReposView::new(),
            config_file: None,
        };
        ctx.frame(&mut target, &mut app);

        let tree = ctx.accessibility();
        assert!(
            tree.nodes
                .iter()
                .map(|(_, node)| node)
                .any(|node| node.role() == Role::Button),
            "the panel must offer a button"
        );
    }
}
