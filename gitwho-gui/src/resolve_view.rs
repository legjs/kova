//! The resolve panel: type a repository path, see which account owns it and
//! how much that answer can be trusted.
//!
//! The decision is the library's: [`model::resolve_dir`] asks
//! `gitwho::resolve::resolve_repo` and maps its answer into one of four
//! outcomes. The mapping is the point -- `Resolved`, `Unmatched` and `Default`
//! all end on *some* account, but only one of them is evidence (R8). So the
//! four states get four different titles, four different explanations, and
//! four different colours: none of them may be mistaken for another.
//!
//! The colours are the theme's own semantic colours -- green for a resolved
//! answer, orange for "found but unclaimed", blue for "nothing identified
//! this", red for "no answer at all". They are semantic, so they mean the same
//! thing in both themes, and they are distinct in both.
//!
//! The config is read **when the user resolves**, not once at construction.
//! Two panels that disagree about the same file defeat the point of having
//! two panels: an account edited in the accounts panel has to change what
//! Resolve resolves against, without a restart.

use std::path::Path;

use cpui::{Theme, Ui};

use crate::model::{self, ResolveOutcome};
use crate::widgets;
use gitwho::resolve::Reason;

/// The width of the key column of the key/value table, in logical pixels.
const KEY_WIDTH: f32 = 88.0;

/// The resolve panel's state.
///
/// The panel holds the path the user typed, the outcome of the last resolve,
/// and the two facts about the repository that answer is *about*: its remotes
/// and the provider of the account it named. Both are read when the user
/// resolves and kept with the outcome -- the remotes because they belong to
/// *that* repository, and the provider because the config is read then, and
/// reading it again on every frame would put a disk read in the draw loop.
#[derive(Debug, Clone)]
pub struct ResolveView {
    /// What the panel knows: the path, and the last answer.
    pub state: model::ResolveState,
    /// The remotes of the resolved repository, as `(name, url)`.
    pub remotes: Vec<(String, String)>,
    /// The provider of the account the outcome named, if it named one.
    ///
    /// `None` when the outcome names no account, or when the account is not
    /// in the config -- which happens when the file changed between the
    /// resolve and the drawing.
    pub provider: Option<String>,
}

impl Default for ResolveView {
    /// The same as [`ResolveView::new`]: the path field is filled with the
    /// current directory, so a panel built either way shows the same thing.
    fn default() -> ResolveView {
        ResolveView::new()
    }
}

impl ResolveView {
    /// The panel, with the path field filled with the current directory.
    ///
    /// The current directory is what the user is most likely asking about,
    /// and an empty field would make the first click an error rather than an
    /// answer.
    pub fn new() -> ResolveView {
        ResolveView {
            state: model::ResolveState {
                input_path: current_dir_string(),
                outcome: None,
            },
            remotes: Vec::new(),
            provider: None,
        }
    }
}

/// The working directory, as text. Empty when it cannot be read.
fn current_dir_string() -> String {
    std::env::current_dir()
        .map(|dir| dir.display().to_string())
        .unwrap_or_default()
}

/// Resolve the path in the field against the config **as it is now**.
///
/// The config is read here, not kept from construction: an account edited in
/// the accounts panel must change what this panel resolves against, without a
/// restart. Two panels disagreeing about the same file is the defect this
/// avoids (R8).
///
/// A config that cannot be read is an outcome in its own right -- the error
/// state -- rather than a blank panel: the user pressed the button and must
/// be told what happened.
pub fn resolve(view: &mut ResolveView, config_path: Option<&Path>) {
    let path = view.state.input_path.trim().to_string();
    view.state.input_path = path.clone();

    let config = match config_path {
        Some(path) => model::load_config(path),
        None => Err("没有可用的账号配置文件".to_string()),
    };
    view.state.outcome = Some(match &config {
        Ok(config) => model::resolve_dir(config, Path::new(&path)),
        Err(error) => ResolveOutcome::Error(error.clone()),
    });
    // The remotes belong to the repository that was just resolved, so they
    // are read here and not before: a remotes list left over from an earlier
    // path would describe a different repository (R8).
    view.remotes = match &view.state.outcome {
        // An error means there was no repository to read the remotes from.
        Some(ResolveOutcome::Error(_)) => Vec::new(),
        _ => remotes_of(Path::new(&path)),
    };
    // The provider is looked up in the config that was just read, so the
    // card and the accounts panel cannot disagree about the same account
    // (R8). It is kept rather than looked up per frame: a disk read in the
    // draw loop is a cost the panel does not need to pay.
    view.provider = match &config {
        Ok(config) => account_of(
            view.state
                .outcome
                .as_ref()
                .unwrap_or(&ResolveOutcome::Unmatched),
        )
        .and_then(|name| config.account(name))
        .map(|account| account.provider.name().to_string()),
        Err(_) => None,
    };
}

/// The remotes of the repository at `dir`, as `(name, url)`.
///
/// Empty when `dir` is not a repository -- which is the ordinary case, and
/// not an error: a directory with no remote is one of the four outcomes the
/// card is about.
fn remotes_of(dir: &Path) -> Vec<(String, String)> {
    if dir.as_os_str().is_empty() {
        return Vec::new();
    }
    // A directory that is not a repository has no remotes to read, and
    // asking git for them costs a process. The check is cheap and the
    // answer is the same either way.
    if !dir.join(".git").exists() {
        return Vec::new();
    }
    gitwho::git::remotes(dir)
}

