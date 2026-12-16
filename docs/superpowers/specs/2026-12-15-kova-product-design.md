# kova 产品化设计（2026-12-15）

## 意图与为什么

kova 目前是一个能用的仓库浏览/账号解析 GUI，但离"日常可用的小产品"还有一段距离：关键交互（跨行选中、暗色、账号管理）缺失或有硬伤，且没有常驻入口和更新通道。这一轮把 9 个用户提出的需求一次规划清楚，分批次落地，每批可运行、可验证。

需求来源：用户 2026-12-15 的两次消息（含实机检查器截图与元素描述）。

## 目标

1. 文件浏览体验达标：Google Material 图标、跨行可选中、行号可区分、无历史 tab。
2. 完整主题：浅色/暗色 UI + 对应代码高亮，跟随系统或手动切换。
3. 账号可在 GUI 里增删改；**本地 GitLab（http）账号能被解析与使用**。
4. 系统集成：菜单栏常驻图标（右键菜单：主题切换、检查更新、打开主窗口、退出）+ 更新检测。

## 非目标

- GitLab 的 `publish`（REST 建仓）暂不做；先保证 **identity + http 凭据**可用。
- Windows/Linux 仍不承诺（GUI 只验证 macOS）。
- 不做编辑保存（kova 是浏览器，不是编辑器；保持只读预览）。
- 不做 Sparkle 的自动下载安装（本轮只做到"检查+提示"，见需求 9 的档位）。

## 反目标（即使技术上可行也算失败）

- 跨行选中以大幅降低大文件打开速度（>33ms/帧）为代价。
- 菜单栏常驻导致主窗口关闭后无法再打开或进程泄漏。
- GitLab token 以任何形式写进 `accounts.toml` 或 repo（违反 R10）。
- 暗色主题只在 UI 上变、代码区仍浅色（半吊子主题）。

## 约束（已核实的框架事实）

- CPUI 0.2：`IconSource` 只有内置图标/Bitmap；`Ui::ctx` 私有（检查器只能自登记，已实现）；**没有 Tray/NSStatusItem 封装**；`selectable` 选区不跨 widget；`Appearance::{System,Light,Dark}` + `ui.set_appearance` 运行时可用；`themes(light, dark)` 支持双主题。
- 语法高亮：syntect + two-face（228 语言；自带成熟暗色主题）。
- gitwho lib：`Provider` 只有 Github/Gitea；credential helper 已按 host 生成配置。
- 本机钥匙串已有 `srvr=192.168.13.168, acct=wangchaoxu` 的 internet password（osxkeychain 在服务 http clone/push）。

## 需求与方案

### 1. 侧栏搜索框顶部间距

`render_sidebar` 的顶层 column 加 `pt(10)`（现在漏了）。验收：快照目测 + 检查器读搜索框 y ≥ 54。

### 2. 文件浏览用 Google Material 图标

**选型 A（推荐）**：内置 **Material Symbols（Apache 2.0）的 SVG path 数据**，新模块 `material_icons.rs`，`Painter::fill_path` 按颜色绘制，保留 400 字重、24×24 视口。
范围：**只文件浏览**（目录 + 文件按类型：folder / folder-open / description / code / data_object / settings / image / archive / audio_file / video_file / font_download / terminal / lock / key / package_2 / database / table_chart / bug_report / article / checklist / javascript 等）。
取舍：纯代码、无字体依赖、随主题染色；代价是手抄约 30 个 path 常量，构建无外部依赖。
**选型 B（备选）**：Material Symbols 字体（woff2）+ FontSet 自定义字体 + 码点渲染——省 path 数据，但 CPUI 0.2 自定义字体未验证，风险在框架。
验收：离屏快照（浅/暗各一张）；每类文件断言图标 path 被绘制（像素染色存在）。

### 3. 删除历史功能与文件浏览顶部栏

- 删除 `RepoTab`（文件/历史）、`history_view.rs`、`history.rs`（含其 ~40 个测试）。
- 删除「返回/文件/历史」整行。
- **不提供关闭仓库**：点左侧其他仓库直接切换（用户已确认「不用关闭」）。最近打开页仅在"从未打开"时出现。
验收：全量测试绿；快照确认无 tab 栏；`history` 模块从 lib.rs 移除。

