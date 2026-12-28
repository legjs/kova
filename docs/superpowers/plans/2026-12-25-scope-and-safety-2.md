# 作用域与保险（第二份）：可见化与界面收敛

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** 让"作用域"这件事看得见——`exec --show` 说清它注入了什么，`doctor` 检查 PATH→shim→CLI 这条链，`mcp sync` 覆盖到 `~/.claude.json`，GUI 诊断面板给出一键撤销，官网第一屏换成 `exec` 与 guard 的说法。

**Architecture:** 五个任务，前三个在库与 CLI，第四个在 GUI，第五个是文案。任务 1 把 `exec` 的注入计划渲染成人能读的几行（只给指纹，不给值）；任务 2 给 doctor 加一个"作用域"检查组并引入 `Level::Info`；任务 3 扩展 `mcp sync` 的文件集合与 `--check`；任务 4 在诊断面板顶部接上任务 2 的 `Info` 渲染与已合并的 `uninstall` 预览；任务 5 只改文案。

**Tech Stack:** Rust 2021；既有 `crate::exec::EnvPlan`、`crate::sources::{fingerprint, ProcessRunner}`、`crate::doctor`、`crate::uninstall`、`crate::mcp`；GUI 为 CPUI 0.2.0 离屏测试。

**Spec:** `docs/superpowers/specs/2026-12-25-scope-and-safety-design.md`（C、D 两节）

## Global Constraints

- 静默降级是 bug（R8）：`--show`/`--check`/干跑都是只读，读不出来就报错，不打印半截。
- 禁止全局切换活动账号（R9）。
- 任何 token 不得进 argv、不得落盘、不得出现在输出里（R10）——`exec --show` 只打印 `sources::fingerprint` 的 12 位十六进制。
- 热路径毫秒级（R15）：`exec --show` 只做内存格式化。
- 新增用户可见文案双语（`crate::cli_i18n::t`/`tf`；GUI 走 `kova-gui/src/i18n.rs`）。
- 既有 890 个测试保持通过。
- jj：`jj describe -m "..."` 然后 `jj new`；不得 `git commit`；不得移动 `main` bookmark。
- 只 macOS 验证；Linux CLI 必须能编译；Windows 不承诺。

## Review Focus

1. **`exec --show` 在 `HOME` 未设置或没有 `accounts.toml` 时** — 期望：报错退出 1，不打印任何"将注入…"的半截输出。
2. **`exec --show` 的输出被当成 token 泄露** — 期望：任何 token 值（含 gitea 的 `GITEA_TOKEN`、gitlab 的"无注入"分支）都不出现，只有指纹或"不注入"这句话。
3. **doctor 的作用域组在从没装过 shim 的机器上** — 期望：`Info`，不是 `Problem`；否则 doctor 常红，没人再看。
4. **`mcp sync` 改写 `~/.claude.json`** — 期望：与 `mcpServers` 无关的顶层键（用户几十项配置）原样保留。
5. **GUI 一键撤销在没有 journal 或 journal 损坏时** — 期望：显示"没有记账，按文件内容判断"或"journal 损坏"，而不是"没有东西要撤销"。

---

## File Structure

| 文件 | 职责 |
|---|---|
| `src/exec.rs`（改） | 新增 `describe()`：把 `EnvPlan` 渲染成"账号 / 原因 / 变量名与指纹"几行 |
| `src/main.rs`（改） | `exec --show`、`mcp sync --check` 与默认路径、doctor 的 `Scope` 参数 |
| `src/doctor.rs`（改） | `Level::Info`；`check_scope()`；`run()` 多一个 `Scope` 参数 |
| `kova-gui/src/doctor_view.rs`（改） | 顶部"接线预览 + 一键撤销"；渲染 `Level::Info` |
| `site/index.html`、`CHANGELOG.md`（改） | 第一屏文案与发布说明 |

---

### Task 1: `kova exec --show`

**Files:**
- Modify: `src/exec.rs`（新增 `describe`）
- Modify: `src/main.rs`（`Command::Exec` 加 `--show`；`fn exec` 打印后直接返回）
- Test: `tests/exec.rs`（追加）、`tests/cli.rs`（追加一条 CLI 级）

**Interfaces:**
- Consumes: `crate::exec::EnvPlan { set: BTreeMap<String,String>, remove: BTreeSet<String> }`（字段已是 `pub`）、`crate::sources::fingerprint(&str) -> String`
- Produces: `pub fn describe(account: &Account, reason: &str, plan: &EnvPlan) -> Vec<String>` — 每行一条事实，不含 token 值

