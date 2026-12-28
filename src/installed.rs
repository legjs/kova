//! The ledger of what kova writes outside its own directory.
//!
//! Everything kova generates for itself lives in one directory, where re-running
//! is free and uninstalling is deleting a directory. Five things do not live
//! there: an `[include]` block in your gitconfig, a `PATH` export in a shell rc
//! file, a rewrapped server in an MCP config, a shim binary, and a `pre-commit`
//! hook in a repository. Each is a small edit to a file kova does not own, and
//! without a record of it, "uninstall" can only guess from file contents.
//!
//! So every write outside `~/.config/kova` gets a row here: what kind of write,
//! which file, the marker that identifies kova's own block, when, and where the
//! backup went. That is the whole point -- a write kova cannot undo is a write
//! it should not have made.
//!
//! What is *not* in the journal: no token, no secret (R10). A path, a marker and
//! a backup location are all an undo needs, and every extra field would make the
//! ledger itself into the kind of redirect vector `accounts.toml` already is.
//!
//! Reading is deliberately forgiving and writing is not. A damaged journal must
//! not stop an uninstall (that is the moment the user most needs it), but it
//! must not be reported as "nothing was ever written" either: [`Journal::load`]
//! returns no entries and [`Journal::damaged`] says why, so the caller can fall
//! back to reading the files themselves and say so (R8).

use std::ffi::OsStr;
use std::path::{Path, PathBuf};

use crate::cli_i18n::tf;

/// The five kinds of write kova makes outside its own directory.
///
/// One variant per *undo*, not per file: `GitconfigInclude` and `ShellPath` are
/// both "remove a block found by a marker", but they belong to different
/// snippets and different files, and `uninstall` dispatches on exactly this
/// distinction.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    /// An `[include]` block in the user's gitconfig.
    GitconfigInclude,
    /// A `PATH` export in a shell rc file.
    ShellPath,
    /// A server rewrapped to run through kova in an MCP config file.
    McpRewrite,
    /// A wrapper binary in kova's shim directory.
    Shim,
    /// A `pre-commit` hook in a repository kova does not own.
    Hook,
}

impl Kind {
    /// The spelling used in the journal file and in `uninstall`'s output.
    ///
    /// Fixed kebab-case strings rather than serde's derived spelling: the file
    /// is meant to be readable by a person debugging an uninstall, and
    /// `GitconfigInclude` is a Rust name, not a config value.
    pub fn as_str(&self) -> &'static str {
        match self {
            Kind::GitconfigInclude => "gitconfig-include",
            Kind::ShellPath => "shell-path",
            Kind::McpRewrite => "mcp-rewrite",
            Kind::Shim => "shim",
            Kind::Hook => "hook",
        }
    }
}

impl std::str::FromStr for Kind {
    type Err = String;

    /// The inverse of [`Kind::as_str`], and the only place the spellings are
    /// listed -- [`Deserialize`](serde::Deserialize) routes through here too,
    /// so a variant cannot be readable in one place and unknown in another.
    fn from_str(text: &str) -> Result<Self, Self::Err> {
        match text {
            "gitconfig-include" => Ok(Kind::GitconfigInclude),
            "shell-path" => Ok(Kind::ShellPath),
            "mcp-rewrite" => Ok(Kind::McpRewrite),
            "shim" => Ok(Kind::Shim),
            "hook" => Ok(Kind::Hook),
            other => Err(format!(
                "unknown kind `{other}`; expected one of: gitconfig-include, shell-path, \
                 mcp-rewrite, shim, hook"
            )),
        }
    }
}

impl<'de> serde::Deserialize<'de> for Kind {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let text = String::deserialize(deserializer)?;
        text.parse().map_err(serde::de::Error::custom)
    }
}