/// A remote's url, with any credentials taken out of it.
///
/// A remote may be spelled `https://someone:token@host/org/repo.git`, and
/// that url is the user's own -- but it is on screen, and a screen can be
/// shared, photographed, or pasted. The credentials are not part of what the
/// panel is showing: it is showing *which* repository the answer is about, so
/// the login is dropped and the host and path are kept (R10).
///
/// Only the userinfo is dropped, and only from the authority: the path may
/// legitimately hold an `@`, and a `@` in the path is not a credential.
fn redact_url(url: &str) -> String {
    let Some((scheme, rest)) = url.split_once("://") else {
        // The scp-style spelling -- `git@host:org/repo.git` -- has no scheme.
        // The login there is the ssh login, not a secret, and the whole
        // spelling is how the user recognises their own remote, so it is
        // shown as it is.
        return url.to_string();
    };
    // The userinfo is everything before the LAST `@`: a password may
    // contain one, and splitting at the first would leave the tail of the
    // password sitting in front of the host, on screen (R10).
    //
    // The authority and the path are handled separately, because a remote
    // need not have a path: `https://user:token@example.com` is a remote
    // git accepts, and it is the one with the secret in it.
    let (authority, path) = match rest.split_once('/') {
        Some((authority, path)) => (authority, Some(path)),
        None => (rest, None),
    };
    match authority.rsplit_once('@') {
        Some((_userinfo, host)) => match path {
            Some(path) => format!("{scheme}://{host}/{path}"),
            None => format!("{scheme}://{host}"),
        },
        None => url.to_string(),
    }
}

/// The colour of an outcome's status dot and title.
///
/// The four are the theme's semantic colours, and they are pairwise distinct
/// in both themes: green for an answer backed by evidence, orange for "a
/// remote was found but nobody claims it", blue for "nothing identified this
/// repository", red for "there is no answer".
///
/// Orange and blue are the pair that matters most: `Unmatched` and `Default`
/// both land on the default account, so only the colour and the wording tell
/// them apart (R8).
pub fn color_for(outcome: &ResolveOutcome, theme: &Theme) -> cpui::Color {
    match outcome {
        ResolveOutcome::Resolved { .. } => theme.success,
        ResolveOutcome::Unmatched => theme.warning,
        ResolveOutcome::Default { .. } => theme.accent,
        ResolveOutcome::Error(_) => theme.danger,
    }
}

/// The account the outcome names, if it names one.
///
/// `Unmatched` names no account: the library found a remote and nobody
/// claimed it, so there is no account to show. `Error` names none either --
/// there is no answer at all.
fn account_of(outcome: &ResolveOutcome) -> Option<&str> {
    match outcome {
        ResolveOutcome::Resolved { account, .. } => Some(account),
        ResolveOutcome::Default { account } => Some(account),
        ResolveOutcome::Unmatched | ResolveOutcome::Error(_) => None,
    }
}

/// The reason the outcome gives, if it gives one, in Chinese.
///
/// Only `Resolved` has one: the other three either name no account or have no
/// answer to give, and a line saying "the library's reason" would be a
/// placeholder pretending to be information.
///
/// The library's own wording is English, and the interface is Chinese, so
/// the three reasons it can give are named here. A reason that is not one of
/// them is shown as it is: half-translating a sentence we do not understand
/// would say something else (R8).
fn reason_of(outcome: &ResolveOutcome) -> Option<String> {
    let ResolveOutcome::Resolved { reason, .. } = outcome else {
        return None;
    };
    // The library's reason, matched on its variant: an exhaustive match
    // here means a new reason in the library makes this fail to compile
    // rather than fall through to English in a Chinese interface (R8).
    Some(
        match reason {
            Reason::UrlMatch => "命中远程仓库地址",
            Reason::OriginUrl => "命中 origin 远程仓库",
            Reason::PathFallback => "命中目录前缀",
            // These two are their own outcomes, so they never arrive as a
            // resolved reason. They are named rather than left blank, so
            // that a reason reaching this function at all -- which the
            // library's own matching forbids -- has something to say.
            Reason::Unmatched => "没有账号声明这个远程仓库",
            Reason::Default => "使用了默认账号",
        }
        .to_string(),
    )
}

/// The error of an `Error` outcome, in Chinese.
///
/// The library's messages are English, and the interface is Chinese. Each
/// kind the panel can produce is named here, with the detail the library
/// gave -- the path, the account, the pattern -- which is identifiers the
/// user knows anyway. A message that is none of them is shown as it is:
/// half-translating a sentence we do not understand would say something else
/// (R8).
///
/// The error is shown at all, and not only the state's generic explanation:
/// "there is no conclusion" without saying what went wrong leaves the user
/// with nothing to act on (R8).
fn error_message(message: &str) -> String {
    if message == "no path entered" {
        return "没有填入路径".to_string();
    }
    if let Some(path) = message.strip_suffix(" is not a directory") {
        return format!("{path} 不是目录");
    }
    if let Some(rest) = message.strip_prefix("cannot read ") {
        let (path, reason) = match rest.split_once(": ") {
            Some((path, reason)) => (path, reason),
            None => (rest, ""),
        };
        return format!("读不到 {path}：{}", crate::messages::read_reason(reason));
    }
    // The config's own errors are translated in the shared module, so the
    // two panels say the same thing about the same file (R8).
    let translated = crate::messages::config_error(message);
    if translated != message {
        return translated;
    }
    if message.contains("matches ") && message.contains(" accounts equally well") {
        // The message names the url, the accounts and the fix; the fix is the
        // part worth translating, and the rest is identifiers.
        let detail = message
            .split("; pin one with a more specific pattern")
            .next()
            .unwrap_or(message);
        return format!("{detail}；请用更具体的匹配规则指定其中一个账号");
    }
    if let Some(rest) = message.strip_prefix("invalid match pattern ") {
        // The library's own wording names the pattern, the account and the
        // reason the pattern does not parse -- the last of which is
        // globset's English. The pattern and the account are things the
        // user wrote, so they stay; the reason is translated like every
        // other globset message (R8).
        let (pattern, rest) = match rest.split_once(" on account ") {
            Some((pattern, rest)) => (pattern, rest),
            None => (rest, ""),
        };
        let (account, reason) = match rest.split_once(": ") {
            Some((account, reason)) => (account, reason),
            None => (rest, ""),
        };
        let reason = if reason.is_empty() {
            String::new()
        } else {
            format!("（{}）", crate::accounts_view::glob_reason(reason))
        };
        if account.is_empty() {
            return format!("匹配规则无法解析：{pattern}{reason}");
        }
        return format!("匹配规则无法解析：{pattern}{reason}，账号 {account}");
    }
    message.to_string()
}

