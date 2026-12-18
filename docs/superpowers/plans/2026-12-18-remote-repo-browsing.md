# Remote Repository Browsing Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Browse uncloned GitHub/GitLab repositories read-only through provider REST APIs — file tree, README, file preview, content search, and commit history — without cloning to disk.

**Architecture:** Keep rendering/highlighting/tabs/history UI, replace `FilesView`'s local-path keying with repo-relative paths, and add a provider-agnostic REST backend (`remote_http` / `remote_auth` / `remote_repo`) driven by one background worker thread per open remote repository. Local repositories keep their synchronous filesystem/git path.

**Tech Stack:** Rust, CPUI 0.2 pinned, `reqwest` blocking + `serde_json` (existing), `gitwho` library for config/token/Runner, offscreen CPUI tests.

**Spec:** `docs/superpowers/specs/2026-12-18-remote-repo-browsing-design.md`

## Global Constraints

- Run builds/tests with `nice -n 10`; full suite `cargo test --workspace -- --test-threads=4`; clippy 0 warnings; `cargo fmt --all --check` clean.
- `.github/workflows/release.yml` and `.dex/` untouched; VCS is jj (colocated): commit steps use `jj describe -m "..."` then `jj new`, never `git commit`.
- CPUI is pinned `=0.2.0`; GUI is macOS-only; interface strings go through `crate::i18n` with English / 简体中文 / 繁體中文.
- All tests are offscreen or pure; no real network, no real gh/keychain access, no tokens in fixtures/output. (Manual smoke is a separate checklist, not an automated test.)
- R8: never present incomplete/unsupported/truncated data as complete or as empty; show the reason.
- R9: never call `gh auth switch` or mutate global active account; each account uses its own token.
- R10: tokens stay in memory; never in URLs, files, error text, logs, or tests; redact known secrets from provider errors.
- R12: remote browsing is read-only; hide local write/本地菜单 actions in remote mode.
- R15: no network in `App::ui` frames; requests run on a worker thread and wake the app with `Waker`.
- v1 scope: GitHub + GitLab only; default branch only; no clone/blobless cache; no remote Markdown relative image fetch; no Gitea remote browsing; no persistent remote content cache.

## Review Focus

1. **Wrong account / token leak:** opening two accounts' uncloned repos must use each login's own token (never ambient `GH_TOKEN`, never `gh auth switch`), and provider error bodies must not echo a token. Owning test: Task 1 auth/redaction tests + Task 6 full suite.
2. **Server truncation or limits presented as complete:** GitHub recursive tree `truncated`, GitLab tree page cap, 100-result search cap, 300-file commit cap, missing/too_large patch, >1MB/binary files must show explicit notes, not empty/partial success. Owning tests: Task 1 parser/cap tests, Task 3/4/5 UI states.
3. **Rate limit / unsupported search / network failure:** must show a classified error, keep the UI responsive, and discard stale responses after switching repo/query/commit. Owning tests: Task 1 error classification, Task 3 stale-event, Task 4 search error/stale, Task 5 stale detail.
4. **Tool-specific URL/path inputs:** repository names/branches with `/`, file paths with spaces, Chinese, `#`, `?`, `%`, `..` must be percent-encoded correctly; malformed provider payloads must fail as protocol errors, not panic. Owning tests: Task 1 encoding + malformed payload tests.
5. **Local regression and read-only boundary:** local tree/search/history/cache behavior stays identical, opening uncloned GitHub/GitLab cards no longer opens clone dialog, Gitea stays on clone flow, and remote UI exposes no new-file/Finder/write actions. Owning tests: Task 2 regression + Task 3 card/menu tests + Task 6 full suite.

## File Structure

- Create `gitwho-gui/src/remote_http.rs` — request/response structs, `HttpTransport` trait, real `ReqwestTransport`, `RemoteError` classification/redaction helpers.
- Create `gitwho-gui/src/remote_auth.rs` — GitHub token reader, reusable `GitlabSession` (keychain secret → PAT → OAuth password grant Bearer → Basic fallback).
- Create `gitwho-gui/src/remote_repo.rs` — provider-agnostic types, `RemoteBackend` trait, GitHub/GitLab implementations (metadata/tree/file/search/commits/commit detail), URL encoding, payload parsers, remote tree flattening.
- Create `gitwho-gui/src/remote_session.rs` — background worker thread, request/event channel, optional `Waker`, production/test transports.
- Modify `gitwho-gui/src/model.rs` — GitLab listing uses shared `GitlabSession`; drop duplicated keychain/OAuth helpers.
- Modify `gitwho-gui/src/files.rs` — relative-path local APIs, shared `content_from_bytes`, line finding helper; keep `FileContent`/limits.
- Modify `gitwho-gui/src/files_view.rs` — relative-path keys, Local/Remote data source, remote loading/error states, remote header/search/history integration, hide local-only controls.
- Modify `gitwho-gui/src/history.rs` — `Commit` stats/detail/truncated fields and lazy-detail helpers; local parsing unchanged.
- Modify `gitwho-gui/src/repos_view.rs` — `OpenRepo` return, card click opens remote browse for uncloned GitHub/GitLab; clone button/Gitea flow preserved.
- Modify `gitwho-gui/src/app.rs` — handle `OpenRepo::Remote`, poll remote session events in `update`, pass config path/waker.
- Modify `gitwho-gui/src/lib.rs` — register new modules.
- Modify `gitwho-gui/src/i18n.rs` — new visible strings in all three languages.
- Modify `README.md`, `CHANGELOG.md`, `Cargo.toml`, `gitwho-gui/Cargo.toml`, `Cargo.lock` — feature docs/changelog/version at the end.

