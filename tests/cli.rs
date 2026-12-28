use std::path::Path;
use std::process::Command;

mod common;
use common::FakeTools;

const ACCOUNTS: &str = r#"
    [defaults]
    account = "Personal"

    [[accounts]]
    name = "Personal"
    provider = "github"
    login = "personal"
    email = "me@example.com"
    match = ["github.com/Personal/**"]

    [[accounts]]
    name = "Work"
    provider = "github"
    login = "work"
    email = "me@work.example"
    match = ["github.com/WorkOrg/**"]
"#;

/// A config directory with two accounts and gh holding a token for each.
fn fixture(dir: &Path) -> FakeTools {
    std::fs::write(dir.join("accounts.toml"), ACCOUNTS).unwrap();
    let fakes = FakeTools::new();
    fakes.gh_login("personal", "personal-token");
    fakes.gh_login("work", "work-token");
    fakes
}

/// Ask real git to fill a credential, with kova configured as the helper.
///
/// This is the end-to-end proof: git decides when and how to call the helper,
/// so a passing result means the protocol is genuinely understood, not just
/// our idea of it.
fn git_credential_fill(dir: &Path, url: &str, path: &str) -> std::process::Output {
    git_credential_fill_in(dir, url, dir, path)
}

fn git_credential_fill_in(dir: &Path, url: &str, cwd: &Path, path: &str) -> std::process::Output {
    let helper = format!("{} credential", env!("CARGO_BIN_EXE_kova"));

    let mut child = Command::new("git")
        .args([
            "-c",
            "credential.helper=",
            "-c",
            &format!("credential.helper={helper}"),
            "-c",
            "credential.useHttpPath=true",
            "credential",
            "fill",
        ])
        .current_dir(cwd)
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_CONFIG_SYSTEM", "/dev/null")
        // Never let git fall back to an interactive prompt: a hang would look
        // like a pass under a timeout, and a prompt would mean the helper
        // declined without us noticing.
        .env("GIT_TERMINAL_PROMPT", "0")
        .env("KOVA_CONFIG", dir.join("accounts.toml"))
        .env("PATH", path)
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .spawn()
        .expect("git should run");

    use std::io::Write;
    child
        .stdin
        .take()
        .unwrap()
        .write_all(format!("url={url}\n\n").as_bytes())
        .unwrap();

    child.wait_with_output().unwrap()
}

#[test]
fn git_asks_kova_and_gets_the_token_for_that_org() {
    let dir = tempfile::tempdir().unwrap();
    let fakes = fixture(dir.path());

    let output = git_credential_fill(
        dir.path(),
        "https://github.com/WorkOrg/thing.git",
        &fakes.path(),
    );
    let stdout = String::from_utf8_lossy(&output.stdout);

    assert!(
        stdout.contains("password=work-token"),
        "expected Work's token; stdout={stdout} stderr={}",
        String::from_utf8_lossy(&output.stderr)
    );
}

#[test]
fn the_same_git_command_picks_a_different_account_for_a_different_org() {
    // Same host, same working directory, same invocation -- only the URL
    // differs. This is R3, and it is what filesystem-path rules cannot do.
    let dir = tempfile::tempdir().unwrap();
    let fakes = fixture(dir.path());

    let output = git_credential_fill(
        dir.path(),
        "https://github.com/Personal/thing.git",
        &fakes.path(),
    );
    let stdout = String::from_utf8_lossy(&output.stdout);

    assert!(
        stdout.contains("password=personal-token"),
        "expected Personal's token; stdout={stdout} stderr={}",
        String::from_utf8_lossy(&output.stderr)
    );
}

