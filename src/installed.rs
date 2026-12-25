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

use std::path::{Path, PathBuf};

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
    /// undone by the path alone (a shim binary, a hook).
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

    /// Whether the journal file existed but could not be read as one.
    ///
    /// A caller that gets `true` must not treat [`Journal::entries`] as the
    /// complete truth, and must not save over the file without saying so.
    pub fn damaged(&self) -> bool {
        self.damaged
    }

    /// Note one write. Replaces an existing row for the same kind and path,
    /// because the row describes what is on the machine *now*: a second
    /// `init --write` over the same gitconfig is the same include block with a
    /// newer backup, not a second thing to undo.
    pub fn record(&mut self, entry: Entry) {
        self.entries
            .retain(|known| !(known.kind == entry.kind && known.path == entry.path));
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
/// kova's own files are 0600 from the moment they exist. On Unix the mode is
/// passed to the `open` that creates the file (`OpenOptionsExt::mode`), not
/// applied afterwards: a create-then-chmod would leave a window in which the
/// new file is world-readable at 0666 & !umask. `mode` is filtered by the
/// umask, which can only remove bits, so the file is never wider than 0600.
///
/// The handle is re-tightened too, because `mode` says nothing about a file
/// that already existed -- a temporary file left behind by a crash. That case
/// has no window either: the descriptor is already ours when the `fchmod`
/// runs, and it only ever narrows the mode.
///
/// On other platforms there is no mode to set, so this is a plain write; the
/// permission rule is Unix-only.
pub fn write_owner_only(path: &Path, contents: &str) -> Result<(), String> {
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
                std::io::Write::write_all(&mut file, contents.as_bytes())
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
