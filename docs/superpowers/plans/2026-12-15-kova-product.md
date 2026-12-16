# kova 产品化实施计划

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** 按设计文档把 9 个需求落成可用的 kova 版本（文件浏览重构、暗色主题、账号管理、GitLab 支持、菜单栏常驻与更新检查）。

**Architecture:** 保持现有模块边界（app.rs 框架、files_view.rs 文件浏览、repos_view.rs 侧栏数据、theme.rs 主题、highlight.rs 高亮、accounts_view.rs 账号表单逻辑）；新增 inspector 式独立模块 material_icons.rs、macos_status.rs；GitLab 支持改 lib（src/provider.rs、src/exec.rs、src/sync.rs、src/doctor.rs）。

**Tech Stack:** Rust、CPUI 0.2（immediate-mode、自绘、off-screen 可测）、syntect + two-face、objc2（菜单栏）、jq/toml_edit（账号文件）。

**Spec:** `docs/superpowers/specs/2026-12-15-kova-product-design.md`

## Global Constraints

- **不要重启 / 启动用户的 kova.app，除非用户明确要求。** 用户在电脑上使用中，所有验证走离屏（`cargo test` + `Offscreen` 快照）。部署（release build → cp 到 /Applications → open）只在用户明确说"可以部署"时执行。
- 构建命令加 `nice -n 10` 降优先级（`nice -n 10 cargo test -p gitwho-gui`），避免抢占用户前台任务的 CPU。
- 版本控制是 jj（colocated）：用 `jj describe -m` / `jj new`，不用 `git commit`。
- 所有离屏测试在 gitwho-gui crate 内（`cargo test -p gitwho-gui`）；lib 改动跑 `cargo test --workspace`。
- 每个任务完成必须：测试绿、clippy 零警告、fmt 干净，然后 `jj describe` + `jj new`。
- 每批只提交一次快照路径到汇报（`/tmp/kova-*.bmp`），不触碰运行中的 app。
- 代码里不出现真实账号/密码；测试用 acme 占位符（R10）。

## Review Focus

- 大文件（≥2000 行）打开时单 rich_text 的帧耗时；超过 33ms 则按设计降 MAX_LINES 并记录。
- 跨行选中必须真正跨行（拖过 10 行后复制内容含 10 行），不能"看似能选、实际只选一行内"。
- 暗色切换后旧语法色不得残留（缓存失效）；行号槽与正文在两种主题下都可比。
- GitLab 的 http 凭据不能进环境、不能进 accounts.toml；钥匙串查找只读存在性（不带 -g/-w）。
- 菜单栏常驻后，关闭主窗口仍能重新打开；菜单动作全部可用。

---

### Task 1: 侧栏搜索框顶部间距

**Files:**
- Modify: `gitwho-gui/src/app.rs`（`render_sidebar` 的顶层 column）
- Test: `gitwho-gui/src/app.rs`（模块 `toolbar_sidebar_tests`）

**Interfaces:**
- Consumes: 无
- Produces: 无（纯样式）

- [ ] **Step 1: 写失败测试**——在 `toolbar_sidebar_tests` 里加：

```rust
/// The sidebar content starts with breathing room: the search field's
/// top edge is at least 8px below the sidebar's top edge.
#[test]
fn the_sidebar_content_keeps_top_spacing() {
    let (_dir, path) = two_accounts();
    let mut ctx = Context::new(theme::kova());
    let mut target = Offscreen::new(1120.0, 740.0, 1.0).expect("an offscreen target");
    let mut app = GitwhoApp::with_accounts_path(Some(path));
    ctx.frame(&mut target, &mut app);
    let node = ctx
        .accessibility()
        .nodes
        .iter()
        .find(|(_, node)| node.label() == Some("搜索仓库") || node.value() == Some("搜索仓库"))
        .map(|(_, node)| node.clone())
        .expect("the sidebar search is on screen");
    let b = node.bounds().expect("bounds");
    assert!(b.y0 >= 46.0 + 8.0, "the search field must sit below the title bar with padding, got y0={}", b.y0);
}
```