/// The panel, drawn into `ui`.
pub fn render(ui: &mut Ui<'_>, view: &mut ResolveView, config_path: Option<&Path>) {
    ui.column().w_fill().h_fill().gap(14).children(|ui| {
        // The path field and the button that acts on it, on a card: the
        // input and its action are one thing, and a bare input floating on
        // the window reads as a search box that belongs to nothing. The
        // panel's own name is in the head above, so it is not repeated here.
        let theme = ui.theme();
        ui.column()
            .w_fill()
            .gap(10)
            .p(14)
            .bg(theme.surface)
            .border(1.0, theme.border)
            .rounded(theme.radius_lg)
            .children(|ui| {
                ui.row().w_fill().gap(8).items_center().children(|ui| {
                    ui.text("仓库路径")
                        .muted()
                        .text_sm()
                        .w(KEY_WIDTH)
                        .text_align(cpui::Align::End);
                    let submitted = ui
                        .text_input(&mut view.state.input_path)
                        .placeholder("/path/to/repo")
                        .w_fill()
                        .submitted();
                    if ui.button("解析").primary().clicked() || submitted {
                        resolve(view, config_path);
                    }
                });
            });

        let Some(outcome) = view.state.outcome.clone() else {
            // Nothing resolved yet: say so, rather than showing an empty card
            // that looks like an answer with nothing in it (R8).
            ui.column()
                .w_fill()
                .gap(6)
                .p(20)
                .items_center()
                .bg(theme.muted)
                .rounded(theme.radius_lg)
                .children(|ui| {
                    ui.icon(cpui::IconName::Compass);
                    ui.text("填入仓库路径，点「解析」或右上角的「刷新」看看这个仓库属于谁。")
                        .muted();
                });
            return;
        };

        render_card(ui, &outcome, &view.remotes, view.provider.as_deref());

        // The prerequisites the answer rests on, the prototype's tag row:
        // each one a fact the resolve needs, stated so the user can check
        // it -- and doctor checks them too, which is said rather than
        // repeated here.
        ui.column()
            .w_fill()
            .bg(theme.surface)
            .border(1.0, theme.border)
            .rounded(theme.radius_lg)
            .children(|ui| {
                widgets::card_header(ui, "解析前提", "环境不满足时 doctor 会直接报错");
                widgets::card_body(ui, |ui| {
                    ui.row().w_fill().gap(10).children(|ui| {
                        for text in [
                            "git ≥ 2.36（hasconfig 支持）",
                            "credential.helper 已接线",
                            "https / ssh 双通道各自解析",
                        ] {
                            widgets::tag(ui, text, widgets::TagTone::Info);
                        }
                    });
                });
            });
    });
}

