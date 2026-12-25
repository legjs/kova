# 保险：journal + uninstall + guard 实现计划

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** 让 kova 写进用户机器的每一样东西都能被看见、被撤销，并在提交前拦住"用错账号"的提交。

**Architecture:** 三件东西，一条依赖链。先有记账（`src/installed.rs`：journal + 备份 + 原子写），所有对外部文件的写入都必须经过它；再有撤销（`src/uninstall.rs`：按 marker 删段、按备份还原，默认 dry-run）；最后是保险（`src/guard.rs`：纯判定函数 + 链式 git hook）。撤销必须先于 guard 存在，因为 guard 会往用户的仓库里写 hook。

**Tech Stack:** Rust 2021，`toml_edit`（保留注释写 journal）、`thiserror`、`tempfile`（测试）、既有 `crate::git` / `crate::init::Snippet` / `crate::paths`。

**Spec:** `docs/superpowers/specs/2026-12-25-scope-and-safety-design.md`

## Global Constraints

- 只 macOS 验证；Linux CLI 必须能编译（`security` 相关分支按平台分派）。Windows 从未运行过，不承诺。
- 解析与检查在热路径上：guard 的判定只读 `git config` 与 remote，不联网，毫秒级（R15）。
- 禁止全局切换活动账号（R9）。guard 的"修复命令"只能是 per-repo 的 `git config`，不能是 `git config --global`。
- 不许任何 token 落盘或进 argv（R10）。journal 只记路径、marker、备份位置，不记 secret。
- 静默降级是 bug（R8）：撤不掉、装不上、PATH 断链，都必须成为一条可见的结论。
- 对外部文件的写入必须：先备份 → 记账 → 原子写（临时文件 + rename），与 `accounts.toml` 的保存方式一致。
- `~/.config/kova/` 为 0700；journal 与备份 0600。
- 既有 743 个测试必须保持通过。新行为按 `tests/` 分文件加。
- 提交用 jj（`AGENTS.md`）：`jj describe -m "..."` 然后 `jj new`，不要 `git commit`。
- 新增的 CLI 文案必须双语（`crate::cli_i18n::t(en, zh)`）。

## Review Focus

1. **`.gitconfig` 里 kova 的块被手工改过或出现两次** — 期望：`uninstall` 删掉所有匹配的块，或明确报告"发现 2 处，请手动确认"，绝不静默只删第一处。
2. **仓库已有 husky / lefthook 的 `pre-commit`** — 期望：装 guard 后原 hook 仍然运行；`guard remove` 后原文件逐字节不变。
3. **`installed.toml` 被删、损坏，或指向已不存在的文件** — 期望：`uninstall` 不崩，退化为按 marker 查找，并报告"没有记账，按文件内容判断"。
4. **非 UTF-8 或 CRLF 的 `.zshrc` / `.gitconfig`** — 期望：读不动就报错并**不写**，绝不写出半个文件或损坏原文件。
5. **MCP 配置文件不是合法 JSON，或被包装过的 server 已被用户手工改回** — 期望：`uninstall` 报告"这一项没撤"，继续撤其余的，最后汇总。
6. **`HOME` 未设置 / 配置目录不存在** — 期望：报 `paths::PathError::NoHome` 那句话，而不是写到相对路径下。

---

## File Structure

| 文件 | 职责 |
|---|---|
| `src/installed.rs`（新建） | journal 的读写（`~/.config/kova/installed.toml`）、备份到 `backups/<ts>/`、原子写工具 |
| `src/uninstall.rs`（新建） | 由 journal + 文件内容算出撤销清单，`apply` 执行；逐项报告成败 |
| `src/guard.rs`（新建） | 纯判定 `verdict()`；hook 脚本生成；`install`/`remove`/`status` |
| `src/init.rs`（改） | 写入 `~/.gitconfig`、`~/.zshrc` 时备份 + 记账；`Snippet::strip` 删段 |
| `src/mcp.rs` + `src/main.rs`（改） | `mcp sync --write` 改为备份 + 记账 + 原子写 |
| `src/main.rs`（改） | `uninstall`、`guard` 两个子命令 + 文案 |
| `src/cli_i18n.rs`（改） | 新文案的英文/中文对照 |

---

### Task 1: journal 的读写

**Files:**
- Create: `src/installed.rs`
- Modify: `src/lib.rs`（加 `pub mod installed;`）
- Test: `tests/installed.rs`

**Interfaces:**
- Consumes: `crate::paths::config_dir`、`crate::paths::from_process`、`crate::paths::Layout`
- Produces:
  - `pub enum Kind { GitconfigInclude, ShellPath, McpRewrite, Shim, Hook }`，`impl Kind { pub fn as_str(&self) -> &'static str }`，`impl std::str::FromStr for Kind`
  - `pub struct Entry { pub kind: Kind, pub path: PathBuf, pub marker: Option<String>, pub at: String, pub backup: Option<PathBuf> }`（`backup` 是相对配置目录的路径）
  - `pub struct Journal { entries: Vec<Entry> }`，方法 `load(dir: &Path) -> Journal`（文件不存在 = 空，不报错）、`save(&self, dir: &Path) -> Result<(), String>`、`record(&mut self, entry: Entry)`、`entries(&self) -> &[Entry]`、`forget(&mut self, kind: Kind, path: &Path)`
  - `pub fn journal_path(dir: &Path) -> PathBuf`（`dir/installed.toml`）

- [ ] **Step 1: 写失败的测试**