- [ ] **Step 2: 跑测试确认失败**——`nice -n 10 cargo test -p gitwho-gui the_sidebar_content_keeps_top_spacing`，期望 FAIL（y0=46）。

- [ ] **Step 3: 实现**——`render_sidebar` 里 `ui.column().w(width).h_fill()` 加 `.pt(10.0)`。

- [ ] **Step 4: 跑测试确认通过**——同命令，期望 PASS。

- [ ] **Step 5: 全量验证并提交**——`nice -n 10 cargo test -p gitwho-gui`、`cargo clippy -p gitwho-gui --all-targets`、`cargo fmt --check`；`jj describe -m "gui: sidebar keeps top spacing"`、`jj new`。

---

### Task 2: 删除历史功能与文件浏览顶部栏

**Files:**
- Modify: `gitwho-gui/src/files_view.rs`（删顶部「返回/文件/历史」三件套、`render_tabs`、`RepoTab` 参数）
- Delete: `gitwho-gui/src/history_view.rs`、`gitwho-gui/src/history.rs`
- Modify: `gitwho-gui/src/lib.rs`（移除两个模块）、`gitwho-gui/src/app.rs`（`RepoTab`、`render_main` 分支、`recent` 页、检查器注册）
- Test: `gitwho-gui/src/files_view.rs`、`gitwho-gui/src/app.rs`

**Interfaces:**
- Consumes: 无
- Produces: `FilesView::render(ui: &mut Ui, view: &mut FilesView, inspector: &mut Inspector) -> ()`（去掉 tab 参数）；`GitwhoApp` 不再有 `history`、`repo_tab` 字段。

- [ ] **Step 1: 写失败测试**——在 app 测试里加「文件浏览不含历史/返回」：

```rust
/// The repository browser has no header row of 返回/文件/历史: the tree
/// and the preview are the whole view (the user asked for the history
/// feature gone).
#[test]
fn the_browser_has_no_history_controls() {
    let (_dir, path) = two_accounts();
    let mut ctx = Context::new(theme::kova());
    let mut target = Offscreen::new(1120.0, 740.0, 1.0).expect("an offscreen target");
    let dir = tempfile::tempdir().expect("tempdir");
    std::fs::write(dir.path().join("a.txt"), "x\n").expect("write");
    let mut app = GitwhoApp::with_accounts_path(Some(path));
    app.files.open(dir.path());
    ctx.frame(&mut target, &mut app);
    let text = ctx.accessibility().nodes.iter()
        .filter_map(|(_, n)| n.value().or(n.label()))
        .collect::<Vec<_>>().join(" | ");
    for gone in ["返回", "历史"] {
        assert!(!text.contains(gone), "the browser must not offer {gone}: {text}");
    }
}
```

- [ ] **Step 2: 跑测试确认失败**（当前有"返回""历史"）。

- [ ] **Step 3: 实现**——删 `RepoTab` 与两模块；`files_view::render` 去 tab 参数与顶部行；`history_view::render` 调用点删除；`render_main` 直接渲染 files_view；`gitwho-gui/src/history*` 删除；检查器登记同步清理。

- [ ] **Step 4: 跑测试确认通过**——该测试 PASS，且全量 `cargo test -p gitwho-gui` 绿（历史的 ~40 个测试随模块删除）。

- [ ] **Step 5: 提交**——clippy/fmt + `jj describe -m "gui: drop the history view and the browser's header row"` + `jj new`。

---

### Task 3: 行号与正文区分（浅色/暗色 token）

**Files:**
- Modify: `gitwho-gui/src/theme.rs`（`gutter`、`gutter_ink` 两个函数，浅深各一份）
- Modify: `gitwho-gui/src/files_view.rs`（行号槽背景 + 行号颜色）
- Test: `gitwho-gui/src/files_view.rs`（像素断言）

**Interfaces:**
- Consumes: 无
- Produces: `theme::gutter(dark: bool) -> cpui::Color`、`theme::gutter_ink(dark: bool) -> cpui::Color`（Task 7 暗色主题使用同一对函数）。