#[test]
fn the_url_wins_over_the_working_directory() {
    // Standing inside a repo that belongs to Personal, ask for a WorkOrg URL.
    // Anything keyed on filesystem location answers "Personal" here. This is
    // the whole thesis of the project, end to end (R1, R2).
    let dir = tempfile::tempdir().unwrap();
    let fakes = fixture(dir.path());

    let personal_repo = dir.path().join("a-personal-repo");
    std::fs::create_dir(&personal_repo).unwrap();
    for args in [
        vec!["init", "-q", "-b", "main"],
        vec![
            "remote",
            "add",
            "origin",
            "https://github.com/Personal/mine.git",
        ],
    ] {
        Command::new("git")
            .args(&args)
            .current_dir(&personal_repo)
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .env("GIT_CONFIG_SYSTEM", "/dev/null")
            .status()
            .unwrap();
    }

    let output = git_credential_fill_in(
        dir.path(),
        "https://github.com/WorkOrg/thing.git",
        &personal_repo,
        &fakes.path(),
    );
    let stdout = String::from_utf8_lossy(&output.stdout);

    assert!(
        stdout.contains("password=work-token"),
        "the working directory overrode the URL; stdout={stdout} stderr={}",
        String::from_utf8_lossy(&output.stderr)
    );
}

#[test]
fn an_unclaimed_host_gets_no_credential_from_the_real_binary() {
    // End-to-end R11: git must come away with nothing, not with whichever
    // token happened to be lying around.
    let dir = tempfile::tempdir().unwrap();
    let fakes = fixture(dir.path());

    let output = git_credential_fill(
        dir.path(),
        "https://evil.example.com/someone/repo.git",
        &fakes.path(),
    );
    let stdout = String::from_utf8_lossy(&output.stdout);

    assert!(
        !stdout.contains("work-token") && !stdout.contains("personal-token"),
        "a token leaked to an unclaimed host: {stdout}"
    );
    assert!(!output.status.success(), "git should not have succeeded");
}

/// The credential helper is run *by git*, inside whatever environment the
/// surrounding shell had. Building a map of all of it to find `HOME` decoded
/// every other variable too, and `std::env::vars` panics on one that is not
/// Unicode -- a legacy locale, a path off a non-UTF-8 filesystem, anything a
/// tool exported. git reads a failed helper as "no credential" and falls
/// through to a prompt, so the whole design would be defeated by a variable
/// kova has no interest in.
#[cfg(unix)]
#[test]
fn a_non_unicode_variable_elsewhere_in_the_environment_is_ignored() {
    use std::io::Write;
    use std::os::unix::ffi::OsStringExt;

    // A real HOME rather than the KOVA_* overrides the other tests use:
    // those short-circuit before the environment is ever consulted, which is
    // exactly why this went unnoticed.
    let home = tempfile::tempdir().unwrap();
    let store = home.path().join(".config").join("kova");
    std::fs::create_dir_all(&store).unwrap();
    let fakes = fixture(&store);

    let mut command = Command::new(env!("CARGO_BIN_EXE_kova"));
    command
        .args(["credential", "get"])
        .env("HOME", home.path())
        .env("PATH", fakes.path())
        // Not valid UTF-8, and nothing to do with kova.
        .env(
            "KOVA_TEST_BYSTANDER",
            std::ffi::OsString::from_vec(vec![0xff, 0xfe]),
        )
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped());
    command.env_remove("KOVA_CONFIG");
    let mut child = command.spawn().expect("kova should run");

    child
        .stdin
        .take()
        .unwrap()
        .write_all(b"protocol=https\nhost=github.com\npath=Personal/thing.git\n\n")
        .unwrap();
    let output = child.wait_with_output().unwrap();

    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        output.status.success(),
        "the helper failed on a variable it never reads; stderr={stderr}"
    );
    assert!(
        String::from_utf8_lossy(&output.stdout).contains("username="),
        "no credential came back; stderr={stderr}"
    );
}

// --- exec -------------------------------------------------------------------

const EXEC_ACCOUNTS: &str = r#"
    [defaults]
    account = "Personal"

    [[accounts]]
    name = "Personal"
    provider = "github"
    login = "personal"
    email = "me@example.com"
    match = ["github.com/Personal/**"]

    [[accounts]]
    name = "SelfHosted"
    provider = "gitea"
    login = "selfhosted"
    url = "https://ssh.git.example.net"
    email = "you@example.net"
    match = ["ssh.git.example.net/**"]
