//! Doctor panel: run the read-only wiring check and show what it found.
//!
//! All of the inspecting is the library's [`gitwho::doctor::run`]; this module
//! gathers the inputs it needs from the machine and maps its findings into the
//! three severity groups the panel renders. `doctor` only describes -- it is
//! never a place to change anything (R12), so the panel's single control is the
//! button that re-runs the check.
//!
//! The mapping is deliberately thin: [`DoctorState::has_problems`] is exactly
//! [`gitwho::doctor::has_problems`], not a second opinion about the same
//! findings (R8).

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use gpui::{
    div, px, App, AppContext, Context, Entity, Hsla, IntoElement, ParentElement, Render, Styled,
    Window,
};
use gpuikit::elements::button::button;
use gpuikit::elements::text_field::text_field;
use gpuikit::input::InputState;
use gpuikit::layout::v_stack;

use gitwho::config::Config;
use gitwho::doctor::{self, GitWiring, Level, Store};
use gitwho::sources::{ProcessRunner, Runner};

/// One finding, flattened for the view. `level` stays the library's own type so
/// the panel cannot invent a fourth severity.
#[derive(Debug, Clone)]
pub struct DoctorFinding {
    pub level: Level,
    pub check: String,
    pub message: String,
}

/// What the doctor panel shows after a run.
#[derive(Debug, Clone)]
pub struct DoctorState {
    pub findings: Vec<DoctorFinding>,
    pub has_problems: bool,
}

/// The badge colour for each severity. Three mutually distinct values so a
/// problem cannot be mistaken for a warning at a glance.
pub fn level_color(level: Level) -> Hsla {
    match level {
        Level::Ok => gpui::hsla(0.33, 0.65, 0.40, 1.0),
        Level::Warn => gpui::hsla(0.08, 0.85, 0.50, 1.0),
        Level::Problem => gpui::hsla(0.0, 0.75, 0.50, 1.0),
    }
}

fn level_label(level: Level) -> &'static str {
    match level {
        Level::Ok => "OK",
        Level::Warn => "Warnings",
        Level::Problem => "Problems",
    }
}

/// The directory the check should look at.
///
/// `None` -- the caller's choice -- means the working directory, exactly as
/// the CLI's `doctor_report` reads it. The alternative -- no directory at all
/// -- left the repo-identity check permanently inert: with no remotes and no
/// identity read, `check_repo_identity` returned early every time, so the
/// panel's report was quietly weaker than `gitwho doctor` in a shell, with
/// nothing on screen saying so (R8).
fn repo_dir_or_cwd(repo_dir: Option<&Path>, cwd: Option<&Path>) -> Option<PathBuf> {
    repo_dir
        .map(PathBuf::from)
        .or_else(|| cwd.map(PathBuf::from))
}

/// Run the doctor against the real machine, optionally from inside `repo_dir`
/// so its remotes and identity can be considered.
///
/// `None` means the current working directory, exactly as the CLI's
/// `doctor_report` reads it -- see [`repo_dir_or_cwd`].
///
/// This only gathers inputs; the check itself and the mapping to
/// [`DoctorState`] live in `run_doctor_with`. A config that cannot be read is
/// itself a problem finding rather than a blank panel (R8).
pub fn run_doctor(repo_dir: Option<&Path>) -> DoctorState {
    let cwd = std::env::current_dir().ok();
    let repo_dir = repo_dir_or_cwd(repo_dir, cwd.as_deref());
    run_doctor_in(repo_dir.as_deref())
}

/// The check, against the machine, for a directory that has already been
/// chosen.
fn run_doctor_in(repo_dir: Option<&Path>) -> DoctorState {
    let config_file = match config_path() {
        Ok(path) => path,
        Err(message) => return error_state("config", message),
    };
    let config = match Config::load(&config_file) {
        Ok(config) => config,
        Err(error) => return error_state("config", error.to_string()),
    };

    let ambient: BTreeMap<String, String> = std::env::vars_os()
        .filter_map(|(var, value)| Some((var.into_string().ok()?, value.into_string().ok()?)))
        .collect();

    let wiring = GitWiring {
        credential_helpers: gitwho::git::credential_helpers(),
        github_helper: gitwho::git::credential_helper_for("https://github.com"),
        use_http_path: gitwho::git::use_http_path_for_github(),
        // Where the panel was asked to look decides which repository it can say
        // anything about.
        remotes: repo_dir
            .as_ref()
            .map(|dir| gitwho::git::remotes(dir))
            .unwrap_or_default(),
        identity_pinned: repo_dir
            .as_ref()
            .is_some_and(|dir| gitwho::git::identity_pinned(dir)),
    };

    let store = Store {
        dir: config_file
            .parent()
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from(".")),
        config: config_file,
        owner: doctor::current_uid(),
    };

    run_doctor_with(&config, &runner(), &ambient, &wiring, &store)
}