/// One write kova made outside its own directory.
#[derive(Debug, Clone, PartialEq, Eq, serde::Deserialize)]
pub struct Entry {
    pub kind: Kind,
    /// The file that was written, as it was named at the time.
    pub path: PathBuf,
    /// The string that identifies kova's block in that file. What `uninstall`
    /// searches for when the journal is all it has; `None` for writes that are
    /// undone by the path alone (a hook).
    ///
    /// A shim carries the header line kova writes into it, which is the string
    /// that says which file in a shared directory is kova's. An MCP rewrite
    /// carries the path kova substituted, which is both the marker and the
    /// command an un-wrap has to recognise.
    #[serde(default)]
    pub marker: Option<String>,
    /// When the write happened, as RFC 3339. Informational -- it is what the
    /// user sees when a stale row needs to be told apart from a fresh one.
    #[serde(default)]
    pub at: String,
    /// Where the pre-write copy went, **relative to the config directory**.
    ///
    /// Relative so that moving the config directory does not leave the ledger
    /// pointing at copies that are no longer beside it.
    #[serde(default)]
    pub backup: Option<PathBuf>,
}

/// The journal file: `dir/installed.toml`.
///
/// A named function rather than a literal at each call site, because two of
/// them must agree: whoever writes it and whoever reads it in `uninstall`.
pub fn journal_path(dir: &Path) -> PathBuf {
    dir.join("installed.toml")
}

/// The rows kova has written, plus whether the file behind them could be read.
#[derive(Debug, Clone, Default)]
pub struct Journal {
    entries: Vec<Entry>,
    /// The file was there but could not be read as a journal.
    ///
    /// Tracked because the two empty journals are different facts: one means
    /// "kova has written nothing outside its directory", the other means "the
    /// ledger is gone and only the files themselves can be trusted". Collapsing
    /// them would let `uninstall` print a clean bill of health over writes that
    /// are still there (R8, Review Focus 3).
    damaged: bool,
}

/// What `installed.toml` looks like on the way in. `[[entry]]`, one row per
/// write, matching what [`Journal::save`] emits.
#[derive(serde::Deserialize)]
struct Document {
    #[serde(default)]
    entry: Vec<Entry>,
}

impl Journal {
    /// Read the journal in `dir`.
    ///
    /// Three outcomes, none of which is an error: no file (empty, healthy),
    /// a file that parses (its rows), and a file that does not parse or cannot
    /// be read (empty, damaged). Reading must never fail here -- an uninstall
    /// that refuses to run because the ledger is broken is worse than one that
    /// says so and carries on.
    pub fn load(dir: &Path) -> Journal {
        let path = journal_path(dir);
        match std::fs::read_to_string(&path) {
            Ok(text) => match toml::from_str::<Document>(&text) {
                Ok(document) => Journal {
                    entries: document.entry,
                    damaged: false,
                },
                Err(_) => Journal {
                    entries: Vec::new(),
                    damaged: true,
                },
            },
            // Not there is the normal case: nothing written yet, or everything
            // already uninstalled.
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Journal::default(),
            // Present but unreadable -- a permission problem or non-UTF-8
            // bytes. Same answer as a parse failure, and for the same reason.
            Err(_) => Journal {
                entries: Vec::new(),
                damaged: true,
            },
        }
    }

    pub fn entries(&self) -> &[Entry] {
        &self.entries
    }

    /// The directories the recorded shim rows live in, once each, in row
    /// order.
    ///
    /// A machine can have shims in more than one directory -- a `--shim-dir`
    /// install on top of an older default one -- and doctor has to check the
    /// directories kova actually wrote to rather than assume the default.
    pub fn shim_dirs(&self) -> Vec<PathBuf> {
        let mut dirs: Vec<PathBuf> = Vec::new();
        for entry in &self.entries {
            if entry.kind != Kind::Shim {
                continue;
            }
            let Some(parent) = entry.path.parent() else {
                continue;
            };
            if !dirs.iter().any(|known| known == parent) {
                dirs.push(parent.to_path_buf());
            }
        }
        dirs
    }

    /// Whether the journal file existed but could not be read as one.
    ///
    /// A caller that gets `true` must not treat [`Journal::entries`] as the
    /// complete truth, and must not save over the file without saying so.
    pub fn damaged(&self) -> bool {
        self.damaged
    }