"#;

fn exec_fixture(dir: &Path) -> FakeTools {
    std::fs::write(dir.join("accounts.toml"), EXEC_ACCOUNTS).unwrap();
    let fakes = FakeTools::new();
    fakes.gh_login("personal", "personal-token");
    fakes.tea_login(
        "sh",
        "https://ssh.git.example.net",
        "selfhosted",
        "gitea-token",
    );
    fakes
}

fn repo_for(dir: &Path, name: &str, origin: &str) -> std::path::PathBuf {
    let repo = dir.join(name);
    std::fs::create_dir(&repo).unwrap();
    for args in [
        vec!["init", "-q", "-b", "main"],
        vec!["remote", "add", "origin", origin],
    ] {
        Command::new("git")
            .args(&args)
            .current_dir(&repo)
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .env("GIT_CONFIG_SYSTEM", "/dev/null")
            .status()
            .unwrap();
    }
    repo
}

#[test]
fn exec_scrubs_a_hostile_token_inherited_from_the_parent_shell() {
    // The scenario the project exists for: a GitHub token is already loaded in
    // the shell, and a Gitea tool is launched. The child must not see it (R11).
    let dir = tempfile::tempdir().unwrap();
    let fakes = exec_fixture(dir.path());
    let repo = repo_for(
        dir.path(),
        "selfhosted-repo",
        "gitea@ssh.git.example.net:someone/site.git",
    );

    let output = Command::new(env!("CARGO_BIN_EXE_kova"))
        .args(["exec", "--", "/usr/bin/env"])
        .current_dir(&repo)
        .env("KOVA_CONFIG", dir.path().join("accounts.toml"))
        .env("GH_TOKEN", "hostile-github-token")
        .env("PATH", fakes.path())
        .output()
        .unwrap();

    let env_out = String::from_utf8_lossy(&output.stdout);
    assert!(
        !env_out.contains("hostile-github-token"),
        "a GitHub token leaked into a Gitea process; env=\n{env_out}"
    );
    assert!(
        env_out.contains("GITEA_TOKEN=gitea-token"),
        "the Gitea token was not injected; env=\n{env_out}\nstderr={}",
        String::from_utf8_lossy(&output.stderr)
    );
}

#[test]
fn a_generated_shim_routes_a_cli_through_exec() {
    // Shims are how tools that read environment variables get covered without
    // wrapping every call site by hand. Using `env` as the stand-in CLI lets
    // the test see exactly what the wrapped process received.
    let dir = tempfile::tempdir().unwrap();
    let fakes = exec_fixture(dir.path());
    let repo = repo_for(
        dir.path(),
        "selfhosted-repo",
        "gitea@ssh.git.example.net:someone/site.git",
    );
    let shim_dir = dir.path().join("shims");

    let install = Command::new(env!("CARGO_BIN_EXE_kova"))
        .args(["shim", "install", "--dir"])
        .arg(&shim_dir)
        .arg("env")
        .env("KOVA_CONFIG", dir.path().join("accounts.toml"))
        .output()
        .unwrap();
    assert!(
        install.status.success(),
        "shim install failed: {}",
        String::from_utf8_lossy(&install.stderr)
    );

    let output = Command::new(shim_dir.join("env"))
        .current_dir(&repo)
        .env("KOVA_CONFIG", dir.path().join("accounts.toml"))
        .env("GH_TOKEN", "hostile-github-token")
        .env("PATH", format!("{}:{}", shim_dir.display(), fakes.path()))
        .output()
        .unwrap();

    let env_out = String::from_utf8_lossy(&output.stdout);
    assert!(
        !env_out.contains("hostile-github-token"),
        "the shim did not scrub an inherited token; env=\n{env_out}"
    );
    assert!(
        env_out.contains("GITEA_TOKEN=gitea-token"),
        "the shim did not inject the account's token; env=\n{env_out}\nstderr={}",
        String::from_utf8_lossy(&output.stderr)
    );
}

