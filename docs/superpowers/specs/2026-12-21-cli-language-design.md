# CLI 中英文输出 + 设置入口

日期：2026-12-21
状态：待批准

## 意图与为什么

CLI（`kova`/`kv`/`gitwho`）目前所有输出固定为英文，而 GUI 已有三语支持。用户希望
CLI 的可见输出也支持中英文，并可通过 GUI 设置页或 CLI 命令切换。

范围界定（依据现有代码事实）：

- CLI 的全部用户可见文本分布在：`src/main.rs`（clap 的 help/示例 + ~90 处
  println/eprintln）、lib 中的错误与诊断文案（`src/config.rs`、`src/doctor.rs`、
  `src/publish.rs`、`src/repos.rs`、`src/sources.rs`、`src/sync.rs` 等 ~250 处）。
- GUI 的 `gitwho-gui/src/i18n.rs` 已有 En/ZhCn/ZhTw 查表 + `Lang` + `gui.toml`
  持久化，但其翻译表里都是 GUI 文案，CLI 文案几乎不重合，不能直接复用。

## 目标

1. CLI 输出支持 English / 简体中文（v1），繁體中文后续按需加（表结构预留）。
2. 三个入口设置语言：
   - `kova config lang en|zh-CN|zh-TW|system`（写入 CLI 配置）
   - GUI 设置页「通用 › CLI 输出语言」下拉（同一存储）
   - 环境变量 `KOVA_LANG`（临时覆盖，最高优先级，便于测试/一次性使用）
3. 未设置时：跟随系统 locale（zh* → 简中，其余英文），与 GUI 的
   `effective_language` 行为一致。
4. clap 的 `--help`/示例文案也跟随语言（clap 支持 builder API 设置
   `help`/`long_help` 文本，derive 的静态文本需改为在 `Cli::command()` 构建
   时注入双语常量）。

## 非目标

- 不翻译 git/gh/tea 自身的输出（那是子进程的输出，原样透传）。
- 不翻译 `sync` 写入 gitconfig 的注释（生成文件保持英文，避免不同语言生成的
  文件内容不一致；`sync` 的 stdout 输出翻译）。
- 不提供 `--lang` 全局 flag（环境变量 + 持久设置已覆盖场景，避免每次命令都
  带参数）。
- v1 不做翻译的 `_zh_TW` 全量条目（表结构支持，文案先留 En/ZhCn）。

## 反目标

- 语言设置写入 `accounts.toml`（那是账号声明文件，与语言无关）。
- 翻译后出现 key 冲突/漏译时静默显示空串（缺表回退英文原文，与 GUI i18n
  策略一致）。
- 因为翻译拖慢热路径（R15）：查表是静态 `match`，零分配；语言在进程启动时
  读一次。

## 存储设计

- CLI 语言保存在 `~/.config/gitwho/gui.toml` 的 `[cli]` 段：
  ```toml
  [cli]
  language = "zh-CN"   # 或 "en" / "zh-TW" / "system"
  ```
  选择 `gui.toml` 而非新文件：GUI 和 CLI 共享同一份「kova 自身设置」文件，
  GUI 设置页直接读写该字段，两入口天然同步，不需要迁移逻辑。
- 解析优先级：`KOVA_LANG` 环境变量 > `gui.toml [cli].language` > 系统locale。
- `gui.toml` 解析用 toml_edit（GUI settings.rs 已依赖），字段级容错，坏值
  回退"跟随系统"。
- GUI 设置页：`crate::settings::Settings` 增加 `cli_language: Option<Lang>`
  字段（复用 `Lang::from_code`/`code()`），通用页加一行下拉
  （跟随系统/English/简体中文/繁體中文），保存走现有原子写。

## CLI 实现

新模块 `src/cli_i18n.rs`（lib 侧，供 main.rs 和 lib 错误层共用）：

```rust
pub enum CliLang { En, ZhCn, ZhTw }
impl CliLang { from_code / code / detect_from_env_or_file / from_locales }
static CURRENT: AtomicU8
pub fn set(lang); pub fn current() -> CliLang;
pub fn t(en: &'static str, zh: &'static str) -> &'static str;   // 查表
pub fn tf(en: &'static str, zh: &'static str, args: &[&dyn Display]) -> String; // 带占位
```

- 与 GUI 的 `i18n.rs` 分开两套表：GUI 表是中文为 key（历史原因），CLI 表用
  `(en, zh)` 成对常量，避免把 250 条 CLI 文案塞进 GUI 查表里互相污染。两处
  `Lang` 枚举语义一致但独立（GUI 依赖 cpui，lib 不能依赖 GUI crate）。
- `main()` 第一步调用 `cli_i18n::init()`（读 env + gui.toml + locale），之后
  所有输出点把字符串字面量换成 `t!("...", "...")`。
- clap 双语：`EXEC_EXAMPLES`/`PUBLISH_EXAMPLES` 与每个子命令的 doc 注释改为
  双语常量；由于 derive 的静态 doc 不便运行时切换，改用 `clap::Command`
  builder 风格在 `Cli::command()` 里按当前语言注入（或者：derive 保留英文，
  运行时对 `Command::mut_args` 替换 help 文本——两方案在实现时择一，倾向
  builder 注入，更直接）。
- lib 错误层（thiserror 的 `#[error("...")]`）：thiserror 的 Display 格式是
  编译期生成的英文。不改 thiserror 结构，而是在**每个错误到达用户的那两处
  边界**（`main.rs` 的 `eprintln!("kova: {message}")` 和 doctor 的
  `finding.message` 打印点）做翻译不可行——文本已拼好。因此方案：错误文案的
  枚举改带双语变体代价过大；v1 只翻译 main.rs 的所有 println/eprintln 与
  clap 帮助，lib 错误信息维持英文（在文档中如实说明：错误详情为英文，主要
  输出为双语）。v2 再评估把高频错误（config 解析类）改为双语 `Display`。
  （这是规模决策：250 处 lib 文案全双语是大改动，先交付 90% 可见面。）

## 测试

- `src/cli_i18n.rs` 单测：locale 检测、优先级（env > file > locale）、`t` 回退
  行为、`tf` 占位。
- `tests/cli.rs`：`KOVA_LANG=zh-CN kova --help` 输出含中文帮助；`kova config
  lang zh-CN` 写入 gui.toml 后 `kova accounts` 表头为中文；`KOVA_LANG=en`
  覆盖回英文。
- GUI 离屏测试：设置页出现「CLI 输出语言」行；选择保存后 gui.toml 含
  `language = "zh-CN"`；`Settings::load` 回读。
- 既有 719 测试全绿（英文默认路径不变）。

## 风险

- clap derive → builder 的迁移可能触及全部子命令定义，改动面中等；用
  `Command::mut_args`/手动构建两步走，先翻译 subcommand help 和示例块。
- 两个 `Lang` 枚举并存有轻微概念重复；lib 不依赖 GUI crate，这是解耦的代价，
  文档里写明。
