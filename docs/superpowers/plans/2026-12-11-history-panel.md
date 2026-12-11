# gitwho GUI 历史面板（只读提交图谱）实现计划

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** 在 gitwho-gui 里加一个只读的 Tower 式提交历史视图：仓库面板下钻，图谱泳道 + 曲线渲染，选中看详情与只读 diff。

**Architecture:** 数据层 `history.rs`（shell 出 `git log` 解析 + 车道布局纯函数）+ 视图层 `history_view.rs`（CPUI 虚拟列表，每行 canvas 画图谱段）。lib（`gitwho` crate）不动。

**Tech Stack:** Rust 2021, CPUI `=0.2.0`（立即模式）, shell 出 git（不引入 git2）, jj 管理 VCS。

**Spec:** `docs/superpowers/specs/2026-12-11-history-panel-design.md`

**参考实现（spike，一次性代码，可直接抄）：** `/Users/oliver/workspace/myself/gitwho-graph-spike/src/graph.rs`（解析+布局）与 `src/view.rs`（渲染）。spike 与正式实现的差异在任务里注明。

## Global Constraints

- CPUI pin 不动：`cpui = "=0.2.0"`，不加任何新依赖。
- 界面文案全部中文；代码标识符英文。
- 不修改 `gitwho` crate（`src/`）的任何文件。
- `cargo test -p gitwho-gui` 必须全绿（workspace 根包的测试看不见 gui，必须带 `-p`）。
- `cargo clippy -p gitwho-gui --all-targets -- -D warnings` 干净；`cargo fmt` 后提交。
- VCS 用 jj：`jj st` / `jj diff` / `jj commit -m "..."`。**绝不 `git commit`**（colocated 仓库，git index 是陈旧的）。
- 测试离屏：`Context::new(Theme)` + `Offscreen::new(...)` + `ctx.frame(...)`，照 `gitwho-gui/src/resolve_view.rs` 测试段的 wrapper 模式。
- R8：截断、错误、空仓库都必须在界面上明示，不许静默。
- 平台只承诺 macOS，不写任何平台相关代码（CPUI 已处理）。

## Review Focus

1. **浅克隆/graft 历史**：父提交不在 `git log` 输出里 → 该边跳过、不 panic、不画死线。测试钉在 Task 1（`missing_parent_edge_is_skipped`）。
2. **截断边界**：提交数超过上限 → `truncated` 标志为真、标题栏明示"已截断"。测试钉在 Task 1（`load_truncates_and_sets_the_flag`）与 Task 2（`the_title_bar_names_a_truncated_history`）。
3. **合并提交的详情**：`git show` 对合并提交的 combined diff 会乱 → 详情栏对 parents.len() > 1 的提交显示"合并提交"说明、不渲染 diff。测试钉在 Task 3（`a_merge_commit_says_so_instead_of_a_diff`）。
4. **二进制 diff 与带引号路径**：diff 解析器不崩溃、不误分色。测试钉在 Task 3（`binary_diff_is_a_marker_not_lines`）。
5. **UTF-8 消息与 refs**：emoji/中文消息、`tag: `/`HEAD -> ` 前缀解析。测试钉在 Task 1（`refs_parse_head_and_tags`、`messages_keep_unicode`）。

---

### Task 1: 数据层 `history.rs` —— 解析与车道布局

**Files:**
- Create: `gitwho-gui/src/history.rs`
- Modify: `gitwho-gui/src/lib.rs`（加 `pub mod history;`）
- Test: `gitwho-gui/src/history.rs` 的 `#[cfg(test)]` 段

**Interfaces:**
- Consumes: 无（本项目独立）。
- Produces（后续任务依赖的精确签名）:
  - `pub const MAX_COMMITS: usize = 100_000;`
  - `#[derive(Clone)] pub struct Commit { pub hash: String, pub parents: Vec<String>, pub author: String, pub date: String, pub subject: String, pub refs: Vec<String> }`
  - `pub struct RowLayout { pub lane: usize, pub edges: Vec<(usize, usize)> }`（边类型由与 `RowLayout::lane` 的关系推断：`from == to` 直行、`to == lane` 汇入、`from == lane` 分出）
  - `pub struct History { pub commits: Vec<Commit>, pub rows: Vec<RowLayout>, pub lanes: usize, pub truncated: bool }`
  - `pub enum HistoryError { NotARepository, Git(String) }`（实现 `Display`，中文文案）
  - `pub fn load(repo: &std::path::Path, max: usize) -> Result<History, HistoryError>`
  - `pub fn layout(commits: Vec<Commit>) -> History`（`max` 为提交数上限，`load` 内用 `--max-count`；`truncated` 由"拿到的条数 == max"推断）

