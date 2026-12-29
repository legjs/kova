use std::path::Path;

use kova::init::{self, Applied, Snippet};

mod common;
use common::FakeTools;

fn home() -> &'static Path {
    Path::new("/home/someone")
}

fn includes() -> Snippet {
    Snippet::gitconfig_include(
        Path::new("/home/someone/.config/kova/git/includes.gitconfig"),
        home(),
    )
}

#[test]
fn the_gitconfig_snippet_is_an_include_naming_the_generated_file() {
    let snippet = includes();

    assert!(snippet.contents.contains("[include]"));
    assert!(
        snippet
            .contents
            .contains("path = ~/.config/kova/git/includes.gitconfig"),
        "git expands a leading ~ in include.path, so no username is needed; got: {}",
        snippet.contents
    );
    assert!(
        !snippet.contents.contains("/home/someone"),
        "got: {}",
        snippet.contents
    );
}

/// The point of a marker is that it survives reformatting. Someone who pasted
/// the line by hand, or let an editor reindent it, must not get a second copy.
#[test]
fn an_include_added_by_hand_counts_as_already_present() {
    let snippet = includes();

    for hand_written in [
        "[include]\n    path = /home/someone/.config/kova/git/includes.gitconfig\n",
        "[include]\n    path = ~/.config/kova/git/includes.gitconfig\n",
        "[include]\n\tpath = \"~/.config/kova/git/includes.gitconfig\"\n",
    ] {
        assert!(
            snippet.is_present_in(hand_written),
            "a hand-written include of the same file must not be duplicated: {hand_written}"
        );
    }
}

#[test]
fn an_unrelated_gitconfig_does_not_count_as_wired() {
    let snippet = includes();

    let other = "[include]\n\tpath = ~/.gitconfig-common\n[user]\n\temail = you@example.com\n";

    assert!(!snippet.is_present_in(other));
}

/// A different store directory is a different install, not the same one. This
/// is what makes `KOVA_CONFIG`-based testing safe: a temp-dir run must not
/// see the real machine's wiring as already done.
#[test]
fn a_different_store_directory_is_not_the_same_wiring() {
    let snippet = includes();
    let elsewhere = "[include]\n\tpath = /tmp/other/git/includes.gitconfig\n";

    assert!(!snippet.is_present_in(elsewhere));
}

#[test]
fn a_store_outside_home_is_included_by_its_full_path() {
    let snippet = Snippet::gitconfig_include(Path::new("/opt/kova/includes.gitconfig"), home());

    assert!(
        snippet
            .contents
            .contains("path = /opt/kova/includes.gitconfig"),
        "got: {}",
        snippet.contents
    );
}

fn default_shims() -> Snippet {
    Snippet::path_export(Path::new("/home/someone/.local/share/kova/shims"), home())
}

#[test]
fn the_path_snippet_prepends_the_shim_directory() {
    let snippet = default_shims();

    assert!(
        snippet
            .contents
            .contains("\"$HOME/.local/share/kova/shims:$PATH\""),
        "the shim dir must come first, or the real gh wins; got: {}",
        snippet.contents
    );
    assert!(
        snippet
            .contents
            .lines()
            .any(|line| line.starts_with("export PATH=")),
        "the snippet must contain an export line of its own; got: {}",
        snippet.contents
    );
}

/// A dotfiles repo shared across machines cannot carry `/Users/<name>`, so the
/// line kova writes must not either.
#[test]
fn the_path_snippet_does_not_spell_out_the_home_directory() {
    let snippet = default_shims();

    assert!(
        !snippet.contents.contains("/home/someone"),
        "got: {}",
        snippet.contents
    );
}

/// The duplicate that prompted this: a line written by hand, or by an older
/// kova, names the same directory through a different spelling of HOME.
#[test]
fn a_path_line_naming_home_any_common_way_counts_as_already_present() {
    let snippet = default_shims();

    for line in [
        "export PATH=\"/home/someone/.local/share/kova/shims:$PATH\"\n",
        "export PATH=\"$HOME/.local/share/kova/shims:$PATH\"\n",
        "export PATH=\"${HOME}/.local/share/kova/shims:$PATH\"\n",
        "export PATH=~/.local/share/kova/shims:$PATH\n",
        "path=($HOME/.local/share/kova/shims $path)\n",
    ] {
        assert!(
            snippet.is_present_in(line),
            "must not be duplicated: {line}"
        );
    }
}

#[test]
fn a_path_line_for_another_directory_under_home_is_not_the_same_wiring() {
    let snippet = default_shims();

    assert!(!snippet.is_present_in("export PATH=\"$HOME/.local/bin:$PATH\"\n"));
}

/// `--shim-dir` can point anywhere; there is no `$HOME` form to write then.
#[test]
fn a_shim_directory_outside_home_is_written_as_is() {
    let snippet = Snippet::path_export(Path::new("/opt/shims"), home());

    assert!(
        snippet.contents.contains("\"/opt/shims:$PATH\""),
        "got: {}",
        snippet.contents
    );
    assert!(snippet.is_present_in("export PATH=\"/opt/shims:$PATH\"\n"));
}

#[test]
fn ensure_reports_what_it_would_do_without_writing() {
    let dir = tempfile::tempdir().unwrap();
    let rc = dir.path().join(".zshrc");
    std::fs::write(&rc, "# existing content\n").unwrap();

    let snippet = Snippet::path_export(Path::new("/opt/shims"), home());
    let applied = init::ensure(&rc, &snippet).unwrap();

    assert_eq!(applied, Applied::WouldAppend);
    assert_eq!(
        std::fs::read_to_string(&rc).unwrap(),
        "# existing content\n",
        "a dry run must not touch the file"
    );
}

