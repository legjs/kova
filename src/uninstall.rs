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
//!   against -- and only that block comes out. An MCP rewrite is undone by
//!   taking kova's wrapper back out of the server it wrapped, which is the
//!   inverse of [`crate::mcp::wrap`] and not a restore either; the copy filed
//!   before the write is named only when the file is no longer shaped like
//!   kova's own output, as something to compare by hand.
//! - **The journal first, the files second.** A row is the record of a write
//!   kova made. For the block kinds with no row at all -- every install made
//!   before this ledger existed, and every machine whose journal holds only
//!   other kinds -- the files themselves are read for the two markers kova
//!   writes, and the report says that is what was done (Review Focus 3).
//! - **Anything not undone is reported, not skipped** (R8). A file that is not
//!   UTF-8, a block whose marker survived in a shape kova cannot parse, a row
//!   without a marker: each becomes a [`Outcome::NeedsManual`] naming what the
//!   user has to do, the command carries on with the rest, and the summary at
//!   the end says how many are left. Nothing here writes bytes it could not
//!   read.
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
    /// Whether [`plan`] got this from a journal row or from reading the file.
    ///
    /// Only a row can be forgotten: a block that was judged from the file has no
    /// row to drop, and saving the journal for one would create a ledger for
    /// writes it never recorded.
    journaled: bool,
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
/// a journal that cannot be read means "kova does not know what it wrote, and
/// will not write over the only record of it", while no journal means "nothing
/// was recorded" -- which is not the same as "nothing was written". Every
/// install made before this ledger existed is in that second case, so the list
/// `items` is printed with is judged from the files themselves (Review Focus 3),
/// and the note has to say so rather than claim the machine is untouched.
///
/// `None` when every item came from a row and there is nothing to add.
pub fn journal_note(dir: &Path, journal: &Journal, items: &[Item]) -> Option<String> {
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
    let judged_from_files = items.iter().any(|item| !item.journaled);
    if !journal.entries().is_empty() {
        // Rows for other kinds (an MCP rewrite, a shim, a hook) say nothing
        // about the gitconfig or the rc file, so the scan still runs for those
        // -- and then part of the list below has no row behind it, which the
        // note has to say or the list looks ledger-derived when it is not.
        return judged_from_files.then(|| {
            tf(
                "kova's journal at {} has no row for the `[include]` block or the PATH line, so \
                 that part of the list below was judged from the files themselves, not from a \
                 ledger",
                "{} 的记账文件里没有 `[include]` 段或 PATH 行的记录，因此下面这几项是按文件内容\
                 判断的，不是按记账判断的",
                &[&path],
            )
        });
    }
    Some(if items.is_empty() {
        tf(
            "there is no journal at {} and none of kova's own blocks was found in your \
             gitconfig or your shell rc files: there is nothing recorded to undo. If you \
             wired kova up by hand, check those files yourself",
            "{} 没有记账文件，而且在你的 gitconfig 与 shell rc 文件里也没有找到 kova 自己写的\
             段落：没有可撤销的记录。若你是手动接线的，请自行检查这些文件",
            &[&path],
        )
    } else {
        tf(
            "there is no journal at {}: kova has no record of what it wrote, so the list \
             below was judged from the files themselves, not from a ledger",
            "{} 没有记账文件：kova 没有自己写过什么的记录，因此下面的清单是按文件内容判断的，\
             不是按记账判断的",
            &[&path],
        )
    })
}

