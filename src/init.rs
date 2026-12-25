//! The two lines kova cannot generate for you.
//!
//! Everything else it writes lives inside its own directory, where re-running
//! is free and uninstalling is deleting a directory. These two do not: one line
//! in your gitconfig and one in your shell rc file are what connect that
//! directory to anything. They are also the two steps of the manual install
//! that were most often got wrong.
//!
//! So they are handled with more care than the generated files:
//!
//! - **Presence is decided by a marker, not by an exact string.** Someone who
//!   pasted the line by hand, or let an editor reindent it, must not end up
//!   with two.
//! - **The dry run creates nothing.** A missing `~/.zshrc` is reported by
//!   [`ensure`], not conjured -- writing one that a login shell may never read
//!   is exactly the kind of quiet wrongness this project exists to avoid (R8).
//!   [`write_with_journal`], which is what a real run uses, takes a missing
//!   target as empty content: a first install into a file that is not there yet
//!   is a real situation, and it records no backup of nothing.
//! - **Appending never splices.** A file with no trailing newline gets one
//!   first, so the last existing line survives.
//! - **Every write is copied and recorded before the first byte changes.** The
//!   copy goes to `<config dir>/backups/<timestamp>/` and the row to
//!   `<config dir>/installed.toml`; a write kova cannot undo is a write it does
//!   not make. The config directory is the caller's to name, because it is the
//!   same directory `uninstall` reads the journal from -- one that honours
//!   `KOVA_CONFIG`. [`Snippet::strip`] is the inverse, and it is what
//!   `uninstall` runs.

use std::path::Path;

use crate::cli_i18n::tf;
use crate::installed::{self, Entry, Journal, Kind};

/// A line to be added to a file kova does not own.
pub struct Snippet {
    /// The exact text to append, newline-terminated.
    ///
    /// It opens with a blank line on purpose: the block must not splice onto
    /// the last line of whatever was already there. [`Snippet::strip`] takes
    /// that separator back out with the block, so an init/uninstall round trip
    /// returns the file to the bytes it had.
    pub contents: String,
    /// Distinctive substrings, any one of which anywhere in the file means this
    /// is already wired.
    ///
    /// Each names one specific directory, which is what makes it distinctive:
    /// two installs pointing at different store directories are genuinely
    /// different wiring, and a temp-directory test run must not mistake the
    /// real machine's line for its own. A `$HOME`-relative spelling stays
    /// specific because the file it is found in sits in that same HOME.
    pub markers: Vec<String>,
    /// What this line is for, in a few words, for the report.
    pub purpose: &'static str,
}

impl Snippet {
    /// The one line that connects your gitconfig to everything kova
    /// generates -- identity rules and credential sections alike.
    ///
    /// Written as `~/...` when the file is under `home`: git expands a leading
    /// `~` in `include.path`, though not `$HOME`.
    pub fn gitconfig_include(includes: &Path, home: &Path) -> Snippet {
        let absolute = includes.display().to_string();
        let (path, markers) = match relative_to(includes, home) {
            Some(relative) => {
                let path = format!("~/{relative}");
                (path.clone(), vec![absolute, path])
            }
            None => (absolute.clone(), vec![absolute]),
        };
        Snippet {
            contents: format!(
                "\n# Added by `kova init`. Identity and credential rules,\n\
                 # generated from ~/.config/kova/accounts.toml.\n\
                 [include]\n\tpath = {path}\n"
            ),
            markers,
            purpose: "identity and credential rules",
        }
    }

