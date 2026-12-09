# gitwho GUI 重设计：CPUI 路线

日期：2026-12-09
状态：已批准（用户确认按原型实现，第一版只做 macOS）
取代：`2026-12-08-gpui-gui-design.md`（GPUI + gpuikit 方案的实现保留在 git 历史里，但界面层要重做）

原型（HTML，已获用户确认）：`http://127.0.0.1:3425/a/nnqgi6unjqkzehgi6oeanmq7yu/`

## 界面语言

**中文**（用户明确要求）。与 CLI 的英文输出不同 —— GUI 是给人看的中文界面，CLI 保持英文以便脚本和文档一致。代码里的标识符仍是英文。

## 为什么换

用户对现有 GPUI + gpuikit 实现不满意，两点：

1. **体积**：release 版 `gitwho-gui` 12MB（GPUI 的 Metal 渲染器 + 字体排版 + 图像解码全静态链进去）。
2. **界面样式**：gpuikit 的组件观感不达标。

同时用户明确排除汇编（不现实）、评估过 Go + Viva（1.6MB，但要重写领域逻辑或加 JSON 桥、双语言）。

**CPUI**（`cpui` 0.1.4/0.2.0，DEEIX-AI，Apache-2.0）同时解决两点：

| | 体积 | 界面 | 领域逻辑 | 语言 |
|---|---|---|---|---|
| GPUI + gpuikit（现状） | 12MB | 不满意 | 不动 | Rust |
| **CPUI** | **2MB** | 自有组件体系，可主题化 | **不动** | **Rust** |
| Viva (Go) | 1.6MB | 原生 macOS | 重写或 JSON 桥 | Go（换语言） |

CPUI 纯 CPU 渲染、无 GPU context；`hello` 示例构建出 2MB 可执行文件，macOS 上 100ms 内开窗；闲置 800×600 窗口占 27MB 内存；macOS 13+ / Windows 10+ / Linux glibc 2.28+ 均已验证。

## 决策与取舍

- **换框架，不换语言，不重写领域逻辑。** `gitwho` crate（5332 行 + 280 测试）一行不动；`gitwho-gui` 保留"纯逻辑层 + 视图层"的分离，`config_edit`（toml_edit 注释保留、冲突检测、原子写）一行不动。
- **保留已验证的 GUI 领域逻辑。** 上一个 GPUI 实现里这些成果是**框架无关的**，换框架后照搬：
  - `config_edit.rs`：decor 保留的字段编辑、absent vs empty 区分、原子写、冲突检测
  - `accounts_panel.rs` 的 `load_accounts` / `save_accounts` / `AccountRow`（`Option<Vec<String>>` 语义）
  - `resolve_panel.rs` 的 `ResolveOutcome` 四态与 `status_color` 互异性
  - `doctor_panel.rs` 的 `DoctorState` 与 level 分色
  这些是**状态函数**，不依赖任何 UI 框架，直接复用。
- **immediate-mode 是范式转换，不是改 API。** CPUI 每帧声明界面（`App::ui`），GPUI 是 retained-mode（Entity）。AccountsPanel 的"选中项 + 表单 + dirty 标志"要改成"每帧从状态算出该显示什么"。这是本次最大的工作量，也是最大的风险点。
- **不追求 Windows/Linux GUI。** 与现状一致：macOS 优先，其余平台不承诺。

## 风险

**CPUI 是 0.1.x/0.2.0。** 仓库 2026-11 建仓，4 个贡献者、40 个 commit，README 自述 "CPUI 0.1 is the first release series"。API 会变。

对策：**spike 先行**（Task 1）——先把一个窗口、三个面板的骨架、表单控件、离屏测试跑通并钉住 API 用法，再写业务。若 API 在此期间变了，改的是 spike 那几百行，不是全部。

## 平台范围

**第一版只做 macOS**（用户明确要求，不做跨平台）。CPUI 本身支持 macOS 13+ / Windows 10+ / Linux glibc 2.28+，但不承诺、不验证、不在 CI 里测后两者。CI 的 GUI job 只跑 macos-14。

