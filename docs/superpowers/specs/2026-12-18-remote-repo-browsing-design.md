# 不 clone 浏览远端仓库：REST API 方案设计

日期：2026-12-18
状态：待批准
方案：方案 1（Provider REST API，不落盘 clone）

## 意图与为什么

仓库列表里大多数仓库没有本地 clone。现在点击未 clone 的卡片会直接进入
clone 流程，用户想先看看仓库里有什么、搜个关键词、翻一眼提交历史时，
必须先 clone 整个仓库。

本轮目标：**对未 clone 的 GitHub / GitLab 仓库，直接用该账号自己的 token
调 provider REST API，在 kova 里只读浏览文件、搜索内容、查看提交历史。**
不 clone、不下载 git 对象、不写用户工作区。本地已 clone 的仓库保持现有
体验不变。

范围按用户确认：
- 必须有：文件树 / README / 文件预览（复用现有高亮、标签、小地图、折叠）；
- 必须有：内容搜索；
- 尽量有：提交历史（列表、改动文件、只读 diff，复用现有历史面板）；
- 其余不做（见非目标）。

## 目标

1. 点击未 clone 的 GitHub/GitLab 仓库卡片即可打开远端浏览，无需 clone。
2. 远端模式支持文件树、README 自动打开、文件预览、文件名/内容搜索、
   提交历史与单文件 diff。
3. 所有网络请求在后台线程，帧循环不阻塞（R15）；结果缓存于当前会话内存。
4. 失败、限流、截断、服务端不支持搜索等如实显示（R8），不回退到空结果。
5. token 只在内存中使用，不出现在日志/错误信息/URL/配置中（R10）。
6. 账号隔离：每次请求使用该仓库所属账号的 token，不改变全局活动账号（R9）。

## 非目标（v1 不做）

- 不 clone、不写 git 对象/工作区，不做 blobless/bare 缓存。
- 不写远端、不提供新建文件/编辑/上传；远端模式隐藏本地写操作和本地状态。
- 不做分支/标签切换：只读打开 provider 的默认分支。
- 不做 Gitea 远端浏览（先保留 Gitea 卡片原有 clone 流程；点击时明确提示
  暂不支持远端浏览，不静默打开空白）。
- 不做远端 Markdown 相对图片抓取（沿用现在远程图片只显示链接的行为）。
- 不做远端全仓库逐文件扫描兜底搜索（服务端搜索不支持时明确报错）。
- 不持久化远端文件内容缓存（仅会话内存；仓库元数据缓存沿用 repos.cache）。
- 不做 PR / issue / releases / blame / 文件历史。

## 反目标

- 任何网络请求发生在 `App::ui` 帧循环里导致掉帧。
- 搜索/树被截断却假装是完整结果（R8）。
- 用全局 active account 或 `gh auth switch` 实现多账号访问（R9）。
- token 被打印、拼进 URL、写进缓存或错误文案（R10）。
- 为远端模式复制一套渲染器/高亮/标签页代码，导致本地/远端行为分叉。

## 已核实事实

- 本地/远端差异集中在数据读取：`FilesView` 目前以 `PathBuf` 为键，
  `files::read_dir/flatten/read_file/search` 读磁盘，`history::log/file_diff`
  跑 git，`git_status` 跑 git status，Markdown 相对图片读本地文件。
  渲染、语法高亮、标签条、折叠、小地图均为纯 UI，可复用。
- 仓库列表解析入口：
  - GitHub/Gitea：`src/repos.rs` 经 `gitwho::repos::list`（gh/tea 子进程），
    `Repo` 当前没有 `default_branch`。
  - GitLab：`gitwho-gui/src/model.rs::list_gitlab_group` 已有 keychain →
    PRIVATE-TOKEN → OAuth password grant → Basic 的完整鉴权链。
- 2026-12-18 实测公司 GitLab 为 16.8.1：keychain 保存的密码可走
  `POST /oauth/token` 换 Bearer；`/projects` 返回 `default_branch`；
  `/projects/:id/search?scope=blobs` 返回 200；`/repository/commits?with_stats=true`
  返回 `stats`；`/repository/tree?recursive=true` 返回 `id/type/path`。