/// The check, with every input passed in. Kept separate from [`run_doctor`] so
/// the behaviour can be exercised offscreen with an isolated store and a
/// scripted runner, the way `tests/doctor.rs` already tests the library.
fn run_doctor_with(
    config: &Config,
    runner: &dyn Runner,
    ambient: &BTreeMap<String, String>,
    git: &GitWiring,
    store: &Store,
) -> DoctorState {
    state_from(doctor::run(config, runner, ambient, git, store))
}

/// Map the library's findings into the panel's state. `has_problems` is the
/// library's own answer, asked of the very findings being shown, so the badge
/// and the list can never disagree.
fn state_from(findings: Vec<doctor::Finding>) -> DoctorState {
    let has_problems = doctor::has_problems(&findings);
    DoctorState {
        findings: findings
            .into_iter()
            .map(|finding| DoctorFinding {
                level: finding.level,
                check: finding.check,
                message: finding.message,
            })
            .collect(),
        has_problems,
    }
}

fn error_state(check: &str, message: String) -> DoctorState {
    DoctorState {
        findings: vec![DoctorFinding {
            level: Level::Problem,
            check: check.to_string(),
            message,
        }],
        has_problems: true,
    }
}

/// The config path, honouring `GITWHO_CONFIG` exactly as the CLI does.
fn config_path() -> Result<PathBuf, String> {
    if let Some(path) = std::env::var_os("GITWHO_CONFIG") {
        return Ok(PathBuf::from(path));
    }
    let dir = gitwho::paths::config_dir(&gitwho::paths::from_process, gitwho::paths::Layout::HOST)
        .map_err(|error| error.to_string())?;
    Ok(dir.join("accounts.toml"))
}

/// A runner that will not re-enter gitwho through its own shims. The shim
/// directory sits at the front of `PATH` and its `gh` runs `gitwho exec`, so
/// resolving `gh` normally from inside the GUI would loop on a configured
/// machine.
fn runner() -> ProcessRunner {
    match shim_dir() {
        Some(dir) => ProcessRunner::skipping(vec![dir]),
        None => ProcessRunner::unshimmed(),
    }
}

fn shim_dir() -> Option<PathBuf> {
    std::env::var_os("HOME")
        .or_else(|| std::env::var_os("USERPROFILE"))
        .map(|home| PathBuf::from(home).join(".local/share/gitwho/shims"))
}

/// The doctor view: a path to check, a "Run doctor" button and the findings
/// it returns, grouped by severity. Read-only by construction -- there is
/// nothing here that writes.
pub struct DoctorPanel {
    state: Option<DoctorState>,
    /// The repository to check, as typed. Empty means the working directory.
    repo_path: Entity<InputState>,
    /// The error from the last run, if the path could not be used.
    error: Option<String>,
}

impl DoctorPanel {
    pub fn new(cx: &mut Context<Self>) -> Self {
        Self {
            state: None,
            repo_path: cx.new(InputState::new_singleline),
            error: None,
        }
    }

    /// The directory the check should look at.
    ///
    /// An empty field means the working directory, which is what the CLI
    /// does. A path that does not exist is reported rather than quietly
    /// falling back to the working directory: the user asked about a
    /// particular repository, and checking a different one would be the
    /// wrong-and-quiet answer (R8).
    fn target(&self, cx: &App) -> Result<Option<PathBuf>, String> {
        let typed = self.repo_path.read(cx).content().trim();
        if typed.is_empty() {
            return Ok(None);
        }
        let path = PathBuf::from(typed);
        if !path.is_dir() {
            return Err(format!("{} is not a directory", path.display()));
        }
        Ok(Some(path))
    }