```rust
// tests/installed.rs
use kova::installed::{journal_path, Entry, Journal, Kind};

#[test]
fn an_entry_survives_a_round_trip_and_keeps_its_kind() {
    let dir = tempfile::tempdir().unwrap();
    let mut journal = Journal::load(dir.path());
    journal.record(Entry {
        kind: Kind::GitconfigInclude,
        path: std::path::PathBuf::from("/home/x/.gitconfig"),
        marker: Some("path = /home/x/.config/kova/git/includes.gitconfig".into()),
        at: "2026-12-25T10:00:00Z".into(),
        backup: Some(std::path::PathBuf::from("backups/2026-12-25T10-00-00Z/gitconfig")),
    });
    journal.save(dir.path()).expect("the journal should save");

    let back = Journal::load(dir.path());
    assert_eq!(back.entries().len(), 1);
    assert_eq!(back.entries()[0].kind, Kind::GitconfigInclude);
    assert_eq!(back.entries()[0].path.to_string_lossy(), "/home/x/.gitconfig");
}

#[test]
fn a_missing_journal_is_empty_and_not_an_error() {
    let dir = tempfile::tempdir().unwrap();
    assert!(Journal::load(dir.path()).entries().is_empty());
}

#[test]
fn forgetting_one_entry_leaves_the_others() {
    let dir = tempfile::tempdir().unwrap();
    let mut journal = Journal::load(dir.path());
    journal.record(entry(Kind::Shim, "/a/shims/gh"));
    journal.record(entry(Kind::ShellPath, "/home/x/.zshrc"));
    journal.forget(Kind::Shim, std::path::Path::new("/a/shims/gh"));

    assert_eq!(journal.entries().len(), 1);
    assert_eq!(journal.entries()[0].kind, Kind::ShellPath);
}

#[test]
fn the_journal_is_owner_only() {
    // It names private paths; the config dir's rule applies to it too.
    let dir = tempfile::tempdir().unwrap();
    Journal::load(dir.path()).save(dir.path()).unwrap();
    let mode = std::os::unix::fs::PermissionsExt::mode(
        &std::fs::metadata(journal_path(dir.path())).unwrap().permissions(),
    );
    assert_eq!(mode & 0o077, 0, "got {mode:o}");
}
```

- [ ] **Step 2: 跑测试，确认失败**

Run: `cargo test --test installed`
Expected: FAIL — `unresolved import kova::installed`

- [ ] **Step 3: 实现 `src/installed.rs`**

用 `toml_edit` 写 `[[entry]]` 表（与 `accounts.toml` 的保存方式一致，字段固定无需保留 decor）。`load` 用 `toml::from_str` 容错：解析失败返回空 journal 并**不**报错（损坏的记账不能挡住卸载，Review Focus 3）。`save` 走「临时文件 + rename」，目录不存在时先 `create_dir_all`，写完 `chmod 0600`（Unix）。

- [ ] **Step 4: 跑测试，确认通过**

Run: `cargo test --test installed`
Expected: PASS，4 passed

- [ ] **Step 5: 提交**

```bash
jj describe -m "feat(installed): journal of what kova writes outside its own directory"
jj new
```

---

### Task 2: 备份与原子写

**Files:**
- Modify: `src/installed.rs`
- Test: `tests/installed.rs`

**Interfaces:**
- Consumes: Task 1 的 `journal_path`
- Produces:
  - `pub fn backup(dir: &Path, path: &Path, at: &str) -> Result<PathBuf, String>` — 返回**相对** `dir` 的路径；目标不存在时返回 `Err`（调用方决定是否仍继续）
  - `pub fn stamp(at: &str) -> String` — `2026-12-25T10:00:00Z` → `2026-12-25T10-00-00Z`（文件名里不能有 `:`）
  - `pub fn write_atomic(path: &Path, contents: &str) -> Result<(), String>` — 同目录临时文件 + `rename`

- [ ] **Step 1: 写失败的测试**

```rust
#[test]
fn a_backup_keeps_the_bytes_and_lands_under_the_stamp() {
    let dir = tempfile::tempdir().unwrap();
    let target = dir.path().join("gitconfig");
    std::fs::write(&target, "# mine\n[user]\n\temail = a@b\n").unwrap();

    let relative = kova::installed::backup(dir.path(), &target, "2026-12-25T10:00:00Z").unwrap();

    assert_eq!(
        relative.to_string_lossy(),
        "backups/2026-12-25T10-00-00Z/gitconfig"
    );
    assert_eq!(
        std::fs::read_to_string(dir.path().join(&relative)).unwrap(),
        "# mine\n[user]\n\temail = a@b\n"
    );
}

#[test]
fn a_backup_of_nothing_is_an_error_and_not_an_empty_file() {
    let dir = tempfile::tempdir().unwrap();
    let missing = dir.path().join("nope");
    assert!(kova::installed::backup(dir.path(), &missing, "2026-12-25T10:00:00Z").is_err());
    assert!(!dir.path().join("backups").exists());
}

#[test]
fn an_atomic_write_leaves_no_temporary_file_behind() {
    let dir = tempfile::tempdir().unwrap();
    let target = dir.path().join("gitconfig");
    kova::installed::write_atomic(&target, "new\n").unwrap();

    assert_eq!(std::fs::read_to_string(&target).unwrap(), "new\n");
    let leftovers: Vec<_> = std::fs::read_dir(dir.path())
        .unwrap()
        .filter_map(Result::ok)
        .map(|e| e.file_name().to_string_lossy().to_string())
        .filter(|name| name != "gitconfig")
        .collect();
    assert!(leftovers.is_empty(), "left behind: {leftovers:?}");
}
```

- [ ] **Step 2: 跑测试，确认失败**

Run: `cargo test --test installed`
Expected: FAIL — `cannot find function backup`

- [ ] **Step 3: 实现三个函数**

`backup` 用 `stamp(at)` 建目录（`create_dir_all`），把原文件字节 `copy` 过去，返回相对路径。`write_atomic` 在 `path.with_extension("tmp")` 写完后 `rename`；失败时删掉临时文件。

