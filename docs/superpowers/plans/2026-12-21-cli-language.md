# CLI 输出语言（中英文）Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** kova CLI 的用户可见输出支持 English / 简体中文，可通过 `kova config lang`、GUI 设置页和 `KOVA_LANG` 环境变量设置。

**Architecture:** 新增 lib 侧 `cli_i18n`（双语查表、语言解析、进程级当前语言），语言持久化在 `~/.config/gitwho/gui.toml` 的 `[cli] language` 段（GUI 与 CLI 共用该文件），`main()` 启动时初始化。clap 帮助文本改为按当前语言注入的双语常量。lib thiserror 错误 v1 保持英文（已批准的取舍）。

**Tech Stack:** Rust, clap 4 derive, toml_edit（GUI 已依赖），既有 tests/cli.rs 集成测试 + GUI 离屏测试。

**Spec:** docs/superpowers/specs/2026-12-21-cli-language-design.md

## Global Constraints

- `nice -n 10` 跑构建/测试；全量 `cargo test --workspace -- --test-threads=4`；clippy 0；`cargo fmt --all --check` 干净。
- VCS 是 jj（colocated）：任务完成用 `jj describe -m "..."` + `jj new`；bookmark main 跟随。
- 缺翻译回退英文原文；禁止空串（R8）。
- 语言解析在进程启动一次完成，之后查表零分配（R15）。
- 不翻译：git/gh/tea 子进程输出、sync 写入 gitconfig 的注释、lib thiserror 错误 Display（v1 批准取舍）。
- lib（root crate `gitwho`）不得依赖 GUI crate；CLI 的 Lang 枚举独立于 GUI 的。
- GUI 设置保存走现有原子写（settings.rs）。

## Review Focus

1. **缺翻译/未知语言代码**：`t` 对任何未知 key 回退英文原文；`from_code` 对垃圾值返回 None 并回退 system。测试：Task 1。
2. **优先级顺序错误**：`KOVA_LANG` > gui.toml > locale；GUI 保存后 CLI 立即读到。测试：Task 1、Task 4。
3. **坏 gui.toml**：损坏/缺段不崩溃，字段级回退 system。测试：Task 4。
4. **热路径开销**：初始化只在 main() 一次；`t` 是静态 match。测试：编译期保证 + 既有 719 回归。
5. **两种语言输出错位**：英文默认路径的所有既有测试断言不变。测试：全量回归。

## File Structure

- Create: `src/cli_i18n.rs` — `CliLang`、解析优先级、`t`/`tf` 查表、进程级当前语言、`init()`。
- Modify: `src/lib.rs` — `pub mod cli_i18n;`
- Modify: `src/main.rs` — `main()` 调 `cli_i18n::init()`；全部 println/eprintln 换 `cli_i18n::t`/`tf`；clap 帮助双语注入；新增 `config lang` 子命令。
- Modify: `gitwho-gui/src/settings.rs` — `Settings` 加 `cli_language`，读写 `[cli] language`。
- Modify: `gitwho-gui/src/settings_dialog.rs` — 通用页加「CLI 输出语言」行。
- Modify: `gitwho-gui/src/i18n.rs` — 新增 GUI 文案条目。
- Test: `src/cli_i18n.rs` 内联测试、`tests/cli.rs`、`gitwho-gui/src/settings.rs`/`settings_dialog.rs` 内联测试。

---

### Task 1: `cli_i18n` 模块

**Files:**
- Create: `src/cli_i18n.rs`
- Modify: `src/lib.rs`

**Interfaces:**
- Produces:
  ```rust
  pub enum CliLang { En, ZhCn, ZhTw }
  impl CliLang {
      pub fn from_code(code: &str) -> Option<CliLang>;
      pub fn code(self) -> &'static str;
      pub fn from_locales(locales: &[String]) -> CliLang;
  }
  pub fn init();                     // env > file > locale，设 CURRENT
  pub fn init_with(lang: CliLang);   // 测试注入
  pub fn current() -> CliLang;
  pub fn t(en: &'static str, zh: &'static str) -> &'static str;
  pub fn tf(en: &'static str, zh: &'static str, args: &[&dyn std::fmt::Display]) -> String;
  /// 语言设置的持久化读取（gui.toml [cli] language）
  pub fn saved_language(config_dir: &std::path::Path) -> Option<CliLang>;
  ```