## 界面设计

**语言：中文。**

### 整体

单窗口，1040×680（可调整）。深浅两套主题，跟随系统。

```
┌────────────────────────────────────────────────────────────────────┐
│  ⌘ gitwho          [ ● Resolved ]  [ ● Unmatched ]  [ ● Default ]  │  ← 状态徽标（右）
├──────────────┬─────────────────────────────────────────────────────┤
│              │  ┌───────────────────────────────────────────────┐  │
│  ACCOUNTS    │  │  Personal                              github   │  │
│  ─────────   │  │  ┌─────────────────────────────────────────┐  │  │
│  ● Personal  │  │  │ Name      Personal                      │  │  │
│    Work      │  │  │ Provider  github                        │  │  │
│    SelfHost  │  │  │ Login     acme-user                     │  │  │
│              │  │  │ Email     acme@example.com              │  │  │
│  RESOLVE     │  │  │ SSH key   ~/.ssh/id_ed25519             │  │  │
│  DOCTOR      │  │  │ git name  —                             │  │  │  │
│              │  │  ├─────────────────────────────────────────┤  │  │
│              │  │  │ Match globs                             │  │  │
│              │  │  │ ┌─────────────────────────────────────┐  │  │  │
│              │  │  │ │ example.com/acme/**                │  │  │  │
│              │  │  │ │ example.com/acme-labs/**            │  │  │  │
│              │  │  │ └─────────────────────────────────────┘  │  │  │
│              │  │  │ Path prefixes                          │  │  │
│              │  │  │ ┌─────────────────────────────────────┐  │  │  │
│              │  │  │ │ ~/src/personal/                     │  │  │  │
│              │  │  │ └─────────────────────────────────────┘  │  │  │
│              │  │  └─────────────────────────────────────────┘  │  │
│              │  │  [ Save ]  [ Revert ]      ● Unsaved changes │  │
│              │  └───────────────────────────────────────────────┘  │
└──────────────┴─────────────────────────────────────────────────────┘
```

### 左侧导航（140px）

垂直列表：标题 `gitwho`（小号、弱化），下面三项 Accounts / Resolve / Doctor。

- 选中项：左侧 2px 强调色竖条 + 文字变亮 + 浅色底
- 未选中：文字弱化，无底色
- 悬停：浅色底
- **图标**：Accounts 用 person 图标、Resolve 用 target/compass、Doctor 用 stethoscope 或 pulse（CPUI 有 `cpui-icons` 图标集，无依赖）

### Accounts 面板

**左列（账号列表，280px）**：每行一个账号，两行文字：

```
● Personal              ← 左侧 3px 圆点 = provider 颜色
  github · acme-user
```

- 圆点颜色按 provider：github 紫、gitea 绿、未知灰
- 选中行：浅色底 + 强调色左边框
- 顶部有计数：`3 accounts`

**右列（编辑表单）**：

- 字段用两列网格：标签右对齐固定宽（110px），控件占满剩余宽度
- 标签用次要色（弱化），值用主色
- Provider 用下拉（Combobox），只有 `github` / `gitea` 两个合法值 —— **比现在的自由文本框强**，因为 `Config::parse` 会拒绝非法 provider，而 GUI 不该让用户先输错再报错
- URL 字段仅在 provider = gitea 时显示
- SSH key / git name 可为空，空时不写进文件
- Match globs / Path prefixes 用多行文本框，一行一条
- **glob 即时校验**：用 `globset` 在输入时校验，非法 pattern 在字段下方红字标出（`Config::parse` 不校验 glob，只在 resolve 时才炸 —— GUI 应该提前说）
- 底部按钮行：Save（主按钮）、Revert（次要按钮，仅 dirty 时可用）
- 右上角状态：`● Unsaved changes`（强调色）/ 保存成功后短暂显示 `Saved`（绿）

