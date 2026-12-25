//! Undoing what kova wrote outside its own directory.
//!
//! The journal says *what* was written, *where*, and *where the copy went*; the
//! files themselves say *whether it is still there*. This module is the other
//! half of [`crate::installed`]: one produces rows, this one consumes them, and
//! the pair is what makes "uninstall" a fact rather than a guess.
//!
//! Four rules shape it:
//!
//! - **Dry run by default.** [`plan`] reads nothing but the journal and
//!   [`apply`] writes nothing unless `write` is true: these are the user's
//!   files, and a command that edits them because it was run is a command
//!   nobody runs to look.
//! - **Undo is "remove the block", not "restore the backup".** Everything the
//!   user added after installing must survive, so the two file kinds that carry
//!   a block go through [`Snippet::strip`] -- the same function `init` writes
//!   against -- and only that block comes out. The one exception is an MCP
//!   rewrite, whose whole purpose was to replace a value inside a JSON document
//!   kova does not otherwise understand: there the filed copy is the undo, and
//!   it is written back only while kova's own rewrite is still in the file.
//! - **Anything not undone is reported, not skipped** (R8). A file that is not
//!   UTF-8, a copy that is gone, a row without a marker: each becomes a
//!   [`Outcome::NeedsManual`] naming what the user has to do, the command
//!   carries on with the rest, and the summary at the end says how many are
//!   left. Nothing here writes bytes it could not read.
//! - **A repository's hook is guard's.** [`Kind::Hook`] is never removed here:
//!   it points at `kova guard remove`, because a global command deleting a file
//!   inside someone's repository is the failure this whole branch exists to
//!   prevent.
//!
//! The journal directory is the caller's (it is the one that honours
//! `KOVA_CONFIG`), never something derived from `HOME`: rows are read and
//! backups resolved from the same directory they were filed in.

use std::path::{Component, Path, PathBuf};

use crate::cli_i18n::{t, tf};
use crate::init::Snippet;
use crate::installed::{self, Entry, Journal, Kind};

/// One thing to undo, and how it went.
#[derive(Debug, Clone)]
pub struct Item {
    /// What would be undone, in a phrase that names the file.
    pub what: String,
    /// How it went. [`Outcome::Pending`] until [`apply`] has been asked to write.
    pub outcome: Outcome,
    /// The row this item came from: what to forget once it is undone.
    ///
    /// Private on purpose. An `Item` is a decision about one row of the
    /// journal, and nothing outside this module has a row to hand it -- the only
    /// way to get one is [`plan`], which is also the only place that decides
    /// what `what` and `outcome` say.
    entry: Entry,
}

/// What happened to one [`Item`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Outcome {
    /// Nothing has been done yet. A dry run leaves every item here.
    Pending,
    /// Undone.
    Removed,
    /// There was nothing left to undo -- the file is gone, or the block is not
    /// in it. Not a failure: someone (or a previous run) already did this.
    AlreadyGone,
    /// Not undone, and why, in words that say what to do instead.
    NeedsManual(String),
}

/// What the journal itself has to say before any row is read.
///
/// The two empty journals are different facts and must not read the same (R8):
/// no journal at all means "kova has written nothing outside its directory",
/// while a journal that cannot be read means "kova does not know what it wrote,
/// and will not write over the only record of it".
///
/// `None` when the journal has rows and there is nothing to add.
pub fn journal_note(dir: &Path, journal: &Journal) -> Option<String> {
    let path = installed::journal_path(dir).display().to_string();
    if journal.damaged() {
        return Some(tf(
            "kova cannot read {} (the journal), so it cannot say what it wrote: \
             check your gitconfig, your shell rc file and your MCP configs by hand. \
             It will not write over that file",
            "kova 读不了 {}（记账文件），因此说不清自己写过什么：请手动检查你的 \
             gitconfig、shell rc 文件与 MCP 配置。它不会覆写这个文件",
            &[&path],
        ));
    }
    journal.entries().is_empty().then(|| {
        tf(
            "the journal at {} is empty: kova has nothing recorded outside its own directory",
            "{} 的记账文件是空的：kova 在自己目录之外没有任何写入记录",
            &[&path],
        )
    })
}