- [ ] **Step 1: 写失败测试**——渲染含 2 行代码的文件，断言行号槽区域与代码区底色不同、行号字色与正文色不同：

```rust
#[test]
fn the_gutter_is_told_apart_from_the_code() {
    // render a small file, sample pixels in the gutter strip vs the code
    // area; assert the grounds differ and the ink differs.
}
```
（测试实现方式：与既有 `the_preview_paints_syntax_colours` 相同——离屏 snapshot + 像素采样；阈值按设计文档：底色差 ≥6/255，字色差 ≥40/255。）

- [ ] **Step 2: 跑测试确认失败**（当前行号与正文仅颜色近似）。

- [ ] **Step 3: 实现**——`theme.rs` 加：

```rust
pub fn gutter(dark: bool) -> Color { if dark { Color::hex(0x1b1d21) } else { Color::hex(0xf3f3f5) } }
pub fn gutter_ink(dark: bool) -> Color { if dark { Color::hex(0x8c9098) } else { Color::hex(0xa8a8ad) } }
```

`files_view.rs` 行号列套 `bg(gutter(dark))`、行号文字 `text_color(gutter_ink(dark))`；`dark` 从 `ui.appearance()/theme` 判断（`ui.theme().is_dark()`）。

- [ ] **Step 4: 跑测试通过**；全量绿。

- [ ] **Step 5: 提交**——`jj describe -m "gui: gutter told apart from the code"` + `jj new`。

---

### Task 4: Spike——单 rich_text 性能

**Files:**
- Test: `gitwho-gui/src/files_view.rs`（临时 `#[ignore]` 计时测试，数据写入本计划文件末尾的"Spike 记录"）
- Modify: 本计划文件（记录数据）

**Interfaces:**
- Consumes: Task 2 之后的 files_view 渲染路径
- Produces: 决定 Task 5 的形态：`MAX_LINES ∈ {2000, 800}`；若 >100ms 则 Task 5 降级为"每行 rich_text + 声明限制"。

- [ ] **Step 1: 写计时测试**——生成 2000 行 `let x{i} = compute({i});` 文件，渲染 5 帧取均值：

```rust
#[test]
fn measure_single_rich_text_frame_cost() {
    // build a 2000-line file, open it, render once, then time 5 frames.
}
```

- [ ] **Step 2: 跑测试**——`nice -n 10 cargo test -p gitwho-gui measure_single_rich_text --release -- --nocapture`；记录 `2000-line frame avg`。

- [ ] **Step 3: 把数据写进本文件的 Spike 记录**（见文末）；按阈值选 MAX_LINES。

- [ ] **Step 4: 删除临时测试**（或改为 `#[ignore]` 保留），提交——`jj describe -m "spike: single rich_text cost recorded"` + `jj new`。

---

### Task 5: 跨行选中（按 spike 结果）

**Files:**
- Modify: `gitwho-gui/src/files_view.rs`（代码区：单 rich_text + 行号单列；`files.rs` 的 `MAX_LINES`）
- Test: `gitwho-gui/src/files_view.rs`

**Interfaces:**
- Consumes: Task 4 的 `MAX_LINES` 决定、`theme::gutter/gutter_ink`（Task 3）
- Produces: 私有函数 `code_area(ui, name: &str, lines: &[String], search: &str)`（跨行选区来自单个 `rich_text.selectable()`）

- [ ] **Step 1: 写失败测试**——拖选跨 10 行：

```rust
#[test]
fn drag_selecting_spans_lines() {
    // open a 20-line file; press on line 1, drag to line 12's y, release;
    // Cmd+C (or read the copy) and assert the copied text contains both
    // the first line's text and the 12th line's text.
}
```

- [ ] **Step 2: 跑测试确认失败**（当前只能选单行内）。