**保存冲突**：右下角弹出 alert 条，说明"文件在磁盘上已改变"，提供 Reload 按钮 —— 不静默覆盖，也不清空表单。

### Resolve 面板

上半：路径输入框 + Resolve 按钮。默认填当前仓库路径。

下半：结果卡片。

```
┌────────────────────────────────────────────┐
│ ● Resolved                                 │
│ Account   Personal                         │
│ Reason    matched by remote URL            │
│                                            │
│ Remotes                                   │
│   origin  https://example.com/acme/app.git │
└────────────────────────────────────────────┘
```

**四种状态必须视觉可区分**（R8，本仓库头号禁忌）：

| 状态 | 圆点/边框色 | 标题色 |
|---|---|---|
| Resolved | 绿 | 绿 |
| Unmatched | 橙（警示） | 橙 |
| Default | 蓝 | 蓝 |
| Error | 红 | 红 |

**Unmatched 和 Default 的文案必须不同**，且说清区别：

- Unmatched：`This repository matched no account. The default account will be used, but the credential helper will refuse.` —— 强调"用了默认，但会拒绝"
- Default：`Nothing identified this repository. The default account is used as a last resort.` —— 强调"没有依据，只是兜底"

这是现有实现里已经做对的部分，重写时保留并强化。

### Doctor 面板

顶部状态条：

- 全绿：`● All checks passed`（绿）
- 有 Warn：`● 2 warnings`（黄）
- 有 Problem：`● 1 problem`（红，条本身带浅红底）

下面按 Level 分三组：Problem / Warn / Ok。每组一条 finding：

```
● Problem
  credential.helper
    git resolves no helper for https://github.com
```

- 每组可折叠（默认 Problem 和 Warn 展开，Ok 折叠）
- Ok 组默认折叠，避免噪声

### 排版与色彩

- 字号：标题 15px / 正文 13px / 次要 12px / 徽标 11px
- 间距基数 4px：字段间 12px，组间 20px，面板边距 20px
- 圆角：输入框 6px / 按钮 6px / 卡片 8px
- 强调色跟随系统（macOS 蓝），但 Resolved/Unmatched/Default/Error 四色是**语义色**，不随主题变
- 暗色模式：跟系统。背景用 CPUI 主题默认，语义色在暗色下取更亮的变体

## 组件映射（CPUI 0.2.0，签名已从源码核实）

CPUI 是 **immediate-mode**：`App::ui(&mut self, ui: &mut Ui)` 每帧声明界面，控件**返回结果**而不是回调 —— `if ui.button("确定").clicked() { … }`。这与 GPUI 的 `on_click(cx.listener(...))` 完全不同，是本次最大的范式差异。

已核实的 API（读 `~/.cargo/registry/src/*/cpui-0.2.0/src/`）：

| 需要 | CPUI | 签名 |
|---|---|---|
| 容器 | `Ui::container` | `pub fn container(&mut self, style: Style) -> Container<'_, 'a>` |
| 按钮 | `Ui::button` | `pub fn button(&mut self, text: impl Display) -> Element<'_, 'a, Button>` |
| 文本 | `Ui::text` / `Ui::heading` | `pub fn text(&mut self, text: impl Display) -> Element<'_, 'a, Text>` |
| 单行输入 | `Ui::text_input` | `pub fn text_input<'u>(&'u mut self, value: &'u mut String) -> Element<'u, 'a, TextInput<'u>>` |
| 多行输入 | `TextInput::multiline` | `pub fn multiline(self, rows: u32) -> Self` |
| 占位符 | `TextInput::placeholder` | `pub fn placeholder(mut self, text: impl Display) -> Self` |
| 虚拟列表 | `Ui::list` | `pub fn list(&mut self, count: usize) -> List<'_, 'a>` |
| 下拉 | `Ui::combobox` / `Ui::select` | `pub fn combobox<'u, V: PartialEq + Clone, T: Display>(...)` |
| 表单 | `Ui::form` / `Ui::field` | `pub fn field(&mut self, label: impl Display) -> Field<'_, 'a>` |
| 徽标 | `Ui::badge` | `pub fn badge(&mut self, text: impl Display) -> Element<'_, 'a, Badge>` |
| 提示条 | `Ui::alert` | `pub fn alert(&mut self, text: impl Display) -> Element<'_, 'a, Alert>` |
| 折叠 | `Ui::collapsible` / `Ui::accordion` | `pub fn collapsible(&mut self, title: impl Display) -> Collapsible<'_, 'a>` |
| 图标 | `Ui::icon` | `pub fn icon(&mut self, name: IconName) -> Element<'_, 'a, Icon>` |
| 画布 | `Ui::canvas` | `pub fn canvas(...)` |
| 分段控件 | `Ui::segmented` | `pub fn segmented<'u, V: PartialEq>(&'u mut self, value: &'u mut V) -> Segmented<'u, 'a, V>` |
| 样式 | `Style::row()` / `Style::column()` + `.p() .gap() .bg() .rounded()` | |