### 4a. 行号与正文区分

- 行号颜色：浅色 `#a8a8ad`，暗色 `#5f636b`；
- 行号槽背景：浅色 `#f3f3f5`，暗色 `#1b1d21`，与代码纸面不同色；
- 验收：像素断言（同一行内行号槽与代码区底色差 ≥ 6/255，行号字色与正文色差 ≥ 40/255）。

### 4b. 跨行选中（核心重构）

根因：每行一个 `rich_text`，CPUI 选区不跨 widget。
方案：**整块代码合并为单个 `rich_text`**（行间 `\n` 连接，一次 `selectable()`），行号独立为单列多行文本；两者行高都设为 `ROW_HEIGHT=24`，放进现有 `both_axes` 滚动。搜索高亮的 run 染色保留；查找跳转从 `scroll_to_row` 改为 `set_scroll_offset(row*ROW_HEIGHT)`。
**前置 spike**：2000 行单 rich_text 的帧耗时实测。
- <33ms → 通过，`MAX_LINES` 从 5000 降到 2000。
- 33–100ms → 降到 800 行上限并在文档标注。
- >100ms → 放弃单块方案，改为"按行渲染 + 说明限制"，并向用户报告（不再假装可跨行）。
验收：离屏模拟"按下→拖过 10 行→松开"，选区跨 ≥10 行；`clipboard` 含多行文本；spike 数据记录在计划文件里。

### 5. 暗色主题

- UI：`theme::kova_dark()`，语义色取 winc「墨蓝」DARK_TOKENS（frame `#101114`、card `#181A1E`、text `#DFE1E5`、accent `#548AF7`、gutter 等），映射到 CPUI theme 字段。
- 语法：two-face 自带暗色主题（首选 OneHalf Dark / Catppuccin Latte 择一，按实机对比选），`highlight.rs` 改为**按主题双缓存**（浅/深各一份 syntax theme + lines cache），主题切换时失效。
- 运行方式：`Options.themes(light, dark)` + `Appearance::System`（默认跟随系统）；菜单栏可强制浅/深。
- 验收：两套主题各渲染快照；暗色下语法色饱和像素存在；切换主题后旧色不残留（缓存失效测试）。

### 7a. GUI 账号管理

入口：侧栏底部账号区菜单加「管理账号…」，弹出对话框：账号列表 + 新增/编辑/删除。
实现：复用 `accounts_view` 的 `Form`/`AccountRow`/保存逻辑（toml_edit 保留注释、原子写、冲突逐字段合并、glob 校验）；只新写对话框外壳与列表 UI。
保存后提示「已写入，运行 gitwho sync 生效」并可选直接调 lib sync。
验收：离屏测试——新增账号写入 temp 文件且注释保留；删除账号从文件消失；非法 glob 被拒。

### 7b. 本地 GitLab（http）provider 支持

**lib 级新增**：`Provider::Gitlab`。
- identity：与 GitHub 相同机制（`match = ["192.168.13.168/**"]` → gitconfig 注入 user.name/email）。git 的 http 认证由 credential helper 负责。
- 凭据来源：**选型 B（推荐）：委托系统钥匙串**。生成的 credentials.gitconfig 对 `https://192.168.13.168` 一节配置 `helper = osxkeychain`（不接管该 host），gitwho 的 helper 只服务其他 host。理由：凭据已在钥匙串、不读 secret、零迁移；doctor 用 `security find-internet-password -s <host> -a <login>`（不带 -g/-w，只查存在）做只读检查。
  **选型 A（备选）**：gitwho 自己从钥匙串读取并输出——统一模型，但多一条 secret 读取路径，且需处理 keychain 弹窗。
- shim/exec：GitLab 无 CLI（无 glab），`Provider::Gitlab` 的 `variables()` 为空、不装 shim；`exec` 对其不注入任何变量。
- `url` 字段：accounts.toml 中 GitLab 账号用现有 `url = "http://192.168.13.168"`。
- 反重复：`match`/`paths` 与其他账号的冲突由现有 doctor 检查覆盖。
验收：`gitwho whoami` 在本地 GitLab 克隆里解析正确；`git credential fill` 对 `http://192.168.13.168/...` 返回 `username=wangchaoxu`；doctor 通过；GUI 账号表单出现 GitLab 选项；离屏测试覆盖 provider 解析。