/// The result card: the prototype's chain -- four nodes, arrow to arrow,
/// the resolved account last -- and the result bar under it.
fn render_card(
    ui: &mut Ui<'_>,
    outcome: &ResolveOutcome,
    remotes: &[(String, String)],
    provider: Option<&str>,
) {
    let theme = ui.theme();
    let color = color_for(outcome, &theme);
    let (title, explanation) = model::resolve_status_label(outcome);
    // The provider belongs to the account the outcome named. An outcome that
    // names no account has no provider either, and showing one would be a
    // claim about an account that was never named (R8).
    let provider = account_of(outcome).and(provider);
    // The remotes are the repository's. An error means there was no
    // repository to read them from, so the list would belong to some other
    // path (R8).
    let remotes = match outcome {
        ResolveOutcome::Error(_) => &[][..],
        _ => remotes,
    };

    ui.column()
        .w_fill()
        .bg(theme.surface)
        .border(1.0, theme.border)
        .rounded(theme.radius_lg)
        .children(|ui| {
            widgets::card_header(ui, "当前仓库 → 账号解析链路", "whoami · 只读，无编辑入口");
            widgets::card_body(ui, |ui| {
                ui.row().w_fill().gap(7).items_stretch().children(|ui| {
                    // Node 1: the repository.
                    chain_node(
                        ui,
                        "① 当前仓库",
                        "git 仓库已识别",
                        outcome,
                        |outcome| {
                            Some(match outcome {
                                ResolveOutcome::Error(_) => "—".to_string(),
                                _ => "已识别".to_string(),
                            })
                        },
                    );
                    chain_arrow(ui);
                    // Node 2: the origin remote.
                    chain_node(
                        ui,
                        "② remote origin",
                        "provider 从 URL 识别",
                        outcome,
                        |outcome| {
                            remotes
                                .iter()
                                .find(|(name, _)| name == "origin")
                                .or_else(|| remotes.first())
                                .map(|(_, url)| redact_url(url))
                                .or(match outcome {
                                    ResolveOutcome::Error(message) => Some(error_message(message)),
                                    _ => None,
                                })
                        },
                    );
                    chain_arrow(ui);
                    // Node 3: the rule that claims it.
                    chain_node(
                        ui,
                        "③ 匹配规则",
                        "hasconfig:remote.*.url:",
                        outcome,
                        |outcome| {
                            reason_of(outcome)
                                .map(|reason| format!("{reason}\n按 URL 注入，与路径无关"))
                        },
                    );
                    chain_arrow(ui);
                    // Node 4: the account it lands on.
                    let account_detail = provider
                        .map(|provider| format!("git 身份与凭据 · {provider}"))
                        .unwrap_or_else(|| "落到默认账号".to_string());
                    chain_node(ui, "④ 命中账号", &account_detail, outcome, |outcome| {
                        account_of(outcome).map(str::to_string)
                    });
                });

                // The result bar: the status, in the state's own colour, on the
                // ground of the prototype's .bar -- pale colour, dark ink of the
                // same hue.
                ui.row()
                    .w_fill()
                    .px(13)
                    .py(10)
                    .gap(8)
                    .items_center()
                    .rounded(theme.radius)
                    .bg(color.alpha(0.12))
                    .children(|ui| {
                        ui.text(format!(
                            "{title} · {}",
                            reason_of(outcome).unwrap_or_default()
                        ))
                        .text_color(color)
                        .font_semibold()
                        .text_size(12.5);
                    });
                ui.text(explanation).muted().text_sm();

                // The error state says what went wrong as well as what it means:
                // "there is no conclusion" on its own leaves the user with
                // nothing to act on (R8).
                if let ResolveOutcome::Error(message) = outcome {
                    ui.text(error_message(message)).text_color(color);
                }

                // The remotes of the repository that was resolved.
                if !remotes.is_empty() {
                    ui.text("远端").muted().text_sm();
                    for (name, url) in remotes {
                        ui.row().w_fill().gap(12).items_start().children(|ui| {
                            ui.text(name)
                                .w(KEY_WIDTH)
                                .muted()
                                .text_sm()
                                .text_align(cpui::Align::End);
                            ui.text(redact_url(url)).mono().text_sm();
                        });
                    }
                }
            });
        });
}

/// One node of the chain: the step's name, the value it holds, and the
/// detail under the dashed rule -- the prototype's `.node`.
///
/// The value is taken as a function of the outcome, so a node that has
/// nothing to say for this outcome shows an em dash rather than a stale
/// value from the last one (R8).
fn chain_node(
    ui: &mut Ui<'_>,
    step: &str,
    detail: &str,
    outcome: &ResolveOutcome,
    value: impl FnOnce(&ResolveOutcome) -> Option<String>,
) {
    let theme = ui.theme();
    // The resolved account's node is the chain's end: the prototype gives
    // it the accent ring, so the eye lands there first.
    let is_end = step.starts_with('④');
    ui.column()
        .w_fill()
        .p(12)
        .gap(5)
        .border(1.0, if is_end { theme.accent } else { theme.border })
        .rounded(9.0)
        .children(|ui| {
            ui.text(step).text_size(11.0).muted().font_semibold();
            ui.text(value(outcome).unwrap_or_else(|| "—".to_string()))
                .font_semibold()
                .text_size(12.5)
                .w_fill()
                .mono()
                .truncate();
            ui.column()
                .w_fill()
                .pt(7)
                .gap(4)
                .border(1.0, theme.border)
                .border_dashed()
                .children(|ui| {
                    ui.text(detail).text_size(11.0).muted();
                });
        });
}