实现要点：git 命令 `git -C <path> log --all --date-order --max-count=<max> --pretty=format:%H%x01%P%x01%an%x01%aI%x01%s%x01%D`，`\x01` 分隔字段、行分隔记录；stderr 含 "not a git repository" → `NotARepository`。车道算法照抄 spike 的 `graph.rs::layout`，含三处 spike 踩坑修复：多子同父的汇入边（`expecting` 槽全部清空、其余槽画汇入边）、过期槽清理（`Some(j)` 且 `j < i` 清空）、尾部空槽压缩。

- [ ] **Step 1: 写失败测试**（全部在 `history.rs` 的 tests 模块，集成测试用 `tempfile` + `std::process::Command` 建 git 仓库，照 `tests/` 目录现有做法）：
  - `parse_splits_fields`：一行 `%H%x01...` 记录 → `Commit` 各字段；refs 输入 `HEAD -> main, origin/main, tag: v1.0` → `["main", "origin/main", "v1.0"]`（`refs_parse_head_and_tags`）；emoji 主题原样保留（`messages_keep_unicode`）。
  - `layout_linear_history_uses_one_lane`：3 个线性提交 → 全部 `lane == 0`，`lanes == 1`。
  - `layout_a_fork_and_merge_curves`：main 两提交、侧支一提交、合并提交 → 合并提交行含一条 `from != to` 的边；`lanes == 2`。
  - `two_children_of_one_parent_do_not_leak_lanes`：父 P + 子 A、子 B（都指向 P）→ 处理完 P 后 `lanes == 2` 不增长（回归测试：spike 曾 267 提交排出 121 泳道）；P 的行里有一条**汇入**边。
  - `missing_parent_edge_is_skipped`：子提交的 `parents` 含一个不存在的 hash → 不 panic、无该边。
  - `load_truncates_and_sets_the_flag`：建 10 提交仓库，`load(repo, 5)` → `commits.len() == 5`、`truncated == true`；`load(repo, 100)` → `truncated == false`。
  - `load_an_empty_repository_is_empty_not_an_error`：`git init` 后 `load` → 空 `commits`、`Ok`。
  - `load_a_non_repository_says_so`：空目录 → `Err(NotARepository)`。
- [ ] **Step 2: 跑测试确认失败**：`cargo test -p gitwho-gui history` → 编译错误（模块不存在）。
- [ ] **Step 3: 实现** `history.rs`（解析 + `layout` + `load`；布局纯函数不碰进程，便于上面所有布局测试直接喂合成 `Commit`）。
- [ ] **Step 4: 跑测试确认通过**：`cargo test -p gitwho-gui history` → PASS；`cargo clippy -p gitwho-gui --all-targets -- -D warnings` 干净。
- [ ] **Step 5: 提交**：`jj commit -m "gui: history data layer - parse git log and lay lanes"`

### Task 2: 图谱视图骨架 —— 标题栏 + 虚拟列表 + 行渲染 + 选中 + 静态详情

**Files:**
- Create: `gitwho-gui/src/history_view.rs`
- Modify: `gitwho-gui/src/lib.rs`（加 `mod history_view;`）
- Test: `gitwho-gui/src/history_view.rs` 的 `#[cfg(test)]` 段

**Interfaces:**
- Consumes: Task 1 的 `history::{History, Commit, RowLayout, HistoryError, load, MAX_COMMITS}`。
- Produces:
  - `pub enum HistorySignal { None, Back }`
  - `pub struct HistoryView`（字段含 `repo: Option<PathBuf>, history: Option<history::History>, error: Option<String>, selected: Option<usize>, jump: Option<usize>, query: String`）
  - `impl HistoryView { pub fn new() -> Self; pub fn open(&mut self, repo: &std::path::Path) }`（`open` 同步 `load(repo, MAX_COMMITS)`，失败时置 `error`、清 `history`）
  - `pub fn render(ui: &mut Ui<'_>, view: &mut HistoryView) -> HistorySignal`

实现要点：布局照 spike `view.rs`——标题栏（返回按钮、仓库名、`N 提交`、`truncated` 时追加 `已截断，仅显示最近 {max} 个提交`）+ `ui.list(n).row_height(26.0).fill().show(...)` + 右侧 320px 详情栏（Task 2 只渲染消息全文/hash/作者/日期/refs 徽章，diff 是 Task 3）。行渲染：`children_with_response` + `response.clicked()` 设 `selected`/`jump`；图谱段 `ui.canvas(width, 26.0).paint(...)` 画三类边与圆点（抄 spike `draw_row`）；泳道宽 14px、最多 18 条泳道。`scroll_to_row` 处理 `jump`。`error` 状态整栏显示中文错误 + 返回按钮；`repo` 为 `None` 显示占位文案。返回按钮 → `HistorySignal::Back`。