- GitHub REST（token 来自 gh，经 `sources::token`）：
  - `GET /repos/{owner}/{repo}` 取 `default_branch`；
  - `GET /repos/{owner}/{repo}/git/trees/{branch}?recursive=1` 一次取树，
    带 `truncated` 标志（GitHub 上限约 10 万条 / 7MB）；
  - `GET /repos/{owner}/{repo}/contents/{path}?ref={branch}` 配合
    `Accept: application/vnd.github.raw+json` 取原始文件（大文件/流式截断）；
  - `GET /search/code?q=repo:{owner}/{repo}+{query}` 取内容搜索
    （`Accept: application/vnd.github.text-match+json`，需认证；只搜默认分支；
    有独立限流与索引限制）；
  - `GET /repos/{owner}/{repo}/commits?sha={branch}&per_page=60` 取提交列表；
    `GET /repos/{owner}/{repo}/commits/{sha}` 取 files/addition/deletion/patch
    （单次最多 300 个文件，超大/二进制可能无 patch）。
- 现有 `reqwest`（blocking）、`serde_json`、后台线程 + `Waker` 模式可直接复用；
  `gitwho::sources::token` 提供 GitHub token 读取（带 `--user`，不切全局账号）。

## 方案选择

- **A（选定）：Provider REST API 适配。** 不 clone、不落盘，按打开动作
  懒加载树和文件；最符合"不 clone 先看看"的诉求。
- **B（弃）：隐藏 bare/blobless clone。** 虽然语义完整，但本质上仍下载
  git 对象、依赖服务器 partial clone 支持，且用户明确 "先走方案 1"。
- **C（弃）：zipball 下载解压/内存。** 大仓库下载整包，无法懒加载，无历史。

## 设计

### 1. 远端后端模块：`gitwho-gui/src/remote_repo.rs`（新）

纯数据 + provider 适配，不依赖 CPUI：

```rust
pub struct RemoteRepoRef {
    pub account: String,     // 账号名：worker 里用配置查 Account
    pub provider: Provider,  // Github | Gitlab
    pub full_name: String,
}

pub enum RemoteErrorKind { Auth, NotFound, RateLimit, Unsupported, Network, Protocol }
pub struct RemoteError { pub kind: RemoteErrorKind, pub message: String }

pub struct TreeEntry { pub path: String, pub is_dir: bool, pub size: Option<u64> }
pub struct RemoteTree { pub entries: Vec<TreeEntry>, pub branch: String, pub truncated: bool }

pub struct RemoteSearchHit { pub path: String, pub line: Option<usize>, pub snippet: String }
pub struct RemoteSearchResult { pub hits: Vec<RemoteSearchHit>, pub truncated: bool }

pub struct RemoteCommit { pub sha: String, pub short: String, pub author: String,
    pub when: String, pub summary: String, pub stats: Option<(u32, u32)> }
pub struct RemoteCommitDetail { pub files: Vec<ChangedFile>, pub patches: Vec<String>,
    pub truncated: bool }
```

内部抽象一个可注入的 HTTP 传输 trait（真实实现走 `reqwest::blocking`，
测试注入脚本化响应），方法覆盖：

- `metadata(&self) -> Result<RemoteMeta, RemoteError>`：取默认分支，GitLab
  同时取数值 `id`（后续 tree/file/search/commits 用 `/projects/:id/...`；
  GitHub 用 owner/repo 即可）。
- `tree(&self, meta) -> Result<RemoteTree, RemoteError>`：
  - GitHub：`/git/trees/{default_branch}?recursive=1`，`truncated` 透传。
  - GitLab：`/repository/tree?ref={branch}&recursive=true&per_page=100`，
    按 `X-Next-Page` 翻页，上限 100 页（约 1 万条）；到上限置
    `truncated = true`，不静默假装完整。
  - 路径统一为仓库相对的 `/` 分隔字符串；目录条目与文件条目都保留。
- `file(&self, meta, path) -> Result<Vec<u8>, RemoteError>`：
  - GitHub：contents raw（流式读取上限 `files::MAX_BYTES + 1` 字节）。
  - GitLab：`/repository/files/{urlencoded_path}/raw?ref={branch}`。
  - 字节交给与本地共用的 `content_from_bytes` 解析（NUL → Binary，
    行数上限 `MAX_LINES`，截断标记一致）。
