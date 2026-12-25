# Kova

**Multi-account git identity and credential manager**, with a native macOS
desktop GUI and a `kova` CLI (the upstream `gitwho` engine, renamed).

Kova 是一个多账号 git 身份与凭据管理工具：按仓库的 remote URL 自动切换 git
身份（姓名/邮箱/SSH 密钥）与 CLI 凭据（`gh` / `tea` / 本地 GitLab 系统钥匙串），
并提供一个只读的代码浏览桌面界面（文件树、内容搜索、提交历史与并排 diff、语法高亮、小地图）。

## Based on / 基于什么开发

Kova is a derivative of **[gitwho](https://github.com/DanielCarmingham/gitwho)** by
**Daniel Carmingham** (MIT licensed). The CLI, the `accounts.toml` model, the
provider/credential design (GitHub / Gitea / GitLab), and the R1–R15 design
principles come from the upstream project; Kova keeps that engine and adds the
desktop experience:

- **CLI core**: `kova` (Rust; the upstream `gitwho` engine) — repo-scoped identity via
  `includeIf "hasconfig:remote.*.url:"`, per-invocation credential injection
  through `gh` / `tea` shims, never storing tokens in config.
- **GUI**: `kova-gui` (shipped as **kova**)
  — written with **[CPUI](https://crates.io/crates/cpui) 0.2**, the pure-CPU
  immediate-mode GUI framework extracted from **[winc](https://github.com/DanielCarmingham/winc)**
  (its editor/diff/minimap/settings layouts are the visual reference for Kova's
  browser, history diff, minimap and settings page).
- **Other building blocks**: `syntect` + `two-face` (syntax highlighting,
  GitHub Light for light mode and winc's "墨蓝" dark palette for dark mode),
  Material Symbols paths for file icons, `objc2` dynamic AppKit bindings for
  the macOS menu bar item, `reqwest` + `serde_json` for update checks.

Original project: <https://github.com/DanielCarmingham/gitwho>
Kova repository: <https://github.com/legjs/kova>
Kova homepage: <https://legjs.github.io/kova/> · install skill for AI assistants:
<https://legjs.github.io/kova/SKILL.md> (source in `site/`)

## Features

### Desktop GUI (macOS)

- **Accounts**: manage `accounts.toml` from a dialog (add / edit / delete;
  GitHub, Gitea, GitLab; provider URL validation; comments preserved, atomic
  writes). The form has an **Authorization & credentials** section:
  - credential status probe for the account (gh login, tea login, GitLab
    keychain entry — read-only, never printing tokens);
  - **GitLab**: only the server and a Personal Access Token (scope `api`)
    are needed; the token is verified against `/api/v4/user`, the login/
    email/git name/matches are filled from the answer and the token goes
    to the keychain for HTTPS. A new GitLab account discovers the server
    (and username) from the keychain metadata of existing http(s)
    credentials, so a machine that already pushes to the company GitLab
    needs no typing beyond the token.
  - **embedded CLI login** for gh and tea behind a pseudo-terminal:
    GitHub runs `gh auth login --web --clipboard --hostname github.com
    --git-protocol https`, automatically answers gh's git-credentials and
    "Press Enter to open…" prompts (and terminal cursor queries), so the
    browser opens by itself with the one-time code on the clipboard; the
    user only authorizes the device in the browser and gh stores the
    token (the dialog shows progress and closes on success); the form then
    fills itself from `gh api user` — login, email and git name when
    empty, the account name and a `github.com/<login>/**` match pattern —
    so authorization can be the first step on a blank New-account form.
    Gitea runs
    `tea login add` with an interactive input line;
  - **HTTP credentials** for http(s) GitLab/Gitea accounts: username and
    password saved to the macOS keychain through `git credential-osxkeychain`
    (stdin, never argv, never accounts.toml) and removable again. For
    GitLab, use a Personal Access Token (scope `api`) as the password: it
    serves both HTTPS and the repository list.
- **GitLab repositories** are listed through the GitLab REST API
  (`/api/v4/projects?membership=true`, paginated) using that keychain
  credential — there is no `glab` dependency.
- **Repositories sidebar**: all repositories of every account, grouped by
  account, with clone, filter, recent history and a per-repo mark.
- **Remote browsing, no clone**: an uncloned GitHub or GitLab repository
  opens read-only through its provider's REST API with the account's own
  credential — file tree, README, code preview, content search and commit
  history with split diffs. Nothing is cloned or written to disk; the
  default branch is shown. Gitea remote browsing is not supported yet.
- **Browser panels**: three icon tabs — **Files / Search / History**
  - Files: working-tree tree with coloured per-type icons, git status tints,
    tabs, read-only code preview with line-number gutter and syntax colours.
  - Search: content search over the repository (`git ls-files`, ignores
    `.gitignore`, skips binaries), click a hit to open the file at that line.
  - History: commit list with changed files and `+N −M` counts; selecting a
    file shows a **side-by-side split diff** (old/new gutters, syntax colours,
    added/modified/deleted tints in winc's shades, `N 行未改动` fold rows).
- **Minimap**: pinned at the right edge of the preview, syntax-coloured
  miniature rows, viewport slider, press & drag to scroll.
- **Settings** (`gui.toml` beside `accounts.toml`): editor font, size, line
  height, weight, tab width, line numbers, minimap; appearance; interface
  language.
- **Languages**: English (default), 简体中文, 繁體中文 — switch in
  Settings › General or via `language = "en" | "zh-CN" | "zh-TW"`.
- **Appearance**: System / Light / Dark, switchable from the settings page,
  the toolbar icon, or the menu bar item.
- **Menu bar item**: monochrome version of the app icon (the two overlapping
  circles), Chinese/English menus, show window, theme, settings, check for
  updates, quit.
- **Updates**: Sparkle 2 automatic updates from the appcast on `gh-pages`
  (EdDSA-signed archives, signed appcast, binary delta with full-archive
  fallback), including pre-releases. The app is currently ad-hoc signed and
  not notarized: this is self-use distribution, and first install on another
  Mac may still be affected by Gatekeeper. A lightweight release-page check
  remains as a fallback for unbundled builds.
- **Changelog**: bilingual Chinese/English release notes in `CHANGELOG.md`,
  embedded in the app and viewable from Settings › About › “View changelog”.

### CLI (the upstream gitwho engine, command name `kova`)

```sh
kova init               # dry run: lists every step, writes nothing
kova init --write       # creates ~/.config/kova, scaffolds accounts.toml
kova doctor             # read-only wiring check
kova sync               # write gitconfig rules and credential helpers
kova exec -- <cmd>      # run with this repository's credential injected
kova publish ...        # create the repo on the account's server and push
kova uninstall          # undo the wiring: dry run, --write applies, --purge also
                        # deletes ~/.config/kova
kova guard install      # per-repository git hooks: refuse a commit made as the
                        # wrong account (`remove` / `status` / `check`)
```

Everything kova writes outside `~/.config/kova` — the `[include]` block in
your gitconfig, the `PATH` line in your shell rc file, a rewrapped MCP server,
a shim — is recorded in `~/.config/kova/installed.toml`, with the file as it
was before each write under `~/.config/kova/backups/`. That record is what
`kova uninstall` undoes from: it removes kova's own block by marker (never
restoring a backup over what you added since) and names anything it cannot undo
instead of skipping it.

`kova guard` is per repository and never installed by default: `init` ends by
pointing at it. It chains a hook that was already there (`<hook>.kova-original`)
rather than replacing it, and `--no-verify` still bypasses a single commit.

`kv` is the short alias for the same CLI: `kv init`, `kv exec -- gh ...`,
`kv whoami`, etc. `kova` remains the primary name (and the name generated
wiring uses).

The CLI prints in English by default and Simplified Chinese when the
language is set: `kova config lang zh-CN`, the GUI settings page (通用 ›
CLI 输出语言), or the `KOVA_LANG` env var for a one-off override. Unset, it
follows the system language. Some deep error messages remain English. See
the upstream docs and `docs/` in this repo for the full `accounts.toml`
format, installation and release workflow notes.

## Build & install

Requirements: macOS 13+, Rust (stable). The GUI is macOS-only; the CLI also
builds on Linux.

```sh
# build both packages
cargo build --release --workspace

# bundle kova.app (same layout as the release artifacts)
cargo build --release -p kova-gui
APP=dist/kova.app
mkdir -p "$APP/Contents/MacOS" "$APP/Contents/Resources" "$APP/Contents/Frameworks"
cp target/release/kova-gui "$APP/Contents/MacOS/kova"
cp kova-gui/resources/Info.plist "$APP/Contents/Info.plist"
cp kova-gui/resources/kova.icns "$APP/Contents/Resources/kova.icns"
# Sparkle is not linked into the Rust binary; it is loaded from the bundle.
curl -fsSL https://github.com/sparkle-project/Sparkle/releases/download/2.11.0/Sparkle-2.11.0.tar.xz -o /tmp/Sparkle.tar.xz
mkdir -p /tmp/sparkle && tar -xJf /tmp/Sparkle.tar.xz -C /tmp/sparkle
cp -R /tmp/sparkle/Sparkle.framework "$APP/Contents/Frameworks/Sparkle.framework"
codesign --force --deep --sign - "$APP/Contents/Frameworks/Sparkle.framework"
codesign --force --deep --sign - "$APP"
open "$APP"
```

Prebuilt beta artifacts (`kova-<version>-macos-arm64.zip` with `kova.app`,
plus the `kova-<version>-macos-arm64` and `kv-<version>-macos-arm64` CLI
binaries) are attached to
[GitHub Releases](https://github.com/legjs/kova/releases).

The GUI's own settings live in `~/.config/kova/gui.toml`; the CLI uses
`~/.config/kova/accounts.toml` (override with `KOVA_CONFIG`).

## Automatic builds

Pushing a version tag such as `v0.5.0-beta.1` runs
`.github/workflows/release.yml`, which builds the release binary, bundles
`kova.app` with Sparkle, computes checksums and publishes a GitHub Release
(marked as a pre-release when the tag carries a SemVer pre-release suffix).
The workflow also generates a signed Sparkle appcast and binary delta
updates, publishes them on the `gh-pages` branch, and the app's Sparkle
updater reads `raw.githubusercontent.com/legjs/kova/gh-pages/appcast.xml`.

The app is currently signed ad-hoc, not with Apple Developer ID, and is not
notarized. That makes Sparkle updates suitable for self-use only; a first
install on another Mac may still be affected by Gatekeeper. The EdDSA update
signature is still enforced (public key in `Info.plist`, private key in the
`SPARKLE_ED_PRIVATE_KEY` CI secret). Keep that secret: if it is lost, existing
builds cannot verify future appcasts.

## License

MIT. Original `gitwho` © 2026 Daniel Carmingham; Kova modifications and the
desktop application © 2026 legjs and kova contributors. See [LICENSE](LICENSE).