- [ ] **Step 4: 跑测试，确认通过**

Run: `cargo test --test installed`
Expected: PASS，7 passed

- [ ] **Step 5: 提交**

```bash
jj describe -m "feat(installed): back up before writing, write atomically"
jj new
```

---

### Task 3: init 的写入记账，以及 `Snippet::strip`

**Files:**
- Modify: `src/init.rs`（`Snippet` 增加 `strip`；`ensure` 的写入路径备份 + 记账）
- Modify: `src/main.rs:1012`（`write_owner_only` 之后记账；`report_snippet` 传递 journal）
- Test: `tests/init.rs`（追加）

**Interfaces:**
- Consumes: Task 2 的 `backup` / `write_atomic` / `stamp`；Task 1 的 `Journal::record`
- Produces: `impl Snippet { pub fn strip(&self, contents: &str) -> Option<String> }` — 返回删掉自己那一块之后的全文；块不存在返回 `None`。块的定义：从第一个含 `markers[0]` 的行往前一行（注释行）到块末尾的空行。实现时以 `markers` 全部命中为准，删到下一个空行为止。

- [ ] **Step 1: 写失败的测试**

```rust
#[test]
fn stripping_a_snippet_removes_exactly_that_block() {
    let snippet = kova::init::Snippet::path_export(
        std::path::Path::new("/home/x/.local/share/kova/shims"),
        std::path::Path::new("/home/x"),
    );
    let before = format!("export FOO=1\n{}export BAR=2\n", snippet.contents);
    let after = snippet.strip(&before).expect("the block should be found");

    assert!(!after.contains("kova/shims"), "{after}");
    assert!(after.contains("export FOO=1") && after.contains("export BAR=2"), "{after}");
}

#[test]
fn stripping_a_missing_snippet_says_so_instead_of_guessing() {
    let snippet = kova::init::Snippet::path_export(
        std::path::Path::new("/home/x/.local/share/kova/shims"),
        std::path::Path::new("/home/x"),
    );
    assert!(snippet.strip("export FOO=1\n").is_none());
}

#[test]
fn an_init_write_records_both_files_in_the_journal() {
    let home = tempfile::tempdir().unwrap();
    let gitconfig = home.path().join(".gitconfig");
    std::fs::write(&gitconfig, "# mine\n").unwrap();

    let wrote = kova::init::write_with_journal(
        home.path(),
        &gitconfig,
        kova::installed::Kind::GitconfigInclude,
        "\n[include]\n\tpath = /x/includes.gitconfig\n",
        &["path = /x/includes.gitconfig".to_string()],
        "2026-12-25T10:00:00Z",
    )
    .expect("the write should succeed");

    assert!(wrote.recorded, "an outside write must be journaled");
    let journal = kova::installed::Journal::load(&home.path().join(".config/kova"));
    assert_eq!(journal.entries()[0].kind, kova::installed::Kind::GitconfigInclude);
    assert!(std::fs::read_to_string(&gitconfig).unwrap().starts_with("# mine\n"));
}
```

- [ ] **Step 2: 跑测试，确认失败**

Run: `cargo test --test init`
Expected: FAIL — `no function or associated item named strip`

- [ ] **Step 3: 实现 `strip` 与 `init::write_with_journal`**

`write_with_journal(home: &Path, path: &Path, kind: Kind, contents: &str, markers: &[String], at: &str) -> Result<Wrote, String>`：备份 → 追加（若 marker 已存在则不动）→ 原子写 → 记账 → 返回 `Wrote { recorded: bool, changed: bool }`。**目标文件不存在时视为空内容，`backup` 记 `None`**（`~/.zshrc` 常常还没被创建）。`main.rs` 里现有的两处写（gitconfig include、zshrc PATH）改为调用它，`kind` 分别为 `GitconfigInclude` / `ShellPath`。`home` 只用来算 journal 目录（`home/.config/kova`）。

- [ ] **Step 4: 跑测试，确认通过**

Run: `cargo test --test init && cargo test --test installed`
Expected: PASS

- [ ] **Step 5: 提交**

```bash
jj describe -m "feat(init): back up and journal every write outside kova's own directory"
jj new
```

---

### Task 4: `mcp sync --write` 改为备份 + 记账 + 原子写

**Files:**
- Modify: `src/main.rs:1267-1300`（`fn mcp`）
- Test: `tests/mcp.rs`（追加）

**Interfaces:**
- Consumes: Task 1/2 的 `Journal`、`backup`、`write_atomic`；既有 `kova::mcp::wrap`
- Produces: 无新公开接口；行为契约是「写前必有备份，且 journal 里有一条 `Kind::McpRewrite`，`backup` 指向原文件副本」

- [ ] **Step 1: 写失败的测试**

```rust
#[test]
fn a_wrapped_mcp_config_is_backed_up_and_recorded() {
    let dir = tempfile::tempdir().unwrap();
    let config = dir.path().join(".mcp.json");
    let original = r#"{"mcpServers":{"gh":{"command":"npx","args":["github-mcp"]}}}"#;
    std::fs::write(&config, original).unwrap();

    kova::mcp::sync_with_journal(
        dir.path(),
        &[config.clone()],
        "/usr/local/bin/kova",
        true,
        "2026-12-25T10:00:00Z",
    )
    .expect("the sync should succeed");

    assert!(std::fs::read_to_string(&config).unwrap().contains("/usr/local/bin/kova"));

    let journal = kova::installed::Journal::load(dir.path());
    let entry = &journal.entries()[0];
    assert_eq!(entry.kind, kova::installed::Kind::McpRewrite);
    let backup = dir.path().join(entry.backup.as_ref().unwrap());
    assert_eq!(std::fs::read_to_string(backup).unwrap(), original);
}

#[test]
fn a_dry_run_never_writes_a_backup_or_a_journal_entry() {
    let dir = tempfile::tempdir().unwrap();
    let config = dir.path().join(".mcp.json");
    std::fs::write(&config, r#"{"mcpServers":{"gh":{"command":"npx"}}}"#).unwrap();

    kova::mcp::sync_with_journal(dir.path(), &[config.clone()], "/usr/local/bin/kova", false, "t")
        .unwrap();

    assert!(!dir.path().join("backups").exists());
    assert!(kova::installed::Journal::load(dir.path()).entries().is_empty());
}
```

