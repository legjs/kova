---
name: kova-install
description: Install and set up Kova — the multi-account git identity and credential manager for macOS, with a desktop app (kova.app) and a CLI (kova / kv). Use when the user wants per-repository git accounts (two GitHub/GitLab accounts on one machine without `gh auth switch`), asks to install kova or kv, wants the kova.app desktop app, or wants the git identity and CLI credential chosen automatically per repository.
---

# Installing and setting up Kova

Kova picks the git identity (name / email / SSH key) and the CLI credential
**per repository**, keyed on the remote URL, so two accounts work side by side
on one machine without ever switching a global account.

- Homepage: <https://legjs.github.io/kova/>
- Repository: <https://github.com/legjs/kova>
- This skill: English — <https://legjs.github.io/kova/SKILL.md>
  中文版 — <https://legjs.github.io/kova/SKILL.zh-CN.md>

## 0. What it is, and what it is not

Read this before running anything. These are the rules the tool itself follows.

| Fact | What it means |
|---|---|
| **It stores no tokens** | GitHub's token stays in `gh`; GitLab's credential stays in the system keychain. Read on demand, never written to `accounts.toml`. |
| **It does not replace gh** | `gh pr list`, `gh api` and the rest work as always; kova only decides *which account* runs them. |
| **An account belongs to a repository** | Resolution is keyed on the remote URL (`includeIf "hasconfig:remote.*.url:"`), not on where the clone sits on disk. |
| **No global switching** | There is no `gh auth switch`-style operation; every git/gh process gets its own environment. |
| **It says when it cannot decide** | An unresolvable repository reports `Unmatched` / `Default` and the helper refuses, instead of silently using the default account. |

**Therefore:** GitHub accounts need `gh` (it holds the token). SSH-only or
GitLab (http) accounts do not.

## 1. Check the environment

```sh
sw_vers -productVersion        # macOS 13+
git --version                  # git 2.36+ (hasconfig:remote.*.url:)
command -v gh && gh --version  # only if the user has GitHub accounts
```

- macOS < 13 → stop; not supported.
- git < 2.36 → stop; the URL rules cannot work and would fall back silently,
  which is the failure this tool exists to remove.
- No `gh` but the user has GitHub accounts → install it first
  (`brew install gh`, then `gh auth login`).
- No `gh` but the user only has GitLab or SSH accounts → continue.

## 2. Install the desktop app (recommended)

Release assets carry the version in their name, so let `gh` resolve the latest
release instead of hard-coding a URL:

```sh
d=$(mktemp -d)
gh release download --repo legjs/kova --pattern 'kova-*-macos-arm64.zip' --dir "$d"
unzip -q "$d"/kova-*-macos-arm64.zip -d "$d"
rm -rf /Applications/kova.app
cp -R "$d/kova.app" /Applications/
open /Applications/kova.app
```

Without `gh`, ask the user to download the newest
`kova-<version>-macos-arm64.zip` from <https://github.com/legjs/kova/releases>
by hand, then drag `kova.app` to Applications.

Verify:

```sh
defaults read /Applications/kova.app/Contents/Info.plist CFBundleShortVersionString
pgrep -x kova >/dev/null && echo "kova.app is running"
```

**Signing (tell the user):** the app is ad-hoc signed and not notarized. If
Gatekeeper objects on first launch, right-click → Open and confirm. Do **not**
strip the quarantine flag with `xattr` — that turns off a system protection on
the user's behalf. Later versions update themselves in place (EdDSA-verified,
delta downloads).

## 3. Install the CLI (optional, for scripts and CI)

```sh
brew install legjs/kova/kova          # or:
cargo install --git https://github.com/legjs/kova
```

```sh
which -a kova kv     # exactly one of each; `kv` is the short alias
kova --version
```

If `which -a` lists more than one, stop and let the user choose which to keep.

## 4. Add the accounts

Ask the user for each account. Never ask for a token, a password or a private
key: those stay with `gh`, `tea` or the keychain.

| Field | Meaning |
|---|---|
| `name` | display name (`work`, `personal`, `company`) |
| `provider` | `github`, `gitea` or `gitlab` |
| `login` | the login that provider's CLI holds |
| `email` | the address that account commits with |
| `match` | globs over `host/path`, e.g. `github.com/acme/**` |
| `url` | gitea / gitlab only: the server's http(s) address |
| `sshKey` | optional: the key that account uses over SSH |
| `paths` | optional: only for directories with no remote yet |