/// The list of what [`apply`] would undo, in journal order.
///
/// Reads the journal and kova's own `backups/` directory, and nothing else: a
/// dry run that read the user's files would be deciding from bytes it is not
/// allowed to act on, and a list that can be wrong is worse than a list that is
/// short. Whether the block is still in the file is answered by [`apply`],
/// which is the one that has to touch it.
///
/// Two rows are decided here rather than in `apply`, because nothing about the
/// user's files can change the answer:
///
/// - a hook, which this command never removes;
/// - an MCP rewrite with no copy filed, or whose copy is gone from `dir` --
///   either way there is nothing to put back.
pub fn plan(dir: &Path, journal: &Journal) -> Vec<Item> {
    journal
        .entries()
        .iter()
        .map(|entry| {
            let outcome = match entry.kind {
                // The one thing this command will not touch: a repository's hook
                // belongs to `guard`, and deleting it from a global command is
                // the failure this branch exists to prevent.
                Kind::Hook => Outcome::NeedsManual(
                    t(
                        "run `kova guard remove` in that repository",
                        "请在那个仓库里运行 `kova guard remove`",
                    )
                    .to_string(),
                ),
                Kind::McpRewrite => match &entry.backup {
                    None => Outcome::NeedsManual(
                        t(
                            "no copy of the file was filed when it was rewritten, so the \
                             original command cannot be restored by kova",
                            "改写时没有留存文件副本，因此 kova 无法还原原来的 command",
                        )
                        .to_string(),
                    ),
                    Some(backup) => match filed_copy(dir, backup) {
                        None => copy_outside(dir, backup),
                        Some(copy) if !copy.is_file() => Outcome::NeedsManual(tf(
                            "the copy at {} is gone, so there is nothing to restore",
                            "{} 的副本已经不在了，没有可还原的内容",
                            &[&copy.display()],
                        )),
                        Some(_) => Outcome::Pending,
                    },
                },
                _ => Outcome::Pending,
            };
            Item {
                what: describe(entry),
                outcome,
                entry: entry.clone(),
            }
        })
        .collect()
}

/// Undo the pending items, or (with `write` false) print what would be undone.
///
/// Each item is printed as it is decided, so a run that stops halfway has
/// already said what it did. A dry run leaves every outcome [`Outcome::Pending`]
/// and touches nothing: the printed lines are the list, and the summary in the
/// caller says nothing was written.
///
/// The journal is forgotten item by item and saved **once**, at the end: a
/// crash between two files must not leave rows gone for writes that are still
/// there. A journal that could not be read is never saved -- replacing it with
/// the empty set would throw away the only record of writes that are still on
/// the machine (the same rule [`installed::rewrite_with_journal`] follows on the
/// way in).
///
/// `dir` is the journal's directory, and it is the caller's for the same reason
/// it is in `init` and `mcp`: the rows are read from, and the copies resolved
/// against, the directory they were filed in.
pub fn apply(items: &mut [Item], dir: &Path, write: bool) -> Result<(), String> {
    let mut journal = Journal::load(dir);
    let mut forgotten = false;

    for item in items.iter_mut() {
        if write && item.outcome == Outcome::Pending {
            item.outcome = undo(item, dir);
        }
        report(item);
        if write && matches!(item.outcome, Outcome::Removed | Outcome::AlreadyGone) {
            journal.forget(item.entry.kind, &item.entry.path);
            forgotten = true;
        }
    }

    if forgotten && !journal.damaged() {
        journal.save(dir)?;
    }
    Ok(())
}

/// One line per item, in every mode: a silent item is indistinguishable from a
/// skipped one.
fn report(item: &Item) {
    println!(
        "{}",
        match &item.outcome {
            Outcome::Pending => tf("would remove {}", "将撤销 {}", &[&item.what]),
            Outcome::Removed => tf("removed {}", "已撤销 {}", &[&item.what]),
            Outcome::AlreadyGone => tf("already gone: {}", "已经不在了：{}", &[&item.what]),
            Outcome::NeedsManual(reason) => tf(
                "needs a manual step: {} ({})",
                "需要手动处理：{}（{}）",
                &[&item.what, reason],
            ),
        }
    );
}

/// How the row describes itself: the kind of write, and the file it is in.
fn describe(entry: &Entry) -> String {
    let path = entry.path.display();
    match entry.kind {
        Kind::GitconfigInclude => tf(
            "the `[include]` block in {}",
            "{} 里的 `[include]` 段",
            &[&path],
        ),
        Kind::ShellPath => tf("the PATH line in {}", "{} 里的 PATH 行", &[&path]),
        Kind::McpRewrite => tf("the MCP rewrite in {}", "{} 里的 MCP 改写", &[&path]),
        Kind::Shim => tf("the shim {}", "包装脚本 {}", &[&path]),
        Kind::Hook => tf("the hook in {}", "{} 里的 hook", &[&path]),
    }
}