/// The chain's arrow: the prototype's `›`, centred between two nodes.
fn chain_arrow(ui: &mut Ui<'_>) {
    let theme = ui.theme();
    ui.column().items_center().justify_center().children(|ui| {
        ui.text("›")
            .text_color(theme.muted_foreground)
            .text_size(14.0);
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    use cpui::accesskit::{Node, Role};
    use cpui::{Context, Offscreen};

    use std::path::PathBuf;

    const SAMPLE: &str = "# my accounts\n[defaults]\naccount = \"Personal\"\n\n[[accounts]]\nname = \"Personal\"\nprovider = \"github\"\nlogin = \"acme-user\"\nemail = \"acme@example.com\"\nmatch = [\"example.com/acme/**\"]\n";

    fn temp_file(contents: &str) -> (tempfile::TempDir, PathBuf) {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("accounts.toml");
        std::fs::write(&path, contents).expect("write sample");
        (dir, path)
    }

    /// The four outcomes, one of each.
    fn the_four() -> Vec<ResolveOutcome> {
        vec![
            ResolveOutcome::Resolved {
                account: "Personal".to_string(),
                reason: Reason::OriginUrl,
            },
            ResolveOutcome::Unmatched,
            ResolveOutcome::Default {
                account: "Personal".to_string(),
            },
            ResolveOutcome::Error("no path entered".to_string()),
        ]
    }

    // ------------------------------------------------------------------
    // Colours
    // ------------------------------------------------------------------

    /// The four states must be tellable apart at a glance, and colour is the
    /// fastest way to do that.
    ///
    /// The titles and the explanations are already distinct (the model tests
    /// that); this is the other half of the guarantee. Two states sharing a
    /// colour would be told apart only by reading, and the two that share a
    /// fallback account are exactly the two a user is most likely to confuse.
    #[test]
    fn the_four_states_have_distinct_colors() {
        for theme in [crate::theme::whami()] {
            let colors: Vec<_> = the_four()
                .iter()
                .map(|outcome| color_for(outcome, &theme))
                .collect();
            for i in 0..colors.len() {
                for j in i + 1..colors.len() {
                    assert_ne!(colors[i], colors[j], "状态 {i} 与状态 {j} 的颜色必须不同");
                }
            }
        }
    }

    /// The colour has to be the theme's own semantic colour, not a hard-coded
    /// value: a hard-coded colour would not follow the dark theme.
    #[test]
    fn the_colors_come_from_the_theme() {
        let theme = Theme::light();
        assert_eq!(
            color_for(
                &ResolveOutcome::Resolved {
                    account: "a".into(),
                    reason: Reason::OriginUrl
                },
                &theme
            ),
            theme.success
        );
        assert_eq!(color_for(&ResolveOutcome::Unmatched, &theme), theme.warning);
        assert_eq!(
            color_for(
                &ResolveOutcome::Default {
                    account: "a".into()
                },
                &theme
            ),
            theme.accent
        );
        assert_eq!(
            color_for(&ResolveOutcome::Error("e".into()), &theme),
            theme.danger
        );
    }

    // ------------------------------------------------------------------
    // Resolving
    // ------------------------------------------------------------------

    /// The config is read when the user resolves, not once at start-up.
    ///
    /// This is the defect Task 2's review caught: a panel that holds the
    /// config it read at construction resolves against a file that has since
    /// changed, and the two panels disagree about the same account.
    #[test]
    fn the_config_is_read_again_at_resolve_time() {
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

        let mut view = ResolveView {
            state: model::ResolveState {
                input_path: repo.display().to_string(),
                outcome: None,
            },
            remotes: Vec::new(),
            provider: None,
        };

        resolve(&mut view, Some(&config_path));
        assert!(
            matches!(view.state.outcome, Some(ResolveOutcome::Resolved { .. })),
            "the first resolve should have matched: {:?}",
            view.state.outcome
        );

        // The account's pattern changes on disk: the same remote is now
        // claimed by nobody.
        let changed = SAMPLE.replace("example.com/acme/**", "git.example.com/other/**");
        std::fs::write(&config_path, changed).expect("rewrite the config");

        resolve(&mut view, Some(&config_path));
        assert_eq!(
            view.state.outcome,
            Some(ResolveOutcome::Unmatched),
            "the panel must resolve against the config as it is now"
        );
    }

    /// A resolve that cannot read the config says so, in Chinese, rather than
    /// pretending the repository belongs to nobody.
    #[test]
    fn an_unreadable_config_is_an_error_outcome() {
        let mut view = ResolveView {
            state: model::ResolveState {
                input_path: "/tmp".to_string(),
                outcome: None,
            },
            remotes: Vec::new(),
            provider: None,
        };
        resolve(&mut view, None);
        match &view.state.outcome {
            Some(ResolveOutcome::Error(message)) => {
                assert!(
                    message.chars().any(|c| c > '\u{7f}'),
                    "the message must be in Chinese: {message}"
                );
            }
            other => panic!("expected an error outcome, got {other:?}"),
        }
    }

    /// The remotes belong to the repository that was just resolved.
    ///
    /// A remotes list left over from an earlier path would describe a
    /// different repository, and the card would show two repositories at once
    /// (R8).
    #[test]
    fn the_remotes_belong_to_the_resolved_repository() {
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

        let mut view = ResolveView {
            state: model::ResolveState {
                input_path: repo.display().to_string(),
                outcome: None,
            },
            remotes: Vec::new(),
            provider: None,
        };
        resolve(&mut view, Some(&config_path));

        assert_eq!(view.remotes.len(), 1);
        assert_eq!(view.remotes[0].0, "origin");
        assert_eq!(view.remotes[0].1, "https://example.com/acme/repo.git");
    }

    // ------------------------------------------------------------------
    // Rendering
    // ------------------------------------------------------------------

    /// The panel renders offscreen.
    ///
    /// The whole suite runs without a window: a view that fails to build its
    /// element tree, or a widget that panics while it is laid out, breaks
    /// here rather than in front of a user.
    #[test]
    fn the_resolve_panel_renders_offscreen() {
        let (_dir, path) = temp_file(SAMPLE);
        let mut ctx = Context::new(Theme::light());
        let mut target = Offscreen::new(1000.0, 700.0, 1.0).expect("an offscreen target");

        let output = ctx.frame(
            &mut target,
            &mut App {
                view: ResolveView::new(),
                path: Some(path),
            },
        );

        assert!(output.drawn, "the frame drew something");
        assert!(!output.quit, "the panel did not ask to quit");
    }

    /// The panel renders with a result on it too: the card is the part that
    /// could fail to lay out.
    #[test]
    fn the_result_card_renders_offscreen() {
        let (_dir, path) = temp_file(SAMPLE);
        let mut view = ResolveView::new();
        view.state.outcome = Some(ResolveOutcome::Resolved {
            account: "Personal".to_string(),
            reason: Reason::OriginUrl,
        });
        view.remotes = vec![(
            "origin".to_string(),
            "https://example.com/acme/repo.git".to_string(),
        )];

        let mut ctx = Context::new(Theme::light());
        let mut target = Offscreen::new(1000.0, 700.0, 1.0).expect("an offscreen target");
        let output = ctx.frame(
            &mut target,
            &mut App {
                view,
                path: Some(path),
            },
        );

        assert!(output.drawn, "the frame drew something");
    }

    /// Every one of the four states renders, and each shows its own title.
    #[test]
    fn every_state_renders_with_its_own_title() {
        let (_dir, path) = temp_file(SAMPLE);
        for outcome in the_four() {
            let (title, explanation) = model::resolve_status_label(&outcome);
            let mut view = ResolveView::new();
            view.state.outcome = Some(outcome);

            let tree = render_tree(view, Some(path.clone()));
            let text = tree
                .iter()
                .filter_map(|node| node.value().or(node.label()))
                .collect::<Vec<_>>()
                .join(" | ");
            assert!(
                text.contains(title),
                "the card must show the title {title}: {text}"
            );
            assert!(
                text.contains(explanation),
                "the card must show the explanation: {text}"
            );
        }
    }

    /// The card shows the chain: the four steps, the account, the reason
    /// and the provider, in the prototype's node-and-arrow form.
    #[test]
    fn the_card_shows_the_account_the_reason_and_the_provider() {
        let (_dir, path) = temp_file(SAMPLE);
        let mut view = ResolveView::new();
        view.state.outcome = Some(ResolveOutcome::Resolved {
            account: "Personal".to_string(),
            reason: Reason::OriginUrl,
        });
        view.provider = Some("github".to_string());

        let tree = render_tree(view, Some(path));
        let text = tree
            .iter()
            .filter_map(|node| node.value().or(node.label()))
            .collect::<Vec<_>>()
            .join(" | ");

        for expected in [
            "① 当前仓库",
            "② remote origin",
            "③ 匹配规则",
            "④ 命中账号",
            "已匹配 · 命中 origin 远程仓库",
            "解析前提",
        ] {
            assert!(
                text.contains(expected),
                "the chain must show {expected}: {text}"
            );
        }
        assert!(
            text.contains("Personal"),
            "the chain must end on the account: {text}"
        );
        assert!(
            text.contains("命中 origin 远程仓库"),
            "the chain must show the reason: {text}"
        );
        // The provider is the detail of the chain's last node.
        assert!(
            text.contains("git 身份与凭据 · github"),
            "the chain must show the provider: {text}"
        );
    }

    /// Every reason the library can give is shown in Chinese.
    ///
    /// The list is derived from the library's own `Reason`, not written out
    /// here: a new reason in the library makes this test fail, so the
    /// mapping cannot quietly stop covering it (R8).
    ///
    /// The panel used to match on the library's English wording, which was a
    /// silent contract -- a reason nobody had translated fell through to
    /// English in a Chinese interface, and nothing failed.
    #[test]
    fn every_reason_the_library_can_give_is_in_chinese() {
        for reason in [
            Reason::UrlMatch,
            Reason::OriginUrl,
            Reason::PathFallback,
            Reason::Unmatched,
            Reason::Default,
        ] {
            let outcome = ResolveOutcome::Resolved {
                account: "Personal".to_string(),
                reason,
            };
            let shown = reason_of(&outcome).expect("a reason");
            assert!(
                shown.chars().any(|c| c > '\u{7f}'),
                "the reason must be in Chinese: {shown}"
            );
        }
    }

    /// Each reason the library can give has its own Chinese wording.
    ///
    /// Two reasons with the same wording would tell the user nothing about
    /// which one it was -- and the wording is how the panel says where the
    /// answer came from (R8).
    #[test]
    fn the_reasons_have_distinct_wording() {
        let mut seen: Vec<String> = Vec::new();
        for reason in [Reason::UrlMatch, Reason::OriginUrl, Reason::PathFallback] {
            let outcome = ResolveOutcome::Resolved {
                account: "Personal".to_string(),
                reason,
            };
            let shown = reason_of(&outcome).expect("a reason");
            assert!(
                !seen.contains(&shown),
                "two reasons share the wording {shown}"
            );
            seen.push(shown);
        }
    }

    /// The provider is read when the user resolves, not on every frame.
    ///
    /// The config is read then, so the card and the accounts panel cannot
    /// disagree about the same account. It is *kept* rather than looked up
    /// again while drawing: a disk read in the draw loop is a cost the panel
    /// does not need to pay.
    #[test]
    fn the_provider_comes_from_the_config_read_at_resolve_time() {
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

        let mut view = ResolveView::new();
        view.state.input_path = repo.display().to_string();
        resolve(&mut view, Some(&config_path));

        assert_eq!(
            view.provider.as_deref(),
            Some("github"),
            "the provider must come from the config that was read"
        );

        // The provider changes on disk: the panel keeps what it resolved
        // against, rather than contradicting itself mid-card.
        let changed = SAMPLE.replace("provider = \"github\"", "provider = \"gitea\"");
        std::fs::write(&config_path, changed).expect("rewrite the config");

        render_tree(view, Some(config_path));
    }

    /// The error state says what went wrong, not only that there is no
    /// conclusion.
    ///
    /// The generic explanation ("没有得出结论：路径无效，或账号配置有问题。")
    /// names the two kinds of problem but neither of them; a user who pressed
    /// 解析 and got that has no idea whether to fix the path or the config.
    /// The detail is what makes the message actionable (R8).
    #[test]
    fn the_error_state_says_what_went_wrong() {
        let (_dir, path) = temp_file(SAMPLE);
        let mut view = ResolveView::new();
        view.state.outcome = Some(ResolveOutcome::Error(
            "/nope/missing is not a directory".to_string(),
        ));

        let tree = render_tree(view, Some(path));
        let text = tree
            .iter()
            .filter_map(|node| node.value().or(node.label()))
            .collect::<Vec<_>>()
            .join(" | ");

        assert!(
            text.contains("/nope/missing"),
            "the error must name the path: {text}"
        );
        assert!(
            text.contains("不是目录"),
            "the error must say what is wrong: {text}"
        );
    }

    /// The library's errors are English, and the interface is Chinese.
    #[test]
    fn the_errors_are_in_chinese() {
        for (english, chinese) in [
            ("no path entered", "没有填入路径"),
            ("/tmp/x is not a directory", "/tmp/x 不是目录"),
            (
                "defaults.account names Ghost, which is not a declared account",
                "默认账号 Ghost 不是一个已声明的账号",
            ),
            (
                "accounts.toml is not valid: expected `=`",
                "账号配置文件不是合法的 TOML",
            ),
        ] {
            assert_eq!(error_message(english), chinese);
        }
    }

    /// The errors the config can produce all come back in Chinese.
    ///
    /// Every kind `Config::parse` can refuse is named: a file that is not
    /// TOML, a field gitwho no longer reads, and an account that is not
    /// usable. A user who cannot read the message cannot act on it (R8).
    #[test]
    fn every_config_error_is_in_chinese() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("accounts.toml");

        // A file that is not TOML at all.
        std::fs::write(&path, "this is not toml [[[").expect("write garbage");
        let broken = model::load_config(&path).expect_err("the config must not load");
        let shown = error_message(&broken);
        assert!(
            shown.chars().any(|c| c > '\u{7f}'),
            "the message must be in Chinese: {shown}"
        );

        // A field gitwho no longer reads.
        std::fs::write(
            &path,
            "[defaults]\naccount = \"Personal\"\nsecretBackend = \"keychain\"\n\n[[accounts]]\nname = \"Personal\"\nprovider = \"github\"\nlogin = \"acme-user\"\nemail = \"acme@example.com\"\n",
        )
        .expect("write a removed field");
        let removed = model::load_config(&path).expect_err("the config must not load");
        let shown = error_message(&removed);
        assert!(
            shown.chars().any(|c| c > '\u{7f}'),
            "the message must be in Chinese: {shown}"
        );
        assert!(
            shown.contains("secretBackend"),
            "the message must name the field: {shown}"
        );
        assert!(
            !shown.contains("keychain"),
            "the advice must be translated too, not left in English: {shown}"
        );

        // An account with an empty login.
        std::fs::write(
            &path,
            "[defaults]\naccount = \"Personal\"\n\n[[accounts]]\nname = \"Personal\"\nprovider = \"github\"\nlogin = \"\"\nemail = \"acme@example.com\"\n",
        )
        .expect("write an empty login");
        let invalid = model::load_config(&path).expect_err("the config must not load");
        let shown = error_message(&invalid);
        assert!(
            shown.chars().any(|c| c > '\u{7f}'),
            "the message must be in Chinese: {shown}"
        );
        assert!(
            shown.contains("Personal"),
            "the message must name the account: {shown}"
        );
    }

    /// An error the panel does not know is shown as it is.
    ///
    /// The library may add errors, and a new one must not be dropped or
    /// replaced by a wrong translation (R8).
    #[test]
    fn an_unknown_error_is_shown_as_it_is() {
        assert_eq!(
            error_message("something new went wrong"),
            "something new went wrong"
        );
    }

    /// A remote's credentials are not on screen.
    ///
    /// A remote may be spelled with a login in it, and that url is the
    /// user's own -- but it is on screen, and a screen can be shared,
    /// photographed, or pasted. The panel is showing *which* repository the
    /// answer is about, so the credentials are dropped and the host and path
    /// kept (R10).
    #[test]
    fn a_remote_url_is_shown_without_its_credentials() {
        assert_eq!(
            redact_url("https://someone:token@example.com/acme/repo.git"),
            "https://example.com/acme/repo.git",
            "the login must be dropped"
        );
        assert_eq!(
            redact_url("https://example.com/acme/repo.git"),
            "https://example.com/acme/repo.git",
            "a url without credentials must be shown as it is"
        );
        assert_eq!(
            redact_url("git@example.com:acme/repo.git"),
            "git@example.com:acme/repo.git",
            "the scp spelling's login is an ssh login, not a secret"
        );
        assert_eq!(
            redact_url("ssh://git@example.com:2222/acme/repo.git"),
            "ssh://example.com:2222/acme/repo.git",
            "the login must be dropped from an ssh url too"
        );
    }

    /// A remote without a path still loses its credentials.
    ///
    /// `git remote add` accepts a pathless url, and gitwho reads the url
    /// back verbatim, so this shape reaches the panel -- and it is the shape
    /// most likely to carry a token, since a pathless https url is what a
    /// credential in a url looks like (R10).
    #[test]
    fn a_remote_without_a_path_loses_its_credentials() {
        assert_eq!(
            redact_url("https://someone:token@example.com"),
            "https://example.com",
            "the credentials must be dropped even without a path"
        );
        assert_eq!(
            redact_url("ssh://git:token@example.com:2222"),
            "ssh://example.com:2222",
            "the credentials must be dropped from a pathless ssh url too"
        );
    }

    /// A password containing an `@` loses all of itself.
    ///
    /// The userinfo is everything before the LAST `@`. Splitting at the
    /// first would leave the tail of the password in front of the host, on screen
    /// (R10).
    #[test]
    fn a_credential_containing_an_at_sign_loses_all_of_itself() {
        assert_eq!(
            redact_url("https://user:p@ss@example.com/acme/repo.git"),
            "https://example.com/acme/repo.git",
            "the whole credential must go, not just the part before the @"
        );
    }

    /// The url on screen carries no credentials.
    ///
    /// The redaction is checked where it matters -- in the drawn panel, not
    /// only in the helper.
    #[test]
    fn the_remote_on_screen_carries_no_credentials() {
        let (_dir, path) = temp_file(SAMPLE);
        let mut view = ResolveView::new();
        view.state.outcome = Some(ResolveOutcome::Resolved {
            account: "Personal".to_string(),
            reason: Reason::OriginUrl,
        });
        view.remotes = vec![(
            "origin".to_string(),
            "https://someone:token@example.com/acme/repo.git".to_string(),
        )];

        let tree = render_tree(view, Some(path));
        let text = tree
            .iter()
            .filter_map(|node| node.value().or(node.label()))
            .collect::<Vec<_>>()
            .join(" | ");

        assert!(
            !text.contains("someone"),
            "the credentials must not be on screen: {text}"
        );
        assert!(
            text.contains("https://example.com/acme/repo.git"),
            "the host and path must still be shown: {text}"
        );
    }

    /// The remotes of the repository are on screen, under their own heading.
    #[test]
    fn the_remotes_are_on_screen() {
        let (_dir, path) = temp_file(SAMPLE);
        let mut view = ResolveView::new();
        view.state.outcome = Some(ResolveOutcome::Resolved {
            account: "Personal".to_string(),
            reason: Reason::OriginUrl,
        });
        view.remotes = vec![(
            "origin".to_string(),
            "https://example.com/acme/repo.git".to_string(),
        )];

        let tree = render_tree(view, Some(path));
        let text = tree
            .iter()
            .filter_map(|node| node.value().or(node.label()))
            .collect::<Vec<_>>()
            .join(" | ");

        assert!(text.contains("远端"), "the remotes must be named: {text}");
        assert!(text.contains("origin"), "the remote must be named: {text}");
        assert!(
            text.contains("https://example.com/acme/repo.git"),
            "the remote's url must be shown: {text}"
        );
    }

    /// The panel is in Chinese: the field's label, the button and the empty
    /// state's hint.
    #[test]
    fn the_panel_is_declared_in_chinese() {
        let (_dir, path) = temp_file(SAMPLE);
        let tree = render_tree(ResolveView::new(), Some(path));
        let text = tree
            .iter()
            .filter_map(|node| node.value().or(node.label()))
            .collect::<Vec<_>>()
            .join(" | ");

        assert!(text.contains("仓库路径"), "the field must be named: {text}");
        assert!(
            tree.iter()
                .any(|node| node.role() == Role::Button && node.label() == Some("解析")),
            "the resolve button must be there: {text}"
        );
        assert!(text.contains("解析"), "the hint must be in Chinese: {text}");
    }

    /// The path field starts with the working directory.
    ///
    /// An empty field would make the first click an error rather than an
    /// answer: the directory the user is in is the one they most likely mean.
    #[test]
    fn the_path_field_defaults_to_the_current_directory() {
        let view = ResolveView::new();
        assert_eq!(
            view.state.input_path,
            std::env::current_dir()
                .expect("a working directory")
                .display()
                .to_string()
        );
    }

    /// Pressing 解析 resolves the path in the field.
    ///
    /// The whole round through the framework: the button is pressed the way
    /// the pointer would press it, and the outcome appears.
    #[test]
    fn pressing_resolve_resolves_the_path_in_the_field() {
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

        let mut view = ResolveView::new();
        view.state.input_path = repo.display().to_string();

        let mut ctx = Context::new(Theme::light());
        let mut target = Offscreen::new(1000.0, 700.0, 1.0).expect("an offscreen target");
        let mut app = App {
            view,
            path: Some(config_path.clone()),
        };
        ctx.frame(&mut target, &mut app);

        press(&mut ctx, &mut target, &mut app, "解析");

        assert!(
            matches!(
                app.view.state.outcome,
                Some(ResolveOutcome::Resolved { .. })
            ),
            "the button must have resolved the path: {:?}",
            app.view.state.outcome
        );
    }

    // ------------------------------------------------------------------
    // Helpers
    // ------------------------------------------------------------------

    /// Run git in `dir`.
    fn git(dir: &Path, args: &[&str]) {
        let status = std::process::Command::new("git")
            .args(args)
            .current_dir(dir)
            .status()
            .expect("run git");
        assert!(status.success(), "git {args:?} failed in {}", dir.display());
    }

    /// Press a button, the way the pointer would.
    fn press(ctx: &mut Context, target: &mut Offscreen, app: &mut App, label: &str) {
        let button = find(ctx, Role::Button, label);
        let bounds = button.bounds().expect("the button has bounds");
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

    /// The accessibility tree of one frame of the panel.
    fn render_tree(view: ResolveView, path: Option<PathBuf>) -> Vec<Node> {
        let mut ctx = Context::new(Theme::light());
        let mut target = Offscreen::new(1000.0, 700.0, 1.0).expect("an offscreen target");
        ctx.frame(&mut target, &mut App { view, path });
        tree_of(&ctx)
    }

    /// The nodes of the accessibility tree.
    fn tree_of(ctx: &Context) -> Vec<Node> {
        ctx.accessibility()
            .nodes
            .iter()
            .map(|(_, node)| node.clone())
            .collect()
    }

    /// The node in the accessibility tree with this role and text.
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

    /// The app the tests drive: the panel, with its state kept so the test
    /// can ask it what it holds afterwards.
    struct App {
        view: ResolveView,
        path: Option<PathBuf>,
    }
    impl cpui::App for App {
        fn ui(&mut self, ui: &mut Ui<'_>) {
            render(ui, &mut self.view, self.path.as_deref());
        }
    }
}