/// The append itself lives in `write_with_journal` and nowhere else, so this
/// asks the one writer rather than a second copy of the rule.
#[test]
fn a_write_appends_once_and_then_says_so() {
    let store = tempfile::tempdir().unwrap();
    let dir = store.path().join(".config/kova");
    let rc = store.path().join(".zshrc");
    std::fs::write(&rc, "# existing content\n").unwrap();

    let snippet = Snippet::path_export(Path::new("/opt/shims"), home());
    let write = |at: &str| {
        kova::init::write_with_journal(
            &dir,
            &rc,
            kova::installed::Kind::ShellPath,
            &snippet.contents,
            &snippet.markers,
            at,
        )
        .unwrap()
    };

    assert!(write("2026-12-25T10:00:00Z").changed);
    let after_first = std::fs::read_to_string(&rc).unwrap();
    assert!(after_first.starts_with("# existing content\n"));
    assert!(after_first.contains("/opt/shims"));

    let second = write("2026-12-25T10:01:00Z");
    assert!(!second.changed, "the block is already there");
    assert_eq!(
        std::fs::read_to_string(&rc).unwrap(),
        after_first,
        "re-running must not append a second copy"
    );
}

/// Appending to a file that does not end in a newline would otherwise splice
/// the new line onto the end of the old one -- which, for a shell rc file, is a
/// syntax error the user did not cause.
#[test]
fn a_write_separates_itself_from_a_file_with_no_trailing_newline() {
    let store = tempfile::tempdir().unwrap();
    let dir = store.path().join(".config/kova");
    let rc = store.path().join(".zshrc");
    std::fs::write(&rc, "alias foo=bar").unwrap();

    let snippet = Snippet::path_export(Path::new("/opt/shims"), home());
    kova::init::write_with_journal(
        &dir,
        &rc,
        kova::installed::Kind::ShellPath,
        &snippet.contents,
        &snippet.markers,
        "2026-12-25T10:00:00Z",
    )
    .unwrap();

    let after = std::fs::read_to_string(&rc).unwrap();
    assert!(
        after.contains("alias foo=bar\n"),
        "the existing last line must stay intact; got:\n{after}"
    );
}

/// A missing `~/.zshrc` is a real situation (bash users, fresh containers) and
/// is not an error -- but silently creating one that a login shell may never
/// read would be the quiet wrongness this project exists to avoid. `ensure` can
/// only report it; the CLI keeps that report as a refusal even on `--write`.
#[test]
fn a_missing_file_is_reported_rather_than_created() {
    let dir = tempfile::tempdir().unwrap();
    let rc = dir.path().join(".zshrc");

    let snippet = Snippet::path_export(Path::new("/opt/shims"), home());
    let applied = init::ensure(&rc, &snippet).unwrap();

    assert_eq!(applied, Applied::FileMissing);
    assert!(!rc.exists(), "ensure must not conjure a shell rc file");
}

// --- The `kova init` command, end to end -----------------------------------
//
// A throwaway HOME, so these exercise the real decisions about where the
// gitconfig and the shell rc file live -- which the pure functions above cannot
// cover, and which are exactly what a first-time user hits.

use std::process::Command;

/// A HOME that looks like a machine someone actually uses: an existing
/// gitconfig and an existing zshrc, both of which must survive.
fn fresh_home() -> tempfile::TempDir {
    let home = tempfile::tempdir().unwrap();
    std::fs::write(home.path().join(".gitconfig"), "[user]\n\tname = Someone\n").unwrap();
    std::fs::write(home.path().join(".zshrc"), "# existing content\n").unwrap();
    home
}

fn kova(home: &Path, args: &[&str], path: &str) -> std::process::Output {
    kova_at(home, None, args, path)
}

/// A shell that has read the `PATH` line `init --write` put in its rc file:
/// the shim directory leads `PATH`.
///
/// Only for calls after the setup is complete. A fresh machine's shell has not
/// read that line yet, and simulating it there would hide the scope problem
/// `init` correctly reports until the user opens a new shell.
fn kova_wired(home: &Path, args: &[&str], path: &str) -> std::process::Output {
    kova_wired_at(home, None, args, path)
}

fn kova_wired_at(
    home: &Path,
    config: Option<&Path>,
    args: &[&str],
    path: &str,
) -> std::process::Output {
    let path = format!("{}:{path}", home.join(".local/share/kova/shims").display());
    kova_at(home, config, args, &path)
}

/// [`kova`] with `KOVA_CONFIG` named explicitly: the store can live away from
/// `~/.config/kova`, and everything kova records *about* the store has to
/// follow it there.
fn kova_at(home: &Path, config: Option<&Path>, args: &[&str], path: &str) -> std::process::Output {
    let mut command = Command::new(env!("CARGO_BIN_EXE_kova"));
    command
        .args(args)
        .env("HOME", home)
        .env("SHELL", "/bin/zsh")
        .env("PATH", path)
        // Not inherited: a developer machine has these set, and a test that
        // silently used the real store would be both wrong and dangerous.
        .env_remove("KOVA_CONFIG")
        .env_remove("KOVA_GIT_DIR")
        // Either one points git's global config away from the fake HOME, and
        // `init` asks git whether that config already includes the rules.
        .env_remove("GIT_CONFIG_GLOBAL")
        .env_remove("XDG_CONFIG_HOME");
    if let Some(config) = config {
        command.env("KOVA_CONFIG", config);
    }
    command.output().unwrap()
}