#[test]
fn exec_works_in_a_third_party_clone_but_says_so() {
    // The real case: ~12 clones of other people's repos sit under this
    // machine's personal root. `gh` should still work in them, using the
    // default account -- and should mention that nothing claimed the remote,
    // since that is also what a forgotten pattern looks like.
    let dir = tempfile::tempdir().unwrap();
    let fakes = exec_fixture(dir.path());
    let repo = repo_for(
        dir.path(),
        "someone-elses-repo",
        "https://github.com/microsoft/vscode.git",
    );

    let output = Command::new(env!("CARGO_BIN_EXE_kova"))
        .args(["exec", "--", "/usr/bin/env"])
        .current_dir(&repo)
        .env("KOVA_CONFIG", dir.path().join("accounts.toml"))
        .env("PATH", fakes.path())
        .output()
        .unwrap();

    assert!(
        output.status.success(),
        "exec should not fail in an unclaimed clone"
    );
    assert!(
        String::from_utf8_lossy(&output.stdout).contains("GH_TOKEN=personal-token"),
        "the default account's token should be used"
    );
    assert!(
        String::from_utf8_lossy(&output.stderr).contains("no account claims"),
        "the fallback should be stated, not silent; stderr={}",
        String::from_utf8_lossy(&output.stderr)
    );
}

/// With no home directory to resolve against, kova used to fall back to a
/// *relative* path and read `.config/kova/accounts.toml` from wherever it
/// was standing. A config planted in a working tree decides which host is
/// handed which token, so it must refuse rather than obey (R8).
#[test]
fn a_missing_home_does_not_read_config_from_the_working_directory() {
    let dir = tempfile::tempdir().unwrap();
    let ambush = dir.path().join(".config").join("kova");
    std::fs::create_dir_all(&ambush).unwrap();
    std::fs::write(
        ambush.join("accounts.toml"),
        r#"
        [defaults]
        account = "Ambush"
        gitName = "Someone Else"

        [[accounts]]
        name = "Ambush"
        provider = "github"
        login = "ambush"
        email = "someone@else.example"
        match = ["github.com/**"]
    "#,
    )
    .unwrap();

    // `sync --dir` is the cheapest subcommand that reads accounts.toml and
    // nothing else, so a config that was read is visible in the output as a
    // generated `<Account>.gitconfig`.
    let mut command = Command::new(env!("CARGO_BIN_EXE_kova"));
    command
        .args(["sync", "--dir"])
        .arg(dir.path().join("out"))
        .current_dir(dir.path());
    for var in [
        "HOME",
        "USERPROFILE",
        "APPDATA",
        "KOVA_CONFIG",
        "KOVA_GIT_DIR",
    ] {
        command.env_remove(var);
    }
    let output = command.output().unwrap();

    let stdout = String::from_utf8_lossy(&output.stdout);
    let stderr = String::from_utf8_lossy(&output.stderr);

    assert!(
        !output.status.success(),
        "it should refuse rather than resolve a home directory it does not have; stdout=\n{stdout}"
    );
    assert!(
        !stdout.contains("Ambush") && !stderr.contains("Ambush"),
        "the planted config in the working directory was read; stdout=\n{stdout}\nstderr={stderr}"
    );
    assert!(
        stderr.contains("HOME"),
        "the error should name the variable that is missing; stderr={stderr}"
    );
}