---

### Task 1: Remote HTTP, Auth, and Provider Backend

**Files:**
- Create: `gitwho-gui/src/remote_http.rs`
- Create: `gitwho-gui/src/remote_auth.rs`
- Create: `gitwho-gui/src/remote_repo.rs`
- Modify: `gitwho-gui/src/files.rs` (extract `content_from_bytes` from `read_file`, no API behavior change)
- Modify: `gitwho-gui/src/model.rs` (replace `keychain_secret`/`gitlab_oauth_token`/inline auth in `list_gitlab_group` with `GitlabSession`)
- Modify: `gitwho-gui/src/lib.rs` (add `pub mod remote_auth; pub mod remote_http; pub mod remote_repo;`)

**Interfaces:**
- Consumes: `gitwho::config::Account`, `gitwho::sources::{Runner, token, ProcessRunner}`, `crate::history::ChangedFile`, `crate::files::{FileContent, MAX_BYTES, MAX_LINES}`.
- Produces:
  ```rust
  // remote_http.rs
  pub struct HttpRequest { pub url: String, pub headers: Vec<(String, String)>,
      pub form: Option<Vec<(String, String)>>, pub max_bytes: Option<usize> }
  pub struct HttpResponse { pub status: u16, pub headers: Vec<(String, String)>,
      pub body: Vec<u8>, pub truncated: bool }
  pub trait HttpTransport: Send + Sync {
      fn send(&self, request: &HttpRequest) -> Result<HttpResponse, String>;
  }
  pub struct ReqwestTransport { pub timeout: std::time::Duration }
  impl ReqwestTransport { pub fn new() -> Self; }
  impl HttpTransport for ReqwestTransport;
  #[derive(Debug, Clone, PartialEq, Eq)]
  pub enum RemoteErrorKind { Auth, NotFound, RateLimit, Unsupported, Network, Protocol }
  #[derive(Debug, Clone, PartialEq, Eq)]
  pub struct RemoteError { pub kind: RemoteErrorKind, pub message: String }
  impl RemoteError {
      pub fn new(kind: RemoteErrorKind, message: impl Into<String>) -> Self;
      pub fn auth(message: impl Into<String>) -> Self;
      pub fn protocol(message: impl Into<String>) -> Self;
  }
  pub fn header_value<'a>(response: &'a HttpResponse, name: &str) -> Option<&'a str>;
  pub fn redact(text: &str, secrets: &[&str]) -> String;

  // remote_auth.rs
  pub fn github_token(account: &gitwho::config::Account, runner: &dyn gitwho::sources::Runner)
      -> Result<String, RemoteError>;
  pub struct GitlabSession { /* scheme, host, login, secret, auth mode, transport */ }
  impl GitlabSession {
      pub fn open(account: &gitwho::config::Account, runner: &dyn gitwho::sources::Runner,
          http: std::sync::Arc<dyn HttpTransport>) -> Result<Self, RemoteError>;
      /// API path starts with `/projects...`; adds `/api/v4` and auth itself.
      pub fn get(&mut self, api_path: &str, query: &[(&str, &str)],
          max_bytes: Option<usize>) -> Result<HttpResponse, RemoteError>;
  }

  // remote_repo.rs
  pub struct RemoteMeta { pub default_branch: String, pub project_id: Option<String> }
  pub struct RemoteTreeEntry { pub path: String, pub is_dir: bool, pub size: Option<u64> }
  pub struct RemoteTree { pub entries: Vec<RemoteTreeEntry>, pub branch: String, pub truncated: bool }
  pub struct RemoteSearchHit { pub path: String, pub line: Option<usize>, pub snippet: String }
  pub struct RemoteSearchResult { pub hits: Vec<RemoteSearchHit>, pub truncated: bool }
  #[derive(Debug, Clone, PartialEq, Eq)]
  pub struct RemoteCommit { pub sha: String, pub short: String, pub author: String,
      pub when: String, pub summary: String, pub stats: Option<(u32, u32)> }
  pub struct RemoteCommitDetail { pub files: Vec<crate::history::ChangedFile>,
      pub patches: Vec<Option<String>>, pub truncated: bool }
  pub trait RemoteBackend: Send {
      fn metadata(&mut self) -> Result<RemoteMeta, RemoteError>;
      fn tree(&mut self, meta: &RemoteMeta) -> Result<RemoteTree, RemoteError>;
      fn file(&mut self, meta: &RemoteMeta, path: &str) -> Result<crate::files::FileContent, RemoteError>;
      fn search(&mut self, meta: &RemoteMeta, query: &str) -> Result<RemoteSearchResult, RemoteError>;
      fn commits(&mut self, meta: &RemoteMeta, limit: usize) -> Result<Vec<RemoteCommit>, RemoteError>;
      fn commit_detail(&mut self, meta: &RemoteMeta, sha: &str) -> Result<RemoteCommitDetail, RemoteError>;
  }
  pub fn github_backend(account: &gitwho::config::Account, full_name: &str,
      runner: &dyn gitwho::sources::Runner, http: std::sync::Arc<dyn HttpTransport>)
      -> Result<Box<dyn RemoteBackend>, RemoteError>;
  pub fn gitlab_backend(account: &gitwho::config::Account, full_name: &str,
      runner: &dyn gitwho::sources::Runner, http: std::sync::Arc<dyn HttpTransport>)
      -> Result<Box<dyn RemoteBackend>, RemoteError>;
  ```