- [ ] **Step 1: 写失败测试**（wrapper 照 `resolve_view.rs` 测试段：`struct App { view: HistoryView }` 实现 `cpui::App`，`ctx.frame(&mut target, &mut app)`）：
  - `an_open_repository_renders_offscreen`：喂真实小仓库（tempfile + git，复用 Task 1 的建仓 helper 或手写）→ frame `drawn == true`。
  - `selecting_a_row_fills_the_detail_pane`：构造 `History` 直接置入 view（不 shell），渲染后 `selected == None` 显示占位文案；直接把 `selected` 置 `Some(0)` 再渲染不 panic。
  - `a_failed_repository_shows_the_error`：`open` 一个空目录 → 渲染显示错误文案，不 panic。
  - `the_title_bar_names_a_truncated_history`：`history.truncated == true` 的合成数据 → 渲染后标题含"已截断"（用 spike 同款思路：断言不崩 + 视觉留待人工；离屏文本断言可经 `accesskit` 树或仅保证渲染路径被执行——若框架无文本查询 API，退化为只断言 frame 不 panic 且 `drawn`）。
  - `row_click_selects`：照 `resolve_view.rs` 的 `press` helper（accesskit hit）点击第一行 → `selected == Some(0)`；若 press helper 对 list 行不适用，允许退化为直接调 `view` 的内部选中路径并在注释说明。
- [ ] **Step 2: 跑测试确认失败**：`cargo test -p gitwho-gui history_view` → 编译错误。
- [ ] **Step 3: 实现** `history_view.rs`（视图与 wrapper）。
- [ ] **Step 4: 跑测试确认通过**：`cargo test -p gitwho-gui` → 全绿；clippy/fmt 干净。
- [ ] **Step 5: 提交**：`jj commit -m "gui: history graph view - lanes, selection, detail pane"`

### Task 3: 详情栏 diff —— 文件列表与只读 diff

**Files:**
- Modify: `gitwho-gui/src/history.rs`（追加 `CommitDetail`/`DiffLine`/`show_detail`）
- Modify: `gitwho-gui/src/history_view.rs`（详情栏接入）
- Test: 两文件的 tests 段

**Interfaces:**
- Consumes: Task 1 的 `Commit`（`parents.len() > 1` 判合并）、`HistoryView`（Task 2）。
- Produces:
  - `pub struct DiffLine { pub text: String, pub kind: DiffKind }`，`pub enum DiffKind { Add, Del, Hunk, Context, Meta }`
  - `pub struct CommitDetail { pub files: Vec<(char, String)>, pub diff: Vec<DiffLine>, pub merge: bool }`
  - `pub fn show_detail(repo: &std::path::Path, commit: &Commit) -> CommitDetail`

实现要点：文件列表 `git -C <repo> diff-tree --no-commit-id --name-status -r <hash>`（每行 `<status>\t<path>`）；diff 正文 `git -C <repo> show --pretty=format: <hash>`，按首字符分类：`+`（非 `+++`）→ Add、`-`（非 `---`）→ Del、`@@` → Hunk、`Binary files` 开头 → Meta（整段只有一条 Meta 行）、其余 → Context。合并提交（`parents.len() > 1`）：`merge = true`，不跑 show、`files`/`diff` 留空。详情栏渲染：文件列表（状态字母分色：A 绿、D 红、M 默认）+ diff 走 `ui.list(diff.len()).row_height(...)` 虚拟列表，`ui.text(...).mono().text_sm()`，Add/Del 行 `text_color(theme.success / theme.danger)`；`merge == true` 显示"合并提交：不显示 diff"。选中行变化时（Task 2 的 selected 更新处）调 `show_detail` 缓存进 view。

- [ ] **Step 1: 写失败测试**：
  - `show_detail_lists_files_with_status`：tempfile 建仓库，两提交（新增 + 修改）→ 第二提交 `files == [('M', "f.txt")]`，第一提交 `('A', "f.txt")`。
  - `diff_lines_are_classified`：同仓库 → `diff` 含 Add/Del/Hunk/Context 各至少一行，kind 正确。
  - `a_merge_commit_says_so_instead_of_a_diff`：建分支合并 → 合并提交 `detail.merge == true`、`diff.is_empty()`。
  - `binary_diff_is_a_marker_not_lines`：提交一个二进制文件（`\x00\x01` 字节）→ `diff` 非空、不含 `kind == Add` 的行、含 Meta 行。
  - `the_detail_pane_renders_offscreen`：选中后整面板渲染不 panic（wrapper 模式）。
- [ ] **Step 2: 跑测试确认失败**：`cargo test -p gitwho-gui show_detail` → 编译错误。
- [ ] **Step 3: 实现**（解析在 `history.rs`，渲染接入 `history_view.rs`）。
- [ ] **Step 4: 跑测试确认通过**：`cargo test -p gitwho-gui` → 全绿；clippy/fmt 干净。
- [ ] **Step 5: 提交**：`jj commit -m "gui: history detail pane - file list and read-only diff"`

