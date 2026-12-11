# gitwho GUI 视觉重设计：磷光琥珀 + 身份色环

日期：2026-12-11
状态：已批准（用户选定 A+B 杂交方向、全应用范围、系统字体）
取代：CPUI 默认主题（无独立视觉身份）

## 意图

当前界面是 CPUI 默认主题原样：白底、蓝 accent、灰侧栏、圆角卡片——
通用 SaaS 观感，没有一处视觉决策来自 gitwho 这个产品。重设计给出
一个认得出的身份，两个来源：

1. **磷光琥珀（方向 A）**：git 的血统是终端。暖黑底、琥珀 accent、
   等宽字提到身份层（hash/diff/泳道）。暗色为主场，亮色为白天用。
2. **身份色环（方向 B）**：gitwho 的本质是"一台机器、多个身份"。
   每个账号一个稳定颜色（名字哈希→精选暖色系），贯穿账号列表、
   仓库分组、表单。这是别的 git 工具抄不走的设备（他们没有多身份模型）。

## 令牌

### 色 · 暗色（主场）

| 令牌 | 值 | 用途 |
|---|---|---|
| background | `#161310` | 暖黑（不是冷黑） |
| surface | `#1e1a14` | 卡片/输入 |
| muted | `#282217` | hover/分组/侧栏 |
| border / border_strong | `#362e1f` / `#4d422c` | 分隔 |
| foreground | `#ece4d3` | 暖纸白正文 |
| muted_foreground | `#a2957d` | 次要文字 |
| accent | `#e6a23c` | 琥珀磷光：主按钮/选中/导航条/caret |
| accent_foreground | `#201a10` | 琥珀上的深字 |
| danger / success / warning | `#cf5140` / `#8fae74` / `#d97e3a` | 暖家族语义色 |
| selection | 琥珀 α0.18 | 选中行 |

### 色 · 亮色（白天）

| 令牌 | 值 |
|---|---|
| background / surface / muted | `#f6f2e8` / `#fffdf7` / `#ece5d4` |
| border / border_strong | `#ddd2ba` / `#c2b393` |
| foreground / muted_foreground | `#2b2416` / `#7a6f58` |
| accent（深琥珀棕）/ foreground | `#a06a14` / `#fff8ec` |
| danger / success / warning | `#b3402e` / `#5c7a44` / `#b06a28` |

亮色底子是暖纸白而非米黄奶油（避开 #F4F1EA 模板），accent 是深琥珀
棕而非陶土橘——同族但深一档，亮底上对比够。

### 色 · 泳道（历史图谱，双主题共用中明度）

`#e6a23c` 琥珀（主线）、`#8fae74` 鼠尾草、`#c96f4a` 陶砖、`#5e9a92`
青灰、`#c07a8c` 灰玫、`#8f7ab8` 灰紫、`#c9a227` 赭黄、`#7d94b8` 石青。
中明度设计，暗底亮底都可读；主线永远是琥珀。

### 色 · 身份（每账号一色，名字哈希→6 色循环）

`#4f948b` 青、`#8f7ab8` 紫、`#c07a8c` 玫、`#7da05f` 草绿、`#d07f2e`
橙、`#a05a78` 梅。刻意不含琥珀——琥珀是全局 accent，身份色要能和
它并排不打架。用于：账号列表圆点与选中条、仓库面板账号分组圆点。

### 字

- **界面**：系统默认栈（中文 PingFang 渲染最稳），`cjk_language = zh-CN`
- **等宽**：Menlo（系统自带，零体积成本），用于 hash、diff、泳道
  坐标——历史行的短 hash 补上 `.mono()`，这是磷光气质的主要载体

### 形

- 圆角收紧到 4px（仪器感，不是 SaaS 软圆角）
- 布局结构不动：四面板 + 历史下钻的信息架构是刚验证过的，这次只换皮肤层

## 原则

1. **一个记忆点**：琥珀磷光。其余全部克制——暖灰阶层、细边框、无装饰渐变。
2. **身份色是功能不是装饰**：颜色回答"这是哪个身份的仓库"，删掉任何不回答问题的颜色。
3. **R8 不退让**：语义色（成功/警告/危险）保持可辨识度优先于氛围统一。

## 实现面

- 新模块 `gitwho-gui/src/theme.rs`：`phosphor_light()` / `phosphor_dark()`
  / `fonts()` / `account_color(name)` / `LANE_PALETTE`
- `app.rs run()`：`Options::themes(...)` + `.mono_font(Menlo)` + cjk 语言
- `widgets.rs` / `accounts_view.rs`：账号圆点改 `account_color`（两处
  重复的 provider_color 收敛到一处，provider 仍以文字/徽章表达）
- `history_view.rs`：泳道 `PALETTE` 换磷光系；历史行短 hash 加 `.mono()`
- 快照测试扩展为双主题各渲染一遍，供人工目检