    /// Put the shims ahead of the real `gh` and `tea`.
    ///
    /// This belongs at the **end** of `~/.zshrc`, not in `~/.zshenv`. `.zshrc`
    /// prepends a dozen or more entries of its own -- Homebrew among them --
    /// so anything set in `.zshenv` ends up buried and the real binary wins.
    ///
    /// A shim directory under `home` is written as `$HOME/...`, so an rc file
    /// kept in a dotfiles repo does not carry one machine's username, and is
    /// recognised however HOME was spelled when someone wrote it by hand.
    pub fn path_export(shim_dir: &Path, home: &Path) -> Snippet {
        let absolute = shim_dir.display().to_string();
        let (path, markers) = match relative_to(shim_dir, home) {
            Some(relative) => {
                let path = format!("$HOME/{relative}");
                let markers = vec![
                    absolute,
                    path.clone(),
                    format!("${{HOME}}/{relative}"),
                    format!("~/{relative}"),
                ];
                (path, markers)
            }
            None => (absolute.clone(), vec![absolute]),
        };
        Snippet {
            contents: format!(
                "\n# Added by `kova init`. Must stay ahead of the real gh/tea,\n\
                 # so keep it at the end of this file.\n\
                 export PATH=\"{path}:$PATH\"\n"
            ),
            markers,
            purpose: "shims ahead of the real CLIs on PATH",
        }
    }

    pub fn is_present_in(&self, contents: &str) -> bool {
        self.markers
            .iter()
            .any(|marker| contents.contains(marker.as_str()))
    }

    /// The file with this block taken out, or `None` when it is not there.
    ///
    /// The block is *found* by marker, exactly as [`Snippet::is_present_in`]
    /// finds it, but its *extent* comes from [`Snippet::contents`]: the marker
    /// line plus the contiguous run of lines around it that are, ignoring
    /// indentation, lines kova wrote. Deleting "to the next blank line" instead
    /// would be one line too many here, and it is the wrong line -- an
    /// `[include]` is very often followed straight by the user's own `[user]`
    /// section with no blank line between them, and a strip that takes a line
    /// it did not write is worse than one that reports it could not find its
    /// block (R8, Review Focus 1).
    ///
    /// The blank line the block opens with goes with it: it is the separator
    /// that kept the append from splicing, so taking the block out and leaving
    /// it would add a blank line on every init/uninstall round trip.
    ///
    /// `None` means "this file does not have my block", which is a fact the
    /// caller can report; it is never an empty string standing in for one.
    pub fn strip(&self, contents: &str) -> Option<String> {
        let lines: Vec<&str> = contents.split_inclusive('\n').collect();
        let mine: Vec<&str> = self
            .contents
            .lines()
            .map(str::trim)
            .filter(|line| !line.is_empty())
            .collect();

        let marker_at = lines.iter().position(|line| {
            self.markers
                .iter()
                .any(|marker| line.contains(marker.as_str()))
        })?;

        // The header kova writes sits above the marker line, so the block starts
        // there; the body may have more than one line below it, so it ends at the
        // first line that is not kova's.
        let mut start = marker_at;
        while start > 0 && mine.contains(&lines[start - 1].trim()) {
            start -= 1;
        }
        let mut end = marker_at + 1;
        while end < lines.len() && mine.contains(&lines[end].trim()) {
            end += 1;
        }

        // Only when what was found is kova's own text: a hand-written spelling of
        // the same wiring is not a block with a separator of kova's above it.
        let is_ours = mine.contains(&lines[marker_at].trim());
        if is_ours
            && self.contents.starts_with('\n')
            && start > 0
            && lines[start - 1].trim().is_empty()
        {
            start -= 1;
        }

        Some(
            lines[..start]
                .iter()
                .chain(lines[end..].iter())
                .copied()
                .collect(),
        )
    }
}

fn relative_to(path: &Path, home: &Path) -> Option<String> {
    let relative = path.strip_prefix(home).ok()?;
    (!relative.as_os_str().is_empty()).then(|| relative.display().to_string())
}

/// What `ensure` did, or would have done.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Applied {
    AlreadyPresent,
    Appended,
    WouldAppend,
    /// The file does not exist. Deliberately not an error, and deliberately not
    /// a creation -- see the module docs.
    FileMissing,
}