### Task 4: 搜索跳转

**Files:**
- Modify: `gitwho-gui/src/history_view.rs`
- Test: `gitwho-gui/src/history_view.rs` tests 段

**Interfaces:**
- Consumes: Task 2 的 `HistoryView`（`query`、`selected`、`jump` 字段已在）。
- Produces: `pub fn find_next(query: &str, from: usize, history: &History) -> Option<usize>`（从 `from` 往下找第一条满足"subject 或 author 大小写不敏感包含 query，或 hash 以 query 为前缀"的行；到尾回绕到 0）

实现要点：标题栏放 `ui.text_input(&mut view.query)`，`submitted()` 时 `find_next` → 置 `selected`/`jump`；无匹配不动。空 query 提交不动作。

- [ ] **Step 1: 写失败测试**：`find_next_matches_subject_author_and_hash_prefix`（合成 History：三个提交，命中 subject / author / hash 前缀各一，断言返回行号与回绕）；`empty_query_does_not_move`。
- [ ] **Step 2: 确认失败** → **Step 3: 实现** → **Step 4: `cargo test -p gitwho-gui` 全绿** → **Step 5: `jj commit -m "gui: history search jumps to matches"`**

### Task 5: 集成 —— 仓库面板入口、页面路由、返回

**Files:**
- Modify: `gitwho-gui/src/app.rs`（`Page` 加 `History`；`GitwhoApp` 加 `history: HistoryView`；`render_nav` 对 `History` 不画导航项、画返回；渲染 match 加分支）
- Modify: `gitwho-gui/src/repos_view.rs`（本地卡片加「历史」按钮；`render` 返回 `Option<String>` = 要打开的仓库路径）
- Modify: `gitwho-gui/src/lib.rs`（如需）
- Test: `gitwho-gui/src/app.rs` tests 段

**Interfaces:**
- Consumes: Task 2 的 `HistoryView::open/render/HistorySignal::Back`。
- Produces: 完整用户路径——仓库面板（勾选「显示本地已 clone」）→ 本地卡片「历史」按钮 → 历史视图（标题栏「返回」→ 回到仓库面板）。

实现要点：`Page::History` 不进 `label()/icon()` 的导航 match（`render_nav` 跳过它，且在历史页标题栏渲染「返回」按钮）；`repos_view::render` 签名改为返回 `Option<String>`，按钮用 `ui.button("历史")` 放在卡片「已 clone」徽章同一行，`clicked()` 返回 `Some(local_path)`；`app.rs` 收到后 `self.history.open(&path)` 并 `self.page = Page::History`；收到 `HistorySignal::Back` 后 `page = Page::Repos`。

- [ ] **Step 1: 写失败测试**（app.rs 现有测试段已有整窗离屏渲染测试，照它加）：
  - `the_history_page_renders_offscreen`：`GitwhoApp` 设 `page = Page::History` 且 `history` 已有合成数据 → frame 不 panic、`drawn`。
  - `opening_history_from_a_local_repo_shows_its_graph`：`repos_view::render` 返回的路径被 app 接住后 `page == Page::History`（直接构造状态断言，不模拟点击链路全部）。
  - `back_returns_to_repos`：`HistorySignal::Back` → `page == Page::Repos`。
  - `the_nav_has_no_history_item`：渲染 app 后导航区不含「历史」文案（若框架无文本查询，断言 `Page::History` 的 `label()`/`icon()` 路径未被调用即可——实现上让 `render_nav` 只 match 三个导航页）。
- [ ] **Step 2: 确认失败** → **Step 3: 实现** → **Step 4: `cargo test -p gitwho-gui` 全绿 + `cargo clippy --workspace --all-targets -- -D warnings` 干净** → **Step 5: `jj commit -m "gui: history opens from the repos panel and returns"`**

### Task 6: 收尾验证

**Files:** 无新文件。

- [ ] **Step 1: 全量检查**：`cargo test -p gitwho-gui`、`cargo clippy --workspace --all-targets -- -D warnings`、`cargo fmt --check` 全绿。
- [ ] **Step 2: 大仓库冒烟（不写测试，人工验证）**：`cargo run -p gitwho-gui` 打开，进入 gitwho 本仓库历史；另跑 spike 的 deep 仓库对照（`gitwho-graph-spike` 不改动，仅参照）。确认：滚动流畅、选中、搜索、diff、截断提示（gitwho 仓库 267 提交不触发截断，截断提示以 Task 2 单测为准）。
- [ ] **Step 3: 视觉核对**：图谱曲线/泳道与 spike 快照观感一致。
- [ ] **Step 4: 交付说明**：向用户报告入口路径（仓库面板 → 显示本地已 clone → 卡片「历史」）。