    /// Note one write.
    ///
    /// A second write to the same file replaces the row, because the row
    /// describes what is on the machine *now*: a second `init --write` over the
    /// same gitconfig is the same include block with a newer backup, not a
    /// second thing to undo.
    ///
    /// The rewrite kind is the exception, and it is the one where "newer" is
    /// wrong: its copy is the file from *before kova first touched it*, and a
    /// second `mcp sync` would file a copy that already holds kova's wrapper. So
    /// the earliest copy stays -- it is the one a person compares against when
    /// the un-wrap cannot be done -- while the marker and the time follow the
    /// file as it is now, because those describe what is in it.
    pub fn record(&mut self, entry: Entry) {
        let same = |known: &Entry| known.kind == entry.kind && known.path == entry.path;

        if entry.kind == Kind::McpRewrite {
            if let Some(known) = self.entries.iter_mut().find(|known| same(known)) {
                // A first write to a file that did not exist files no copy at
                // all; a later one does, and a copy is more useful than none.
                if known.backup.is_none() {
                    known.backup = entry.backup;
                }
                known.marker = entry.marker;
                known.at = entry.at;
                return;
            }
        } else {
            self.entries.retain(|known| !same(known));
        }

        self.entries.push(entry);
    }

    /// Drop the row for one write, once it has been undone.
    pub fn forget(&mut self, kind: Kind, path: &Path) {
        self.entries
            .retain(|known| !(known.kind == kind && known.path == path));
    }

    /// Write the journal back to `dir/installed.toml`.
    ///
    /// Built with `toml_edit` like the other files kova writes, though there is
    /// no decor to preserve here: the fields are fixed and every row is kova's.
    /// The write is a temporary file plus a rename -- this file is the only
    /// record of what is installed, so a crash in the middle of writing it must
    /// leave the previous version, never half of the new one.
    pub fn save(&self, dir: &Path) -> Result<(), String> {
        ensure_owner_only_dir(dir)?;

        let mut rows = toml_edit::ArrayOfTables::new();
        for entry in &self.entries {
            let mut row = toml_edit::Table::new();
            row["kind"] = toml_edit::value(entry.kind.as_str());
            row["path"] = toml_edit::value(utf8(&entry.path)?);
            if let Some(marker) = &entry.marker {
                row["marker"] = toml_edit::value(marker.clone());
            }
            row["at"] = toml_edit::value(entry.at.clone());
            if let Some(backup) = &entry.backup {
                row["backup"] = toml_edit::value(utf8(backup)?);
            }
            rows.push(row);
        }

        let mut document = toml_edit::DocumentMut::new();
        if !rows.is_empty() {
            document["entry"] = toml_edit::Item::ArrayOfTables(rows);
        }

        let path = journal_path(dir);
        let temporary = path.with_extension("tmp");
        let written = write_owner_only(&temporary, &document.to_string()).and_then(|()| {
            std::fs::rename(&temporary, &path)
                .map_err(|error| format!("cannot write {}: {error}", path.display()))
        });
        if written.is_err() {
            // A stale temporary file next to the journal is the one thing that
            // makes a later uninstall look like a second journal exists.
            let _ = std::fs::remove_file(&temporary);
        }
        written
    }
}

/// A path as it must appear in the journal.
///
/// Lossy conversion would write a path that names a different file, and an
/// entry pointing at the wrong file is worse than no entry: `uninstall` would
/// edit something kova never touched. So a path that is not UTF-8 fails the
/// save, loudly (R8). The caller reports that the write happened but is not
/// recorded.
fn utf8(path: &Path) -> Result<String, String> {
    path.to_str().map(str::to_string).ok_or_else(|| {
        format!(
            "cannot journal {}: the path is not valid UTF-8",
            path.display()
        )
    })
}

/// Create kova's directory if it is not there yet, with the leaf owner-only.
///
/// Only the leaf gets 0700. `~/.config` belongs to the system's conventions,
/// not to kova, and creating it owner-only would be kova reaching past its own
/// directory. Parents keep the default mode, the same way `init` creates it.
///
/// Idempotent: an existing directory is success, including one that another
/// kova (or `init`) created between the check and the `create` -- reporting
/// that as a failure would be a fake error the user cannot act on (R8). A
/// *file* in the way is still an error; "there is a file where the directory
/// goes" must not be reported as "created".
///
/// Lives here rather than in `main.rs` because the journal and `init` both need
/// it, and two copies of a directory-creation rule drift: the `AlreadyExists`
/// case above was fixed in one and not the other.
pub fn ensure_owner_only_dir(dir: &Path) -> Result<(), String> {
    if dir.is_dir() {
        return Ok(());
    }
    if let Some(parent) = dir.parent() {
        std::fs::create_dir_all(parent)
            .map_err(|error| format!("cannot create {}: {error}", parent.display()))?;
    }
    let mut builder = std::fs::DirBuilder::new();
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt;
        builder.mode(0o700);
    }
    builder
        .create(dir)
        .or_else(|error| match error.kind() {
            // Another kova, or `init`, made it between the check and the
            // create. Only an actual directory counts; a file in the way is a
            // real problem and must not be reported as success (R8).
            std::io::ErrorKind::AlreadyExists if dir.is_dir() => Ok(()),
            _ => Err(error),
        })
        .map_err(|error| format!("cannot create {}: {error}", dir.display()))
}