### 8. 菜单栏常驻

- 新建 `macos_status.rs`（objc2）：`NSStatusItem` + 模板图标（随系统外观自动反色）。
- 菜单：显示主窗口 / 主题（浅色·深色·跟随系统）/ 检查更新 / 版本 x.y.z / 退出。
- 事件：菜单动作经 `channel + waker` 回 `App::update`；主窗口关闭不退出（改为经菜单"退出"才 quit）。启动方式改为 `run_in_background` + 首帧 `open_window(Window::MAIN)`。
- **前置 spike（30 分钟）**：NSStatusItem 能否与 CPUI 事件循环共存、waker 唤醒、窗口关闭后重开。不通则方案降级为"菜单项只写日志 + `open -a kova` 重新激活"，并向用户报告。
验收：spike 记录；实机验证菜单项全部可用；离屏测试覆盖菜单动作 → 状态变化（如 `set_appearance` 被调用）。

### 9. 更新检测

档 A（本轮，推荐）：菜单「检查更新」→ 请求 GitHub `releases/latest`（仓库地址在发布仓库确定后填入配置），比对本地版本，菜单/弹窗显示结果与下载链接。
档 B（后置）：Sparkle 集成（winc 同款）——appcast.xml + ed25519 签名 + 打包 Sparkle.framework + dist 发布流程改造。**依赖 kova 的 fork 仓库与发布流水线就绪**，不在本轮。
验收：档 A 用 mock 响应测试版本比较与提示文案；实机点一次菜单验证网络路径。

## 批次与验收

| 批次 | 内容 | 验收 |
|---|---|---|
| 1 | 需求 1、3、4a | 全量测试、快照、重启实机 |
| 2a | spike：单 rich_text 2000 行计时 | 数据写入计划文件，决定 4b 形态 |
| 2b | 4b 跨行选中（按 spike 结果） | 跨 10 行选中测试、MAX_LINES 调整 |
| 2c | 需求 2 Material 图标 | 浅/暗快照、图标像素断言 |
| 2d | 需求 5 暗色主题 | 双主题快照、缓存失效测试 |
| 3a | 7a 账号管理对话框 | 增删改测试（注释保留、原子写） |
| 3b | 7b GitLab provider（lib + GUI 表单） | whoami/credential/doctor 实测 |
| 4a | spike：NSStatusItem 与 CPUI 共存 | spike 记录 |
| 4b | 需求 8 菜单栏 | 实机菜单全项验证 |
| 4c | 需求 9 更新检测（档 A） | mock 测试 + 实机一次 |

每批结束：`cargo test --workspace`、`cargo clippy --workspace --all-targets -- -D warnings`、`cargo fmt --check`、离屏快照目测、重启 `/Applications/kova.app` 实机确认。

## 风险清单

1. 单 rich_text 性能（批次 2a 先量）。
2. NSStatusItem 与 CPUI 事件循环（批次 4a 先验）。
3. Material path 数据摘录的工作量与视口对齐（每图标 < 4KB，30 个）。
4. GitLab 的 http 凭据若 osxkeychain 未覆盖端口（默认 80），需要把 host 与端口写进 match 与钥匙串查找。
5. 暗色下既有硬编码颜色（如 markdown/历史残留样式）需要逐一替换，用快照兜底。

## 用户已决定

- 删除历史与顶部三按钮；不提供"关闭仓库"，靠切换。
- 图标采用 Google Material 方案，范围文件浏览。
- 本机 3 账号：zulezhe、legjs（GitHub）、本地 GitLab `http://192.168.13.168`（http、osxkeychain 存凭据、无 glab）。
- 菜单栏右键含主题切换与更新检测；更新逻辑参考 winc（Sparkle 为终态）。

## 留给实现者

- 暗色语法主题的最终选择（OneHalf Dark vs Catppuccin，按实机对比）。
- Material 图标清单的最终取舍（按文件浏览实际用到的类型）。
- 更新检查的仓库地址（待发布仓库确定后填）。
- 菜单栏图标的具体绘制（模板图，24×24 视口）。