- [ ] **Step 2: 跑测试，确认失败**

Run: `cargo test --test mcp`
Expected: FAIL — `no function named sync_with_journal`

- [ ] **Step 3: 实现 `kova::mcp::sync_with_journal(dir, paths, kova_path, write, at) -> Result<Vec<String>, String>`**

把 `main.rs` 里 `fn mcp` 的循环搬进库（`main` 只负责打印），`write == true` 时对每个变化的文件：备份 → 原子写 → 记账。`write == false` 时一个字节都不碰。

- [ ] **Step 4: 跑测试，确认通过**

Run: `cargo test --test mcp`
Expected: PASS

- [ ] **Step 5: 提交**

```bash
jj describe -m "feat(mcp): back up and journal config rewrites before writing them"
jj new
```

---

### Task 5: `kova uninstall`

**Files:**
- Create: `src/uninstall.rs`
- Modify: `src/lib.rs`、`src/main.rs`（子命令 + 文案）
- Test: `tests/uninstall.rs`

**Interfaces:**
- Consumes: `Journal`、`Snippet::strip`、`init::Snippet::gitconfig_include` / `path_export`、`paths::config_dir`
- Produces:
  - `pub struct Item { pub what: String, pub outcome: Outcome }`
  - `pub enum Outcome { Pending, Removed, AlreadyGone, NeedsManual(String) }`
  - `pub fn plan(dir: &Path, journal: &Journal, home: &Path) -> Vec<Item>`
  - `pub fn apply(items: &mut [Item], dir: &Path, write: bool) -> Result<(), String>`（`write == false` 时把 `Pending` 逐项打印成 `would remove ...`）

`Snippet::strip` 由 Task 3 提供，本任务只用它；不要另写一份删块的逻辑。

- [ ] **Step 1: 写失败的测试**