/// Do one item's work. Only ever called when the item is [`Outcome::Pending`].
fn undo(item: &Item, dir: &Path) -> Outcome {
    let entry = &item.entry;
    match entry.kind {
        Kind::GitconfigInclude | Kind::ShellPath => undo_block(entry),
        Kind::McpRewrite => undo_rewrite(entry, dir),
        Kind::Shim => undo_shim(&entry.path),
        // Never reached: `plan` already answers this one, and nothing here may
        // delete a file inside a repository kova does not own.
        Kind::Hook => Outcome::NeedsManual(
            t(
                "run `kova guard remove` in that repository",
                "请在那个仓库里运行 `kova guard remove`",
            )
            .to_string(),
        ),
    }
}

/// Take kova's block out of a file kova does not own, leaving the rest byte for
/// byte.
///
/// A block that appears twice is removed twice -- a hand-edited duplicate is
/// still kova's block, and leaving one behind would be an uninstall that
/// half-worked (Review Focus 1). [`Snippet::strip`] returns `None` once there is
/// nothing left to find, so the loop is also the answer to "how many were
/// there".
fn undo_block(entry: &Entry) -> Outcome {
    let path = &entry.path;
    let existing = match std::fs::read_to_string(path) {
        Ok(existing) => existing,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Outcome::AlreadyGone,
        // Not UTF-8, or unreadable. Rewriting bytes kova could not read is
        // rewriting a guess about what is in them (Review Focus 4).
        Err(error) => {
            return Outcome::NeedsManual(tf(
                "{} could not be read ({}), so it was left exactly as it is",
                "无法读取 {}（{}），因此保持原样未动",
                &[&path.display(), &error],
            ))
        }
    };

    let Some(marker) = entry.marker.as_deref() else {
        return Outcome::NeedsManual(tf(
            "the journal recorded no marker for {}, so kova cannot tell which block \
             it wrote; remove it by hand",
            "记账里没有 {} 的 marker，kova 无法判断自己写的是哪一段；请手动删除",
            &[&path.display()],
        ));
    };

    // The block is not in the file: either the user took it out by hand or a
    // previous run did. Nothing to write, and the row is stale rather than
    // undone -- `apply` forgets it either way.
    let Some(snippet) = snippet_for(entry.kind, &existing, marker) else {
        return Outcome::AlreadyGone;
    };

    let mut updated = existing;
    let mut removed = 0usize;
    while let Some(stripped) = snippet.strip(&updated) {
        updated = stripped;
        removed += 1;
    }
    if removed == 0 {
        return Outcome::AlreadyGone;
    }

    match installed::write_atomic(path, &updated) {
        Ok(()) => Outcome::Removed,
        Err(error) => Outcome::NeedsManual(error),
    }
}

/// Put the pre-rewrite copy back.
///
/// The copy is the undo here because a rewrite replaces a value inside a JSON
/// document kova has no other handle on. Two things stop it from being a blunt
/// overwrite:
///
/// - the marker kova recorded (the path it substituted) must still be in the
///   file. If it is not, the user has already put the original back, and
///   writing an older copy over that would undo their edit (Review Focus 5);
/// - the copy must still be there. A row with no copy, or one whose copy has
///   been deleted, is reported and the file is left alone.
fn undo_rewrite(entry: &Entry, dir: &Path) -> Outcome {
    let path = &entry.path;
    let current = match std::fs::read_to_string(path) {
        Ok(current) => current,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Outcome::AlreadyGone,
        Err(error) => {
            return Outcome::NeedsManual(tf(
                "{} could not be read ({}), so it was left exactly as it is",
                "无法读取 {}（{}），因此保持原样未动",
                &[&path.display(), &error],
            ))
        }
    };

    let Some(backup) = &entry.backup else {
        return Outcome::NeedsManual(
            t(
                "no copy of the file was filed when it was rewritten, so the original \
                 command cannot be restored by kova",
                "改写时没有留存文件副本，因此 kova 无法还原原来的 command",
            )
            .to_string(),
        );
    };
    let copy = match filed_copy(dir, backup) {
        Some(copy) => copy,
        None => return copy_outside(dir, backup),
    };

    if let Some(marker) = entry.marker.as_deref() {
        if !current.contains(marker) {
            return Outcome::NeedsManual(tf(
                "kova's rewrite is no longer in {} -- it looks as if the original was \
                 already put back, so the file was left as it is (the copy is at {})",
                "{} 里已经没有 kova 的改写了 —— 看起来原内容已经被放回去，因此保持原样\
                 （副本在 {}）",
                &[&path.display(), &copy.display()],
            ));
        }
    }

    let original = match std::fs::read_to_string(&copy) {
        Ok(original) => original,
        Err(error) => {
            return Outcome::NeedsManual(tf(
                "the copy at {} could not be read ({}), so {} was left exactly as it is",
                "无法读取 {} 的副本（{}），因此 {} 保持原样未动",
                &[&copy.display(), &error, &path.display()],
            ))
        }
    };

    match installed::write_atomic(path, &original) {
        Ok(()) => Outcome::Removed,
        Err(error) => Outcome::NeedsManual(error),
    }
}