- [ ] **Step 1: 写失败的测试**

```rust
// tests/exec.rs（追加）
#[test]
fn describe_names_each_variable_and_its_fingerprint_and_never_the_value() {
    let plan = EnvPlan {
        set: [("GH_TOKEN".to_string(), "tok-abc".to_string())].into(),
        remove: Default::default(),
    };
    let lines = kova::exec::describe(&account, "matched a remote URL rule", &plan);
    let text = lines.join("\n");

    assert!(text.contains("GH_TOKEN"), "{text}");
    assert!(text.contains(&kova::sources::fingerprint("tok-abc")), "{text}");
    assert!(!text.contains("tok-abc"), "the value leaked: {text}");
    assert!(text.contains("matched a remote URL rule"), "{text}");
}

#[test]
fn describe_says_so_when_nothing_is_injected() {
    // A gitlab account injects nothing: its credential is the keychain's.
    let plan = EnvPlan { set: Default::default(), remove: Default::default() };
    let text = kova::exec::describe(&account, "matched a directory prefix", &plan).join("\n");
    assert!(text.contains("nothing") || text.contains("不注入"), "{text}");
}
```

```rust
// tests/cli.rs（追加）
#[test]
fn exec_show_prints_the_plan_and_runs_nothing() {
    // `sh -c 'exit 9'` would fail if it ran; exit 0 proves it did not.
    let output = Command::new(env!("CARGO_BIN_EXE_kova"))
        .args(["exec", "--show", "--", "sh", "-c", "exit 9"])
        .current_dir(&dir)
        .env("KOVA_CONFIG", &accounts)
        .output()
        .unwrap();

    assert_eq!(output.status.code(), Some(0), "{}", String::from_utf8_lossy(&output.stderr));
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(stdout.contains("GH_TOKEN"), "{stdout}");
}

#[test]
fn exec_show_with_no_home_fails_without_printing_a_half_plan() {
    // Review Focus 1: a failure must not leave "inject …" lines on stdout.
    let output = Command::new(env!("CARGO_BIN_EXE_kova"))
        .args(["exec", "--show", "--", "true"])
        .current_dir(&dir)
        .env_remove("HOME")
        .env_remove("USERPROFILE")
        .env_remove("KOVA_CONFIG")
        .output()
        .unwrap();

    assert_eq!(output.status.code(), Some(1));
    assert!(output.stdout.is_empty(), "stdout must stay empty: {}", String::from_utf8_lossy(&output.stdout));
}
```

- [ ] **Step 2: 跑测试，确认失败**

Run: `cargo test --test exec && cargo test --test cli`
Expected: FAIL — `no function or associated item named describe`

- [ ] **Step 3: 实现 `describe` 与 `--show`**

`describe` 用 `crate::cli_i18n::t`/`tf` 出三行（账号与原因一行、每个变量"名字 + 指纹"一行、`remove` 的变量名一行；`set` 为空时打印"不注入任何变量"）。`main.rs`：`Command::Exec` 加 `#[arg(long)] show: bool`，`fn exec` 在 `let plan = plan_env(...)` 之后、`run_with` 之前，若 `show` 则逐行 `println!` 并 `return Ok(ExitCode::SUCCESS)`。原因字符串：显式 `--account` 时是"named on the command line"，否则取 `Resolved.reason` 的描述（复用 `whoami` 用的那个 `reason_text`）。

- [ ] **Step 4: 跑测试，确认通过**

Run: `cargo test --test exec && cargo test --test cli`
Expected: PASS

- [ ] **Step 5: 提交**

```bash
jj describe -m "feat(exec): --show prints what would be injected, and runs nothing"
jj new
```

---

### Task 2: `Level::Info` 与 doctor 的"作用域"检查组

**Files:**
- Modify: `src/doctor.rs`（`Level::Info`；`pub struct Scope { pub shims: PathBuf }`；`check_scope()`；`run()` 多一个参数）
- Modify: `src/main.rs`（渲染 `Level::Info`；构造 `Scope`）
- Test: `tests/doctor.rs`（追加；既有调用点补上新参数）