- `files::content_from_bytes(bytes: &[u8], truncated: bool) -> FileContent`: shared by `read_file` and remote `file`; returns `Binary` if NUL in first 1024 bytes, else up to `MAX_LINES` lines with `truncated || more_lines`.

- [ ] **Step 1: Write failing tests for HTTP/auth/backend**

Add inline `#[cfg(test)]` tests with a scripted `FakeTransport` (records requests, returns queued `HttpResponse`s; no network). Include at least:
  - `remote_http::tests::response_headers_are_case_insensitive_and_rate_limit_is_classified` (header lookup, 403 + `x-ratelimit-remaining: 0` / 429 mapping to `RateLimit`, 401/404 mapping, `redact` hides secret).
  - `remote_auth::tests::gitlab_session_switches_pat_to_oauth_then_uses_bearer` (401 PRIVATE-TOKEN → POST `/oauth/token` with `grant_type=password` → retry with Bearer; assert no secret in any error/display), `gitlab_session_falls_back_to_basic_and_reports_failure`, `github_token_never_uses_global_switch` (fake `MapRunner` asserts `gh auth token --hostname github.com --user <login>`).
  - `remote_repo::tests::github_tree_parses_entries_and_truncated`, `gitlab_tree_follows_pagination_and_caps_pages`, `file_paths_and_branches_are_percent_encoded` (paths with `/`, space, Chinese, `#`, `?`, `%`), `github_search_parses_snippets_and_truncates_at_100`, `gitlab_search_maps_unsupported_to_unsupported_error`, `commits_map_stats_and_dates`, `github_commit_detail_maps_files_and_missing_patches`, `gitlab_commit_detail_maps_diffs_and_too_large`, `malformed_payload_is_protocol_error_not_panic`.
  - `files::tests::content_from_bytes_detects_binary_truncates_lines_and_size`.

- [ ] **Step 2: Run the new tests to verify they fail**

Run: `nice -n 10 cargo test -p gitwho-gui remote_ -- --test-threads=4`
Expected: compile errors / FAIL for missing modules/functions.

- [ ] **Step 3: Implement `remote_http.rs`, `remote_auth.rs`, `remote_repo.rs`, and shared `content_from_bytes`**

Decisions fixed by the spec:
  - `ReqwestTransport`: blocking client, `User-Agent: kova/<version>`, 12s timeout, follow redirects; `max_bytes` reads at most `max + 1` bytes and sets `truncated`; response headers preserved lower-cased.
  - GitHub base: `https://api.github.com`; headers `Authorization: Bearer <token>` (or `token`; pick `Bearer`), `Accept: application/vnd.github+json`, `X-GitHub-Api-Version: 2022-11-28`; metadata `GET /repos/{owner}/{repo}` default_branch; tree `GET /repos/{owner}/{repo}/git/trees/{encoded_branch}?recursive=1`; file `GET /repos/{owner}/{repo}/contents/{encoded_path}?ref={encoded_branch}` with `Accept: application/vnd.github.raw+json` and `max_bytes: Some(MAX_BYTES + 1)`; search `GET /search/code?q=repo:{full_name}+{encoded_query}&per_page=100` with `Accept: application/vnd.github.text-match+json`; commits `GET /repos/{owner}/{repo}/commits?sha={encoded_branch}&per_page={limit}`; detail `GET /repos/{owner}/{repo}/commits/{sha}`.
  - GitLab base in `GitlabSession`: `{scheme}://{host}/api/v4`; metadata `GET /projects/{encoded_full_name}` (default_branch + numeric id); tree `GET /projects/{project_id}/repository/tree` query `ref, recursive=true, per_page=100, page=N`, follow `x-next-page`, hard cap 100 pages then `truncated=true`; file `GET /projects/{project_id}/repository/files/{encoded_path}/raw?ref={encoded_branch}` with byte cap; search `GET /projects/{project_id}/search?scope=blobs&search={query}&per_page=100`, parse `path/startline/data`, map 400/403/404/422 with unsupported search wording to `Unsupported`; commits `GET /projects/{project_id}/repository/commits?ref_name={encoded_branch}&per_page={limit}&with_stats=true`; detail `GET /projects/{project_id}/repository/commits/{sha}/diff`, compute per-file counts from unified diff `+/-` lines, `too_large` or missing diff → `patches[i] = None`.
  - Percent encoding helper encodes every byte except unreserved `A-Za-z0-9-._~`; encode branches and query params with component encoding, encode GitHub paths segment-wise preserving `/`, encode GitLab file/project paths including `/` as `%2F`.
  - `GitlabSession::get`: try current auth mode (initial PRIVATE-TOKEN); on 401/403 switch PRIVATE-TOKEN → OAuth password grant Bearer → Basic once each; cache winning mode in the session; final failure returns `Auth`. Never include secret in messages; error bodies pass through `redact`.
  - `model::list_gitlab_group`: build `GitlabSession::open` and call `get` per page instead of duplicate auth; preserve existing localized error messages and repo parsing behavior; remove old private auth helpers.

