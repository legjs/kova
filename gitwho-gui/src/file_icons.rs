//! The file tree's icons, by what a file is.
//!
//! winc's file tree tells file kinds apart at a glance -- a Rust file from a
//! JSON one, a Dockerfile from a lock -- and the eye finds the file it came
//! for by shape before it reads the name. This is kova's translation of
//! that, on cpui-icons' own file glyphs: the same idea, the icons already
//! in the binary (R8: no icons of our own to draw and keep in step).
//!
//! The mapping is by the whole name first (Dockerfile, lock files, package
//! manifests -- the files whose *name* is their kind), then by extension.
//! What nothing recognises is a plain document, which is what it is.

use cpui::IconName;

/// The icon for a file called `name`, by its kind.
pub fn file_icon(name: &str) -> IconName {
    let lower = name.to_ascii_lowercase();
    let stem = lower.split('.').next().unwrap_or(&lower);

    // The files whose whole name is their kind.
    match lower.as_str() {
        "dockerfile" | "containerfile" | ".dockerignore" => return IconName::FileDocker,
        ".gitignore"
        | ".gitattributes"
        | ".gitmodules"
        | ".gitkeep"
        | ".gitconfig"
        | ".git-blame-ignore-revs"
        | ".mailmap" => return IconName::FileGit,
        "license" | "licence" | "copying" | "notice" => return IconName::FileLicense,
        "makefile" | "gnumakefile" | "cmakelists.txt" => return IconName::FileShell,
        _ => {}
    }
    // README, by its stem: README.md, Readme.rst -- the name before the
    // extension is what says it.
    if stem == "readme" {
        return IconName::FileInfo;
    }
    if lower.starts_with("dockerfile.") || lower.ends_with(".dockerfile") {
        return IconName::FileDocker;
    }
    if (stem == "docker-compose" || stem == "compose")
        && (lower.ends_with(".yml") || lower.ends_with(".yaml"))
    {
        return IconName::FileDocker;
    }
    // Lock files: a lock, whatever their format would say.
    let locks = [
        "package-lock.json",
        "npm-shrinkwrap.json",
        "pnpm-lock.yaml",
        "yarn.lock",
        "bun.lock",
        "bun.lockb",
        "deno.lock",
        "cargo.lock",
        "poetry.lock",
        "pdm.lock",
        "pipfile.lock",
        "composer.lock",
        "gemfile.lock",
        "podfile.lock",
        "package.resolved",
        "pubspec.lock",
        "mix.lock",
        "rebar.lock",
        "shard.lock",
        "go.sum",
        "go.work.sum",
        "flake.lock",
        "uv.lock",
        "gradle.lockfile",
        "packages.lock.json",
        "conan.lock",
    ];
    if locks.contains(&lower.as_str()) {
        return IconName::FileLock;
    }
    // Package manifests: the project's own file, the one the tree is
    // opened to find.
    let manifests = [
        "package.json",
        "deno.json",
        "deno.jsonc",
        "cargo.toml",
        "go.mod",
        "go.work",
        "pyproject.toml",
        "setup.py",
        "setup.cfg",
        "composer.json",
        "gemfile",
        "podfile",
        "package.swift",
        "pubspec.yaml",
        "mix.exs",
        "rebar.config",
        "dune-project",
        "build.sbt",
        "project.toml",
        "build.zig.zon",
        "shard.yml",
        "conanfile.txt",
        "conanfile.py",
        "vcpkg.json",
        "build.gradle",
        "build.gradle.kts",
        "settings.gradle",
        "settings.gradle.kts",
        "build.zig",
        "meson.build",
        "meson_options.txt",
        "workspace.bazel",
        "module.bazel",
        "sconstruct",
        "sconscript",
        "justfile",
        "justfile.toml",
        "vagrantfile",
        "jenkinsfile",
        "cmakelists.txt",
    ];
    if manifests.contains(&lower.as_str()) || stem.starts_with("requirements") {
        return IconName::FilePackage;
    }
    if stem == "requirements" && (lower.ends_with(".txt") || lower.ends_with(".in")) {
        return IconName::FilePackage;
    }

    // By extension.
    let extension = lower.rsplit_once('.').map(|(_, ext)| ext).unwrap_or("");
    match extension {
        "rs" | "c" | "cpp" | "cc" | "h" | "hpp" | "py" | "js" | "jsx" | "mjs" | "cjs" | "ts"
        | "tsx" | "go" | "java" | "kt" | "kts" | "rb" | "php" | "swift" | "scala" | "zig"
        | "lua" | "nim" | "cr" | "ex" | "exs" | "erl" | "hs" | "ml" | "clj" | "dart" | "m"
        | "mm" | "cs" | "fs" | "jl" | "r" | "pl" | "sh" | "asm" | "s" | "v" | "sv" | "vue"
        | "svelte" => IconName::FileCode,
        "json" | "jsonc" | "json5" | "ndjson" => IconName::FileJson,
        "toml" | "yaml" | "yml" | "ini" | "cfg" | "conf" | "rc" | "properties" | "editorconfig"
        | "plist" => IconName::FileConfig,
        "md" | "markdown" | "mdx" | "rst" | "adoc" => IconName::FileMarkdown,
        "png" | "jpg" | "jpeg" | "gif" | "webp" | "bmp" | "svg" | "ico" | "tiff" | "exr"
        | "hdr" | "psd" | "sketch" | "fig" | "xcf" | "raw" | "cr2" | "nef" | "dng" => {
            IconName::FileImage
        }
        "zip" | "tar" | "gz" | "bz2" | "xz" | "zst" | "lz4" | "rar" | "7z" | "dmg" | "iso"
        | "jar" | "war" | "apk" | "aab" | "ipa" | "deb" | "rpm" | "pkg" | "msi" | "tgz"
        | "tbz2" => IconName::FileArchive,
        "mp3" | "wav" | "flac" | "aac" | "ogg" | "oga" | "m4a" | "wma" | "aiff" | "opus"
        | "mid" | "midi" => IconName::FileAudio,
        "mp4" | "m4v" | "mov" | "avi" | "mkv" | "webm" | "flv" | "wmv" | "mpg" | "mpeg" | "3gp"
        | "ogv" => IconName::FileVideo,
        "ttf" | "otf" | "woff" | "woff2" | "eot" | "pfb" => IconName::FileFont,
        "csv" | "tsv" | "xlsx" | "xls" | "numbers" | "ods" | "parquet" | "arrow" | "feather"
        | "orc" | "npz" | "npy" | "pkl" | "pickle" => IconName::FileData,
        "sql" | "db" | "sqlite" | "sqlite3" | "duckdb" | "mdb" => IconName::Database,
        "pem" | "crt" | "cer" | "key" | "p12" | "pfx" | "pub" | "asc" | "gpg" | "p7c" | "p7b"
        | "csr" => IconName::FileLock,
        "env" | "local" => IconName::FileKey,
        "lock" => IconName::FileLock,
        "log" | "txt" | "text" | "doc" | "docx" | "pages" | "odt" | "rtf" | "nfo" => {
            IconName::FileText
        }
        "html" | "htm" | "xhtml" | "css" | "scss" | "sass" | "less" | "styl" => IconName::FileCode,
        "pdf" | "epub" | "mobi" | "azw3" | "djvu" | "fb2" => IconName::FileBinary,
        "dylib" | "so" | "dll" | "exe" | "bin" | "o" | "a" | "pyc" | "class" | "wasm" | "elf"
        | "node" | "dSYM" => IconName::FileBinary,
        "" => IconName::FileText,
        _ => IconName::FileText,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The files whose name is their kind, recognised by the whole name.
    #[test]
    fn the_files_whose_name_is_their_kind() {
        assert_eq!(file_icon("Dockerfile"), IconName::FileDocker);
        assert_eq!(file_icon(".gitignore"), IconName::FileGit);
        assert_eq!(file_icon("LICENSE"), IconName::FileLicense);
        assert_eq!(file_icon("README.md"), IconName::FileInfo);
        assert_eq!(file_icon("Cargo.lock"), IconName::FileLock);
        assert_eq!(file_icon("package-lock.json"), IconName::FileLock);
        assert_eq!(file_icon("Cargo.toml"), IconName::FilePackage);
        assert_eq!(file_icon("package.json"), IconName::FilePackage);
    }

    /// The languages, by extension.
    #[test]
    fn the_languages_by_extension() {
        assert_eq!(file_icon("main.rs"), IconName::FileCode);
        assert_eq!(file_icon("app.tsx"), IconName::FileCode);
        assert_eq!(file_icon("config.json"), IconName::FileJson);
        assert_eq!(file_icon("kova.toml"), IconName::FileConfig);
        assert_eq!(file_icon("notes.md"), IconName::FileMarkdown);
        assert_eq!(file_icon("logo.png"), IconName::FileImage);
        assert_eq!(file_icon("bundle.zip"), IconName::FileArchive);
        assert_eq!(file_icon("song.mp3"), IconName::FileAudio);
        assert_eq!(file_icon("clip.mp4"), IconName::FileVideo);
        assert_eq!(file_icon("data.csv"), IconName::FileData);
        assert_eq!(file_icon("server.pem"), IconName::FileLock);
        assert_eq!(file_icon("main"), IconName::FileText);
    }
}