```rust
// tests/uninstall.rs
use kova::init::Snippet;
use kova::installed::{Entry, Journal, Kind};
use kova::uninstall::{apply, plan, Outcome};

/// One journal entry, so each test states only what it is about.
fn entry(kind: Kind, path: &std::path::Path, marker: &str, backup: Option<&str>) -> Entry {
    Entry {
        kind,
        path: path.to_path_buf(),
        marker: Some(marker.to_string()),
        at: "2026-12-25T10:00:00Z".to_string(),
        backup: backup.map(std::path::PathBuf::from),
    }
}

#[test]
fn an_uninstall_dry_run_changes_nothing() {
    let dir = tempfile::tempdir().unwrap();
    let home = tempfile::tempdir().unwrap();
    let gitconfig = home.path().join(".gitconfig");
    std::fs::write(&gitconfig, "before\n").unwrap();

    let mut journal = Journal::load(dir.path());
    journal.record(entry(Kind::GitconfigInclude, &gitconfig, "includes.gitconfig", None));

    let mut items = plan(dir.path(), &journal, home.path());
    apply(&mut items, dir.path(), false).unwrap();

    assert_eq!(std::fs::read_to_string(&gitconfig).unwrap(), "before\n");
    assert!(items.iter().all(|i| matches!(i.outcome, Outcome::Pending)));
}

#[test]
fn an_uninstall_removes_the_block_and_keeps_everything_else() {
    let dir = tempfile::tempdir().unwrap();
    let home = tempfile::tempdir().unwrap();
    let gitconfig = home.path().join(".gitconfig");
    let snippet = Snippet::gitconfig_include(
        &std::path::PathBuf::from("/home/x/.config/kova/git/includes.gitconfig"),
        std::path::Path::new("/home/x"),
    );
    std::fs::write(
        &gitconfig,
        format!("# mine\n{}[user]\n\temail = a@b\n", snippet.contents),
    )
    .unwrap();

    let mut journal = Journal::load(dir.path());
    journal.record(entry(Kind::GitconfigInclude, &gitconfig, &snippet.markers[0], None));

    let mut items = plan(dir.path(), &journal, home.path());
    apply(&mut items, dir.path(), true).unwrap();

    let after = std::fs::read_to_string(&gitconfig).unwrap();
    assert!(!after.contains("includes.gitconfig"), "{after}");
    assert!(after.contains("# mine") && after.contains("email = a@b"), "{after}");
    assert!(matches!(items[0].outcome, Outcome::Removed));
}

#[test]
fn a_block_that_appears_twice_is_removed_twice() {
    // Review Focus 1: a hand-edited duplicate must not leave one behind.
    let dir = tempfile::tempdir().unwrap();
    let home = tempfile::tempdir().unwrap();
    let gitconfig = home.path().join(".gitconfig");
    let snippet = Snippet::gitconfig_include(
        &std::path::PathBuf::from("/home/x/.config/kova/git/includes.gitconfig"),
        std::path::Path::new("/home/x"),
    );
    std::fs::write(&gitconfig, format!("{}{}", snippet.contents, snippet.contents)).unwrap();

    let mut journal = Journal::load(dir.path());
    journal.record(entry(Kind::GitconfigInclude, &gitconfig, &snippet.markers[0], None));

    let mut items = plan(dir.path(), &journal, home.path());
    apply(&mut items, dir.path(), true).unwrap();

    let after = std::fs::read_to_string(&gitconfig).unwrap();
    assert!(!after.contains("includes.gitconfig"), "both copies should go: {after}");
}

#[test]
fn an_entry_whose_file_is_gone_is_already_gone() {
    let dir = tempfile::tempdir().unwrap();
    let home = tempfile::tempdir().unwrap();
    let zshrc = home.path().join(".zshrc");

    let mut journal = Journal::load(dir.path());
    journal.record(entry(Kind::ShellPath, &zshrc, "kova/shims", None));

    let mut items = plan(dir.path(), &journal, home.path());
    apply(&mut items, dir.path(), true).unwrap();

    assert!(matches!(items[0].outcome, Outcome::AlreadyGone));
}

#[test]
fn a_mcp_rewrite_is_restored_from_its_backup() {
    let dir = tempfile::tempdir().unwrap();
    let home = tempfile::tempdir().unwrap();
    let config = home.path().join(".mcp.json");
    let original = r#"{"mcpServers":{"gh":{"command":"npx","args":["github-mcp"]}}}"#;
    std::fs::create_dir_all(dir.path().join("backups/2026-12-25T10-00-00Z")).unwrap();
    std::fs::write(dir.path().join("backups/2026-12-25T10-00-00Z/.mcp.json"), original).unwrap();
    std::fs::write(&config, r#"{"mcpServers":{"gh":{"command":"/usr/local/bin/kova"}}}"#).unwrap();

    let mut journal = Journal::load(dir.path());
    journal.record(entry(
        Kind::McpRewrite,
        &config,
        "/usr/local/bin/kova",
        Some("backups/2026-12-25T10-00-00Z/.mcp.json"),
    ));

    let mut items = plan(dir.path(), &journal, home.path());
    apply(&mut items, dir.path(), true).unwrap();

    assert_eq!(std::fs::read_to_string(&config).unwrap(), original);
    assert!(matches!(items[0].outcome, Outcome::Removed));
}

#[test]
fn a_mcp_rewrite_with_no_backup_says_so_and_leaves_the_file_alone() {
    // Review Focus 5.
    let dir = tempfile::tempdir().unwrap();
    let home = tempfile::tempdir().unwrap();
    let config = home.path().join(".mcp.json");
    let wrapped = r#"{"mcpServers":{"gh":{"command":"/usr/local/bin/kova"}}}"#;
    std::fs::write(&config, wrapped).unwrap();

    let mut journal = Journal::load(dir.path());
    journal.record(entry(Kind::McpRewrite, &config, "/usr/local/bin/kova", None));

    let mut items = plan(dir.path(), &journal, home.path());
    apply(&mut items, dir.path(), true).unwrap();

    assert!(matches!(items[0].outcome, Outcome::NeedsManual(_)), "{:?}", items[0].outcome);
    assert_eq!(std::fs::read_to_string(&config).unwrap(), wrapped);
}

#[test]
fn a_non_utf8_file_is_reported_and_not_touched() {
    // Review Focus 4: a file kova cannot read is one it must not write.
    let dir = tempfile::tempdir().unwrap();
    let home = tempfile::tempdir().unwrap();
    let gitconfig = home.path().join(".gitconfig");
    let bytes = b"\xff\xfe[include]\n\tpath = /x/includes.gitconfig\n";
    std::fs::write(&gitconfig, bytes).unwrap();

    let mut journal = Journal::load(dir.path());
    journal.record(entry(Kind::GitconfigInclude, &gitconfig, "includes.gitconfig", None));

    let mut items = plan(dir.path(), &journal, home.path());
    apply(&mut items, dir.path(), true).unwrap();

    assert!(matches!(items[0].outcome, Outcome::NeedsManual(_)), "{:?}", items[0].outcome);
    assert_eq!(std::fs::read(&gitconfig).unwrap(), bytes);
}

#[test]
fn a_hook_left_behind_by_guard_is_named_rather_than_guessed() {
    // Kind::Hook is owned by `kova guard remove`; uninstall points at it
    // rather than deleting a repository's hook behind its back.
    let dir = tempfile::tempdir().unwrap();
    let home = tempfile::tempdir().unwrap();
    let hook = home.path().join("repo/.git/hooks/pre-commit");

    let mut journal = Journal::load(dir.path());
    journal.record(entry(Kind::Hook, &hook, "# kova guard", None));

    let mut items = plan(dir.path(), &journal, home.path());
    apply(&mut items, dir.path(), true).unwrap();

    match &items[0].outcome {
        Outcome::NeedsManual(said) => assert!(said.contains("kova guard remove"), "{said}"),
        other => panic!("expected a pointer to guard remove, got {other:?}"),
    }
}

#[test]
fn no_home_is_an_error_and_not_a_relative_path() {
    // Review Focus 6: the paths module already refuses to guess; the command
    // must surface that instead of writing beside the working tree.
    let dir = tempfile::tempdir().unwrap();
    let output = std::process::Command::new(env!("CARGO_BIN_EXE_kova"))
        .arg("uninstall")
        .current_dir(dir.path())
        .env_remove("HOME")
        .env_remove("USERPROFILE")
        .env_remove("KOVA_CONFIG")
        .output()
        .unwrap();

    assert_eq!(output.status.code(), Some(1));
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(stderr.contains("no home directory"), "{stderr}");
    assert!(std::fs::read_dir(dir.path()).unwrap().next().is_none(), "nothing should be created");
}
```

- [ ] **Step 2: 跑测试，确认失败**

Run: `cargo test --test uninstall`
Expected: FAIL — `unresolved import kova::uninstall`