- [ ] **Step 4: Run Task 1 tests + existing model tests**

Run: `nice -n 10 cargo test -p gitwho-gui remote_ model::tests -- --test-threads=4`
Expected: PASS; `cargo fmt --all --check` clean.

- [ ] **Step 5: Commit**

```sh
jj describe -m "gui: remote REST backend, shared GitLab auth, and HTTP transport"
jj new
```

---

### Task 2: Repo-Relative Paths and Local Source Refactor

**Files:**
- Modify: `gitwho-gui/src/files.rs`
- Modify: `gitwho-gui/src/files_view.rs`
- Modify: `gitwho-gui/src/app.rs` (if callers/tests use path helpers)
- Test: inline tests in `files.rs`, `files_view.rs`, `markdown.rs` (update callers)

**Interfaces:**
- Consumes: existing local filesystem/git behavior, `FileContent`, `MAX_BYTES`, `MAX_LINES`.
- Produces:
  ```rust
  // files.rs
  pub struct Entry { pub name: String, pub path: String, pub is_dir: bool }
  pub struct Row { pub depth: usize, pub entry: Entry, pub expanded: bool }
  pub struct SearchHit { pub relative: String, pub line: usize, pub text: String }
  pub fn read_dir(root: &std::path::Path, relative: &str) -> Vec<Entry>;
  pub fn flatten(root: &std::path::Path, expanded: &std::collections::HashSet<String>) -> Vec<Row>;
  pub fn find_readme(root: &std::path::Path) -> Option<String>;
  pub fn read_file_at(root: &std::path::Path, relative: &str) -> FileContent;
  pub fn content_from_bytes(bytes: &[u8], truncated: bool) -> FileContent;
  pub fn search(root: &std::path::Path, query: &str, limit: usize) -> Vec<SearchHit>;
  pub fn find_line_in_content(content: &FileContent, query: &str) -> Option<usize>;
  ```
  `files_view::FilesView`: `tabs[i].path: String`, `folded: HashSet<(String, usize)>`, `search_results: Vec<files::SearchHit>`, `git_status: HashMap<String, String>`, `new_file_in: Option<String>`. Keep `pub fn open(&mut self, repo: &Path)` signature unchanged.

- [ ] **Step 1: Write failing relative-path tests**

Add tests:
  - `files::tests::read_dir_and_flatten_use_repo_relative_strings`: root has `src/` with `src/main.rs`, `README.md`; `flatten(root, {"src"})` returns `README.md` file row depth 0 and `src` dir depth 0 + `src/main.rs` depth 1; paths are `"src"`, `"src/main.rs"` (no leading slash/backslash).
  - `files::tests::find_readme_is_top_level_and_returns_relative_path`.
  - `files::tests::search_returns_relative_path_and_finds_line_case_insensitively`; `find_line_in_content` returns 1-based line or None.
  - Existing local `files_view` tests updated to compare relative paths; add `local_file_open_reads_relative_tab_path`.
- [ ] **Step 2: Run tests to verify failure**

Run: `nice -n 10 cargo test -p gitwho-gui files::tests files_view:: -- --test-threads=4`
Expected: compile errors for changed fields/assertions, then fails until refactor.

- [ ] **Step 3: Implement relative paths in `files.rs` and `files_view.rs`**

Convert all tree/tab/fold/search/status keys to relative `/` strings; local filesystem calls join `root.join(relative)` internally. Keep local behavior:
  - `read_dir` still hides `.git`/`.jj`, sorts dirs first then case-insensitive name.
  - `find_readme` top-level only (any `README` case-insensitive extension), returns relative path; `open` opens it via `read_file_at`.
  - `search` keeps `git ls-files --cached --others --exclude-standard`, skips >1MB/binary, limit 200; `SearchHit.relative` replaces absolute `path`.
  - `open_file(relative)` / `reveal_in_tree(relative)` use relative parents; active tab selection compares relative paths; new-file creation joins `local_root.join(&new_file_in)`; `Markdown` renderer gets local root path only for local mode (pass `Some(root)`; remote later passes `None`).
  - `render_file_tree`/`render_search`/`render_history` call updated APIs; local all existing tests remain behaviorally identical (update expected types/strings).