/// Delete a shim. kova wrote it, so kova may remove it.
fn undo_shim(path: &Path) -> Outcome {
    match std::fs::remove_file(path) {
        Ok(()) => Outcome::Removed,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Outcome::AlreadyGone,
        Err(error) => Outcome::NeedsManual(tf(
            "{} could not be deleted ({})",
            "无法删除 {}（{}）",
            &[&path.display(), &error],
        )),
    }
}

/// The copy filed for a rewritten file, when the row's path stays inside `dir`.
///
/// A row is a file on disk like any other, and a hand-edited one must not be
/// able to point `backup` at `../../.ssh/id_ed25519`: a restore reads the whole
/// copy and writes it over the user's config, so the copy has to be one kova
/// filed. `None` means "this is not kova's path", which the caller reports
/// instead of reading.
fn filed_copy(dir: &Path, backup: &Path) -> Option<PathBuf> {
    let copy = resolve(&dir.join(backup));
    copy.starts_with(resolve(dir)).then_some(copy)
}

/// The row's copy is not inside kova's directory: reported, never read.
fn copy_outside(dir: &Path, backup: &Path) -> Outcome {
    Outcome::NeedsManual(tf(
        "the copy at {} is outside kova's own directory, so it was not read",
        "{} 的副本在 kova 自己的目录之外，因此没有读取",
        &[&dir.join(backup).display()],
    ))
}

/// A path with `.` and `..` folded in, without touching the filesystem.
///
/// `Path::canonicalize` would be the other way to ask, and it is the wrong one
/// here: it fails for a copy that is gone (a case the caller reports in its own
/// words) and it follows symlinks, which is a question about the user's
/// directory rather than one about the row.
fn resolve(path: &Path) -> PathBuf {
    let mut out = PathBuf::new();
    for component in path.components() {
        match component {
            Component::CurDir => {}
            Component::ParentDir => {
                out.pop();
            }
            other => out.push(other),
        }
    }
    out
}

/// The snippet `init` wrote, rebuilt from the wiring path found in the file.
///
/// [`Snippet::strip`] decides *where* a block ends from the lines the snippet
/// was made of, so the snippet has to be the one that was appended -- header
/// comments, `[include]` line and all. Rather than a second copy of that text
/// here (two copies drift), it is rebuilt through the same constructor `init`
/// used, with the path spelling found in the file: a `~`/`$HOME` spelling is
/// what those constructors produce for a path under `home`, so any home that
/// prefixes it reproduces the same bytes.
///
/// The path is *found* rather than assumed, because the journal's marker and the
/// file's spelling can differ: `init` records the spelling it wrote, and a file
/// edited by hand (or a row written before that rule) may hold the other one.
fn snippet_for(kind: Kind, contents: &str, marker: &str) -> Option<Snippet> {
    let found = contents.lines().find(|line| {
        wiring_path(kind, line)
            .is_some_and(|path| path.contains(marker) || same_file_spelling(marker, path))
    })?;
    let spelling = wiring_path(kind, found)?;

    // A stand-in home: only the spelling matters, and this one makes
    // `~/x` and `$HOME/x` come back out exactly as they went in.
    const SOME_HOME: &str = "/home";
    let home = Path::new(SOME_HOME);
    let path = match after_home(spelling) {
        Some(rest) => home.join(rest),
        None => PathBuf::from(spelling),
    };

    let mut snippet = match kind {
        Kind::GitconfigInclude => Snippet::gitconfig_include(&path, home),
        Kind::ShellPath => Snippet::path_export(&path, home),
        _ => return None,
    };

    // The one line the file actually holds, verbatim -- but only when the rest
    // of the block above it is kova's own text, because that is the whole
    // question [`Snippet::strip`] asks before it takes the blank separator above
    // a block (`is_ours`). Splicing the found line into the snippet makes that
    // question answer itself: after the swap the line *is* kova's, so the guard
    // would be unconditionally true and a hand-written wiring line that merely
    // names kova's file would lose the blank line above it -- a line kova never
    // wrote. So the guard is decided here, once, and only the "yes" branch
    // splices; the "no" branch drops the snippet's leading blank instead, which
    // is what makes `strip` leave the user's separator where it is.
    if kova_block_is_here(kind, &snippet, contents, found) {
        let found = found.trim();
        snippet.contents = snippet
            .contents
            .lines()
            .map(|line| {
                if wiring_path(kind, line).is_some() {
                    found
                } else {
                    line
                }
            })
            .collect::<Vec<_>>()
            .join("\n");
        snippet.contents.push('\n');
    } else {
        let without_separator = snippet
            .contents
            .strip_prefix('\n')
            .unwrap_or(&snippet.contents)
            .to_string();
        snippet.contents = without_separator;
    }

    Some(snippet)
}