    fn run(&mut self, cx: &mut Context<Self>) {
        match self.target(cx) {
            Ok(target) => {
                self.state = Some(run_doctor(target.as_deref()));
                self.error = None;
            }
            Err(error) => {
                self.error = Some(error);
                self.state = None;
            }
        }
        cx.notify();
    }
}

impl Render for DoctorPanel {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let mut root = v_stack().p_4().gap_3().size_full().child(
            v_stack()
                .gap_2()
                .child(div().text_size(px(18.0)).child("Doctor"))
                .child(div().child(
                    "Inspects accounts.toml, the credential wiring, tokens and the store. \
                     Read-only: nothing is changed.",
                ))
                .child(div().child("Repository path (empty: the current directory)"))
                .child(text_field(&self.repo_path, cx))
                .child(
                    button("run-doctor", "Run doctor")
                        .on_click(cx.listener(|this, _event, _window, cx| this.run(cx))),
                ),
        );

        if let Some(error) = &self.error {
            root = root.child(
                div()
                    .p_2()
                    .rounded_md()
                    .text_color(gpui::rgb(0xcc3333))
                    .child(format!("Error: {error}")),
            );
        }

        if let Some(state) = &self.state {
            if state.has_problems {
                root = root.child(
                    div()
                        .p_2()
                        .rounded_md()
                        .text_color(gpui::rgb(0xcc3333))
                        .child("Problems found; nothing was changed."),
                );
            }

            if state.findings.is_empty() {
                root = root.child(div().p_2().child("No findings."));
            } else {
                for level in [Level::Problem, Level::Warn, Level::Ok] {
                    let group: Vec<&DoctorFinding> =
                        state.findings.iter().filter(|f| f.level == level).collect();
                    if group.is_empty() {
                        continue;
                    }
                    root = root.child(render_group(level, &group));
                }
            }
        }

        root
    }
}

