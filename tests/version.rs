use std::process::Command;

/// `ci.yml` never runs on a tag, so every test run builds from a checkout and
/// must be marked as one. A release version here would mean `build.rs` has
/// started treating a working tree as a published build.
#[test]
fn a_build_from_a_checkout_says_it_is_not_a_release() {
    let output = Command::new(env!("CARGO_BIN_EXE_kova"))
        .arg("--version")
        .output()
        .unwrap();
    let stdout = String::from_utf8(output.stdout).unwrap();

    let dev = format!("kova {}-dev", env!("CARGO_PKG_VERSION"));
    assert!(stdout.starts_with(&dev), "{stdout}");
}

/// The old command name remains as a compatibility entry, running the same
/// CLI (so scripts that still call `gitwho` keep working).
#[test]
fn the_legacy_command_name_is_still_a_compatibility_entry() {
    let output = Command::new(env!("CARGO_BIN_EXE_gitwho"))
        .arg("--version")
        .output()
        .unwrap();
    let stdout = String::from_utf8(output.stdout).unwrap();
    assert!(stdout.starts_with("kova "), "{stdout}");
}

/// `kv` is the short command for the same CLI; it keeps `kova` as the
/// displayed product name and generated-wiring name.
#[test]
fn the_short_command_alias_runs_the_same_cli() {
    let output = Command::new(env!("CARGO_BIN_EXE_kv"))
        .arg("--version")
        .output()
        .unwrap();
    let stdout = String::from_utf8(output.stdout).unwrap();
    assert!(stdout.starts_with("kova "), "{stdout}");
}