- `search(&self, meta, query) -> Result<RemoteSearchResult, RemoteError>`：
  - 查询为空返回空结果；最多汇总 100 条结果，超出置 `truncated`。
  - GitHub：`/search/code`，`q=repo:{full_name} {query}`；取 `items[].path`
    与 `text_matches[].fragment`（合成 snippet）；GitHub 不返回行号，
    `line = None`。`total_count > 100` 或 `incomplete_results` 时截断提示。
  - GitLab：`/projects/{id}/search?scope=blobs&search={query}&per_page=100`；
    取 `path`、`startline`、`data`（截取首行/片段）。若返回 400/403/404/422
    且信息表明不支持 blob 搜索 → `RemoteErrorKind::Unsupported`，界面明确
    提示该服务器不支持内容搜索；不静默返回空。
- `commits(&self, meta, limit=60) -> Result<Vec<RemoteCommit>, RemoteError>`：
  - GitHub：`/commits?sha={branch}&per_page={limit}`；取 sha/author/date/
    summary；GitHub 列表无 stats，`stats = None`。
  - GitLab：`/commits?ref_name={branch}&per_page={limit}&with_stats=true`；
    取 id/short_id/author_name/authored_date/title 与 `stats.additions/deletions`。
  - `when` 统一取时间戳的日期部分（`YYYY-MM-DD`）。
- `commit_detail(&self, meta, sha) -> Result<RemoteCommitDetail, RemoteError>`：
  - GitHub：`/commits/{sha}`，取 `files[].filename/additions/deletions/patch`；
    `patch` 为 unified diff 片段；缺失 patch（二进制/过大）记为 Notes；
    最多 300 文件，超限标 `truncated`。
  - GitLab：`/commits/{sha}/diff`，数组元素含 `old_path/new_path/diff/
    too_large/deleted_file/renamed_file`；用 `new_path`（删除时 `old_path`）
    作路径，按 patch 中 `+/-` 行统计 additions/deletions；
    `too_large`/空 patch 记为 Notes；截断上限同上并明示。

### 2. 鉴权与 token 生命周期

- 新增 `gitwho-gui/src/remote_auth.rs`（从 `model::list_gitlab_group` 抽出）：
  - GitHub：每次远端会话建立时通过 `gitwho::sources::token` +
    `ProcessRunner::unshimmed()`（PATH 已由 `ensure_tool_path` 补齐）读取该
    login 的 token；不读环境里其他账号的 token；不调用 `gh auth switch`。
  - GitLab：复用现有 keychain 读取 + PRIVATE-TOKEN / OAuth password grant /
    Basic 回退；把 `list_gitlab_group` 也改为调用这份共用鉴权，避免两份逻辑
    漂移。会话内缓存最终成功的方式，401 时重新走一次换票，仍失败则报错。
  - 所有请求错误文案剥离已知 secret/token（沿用 `without_token` 思路），
    不打印请求头；错误分 401/403（Auth/RateLimit）、404（NotFound）、
    网络错误、协议解析错误。
  - 403（GitHub 限流）/429 限流：显示"API 限流，请稍后重试"；不自动重试循环。

### 3. 打开远端仓库的交互

- `repos_view::render_repo` 的返回值从 `Option<PathBuf>` 改为
  `Option<OpenRepo>`：
  ```rust
  enum OpenRepo {
      Local(PathBuf),
      Remote { account: String, provider: Provider, full_name: String },
  }
  ```
- 卡片点击行为：
  - 已 clone：保持打开本地（现有行为）。
  - 未 clone 且 provider 为 GitHub/GitLab：直接打开远端浏览。
  - 未 clone 且 Gitea：保持现有 clone 确认流程（或提示暂不支持远端浏览）。
  - 卡片上的克隆图标按钮与 clone 确认弹窗保留不变。
- 远端浏览时右侧顶部有一条轻量 header（复用现有面板上方空间）：
  显示仓库 `full_name`、provider 标识、"远程" 徽章、默认分支名；
  本地仓库不显示。远端模式：
  - 不显示文件 git 状态染色（`git_status` 为空）。
  - 文件树右键菜单隐藏"新建文件 / 在访达中显示 / 在终端打开"等本地操作。
  - 不显示本地路径 footer。
- `FilesView::open_remote` 状态切换与 `open(local)` 一样清空当前树/标签/
  搜索/历史；新开远端会话后台加载树，树到达后自动打开顶层 README。

### 4. 后台会话与状态机