/// The list of what [`apply`] would undo, in journal order.
///
/// Reads the journal, and -- for each block kind the journal has no row for --
/// the user's dotfiles, because a machine that ran `kova init --write` before
/// this ledger existed has kova's `[include]` block in its gitconfig and nothing
/// to say so. Reading the files is the *second* answer, never the first: a row is
/// the record of a write kova made, and file contents cannot tell a block kova
/// wrote from one a person copied in.
///
/// The gate is per kind, not per journal: a journal that holds an unrelated row
/// (`mcp sync --write` or `guard install` on a machine older than the ledger)
/// says nothing about the gitconfig or the rc file, so those are still read. A
/// kind with a row is never scanned -- the row is the better answer, and it also
/// keeps one block from appearing twice in the list.
///
/// One row is decided here rather than in `apply`, because nothing about the
/// user's files can change the answer: a hook, which this command never removes.
/// Every other kind is answered by the file it names, which is why a dry run
/// lists them as [`Outcome::Pending`] rather than reading ahead: whether the
/// block is still there is [`apply`]'s question.
pub fn plan(journal: &Journal, places: &Places) -> Vec<Item> {
    // A damaged journal is not an empty one: it may have held rows, and reading
    // the files instead would silently replace the record kova promised not to
    // overwrite.
    if journal.damaged() {
        return Vec::new();
    }

    let mut items: Vec<Item> = journal
        .entries()
        .iter()
        .map(|entry| {
            let outcome = match entry.kind {
                // The one thing this command will not touch: a repository's hook
                // belongs to `guard`, and deleting it from a global command is
                // the failure this branch exists to prevent.
                //
                // Unless the repository is gone. Then `guard remove` cannot be
                // run -- not from here, not from anywhere -- and pointing at it
                // would be a manual step that has no way to be taken (R8).
                Kind::Hook if hook_is_there(entry) => Outcome::NeedsManual(
                    t(
                        "run `kova guard remove` in that repository",
                        "请在那个仓库里运行 `kova guard remove`",
                    )
                    .to_string(),
                ),
                Kind::Hook => Outcome::AlreadyGone,
                _ => Outcome::Pending,
            };
            Item {
                what: describe(entry),
                outcome,
                entry: entry.clone(),
                journaled: true,
            }
        })
        .collect();

    let scanned = scan(places);
    for kind in [Kind::GitconfigInclude, Kind::ShellPath] {
        if journal.entries().iter().any(|entry| entry.kind == kind) {
            continue;
        }
        items.extend(
            scanned
                .iter()
                .filter(|item| item.entry.kind == kind)
                .cloned(),
        );
    }
    items
}

/// Where the fallback scan looks when the journal has no row for a block kind.
///
/// Resolved by the caller rather than from the environment here, for the same
/// reason the journal directory is: this module is handed the places it acts on,
/// and a home it guessed is a second home a row and a file can disagree about.
#[derive(Debug, Clone, Default)]
pub struct Places {
    /// The home directory whose dotfiles are read. `None` when there is no
    /// `HOME`, in which case there is nothing to scan.
    pub home: Option<PathBuf>,
    /// `$XDG_CONFIG_HOME/git/config`, when that file exists: git reads it for
    /// the global scope instead of `~/.gitconfig`.
    pub xdg_git_config: Option<PathBuf>,
}

impl Places {
    /// The places on this machine, read from the environment.
    ///
    /// `$XDG_CONFIG_HOME` is honoured because git honours it, and the
    /// home-relative `~/.config/git/config` is in [`scan`]'s list unconditionally:
    /// that is the path `init` writes to whenever the file exists (macOS with
    /// `XDG_CONFIG_HOME` unset, the common layout), so a scan that skipped it
    /// would leave kova's own block on the machine with nothing to say so.
    /// Reading a file kova never wrote is not a risk: [`names_a_file_kova_generates`]
    /// plus [`Snippet::is_present_in`] accept only a line naming a file kova
    /// generates *and* the rest of kova's block around it.
    pub fn from_env() -> Places {
        let home = crate::paths::home_dir(&crate::paths::from_process);
        let xdg = crate::paths::from_process("XDG_CONFIG_HOME")
            .map(PathBuf::from)
            .filter(|dir| !dir.as_os_str().is_empty())
            .map(|dir| dir.join("git").join("config"))
            .filter(|path| path.exists());
        Places {
            home,
            xdg_git_config: xdg,
        }
    }
}

/// The rows a file-only reading of the machine produces.
///
/// The gitconfig is listed twice on purpose: `gitconfig_path` returns
/// `~/.config/git/config` whenever that file exists and `~/.gitconfig`
/// otherwise, and a machine that has both can carry kova's block in either. A
/// path that is not there reads as nothing, so listing one costs nothing.
///
/// The files are the ones kova is able to write into, and the marker is the one
/// [`Snippet::is_present_in`] looks for -- built from the wiring path found in
/// the file, so a `~`, `$HOME` or absolute spelling all produce the snippet that
/// was actually appended. A file with no such line is not kova's business and
/// produces nothing.
fn scan(places: &Places) -> Vec<Item> {
    let Some(home) = &places.home else {
        return Vec::new();
    };

    let mut files: Vec<(Kind, PathBuf)> = Vec::new();
    files.push((Kind::GitconfigInclude, home.join(".gitconfig")));
    files.push((Kind::GitconfigInclude, home.join(".config/git/config")));
    if let Some(xdg) = &places.xdg_git_config {
        files.push((Kind::GitconfigInclude, xdg.clone()));
    }
    for rc in [".zshrc", ".bashrc", ".profile"] {
        files.push((Kind::ShellPath, home.join(rc)));
    }
    // One file under two names -- `$XDG_CONFIG_HOME` defaulting to `~/.config`,
    // or `~/.config/git/config` symlinked into a dotfiles repo as `.gitconfig`
    // -- is one block, and must not become two items.
    let mut seen: Vec<PathBuf> = Vec::new();
    files.retain(|(_, path)| {
        let identity = path.canonicalize().unwrap_or_else(|_| path.clone());
        let first = !seen.contains(&identity);
        if first {
            seen.push(identity);
        }
        first
    });

    files
        .into_iter()
        .filter_map(|(kind, path)| scanned_item(kind, &path, home))
        .collect()
}