/// Add `snippet` to `path` unless it is already there.
///
/// `write == false` reports without touching anything, matching `sync` and
/// `mcp sync`: these files belong to the user, so the default is to say what
/// would happen.
pub fn ensure(path: &Path, snippet: &Snippet, write: bool) -> std::io::Result<Applied> {
    let contents = match std::fs::read_to_string(path) {
        Ok(contents) => contents,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Applied::FileMissing),
        Err(e) => return Err(e),
    };

    if snippet.is_present_in(&contents) {
        return Ok(Applied::AlreadyPresent);
    }

    if !write {
        return Ok(Applied::WouldAppend);
    }

    // Read-modify-write rather than an append handle: the newline fix needs to
    // know how the file currently ends, and these files are a few kilobytes.
    let mut updated = contents;
    if !updated.is_empty() && !updated.ends_with('\n') {
        updated.push('\n');
    }
    updated.push_str(&snippet.contents);
    // Through the same writer the journaled path uses: a `~/.zshrc` that is a
    // symlink into a dotfiles repo must not become a regular file here, and a
    // crash mid-write must not leave half a shell rc file. No backup and no row
    // on this path -- that is `write_with_journal`, and it is what `init` calls.
    installed::write_atomic(path, &updated).map_err(std::io::Error::other)?;

    Ok(Applied::Appended)
}

/// What [`write_with_journal`] did.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Wrote {
    /// Whether the file's bytes changed.
    pub changed: bool,
    /// Whether a row was added to the journal.
    ///
    /// Always `false` when nothing changed: the marker was already in the file,
    /// so there is nothing new to undo, and a second row for the same block
    /// would be a second thing for `uninstall` to try to remove.
    pub recorded: bool,
}

/// Append `contents` to `path` unless one of `markers` is already in it, filing
/// the copy and the journal row that make the write undoable.
///
/// The order is the whole reason this is a function and not three lines at each
/// call site:
///
/// 1. read the file, and stop if a marker is already there -- a re-run of
///    `init` writes nothing and records nothing;
/// 2. read the journal, and stop if it cannot be read -- a write that could not
///    be recorded must not happen at all;
/// 3. copy the file into `dir/backups/<at>/`, **before** the first byte
///    changes, so the copy is the file as it was;
/// 4. write through [`installed::write_atomic`], which follows a dotfiles
///    symlink and gives the file back the mode it already had;
/// 5. record it in `dir/installed.toml`.
///
/// A missing target is empty content, recorded with no backup. A copy of nothing
/// is not an undo -- restoring it would write an empty file over one that never
/// existed -- so a first install into a `~/.zshrc` that is not there yet records
/// the path and nothing else.
///
/// `dir` is the directory the journal lives in, and it is a parameter rather
/// than something derived from `home` here: it has to be the *same* directory
/// `uninstall` reads [`Journal::load`] from, and that one honours `KOVA_CONFIG`.
/// A row filed under `~/.config/kova` while the store lives elsewhere is a write
/// that touched a file and recorded nothing anyone will look at -- the failure
/// this ledger exists to prevent (R8). Nothing here reads the environment.
///
/// Every failure is returned, and a failure after step 4 says so in as many
/// words: the file has changed and there is no row pointing at the copy, which
/// is a state the user has to be told about rather than left to discover (R8).
pub fn write_with_journal(
    dir: &Path,
    path: &Path,
    kind: Kind,
    contents: &str,
    markers: &[String],
    at: &str,
) -> Result<Wrote, String> {
    let (existing, present) = match std::fs::read_to_string(path) {
        Ok(existing) => (existing, true),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => (String::new(), false),
        // Not UTF-8, or unreadable. Appending to bytes kova could not read would
        // be appending to a guess about what is in them (Review Focus 4).
        Err(error) => {
            return Err(tf(
                "cannot read {}: {}",
                "无法读取 {}：{}",
                &[&path.display(), &error],
            ))
        }
    };

    if markers
        .iter()
        .any(|marker| existing.contains(marker.as_str()))
    {
        return Ok(Wrote {
            changed: false,
            recorded: false,
        });
    }

    // A journal that cannot be read is refused, not replaced: saving over it
    // would throw away every earlier row, and leave this write looking like the
    // only one kova ever made. Checked before the write, so the common case
    // leaves the file untouched instead of editing it and then failing.
    let mut journal = Journal::load(dir);
    if journal.damaged() {
        return Err(tf(
            "cannot record the write to {}: {} is not a readable journal; \
             move it aside and re-run",
            "无法记账，因此没有写入 {}：{} 不是可读的 journal；请把它移开再重跑",
            &[&path.display(), &installed::journal_path(dir).display()],
        ));
    }

    // Before the write, never after: a file kova has already edited and cannot
    // put back is the failure this ledger exists to prevent.
    let backup = if present {
        Some(installed::backup(dir, path, at)?)
    } else {
        None
    };

    let mut updated = existing;
    if !updated.is_empty() && !updated.ends_with('\n') {
        updated.push('\n');
    }
    updated.push_str(contents);
    installed::write_atomic(path, &updated)?;

    // A marker that is actually in the bytes just written. `markers[0]` is often
    // the absolute spelling while the block is written with the `~`/`$HOME` one,
    // and a row naming a string no file contains is a row an uninstall searching
    // for it finds nothing for.
    let marker = markers
        .iter()
        .find(|marker| updated.contains(marker.as_str()))
        .cloned();

    journal.record(Entry {
        kind,
        path: path.to_path_buf(),
        marker,
        at: at.to_string(),
        backup,
    });
    journal.save(dir).map_err(|error| {
        tf(
            "wrote {} but could not record it: {}",
            "已写入 {}，但记账失败：{}",
            &[&path.display(), &error],
        )
    })?;

    Ok(Wrote {
        changed: true,
        recorded: true,
    })
}