/// Write a file only its owner can read.
///
/// `accounts.toml` is a redirect vector and the journal names private paths, so
/// kova's own files are 0600 from the moment they exist; the 0600 rule itself is
/// stated once, in [`write_owner_only_bytes`], so that nothing that reuses it
/// can restate it differently.
pub fn write_owner_only(path: &Path, contents: &str) -> Result<(), String> {
    write_owner_only_bytes(path, contents.as_bytes())
}

/// [`write_owner_only`] for bytes that are not text.
///
/// Bytes, because a backup copies a config file kova has not read and must not
/// re-encode: a `.zshrc` with a stray byte in it restores as the same stray
/// byte, not as something lossy (Review Focus 4).
///
/// On Unix the mode is passed to the `open` that creates the file
/// (`OpenOptionsExt::mode`), not applied afterwards: a create-then-chmod would
/// leave a window in which the new file is world-readable at 0666 & !umask.
/// `mode` is filtered by the umask, which can only remove bits, so the file is
/// never wider than 0600.
///
/// The handle is re-tightened too, because `mode` says nothing about a file that
/// already existed -- a temporary file left behind by a crash. That case has no
/// window either: the descriptor is already ours when the `fchmod` runs, and it
/// only ever narrows the mode.
///
/// On other platforms there is no mode to set, so this is a plain write; the
/// permission rule is Unix-only.
fn write_owner_only_bytes(path: &Path, contents: &[u8]) -> Result<(), String> {
    // On Unix the descriptor is opened at 0600, so the bytes are never visible
    // to another user even for the instant between `create` and the write.
    #[cfg(unix)]
    let written = {
        use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};

        std::fs::OpenOptions::new()
            .write(true)
            .create(true)
            .truncate(true)
            .mode(0o600)
            .open(path)
            .and_then(|mut file| {
                file.set_permissions(std::fs::Permissions::from_mode(0o600))?;
                std::io::Write::write_all(&mut file, contents)
            })
            .map_err(|error| format!("cannot write {}: {error}", path.display()))
    };

    // Not Unix: no file mode to set, so this is a plain write. The permission
    // rule is Unix-only; on these platforms the file inherits whatever ACLs
    // the parent directory gives it.
    #[cfg(not(unix))]
    let written = std::fs::write(path, contents)
        .map_err(|error| format!("cannot write {}: {error}", path.display()));

    written
}

/// The `at` of an [`Entry`], spelled as one path segment.
///
/// RFC 3339 has colons in it and a colon is not a legal character in a macOS
/// path -- Finder shows one as `/`, and a copy filed under it is a copy nobody
/// can find. Everything else in the timestamp is already path-safe, so this one
/// substitution is the whole conversion, and it is a function so that whoever
/// files a copy and whoever looks one up cannot spell the stamp two ways.
pub fn stamp(at: &str) -> String {
    at.replace(':', "-")
}

/// Now, as the fixed-width RFC 3339 UTC string an [`Entry`] stores in `at`.
///
/// Here rather than at each writer because two of them file rows -- `init` in
/// the CLI and the GUI when it saves an account -- and a journal whose rows are
/// dated two different ways is a ledger nobody can sort.
///
/// Hand-rolled for the one place that needs a timestamp: seconds since the
/// epoch, then the days-to-civil-date conversion. A clock set before 1970 is
/// clamped to the epoch rather than refused -- a backup dated 1970 is still a
/// working undo, and refusing to write because a container has no clock would
/// be a failure the user cannot act on.
pub fn now_rfc3339() -> String {
    let seconds = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|elapsed| elapsed.as_secs())
        .unwrap_or(0);
    let (year, month, day) = civil_from_days((seconds / 86_400) as i64);
    let second_of_day = seconds % 86_400;
    format!(
        "{year:04}-{month:02}-{day:02}T{:02}:{:02}:{:02}Z",
        second_of_day / 3_600,
        (second_of_day % 3_600) / 60,
        second_of_day % 60
    )
}

