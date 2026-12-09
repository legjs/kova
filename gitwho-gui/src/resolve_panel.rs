//! Resolve panel: type a repository path, see which account owns it and why.
//!
//! All of the decision-making is delegated to the library's
//! [`gitwho::resolve::resolve_repo`]; this module only maps its answer into the
//! four outcomes the panel can show. The mapping is the point: `Resolved`,
//! `Unmatched` and `Default` mean different things about how much the answer
//! can be trusted, so they stay separate all the way to the badge (R8).

use std::path::{Path, PathBuf};

use gpui::{
    div, px, AppContext, Context, Entity, Hsla, IntoElement, ParentElement, Render, Styled, Window,
};
use gpuikit::elements::{button::button, text_field::text_field};
use gpuikit::input::InputState;
use gpuikit::layout::v_stack;

use gitwho::config::Config;
use gitwho::resolve::{resolve_repo, Reason};

/// What the panel holds: the path the user typed and, once they hit Resolve,
/// what came back.
#[derive(Debug, Clone)]
pub struct ResolveState {
    pub input_path: String,
    pub outcome: Option<ResolveOutcome>,
}

/// The four answers the panel can show. `Unmatched` and `Default` are distinct
/// even though both land on the declared default account: the first means a
/// remote was found but nobody claimed it, the second means nothing identified
/// the repository at all. Both are low confidence, but only one says whether a
/// forgotten pattern was the cause (R8).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ResolveOutcome {
    Resolved { account: String, reason: String },
    Unmatched,
    Default { account: String },
    Error(String),
}

/// Resolve `dir` against `config`, mapping the library's answer into a panel
/// outcome.
///
/// A path that is not a directory is refused before the library is consulted:
/// the library treats "not a repo" as ordinary and falls through to the default
/// account, which would present a bogus `Default` for a path that does not
/// exist. That is exactly the wrong-but-quiet answer R8 forbids.
pub fn resolve_dir(config: &Config, dir: &Path) -> ResolveOutcome {
    if dir.as_os_str().to_string_lossy().trim().is_empty() {
        return ResolveOutcome::Error("no path entered".to_string());
    }
    if !dir.is_dir() {
        return ResolveOutcome::Error(format!("{} is not a directory", dir.display()));
    }

    match resolve_repo(config, dir) {
        Ok(resolved) => match resolved.reason {
            Reason::Unmatched => ResolveOutcome::Unmatched,
            Reason::Default => ResolveOutcome::Default {
                account: resolved.account.name.clone(),
            },
            Reason::UrlMatch | Reason::OriginUrl | Reason::PathFallback => {
                ResolveOutcome::Resolved {
                    account: resolved.account.name.clone(),
                    reason: resolved.reason.describe().to_string(),
                }
            }
        },
        // The library's message verbatim: it names accounts and patterns, never
        // a secret (R10).
        Err(error) => ResolveOutcome::Error(error.to_string()),
    }
}

/// The badge colour for each outcome. Four mutually distinct values so the
/// states cannot be mistaken for one another at a glance.
pub fn status_color(outcome: &ResolveOutcome) -> Hsla {
    match outcome {
        ResolveOutcome::Resolved { .. } => gpui::hsla(0.33, 0.65, 0.40, 1.0),
        ResolveOutcome::Unmatched => gpui::hsla(0.08, 0.85, 0.50, 1.0),
        ResolveOutcome::Default { .. } => gpui::hsla(0.55, 0.60, 0.50, 1.0),
        ResolveOutcome::Error(_) => gpui::hsla(0.0, 0.75, 0.50, 1.0),
    }
}

fn status_label(outcome: &ResolveOutcome) -> &'static str {
    match outcome {
        ResolveOutcome::Resolved { .. } => "Resolved",
        ResolveOutcome::Unmatched => "Unmatched",
        ResolveOutcome::Default { .. } => "Default",
        ResolveOutcome::Error(_) => "Error",
    }
}

/// The panel view. The config is loaded from the same `accounts.toml` the CLI
/// and the accounts panel read; a load failure is shown instead of the panel
/// aborting before it can explain itself.
///
/// The config is re-read every time the user hits Resolve, not once at
/// construction. Two panels that disagree about the same file defeat the
/// point of having two panels: an account edited in the Accounts panel has to
/// change what Resolve resolves against, without a restart.
pub struct ResolvePanel {
    state: ResolveState,
    input: Entity<InputState>,
    /// Where the config lives, so it can be re-read at resolve time.
    config_path: Option<PathBuf>,
    /// The error from the last load, if the config could not be read.
    config_error: Option<String>,
}