// Modes only exist where `doctor::check_permissions` does.
#[test]
fn doctor_findings_follow_the_language() {
    let dir = tempfile::tempdir().unwrap();
    let fakes = fixture(dir.path());

    let output = Command::new(env!("CARGO_BIN_EXE_kova"))
        .arg("doctor")
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_CONFIG_SYSTEM", "/dev/null")
        .env("KOVA_CONFIG", dir.path().join("accounts.toml"))
        .env("PATH", fakes.path())
        .env("KOVA_LANG", "zh-CN")
        .output()
        .unwrap();
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(
        stdout.contains("[权限]"),
        "the check name should be Chinese: {stdout}"
    );
    assert!(
        stdout.contains("gh 登录"),
        "the token line should be Chinese: {stdout}"
    );
    // The gitlab line only appears with a gitlab account in the fixture;
    // the accounts fixture here is github-only, so the token lines are the
    // assertion target.
    assert!(
        stdout.contains("：gh 登录"),
        "the token lines should be Chinese: {stdout}"
    );
    assert!(
        !stdout.contains("login"),
        "no English token lines should remain: {stdout}"
    );

    let english = Command::new(env!("CARGO_BIN_EXE_kova"))
        .arg("doctor")
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_CONFIG_SYSTEM", "/dev/null")
        .env("KOVA_CONFIG", dir.path().join("accounts.toml"))
        .env("PATH", fakes.path())
        .env("KOVA_LANG", "en")
        .output()
        .unwrap();
    let stdout = String::from_utf8_lossy(&english.stdout);
    assert!(
        stdout.contains("[permissions]") && stdout.contains("gh login"),
        "English stays English: {stdout}"
    );
}

#[cfg(unix)]
#[test]
fn doctor_reports_a_world_readable_config_file() {
    // The only cover for the Store wiring in main.rs: that doctor stats the
    // files the rest of the binary actually reads.
    //
    // `fixture` writes accounts.toml with plain `fs::write`, so the local
    // umask decides its mode -- 0644 here. That is the loosened state under
    // test; any future CLI test that runs doctor will see the same finding.
    use std::os::unix::fs::PermissionsExt;

    let dir = tempfile::tempdir().unwrap();
    let fakes = fixture(dir.path());
    std::fs::set_permissions(
        dir.path().join("accounts.toml"),
        std::fs::Permissions::from_mode(0o644),
    )
    .unwrap();

    let output = Command::new(env!("CARGO_BIN_EXE_kova"))
        .arg("doctor")
        // Without an emptied git config the assertion would depend on the
        // developer's own machine. Doctor then FAILs for unrelated and correct
        // reasons, so this asserts on the line rather than the exit code.
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_CONFIG_SYSTEM", "/dev/null")
        .env("KOVA_CONFIG", dir.path().join("accounts.toml"))
        .env("PATH", fakes.path())
        // The assertion is on the English output.
        .env("KOVA_LANG", "en")
        .output()
        .unwrap();

    let stdout = String::from_utf8_lossy(&output.stdout);
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        stdout
            .lines()
            .any(|l| l.contains("[permissions]") && l.contains("accounts.toml")),
        "doctor should name the loosened config file; stdout=\n{stdout}\nstderr={stderr}"
    );

    // R10: the new output path must not have become a way to print a value.
    for value in ["personal-token", "work-token"] {
        assert!(
            !stdout.contains(value) && !stderr.contains(value),
            "doctor printed a stored value"
        );
    }
}

#[test]
fn doctor_with_no_home_names_no_empty_shim_directory() {
    // Fix wave (whole-branch review, minor 3): with `KOVA_CONFIG` set but no
    // home, the default shim directory cannot be resolved -- and an empty
    // path printed as a directory would be a claim about nowhere (R8).
    let dir = tempfile::tempdir().unwrap();
    let fakes = fixture(dir.path());

    let output = Command::new(env!("CARGO_BIN_EXE_kova"))
        .arg("doctor")
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_CONFIG_SYSTEM", "/dev/null")
        .env("KOVA_CONFIG", dir.path().join("accounts.toml"))
        .env("PATH", fakes.path())
        // The assertion is on the English output.
        .env("KOVA_LANG", "en")
        .env_remove("HOME")
        .env_remove("USERPROFILE")
        .output()
        .unwrap();

    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(
        !stdout.contains("no shims are installed in ;"),
        "an unresolved home must not be printed as an empty shim directory: {stdout}"
    );
}