- [ ] **Step 4: Run full GUI suite regression**

Run: `nice -n 10 cargo test -p gitwho-gui -- --test-threads=4`
Expected: all existing tests pass (adjusted for relative paths), fmt clean.

- [ ] **Step 5: Commit**

```sh
jj describe -m "gui: key file browsing by repo-relative paths"
jj new
```

---

### Task 3: Remote Session, File Tree/Preview, and Card Entry

**Files:**
- Create: `gitwho-gui/src/remote_session.rs`
- Modify: `gitwho-gui/src/lib.rs`
- Modify: `gitwho-gui/src/files_view.rs`
- Modify: `gitwho-gui/src/repos_view.rs`
- Modify: `gitwho-gui/src/app.rs`
- Modify: `gitwho-gui/src/i18n.rs` (new visible strings)

**Interfaces:**
- Consumes: Task 1 backend/auth/http types, Task 2 relative-path `files` APIs, `gitwho::config::Config`, `Waker`.
- Produces:
  ```rust
  // remote_session.rs
  pub enum RemoteRequest {
      Tree, File(String), Search(String), Commits, CommitDetail(String),
  }
  pub enum RemoteEvent {
      Tree(Result<RemoteTree, RemoteError>),
      File { path: String, result: Result<crate::files::FileContent, RemoteError> },
      Search { query: String, result: Result<RemoteSearchResult, RemoteError> },
      Commits(Result<Vec<RemoteCommit>, RemoteError>),
      CommitDetail { sha: String, result: Result<RemoteCommitDetail, RemoteError> },
  }
  pub struct RemoteSession { /* requests Sender, events Receiver */ }
  impl RemoteSession {
      pub fn request(&self, request: RemoteRequest);
      pub fn drain_events(&self) -> Vec<RemoteEvent>;
  }
  pub fn spawn_remote_session(config_path: std::path::PathBuf, account: String,
      full_name: String, waker: Option<cpui::Waker>) -> RemoteSession;
  pub fn spawn_remote_session_with(config_path: std::path::PathBuf, account: String,
      full_name: String, waker: Option<cpui::Waker>,
      transport: std::sync::Arc<dyn crate::remote_http::HttpTransport>) -> RemoteSession;

  // remote_repo.rs (uses Task 2 relative files::Row / Entry)
  pub fn flatten_remote_tree(entries: &[RemoteTreeEntry],
      expanded: &std::collections::HashSet<String>) -> Vec<crate::files::Row>;

  // repos_view.rs
  #[derive(Debug, Clone, PartialEq, Eq)]
  pub enum OpenRepo {
      Local(std::path::PathBuf),
      Remote { account: String, full_name: String },
  }

  // files_view.rs
  pub fn open(&mut self, repo: &std::path::Path); // local, unchanged
  pub fn open_remote(&mut self, config_path: std::path::PathBuf, account: String,
      full_name: String, waker: Option<cpui::Waker>);
  #[cfg(test)]
  pub fn open_remote_with(&mut self, config_path: std::path::PathBuf, account: String,
      full_name: String, waker: Option<cpui::Waker>,
      transport: std::sync::Arc<dyn crate::remote_http::HttpTransport>);
  pub fn poll_remote(&mut self) -> bool; // applies all events; true if state changed
  ```
  `OpenTab.content` becomes `TabContent { Loading, Ready(files::FileContent), Error(String) }` (local opens set `Ready`). Remote state stores session, metadata, tree/error/truncated, entries, file_error map, `remote: bool`, branch name; `is_remote()` helper.

- [ ] **Step 1: Write failing tests for worker and remote browser**

Add inline tests (fake `HttpTransport`, no network/waker needed):
  - `remote_session::tests::worker_answers_tree_file_requests_in_order_and_wakes_when_waker_given`; `worker_reports_config_or_account_errors_as_tree_error`; `worker_rejects_gitea_with_unsupported_error`.
  - `remote_repo::tests::flatten_remote_tree_expands_directories_sorted_dirs_first` (root `""`, only entries whose parent dir is expanded, dirs before files then case-insensitive name).
  - `repos_view::tests::uncloned_github_and_gitlab_cards_return_remote_open`: card click returns `OpenRepo::Remote`; local card returns `Local`; uncloned Gitea click still sets `confirm_clone`; clone button on supported uncloned repo still opens clone confirm.
  - `files_view::tests::remote_header_shows_remote_badge_and_branch_and_hides_local_actions`: inject remote state via `open_remote_with` fake transport, pump `poll_remote`/frames until tree loaded; assert header text contains "远程", full_name and default branch "main"; tree rows from fake tree; local-only menu labels absent ("新建文件", "在访达中显示").
  - `files_view::tests::remote_tree_opens_readme_tab_and_file_content_loads_async`: fake tree has top-level `README.md`; first frame after open shows tree loading; after events applied README tab exists with loading content then rendered text; truncated tree shows "文件树仅显示" warning; failed tree shows error text (not empty tree).
  - `files_view::tests::remote_file_error_and_switch_discards_stale_events`: file request fails 404 displayed in tab; open another remote repo and inject late event for old repo/path — new state unchanged.
  - `files_view::tests::local_open_still_sets_local_ready_content`.