- [ ] **Step 3: 实现**——行号列：`ui.text(lines.iter().map(|i| format!("{:>5}", i+1)).collect::<Vec<_>>().join("\n"))` 作一个多行 text（`line_height(ROW_HEIGHT)`）；代码区：单个 `rich_text`，每行 push 该行 runs 后 push `"\n"`（搜索高亮仍走 `push_runs`），`.selectable().text_size(11.5)`；`line_height(ROW_HEIGHT)`。查找跳转改 `set_scroll_offset(&pane.1, row as f32 * ROW_HEIGHT)`。`MAX_LINES` 按 Task 4 取值。

- [ ] **Step 4: 跑测试通过**（跨 10 行、复制含两行文本）；且既有快照测试不回归。

- [ ] **Step 5: 提交**——`jj describe -m "gui: code selection spans lines (one rich text)"` + `jj new`。

---

### Task 6: Material 图标（文件浏览）

**Files:**
- Create: `gitwho-gui/src/material_icons.rs`（SVG path 常量 + `paint(icon, rect, color)`）
- Modify: `gitwho-gui/src/file_icons.rs`（返回 Material 图标而非 `IconName`）、`gitwho-gui/src/files_view.rs`（树行/目录行绘制）、`gitwho-gui/src/lib.rs`
- Test: `gitwho-gui/src/material_icons.rs`、`gitwho-gui/src/file_icons.rs`

**Interfaces:**
- Consumes: 无
- Produces: `pub enum MaterialIcon { Folder, FolderOpen, Description, Code, DataObject, Settings, Image, Archive, AudioFile, VideoFile, FontDownload, Terminal, Lock, Key, Package2, Database, TableChart, BugReport, Article, Checklist, JavaScript, TextSnippet, Json, Toml, Markdown, Docker, Git, License, Binary, Log }`；`pub fn paint_icon(ui: &mut Ui, icon: MaterialIcon, size: f32, color: Color)`；`file_icons::material_for(name: &str) -> MaterialIcon`。

- [ ] **Step 1: 写失败测试**——`file_icons::material_for("main.rs") == Code`、`("README.md") == Article`、`("Dockerfile") == Docker`、`("a.png") == Image`；目录为 `Folder`。

- [ ] **Step 2: 跑测试确认失败**（未定义）。

- [ ] **Step 3: 实现**——从 Material Symbols 官方 SVG 摘取 path 数据（Apache 2.0，保留来源注释）；`paint_icon` 用 `ui.canvas(size,size).paint(|p| p.fill_path(&path, FillRule::NonZero, color))`，path 归一化到 24×24 视口缩放；`files_view` 树行替换图标调用。

- [ ] **Step 4: 跑测试通过** + 快照目测（浅色）。

- [ ] **Step 5: 提交**——`jj describe -m "gui: Material icons for the file tree"` + `jj new`。

---

### Task 7: 暗色主题（UI + 语法 + 缓存）

**Files:**
- Modify: `gitwho-gui/src/theme.rs`（`kova_dark()`）、`gitwho-gui/src/app.rs`（`run()` 双主题 + `Appearance::System`）、`gitwho-gui/src/highlight.rs`（双缓存 + 暗色主题）
- Test: `gitwho-gui/src/theme.rs`、`gitwho-gui/src/highlight.rs`、`gitwho-gui/src/app.rs`

**Interfaces:**
- Consumes: `theme::gutter/gutter_ink(dark)`（Task 3）
- Produces: `pub fn kova_dark() -> Theme`；`highlight::line_for(dark: bool, file_name, index, lines) -> Option<StyledLine>`（现有 `line` 保留，转发 `line_for(false, ...)`）。

- [ ] **Step 1: 写失败测试**——`kova_dark()` 的存在 + 关键 token 断言（bg/card/text/accent 为设计值）；`highlight` 暗色渲染色与浅色不同（同一行 runs 颜色集合不相等）。

- [ ] **Step 2: 跑测试确认失败**。