fn stdout(out: &std::process::Output) -> String {
    String::from_utf8_lossy(&out.stdout).into_owned()
}

#[test]
fn a_dry_run_on_a_virgin_machine_writes_nothing() {
    let home = fresh_home();

    let out = kova(
        home.path(),
        &["init"],
        &std::env::var("PATH").unwrap_or_default(),
    );
    let text = stdout(&out);

    assert!(out.status.success(), "a dry run is not a failure: {text}");
    assert!(text.contains("would create"), "got:\n{text}");
    assert!(
        !home.path().join(".config/kova/accounts.toml").exists(),
        "a dry run must not create the config"
    );
    assert_eq!(
        std::fs::read_to_string(home.path().join(".gitconfig")).unwrap(),
        "[user]\n\tname = Someone\n",
        "a dry run must not touch the gitconfig"
    );
}

/// The one step it cannot do for you. Generating rules from the template would
/// produce a machine that looks configured and resolves every repository to an
/// account that does not exist -- working-but-wrong (R8).
#[test]
fn the_first_write_scaffolds_the_config_and_stops() {
    let home = fresh_home();

    let out = kova(
        home.path(),
        &["init", "--write"],
        &std::env::var("PATH").unwrap_or_default(),
    );
    let text = stdout(&out);

    assert!(
        !out.status.success(),
        "an unfinished setup must exit non-zero; got:\n{text}"
    );

    let config = home.path().join(".config/kova/accounts.toml");
    assert!(config.exists(), "the config should have been scaffolded");
    assert!(
        !home.path().join(".config/kova/git").exists(),
        "no rules should be generated from a template of placeholders"
    );
    assert!(
        !std::fs::read_to_string(home.path().join(".gitconfig"))
            .unwrap()
            .contains("includes.gitconfig"),
        "nothing should be wired up before the config is real"
    );
}

/// `0700` on the directory and `0600` on the config are not hygiene. The
/// config is a redirect vector: whoever can write it can add a `match` for a
/// host they control and be handed a token.
#[cfg(unix)]
#[test]
fn the_scaffolded_store_and_config_are_owner_only() {
    use std::os::unix::fs::PermissionsExt;

    let home = fresh_home();
    kova(
        home.path(),
        &["init", "--write"],
        &std::env::var("PATH").unwrap_or_default(),
    );

    let mode = |p: std::path::PathBuf| std::fs::metadata(p).unwrap().permissions().mode() & 0o777;

    assert_eq!(mode(home.path().join(".config/kova")), 0o700);
    assert_eq!(mode(home.path().join(".config/kova/accounts.toml")), 0o600);
}

/// What the scaffold hands you must be usable as-is. If the shipped template
/// did not parse, the second `init` would fail on a file kova itself wrote.
#[test]
fn the_scaffolded_config_is_one_kova_can_read_back() {
    let home = fresh_home();
    kova(
        home.path(),
        &["init", "--write"],
        &std::env::var("PATH").unwrap_or_default(),
    );

    let text = std::fs::read_to_string(home.path().join(".config/kova/accounts.toml")).unwrap();
    kova::config::Config::parse(&text).expect("the scaffolded config must parse");
}

/// The whole promise of `init`: run it again after adding an account and it
/// changes only what changed. A second copy of either line would be a bug the
/// user has to find by reading their own dotfiles.
#[test]
fn a_completed_setup_re_runs_without_duplicating_anything() {
    let home = fresh_home();
    let path = std::env::var("PATH").unwrap_or_default();
    kova(home.path(), &["init", "--write"], &path);
    let fakes = complete_setup(home.path());

    let first = kova_wired(home.path(), &["init", "--write"], &fakes.path());
    assert!(
        first.status.success(),
        "a completed setup should pass doctor; got:\n{}",
        stdout(&first)
    );

    let gitconfig = std::fs::read_to_string(home.path().join(".gitconfig")).unwrap();
    let zshrc = std::fs::read_to_string(home.path().join(".zshrc")).unwrap();
    assert_eq!(gitconfig.matches("includes.gitconfig").count(), 1);
    assert!(
        gitconfig.contains("[user]"),
        "existing content must survive"
    );
    assert!(zshrc.contains("# existing content"));

    let second = kova_wired(home.path(), &["init", "--write"], &fakes.path());
    let text = stdout(&second);

    assert!(
        !text.contains("appended"),
        "a second run must append nothing; got:\n{text}"
    );
    assert!(
        !text.contains("only takes effect in a new shell"),
        "a re-run whose PATH line is already in effect must not repeat the new-shell hint; got:\n{text}"
    );
    assert_eq!(
        std::fs::read_to_string(home.path().join(".gitconfig")).unwrap(),
        gitconfig,
        "the gitconfig must be byte-identical after a second run"
    );
    assert_eq!(
        std::fs::read_to_string(home.path().join(".zshrc")).unwrap(),
        zshrc,
        "the shell rc must be byte-identical after a second run"
    );
}