/// Days since 1970-01-01 as a calendar date (Howard Hinnant's `civil_from_days`,
/// valid for any day count, including negative ones).
fn civil_from_days(days: i64) -> (i64, u32, u32) {
    let shifted = days + 719_468;
    let era = if shifted >= 0 {
        shifted
    } else {
        shifted - 146_096
    } / 146_097;
    let day_of_era = (shifted - era * 146_097) as u64;
    let year_of_era =
        (day_of_era - day_of_era / 1_460 + day_of_era / 36_524 - day_of_era / 146_096) / 365;
    let year = year_of_era as i64 + era * 400;
    let day_of_year = day_of_era - (365 * year_of_era + year_of_era / 4 - year_of_era / 100);
    let shifted_month = (5 * day_of_year + 2) / 153;
    let day = (day_of_year - (153 * shifted_month + 2) / 5 + 1) as u32;
    let month = if shifted_month < 10 {
        shifted_month + 3
    } else {
        shifted_month - 9
    } as u32;
    (if month <= 2 { year + 1 } else { year }, month, day)
}

/// Copy `path` into `dir/backups/<stamp>/` before it is written.
///
/// Returns the copy's location **relative to `dir`**, because that is what
/// [`Entry::backup`] stores: relative keeps working when the config directory is
/// moved, and an absolute path would be a second, staler record of where `~`
/// was.
///
/// A target that is not there is an error, and nothing is created. Copying
/// nothing is not a backup, and an empty copy is worse than none: `uninstall`
/// would restore it over a `.gitconfig` that never existed. What to do about a
/// missing file is the caller's policy -- a first install into a `~/.zshrc`
/// that does not exist yet writes fresh content and records no backup -- and it
/// does not belong here, where it would mean creating a `backups/` directory to
/// hold a copy of nothing (R8).
///
/// The copy is 0600 whatever the original's mode: it lives inside kova's own
/// directory, under the journal's rule, and a `.gitconfig` can name a credential
/// helper.
pub fn backup(dir: &Path, path: &Path, at: &str) -> Result<PathBuf, String> {
    // Read first, create nothing until it worked: a missing or unreadable
    // source must not leave an empty backup directory behind (see above). Bytes,
    // not a string -- a config file kova cannot decode still has to survive a
    // restore unchanged.
    let bytes = std::fs::read(path).map_err(|error| match error.kind() {
        std::io::ErrorKind::NotFound => {
            format!("cannot back up {}: it does not exist", path.display())
        }
        _ => format!("cannot back up {}: {error}", path.display()),
    })?;

    let base = path
        .file_name()
        .ok_or_else(|| format!("cannot back up {}: it names no file", path.display()))?;

    let stamp = stamp(at);
    if stamp.is_empty() {
        return Err(format!(
            "cannot back up {}: no timestamp to file it under",
            path.display()
        ));
    }

    // Both levels hardened on their own: `ensure_owner_only_dir` sets the mode of
    // the leaf it is handed, and `backups/` is as much kova's directory as `dir`
    // is, so leaving it to the umask would be the one 0755 hole in a 0700 tree.
    // `dir` is asked for first for the same reason: `create_dir_all` would make
    // it at the umask, and it is the directory the rule is actually about.
    ensure_owner_only_dir(dir)?;
    let slot = dir.join("backups").join(&stamp);
    ensure_owner_only_dir(&dir.join("backups"))?;
    ensure_owner_only_dir(&slot)?;

    let relative = free_slot(dir, &stamp, base, &bytes)?;
    write_owner_only_bytes(&dir.join(&relative), &bytes)?;
    Ok(relative)
}