- [ ] **Step 3: 实现**——`kova_dark()` 按设计文档色板；`run()` `.themes(kova(), kova_dark())` + `.appearance(Appearance::System)`；`highlight.rs` 缓存 `Cache { light: Theme, dark: Theme, ... }`、`lines: HashMap<(bool, String, usize), StyledLine>`；`files_view` 传 `ui.theme().is_dark()`。

- [ ] **Step 4: 跑测试通过**；双主题快照（在用户批准部署前只生成 bmp，不启动 app）。

- [ ] **Step 5: 提交**——`jj describe -m "gui: dark theme with dark syntax, cache per theme"` + `jj new`。

---

### Task 8: 账号管理对话框

**Files:**
- Create: `gitwho-gui/src/accounts_dialog.rs`
- Modify: `gitwho-gui/src/app.rs`（账号区菜单加「管理账号…」、持有 dialog 状态）
- Test: `gitwho-gui/src/accounts_dialog.rs`

**Interfaces:**
- Consumes: `AccountsView::{load, save, rebase}`、`model::AccountRow`、`accounts_view::Form`
- Produces: `pub struct AccountsDialog { open: bool, view: AccountsView, status: Option<String> }`；`pub fn show(ui, dialog: &mut AccountsDialog, path: Option<&Path>) -> Option<Action>`，`pub enum Action { Closed, Saved }`。

- [ ] **Step 1: 写失败测试**——在 temp accounts.toml（带字段注释）里通过 dialog 新增账号并保存：断言新账号出现、`# personal acct` 注释仍在；删除账号断言文件里消失；非法 glob 拒绝保存且报中文原因。

- [ ] **Step 2: 跑测试确认失败**。

- [ ] **Step 3: 实现**——对话框：列表（名称/登录/邮箱/编辑/删除）+ 表单（名称/提供方/登录/邮箱/匹配/目录/SSH 私钥）；保存走 `AccountsView::save`（原子写、注释保留）；菜单项触发 `open`。

- [ ] **Step 4: 跑测试通过**。

- [ ] **Step 5: 提交**——`jj describe -m "gui: account management dialog"` + `jj new`。

---

### Task 9: GitLab provider（lib + GUI）

**Files:**
- Modify: `src/provider.rs`（`Provider::Gitlab`）、`src/exec.rs`（Gitlab 不注入变量）、`src/sync.rs`（Gitlab host 的 credential 节用 keychain 委托）、`src/doctor.rs`（Gitlab 账号的 keychain 只读检查）、`gitwho-gui/src/accounts_dialog.rs`（提供方选项 + `url` 字段）
- Test: `src/provider.rs`、`src/sync.rs`（生成配置的文本断言）、`src/doctor.rs`、`gitwho-gui` 表单测试
- 真实数据：`~/.config/gitwho/accounts.toml` 加第三个账号（用户批准后再改，或先在 temp 文件验证）

**Interfaces:**
- Consumes: 现有 `Provider` 枚举与 `sync` 生成器
- Produces: `Provider::Gitlab`；`Provider::variables() == &[]`（Gitlab）；`sync` 对 `url` 为 Gitlab 的账号生成：

```ini
[credential "http://192.168.13.168"]
	helper =
	helper = osxkeychain
	useHttpPath = true
```

（即**不接管**该 host，保留系统钥匙串；`helper =` 的复位只影响该 host 一节。）

- [ ] **Step 1: 写失败测试**——`Provider::Gitlab` 解析 `provider = "gitlab"`；sync 生成的 credentials.gitconfig 对 `http://192.168.13.168` 一节断言包含 `helper = osxkeychain` 且不含 `gitwho credential`；doctor 对 Gitlab 账号报告 keychain 检查（用注入的检查器替身，不访问真实钥匙串）。

- [ ] **Step 2: 跑测试确认失败**。

- [ ] **Step 3: 实现**——provider 枚举/名称/CLI 字段（Gitlab 的 CLI 为 `None`）；exec 变量表为空；sync 的 credential 节按 provider 分支；doctor 加只读检查（`security` 的 internet 凭据查找，`-s host -a login`，不带 `-g`/`-w`——只列属性，不读值）；GUI 提供方下拉加 GitLab + 显示 `url` 字段。