- [ ] **Step 2: Run new tests to verify failure**

Run: `nice -n 10 cargo test -p gitwho-gui remote_session::tests files_view::tests::remote_ repos_view::tests::uncloned -- --test-threads=4`
Expected: compile errors for missing types/methods (TDD fail).

- [ ] **Step 3: Implement remote session and remote file browsing**

`remote_session.rs`:
  - Worker thread loads `Config` from `config_path`, finds `account` by name; if missing/unsupported (not GitHub/GitLab) or backend construction fails, send the corresponding `RemoteError` result for every request (first `Tree` reports it). Build backend with `ReqwestTransport::new()` (or injected transport); worker owns `ProcessRunner::unshimmed()` (or `ProcessRunner::skipping(shim_dir)` matching `model::runner()`), account, full_name, backend; `metadata` cached after first success on `Tree`/`Commits`/etc.
  - Request loop: recv `RemoteRequest`; call appropriate backend method; send `RemoteEvent`; call `waker.wake()` if present; on closed channel exit.
  - `RemoteSession::drain_events` drains `try_recv`.
`files_view.rs`:
  - Replace `repo: Option<PathBuf>` + keys with `RepoData::{Local(PathBuf), Remote(RemoteRepoState)}`; add remote fields: session, meta, tree_state (`Loading/Loaded/Error`), entries, truncated, file error map, search state, history state (fields reserved for Tasks 4/5).
  - `open_remote`/`open_remote_with` clears tabs/tree/search/history like local `open`, creates state, sends `RemoteRequest::Tree`; `poll_remote` drains events: apply `Tree` → set meta? Worker resolves metadata internally; include branch in `RemoteTree`; set entries, update header; find top-level README via shared helper `find_readme_in_entries(&entries) -> Option<String>` and open it (create `Loading` tab + send `File` request). `File` → if tab still exists update content/Error; if tab was closed ignore. `Search`/`Commits`/`CommitDetail` handlers added in Tasks 4/5.
  - Tree rows: local uses `files::flatten`; remote uses `remote_repo::flatten_remote_tree`; expansion set works for both relative paths. Remote dir expansion toggles local expanded set and rerenders; no network needed for dirs (full tree already loaded; truncated should state partial).
  - Remote header: in `files_view::render`, when remote show a small row above tabs/tree with translated "远程", `full_name`, default branch ("默认分支 {}"), loading/error/truncated notices; local renders nothing extra. Add translated keys to `i18n.rs`. `open_remote` with no config path (`None`) skips spawning and enters a tree-error state with the "没有可用的账号配置文件" message (R8).
  - Remote file render: `OpenTab` `TabContent::Loading` → "加载中…", `Error(msg)` → error message, `Ready(content)` → existing syntax/markdown/minimap/folding renderer. Local Markdown images pass `Some(local_root)`; remote pass `None`.
  - Hide local-only context menu actions when remote (`new_file`, reveal Finder/terminal/editors local path items; keep browser open repo page maybe in repos list). `git_status` empty for remote.
`repos_view.rs` / `app.rs`:
  - `render_repo` returns `Option<OpenRepo>`; uncloned GitHub/GitLab card click returns `OpenRepo::Remote { account, full_name }`; Gitea uncloned keeps `confirm_clone`; local returns Local; clone icon/dialog preserved.
  - App handler: on `OpenRepo::Local(path)` call `files.open(&path)`; on `OpenRepo::Remote{account,full_name}` call `files.open_remote(config_path, account, full_name, self.waker.clone())`; in `update()` call `if self.files.poll_remote() { ... }` (waker already wakes frames; wake redistribution not needed but ensure frame draws). Pass config path (`self.path.clone()`); if None show tree error.

- [ ] **Step 4: Run Task 3 tests + full GUI suite**

Run: `nice -n 10 cargo test -p gitwho-gui -- --test-threads=4`
Expected: all pass; `cargo fmt --all --check` clean.

- [ ] **Step 5: Commit**

```sh
jj describe -m "gui: remote session and read-only file browsing for uncloned repos"
jj new
```

---

### Task 4: Remote Content Search UI

**Files:**
- Modify: `gitwho-gui/src/files_view.rs`
- Modify: `gitwho-gui/src/i18n.rs`
- Test: inline tests in `files_view.rs` / `remote_repo.rs`

**Interfaces:**
- Consumes: Task 3 remote state/session, `RemoteSearchResult`, `RemoteSearchHit`, `files::find_line_in_content`.
- Produces: private remote search state/methods on `FilesView`:
  ```rust
  fn submit_remote_search(&mut self) // called on Enter / search button in remote mode
  ```
  Additional state: submitted query, loading flag, result/error/truncated, pending jump `Option<(String, String, Option<usize>)>`; local search path unchanged (`files::search` live when query changes).

- [ ] **Step 1: Write failing remote search tests**