/// On a fresh machine the shell that ran `init --write` has not read the new
/// PATH line yet, so the shims are installed but unreachable. Doctor must say
/// so, name the remedy, and the command must not report success.
#[test]
fn a_fresh_shell_is_told_the_path_line_needs_a_new_shell() {
    let home = fresh_home();
    let path = std::env::var("PATH").unwrap_or_default();
    kova(home.path(), &["init", "--write"], &path);
    let fakes = complete_setup(home.path());

    // No shim directory on PATH: this is the shell that just ran init, before
    // it has read the line init wrote into .zshrc.
    let out = kova(home.path(), &["init", "--write"], &fakes.path());
    let text = stdout(&out);
    let shims = home.path().join(".local/share/kova/shims");

    assert!(
        !out.status.success(),
        "the wiring is not active in this shell yet; got:\n{text}"
    );
    let scope_line = text
        .lines()
        .find(|line| {
            line.contains(&shims.display().to_string()) && line.contains("cannot see them")
        })
        .unwrap_or_else(|| {
            panic!("doctor must report that this terminal cannot see the wrappers; got:\n{text}")
        });
    assert!(
        scope_line.contains("new terminal")
            && scope_line.contains("~/.zshrc")
            && scope_line.contains("~/.bashrc"),
        "the problem must say what to do about it, without naming a file the shell may not have: {scope_line}"
    );
    assert!(
        text.contains("shim PATH line only takes effect in a new shell"),
        "init must end by saying the PATH line needs a new shell; got:\n{text}"
    );
}

/// A `--shim-dir` install is recorded in the journal, so doctor checks that
/// directory rather than the default one (R8: a confident conclusion about the
/// wrong directory is worse than no conclusion).
#[test]
fn doctor_checks_the_shim_directory_init_recorded() {
    let home = fresh_home();
    let path = std::env::var("PATH").unwrap_or_default();
    kova(home.path(), &["init", "--write"], &path);
    let fakes = complete_setup(home.path());
    let custom = home.path().join("opt-shims");

    let out = kova(
        home.path(),
        &["init", "--write", "--shim-dir", custom.to_str().unwrap()],
        &fakes.path(),
    );
    let text = stdout(&out);

    assert!(
        custom.join("gh").exists(),
        "the custom shim should be installed:\n{text}"
    );
    assert!(
        text.lines().any(|line| {
            line.contains(&custom.display().to_string()) && line.contains("cannot see them")
        }),
        "doctor must check the recorded shim directory, not the default; got:\n{text}"
    );
    let default = home.path().join(".local/share/kova/shims");
    assert!(
        !text.contains(&default.display().to_string()),
        "doctor must not claim the default directory is the one with shims; got:\n{text}"
    );
}

/// A machine with no `~/.zshrc` (bash users, fresh containers) gets the line
/// printed, not a file created. `ensure` cannot write, so the refusal lives in
/// the command -- and it is the behaviour a future caller must not lose along
/// with the second append implementation.
#[test]
fn a_write_reports_a_missing_rc_file_instead_of_creating_one() {
    let home = tempfile::tempdir().unwrap();
    std::fs::write(home.path().join(".gitconfig"), "[user]\n\tname = Someone\n").unwrap();
    kova(
        home.path(),
        &["init", "--write"],
        &std::env::var("PATH").unwrap_or_default(),
    );
    let fakes = complete_setup(home.path());

    let out = kova(home.path(), &["init", "--write"], &fakes.path());
    let text = stdout(&out);

    assert!(
        !home.path().join(".zshrc").exists(),
        "`init --write` must not conjure a shell rc file; got:\n{text}"
    );
    assert!(
        text.contains("missing") && text.contains("add this yourself"),
        "the missing file must be reported, with the line to paste; got:\n{text}"
    );
    assert!(
        std::fs::read_to_string(home.path().join(".gitconfig"))
            .unwrap()
            .contains("includes.gitconfig"),
        "the gitconfig that does exist is still wired up; got:\n{text}"
    );
}

#[test]
fn a_shim_path_line_already_written_with_home_is_not_added_again() {
    let home = fresh_home();
    let zshrc = "export PATH=\"$HOME/.local/share/kova/shims:$PATH\"\n";
    std::fs::write(home.path().join(".zshrc"), zshrc).unwrap();
    kova(
        home.path(),
        &["init", "--write"],
        &std::env::var("PATH").unwrap_or_default(),
    );
    let fakes = complete_setup(home.path());

    let out = kova_wired(home.path(), &["init", "--write"], &fakes.path());

    assert_eq!(
        std::fs::read_to_string(home.path().join(".zshrc")).unwrap(),
        zshrc,
        "report was:\n{}",
        stdout(&out)
    );
}

/// A gitconfig kept in a dotfiles repo often delegates to a shared file, so the
/// include can sit one file down and be spelled with `~`. git follows it, and
/// so must the check.
#[test]
fn an_include_reached_through_another_included_file_is_not_added_again() {
    let home = fresh_home();
    let gitconfig = "[include]\n\tpath = ~/.gitconfig-common\n";
    std::fs::write(home.path().join(".gitconfig"), gitconfig).unwrap();
    std::fs::write(
        home.path().join(".gitconfig-common"),
        "[include]\n    path = ~/.config/kova/git/includes.gitconfig\n",
    )
    .unwrap();
    kova(
        home.path(),
        &["init", "--write"],
        &std::env::var("PATH").unwrap_or_default(),
    );
    let fakes = complete_setup(home.path());

    let out = kova_wired(home.path(), &["init", "--write"], &fakes.path());
    let text = stdout(&out);

    assert_eq!(
        std::fs::read_to_string(home.path().join(".gitconfig")).unwrap(),
        gitconfig,
        "report was:\n{text}"
    );
    assert!(
        text.contains("identity and credential rules"),
        "the step must still be reported; got:\n{text}"
    );
}