**Interfaces:**
- Consumes: `crate::sources::ProcessRunner::unshimmed().resolve_in(program, path)`（既有 `pub` 方法）、`ambient_env` 里的 `PATH`
- Produces:
  - `pub enum Level { Ok, Warn, Problem, Info }`
  - `pub struct Scope { pub shims: PathBuf }`
  - `pub fn run(config: &Config, runner: &dyn Runner, ambient_env: &BTreeMap<String,String>, git: &GitWiring, store: &Store, scope: &Scope) -> Vec<Finding>`

- [ ] **Step 1: 写失败的测试**

```rust
// tests/doctor.rs（追加）—— 既有夹具已提供 config/runner/ambient/wiring/store，只多一个 scope 参数
fn scope_of(shims: &std::path::Path) -> Scope { Scope { shims: shims.to_path_buf() } }

#[test]
fn no_shims_installed_is_info_and_not_a_problem() {
    let findings = doctor::run(&config, &runner, &ambient, &wiring, &store, &scope_of(&tmp.join("no-such-dir")));
    let scope: Vec<_> = findings.iter().filter(|f| f.check == "scope").collect();
    assert!(!scope.is_empty());
    assert!(scope.iter().all(|f| f.level != doctor::Level::Problem), "{scope:?}");
}

#[test]
fn shims_installed_but_absent_from_path_is_a_problem() {
    // A shim file exists, PATH has no shim directory.
    let findings = doctor::run(&config, &runner, &ambient, &wiring, &store, &scope_of(&shim_dir_with_gh));
    assert!(findings.iter().any(|f| f.check == "scope" && f.level == doctor::Level::Problem));
}

#[test]
fn shims_in_path_but_not_first_is_a_warning() {
    // PATH = "/usr/bin:{shims}" with a shim present.
    assert!(findings.iter().any(|f| f.check == "scope" && f.level == doctor::Level::Warn));
}

#[test]
fn a_provider_cli_shadowed_by_an_earlier_path_entry_is_a_problem() {
    // shims/gh exists; an earlier PATH entry holds a real `gh`.
    let shims = shim_dir_with_gh();
    let earlier = tempfile::tempdir().unwrap();
    let real = earlier.path().join("gh");
    std::fs::write(&real, "#!/bin/sh\n").unwrap();
    set_executable(&real);
    let mut ambient = ambient.clone();
    ambient.insert(
        "PATH".to_string(),
        format!("{}:{}", earlier.path().display(), shims.display()),
    );

    let findings = doctor::run(&config, &runner, &ambient, &wiring, &store, &scope_of(&shims));

    let finding = findings
        .iter()
        .find(|f| f.check == "scope" && f.level == doctor::Level::Problem)
        .expect("a shadowed shim is a problem");
    assert!(
        finding.message.contains(real.to_str().unwrap()),
        "the message should name what actually answers: {}",
        finding.message
    );
}
```

- [ ] **Step 2: 跑测试，确认失败**

Run: `cargo test --test doctor`
Expected: FAIL — `no variant named Info` / `cannot find struct Scope`

- [ ] **Step 3: 实现**

`Level::Info` 加在枚举末尾；`main.rs` 的 `match` 补 `Level::Info => t("info", "提示")`；`has_problems` 不看 `Info`。`check_scope` 四步：shim 目录不存在或是空的 → 一条 `Info`（"没有安装 shim"）；目录存在但不在 `PATH` → `Problem`；在 `PATH` 但不是第一项 → `Warn`；对 `gh`/`tea` 各查一次 `resolve_in`，若解析到的路径不在 shim 目录里而 shim 文件存在 → `Problem`（消息里带真实解析到的路径）。最后永远附一条 `Info`：GUI/IDE 启动的进程不继承 shell 的 `PATH`，在那些地方请用 `exec` 或绝对路径。

- [ ] **Step 4: 跑测试，确认通过**

Run: `cargo test --test doctor && cargo test --workspace`
Expected: PASS（既有 doctor 调用点都已补上 `Scope`）

- [ ] **Step 5: 提交**

```bash
jj describe -m "feat(doctor): a scope check group, and an Info level that is not a failure"
jj new
```

---

### Task 3: `mcp sync` 覆盖 `~/.claude.json` 并加 `--check`

**Files:**
- Modify: `src/main.rs`（`McpAction::Sync` 的 `paths` 不再 `required`；新增 `--check`；空路径时的默认集合）
- Test: `tests/mcp.rs`（追加）