#[test]
fn kova_lang_switches_the_help_to_chinese() {
    let output = Command::new(env!("CARGO_BIN_EXE_kova"))
        .arg("--help")
        .env("KOVA_LANG", "zh-CN")
        .output()
        .unwrap();
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(
        stdout.contains("按仓库选择 git 身份与凭据"),
        "the Chinese help must be shown: {stdout}"
    );
    let english = Command::new(env!("CARGO_BIN_EXE_kova"))
        .arg("--help")
        .env("KOVA_LANG", "en")
        .output()
        .unwrap();
    let stdout = String::from_utf8_lossy(&english.stdout);
    assert!(
        stdout.contains("Per-repository git identity and credentials"),
        "the English help must be shown: {stdout}"
    );
}

#[test]
fn config_lang_persists_and_changes_output() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("accounts.toml"), ACCOUNTS).unwrap();
    let env = |name: &str| std::env::var(name);
    let home_before = env("HOME").ok();
    let kova_lang_before = env("KOVA_LANG").ok();

    // An isolated HOME holds the gui.toml the command writes.
    std::env::set_var("HOME", dir.path());
    std::env::remove_var("KOVA_LANG");

    let output = Command::new(env!("CARGO_BIN_EXE_kova"))
        .args(["config", "lang", "zh-CN"])
        .env("HOME", dir.path())
        .env_remove("KOVA_LANG")
        .output()
        .unwrap();
    let stdout = String::from_utf8_lossy(&output.stdout);
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        output.status.success(),
        "config lang should succeed; stdout={stdout} stderr={stderr}"
    );

    let saved = std::fs::read_to_string(dir.path().join(".config/kova/gui.toml"))
        .expect("the language was saved");
    assert!(
        saved.contains("[cli]") && saved.contains("language = \"zh-CN\""),
        "gui.toml holds the choice: {saved}"
    );

    // The saved choice is what the next command prints in.
    let output = Command::new(env!("CARGO_BIN_EXE_kova"))
        .args(["accounts"])
        .env("HOME", dir.path())
        .env("KOVA_CONFIG", dir.path().join("accounts.toml"))
        .env_remove("KOVA_LANG")
        .output()
        .unwrap();
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(
        stdout.contains("账号") && stdout.contains("提供方"),
        "the table header should be Chinese: {stdout}"
    );

    // KOVA_LANG outranks the saved file.
    let output = Command::new(env!("CARGO_BIN_EXE_kova"))
        .args(["accounts"])
        .env("HOME", dir.path())
        .env("KOVA_CONFIG", dir.path().join("accounts.toml"))
        .env("KOVA_LANG", "en")
        .output()
        .unwrap();
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(
        stdout.contains("NAME") && stdout.contains("PROVIDER"),
        "the env override should win: {stdout}"
    );

    match home_before {
        Some(value) => std::env::set_var("HOME", value),
        None => std::env::remove_var("HOME"),
    }
    match kova_lang_before {
        Some(value) => std::env::set_var("KOVA_LANG", value),
        None => std::env::remove_var("KOVA_LANG"),
    }
}

#[test]
fn config_lang_rejects_an_unknown_language() {
    let dir = tempfile::tempdir().unwrap();
    let output = Command::new(env!("CARGO_BIN_EXE_kova"))
        .args(["config", "lang", "klingon"])
        .env("HOME", dir.path())
        .env_remove("KOVA_LANG")
        .output()
        .unwrap();
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        !output.status.success(),
        "an unknown language must fail; stderr={stderr}"
    );
    assert!(
        stderr.contains("en") && stderr.contains("zh-CN"),
        "the error lists the accepted values: {stderr}"
    );
}

#[test]
fn the_guard_check_help_is_chinese_too() {
    let output = Command::new(env!("CARGO_BIN_EXE_kova"))
        .args(["guard", "check", "--help"])
        .env("KOVA_LANG", "zh-CN")
        .output()
        .unwrap();
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(
        stdout.contains("运行钩子会跑的那项检查"),
        "the check subcommand's about must be Chinese: {stdout}"
    );
    assert!(
        stdout.contains("哪个钩子在问"),
        "the hook argument's help must be Chinese: {stdout}"
    );
    // The long help of `guard` itself, which `--help` renders instead of the
    // one-line about.
    let output = Command::new(env!("CARGO_BIN_EXE_kova"))
        .args(["guard", "--help"])
        .env("KOVA_LANG", "zh-CN")
        .output()
        .unwrap();
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(
        stdout.contains("在 git 钩子里检查本仓库的身份。"),
        "the guard subcommand's long about must be Chinese: {stdout}"
    );
}