/// Steps 1 and 2 of what `init` asks of you: a real config in place of the
/// template, and gh logged in as the login it declares. Without the second,
/// `doctor` fails, correctly.
fn complete_setup(home: &Path) -> FakeTools {
    std::fs::write(
        home.join(".config/kova/accounts.toml"),
        r#"
[defaults]
account = "Personal"
gitName = "Test Person"

[[accounts]]
name = "Personal"
provider = "github"
login = "someone"
email = "you@example.com"
match = ["github.com/someone/**"]
"#,
    )
    .unwrap();

    let fakes = FakeTools::new();
    fakes.gh_login("someone", "fake-token");
    fakes
}

/// The dist shell installer writes its receipt to
/// `${XDG_CONFIG_HOME:-~/.config}/kova/` -- kova's own store directory --
/// with a plain `mkdir -p`, so a `022` umask leaves it `0755` before kova has
/// ever run. Found by running the real installer in a Linux container: the
/// documented install, followed by `init`, failed `doctor` on permissions
/// kova never set.
#[cfg(unix)]
#[test]
fn init_tightens_a_store_directory_someone_else_created() {
    use std::os::unix::fs::PermissionsExt;

    let home = fresh_home();
    let store = home.path().join(".config/kova");

    // Exactly what the installer leaves behind.
    std::fs::create_dir_all(&store).unwrap();
    std::fs::set_permissions(&store, std::fs::Permissions::from_mode(0o755)).unwrap();
    std::fs::write(store.join("kova-receipt.json"), "{}").unwrap();

    let out = kova(
        home.path(),
        &["init", "--write"],
        &std::env::var("PATH").unwrap_or_default(),
    );
    let text = stdout(&out);

    let mode = std::fs::metadata(&store).unwrap().permissions().mode() & 0o777;
    assert_eq!(
        mode, 0o700,
        "init should have closed the store down; report was:\n{text}"
    );
    assert!(
        text.contains("tightened"),
        "and should have said so rather than fixing it silently; got:\n{text}"
    );

    // The receipt is not ours, and removing it would break `kova-update`.
    assert!(
        store.join("kova-receipt.json").exists(),
        "init must not delete the installer's receipt"
    );
}

/// A dry run reports the problem and changes nothing -- including permissions.
#[cfg(unix)]
#[test]
fn a_dry_run_does_not_tighten_anything() {
    use std::os::unix::fs::PermissionsExt;

    let home = fresh_home();
    let store = home.path().join(".config/kova");
    std::fs::create_dir_all(&store).unwrap();
    std::fs::set_permissions(&store, std::fs::Permissions::from_mode(0o755)).unwrap();

    let out = kova(
        home.path(),
        &["init"],
        &std::env::var("PATH").unwrap_or_default(),
    );

    assert_eq!(
        std::fs::metadata(&store).unwrap().permissions().mode() & 0o777,
        0o755,
        "a dry run must not change permissions"
    );
    assert!(stdout(&out).contains("would fix"), "got:\n{}", stdout(&out));
}

// --- Undoing a block, and recording the write ------------------------------
//
// `strip` is what `uninstall` removes a block with, and `write_with_journal` is
// the only writer `init` has for the two files kova does not own: a write that
// is neither backed up nor in the journal is a write that cannot be undone.

#[test]
fn stripping_a_snippet_removes_exactly_that_block() {
    let snippet = kova::init::Snippet::path_export(
        std::path::Path::new("/home/x/.local/share/kova/shims"),
        std::path::Path::new("/home/x"),
    );
    let before = format!("export FOO=1\n{}export BAR=2\n", snippet.contents);
    let after = snippet.strip(&before).expect("the block should be found");

    assert!(!after.contains("kova/shims"), "{after}");
    assert!(
        after.contains("export FOO=1") && after.contains("export BAR=2"),
        "{after}"
    );
}

#[test]
fn stripping_a_missing_snippet_says_so_instead_of_guessing() {
    let snippet = kova::init::Snippet::path_export(
        std::path::Path::new("/home/x/.local/share/kova/shims"),
        std::path::Path::new("/home/x"),
    );
    assert!(snippet.strip("export FOO=1\n").is_none());
}

#[test]
fn an_init_write_records_both_files_in_the_journal() {
    let home = tempfile::tempdir().unwrap();
    let dir = home.path().join(".config/kova");
    let gitconfig = home.path().join(".gitconfig");
    std::fs::write(&gitconfig, "# mine\n").unwrap();

    let wrote = kova::init::write_with_journal(
        &dir,
        &gitconfig,
        kova::installed::Kind::GitconfigInclude,
        "\n[include]\n\tpath = /x/includes.gitconfig\n",
        &["path = /x/includes.gitconfig".to_string()],
        "2026-12-25T10:00:00Z",
    )
    .expect("the write should succeed");

    assert!(wrote.recorded, "an outside write must be journaled");
    let journal = kova::installed::Journal::load(&dir);
    assert_eq!(
        journal.entries()[0].kind,
        kova::installed::Kind::GitconfigInclude
    );
    assert!(std::fs::read_to_string(&gitconfig)
        .unwrap()
        .starts_with("# mine\n"));
}

/// The line kova writes next to a block it did not put there is not kova's to
/// delete. An `[include]` is very often followed straight by the user's own
/// `[user]` section, with no blank line in between (Review Focus 1).
#[test]
fn stripping_keeps_the_section_that_follows_immediately() {
    let snippet = Snippet::gitconfig_include(
        Path::new("/home/x/.config/kova/git/includes.gitconfig"),
        Path::new("/home/x"),
    );
    let before = format!("# mine\n{}[user]\n\temail = a@b\n", snippet.contents);

    let after = snippet.strip(&before).expect("the block should be found");

    assert_eq!(after, "# mine\n[user]\n\temail = a@b\n");
}