impl ResolvePanel {
    pub fn new(path: Result<PathBuf, String>, cx: &mut Context<Self>) -> Self {
        let config_path = path.ok();
        let config_error = match config_path.clone() {
            Some(ref config_path) => load_config(Ok(config_path.clone())).err(),
            None => Some("no accounts file to resolve against".to_string()),
        };
        Self {
            state: ResolveState {
                input_path: String::new(),
                outcome: None,
            },
            input: cx.new(InputState::new_singleline),
            config_path,
            config_error,
        }
    }

    /// Resolve the path in the field against the config *as it is now*.
    ///
    /// The config is read here rather than kept from construction, so an
    /// account edited in the Accounts panel is resolved against immediately.
    fn resolve(&mut self, cx: &mut Context<Self>) {
        let path = self.input.read(cx).content().to_string();
        self.state.input_path = path.clone();
        let config = match self.config_path.clone() {
            Some(config_path) => load_config(Ok(config_path)),
            None => Err("no accounts file to resolve against".to_string()),
        };
        self.config_error = config.as_ref().err().cloned();
        self.state.outcome = Some(match &config {
            Ok(config) => resolve_dir(config, Path::new(&path)),
            Err(error) => ResolveOutcome::Error(error.clone()),
        });
        cx.notify();
    }

    fn render_outcome(&self, outcome: &ResolveOutcome) -> impl IntoElement {
        let color = status_color(outcome);
        let mut details = v_stack().gap_1();
        match outcome {
            ResolveOutcome::Resolved { account, reason } => {
                details = details
                    .child(div().child(format!("Account: {account}")))
                    .child(div().child(format!("Why: {reason}")));
            }
            ResolveOutcome::Unmatched => {
                details = details.child(div().child(
                    "A remote was found but no account claims it; using the default is not \
                     evidence (low confidence).",
                ));
            }
            ResolveOutcome::Default { account } => {
                details = details
                    .child(div().child(format!("Account: {account}")))
                    .child(div().child(
                        "Nothing identified this repository; this is the declared default \
                         (low confidence).",
                    ));
            }
            ResolveOutcome::Error(message) => {
                details = details.child(div().child(message.clone()));
            }
        }

        v_stack()
            .gap_2()
            .p_3()
            .child(div().text_color(color).child(status_label(outcome)))
            .child(details)
    }
}

impl Render for ResolvePanel {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let mut root = v_stack().p_4().gap_3().size_full();
        if let Some(error) = &self.config_error {
            root = root.child(div().child(format!("Accounts unavailable: {error}")));
        }
        root = root.child(
            v_stack()
                .gap_2()
                .child(div().text_size(px(18.0)).child("Resolve"))
                .child(div().child("Repository path"))
                .child(text_field(&self.input, cx))
                .child(
                    button("resolve-path", "Resolve")
                        .on_click(cx.listener(|this, _event, _window, cx| this.resolve(cx))),
                ),
        );
        if let Some(outcome) = &self.state.outcome {
            root = root.child(self.render_outcome(outcome));
        }
        root
    }
}

