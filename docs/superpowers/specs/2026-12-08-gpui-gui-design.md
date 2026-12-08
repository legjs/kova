# gitwho GUI（GPUI + gpuikit）设计

日期：2026-12-08
状态：已批准（含离屏测试与 toml_edit 注释保留两项用户裁决）

## 意图与原因

gitwho 目前只有 CLI。GUI 的价值在于把三件"手敲命令才能知道"的事变成可点开看的：

1. **账号管理**：`~/.config/gitwho/accounts.toml` 目前靠手写 TOML + chmod 0600；
   一个表单化的编辑器降低出错率（match/path glob、provider、login/url、sshKey）。
2. **解析调试**：`whoami` / `resolve` 的结果——`Resolved`（带 `reason`）、
   `Unmatched`、`Default`（R8：三者是不同状态）——选一个目录就实时可见，
   不用理解命令行输出。
3. **doctor 面板**：`doctor` 的 `Finding`（Ok/Warn/Problem）结构化展示，
   直观看到 credential helper 接线是否正确。

用户已选定：组件库用 **gpuikit**（iamnbutler，crates.io 0.9.x，依赖
`gpui-unofficial` 家族）；范围**三者都要**；结构**引入 workspace**。

## 目标 / 非目标 / 反目标

**目标**

- 新增 `gitwho-gui` 桌面应用（macOS 优先；Linux X11/Wayland 可编译即可，不承诺验证）。
- GUI 只读使用 gitwho 的 lib 能力（`Config::load`、`resolve_repo`、`doctor::run`）；
  编辑 accounts.toml 是唯一写路径，且只写这一个文件。
- 仓库内不含任何真实账号/token（沿用 acme-*/example.com 纪律）。

**非目标**

- 不做 Windows GUI（本仓库从未在 Windows 上运行过，不夸大）。
- 不把 GUI 纳入 dist 发布矩阵、crates.io 发布——它是本地工具。
- 不做全局"切换活动账号"（R9），GUI 里不存在这类按钮。
- 不在 GUI 中显示、存储或缓存任何 token 值（R10）；token 归属 gh/tea。

**反目标**

- GUI 自行实现一套解析/凭据逻辑（必须复用 lib，逻辑分叉就是 bug 温床）。
- 编辑保存时破坏文件权限（0600 是安全设计的一部分，见 init）。

## 方案取舍（已由用户裁决的部分标注）

1. **引入 workspace**（用户已选）：根 `Cargo.toml` 改为
   `[workspace] members = ["gitwho", "gitwho-gui"]`，`gitwho` 的包清单原样保留
   （version/profile.dist/binstall/exclude 不动）。影响与对策：
   - `dist-workspace.toml` 的 `members = ["cargo:."]` 不变——dist 只发布 `gitwho`；
     `dist plan/generate --check` 验证 dist 仍只看到 gitwho。
   - CI 的 `cargo test --locked` 会连 gitwho-gui 一起测；gpui 编译重，
     CI 耗时会上升。接受，必要时后续给 GUI 加 `--exclude` 拆分。
   - `cargo publish -p gitwho` 显式指定包。
2. **CLI 子进程方案**（否决）：零侵入，但解析结果/doctor 结构化数据要靠解析
   stdout，违背 R8 的"错而静"风险原则，且编辑配置无从复用。
3. **gpui-kit（Longbridge）**（用户已选否决）：组件多但绑定 `gpui-pre` 家族，
   与 gpuikit 不兼容，不能混用。

## 技术要点

### 依赖（gitwho-gui/Cargo.toml，版本以构建时最新稳定为准，全部 pin）

```toml
gpui         = { package = "gpui-unofficial", version = "<pin>" }
gpui_platform = { package = "gpui-platform-gpui-unofficial", version = "<pin>", features = ["font-kit"] }
gpuikit      = "<pin>"
gitwho       = { path = "../" }
```

