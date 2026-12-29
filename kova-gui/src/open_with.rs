//! The applications that can open a folder, read from the machine.
//!
//! The 打开方式 menu used to name four apps; three of them were a guess
//! about the machine, and a guess that names an app that is not installed
//! is a menu item that does nothing (R8). The list here is what Launch
//! Services knows: every application bundle under the standard roots that
//! declares, in its own Info.plist, that it edits folders (`public.folder`,
//! or the pre-UTI `fold` OSType, with the Editor role). What is installed
//! is what is offered.

use std::path::{Path, PathBuf};

/// One application that can open a folder.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FolderEditor {
    /// The bundle's display name, as the menu item says it.
    pub name: String,
    /// The bundle's own path, as `open -a` takes it.
    pub path: PathBuf,
}

/// The standard roots application bundles live under.
fn roots() -> Vec<PathBuf> {
    let mut roots = vec![
        PathBuf::from("/Applications"),
        PathBuf::from("/System/Applications"),
    ];
    if let Some(home) = std::env::var_os("HOME") {
        roots.push(PathBuf::from(home).join("Applications"));
    }
    roots
}

/// Every installed application that declares it edits folders.
///
/// The scan is of the roots' top level and each root's `Utilities`;
/// application bundles do not nest deeper in practice, and a deeper scan
/// would read every Info.plist on the machine to find none.
pub fn folder_editors_in(roots: &[PathBuf]) -> Vec<FolderEditor> {
    let mut apps = Vec::new();
    for root in roots {
        let mut dirs = vec![root.clone(), root.join("Utilities")];
        // Some machines keep user apps one level down (Setapp does this).
        if let Ok(entries) = std::fs::read_dir(root) {
            for entry in entries.flatten() {
                let path = entry.path();
                if path.is_dir() && !path.to_string_lossy().ends_with(".app") {
                    dirs.push(path);
                }
            }
        }
        for dir in dirs {
            let Ok(entries) = std::fs::read_dir(&dir) else {
                continue;
            };
            for entry in entries.flatten() {
                let path = entry.path();
                if !path.to_string_lossy().ends_with(".app") {
                    continue;
                }
                if let Some(app) = reads_folder_editor(&path) {
                    apps.push(app);
                }
            }
        }
    }
    apps.sort_by(|a, b| a.name.cmp(&b.name));
    apps.dedup_by(|a, b| a.name == b.name);
    apps
}

/// The application at `path`, when its own Info.plist says it edits folders.
fn reads_folder_editor(path: &Path) -> Option<FolderEditor> {
    let info = plist::Value::from_file(path.join("Contents/Info.plist")).ok()?;
    let types = info
        .as_dictionary()?
        .get("CFBundleDocumentTypes")?
        .as_array()?;

    let edits_folders = types.iter().any(|entry| {
        let dict = match entry.as_dictionary() {
            Some(dict) => dict,
            None => return false,
        };
        let role = dict
            .get("CFBundleTypeRole")
            .and_then(plist::Value::as_string);
        if role != Some("Editor") {
            return false;
        }
        let declares = dict
            .get("LSItemContentTypes")
            .and_then(plist::Value::as_array)
            .is_some_and(|types| types.iter().any(|t| t.as_string() == Some("public.folder")));
        let legacy = dict
            .get("CFBundleTypeOSTypes")
            .and_then(plist::Value::as_array)
            .is_some_and(|types| types.iter().any(|t| t.as_string() == Some("fold")));
        declares || legacy
    });
    if !edits_folders {
        return None;
    }

    // The name the menu says is the one Finder says: the display name,
    // and when the plist has none, the bundle directory's own name minus
    // `.app`. CFBundleName is a technical short name (Visual Studio Code's
    // is "Code") and is not what a person calls the app.
    let name = info
        .as_dictionary()?
        .get("CFBundleDisplayName")
        .and_then(plist::Value::as_string)
        .map(str::to_string)
        .unwrap_or_else(|| {
            path.file_name()
                .map(|name| name.to_string_lossy().trim_end_matches(".app").to_string())
                .unwrap_or_default()
        });

    Some(FolderEditor {
        name,
        path: path.to_path_buf(),
    })
}