- [ ] **Step 3: 实现 `plan` / `apply`**

按 `Kind` 分派：`GitconfigInclude`/`ShellPath` → 用对应 `Snippet::strip`（循环删到没有为止，删了 ≥1 处算 `Removed`，0 处算 `AlreadyGone`）；`McpRewrite` → 从 `backup` 读回并原子写（备份缺失 → `NeedsManual`）；`Shim` → 删文件（不存在 → `AlreadyGone`）；`Hook` → 一律 `NeedsManual("run `kova guard remove` in that repository")`（hook 由 guard 自己管，uninstall 不擅自动别人的仓库）。读完内容不是合法 UTF-8 → `NeedsManual("not UTF-8")` 且**不写**。全部完成后对成功项 `journal.forget` 并 `save`。

- [ ] **Step 4: 跑测试，确认通过**

Run: `cargo test --test uninstall`
Expected: PASS

- [ ] **Step 5: 接上 CLI**

`main.rs` 加 `Uninstall { write: bool, purge: bool }`：默认 dry-run 打印清单与"nothing was written; re-run with --write"；`--purge` 额外删 `~/.config/kova`（要一次确认）。文案走 `cli_i18n`。

Run: `cargo run -- uninstall`
Expected: 打印 `would remove ...` 若干行，结尾一行提示

- [ ] **Step 6: 提交**

```bash
jj describe -m "feat(uninstall): remove what kova wrote, from the journal, dry-run by default"
jj new
```

---

### Task 6: guard 的判定（纯函数）

**Files:**
- Create: `src/guard.rs`
- Modify: `src/lib.rs`
- Test: `tests/guard.rs`

**Interfaces:**
- Consumes: `crate::config::{Account, Config}`、`crate::resolve`（只读 `Resolved.reason` 的语义）
- Produces:
  - `pub struct Identity { pub name: Option<String>, pub email: Option<String>, pub pinned: bool }`
  - `pub enum Verdict { Ok, Warn(String), Refuse(String) }`（`String` 是给人看的解释 + 可复制的修复命令，已含 `git -C <repo> config ...`）
  - `pub fn verdict(account: &Account, identity: &Identity, accounts: &[Account], defaults: &Defaults, repo: &str) -> Verdict`（唯一的公开入口；name 与 `account.gitName`，缺省用 `defaults.gitName` 比对，不能跳过）

- [ ] **Step 1: 写失败的测试**

```rust
use kova::config::{Account, Config};
use kova::guard::{verdict, Identity, Verdict};

const ACCOUNTS: &str = r#"
    [defaults]
    account = "Personal"

    [[accounts]]
    name = "Personal"
    provider = "github"
    login = "me"
    email = "me@personal.dev"
    match = ["github.com/me/**"]

    [[accounts]]
    name = "Work"
    provider = "github"
    login = "me-work"
    email = "me@example-corp.com"
    match = ["github.com/example-corp/**"]
"#;

fn account(name: &str) -> Account {
    Config::parse(ACCOUNTS).unwrap().account(name).cloned().unwrap()
}

#[test]
fn a_personal_email_on_a_work_repository_is_refused_with_the_fix() {
    let verdict = verdict(
        &account("Work"),
        &Identity { name: Some("Me".into()), email: Some("me@personal.dev".into()), pinned: true },
        &Config::parse(ACCOUNTS).unwrap().accounts,
        &Config::parse(ACCOUNTS).unwrap().defaults,
        "/repo",
    );

    match verdict {
        Verdict::Refuse(message) => {
            assert!(message.contains("me@personal.dev"), "{message}");
            assert!(message.contains("git -C /repo config user.email me@example-corp.com"), "{message}");
        }
        other => panic!("expected a refusal, got {other:?}"),
    }
}

#[test]
fn a_noreply_address_is_not_a_second_account() {
    // The口径: only cross-account confusion is refused.
    let verdict = verdict(
        &account("Work"),
        &Identity {
            name: Some("Me".into()),
            email: Some("12345+me@users.noreply.github.com".into()),
            pinned: true,
        },
        &Config::parse(ACCOUNTS).unwrap().accounts,
        &Config::parse(ACCOUNTS).unwrap().defaults,
        "/repo",
    );
    assert!(matches!(verdict, Verdict::Ok));
}

#[test]
fn an_identity_inherited_from_the_global_config_is_a_warning() {
    let verdict = verdict(
        &account("Work"),
        &Identity { name: None, email: Some("me@personal.dev".into()), pinned: false },
        &Config::parse(ACCOUNTS).unwrap().accounts,
        &Config::parse(ACCOUNTS).unwrap().defaults,
        "/repo",
    );
    assert!(matches!(verdict, Verdict::Warn(_)), "got {verdict:?}");
}

#[test]
fn a_matching_identity_passes() {
    let verdict = verdict(
        &account("Work"),
        &Identity { name: Some("Me".into()), email: Some("me@example-corp.com".into()), pinned: true },
        &Config::parse(ACCOUNTS).unwrap().accounts,
        &Config::parse(ACCOUNTS).unwrap().defaults,
        "/repo",
    );
    assert!(matches!(verdict, Verdict::Ok));
}
```

- [ ] **Step 2: 跑测试，确认失败**

Run: `cargo test --test guard`
Expected: FAIL — `unresolved import kova::guard`

- [ ] **Step 3: 实现 `verdict`**

规则（照 spec 的口径）：邮箱属于**另一个**账号 → `Refuse`（带修复命令，per-repo，`git -C <repo> config`）；邮箱属于本账号或不属于任何账号 → 通过；`name` 与账号的 `gitName`（缺省用 `defaults.git_name`）不符且 `pinned` → `Refuse`；不一致但 `!pinned`（从全局继承）→ `Warn`。