/// The other section that is one line away from being mistaken for kova's own:
/// the user's `[include]`, appended straight after kova's block with no blank
/// line in between. `[include]` is a line kova writes itself, so an end-walk that
/// only asks "did kova write this line?" takes the user's header and leaves their
/// `path = ...` orphaned -- a block that stops working while the strip reports
/// success (R8, Review Focus 1).
#[test]
fn stripping_keeps_the_users_own_include_that_follows_immediately() {
    let snippet = Snippet::gitconfig_include(
        Path::new("/home/x/.config/kova/git/includes.gitconfig"),
        Path::new("/home/x"),
    );
    let before = format!(
        "# mine\n{}[include]\n\tpath = ~/.gitconfig-work\n",
        snippet.contents
    );

    let after = snippet.strip(&before).expect("the block should be found");

    assert_eq!(after, "# mine\n[include]\n\tpath = ~/.gitconfig-work\n");
}

/// Strip is what `uninstall` calls in a loop, so each call must take one block
/// and leave the file readable.
#[test]
fn stripping_twice_takes_both_copies_and_then_nothing() {
    let snippet = Snippet::gitconfig_include(
        Path::new("/home/x/.config/kova/git/includes.gitconfig"),
        Path::new("/home/x"),
    );
    let twice = format!("{}{}", snippet.contents, snippet.contents);

    let once = snippet
        .strip(&twice)
        .expect("the first block should be found");
    let gone = snippet
        .strip(&once)
        .expect("the second block should be found");

    assert_eq!(gone, "");
    assert!(snippet.strip(&gone).is_none());
}

/// A re-run of `init` is a no-op, and a no-op must not add a row: the journal
/// describes what is on the machine now, and there is nothing new to undo.
#[test]
fn a_second_write_of_the_same_block_records_nothing() {
    let home = tempfile::tempdir().unwrap();
    let dir = home.path().join(".config/kova");
    let zshrc = home.path().join(".zshrc");
    std::fs::write(&zshrc, "# existing content\n").unwrap();
    let snippet = Snippet::path_export(
        Path::new("/home/x/.local/share/kova/shims"),
        Path::new("/home/x"),
    );

    let first = kova::init::write_with_journal(
        &dir,
        &zshrc,
        kova::installed::Kind::ShellPath,
        &snippet.contents,
        &snippet.markers,
        "2026-12-25T10:00:00Z",
    )
    .unwrap();
    let second = kova::init::write_with_journal(
        &dir,
        &zshrc,
        kova::installed::Kind::ShellPath,
        &snippet.contents,
        &snippet.markers,
        "2026-12-25T10:01:00Z",
    )
    .unwrap();

    assert!(first.changed && first.recorded);
    assert!(!second.changed, "the block is already there");
    assert!(!second.recorded, "a no-op has nothing to undo");
    let journal = kova::installed::Journal::load(&dir);
    assert_eq!(journal.entries().len(), 1, "{:?}", journal.entries());
    assert_eq!(
        std::fs::read_to_string(&zshrc)
            .unwrap()
            .matches("kova/shims")
            .count(),
        1
    );
}

/// `~/.zshrc` often does not exist yet. That is not a reason to fail the write,
/// and it is not a reason to file a backup of nothing either -- an empty copy is
/// what `uninstall` would restore over a file that never existed.
#[test]
fn a_first_write_into_a_missing_file_records_no_backup() {
    let home = tempfile::tempdir().unwrap();
    let dir = home.path().join(".config/kova");
    let zshrc = home.path().join(".zshrc");

    let wrote = kova::init::write_with_journal(
        &dir,
        &zshrc,
        kova::installed::Kind::ShellPath,
        "\nexport PATH=\"/opt/shims:$PATH\"\n",
        &["/opt/shims".to_string()],
        "2026-12-25T10:00:00Z",
    )
    .expect("a missing rc file is written, not refused");

    assert!(wrote.changed && wrote.recorded);
    let journal = kova::installed::Journal::load(&dir);
    assert_eq!(journal.entries()[0].backup, None);
    assert!(std::fs::read_to_string(&zshrc)
        .unwrap()
        .contains("/opt/shims"));
}

/// R8: if the copy cannot be filed, the write does not happen. A file kova has
/// already edited and cannot put back is exactly the failure this ledger exists
/// to prevent.
#[test]
fn a_write_whose_backup_fails_changes_nothing() {
    let home = tempfile::tempdir().unwrap();
    let dir = home.path().join(".config/kova");
    let gitconfig = home.path().join(".gitconfig");
    std::fs::write(&gitconfig, "# mine\n").unwrap();
    // A file where kova's directory should be: nothing can be filed there.
    std::fs::write(home.path().join(".config"), "not a directory").unwrap();

    let err = kova::init::write_with_journal(
        &dir,
        &gitconfig,
        kova::installed::Kind::GitconfigInclude,
        "\n[include]\n\tpath = /x/includes.gitconfig\n",
        &["path = /x/includes.gitconfig".to_string()],
        "2026-12-25T10:00:00Z",
    )
    .expect_err("a backup that cannot be filed must fail the write");

    assert!(err.contains(".config"), "{err}");
    assert_eq!(
        std::fs::read_to_string(&gitconfig).unwrap(),
        "# mine\n",
        "the file must be untouched when the backup failed"
    );
}