fn render_group(level: Level, findings: &[&DoctorFinding]) -> impl IntoElement {
    let color = level_color(level);
    let header = format!("{} ({})", level_label(level), findings.len());

    // The Problem group gets a filled red bar so the worst news is the first
    // thing seen; the other two only tint their heading.
    let mut group = if level == Level::Problem {
        v_stack().gap_1().child(
            div()
                .p_2()
                .bg(color)
                .text_color(gpui::rgb(0xffffff))
                .child(header),
        )
    } else {
        v_stack()
            .gap_1()
            .child(div().p_2().text_color(color).child(header))
    };

    for finding in findings {
        group = group.child(
            div()
                .p_2()
                .child(div().text_color(color).child(finding.check.clone()))
                .child(div().child(finding.message.clone())),
        );
    }

    group
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;

    use gitwho::sources::{Captured, MapRunner};

    // Placeholders kept to the example.com / acme-* convention. The two token
    // values deliberately carry real token prefixes so the leak check below has
    // something to catch if a raw value ever slips into a message.
    const GITHUB_TOKEN: &str = "ghp_placeholder_not_a_real_token";
    const GITEA_TOKEN: &str = "gitea_placeholder_not_a_real_token";

    const ACCOUNTS: &str = r#"
        [defaults]
        account = "Personal"
        gitName = "Test Person"

        [[accounts]]
        name = "Personal"
        provider = "github"
        login = "acme-personal"
        email = "acme@example.com"
        match = ["example.com/acme/**"]

        [[accounts]]
        name = "SelfHosted"
        provider = "gitea"
        login = "acme-selfhosted"
        url = "https://git.example.com"
        email = "acme@example.net"
        match = ["git.example.com/acme/**"]
    "#;

    fn ok(stdout: &str) -> Captured {
        Captured {
            success: true,
            stdout: stdout.to_string(),
            stderr: String::new(),
        }
    }

    /// gh and tea both holding the logins `ACCOUNTS` names, answering with the
    /// sentinel tokens above.
    fn stocked_runner() -> MapRunner {
        MapRunner::new(HashMap::from([
            (
                MapRunner::key(
                    "gh",
                    &[
                        "auth",
                        "token",
                        "--hostname",
                        "github.com",
                        "--user",
                        "acme-personal",
                    ],
                ),
                ok(GITHUB_TOKEN),
            ),
            (
                MapRunner::key("tea", &["login", "ls", "-o", "json"]),
                ok(r#"[{"name":"sh","url":"https://git.example.com","user":"acme-selfhosted"}]"#),
            ),
            (
                MapRunner::key("tea", &["login", "helper", "get"]),
                ok(&format!("password={GITEA_TOKEN}")),
            ),
        ]))
    }

    #[cfg(unix)]
    fn set_mode(path: &Path, mode: u32) {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(mode)).unwrap();
    }

    #[cfg(not(unix))]
    fn set_mode(_path: &Path, _mode: u32) {}

    /// A store whose permissions are already correct, so a test about another
    /// check is not quietly answering a permissions question it did not ask.
    fn hardened_store() -> tempfile::TempDir {
        let dir = tempfile::tempdir().expect("a temp dir");
        set_mode(dir.path(), 0o700);
        let path = dir.path().join("accounts.toml");
        std::fs::write(&path, b"# placeholder\n").unwrap();
        set_mode(&path, 0o600);
        dir
    }

    fn store_at(dir: &Path) -> Store {
        Store {
            dir: dir.to_path_buf(),
            config: dir.join("accounts.toml"),
            owner: doctor::current_uid(),
        }
    }

    fn healthy_wiring() -> GitWiring {
        GitWiring {
            credential_helpers: vec!["gitwho credential".to_string()],
            github_helper: Some("gitwho credential".to_string()),
            use_http_path: Some(true),
            ..GitWiring::default()
        }
    }

    #[test]
    fn level_colors_are_pairwise_distinct() {
        let colors = [
            level_color(Level::Ok),
            level_color(Level::Warn),
            level_color(Level::Problem),
        ];

        for i in 0..colors.len() {
            for j in (i + 1)..colors.len() {
                assert_ne!(colors[i], colors[j], "levels {i} and {j} share a color");
            }
        }
    }

    #[test]
    fn doctor_state_agrees_with_the_library_on_has_problems() {
        // A config with a real problem in it, so `has_problems` is genuinely
        // exercised: a healthy config would let a hard-coded `false` pass.
        let config =
            Config::parse(&ACCOUNTS.replace("account = \"Personal\"", "account = \"Ghost\""))
                .expect("sample parses");
        let dir = hardened_store();
        let store = store_at(dir.path());

        let findings = doctor::run(
            &config,
            &stocked_runner(),
            &BTreeMap::new(),
            &healthy_wiring(),
            &store,
        );
        let state = run_doctor_with(
            &config,
            &stocked_runner(),
            &BTreeMap::new(),
            &healthy_wiring(),
            &store,
        );

        assert!(
            !state.findings.is_empty(),
            "a run against a real config should report something"
        );
        assert_eq!(
            state.findings.len(),
            findings.len(),
            "a finding was dropped"
        );
        assert!(
            doctor::has_problems(&findings),
            "the fixture must actually contain a problem for this test to mean anything"
        );
        assert_eq!(
            state.has_problems,
            doctor::has_problems(&findings),
            "the panel's badge must be the library's answer"
        );
    }

    /// Cheap defence in depth: the library already reports only fingerprints,
    /// but if a raw token ever reached a message it would carry one of these
    /// prefixes. This does not re-prove the library; it catches the day someone
    /// prints `token` instead of `fingerprint(&token)` here.
    #[test]
    fn doctor_findings_never_carry_a_raw_token() {
        let config = Config::parse(ACCOUNTS).expect("sample parses");
        let dir = hardened_store();
        let state = run_doctor_with(
            &config,
            &stocked_runner(),
            &BTreeMap::new(),
            &healthy_wiring(),
            &store_at(dir.path()),
        );

        for finding in &state.findings {
            assert!(
                !finding.message.contains("ghp_"),
                "a GitHub token value leaked into a finding: {}",
                finding.message
            );
            assert!(
                !finding.message.contains("gitea_"),
                "a Gitea token value leaked into a finding: {}",
                finding.message
            );
        }
        // The tokens really were in play, so the assertions above are not
        // vacuous.
        assert!(
            state.findings.iter().any(|f| f.check == "tokens"),
            "expected token findings to exist: {:?}",
            state
                .findings
                .iter()
                .map(|f| f.check.as_str())
                .collect::<Vec<_>>()
        );
    }

    /// A missing or broken config must surface as a problem finding through the
    /// public [`run_doctor`], not a blank panel that looks like a clean bill of
    /// health (R8). Pointing `GITWHO_CONFIG` at invalid TOML makes the load
    /// fail before any token is read, so no external program is spawned.
    #[test]
    fn run_doctor_reports_a_config_it_cannot_load() {
        struct EnvGuard {
            previous: Option<std::ffi::OsString>,
        }
        impl Drop for EnvGuard {
            fn drop(&mut self) {
                match self.previous.take() {
                    Some(value) => std::env::set_var("GITWHO_CONFIG", value),
                    None => std::env::remove_var("GITWHO_CONFIG"),
                }
            }
        }

        let dir = tempfile::tempdir().expect("a temp dir");
        let broken = dir.path().join("broken.toml");
        std::fs::write(&broken, b"this is not = = valid toml").unwrap();

        let _guard = EnvGuard {
            previous: std::env::var_os("GITWHO_CONFIG"),
        };
        std::env::set_var("GITWHO_CONFIG", &broken);

        let state = run_doctor(None);

        assert!(state.has_problems, "an unreadable config is a problem");
        assert_eq!(state.findings.len(), 1);
        assert_eq!(state.findings[0].level, Level::Problem);
        assert_eq!(state.findings[0].check, "config");
    }

    /// `None` must mean the working directory, not "no directory".
    ///
    /// The old code read no remotes and no identity when no directory was
    /// given, so `check_repo_identity` returned early every time and the
    /// panel's report was quietly weaker than `gitwho doctor` in a shell --
    /// with nothing on screen saying so (R8).
    #[test]
    fn no_directory_given_means_the_working_directory() {
        let cwd = std::env::current_dir().expect("a working directory");
        let chosen = repo_dir_or_cwd(None, Some(&cwd)).expect("the working directory is used");
        assert_eq!(
            chosen, cwd,
            "None must mean the working directory, as in the CLI"
        );
    }

    /// An explicit directory is used as given.
    #[test]
    fn an_explicit_directory_is_used_as_given() {
        let chosen = repo_dir_or_cwd(Some(Path::new("/tmp")), None).expect("the given directory");
        assert_eq!(chosen, PathBuf::from("/tmp"));
    }

    /// The repo-identity check must actually be reachable: a repo whose remotes
    /// are claimed by two accounts has to produce the identity warning.
    ///
    /// This is the finding that the GUI's doctor panel was permanently unable
    /// to produce, because it always passed no remotes at all.
    #[test]
    fn a_remote_claimed_by_two_accounts_produces_the_identity_warning() {
        let config = Config::parse(
            r#"
[defaults]
account = "Personal"
gitName = "Test Person"

[[accounts]]
name = "Personal"
provider = "github"
login = "acme-personal"
email = "acme@example.com"
match = ["example.com/acme/**"]

[[accounts]]
name = "Work"
provider = "github"
login = "acme-work"
email = "acme@example.net"
match = ["git.example.com/acme/**"]
"#,
        )
        .expect("config parses");

        let mut wiring = healthy_wiring();
        // Two remotes, one claimed by each account: the library counts the
        // accounts that claim a remote, so one remote claimed by one account
        // is not a contest.
        wiring.remotes = vec![
            (
                "origin".to_string(),
                "https://example.com/acme/repo.git".to_string(),
            ),
            (
                "upstream".to_string(),
                "https://git.example.com/acme/other.git".to_string(),
            ),
        ];
        wiring.identity_pinned = false;

        let dir = hardened_store();
        let state = run_doctor_with(
            &config,
            &stocked_runner(),
            &BTreeMap::new(),
            &wiring,
            &store_at(dir.path()),
        );

        assert!(
            state
                .findings
                .iter()
                .any(|finding| finding.check == "identity"),
            "the identity check must report the two claimants: {:?}",
            state.findings
        );
    }
}