- gpuikit 文档示例要求 app 与它**同版本**的 gpui-unofficial（README 写 1.14，
  crates.io 最新 1.30.2）。第一步先做一个最小 spike：照 gpuikit README 起
  空窗口跑通，确认它当前要求的 gpui-unofficial 具体版本，再定全部 pin。
  此 spike 是诊断步骤，产物不进仓库。
- **只保留一个 gpui 家族**（gpui-unofficial）；不得混入 gpui-pre/gpui 0.2.2。

### 应用结构（单窗口，左侧导航 + 右侧面板）

- `AccountsPanel`：读 `Config`，表格列出 accounts；选中后右侧表单编辑
  name/provider/login/url/email/sshKey/gitName/match/paths；
  defaults（account/gitName）单独一块。**保存走 toml_edit 结构化编辑**
  （用户已定）：只改表单对应的字段，文件里手写的注释、格式、字段顺序
  全部保留——serde 重新序列化会抹平这些，对会进 dotfiles 的文件是不可接受的
  数据丢失。GUI crate 引入 `toml_edit`；写前重新 `load` 磁盘最新内容做合并基线，
  若磁盘内容在 GUI 打开后被外部（手编/`gitwho init`）改动且与 GUI 所见不一致，
  保存前提示刷新而非静默覆盖。写回保持 0600 权限（非 unix 平台跳过检查）。
- `ResolvePanel`：目录选择（可手输路径）→ 调 `resolve::resolve_repo` →
  展示状态徽标（Resolved/Unmatched/Default/错误）+ account + reason 描述 +
  该目录 remotes 与 claimants，颜色区分三种状态（R8：不许把它们渲染得一样）。
- `DoctorPanel`：调 `doctor::run`，按 Level 分组渲染 Finding；
  有 Problem 时面板头部红条 + 非零退出概念映射为醒目状态。

### 边界与纪律映射

- 所有业务调用走 `gitwho` lib 公共 API；GUI crate 里不出现解析/凭据逻辑。
- 错误显示原样透传 lib 的错误信息（其中已保证不含 token 值）。
- 表单校验至少复用 `resolve::url_forms`/globset 的可解析性做"这个 glob 匹配吗"
  的即时反馈。
- UI 文案为英文（与 CLI 一致）；本设计文档与讨论用中文。

## 交给实现者的细节

- gpuikit 组件选型（Table/List/Input/Form 等以其实际 API 为准）、主题、字体。
- 窗口尺寸默认值、导航交互细节。
- 测试策略（用户已定：**离屏测试**）：用 gpui 自带的测试上下文
  （Zed 上游的 `TestAppContext` 一类机制，gpui-unofficial 从 Zed tag 发布，
  应当可用）在离屏环境渲染/驱动 UI 并断言状态，`cargo test` 全套不含任何
  需要真实窗口或显示器的用例。spike 第一步验证该机制在 gpui-unofficial +
  gpuikit 组合下确实可用；若不可用则回到这里重议测试策略。
  lib 层复用已有 280 测试；另加"编辑 → toml_edit 保存 → Config::parse
  往返一致 + 注释保留"的纯函数测试；render 不写快照测试。

### 其余 builder-check 裁决（实现者可直接照办）

- **schema 确认**：`match`/`paths` 是 per-account 的 glob 列表，`defaults`
  含 account/gitName——已对照 docs/accounts.toml.example 与 src/config.rs 确认。
- **MSRV**：CI 用 stable（ci.yml 即如此），gitwho 保持 rust-version 1.88；
  gitwho-gui 的 rust-version 按其依赖实际需要单独声明，若高于 1.88 互不影响。
- **打包形态**：第一版是 `cargo run`/终端启动的裸二进制；.app bundle（图标、
  Info.plist）非目标，留待以后。
- **发布**：gitwho-gui 不进 dist 矩阵、不发布 crates.io（dist 仍只看 gitwho）。