**Interfaces:**
- Consumes: `kova::mcp::sync_with_journal(config_dir: impl FnOnce() -> Result<PathBuf, String>, paths: &[PathBuf], kova_path: &str, write: bool, at: &str) -> Result<Vec<String>, String>`（已合并）
- Produces: 无新公开接口；契约是「`--check` 只报告、不写；有未包装的 server 时退出 1」

- [ ] **Step 1: 写失败的测试**

```rust
#[test]
fn check_reports_an_unwrapped_server_and_exits_one() {
    let dir = tempfile::tempdir().unwrap();
    let config = dir.path().join("claude.json");
    std::fs::write(
        &config,
        r#"{"numStartups":3,"mcpServers":{"gh":{"command":"npx","args":["github-mcp"]}}}"#,
    )
    .unwrap();

    let output = Command::new(env!("CARGO_BIN_EXE_kova"))
        .args(["mcp", "sync", "--check", config.to_str().unwrap()])
        .env("KOVA_CONFIG", dir.path().join("accounts.toml"))
        .output()
        .unwrap();

    assert_eq!(
        output.status.code(),
        Some(1),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(String::from_utf8_lossy(&output.stdout).contains("gh"));
    assert!(
        !std::fs::read_to_string(&config).unwrap().contains("kova"),
        "--check must not write"
    );
}

#[test]
fn wrapping_keeps_top_level_keys_that_are_not_mcp_servers() {
    let dir = tempfile::tempdir().unwrap();
    let config = dir.path().join("claude.json");
    std::fs::write(
        &config,
        r#"{"numStartups":3,"tipsHistory":["a"],"mcpServers":{"gh":{"command":"npx","args":["github-mcp"]}}}"#,
    )
    .unwrap();

    let status = Command::new(env!("CARGO_BIN_EXE_kova"))
        .args(["mcp", "sync", "--write", config.to_str().unwrap()])
        .env("KOVA_CONFIG", dir.path().join("accounts.toml"))
        .status()
        .unwrap();
    assert!(status.success());

    let after = std::fs::read_to_string(&config).unwrap();
    assert!(after.contains("\"numStartups\":3") || after.contains("\"numStartups\": 3"), "{after}");
    assert!(after.contains("tipsHistory"), "{after}");
    assert!(after.contains("kova"), "the server should now be wrapped: {after}");
}
```

- [ ] **Step 2: 跑测试，确认失败**

Run: `cargo test --test mcp`
Expected: FAIL — `unexpected argument '--check'`

- [ ] **Step 3: 实现**

`paths` 去掉 `#[arg(required = true)]`；为空时收集 `~/.claude.json`（存在才收）与 `./.mcp.json`（存在才收），一个都没有就报错并说明去哪找。`--check` 等价于 `write = false` 但输出"尚未包装：<文件> <server>"，并在有任何一项时 `return Ok(ExitCode::from(1))`。

- [ ] **Step 4: 跑测试，确认通过**

Run: `cargo test --test mcp`
Expected: PASS

- [ ] **Step 5: 提交**

```bash
jj describe -m "feat(mcp): cover ~/.claude.json, and --check to report what is still unwrapped"
jj new
```

---

### Task 4: GUI 诊断面板——接线预览 + 一键撤销，并渲染 `Info`

**Files:**
- Modify: `kova-gui/src/doctor_view.rs`（`DoctorView` 新字段；`run()` 也算撤销清单；`render()` 顶部加卡片）
- Modify: `kova-gui/src/i18n.rs`（新文案的英文/繁体对照）
- Test: `kova-gui/src/doctor_view.rs`（`#[cfg(test)]`，离屏 `Context` + `Offscreen`）

**Interfaces:**
- Consumes: `kova::uninstall::{plan, apply, Item, Outcome}`、`kova::installed::Journal::load`、`Level::Info`（Task 2）
- Produces: `DoctorView { preview: Vec<Item>, confirm_undo: bool, .. }`；`run()` 在 `config_file` 的父目录上调用 `plan`；`pub fn apply_undo(&mut self, dir: &Path)` 是唯一执行写入的入口（按钮调它，测试也调它）

- [ ] **Step 1: 写失败的测试**