/// One file, read for kova's own block.
fn scanned_item(kind: Kind, path: &Path, home: &Path) -> Option<Item> {
    let contents = std::fs::read_to_string(path).ok()?;
    let found = contents
        .lines()
        .filter_map(|line| wiring_path(kind, line))
        .find(|found| names_a_file_kova_generates(kind, found))?;

    let snippet = snippet_from(kind, found, home)?;
    if !snippet.is_present_in(&contents) {
        return None;
    }
    // The spelling that is really in the file, so the row and the file agree:
    // `snippet_for` finds the block by looking for this string in the bytes.
    let marker = snippet
        .markers
        .iter()
        .find(|marker| contents.contains(marker.as_str()))?
        .clone();

    let entry = Entry {
        kind,
        path: path.to_path_buf(),
        marker: Some(marker),
        // No time and no copy: nothing was recorded, so there is nothing to say
        // about when, and a block is undone by its marker rather than a copy.
        at: String::new(),
        backup: None,
    };

    Some(Item {
        what: describe(&entry),
        outcome: Outcome::Pending,
        entry,
        journaled: false,
    })
}

/// Whether a wiring path names a file kova itself generates.
///
/// This is what makes the scan a search for kova's block rather than for any
/// `[include]` at all: `includes.gitconfig` and the `shims` directory are kova's
/// names, and a line pointing anywhere else is the user's own wiring.
fn names_a_file_kova_generates(kind: Kind, path: &str) -> bool {
    let name = path.rsplit('/').next().unwrap_or(path);
    match kind {
        Kind::GitconfigInclude => name == "includes.gitconfig",
        Kind::ShellPath => name == "shims",
        _ => false,
    }
}