- [ ] **Step 4: 跑测试，确认通过**

Run: `cargo test --test guard`
Expected: PASS，4 passed

- [ ] **Step 5: 提交**

```bash
jj describe -m "feat(guard): refuse a commit made under another account, and say how to fix it"
jj new
```

---

### Task 7: guard 的 hook 安装与链式调用

**Files:**
- Modify: `src/guard.rs`
- Test: `tests/guard.rs`（追加，需要真实 git：用 `git init` 的临时仓库）

**Interfaces:**
- Consumes: Task 1/2 的 journal 与原子写
- Produces:
  - `pub const MARKER: &str = "# kova guard"`
  - `pub fn script(kova: &str, hook: &str) -> String` — `hook` 取 `"pre-commit"` / `"pre-push"`
  - `pub fn install(repo: &Path, kova: &str) -> Result<Installed, String>`，`pub struct Installed { pub chained: bool }`
  - `pub fn remove(repo: &Path) -> Result<Removed, String>`，`pub struct Removed { pub restored: bool }`
  - `pub fn status(repo: &Path) -> Guarded`，`pub enum Guarded { Absent, Ours, OursChaining }`

- [ ] **Step 1: 写失败的测试**

```rust
// tests/guard.rs —— `ACCOUNTS` 与 `account()` 从 Task 6 继续用

/// Run a program in `dir` and fail loudly when it does not succeed.
fn run(dir: &std::path::Path, command: &[&str]) {
    let output = std::process::Command::new(command[0])
        .args(&command[1..])
        .current_dir(dir)
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{command:?}: {}",
        String::from_utf8_lossy(&output.stderr)
    );
}

#[test]
fn installing_chains_an_existing_hook_instead_of_eating_it() {
    // Review Focus 2.
    let repo = tempfile::tempdir().unwrap();
    run(repo.path(), &["git", "init", "-q"]);
    let hook = repo.path().join(".git/hooks/pre-commit");
    let original = "#!/bin/sh\necho husky\n";
    std::fs::write(&hook, original).unwrap();
    std::os::unix::fs::PermissionsExt::set_mode(&mut std::fs::metadata(&hook).unwrap().permissions(), 0o755);

    let installed = kova::guard::install(repo.path(), "/usr/local/bin/kova").unwrap();

    assert!(installed.chained);
    let script = std::fs::read_to_string(&hook).unwrap();
    assert!(script.starts_with("#!/bin/sh"), "{script}");
    assert!(script.contains("kova guard"), "{script}");
    assert!(script.contains("pre-commit.kova-original"), "{script}");
    assert_eq!(
        std::fs::read_to_string(repo.path().join(".git/hooks/pre-commit.kova-original")).unwrap(),
        original
    );
}

#[test]
fn removing_a_chained_hook_puts_the_original_back_byte_for_byte() {
    let repo = tempfile::tempdir().unwrap();
    run(repo.path(), &["git", "init", "-q"]);
    let hook = repo.path().join(".git/hooks/pre-commit");
    let original = "#!/bin/sh\necho husky\n";
    std::fs::write(&hook, original).unwrap();

    kova::guard::install(repo.path(), "/usr/local/bin/kova").unwrap();
    kova::guard::remove(repo.path()).unwrap();

    assert_eq!(std::fs::read_to_string(&hook).unwrap(), original);
    assert!(!repo.path().join(".git/hooks/pre-commit.kova-original").exists());
}

#[test]
fn the_hook_exits_non_zero_and_names_the_fix_when_the_identity_is_wrong() {
    let repo = tempfile::tempdir().unwrap();
    run(repo.path(), &["git", "init", "-q"]);
    run(repo.path(), &["git", "remote", "add", "origin", "git@github.com:example-corp/app.git"]);
    run(repo.path(), &["git", "config", "user.email", "me@personal.dev"]);
    kova::guard::install(repo.path(), env!("CARGO_BIN_EXE_kova")).unwrap();

    // The guard's check reads accounts through KOVA_CONFIG, like every other command.
    let accounts = repo.path().join("accounts.toml");
    std::fs::write(&accounts, ACCOUNTS).unwrap();

    let output = std::process::Command::new(repo.path().join(".git/hooks/pre-commit"))
        .current_dir(repo.path())
        .env("KOVA_CONFIG", &accounts)
        .output()
        .unwrap();

    assert!(!output.status.success());
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(stderr.contains("me@example-corp.com"), "{stderr}");
}
```

- [ ] **Step 2: 跑测试，确认失败**

Run: `cargo test --test guard`
Expected: FAIL — `cannot find function install`

- [ ] **Step 3: 实现脚本与安装/卸载**

脚本形态（`script()` 的返回）：`#!/bin/sh` + `MARKER` + 一行注释说明可 `--no-verify` 绕过 + 若存在 `$0.kova-original` 则先执行它 + `exec '<kova>' guard check pre-commit`（`check` 子命令读 stdin 无关，只用当前目录）。`install`：无原 hook → 直接写；有且不是我们的 → 改名为 `pre-commit.kova-original` 再写；有且是我们的 → 覆盖。两种都 `chmod 0755`，并往 journal 记 `Kind::Hook`。`remove`：删我们的、把 `-original` 改回原名。

- [ ] **Step 4: 跑测试，确认通过**

Run: `cargo test --test guard`
Expected: PASS

- [ ] **Step 5: 提交**

```bash
jj describe -m "feat(guard): chain an existing pre-commit hook rather than replacing it"
jj new
```

---

### Task 8: `kova guard` 子命令与 `init` 的提示

**Files:**
- Modify: `src/main.rs`（`Guard { action }`：`install [--all]` / `remove` / `status` / `check <hook>`）、`src/cli_i18n.rs`
- Test: `tests/guard.rs`（CLI 级，用 `CARGO_BIN_EXE_kova`）