/// The name inside `backups/<stamp>/` this copy belongs under, relative to `dir`.
///
/// The journal records `backups/<stamp>/<file name>`, and two writes in the same
/// second both want that name. Overwriting would lose the copy undo needs: the
/// bytes from before the *first* write are the ones a restore puts back. So a
/// second copy gets a numeric suffix and both survive. Identical bytes mean it
/// is the same copy already, which keeps a re-run idempotent instead of
/// multiplying files nobody can attribute.
fn free_slot(dir: &Path, stamp: &str, base: &OsStr, bytes: &[u8]) -> Result<PathBuf, String> {
    for attempt in 0..100u32 {
        let mut name = base.to_os_string();
        if attempt > 0 {
            // Pushed onto the `OsString` rather than through `to_string_lossy`:
            // a file name that is not UTF-8 must not come back as a different
            // name, because an entry pointing at the wrong copy is worse than no
            // entry at all.
            name.push(format!(".{}", attempt + 1));
        }
        let candidate = PathBuf::from("backups").join(stamp).join(&name);
        match std::fs::read(dir.join(&candidate)) {
            Ok(existing) if existing == bytes => return Ok(candidate),
            // Taken by something else: this is a different copy, and the next
            // name is free.
            Ok(_) => continue,
            // Nothing is filed there. An unreadable directory is not a name to
            // reuse, but the write below fails with its own error anyway, so
            // there is nothing to invent here.
            Err(_) => return Ok(candidate),
        }
    }
    Err(format!(
        "cannot back up {}: too many copies already filed under {stamp}",
        base.to_string_lossy()
    ))
}

/// Replace `path` with `contents`, atomically.
///
/// The bytes go to a temporary file in the same directory -- `<name>.tmp`, the
/// convention the journal already uses -- and are renamed over the target, so a
/// reader sees the old file or the new one and never half of either. Same
/// directory rather than `/tmp`: `rename` is only atomic within one filesystem,
/// and a config file's own directory is the only one guaranteed to be the same
/// filesystem.
///
/// The temporary file takes the target's mode when there is a target, and that
/// is the opposite of [`write_owner_only`]'s rule on purpose. This writer is for
/// files kova does not own: a `.gitconfig` the user keeps at 0600 must not come
/// back 0644, and one at 0640 must not come back 0600 -- kova is putting the
/// user's own file back, not creating one of its own. With no target there is
/// nothing to preserve, so the file gets the umask default, the mode any other
/// tool would have given it.
///
/// A failure leaves no temporary file behind: the next run would find it and
/// have no way to tell a crashed write from a config file of kova's.
///
/// A symlink is resolved first and the *target* is what gets replaced -- see
/// [`resolve_through_links`]. The link survives; the dotfiles repo it points at
/// receives the new bytes.
pub fn write_atomic(path: &Path, contents: &str) -> Result<(), String> {
    let target = resolve_through_links(path)?;
    // What the messages call the file: the path the caller named, plus the file
    // it turned out to be when that is a different one.
    let named = if target.as_path() == path {
        path.display().to_string()
    } else {
        format!("{} (-> {})", path.display(), target.display())
    };
    let temporary = target.with_extension("tmp");

    // On Unix the descriptor is opened at the target's mode, so the temporary
    // file is never wider than the file it is about to become -- a gitconfig at
    // 0600 holding a token is not briefly 0644 in a home directory others can
    // read.
    #[cfg(unix)]
    let written = {
        use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};

        let existing = match std::fs::metadata(&target) {
            Ok(metadata) => Some(metadata.permissions().mode()),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => None,
            // Exists but cannot be inspected: refusing beats guessing a mode,
            // because the guess that widens a 0600 file to 0644 is exactly the
            // silent widening this writer exists to prevent (R8).
            Err(error) => return Err(format!("cannot write {named}: {error}")),
        };
        let mut options = std::fs::OpenOptions::new();
        options.write(true).create(true).truncate(true);
        if let Some(mode) = existing {
            options.mode(mode);
        }
        options
            .open(&temporary)
            .and_then(|mut file| {
                // A temporary file a crashed run left behind keeps its own mode
                // through `create`, and the descriptor is ours already: this
                // only ever makes it the mode the target will have.
                if let Some(mode) = existing {
                    file.set_permissions(std::fs::Permissions::from_mode(mode))?;
                }
                std::io::Write::write_all(&mut file, contents.as_bytes())
            })
            .map_err(|error| format!("cannot write {named}: {error}"))
    };

    // Not Unix: no mode to carry over, so this is a plain write.
    #[cfg(not(unix))]
    let written = std::fs::write(&temporary, contents)
        .map_err(|error| format!("cannot write {named}: {error}"));

    let renamed = written.and_then(|()| {
        std::fs::rename(&temporary, &target)
            .map_err(|error| format!("cannot write {named}: {error}"))
    });
    if renamed.is_err() {
        let _ = std::fs::remove_file(&temporary);
    }
    renamed
}