/// Whether a hook row still names something `kova guard remove` could act on.
///
/// The hook itself, or the hook kova moved aside beside it: the second is what
/// `guard remove` puts back when someone deleted kova's hook by hand, so it is
/// still a reason to run the command. Neither is there -- a repository that was
/// deleted, a clone that moved -- and there is nothing left to remove.
fn hook_is_there(entry: &Entry) -> bool {
    entry.path.exists()
        || entry
            .path
            .file_name()
            .map(|name| {
                let mut original = name.to_os_string();
                original.push(crate::guard::ORIGINAL);
                entry.path.with_file_name(original).exists()
            })
            .unwrap_or(false)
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
        // Only a row can be forgotten. An item judged from the file has no row,
        // and saving the journal for one would create a ledger for writes it
        // never recorded.
        if write
            && item.journaled
            && matches!(item.outcome, Outcome::Removed | Outcome::AlreadyGone)
        {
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

/// The directories the shims were in, once each, in the order the items list
/// them.
///
/// Public because deleting a *directory* is the caller's job and its own
/// question: `uninstall` deletes the files, and whether the directory they lived
/// in may go depends on what else is in it, which is a fact about the
/// filesystem rather than about a row. Taken before the items are undone,
/// because afterwards the files that named the directory are gone.
pub fn shim_dirs(items: &[Item]) -> Vec<PathBuf> {
    let mut dirs: Vec<PathBuf> = Vec::new();
    for item in items {
        if item.entry.kind != Kind::Shim {
            continue;
        }
        let Some(parent) = item.entry.path.parent() else {
            continue;
        };
        if !dirs.iter().any(|known| known == parent) {
            dirs.push(parent.to_path_buf());
        }
    }
    dirs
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
    //
    // Unless the marker is in the bytes and only its *shape* is unfamiliar: a
    // hand-edited `include.path = ...`, a trailing comment after the `export`.
    // Git and the shell read both, so the block is still wired, and calling
    // that "already gone" would forget the row while leaving it in the file
    // (R8, Review Focus 1).
    let Some(snippet) = snippet_for(entry.kind, &existing, marker) else {
        return if existing.contains(marker) {
            Outcome::NeedsManual(
                t(
                    "found kova's marker in a form kova cannot parse; remove that block by hand",
                    "找到了 kova 的 marker，但写法 kova 解析不了；请手动删除那一段",
                )
                .to_string(),
            )
        } else {
            Outcome::AlreadyGone
        };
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

/// Put the servers kova wrapped back the way they were.
///
/// The undo is the inverse of the rewrite, not the copy filed before it: a
/// rewrite replaced a value inside a JSON document, and writing the copy over
/// the whole file would take every server, `env` block and hand-written key the
/// user added after kova ran along with it (spec: undo is "remove the block",
/// not "restore the backup"). What kova substituted is still in the file -- the
/// command it wrapped is the first argument after `exec --` -- so unwrapping
/// reads it back out of there.
///
/// Two things keep it from being a blunt rewrite anyway:
///
/// - only servers whose `command` is kova's are touched, so another tool's
///   `exec --` wrapper and every server kova never rewrote stay as they are;
/// - the file is left alone and the copy named instead when nothing of kova's
///   can be undone -- already reverted by hand, or rewritten into a shape kova
///   cannot read. That is the one job the filed copy has (Review Focus 5).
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

    let reference = copy_reference(dir, entry.backup.as_deref());
    let done = match crate::mcp::unwrap(&current, entry.marker.as_deref()) {
        Ok(done) => done,
        // Not JSON kova can read: the servers are still wrapped, and kova has no
        // way to take them out of bytes it cannot parse.
        Err(error) => {
            return Outcome::NeedsManual(tf(
                "{} could not be read as JSON ({}), so kova's rewrite was left in it: {}",
                "无法把 {} 当作 JSON 读取（{}），因此 kova 的改写仍然在里面：{}",
                &[&path.display(), &error.to_string(), &reference],
            ))
        }
    };

    if !done.unclear.is_empty() {
        return Outcome::NeedsManual(tf(
            "{} still launches {} through kova in a form kova cannot undo: {}",
            "{} 里 {} 仍通过 kova 启动，但写法 kova 无法撤销：{}",
            &[&path.display(), &done.unclear.join(", "), &reference],
        ));
    }

    if done.restored.is_empty() {
        return Outcome::NeedsManual(tf(
            "kova's rewrite is no longer in {} in a form kova can undo, so the file was left \
             as it is: {}",
            "{} 里已经没有 kova 能撤销的改写了，因此保持原样未动：{}",
            &[&path.display(), &reference],
        ));
    }

    match installed::write_atomic(path, &done.json) {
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
/// able to point `backup` at `../../.ssh/id_ed25519`. Nothing is read from the
/// copy any more -- the undo is the un-wrap -- so this guards a *name*: a path
/// kova prints as "the copy kova filed" has to be one kova filed, or the message
/// sends a person somewhere kova never wrote. `None` means "this is not kova's
/// path", which the caller reports instead of naming.
fn filed_copy(dir: &Path, backup: &Path) -> Option<PathBuf> {
    let copy = resolve(&dir.join(backup));
    copy.starts_with(resolve(dir)).then_some(copy)
}

/// Where the pre-rewrite copy is, in a sentence, for a report that cannot act on
/// it.
///
/// The copy is a reference for a person, never something this command writes:
/// `uninstall` un-wraps the servers, and only reaches for the copy when the file
/// is no longer shaped like kova's own output.
fn copy_reference(dir: &Path, backup: Option<&Path>) -> String {
    let Some(backup) = backup else {
        return t(
            "no copy was filed when it was rewritten",
            "改写时没有留存副本",
        )
        .to_string();
    };
    match filed_copy(dir, backup) {
        Some(copy) => tf(
            "the copy filed before the write is at {}",
            "写入前的副本在 {}",
            &[&copy.display()],
        ),
        None => tf(
            "the copy the journal names is outside kova's own directory, so kova will not \
             point at it",
            "记账里写的副本在 kova 自己的目录之外，因此 kova 不会指向它",
            &[],
        ),
    }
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
    let mut snippet = snippet_from(kind, spelling, Path::new(SOME_HOME))?;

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

/// The snippet `init` writes for the wiring path `found`, spelled as a file
/// spells it, under `home`.
///
/// `home` is a parameter rather than a constant because two callers have
/// different things to say about it: undo has no home (it must not guess where
/// `~` was, so it passes a stand-in that reproduces both spellings exactly), and
/// the fallback scan has the real one, whose only use is to rebuild the markers
/// `Snippet::is_present_in` looks for.
fn snippet_from(kind: Kind, found: &str, home: &Path) -> Option<Snippet> {
    let path = match after_home(found) {
        Some(rest) => home.join(rest),
        None => PathBuf::from(found),
    };
    match kind {
        Kind::GitconfigInclude => Some(Snippet::gitconfig_include(&path, home)),
        Kind::ShellPath => Some(Snippet::path_export(&path, home)),
        _ => None,
    }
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