fn load_config(path: Result<PathBuf, String>) -> Result<Config, String> {
    let path = path?;
    let text = std::fs::read_to_string(&path)
        .map_err(|error| format!("cannot read {}: {error}", path.display()))?;
    Config::parse(&text).map_err(|error| error.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    const SAMPLE: &str = r#"
[defaults]
account = "Personal"

[[accounts]]
name = "Personal"
provider = "github"
login = "acme-user"
email = "acme@example.com"
match = ["example.com/acme/**"]
"#;

    /// An empty directory that is not a repo: no `.git`, no remote. Real git,
    /// real remotes, real resolution -- no mocking of the library.
    fn empty_dir() -> tempfile::TempDir {
        tempfile::tempdir().expect("tempdir")
    }

    fn git(dir: &Path, args: &[&str]) {
        let status = std::process::Command::new("git")
            .args(args)
            .current_dir(dir)
            .status()
            .expect("run git");
        assert!(status.success(), "git {args:?} failed in {}", dir.display());
    }

    fn repo_with_origin(dir: &Path, url: &str) {
        git(dir, &["init", "-q", "-b", "main"]);
        git(dir, &["remote", "add", "origin", url]);
    }

    #[test]
    fn a_matching_remote_resolves_to_its_account() {
        let dir = empty_dir();
        repo_with_origin(dir.path(), "https://example.com/acme/repo.git");
        let config = Config::parse(SAMPLE).expect("sample parses");

        assert_eq!(
            resolve_dir(&config, dir.path()),
            ResolveOutcome::Resolved {
                account: "Personal".to_string(),
                reason: Reason::OriginUrl.describe().to_string(),
            }
        );
    }

    #[test]
    fn an_unclaimed_remote_is_unmatched_not_default() {
        // origin exists but the SAMPLE account only claims `example.com/acme/**`,
        // so this third-party clone is found-but-unclaimed: Unmatched, not the
        // declared Default.
        let dir = empty_dir();
        repo_with_origin(dir.path(), "https://example.com/other/repo.git");
        let config = Config::parse(SAMPLE).expect("sample parses");

        assert_eq!(resolve_dir(&config, dir.path()), ResolveOutcome::Unmatched);
    }

    #[test]
    fn an_empty_path_is_an_error() {
        let config = Config::parse(SAMPLE).expect("sample parses");

        assert_eq!(
            resolve_dir(&config, Path::new("")),
            ResolveOutcome::Error("no path entered".to_string())
        );
        assert_eq!(
            resolve_dir(&config, Path::new("   ")),
            ResolveOutcome::Error("no path entered".to_string())
        );
    }

    #[test]
    fn a_dir_with_no_remote_falls_back_to_the_declared_default() {
        // A directory that is not a repo has no origin remote and matches no
        // path rule, so the library returns the declared default with
        // Reason::Default -- not Unmatched, which requires a remote to exist
        // but be unclaimed.
        let dir = empty_dir();
        let config = Config::parse(SAMPLE).expect("sample parses");

        assert_eq!(
            resolve_dir(&config, dir.path()),
            ResolveOutcome::Default {
                account: "Personal".to_string(),
            }
        );
    }

    #[test]
    fn status_colors_are_four_distinct_values() {
        let colors = [
            status_color(&ResolveOutcome::Resolved {
                account: "Personal".to_string(),
                reason: "matched the origin remote".to_string(),
            }),
            status_color(&ResolveOutcome::Unmatched),
            status_color(&ResolveOutcome::Default {
                account: "Personal".to_string(),
            }),
            status_color(&ResolveOutcome::Error("boom".to_string())),
        ];

        for i in 0..colors.len() {
            for j in (i + 1)..colors.len() {
                assert_ne!(colors[i], colors[j], "states {i} and {j} share a color");
            }
        }
    }

    #[test]
    fn a_nonexistent_path_is_an_error() {
        let parent = empty_dir();
        let missing = parent.path().join("does-not-exist");
        let config = Config::parse(SAMPLE).expect("sample parses");

        assert!(
            matches!(resolve_dir(&config, &missing), ResolveOutcome::Error(_)),
            "a path that does not exist must not resolve to a default"
        );
    }

    #[test]
    fn lib_errors_pass_through_verbatim() {
        let dir = empty_dir();
        let config = Config::parse(
            r#"
[defaults]
account = "Nobody"

[[accounts]]
name = "Personal"
provider = "github"
login = "acme-user"
email = "acme@example.com"
match = ["example.com/acme/**"]
"#,
        )
        .expect("config parses; an unknown default is a resolve error, not a parse error");

        match resolve_dir(&config, dir.path()) {
            ResolveOutcome::Error(message) => assert!(
                message.contains("not a declared account"),
                "expected the library's message unchanged, got: {message}"
            ),
            other => panic!("expected Error, got {other:?}"),
        }
    }

    /// The panel must resolve against the config *as it is now*, not the one
    /// it saw when it was built.
    ///
    /// The old code loaded the config once, in the constructor, so an account
    /// edited in the Accounts panel did not change what Resolve resolved
    /// against until the app was restarted: two panels disagreeing about the
    /// same file.
    #[gpui::test]
    async fn the_config_is_read_again_at_resolve_time(cx: &mut gpui::TestAppContext) {
        let dir = tempfile::tempdir().expect("tempdir");
        let config_path = dir.path().join("accounts.toml");
        std::fs::write(&config_path, SAMPLE).expect("write the config");

        let repo = dir.path().join("repo");
        std::fs::create_dir_all(&repo).expect("make the repo dir");
        git(&repo, &["init", "-q", "-b", "main"]);
        git(
            &repo,
            &[
                "remote",
                "add",
                "origin",
                "https://example.com/acme/repo.git",
            ],
        );

        let panel = cx.update(|cx| cx.new(|cx| ResolvePanel::new(Ok(config_path.clone()), cx)));

        // The first resolve sees the config as written.
        cx.update(|cx| {
            panel.update(cx, |panel, cx| {
                panel.input.update(cx, |state, cx| {
                    state.set_content(repo.to_string_lossy().into_owned(), cx)
                });
                panel.resolve(cx);
                assert!(
                    matches!(panel.state.outcome, Some(ResolveOutcome::Resolved { .. })),
                    "the first resolve should have matched: {:?}",
                    panel.state.outcome
                );
            })
        });

        // Now the account's pattern is changed on disk, so the same remote is
        // claimed by nobody.
        let changed = SAMPLE.replace("example.com/acme/**", "git.example.com/other/**");
        std::fs::write(&config_path, changed).expect("rewrite the config");

        cx.update(|cx| {
            panel.update(cx, |panel, cx| {
                panel.resolve(cx);
                assert_eq!(
                    panel.state.outcome,
                    Some(ResolveOutcome::Unmatched),
                    "the panel must resolve against the config as it is now"
                );
            })
        });
    }
}