Add tests:
  - `remote_search_waits_for_submit_and_shows_results`: set fake transport returns `RemoteSearchResult` with hits (`path: "src/lib.rs"`, `line: Some(12)`, snippet) and `truncated: true`; type query without submit → no transport call; submit → loading shown; after event applied → row shows relative path, snippet, "仅显示前 100 条结果"; click result opens `src/lib.rs` tab and sets pending scroll to 12.
  - `github_search_without_line_number_jumps_after_file_loads`: hit line None, query "needle"; click opens file (fake file content has needle at line 3); after File event applied `search_file == "needle"` and pending scroll targets line 3; no line found opens file at top.
  - `remote_search_unsupported_and_rate_limit_show_messages_not_empty`: `RemoteErrorKind::Unsupported` shows server-unsupported message; `RateLimit` shows rate-limit message; neither shows empty "没有匹配的行".
  - `stale_remote_search_result_is_ignored_after_query_change`: submit "a", submit "b" before first event; apply stale "a" result after "b" started → ignored; only "b" result appears.
- [ ] **Step 2: Run tests to verify failure**

Run: `nice -n 10 cargo test -p gitwho-gui remote_search_ github_search_without -- --test-threads=4`
Expected: FAIL (missing methods/fields/UI text).

- [ ] **Step 3: Implement remote search UI**

  - Render search panel: in remote mode, query box submit (`submitted()` or explicit search button) calls `submit_remote_search`; do not auto-send on each keystroke; on empty query clear results; when loading show "搜索中…"; render result rows with path + snippet + optional line; click sets pending jump/open file; render truncated/unsupported/error messages; no "没有匹配的行" for errors.
  - On `RemoteEvent::Search { query, result }`: only apply if `query == state.submitted_query`; update results/error/truncated; `Search` request carries query; stale ignored.
  - On `RemoteEvent::File` after Ready content: if tab matches pending jump and query needs line lookup, use `files::find_line_in_content`, set `search_file` and `pending_scroll` to line index (0-based as existing renderer expects); then clear pending jump.
  - Add i18n keys: "搜索中…", "仅显示前 {} 条结果", "此服务器不支持内容搜索", "远程搜索失败：{}" (or exact key strings in code; add En/ZhTw rows).

- [ ] **Step 4: Run tests + format**

Run: `nice -n 10 cargo test -p gitwho-gui remote_search_ github_search_without stale_remote_search -- --test-threads=4`
Expected: PASS; fmt clean.

- [ ] **Step 5: Commit**

```sh
jj describe -m "gui: remote content search with submit, errors, and result jumps"
jj new
```

---

### Task 5: Remote Commit History and Lazy Diff

**Files:**
- Modify: `gitwho-gui/src/history.rs`
- Modify: `gitwho-gui/src/files_view.rs`
- Modify: `gitwho-gui/src/i18n.rs`
- Test: inline tests in `history.rs`, `files_view.rs`

**Interfaces:**
- Consumes: Task 3 remote session events (`Commits`, `CommitDetail`), Task 1 `RemoteCommit`/`RemoteCommitDetail`.
- Produces:
  ```rust
  // history.rs
  pub struct Commit {
      pub sha: String, pub short: String, pub author: String,
      pub when: String, pub summary: String,
      pub files: Vec<ChangedFile>,
      /// Provider totals when the list endpoint supplied them; None until detail known.
      pub stats: Option<(u32, u32)>,
      /// Local commits are always true; remote commits become true after detail loads.
      pub detail_loaded: bool,
      /// Provider reported more changed files than were returned.
      pub truncated: bool,
  }
  impl Commit {
      pub fn added(&self) -> u32;   // stats first, else sum of files
      pub fn deleted(&self) -> u32;
  }
  ```
  `history::parse_log` sets `stats: None, detail_loaded: true, truncated: false`; local `log`/`file_diff` unchanged.
  `FilesView` remote history: lazy request on first `Panel::History`, `select_commit(index)` helper, detail cache, patch store `HashMap<(String, usize), Option<String>>` (or parallel per sha), `history_loading/history_error/detail_loading/detail_errors/truncated_notice`.

- [ ] **Step 1: Write failing remote history tests**

Add tests:
  - `history::tests::commit_stats_prefer_provider_totals_and_fall_back_to_files`: construct Commit with stats Some vs None; added/deleted match.
  - `remote_history_loads_on_panel_open_and_shows_gitlab_stats`: fake transport commits returns GitLab stats `(7,2)`; open remote, switch `Panel::History` → request sent, loading text shown; after event commits list shows sha/author/date/summary and `+7 −2`.
  - `github_commit_list_shows_no_fake_zero_stats_until_detail`: GitHub commits stats None/detail_loaded false; row does not render "+0 −0"; after selecting commit and fake detail returns files/patch, row shows counts and detail diff renders split rows via `parse_diff`; patch None shows note "此文件没有文本差异"/unavailable, not empty blank.
  - `gitlab_remote_history_detail_maps_too_large_and_truncated_note`: detail with `truncated: true` or patch None shows truncation/no-patch note.
  - `remote_history_detail_loading_ignores_stale_commit_selection`: select commit A, select B before A detail arrives; apply A late event → current selection B unaffected (A cache may store but B remains selected/loading as appropriate).
  - `local_history_still_uses_sync_git_and_loads_files`: existing local history tests pass after struct field updates.