- 每个打开的远端仓库创建一个后台 worker 线程（一个请求队列）：
  - 由 `GitwhoApp` 在打开时把配置路径/账号/仓库信息交给 `FilesView`，
    worker 自己加载配置找 `Account`、取 token、持有 provider client；
    网络请求永不进入 `ui`。
  - 请求：`LoadTree`、`LoadFile { path }`、`Search { query }`、
    `LoadCommits`、`LoadCommitDetail { sha }`。
  - 事件通过 mpsc 发回并 `Waker::wake()`；`GitwhoApp::update` 每帧调用
    `files.poll_remote()` 应用结果；每个请求带递增 generation，
    切换仓库或切换查询后旧响应丢弃。
  - 切换仓库时 drop 旧会话/通道，worker 退出；不写磁盘缓存。
- 远端状态只保存在内存：树条目、打开文件内容、搜索结果、历史列表与
  已加载的 commit detail。再次打开同一远端仓库重新拉取树（不保留陈旧内容）。
- 错误/加载态：
  - 文件树加载中显示"加载中…"；失败在面板内显示错误原因（含 provider
    响应摘要，脱敏）。
  - 打开文件后标签立即出现，内容区显示"加载中…"，到达后渲染；失败显示错误。
  - 搜索：本地仍随输入即时搜索；远端在按回车/点击搜索按钮时发起（避免每个
    按键打一次搜索 API，也符合 GitHub search 限流），显示"搜索中…"、
    结果列表、错误/不支持提示。
  - 树被截断时在文件树顶部显示"仓库过大，文件树仅显示前 N 项"。

### 5. FilesView 抽象与相对路径

为同时支持本地与远端，把文件键从 `PathBuf` 统一为**仓库相对路径**
（`String`，`/` 分隔，根为空串）：

- `files::Entry.path`、`files::Row`、搜索命中、折叠键 `(path, line)`、
  `OpenTab.path`、`GitStatus` 查找键都改相对路径；
- 本地数据访问封装成 `LocalRepo`（持有根目录，内部 `root.join(rel)`
  调现有 `files::*` / git 命令）；远端为 `RemoteRepoView`（持有后台会话与
  缓存状态）。`FilesView` 只面向一个内部 `RepoData` 枚举（Local/Remote），
  渲染函数按 `view.repo_data` 选择内容/树/搜索/历史；不复制渲染代码。
- 本地行为与现有测试保持：打开本地仍同步读目录、README、状态；提交历史
  仍同步 git；现有 671 测试全部回归。
- 远端文件预览：
  - 树条目来自 `RemoteTree`（文件/目录按路径前缀展开），目录展开集合
    使用相对路径；大目录/虚拟列表沿用 `ui.list`。
  - 文件 tab 内容类型统一为 `FileContent`；高亮/小地图/折叠/搜索高亮/
    跨行选中完全复用现有渲染路径。
  - Markdown 相对图片：远端模式不读磁盘，仍按现有"远程图片显示链接"
    处理（`render_image` 传 `None` 作为本地根）。

### 6. 搜索交互

- 本地搜索保持原有即时搜索；远端搜索提交后：
  - 查询为空清空结果；
  - 结果行显示相对路径 + 片段（截断到一行）；若 `line` 存在（GitLab
    `startline`）显示行号；点击结果打开对应文件标签，并把查询词传入
    文件内查找高亮；若服务端未给行号（GitHub），文件加载后在已加载内容里
    定位首个匹配并滚动到该行（写回现有 `pending_scroll` 机制）。
  - 结果超过上限显示"仅显示前 100 条结果"（R8）。
  - 搜索错误/不支持显示明确提示（含 GitLab 服务器不支持 blob 搜索的情况），
    不显示空结果冒充"没有匹配"。
- 远端搜索状态（query/结果/错误/加载）按仓库会话保存；切换仓库/重新搜索
  时重置；旧请求 generation 丢弃。

### 7. 提交历史