With the app installed, the accounts can be added in its UI instead (the
Accounts panel has an embedded “Sign in to GitHub” and a GitLab token field);
the app writes `~/.config/gitwho/accounts.toml` itself.

## 5. Apply the wiring

Saving an account in the app writes the generated rules and adds the
`[include]` line to the user's gitconfig. From the CLI:

```sh
kova init --write     # first time: creates ~/.config/gitwho and the include line
kova sync --write     # afterwards: regenerate the rules
```

Only kova's own `~/.config/gitwho/git/` directory is written; hand-written
gitconfig is never rewritten.

## 6. Verify (do this, and quote the output)

```sh
kova doctor                 # read-only; exits non-zero on problems
```

Then, inside a real repository of account A:

```sh
kova whoami                 # account A, reason: "matched the origin remote"
kova exec -- gh api user --jq .login   # account A's login (skip without gh)
git config user.email       # account A's email
```

Repeat for account B and confirm both are right **at the same time** — that is
the whole point of the tool.

## 7. What the app does after setup

| Panel | What it does |
|---|---|
| Accounts | add / edit / delete accounts; embedded gh and tea sign-in; GitLab tokens to the keychain. Saving applies the wiring immediately. |
| Resolve | pick a directory and see which account it resolves to, and why — the same logic as `kova whoami`. |
| Repositories | each account's repositories, clone state, cloning, filtering by account. |
| Doctor | read-only check, same engine as `kova doctor`. |
| Browser | read-only file tree, content search, commit history with a side-by-side diff, and **uncloned** GitHub/GitLab repositories opened over the API. |

Acceptance checklist:

1. The app starts and the sidebar shows the accounts from step 4.
2. Doctor agrees with `kova doctor` in the terminal.
3. Opening any repository shows a file tree and a README.
4. The app version matches `kova --version` (or is newer).

## Safety rules (non-negotiable)

1. **Never print a token.** Do not run `gh auth token`, `tea login helper get`
   or `git credential-osxkeychain get`, and do not paste their output. Use
   `kova doctor` instead — it prints fingerprints only.
2. **Never change the global active account.** No `gh auth switch`; to add a
   login use `gh auth login --user <login>`.
3. **Never write a token to a file.** `accounts.toml` holds provider, login,
   email and match patterns only.
4. **Never delete the user's existing git rules.** Hand-written
   `includeIf "gitdir:"` rules stay untouched.
5. **Never guess ownership.** `Unmatched` / `Default` from `kova whoami` means
   a `match` rule is missing — not that you may continue.
6. **Dry run first.** `kova init` and `kova sync` without `--write` change
   nothing.

## Troubleshooting

| Symptom | Cause | Fix |
|---|---|---|
| `gh is not installed` | GitHub account without gh | `brew install gh && gh auth login` |
| `whoami` says "no account claims this remote" | no `match` covers the URL | fix the account's `match`, then `kova sync --write` |
| `whoami` says "no basis" | no remote and no `paths` hit | add `paths`, or use `kova exec --account <name>` |
| `gh` uses the wrong account | terminal bypasses the shims (common in IDE terminals) | `kova exec -- gh …`, or check `which gh` points at `~/.local/share/gitwho/shims/gh` |
| commit author is wrong | git rules not applied | `kova sync --write`, then re-check `git config user.email` |
| two accounts claim the same URL | resolution conflict (refuses rather than guessing) | narrow one `match` |
| `kova.app` blocked by Gatekeeper | ad-hoc signing, not notarized | right-click → Open; never `xattr -d` |
| the app's change did not reach git | wiring not regenerated | saving in the app already syncs; if not, `kova sync --write` |

## Reporting

Tell the user:

- the installed version (`kova --version`, and the app's
  `CFBundleShortVersionString` when it was installed)
- what `kova doctor` concluded
- which repository each account was verified in
- whether the app is running and shows the accounts and the doctor result
- anything left for them to do (a missing `match`, a CLI login)

Never include tokens, passwords or anything beyond `doctor`'s fingerprints.