/// A damaged journal is refused rather than replaced: saving over it would
/// throw away every earlier row, and leave the new write looking like the only
/// one kova ever made. Refused *before* the file is touched, so nothing is
/// edited that kova could not put back.
#[test]
fn a_damaged_journal_is_refused_rather_than_overwritten() {
    let home = tempfile::tempdir().unwrap();
    let dir = home.path().join(".config/kova");
    std::fs::create_dir_all(&dir).unwrap();
    let journal = dir.join("installed.toml");
    std::fs::write(&journal, "this is not a journal\n").unwrap();
    let gitconfig = home.path().join(".gitconfig");
    std::fs::write(&gitconfig, "# mine\n").unwrap();

    let err = kova::init::write_with_journal(
        &dir,
        &gitconfig,
        kova::installed::Kind::GitconfigInclude,
        "\n[include]\n\tpath = /x/includes.gitconfig\n",
        &["path = /x/includes.gitconfig".to_string()],
        "2026-12-25T10:00:00Z",
    )
    .expect_err("a damaged journal must not be silently replaced");

    assert!(err.contains("installed.toml"), "{err}");
    assert_eq!(
        std::fs::read_to_string(&journal).unwrap(),
        "this is not a journal\n",
        "the rows kova cannot read are still the only record of the earlier writes"
    );
    assert_eq!(
        std::fs::read_to_string(&gitconfig).unwrap(),
        "# mine\n",
        "a write that cannot be recorded must not happen"
    );
}

/// The payoff of the journaled write, end to end: both of the files kova edits
/// outside its own directory are recorded, with a copy of each as it was, so
/// `uninstall` has something to undo with rather than a guess to make.
#[test]
fn an_init_write_puts_both_edits_in_the_journal() {
    let home = fresh_home();
    let path = std::env::var("PATH").unwrap_or_default();
    // The first run scaffolds the config and stops on purpose; the fake tools
    // make it a completed setup so the wiring steps actually run.
    kova(home.path(), &["init", "--write"], &path);
    let fakes = complete_setup(home.path());

    let out = kova_wired(home.path(), &["init", "--write"], &fakes.path());
    let text = stdout(&out);

    let dir = home.path().join(".config/kova");
    let journal = kova::installed::Journal::load(&dir);
    assert!(!journal.damaged(), "report was:\n{text}");
    let kinds: Vec<kova::installed::Kind> = journal.entries().iter().map(|e| e.kind).collect();
    assert!(
        kinds.contains(&kova::installed::Kind::GitconfigInclude),
        "the gitconfig edit must be journaled; got {kinds:?} in:\n{text}"
    );
    assert!(
        kinds.contains(&kova::installed::Kind::ShellPath),
        "the shell rc edit must be journaled; got {kinds:?} in:\n{text}"
    );
    assert!(
        kinds.contains(&kova::installed::Kind::Shim),
        "the shims `init` wrote must be journaled too, or nothing can delete them; \
         got {kinds:?} in:\n{text}"
    );

    let include = journal
        .entries()
        .iter()
        .find(|entry| entry.kind == kova::installed::Kind::GitconfigInclude)
        .unwrap();
    let backup = include
        .backup
        .clone()
        .expect("the gitconfig existed, so it was copied before it was edited");
    assert_eq!(
        std::fs::read_to_string(dir.join(&backup)).unwrap(),
        "[user]\n\tname = Someone\n",
        "the copy must be the file as it was before kova appended to it"
    );
    let marker = include
        .marker
        .clone()
        .expect("a row without a marker cannot be undone");
    assert!(
        std::fs::read_to_string(home.path().join(".gitconfig"))
            .unwrap()
            .contains(&marker),
        "the recorded marker must be a string that is really in the file; got {marker}"
    );
}

/// The journal has to land in the directory `uninstall` will read it from, and
/// `KOVA_CONFIG` moves that directory. A row filed under `~/.config/kova` while
/// the store lives somewhere else is a write that touched a file and recorded
/// nothing anyone will look at -- the exact failure the journal exists to
/// prevent (R8). This is why the journal directory is a parameter of
/// `write_with_journal` and not something derived from `HOME`.
#[test]
fn the_journal_follows_kova_config() {
    let home = fresh_home();
    let elsewhere = tempfile::tempdir().unwrap();
    let config = elsewhere.path().join("accounts.toml");
    std::fs::create_dir_all(home.path().join(".config/kova")).unwrap();
    let fakes = complete_setup(home.path());
    // The store, moved out of `~/.config/kova` -- journal and all.
    std::fs::copy(home.path().join(".config/kova/accounts.toml"), &config).unwrap();

    let out = kova_wired_at(
        home.path(),
        Some(&config),
        &["init", "--write"],
        &fakes.path(),
    );
    let text = stdout(&out);

    let journal = kova::installed::Journal::load(elsewhere.path());
    assert!(!journal.damaged(), "report was:\n{text}");
    let kinds: Vec<kova::installed::Kind> = journal.entries().iter().map(|e| e.kind).collect();
    assert!(
        kinds.contains(&kova::installed::Kind::GitconfigInclude)
            && kinds.contains(&kova::installed::Kind::ShellPath),
        "both edits must be recorded beside the config KOVA_CONFIG names; \
         got {kinds:?} in:\n{text}"
    );
    assert!(
        !home.path().join(".config/kova/installed.toml").exists(),
        "the row must not be filed under HOME when KOVA_CONFIG points elsewhere:\n{text}"
    );
    // The copy went with the row: a relative backup path is only resolvable
    // against the directory that holds the journal.
    let include = journal
        .entries()
        .iter()
        .find(|entry| entry.kind == kova::installed::Kind::GitconfigInclude)
        .expect("the gitconfig row");
    let backup = include.backup.clone().expect("the gitconfig was copied");
    assert_eq!(
        std::fs::read_to_string(elsewhere.path().join(&backup)).unwrap(),
        "[user]\n\tname = Someone\n",
        "the copy must sit beside the journal"
    );
}