```rust
#[test]
fn the_panel_shows_what_undo_would_remove_before_anything_is_clicked() {
    // 临时 home：写一个带 kova [include] 段的 .gitconfig，config_file 指向 home/.config/kova/accounts.toml
    let mut view = DoctorView::new();
    view.run(Some(&config_file));
    let text = text_of(&ctx); // 现有测试用的离屏渲染辅助
    assert!(text.contains("撤销"), "{text}");
    assert!(view.preview.iter().any(|i| i.what.contains("gitconfig")));
}

#[test]
fn undo_needs_a_second_click() {
    // 第一次点击只把 confirm_undo 置真，文件未被改动；第二次才写。
    let mut view = DoctorView::new();
    view.run(Some(&config_file));
    let dir = config_file.parent().unwrap();
    let before = std::fs::read_to_string(&gitconfig).unwrap();

    view.confirm_undo = true; // 第一次点击只做这件事
    assert_eq!(std::fs::read_to_string(&gitconfig).unwrap(), before);

    view.apply_undo(dir); // 第二次点击
    assert!(!std::fs::read_to_string(&gitconfig).unwrap().contains("kova"));
}

#[test]
fn no_journal_still_says_how_the_plan_was_reached() {
    // Review Focus 5：没有 journal 时卡片要写"没有记账，按文件内容判断"；
    // journal 损坏时写"journal 损坏"，两者都不能说"没有东西要撤销"。
    let mut view = DoctorView::new();
    view.run(Some(&config_file));
    let text = text_of(&ctx);
    assert!(text.contains("没有记账"), "{text}");
    assert!(!text.contains("没有东西要撤销"), "{text}");
}

#[test]
fn an_info_finding_is_rendered_and_not_counted_as_a_problem() {
    // 渲染一个 Level::Info 的 finding：文本里出现它，且顶部"问题"计数不含它。
}
```

- [ ] **Step 2: 跑测试，确认失败**

Run: `cargo test -p kova-gui doctor_view`
Expected: FAIL — `no field preview`

- [ ] **Step 3: 实现**

`run()` 末尾：`let dir = config_file.parent()`；`let journal = Journal::load(dir)`；`self.preview = kova::uninstall::plan(dir, &journal)`。`render()` 顶部一张卡片：标题"接线预览"，逐条列出 `item.what`，一个"撤销…"按钮 → 置 `confirm_undo`，再点"确认撤销" → `apply(&mut preview, dir, true)` 并重新 `run()`。没有 journal 时卡片顶部显示"没有记账：下面的清单按文件内容判断"（`journal.damaged()` 为真时显示"journal 损坏"）。`Level::Info` 用中性灰（沿用 `level_color` 的现有配色），不进入"问题"计数。

- [ ] **Step 4: 跑测试，确认通过**

Run: `cargo test -p kova-gui`
Expected: PASS

- [ ] **Step 5: 提交**

```bash
jj describe -m "feat(gui): preview and undo the wiring from the doctor panel, and render Info"
jj new
```

---

### Task 5: 官网第一屏、app 内一句文案、发布说明

**Files:**
- Modify: `site/index.html`（第一屏）
- Modify: `kova-gui/src/app.rs`（顶栏/欢迎文案一句）
- Modify: `CHANGELOG.md`（Unreleased，双语）

**Interfaces:** 无（纯文案）

- [ ] **Step 1: 改 `site/index.html` 第一屏**

把现在罗列功能的标题与副标题，换成两句话（中英各一份）：它替你把"哪个仓库用哪个身份"写进 git，并在提交前拦住用错账号的那一次；下面第一屏放三个命令示例 `kova init --write` / `kova guard install` / `kova exec --show`。功能列表退到第二屏，不动布局与配色。

- [ ] **Step 2: app 内一句**

在 `kova-gui/src/app.rs` 现有的欢迎/空状态文案处（不改布局）把一句改成"按仓库选择身份与凭据 · 提交前由 guard 拦下用错的账号"。

- [ ] **Step 3: `CHANGELOG.md`**

Unreleased 段补三条：`exec --show`、`doctor` 的作用域检查组（含 `Info` 级）、`mcp sync` 的 `~/.claude.json` 与 `--check`、GUI 诊断面板的接线预览与撤销。

- [ ] **Step 4: 验证**

Run: `grep -c "kova exec --show" site/index.html && cargo test --workspace`
Expected: 至少 1；测试全绿

- [ ] **Step 5: 提交**

```bash
jj describe -m "docs: the homepage leads with exec scope and the guard"
jj new
```

---

## 落地前置

第一份计划已合并并推送到 `main@kova`（`bcdb5c1c`），工作副本干净。本计划直接在其上开新 change，不移动 `main`。