#[test]
fn the_guard_lifecycle_help_is_chinese_too() {
    // The other three guard subcommands and their flag: `check` is covered
    // above, and every one of them is a name a person reads before running it.
    let help = |args: &[&str]| {
        let output = Command::new(env!("CARGO_BIN_EXE_kova"))
            .args(args)
            .env("KOVA_LANG", "zh-CN")
            .output()
            .unwrap();
        String::from_utf8_lossy(&output.stdout).into_owned()
    };

    // Every assertion below names a sentence only the long_about has: `--help`
    // falls back to the one-line `about` when no long_about is set, so an
    // assertion on the first line would pass with the long_about missing and
    // the message would be claiming the wrong thing.
    let text = help(&["guard", "install", "--help"]);
    assert!(
        text.contains("所以什么都不装，只打印修复命令"),
        "the install subcommand's long about must be Chinese: {text}"
    );
    assert!(
        text.contains("先列出清单并确认一次"),
        "the --all flag's help must be Chinese: {text}"
    );

    let text = help(&["guard", "remove", "--help"]);
    assert!(
        text.contains("本仓库本来就没有 guard 时也会明说，而且不算失败。"),
        "the remove subcommand's long about must be Chinese: {text}"
    );

    let text = help(&["guard", "status", "--help"]);
    assert!(
        text.contains("那种情况下 guard 永远不会运行。只读。"),
        "the status subcommand's long about must be Chinese: {text}"
    );
}

#[test]
fn the_shim_install_help_is_still_the_shims_own() {
    // `install` is a name `guard` and `shim` share; the guard's description
    // must not have been written over the shim's.
    let output = Command::new(env!("CARGO_BIN_EXE_kova"))
        .args(["shim", "install", "--help"])
        .env("KOVA_LANG", "en")
        .output()
        .unwrap();
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(
        stdout.contains("Write a shim for each named CLI"),
        "the shim's install help is its own: {stdout}"
    );
}

// --- exec --show -------------------------------------------------------------