/// The file `path` really is: `path` itself when nothing is there yet, and the
/// end of the link chain when there is.
///
/// `.gitconfig` and `.zshrc` are very often symlinks into a dotfiles repo (stow,
/// chezmoi). `rename` replaces the *link*, not the file it points at, so a write
/// aimed at `path` would leave a regular file in the home directory, a dotfiles
/// repo that quietly stops receiving edits, and no error anywhere -- the silent
/// wrong result R8 forbids. So the chain is resolved once here and the whole
/// write happens at the end of it; the link survives and its target carries the
/// new bytes.
///
/// A dangling link is an error naming `path`: replacing it with a regular file
/// would be kova deciding the link was a mistake, and guessing a target would be
/// kova inventing a file the user never named.
fn resolve_through_links(path: &Path) -> Result<PathBuf, String> {
    // `symlink_metadata` answers "is anything at `path`", which `canonicalize`
    // cannot: it reports a dangling link and an absent path the same way, and the
    // two need opposite answers (write a new file vs. refuse).
    match std::fs::symlink_metadata(path) {
        Ok(metadata) => {
            let link = metadata.file_type().is_symlink();
            std::fs::canonicalize(path).map_err(|error| {
                if link {
                    format!(
                        "cannot write {}: it is a symlink whose target does not exist ({error})",
                        path.display()
                    )
                } else {
                    format!("cannot write {}: {error}", path.display())
                }
            })
        }
        // Nothing at `path`: a new file, so there is no link to respect.
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(path.to_path_buf()),
        // Something is there but cannot be inspected, and both guesses are about
        // which file the user's bytes end up in.
        Err(error) => Err(format!("cannot write {}: {error}", path.display())),
    }
}

/// Replace `path` with `contents`, filing the copy and the journal row that
/// make the write undoable.
///
/// This is the **only** place that knows the order, and it exists so that it
/// stays that way: `init` appending a block and `mcp sync` replacing a server
/// used to carry a copy each, two byte-identical message pairs and two chances
/// to put the copy after the write. The order is:
///
/// 1. stop if `journal` could not be read -- saving over it would throw away
///    every earlier row and leave this write looking like the only one kova ever
///    made. Before the copy and before the write, so nothing is touched;
/// 2. copy the file into `dir/backups/<at>/`, **before** the first byte
///    changes, so the copy is the file as it was;
/// 3. write through [`write_atomic`], which follows a dotfiles symlink and
///    gives the file back the mode it already had;
/// 4. record the row and save `dir/installed.toml`.
///
/// A target that is not there is written fresh and recorded with no backup: a
/// copy of nothing is not an undo, because restoring it would write an empty
/// file over one that never existed. Both callers arrive having read the file,
/// so this is the first-install case for `init` and a file that disappeared
/// mid-run for `mcp`.
///
/// The journal is a `&mut` and not loaded here because the two callers differ in
/// its lifetime, not in what happens to it: `init` writes one file per call and
/// loads one journal, `mcp sync` writes several in a run and keeps one journal so
/// an interrupted run keeps the rows for the files it already rewrote.
///
/// Returns the copy's location relative to `dir` (the value [`Entry::backup`]
/// stores), or `None` when there was nothing to copy.
///
/// Every failure is returned, and a failure after step 3 says so in as many
/// words: the file has changed and there is no row pointing at the copy, which
/// the user has to be told rather than left to discover (R8).
pub fn rewrite_with_journal(
    dir: &Path,
    journal: &mut Journal,
    path: &Path,
    contents: &str,
    kind: Kind,
    marker: Option<String>,
    at: &str,
) -> Result<Option<PathBuf>, String> {
    // A journal that cannot be read is refused, not replaced: saving over it
    // would throw away every earlier row, and leave this write looking like the
    // only one kova ever made. Checked before the copy and before the write, so
    // the common case leaves the file untouched instead of editing it and then
    // failing.
    if journal.damaged() {
        return Err(tf(
            "cannot record the write to {}: {} is not a readable journal; \
             move it aside and re-run",
            "无法记账，因此没有写入 {}：{} 不是可读的 journal；请把它移开再重跑",
            &[&path.display(), &journal_path(dir).display()],
        ));
    }

    // Before the write, never after: a file kova has already edited and cannot
    // put back is the failure this ledger exists to prevent.
    let backup = match std::fs::symlink_metadata(path) {
        Ok(_) => Some(backup(dir, path, at)?),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => None,
        // Something is there but cannot be inspected, so whether it can be
        // copied is a guess. Refusing beats writing over a file whose undo was
        // never filed (R8).
        Err(error) => {
            return Err(format!("cannot back up {}: {error}", path.display()));
        }
    };

    write_atomic(path, contents)?;

    journal.record(Entry {
        kind,
        path: path.to_path_buf(),
        marker,
        at: at.to_string(),
        backup: backup.clone(),
    });
    journal.save(dir).map_err(|error| {
        tf(
            "wrote {} but could not record it: {}",
            "已写入 {}，但记账失败：{}",
            &[&path.display(), &error],
        )
    })?;

    Ok(backup)
}