- [ ] **Step 2: Run tests to verify failure**

Run: `nice -n 10 cargo test -p gitwho-gui remote_history_ github_commit_list history::tests::commit_stats -- --test-threads=4`
Expected: compile failures / FAIL.

- [ ] **Step 3: Implement remote history**

  - Update `history.rs` Commit fields/methods and parse_log/tests.
  - In FilesView: remote `Commit`s built from `RemoteCommit` (sha/short/author/when/summary/stats, files empty, detail_loaded false, truncated false). When History panel selected for remote and not yet requested, set `history_loading = true` + send `RemoteRequest::Commits`; on `RemoteEvent::Commits` apply list/error.
  - Replace commit-row click handler with `select_commit(ci)`: local sets selected and selects file 0 (existing `select_history_file`); remote sets selected, clears/selects file, if commit detail not loaded sets `detail_loading = Some(sha)` and sends `CommitDetail(sha)`; on detail event only apply to matching commit if it is still selected (set `files`, `stats`, `detail_loaded=true`, `truncated`, store patches; select file 0 and set diff via `parse_diff`); if error store per-sha error shown in right pane; selecting cached commit reuses detail/patches without request.
  - `select_history_file(ci, fi)` for remote: get commit sha/patches; if patch Some → `history_diff = history::parse_diff(&patch)`; if None → `history_diff = vec![DiffLine::Note(t("此文件没有文本差异").to_string())]`; error/binary notes likewise; do not call `history::file_diff` in remote mode.
  - Renderer: row stats only if `commit.detail_loaded || commit.stats.is_some()`; show loading line while `history_loading`/`detail_loading`; truncated notice; detail error text; existing diff renderer unchanged.
  - Add i18n keys for loading/truncated/detail errors as needed.

- [ ] **Step 4: Run Task 5 tests + full GUI suite**

Run: `nice -n 10 cargo test -p gitwho-gui -- --test-threads=4`
Expected: PASS; fmt clean.

- [ ] **Step 5: Commit**

```sh
jj describe -m "gui: remote commit history with lazy commit details and split diffs"
jj new
```

---

### Task 6: Final Integration, Docs, and Verification

**Files:**
- Modify: `gitwho-gui/src/i18n.rs` (add/verify every new UI string in En/ZhCn/ZhTw)
- Modify: `README.md`, `CHANGELOG.md`
- Modify: `Cargo.toml`, `gitwho-gui/Cargo.toml`, `Cargo.lock` (version `0.5.0-beta.6`)
- Test: full workspace + manual smoke checklist

**Interfaces:**
- Consumes: all prior tasks.
- Produces: complete feature, docs, version bump.

- [ ] **Step 1: Add missing i18n rows and verify translation fallback test**

Add any remaining remote strings to `i18n.rs`; add a test asserting key remote labels translate to English and Traditional Chinese (e.g. "远程" → "Remote"/"遠端", "此服务器不支持内容搜索", "仅显示前 {} 条结果"). Run `nice -n 10 cargo test -p gitwho-gui i18n::tests -- --test-threads=4` → PASS.

- [ ] **Step 2: Update README and CHANGELOG and bump version**

  - README features: uncloned GitHub/GitLab repos open read-only via REST (files/README/preview/search/history; no clone); note Gitea remote not supported and default branch only.
  - CHANGELOG add bilingual `## v0.5.0-beta.6` entry summarizing remote browsing and limitations.
  - Bump workspace root + `gitwho-gui/Cargo.toml` version to `0.5.0-beta.6` (let Cargo update `Cargo.lock`).

- [ ] **Step 3: Run full verification**

```sh
cargo fmt --all --check
nice -n 10 cargo test --workspace -- --test-threads=4
nice -n 10 cargo clippy --workspace --all-targets -j 4 2>&1 | tee /tmp/kova-clippy.log
# expect no warning/error lines and exit 0
```
Expected: all tests pass (existing 671+ plus new tests), clippy 0 warnings, fmt clean.

- [ ] **Step 4: Manual smoke checklist (no automated test; do only when testing app)**

  - Build app; open an uncloned GitHub private repo and a company GitLab repo (GitLab 16.8.1): verify tree, README, file preview, search query, history list, select commit → files/diff; switch away/back; verify no new clone directory in workspace/home and no `git clone` child process.
  - Check errors: invalid/expired account token shows auth error; offline shows network error; provide a fake/derived unsupported search response and confirm explicit message; verify no token appears in app status/error text.
  - Confirm `~/.config/gitwho/repos.cache` unchanged in format (remote content not written to disk).

- [ ] **Step 5: Commit and report**

```sh
jj describe -m "feat: remote repository browsing (files, search, history) without cloning"
jj new
```

Report test counts, clippy/fmt, commit id, release build md5, and await user instruction before replacing `/Applications/kova.app` or publishing a tag.