/// The installed folder editors, computed once per run.
///
/// The scan reads every application bundle's Info.plist; that is a walk of
/// the Applications directories, not a per-frame cost, so it happens once
/// and the menu reads the cache. Applications installed after the app
/// started appear after the next launch -- the same freshness Finder's
/// own list has after an install.
pub fn folder_editors() -> Vec<FolderEditor> {
    static EDITORS: std::sync::OnceLock<Vec<FolderEditor>> = std::sync::OnceLock::new();
    EDITORS.get_or_init(|| folder_editors_in(&roots())).clone()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn write_app(dir: &Path, name: &str, declares_folder: bool, role: &str) {
        let app = dir.join(format!("{name}.app/Contents"));
        std::fs::create_dir_all(&app).unwrap();
        let folder_type = if declares_folder {
            r#"<key>LSItemContentTypes</key><array><string>public.folder</string></array>"#
        } else {
            r#"<key>CFBundleTypeExtensions</key><array><string>txt</string></array>"#
        };
        std::fs::write(
            app.join("Info.plist"),
            format!(
                r#"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>CFBundleName</key><string>{name}</string>
  <key>CFBundleDocumentTypes</key>
  <array>
    <dict>
      <key>CFBundleTypeName</key><string>Folder</string>
      <key>CFBundleTypeRole</key><string>{role}</string>
      {folder_type}
    </dict>
  </array>
</dict>
</plist>"#
            ),
        )
        .unwrap();
    }

    /// Only apps that declare folder editing are offered; a viewer or a
    /// text-only app is not, and neither is an app that is not there.
    #[test]
    fn the_menu_offers_what_is_installed_and_declares_folders() {
        let dir = tempfile::tempdir().expect("tempdir");
        write_app(dir.path(), "AnEditor", true, "Editor");
        write_app(dir.path(), "AViewer", true, "Viewer");
        write_app(dir.path(), "ATextEditor", false, "Editor");

        let editors = folder_editors_in(&[dir.path().to_path_buf()]);

        assert_eq!(editors.len(), 1, "only the folder editor: {editors:?}");
        assert_eq!(editors[0].name, "AnEditor");
        assert_eq!(editors[0].path, dir.path().join("AnEditor.app"));
    }

    /// The legacy `fold` OSType counts as the same declaration.
    #[test]
    fn the_legacy_fold_ostype_counts() {
        let dir = tempfile::tempdir().expect("tempdir");
        let app = dir.path().join("Old.app/Contents");
        std::fs::create_dir_all(&app).unwrap();
        std::fs::write(
            app.join("Info.plist"),
            r#"<?xml version="1.0" encoding="UTF-8"?>
<plist version="1.0"><dict>
  <key>CFBundleName</key><string>Old</string>
  <key>CFBundleDocumentTypes</key><array><dict>
    <key>CFBundleTypeRole</key><string>Editor</string>
    <key>CFBundleTypeOSTypes</key><array><string>fold</string></array>
  </dict></array>
</dict></plist>"#,
        )
        .unwrap();

        let editors = folder_editors_in(&[dir.path().to_path_buf()]);
        assert_eq!(
            editors.len(),
            1,
            "the legacy declaration counts: {editors:?}"
        );
    }

    /// On the real machine the list is the installed editors, sorted, and
    /// does not name anything that is not there.
    #[test]
    fn the_real_machine_lists_installed_editors_only() {
        let editors = folder_editors_in(&roots());
        assert!(
            editors.iter().all(|app| app.path.exists()),
            "every offered app must exist: {editors:?}"
        );
        // The machine this is developed on has at least one real editor;
        // an empty list would mean the scan read nothing.
        assert!(!editors.is_empty(), "the scan found no editors at all");
    }
}