/// Whether the lines kova writes above the wiring line are there in `contents`.
///
/// `true` means "kova's block is in this file, possibly with the wiring line
/// re-spelled by hand": the header comments and the `[include]` sit right above
/// the line found. `false` means the file holds a wiring line of the user's own
/// that happens to name the same file, which is still kova's to remove (the
/// marker found it) but is not a block with a separator of kova's above it.
fn kova_block_is_here(kind: Kind, snippet: &Snippet, contents: &str, found: &str) -> bool {
    let own: Vec<&str> = snippet.contents.lines().collect();
    let Some(wiring) = own
        .iter()
        .position(|line| wiring_path(kind, line).is_some())
    else {
        return false;
    };
    let theirs: Vec<&str> = contents.lines().collect();
    let Some(at) = theirs.iter().position(|line| *line == found) else {
        return false;
    };
    at >= wiring && (0..wiring).all(|k| theirs[at - wiring + k].trim() == own[k].trim())
}

/// The path a wiring line of this kind names, if the line is a wiring line.
///
/// Two shapes, one per kind: `path = ...` inside `[include]`, and
/// `export PATH="...:$PATH"` at the end of a shell rc file. Anything else --
/// a comment, a section header, an unrelated export -- is not a wiring line, so
/// a marker that happens to appear in one cannot be mistaken for the block.
fn wiring_path(kind: Kind, line: &str) -> Option<&str> {
    let line = line.trim();
    let value = match kind {
        Kind::GitconfigInclude => line
            .strip_prefix("path")?
            .trim_start()
            .strip_prefix('=')?
            .trim(),
        Kind::ShellPath => line
            .strip_prefix("export")?
            .trim_start()
            .strip_prefix("PATH=")?
            .trim()
            .strip_prefix('"')?
            .strip_suffix(":$PATH\"")?,
        _ => return None,
    };
    // `path = "~/x"` is the same wiring as `path = ~/x`.
    let value = value.trim_matches('"');
    (!value.is_empty()).then_some(value)
}

/// The part of a path after a home-directory spelling, when it has one.
fn after_home(path: &str) -> Option<&str> {
    ["~/", "$HOME/", "${HOME}/"]
        .into_iter()
        .find_map(|prefix| path.strip_prefix(prefix))
        .filter(|rest| !rest.is_empty())
}

/// Whether `found` names the same file as `recorded`, under another spelling.
///
/// `~/x`, `$HOME/x`, `${HOME}/x` and an absolute `/Users/you/x` are one file.
/// Only the relative tail is compared, because the home directory itself is
/// deliberately not a parameter here: the journal directory is the caller's, and
/// a second, guessed home is exactly how a row and a file come to disagree.
fn same_file_spelling(recorded: &str, found: &str) -> bool {
    let ends_with_tail = |absolute: &str, tail: &str| {
        absolute.len() > tail.len() && absolute.ends_with(&format!("/{tail}"))
    };
    after_home(found).is_some_and(|tail| ends_with_tail(recorded, tail))
        || after_home(recorded).is_some_and(|tail| ends_with_tail(found, tail))
}