- [ ] **Step 1: 失败测试**（内联）：locale 检测 zh/en/未知回退 En；`t` 两种语言取值、`tf` 占位；`from_code` 垃圾值 None；`saved_language` 读临时 gui.toml 的 en/zh-CN/缺失/坏值。
- [ ] **Step 2: 跑 `cargo test -p gitwho cli_i18n` 确认失败**
- [ ] **Step 3: 实现**（AtomicU8 存 CURRENT；from_locales 沿用 zh-hant→ZhTw 等规则，对齐 GUI `language_from_locales`）
- [ ] **Step 4: 测试通过 + fmt**
- [ ] **Step 5: `jj describe -m "cli: cli_i18n language module"` + `jj new`**

### Task 2: main.rs 输出与 clap 双语 + `config lang`

**Files:**
- Modify: `src/main.rs`

**Interfaces:**
- Consumes: Task 1 全部。
- Produces: `Command::ConfigLang { value: String }`（写入 gui.toml，非法值报错并列出可选项）；`main()` 开头 `cli_i18n::init()`。

- [ ] **Step 1: 失败测试**（tests/cli.rs）：`KOVA_LANG=zh-CN kova --help` 含中文；`kova config lang zh-CN` 后 `kova accounts` 表头中文（同一 HOME）；`KOVA_LANG=en` 覆盖回英文；`config lang 未知值` 非零退出。既有英文测试不传 KOVA_LANG 时全部不变。
- [ ] **Step 2: 确认失败**
- [ ] **Step 3: 实现**：init()；逐条替换 println/eprintln 为 `t!("en","zh")`（~90 处，占位用 tf）；clap：derive 的 about/help 保留英文为默认，运行时 `Cli::command()` 后用 `Command::mut_args` + `mut_subcommands` 注入当前语言的 help（双语常量集中在 main.rs 顶部）；`config lang` 写 toml_edit 保留 decor、原子写。
- [ ] **Step 4: `cargo test -p gitwho` 全绿 + fmt + clippy**
- [ ] **Step 5: 提交**

### Task 3: GUI 设置页 + Settings 字段

**Files:**
- Modify: `gitwho-gui/src/settings.rs`、`settings_dialog.rs`、`i18n.rs`

**Interfaces:**
- Consumes: `crate::i18n::Lang`（GUI 侧）。
- Produces: `Settings.cli_language: Option<Lang>`；gui.toml 序列化 `[cli] language = "..."`。

- [ ] **Step 1: 失败测试**：settings round-trip 含 `[cli] language = "zh-CN"`；设置页渲染「CLI 输出语言」行；选择保存后文件含该字段；坏值回退 None。
- [ ] **Step 2: 确认失败**
- [ ] **Step 3: 实现**（parse/serialize 加字段；通用页 row + select 四选项；沿用原子写）
- [ ] **Step 4: `cargo test -p gitwho-gui` 全绿 + fmt**
- [ ] **Step 5: 提交**

### Task 4: 收尾验证

- [ ] Step 1: 版本 `0.5.0-beta.10`、CHANGELOG 中英条目、changelog.rs 测试版本更新、README 提及 CLI 语言与 `config lang`。
- [ ] Step 2: `cargo fmt --all --check`；`nice -n 10 cargo test --workspace -- --test-threads=4`；clippy 0。
- [ ] Step 3: 实机 smoke：`KOVA_LANG=zh-CN kova doctor`、`kova config lang zh-CN && kova accounts`、GUI 设置页切换后 `kova accounts` 生效。
- [ ] Step 4: 提交 `jj describe -m "feat: CLI output language (en/zh-CN) with config lang, GUI setting and KOVA_LANG"` + `jj new` + main 跟随；构建 release，等「替换」。