- [ ] **Step 5: 实机验证（用户批准部署后进行）**——`gitwho doctor`、本地仓库 `gitwho whoami`、`git config --get user.email`、`git fetch` 一次。

- [ ] **Step 6: 提交**——`jj describe -m "provider: local GitLab over http, credentials delegated to the keychain"` + `jj new`。

---

### Task 10: Spike + 菜单栏常驻

**Files:**
- Create: `gitwho-gui/src/macos_status.rs`（spike 先行，通过后完整实现）
- Modify: `gitwho-gui/src/app.rs`（`run_in_background`、`open_window(MAIN)`、关闭不退出、菜单动作通道）
- Test: 离屏测试用注入的 `StatusSink` 替身（不创建真实 NSStatusItem）

**Interfaces:**
- Consumes: `Appearance::{System,Light,Dark}`、`ui.set_appearance`
- Produces: `pub struct StatusItem { ... }`；`pub enum StatusAction { ShowWindow, Theme(Appearance), CheckUpdate, Quit }`；`pub fn spawn(sender: Sender<StatusAction>, waker: Waker) -> Option<StatusItem>`（None = 环境不支持，app 保持普通窗口行为）。

- [ ] **Step 1: Spike（30 分钟上限）**——最小 binary：`NSStatusItem` + 点击 → `waker.wake()`；验证：图标出现、点击能唤醒应用。记录结果到 Spike 记录。
- [ ] **Step 2: 写失败测试**——离屏：收到 `StatusAction::Theme(Dark)` 后 `app.appearance` 变量为 Dark；`ShowWindow` 时 `windows` 状态标记请求打开；`Quit` 时设置 quit 标志。
- [ ] **Step 3: 实现**——`macos_status.rs` 用 objc2 创建 `NSStatusItem`（模板图 18×18），菜单项调用发送器；`app.rs` 启动改 `run_in_background` + 首次 `update` 打开 `Window::MAIN`；窗口全关不 quit（改为菜单 Quit）。
- [ ] **Step 4: 测试通过**；实机验证放在用户批准部署时。
- [ ] **Step 5: 提交**——`jj describe -m "gui: menu bar item with theme and update menu"` + `jj new`。

---

### Task 11: 更新检测（档 A）

**Files:**
- Create: `gitwho-gui/src/update_check.rs`
- Modify: `gitwho-gui/src/macos_status.rs`（菜单项触发）、`gitwho-gui/src/app.rs`（结果提示）
- Test: `gitwho-gui/src/update_check.rs`

**Interfaces:**
- Consumes: `StatusAction::CheckUpdate`
- Produces: `pub enum CheckResult { UpToDate, Newer(String), Failed(String) }`；`pub fn check(current: &str, feed_url: Option<&str>) -> CheckResult`（`feed_url` 来自构建配置/常量，未配置时 `Failed("未配置更新源")`）；`pub fn compare(a: &str, b: &str) -> Ordering`。

- [ ] **Step 1: 写失败测试**——`compare("0.4.3","0.4.10") == Less`（按段比较，不按字符串）；`check("0.4.3", None) == Failed`；用注入的 HTTP 替身返回 JSON 时 `Newer`。
- [ ] **Step 2: 跑测试确认失败**。
- [ ] **Step 3: 实现**——`reqwest` blocking 请求 `releases/latest`，解析 `tag_name`；菜单结果用 toast/对话框显示。
- [ ] **Step 4: 测试通过**；提交——`jj describe -m "gui: update check from GitHub releases"` + `jj new`。

---

## Spike 记录

（Task 4 与 Task 10 的数据追加于此）

- Task 4（单 rich_text 2000 行帧耗时）：**13.7ms/帧**（release，2000 行 × 2000 个 run + selectable + 双轴滚动；纯 text 对照 0.29ms）。低于 33ms 阈值 → 方案通过，`MAX_LINES` 取 **2000**。
- Task 10（NSStatusItem 与 CPUI 共存）：待测。