/// Note a shim, after `shim::install` has written it.
///
/// A shim is kova's own file in kova's own directory, so there is nothing to
/// copy: a backup would be a copy of a generated script, and restoring one is
/// not what an uninstall is for. The row is still needed, because "this file in
/// a shared directory is kova's" is a fact only the ledger holds -- deleting by
/// path with no row would be a global command deleting files nobody recorded.
///
/// The marker is the shim's own header line ([`crate::shim::MARKER`]), which is
/// what says which file kova wrote even if the row's path is the only thing read.
///
/// A journal that cannot be read is an error rather than something to overwrite,
/// and it says the shim is already on disk: the write happened before this was
/// called, so "nothing was done" would be false (R8).
pub fn note_shim(
    dir: &Path,
    journal: &mut Journal,
    path: &Path,
    marker: Option<String>,
    at: &str,
) -> Result<(), String> {
    if journal.damaged() {
        return Err(tf(
            "wrote {} but could not record it: {} is not a readable journal; move it aside \
             and re-run",
            "已写入 {}，但记账失败：{} 不是可读的 journal；请把它移开再重跑",
            &[&path.display(), &journal_path(dir).display()],
        ));
    }

    journal.record(Entry {
        kind: Kind::Shim,
        path: path.to_path_buf(),
        marker,
        at: at.to_string(),
        backup: None,
    });
    journal.save(dir).map_err(|error| {
        tf(
            "wrote {} but could not record it: {}",
            "已写入 {}，但记账失败：{}",
            &[&path.display(), &error],
        )
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The journal's `at` is also a path segment ([`stamp`] files a backup
    /// under it), so the shape has to be exactly one fixed-width RFC 3339
    /// string: a variable-width one would file two different days under the
    /// same name, and a `:` left in it is a directory Finder cannot show.
    #[test]
    fn the_timestamp_is_one_fixed_width_rfc_3339_string() {
        let at = now_rfc3339();

        assert_eq!(at.len(), 20, "{at}");
        assert_eq!(&at[4..5], "-", "{at}");
        assert_eq!(&at[7..8], "-", "{at}");
        assert_eq!(&at[10..11], "T", "{at}");
        assert_eq!(&at[13..14], ":", "{at}");
        assert_eq!(&at[16..17], ":", "{at}");
        assert!(at.ends_with('Z'), "{at}");
        assert!(
            at[..19]
                .chars()
                .all(|c| c.is_ascii_digit() || c == '-' || c == 'T' || c == ':'),
            "{at}"
        );
        assert_ne!(
            stamp(&at),
            at,
            "a stamp with no `:` to replace is a backup filed under the raw time"
        );
    }

    #[test]
    fn a_day_count_becomes_the_right_calendar_date() {
        assert_eq!(civil_from_days(0), (1970, 1, 1));
        assert_eq!(civil_from_days(11_017), (2000, 3, 1));
        assert_eq!(civil_from_days(19_782), (2024, 2, 29));
        assert_eq!(civil_from_days(20_812), (2026, 12, 25));
    }
}