交互查询在 `Element` 上（不是回调）：`clicked()` / `pressed()` / `hovered()` / `changed()` / `submitted()` / `focused()`。

主题：`Theme::dark()` / `Theme::light()`，字段 `background` / `foreground` / `surface` / `muted` / `muted_foreground` / `border` / `accent` / `success` / `warning` / `danger` 等 —— **语义色直接取自主题**，不自己造色板。

具体控件参数以实现时的源码为准。

### 离屏测试

CPUI 自带 `Context` / `Offscreen` / `FrameOutput`：

```rust
let mut ctx = Context::new(Theme::light());
let mut target = Offscreen::new(800.0, 600.0, 1.0)?;
let output = ctx.frame(&mut target, &mut app);
assert!(output.drawn);
```

这是纯离屏的，不弹窗口、不需要显示器。

## 测试策略

**离屏，全部不弹窗口。** CPUI 提供 `Context` / `Input` / `FrameOutput` / `Offscreen` 这一层"drive frames in tests"。

- 状态函数测试（`load_accounts` / `save_accounts` / `resolve_dir` / `run_doctor`）—— 从 GPUI 版本**直接搬过来**，断言一字不改
- 渲染测试：CPUI 的 offscreen 驱动，断言"面板渲染不 panic" + "选中不同账号后渲染不同内容"
- 交互测试：模拟点击/输入，断言状态变化（选中项、dirty 标志、保存结果）
- **不写像素快照测试**（脆且无信息量）

## 任务分解

| # | 内容 | 交付物 |
|---|---|---|
| 1 | **Spike**：CPUI 窗口 + 离屏测试 + 三个面板空壳 | 证明 API 可用、可离屏测；钉住版本与用法 |
| 2 | 逻辑层迁移 | `config_edit` + 四个面板的纯状态函数（从 GPUI 版本搬） |
| 3 | Accounts 面板 | 列表 + 表单 + 校验 + 保存 + 冲突 |
| 4 | Resolve 面板 | 四态卡片 + 文案 |
| 5 | Doctor 面板 | 分组 + 折叠 + 状态条 |
| 6 | 收尾 | 体积实测、CI 调整、AGENTS.md 更新、删 GPUI 依赖 |

**Spike 是硬门**：Task 1 不过，后面全停。它要回答三件事：
1. CPUI 哪个版本能用（0.1.4 还是 0.2.0），API 长什么样
2. 离屏测试怎么驱动（`Offscreen` / `Context` / `FrameOutput`）
3. 三个面板所需的控件是否都存在（尤其：多行文本框、combobox、列表行内的图标）

## 非目标

- Windows/Linux GUI 验证
- 账号的增删（v1 仍只改现有条目）
- 全局切换活动账号（R9）
- 在 GUI 里显示任何 token 值（R10）
- Doctor 面板的任何修改能力（R12）
- 像素级快照测试