**Interfaces:**
- Consumes: Task 6/7 的 `verdict`、`install`、`remove`、`status`
- Produces: CLI 契约 —— `kova guard install` 在非仓库目录报错退出 1；`--all` 先列清单再要一次 `y`；`kova guard check pre-commit` 退出码 0/1（给 hook 用），人类文案在 stderr。

- [ ] **Step 1: 写失败的测试**

```rust
#[test]
fn guard_install_outside_a_repository_is_an_error() {
    let dir = tempfile::tempdir().unwrap();
    let output = std::process::Command::new(env!("CARGO_BIN_EXE_kova"))
        .args(["guard", "install"])
        .current_dir(dir.path())
        .output()
        .unwrap();

    assert_eq!(output.status.code(), Some(1));
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(stderr.contains("not a git repository"), "{stderr}");
}

#[test]
fn guard_check_exits_one_and_explains_on_stderr() {
    let repo = tempfile::tempdir().unwrap();
    run(repo.path(), &["git", "init", "-q"]);
    run(repo.path(), &["git", "remote", "add", "origin", "git@github.com:example-corp/app.git"]);
    run(repo.path(), &["git", "config", "user.email", "me@personal.dev"]);
    let accounts = repo.path().join("accounts.toml");
    std::fs::write(&accounts, ACCOUNTS).unwrap();

    let wrong = check(repo.path(), &accounts);
    assert_eq!(wrong.status.code(), Some(1));
    assert!(String::from_utf8_lossy(&wrong.stderr).contains("me@example-corp.com"));

    run(repo.path(), &["git", "config", "user.email", "me@example-corp.com"]);
    let right = check(repo.path(), &accounts);
    assert_eq!(right.status.code(), Some(0));
    assert!(String::from_utf8_lossy(&right.stderr).is_empty());
}

#[test]
fn init_mentions_the_guard_without_installing_it() {
    let home = tempfile::tempdir().unwrap();
    let output = std::process::Command::new(env!("CARGO_BIN_EXE_kova"))
        .args(["init"])
        .current_dir(home.path())
        .env("HOME", home.path())
        .env("KOVA_CONFIG", home.path().join("accounts.toml"))
        .output()
        .unwrap();

    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(stdout.contains("guard"), "init should mention the guard: {stdout}");
    assert!(!home.path().join(".gitconfig").exists(), "init without --write must write nothing");
}

/// `kova guard check pre-commit` in `repo`, as the hook would run it.
fn check(repo: &std::path::Path, accounts: &std::path::Path) -> std::process::Output {
    std::process::Command::new(env!("CARGO_BIN_EXE_kova"))
        .args(["guard", "check", "pre-commit"])
        .current_dir(repo)
        .env("KOVA_CONFIG", accounts)
        .output()
        .unwrap()
}

#[test]
fn installing_where_the_identity_is_already_wrong_is_refused() {
    // Refusing at install time is a CLI decision: the library installs
    // unconditionally, so a guard that would block every commit never lands.
    let repo = tempfile::tempdir().unwrap();
    run(repo.path(), &["git", "init", "-q"]);
    run(repo.path(), &["git", "remote", "add", "origin", "git@github.com:example-corp/app.git"]);
    run(repo.path(), &["git", "config", "user.email", "me@personal.dev"]);
    let accounts = repo.path().join("accounts.toml");
    std::fs::write(&accounts, ACCOUNTS).unwrap();

    let output = std::process::Command::new(env!("CARGO_BIN_EXE_kova"))
        .args(["guard", "install"])
        .current_dir(repo.path())
        .env("KOVA_CONFIG", &accounts)
        .output()
        .unwrap();

    assert_eq!(output.status.code(), Some(1));
    assert!(!repo.path().join(".git/hooks/pre-commit").exists());
    assert!(String::from_utf8_lossy(&output.stderr).contains("me@example-corp.com"));
}
```

- [ ] **Step 2: 跑测试，确认失败**

Run: `cargo test --test guard`
Expected: FAIL — `unexpected argument 'guard'`

- [ ] **Step 3: 实现子命令**

`install`：**库函数无条件安装**；拒绝发生在 CLI 层——先 `verdict`，身份已经不一致时不装 hook，打印修复命令并退出 1（避免"装了 guard 但每次提交都被拦"）。`--all`：用 `local::scan` 的默认 limits 扫 `accounts.toml` 的 `paths`，打印清单，读一行确认。`status`：逐仓库打印 `Ours` / `OursChaining` / `Absent`。`init` 的输出末尾加一行 `guard 提示`（不装）。

- [ ] **Step 4: 跑测试，确认通过**

Run: `cargo test --test guard && cargo test --test init`
Expected: PASS

- [ ] **Step 5: 全量验证**

Run: `cargo fmt --all --check && cargo clippy --workspace --all-targets -- -D warnings && cargo test --workspace`
Expected: 干净 + 全绿

- [ ] **Step 6: 提交**

```bash
jj describe -m "feat(guard): guard install/remove/status, and init suggests it without installing"
jj new
```

---

## 落地前置

当前工作副本里还有未提交的「gitwho → kova 改名 + GitLab 仓库列表」改动。执行本计划前先
`jj describe -m "refactor: rename to kova; feat: list GitLab repositories" && jj new`，否则新任务会和
它混在同一个 change 里，评审时分不开。

## 第二份计划（不在本计划内）

- `kova exec --show`、`doctor` 的"作用域"检查组、`mcp sync` 扩到 `~/.claude.json`
- GUI：诊断面板的"接线预览 + 一键撤销"、官网 `site/index.html` 第一屏改文案
