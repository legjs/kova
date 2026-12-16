//! The file tree's icons, by what a file is: Google's Material Symbols.
//!
//! The user asked for the file browser's directory and file icons in
//! Google's scheme, so the mapping now paints Material Symbols (the
//! rounded, 400-weight set; see material_icons.rs for the paths) rather
//! than cpui-icons' glyphs. The classification is unchanged: winc's file
//! tree tells file kinds apart at a glance, by the whole name first
//! (Dockerfile, lock files, package manifests), then by extension. What
//! nothing recognises is a plain document.

use crate::material_icons::MaterialIcon;

/// The icon for a file called `name`, by its kind.
pub fn material_for(name: &str) -> MaterialIcon {
    let lower = name.to_ascii_lowercase();
    let stem = lower.split('.').next().unwrap_or(&lower);

    // The files whose whole name is their kind.
    match lower.as_str() {
        "dockerfile" | "containerfile" | ".dockerignore" => return MaterialIcon::DeployedCode,
        ".gitignore"
        | ".gitattributes"
        | ".gitmodules"
        | ".gitkeep"
        | ".gitconfig"
        | ".git-blame-ignore-revs"
        | ".mailmap" => return MaterialIcon::ForkRight,
        "license" | "licence" | "copying" | "notice" => return MaterialIcon::License,
        "makefile" | "gnumakefile" | "cmakelists.txt" => return MaterialIcon::Terminal,
        _ => {}
    }
    // README, by its stem: README.md, Readme.rst -- the name before the
    // extension is what says it.
    if stem == "readme" {
        return MaterialIcon::Article;
    }
    if lower.starts_with("dockerfile.") || lower.ends_with(".dockerfile") {
        return MaterialIcon::DeployedCode;
    }
    if (stem == "docker-compose" || stem == "compose")
        && (lower.ends_with(".yml") || lower.ends_with(".yaml"))
    {
        return MaterialIcon::DeployedCode;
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
        return MaterialIcon::Lock;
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
        return MaterialIcon::Package2;
    }
    if stem == "requirements" && (lower.ends_with(".txt") || lower.ends_with(".in")) {
        return MaterialIcon::Package2;
    }

    // By extension.
    let extension = lower.rsplit_once('.').map(|(_, ext)| ext).unwrap_or("");
    match extension {
        "rs" | "c" | "cpp" | "cc" | "h" | "hpp" | "py" | "js" | "jsx" | "mjs" | "cjs" | "ts"
        | "tsx" | "go" | "java" | "kt" | "kts" | "rb" | "php" | "swift" | "scala" | "zig"
        | "lua" | "nim" | "cr" | "ex" | "exs" | "erl" | "hs" | "ml" | "clj" | "dart" | "m"
        | "mm" | "cs" | "fs" | "jl" | "r" | "pl" | "sh" | "asm" | "s" | "v" | "sv" | "vue"
        | "svelte" => MaterialIcon::Code,
        "json" | "jsonc" | "json5" | "ndjson" => MaterialIcon::DataObject,
        "toml" | "yaml" | "yml" | "ini" | "cfg" | "conf" | "rc" | "properties" | "editorconfig"
        | "plist" => MaterialIcon::Settings,
        "md" | "markdown" | "mdx" | "rst" | "adoc" => MaterialIcon::Markdown,
        "png" | "jpg" | "jpeg" | "gif" | "webp" | "bmp" | "svg" | "ico" | "tiff" | "exr"
        | "hdr" | "psd" | "sketch" | "fig" | "xcf" | "raw" | "cr2" | "nef" | "dng" => {
            MaterialIcon::Image
        }
        "zip" | "tar" | "gz" | "bz2" | "xz" | "zst" | "lz4" | "rar" | "7z" | "dmg" | "iso"
        | "jar" | "war" | "apk" | "aab" | "ipa" | "deb" | "rpm" | "pkg" | "msi" | "tgz"
        | "tbz2" => MaterialIcon::Archive,
        "mp3" | "wav" | "flac" | "aac" | "ogg" | "oga" | "m4a" | "wma" | "aiff" | "opus"
        | "mid" | "midi" => MaterialIcon::AudioFile,
        "mp4" | "m4v" | "mov" | "avi" | "mkv" | "webm" | "flv" | "wmv" | "mpg" | "mpeg" | "3gp"
        | "ogv" => MaterialIcon::VideoFile,
        "ttf" | "otf" | "woff" | "woff2" | "eot" | "pfb" => MaterialIcon::FontDownload,
        "csv" | "tsv" | "xlsx" | "xls" | "numbers" | "ods" | "parquet" | "arrow" | "feather"
        | "orc" | "npz" | "npy" | "pkl" | "pickle" => MaterialIcon::TableChart,
        "sql" | "db" | "sqlite" | "sqlite3" | "duckdb" | "mdb" => MaterialIcon::Database,
        "pem" | "crt" | "cer" | "key" | "p12" | "pfx" | "pub" | "asc" | "gpg" | "p7c" | "p7b"
        | "csr" => MaterialIcon::Lock,
        "env" | "local" => MaterialIcon::Key,
        "lock" => MaterialIcon::Lock,
        "log" | "txt" | "text" | "doc" | "docx" | "pages" | "odt" | "rtf" | "nfo" => {
            MaterialIcon::Description
        }
        "html" | "htm" | "xhtml" | "css" | "scss" | "sass" | "less" | "styl" => MaterialIcon::Code,
        "pdf" | "epub" | "mobi" | "azw3" | "djvu" | "fb2" => MaterialIcon::Binary,
        "dylib" | "so" | "dll" | "exe" | "bin" | "o" | "a" | "pyc" | "class" | "wasm" | "elf"
        | "node" | "dSYM" => MaterialIcon::Binary,
        "" => MaterialIcon::Description,
        _ => MaterialIcon::Description,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The files whose name is their kind, recognised by the whole name.
    #[test]
    fn the_files_whose_name_is_their_kind() {
        assert_eq!(material_for("Dockerfile"), MaterialIcon::DeployedCode);
        assert_eq!(material_for(".gitignore"), MaterialIcon::ForkRight);
        assert_eq!(material_for("LICENSE"), MaterialIcon::License);
        assert_eq!(material_for("README.md"), MaterialIcon::Article);
        assert_eq!(material_for("Cargo.lock"), MaterialIcon::Lock);
        assert_eq!(material_for("package-lock.json"), MaterialIcon::Lock);
        assert_eq!(material_for("Cargo.toml"), MaterialIcon::Package2);
        assert_eq!(material_for("package.json"), MaterialIcon::Package2);
    }

    /// The languages, by extension.
    #[test]
    fn the_languages_by_extension() {
        assert_eq!(material_for("main.rs"), MaterialIcon::Code);
        assert_eq!(material_for("app.tsx"), MaterialIcon::Code);
        assert_eq!(material_for("config.json"), MaterialIcon::DataObject);
        assert_eq!(material_for("kova.toml"), MaterialIcon::Settings);
        assert_eq!(material_for("notes.md"), MaterialIcon::Markdown);
        assert_eq!(material_for("logo.png"), MaterialIcon::Image);
        assert_eq!(material_for("bundle.zip"), MaterialIcon::Archive);
        assert_eq!(material_for("song.mp3"), MaterialIcon::AudioFile);
        assert_eq!(material_for("clip.mp4"), MaterialIcon::VideoFile);
        assert_eq!(material_for("data.csv"), MaterialIcon::TableChart);
        assert_eq!(material_for("server.pem"), MaterialIcon::Lock);
        assert_eq!(material_for("main"), MaterialIcon::Description);
    }
}