- 现有历史面板（FilesView 内）扩展为数据源无关：
  - 本地：`history::log` / `file_diff` 同步加载，行为不变。
  - 远端：首次切到 History 面板时后台请求 `LoadCommits`（60 条），显示
    加载/错误；提交行展示短 sha、作者、日期、标题；GitLab 直接显示
    `stats` 的 `+N -M`，GitHub 在详情加载前不显示（或显示"—"）。
  - 点击提交：后台请求 `LoadCommitDetail`；期间右侧显示"加载中…"；
    到达后文件列表与 diff 就绪，若选中旧提交/已切换仓库则丢弃过期响应。
    选中文件显示已有 `history::parse_diff` + split diff 渲染（复用）；无
    patch / too_large 显示提示行。
  - 详情缓存于当前远端会话（按 sha）。
  - 提交文件数上限 300 时显示截断提示。
- 历史面板不改成本地 git 依赖；远端 API 返回的 patch 与本地 unified
  diff 走同一 `parse_diff` 解析，保证左右分栏一致。

### 8. 错误与边界（R8）

- 远端打开失败：仓库元数据/树请求失败 → 面板内显示错误（网络、401、403
  限流、404 无权限/不存在、解析失败、元数据缺少默认分支时不猜
  `main`/`master` 而报错），不显示空树。
- 文件树截断：GitHub `truncated: true` 或 GitLab 翻页超上限 →
  顶部明确提示，仅展示已取条目。
- 文件过大/二进制：超过 1MB 截断并标记（与本地一致）；NUL → Binary。
- 搜索：不支持 / 限流 / 空查询 / 结果超限分别有明确文案。
- 历史：空仓库、无默认分支、commit 无 patch、文件数超限均有诚实提示。
- 账号配置缺失或 token 失效：提示账号错误，不借用其他账号 token。

### 9. 测试策略（全部离屏、无真实网络）

- `remote_repo` 纯解析/后端测试（注入 fake HTTP transport）：
  - GitHub/GitLab metadata 默认分支与 GitLab project id 解析；
  - GitHub 递归树（含 truncated）、GitLab 分页树（含翻页上限）；
  - GitHub raw 文件 / GitLab raw 文件（含 URL 编码路径、截断、二进制）；
  - GitHub/GitLab 搜索响应、空结果、超过上限、GitLab unsupported 错误；
  - 提交列表 stats/无 stats、commit detail 文件与 patch、too_large/无 patch；
  - 401/403 限流/404/网络/坏 JSON 的错误分类与 token 脱敏。
- UI 离屏测试：
  - 未 clone GitHub/GitLab 卡片点击返回 `OpenRepo::Remote`，本地/Gitea
    行为不变；克隆按钮仍可触发 clone 确认；
  - 远端会话状态（树加载中/错误/截断、README 自动打开、文件加载中/错误、
    tab 切换与折叠）；
  - 远端搜索提交触发、结果渲染、点击打开文件并定位/高亮、错误/截断；
  - 远端历史列表、点击提交加载详情、文件选择 diff、加载失败/过期响应丢弃；
  - 远端模式隐藏新建/访达等本地菜单项，header 显示远程与分支；
  - 既有本地浏览/搜索/历史/缓存测试全部回归。
- 实机 smoke（实现完成后手动）：GitHub 公开/私有仓库与公司 GitLab
  （16.8.1，已验证 blob 搜索可用）分别打开未 clone 仓库，验证树/README/
  文件/搜索/历史；确认未产生 clone 目录或 git 对象；token 不出现在输出。

## 实现切片（获批后写计划）

1. `remote_auth.rs` + GitLab 鉴权重构 + `remote_repo.rs` GitHub/GitLab 后端、
   fake HTTP 测试、URL/错误/脱敏。
2. FilesView 相对路径与 Local/Remote 数据源抽象；远端 worker/会话状态机、
   树/README/文件预览、卡片打开逻辑与远端 header；本地回归。
3. 远端搜索 UI 与结果跳转。
4. 远端提交历史列表、详情、diff 与懒加载状态。
5. i18n/文案、边界与截断、完整测试、实机 smoke、版本/changelog。

## 主要风险

- GitHub 代码搜索对索引/限流敏感（私有仓库或超大仓库可能 403/422）：
  失败必须显示原因，不冒充无结果；GitLab 服务器不支持 blob 搜索时同样
  如实提示（公司 GitLab 16.8.1 已验证可用）。
- GitHub 树/commit detail 有服务端截断上限（10 万/7MB 树、300 文件、
  patch 缺失）；按 R8 明示截断。
- FilesView 改动面较大（到处是 PathBuf 键），实施时先完成本地/远端共用
  抽象并用现有 671 测试兜底。