/// What `ensure_owner_only` found, or would have done.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    AlreadyOwnerOnly,
    Tightened,
    WouldTighten,
    /// A platform that cannot express it. `doctor` reports the gap instead.
    NotApplicable,
}

/// Close the store directory down to `0700`, even if something else created it.
///
/// `init` creates the directory 0700 itself, and only tightens one it finds
/// looser -- an explicit setup command, run deliberately, on kova's own
/// directory, where `doctor` otherwise just prints `chmod 700` and waits.
///
/// This is not hypothetical. dist's shell installer writes its receipt to
/// `${XDG_CONFIG_HOME:-~/.config}/kova/` -- the same directory -- with a
/// plain `mkdir -p`, so the ubiquitous `022` umask leaves it `0755` *before
/// kova has run at all*. Following the recommended install and then running
/// `init` would fail `doctor` on permissions kova never set.
pub fn ensure_owner_only(dir: &Path, write: bool) -> std::io::Result<Mode> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;

        let mode = std::fs::metadata(dir)?.permissions().mode() & 0o777;
        if mode == 0o700 {
            return Ok(Mode::AlreadyOwnerOnly);
        }
        if !write {
            return Ok(Mode::WouldTighten);
        }
        std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o700))?;
        Ok(Mode::Tightened)
    }

    #[cfg(not(unix))]
    {
        let _ = (dir, write);
        Ok(Mode::NotApplicable)
    }
}

/// The starting `accounts.toml`, shipped in the binary.
///
/// The same bytes as `docs/accounts.toml.example`, so the test that parses that
/// file also covers what `init` scaffolds. Keep `docs/accounts.toml.example`
/// out of any `exclude` list in `Cargo.toml` -- excluding it breaks this
/// `include_str!` at compile time, which at least fails loudly.
pub const TEMPLATE: &str = include_str!("../docs/accounts.toml.example");