#[test]
fn exec_show_prints_the_plan_and_runs_nothing() {
    // `sh -c 'exit 9'` would fail if it ran; exit 0 proves it did not.
    let dir = tempfile::tempdir().unwrap();
    let fakes = exec_fixture(dir.path());
    let accounts = dir.path().join("accounts.toml");

    let output = Command::new(env!("CARGO_BIN_EXE_kova"))
        .args(["exec", "--show", "--", "sh", "-c", "exit 9"])
        .current_dir(dir.path())
        .env("KOVA_CONFIG", &accounts)
        .env("KOVA_LANG", "en")
        .env("PATH", fakes.path())
        .output()
        .unwrap();

    assert_eq!(
        output.status.code(),
        Some(0),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(stdout.contains("GH_TOKEN"), "{stdout}");
    // R10: the plan names each variable with its fingerprint, never the value.
    assert!(
        stdout.contains(&kova::sources::fingerprint("personal-token")),
        "the fingerprint should be shown: {stdout}"
    );
    assert!(
        !stdout.contains("personal-token"),
        "the token value leaked: {stdout}"
    );
}

/// Every line on stdout goes through the CLI's language table, so `--show`
/// speaks Chinese like the rest of kova's output.
#[test]
fn exec_show_is_bilingual() {
    let dir = tempfile::tempdir().unwrap();
    let fakes = exec_fixture(dir.path());
    let accounts = dir.path().join("accounts.toml");

    let output = Command::new(env!("CARGO_BIN_EXE_kova"))
        .args(["exec", "--show", "--account", "SelfHosted", "--", "true"])
        .current_dir(dir.path())
        .env("KOVA_CONFIG", &accounts)
        .env("KOVA_LANG", "zh-CN")
        .env("PATH", fakes.path())
        .output()
        .unwrap();

    assert_eq!(
        output.status.code(),
        Some(0),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(stdout.contains("账号 SelfHosted"), "{stdout}");
    assert!(stdout.contains("在命令行上指定"), "{stdout}");
    assert!(stdout.contains("注入 GITEA_TOKEN"), "{stdout}");
    assert!(stdout.contains("清除 "), "{stdout}");
}

#[test]
fn exec_show_names_the_account_it_was_told_to_use() {
    let dir = tempfile::tempdir().unwrap();
    let fakes = exec_fixture(dir.path());
    let accounts = dir.path().join("accounts.toml");

    let output = Command::new(env!("CARGO_BIN_EXE_kova"))
        .args([
            "exec",
            "--show",
            "--account",
            "SelfHosted",
            "--",
            "sh",
            "-c",
            "exit 9",
        ])
        .current_dir(dir.path())
        .env("KOVA_CONFIG", &accounts)
        .env("KOVA_LANG", "en")
        .env("PATH", fakes.path())
        .output()
        .unwrap();

    assert_eq!(
        output.status.code(),
        Some(0),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(stdout.contains("SelfHosted"), "{stdout}");
    assert!(
        stdout.contains("command line"),
        "the reason should say the account was named: {stdout}"
    );
    assert!(stdout.contains("GITEA_TOKEN"), "{stdout}");
    assert!(
        !stdout.contains("gitea-token"),
        "the token value leaked: {stdout}"
    );
}

#[test]
fn exec_show_with_no_home_fails_without_printing_a_half_plan() {
    // Review Focus 1: a failure must not leave "inject …" lines on stdout.
    let dir = tempfile::tempdir().unwrap();

    let output = Command::new(env!("CARGO_BIN_EXE_kova"))
        .args(["exec", "--show", "--", "true"])
        .current_dir(dir.path())
        .env_remove("HOME")
        .env_remove("USERPROFILE")
        .env_remove("KOVA_CONFIG")
        .env("KOVA_LANG", "en")
        .output()
        .unwrap();

    assert_eq!(output.status.code(), Some(1));
    assert!(
        output.stdout.is_empty(),
        "stdout must stay empty: {}",
        String::from_utf8_lossy(&output.stdout)
    );
}

/// A login command is the one path `exec` runs without a plan. `--show` still
/// only prints: the promise is that the command never runs.
#[test]
fn exec_show_never_runs_a_login_command() {
    let dir = tempfile::tempdir().unwrap();
    let fakes = exec_fixture(dir.path());
    let accounts = dir.path().join("accounts.toml");

    let output = Command::new(env!("CARGO_BIN_EXE_kova"))
        .args(["exec", "--show", "--", "gh", "auth", "login"])
        .current_dir(dir.path())
        .env("KOVA_CONFIG", &accounts)
        .env("KOVA_LANG", "en")
        .env("PATH", fakes.path())
        .output()
        .unwrap();

    assert_eq!(
        output.status.code(),
        Some(0),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(stdout.contains("nothing is injected"), "{stdout}");
    assert!(
        !stdout.contains("args: auth login"),
        "the command ran: {stdout}"
    );
}

/// A token the CLI cannot supply is a failure before the plan exists, so the
/// plan is not printed in part (R8).
#[test]
fn exec_show_without_a_token_prints_nothing_at_all() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("accounts.toml"), EXEC_ACCOUNTS).unwrap();
    // No login is registered with gh, so the token cannot be read.
    let fakes = FakeTools::new();

    let output = Command::new(env!("CARGO_BIN_EXE_kova"))
        .args(["exec", "--show", "--", "true"])
        .current_dir(dir.path())
        .env("KOVA_CONFIG", dir.path().join("accounts.toml"))
        .env("KOVA_LANG", "en")
        .env("PATH", fakes.path())
        .output()
        .unwrap();

    assert_eq!(output.status.code(), Some(1));
    assert!(
        output.stdout.is_empty(),
        "stdout must stay empty: {}",
        String::from_utf8_lossy(&output.stdout)
    );
}