/// The guard is deliberately not installed by `init`, which makes this line the
/// only place it is mentioned -- and `--write` is the path people actually run,
/// so a hint printed only on the dry run is a hint nobody sees.
#[test]
fn init_write_prints_the_guard_hint_too() {
    let home = fresh_home();
    kova(
        home.path(),
        &["init", "--write"],
        &std::env::var("PATH").unwrap_or_default(),
    );
    let fakes = complete_setup(home.path());

    let out = kova_wired(home.path(), &["init", "--write"], &fakes.path());
    let text = stdout(&out);
    assert!(out.status.success(), "{text}");

    let hint = text
        .find("`kova guard install`")
        .unwrap_or_else(|| panic!("`init --write` must mention the guard: {text}"));
    assert!(
        text[hint..].contains('['),
        "the hint comes before doctor's own report: {text}"
    );
}

/// The acceptance criterion the spec names: `init --write` then
/// `uninstall --write` puts both files back to the bytes they had -- and the
/// lines a person added in between stay.
///
/// This is the seam no other test crosses: `init` writes the wiring with a `~`
/// spelling (`$HOME` in the rc file) and `uninstall` rebuilds that exact block
/// from what it finds in the file. A regression on either side shows up here and
/// nowhere else.
#[test]
fn init_write_then_uninstall_write_returns_the_files_to_their_bytes() {
    let home = fresh_home();
    kova(
        home.path(),
        &["init", "--write"],
        &std::env::var("PATH").unwrap_or_default(),
    );
    let fakes = complete_setup(home.path());
    let gitconfig = home.path().join(".gitconfig");
    let zshrc = home.path().join(".zshrc");
    let before = (
        std::fs::read_to_string(&gitconfig).unwrap(),
        std::fs::read_to_string(&zshrc).unwrap(),
    );

    let init = kova_wired(home.path(), &["init", "--write"], &fakes.path());
    assert!(init.status.success(), "{}", stdout(&init));

    let wired = std::fs::read_to_string(&gitconfig).unwrap();
    assert!(
        wired.contains("path = ~/"),
        "the block is written with a `~` spelling, which is the one uninstall has to rebuild: {wired}"
    );
    assert!(
        std::fs::read_to_string(&zshrc).unwrap().contains("$HOME/"),
        "the PATH line is written with `$HOME`"
    );

    // What a person does next: adds their own lines, in both files.
    std::fs::write(&gitconfig, format!("{wired}[alias]\n\tco = checkout\n")).unwrap();
    let rc = std::fs::read_to_string(&zshrc).unwrap();
    std::fs::write(&zshrc, format!("{rc}alias gs='git status'\n")).unwrap();

    let out = kova_wired(home.path(), &["uninstall", "--write"], &fakes.path());
    let text = stdout(&out);
    assert!(out.status.success(), "{text}");

    assert_eq!(
        std::fs::read_to_string(&gitconfig).unwrap(),
        format!("{}[alias]\n\tco = checkout\n", before.0),
        "kova's block came out and the user's line stayed: {text}"
    );
    assert_eq!(
        std::fs::read_to_string(&zshrc).unwrap(),
        format!("{}alias gs='git status'\n", before.1),
        "kova's PATH line came out and the user's line stayed: {text}"
    );
}

/// The same seam on the layout `gitconfig_path` picks when it can: with
/// `~/.config/git/config` present (macOS, `XDG_CONFIG_HOME` unset), that is the
/// file `init` writes kova's block into -- so that is the file `uninstall` has
/// to read when the journal is gone. A pre-ledger install on this layout is
/// exactly the case a scan that only looked at `~/.gitconfig` reported as
/// "nothing found" while the machine was still wired.
#[test]
fn init_writes_the_git_config_under_dot_config_and_uninstall_finds_it_without_a_journal() {
    let home = fresh_home();
    let git_config = home.path().join(".config/git/config");
    std::fs::create_dir_all(git_config.parent().unwrap()).unwrap();
    std::fs::write(&git_config, "[user]\n\tname = Someone\n").unwrap();

    kova(
        home.path(),
        &["init", "--write"],
        &std::env::var("PATH").unwrap_or_default(),
    );
    let fakes = complete_setup(home.path());
    let out = kova_wired(home.path(), &["init", "--write"], &fakes.path());
    let text = stdout(&out);
    assert!(out.status.success(), "{text}");

    let wired = std::fs::read_to_string(&git_config).unwrap();
    assert!(
        wired.contains("includes.gitconfig"),
        "init wrote its block into ~/.config/git/config, the file gitconfig_path picks: {wired}"
    );
    assert_eq!(
        std::fs::read_to_string(home.path().join(".gitconfig")).unwrap(),
        "[user]\n\tname = Someone\n",
        "and not into ~/.gitconfig: {text}"
    );

    // An install from before the ledger: the rows are gone, the block is not.
    std::fs::remove_file(home.path().join(".config/kova/installed.toml")).unwrap();

    let out = kova_wired(home.path(), &["uninstall", "--write"], &fakes.path());
    let text = stdout(&out);
    assert!(out.status.success(), "{text}");
    assert_eq!(
        std::fs::read_to_string(&git_config).unwrap(),
        "[user]\n\tname = Someone\n",
        "the block in ~/.config/git/config came out: {text}"
    );
    assert!(
        text.contains("judged from the files themselves"),
        "and the list says where it came from: {text}"
    );
}
