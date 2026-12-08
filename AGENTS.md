# gitwho agent notes

先读 [CLAUDE.md](CLAUDE.md)（含领域模型、R1–R15 原则索引）和 [docs/DESIGN.md](docs/DESIGN.md)；本文件只补充/压缩其中最容易被忽略的点。以下分析均以中文记录。

## 本质

Rust CLI + lib 双目标（`src/main.rs` / `src/lib.rs`），无 workspace。作用：按仓库 remote URL 自动选 git 身份，并按仓库注入对应 CLI（gh/tea/glab/az）凭据。核心数据文件在 `~/.config/gitwho/accounts.toml`，**仓库里只允许 `example.com`/`acme-*` 占位符，绝不出现真实账号、邮箱、token 值**（只打印指纹/前缀）。

## 硬性规则（不读 DESIGN.md 会踩的坑）

- **R8 错-而-静比崩更糟**：任何"能跑但结果错"的 fallback 都是 bug。`Resolved` 必须带 `reason`，`Unmatched` 与 `Default` 是不同状态。
- **R7**：ssh remote 不需要 token，别给 ssh 账号"发明"凭据。
- **R9**：禁止全局切换活动账号（类似 `gh auth switch`），只能 per-invocation。
- **R10**：secrets 不进 repo、不存盘，token 按需从 `gh`/`tea` 读取；错误信息不得回显 token 值。
- **R15**：解析在热路径上，自身开销控制在毫秒级。

## 命令

```sh
cargo test                                  # 280 通过
cargo clippy --all-targets -- -D warnings   # CI 用 RUSTFLAGS=-D warnings
cargo fmt --check
gitwho doctor                               # 只读集成检查，问题则非零退出
```

跑单个测试文件：`cargo test --test resolve`（`tests/` 下按模块分文件，多数 shell 出真实 git，需 git ≥ 2.36）。

## GUI（`gitwho-gui`）

- 启动：`cargo run -p gitwho-gui`。三个面板 Accounts / Resolve / Doctor，Doctor 只读（`run doctor` 仅描述，不修改；R12）。
- 首次编译 gpui 需要完整 Xcode 的 Metal toolchain（缺 `metal` 会构建失败）；`xcode-select -p` 须指向完整 Xcode 而非 CLT。
- 测试全部离屏：纯函数单测 + `#[gpui::test]`，不开窗口；`cargo test -p gitwho-gui`。

## 验证已完成前

- `gitwho doctor` 输出安全可粘贴（不含 secret）。
- 本地构建可能是 `-dev+<commit>` 版本，只有 tag push 产物才是纯版本号——`--version` 是故意的。

## `cargo build` 静默陈旧陷阱（发生过两次）

`cargo package`/`cargo publish --dry-run` 会污染共享 target 目录的指纹，之后 `cargo build` 0.07s "Finished" 却给出旧二进制；`cargo test` 是新代码而 `doctor`/`whoami` 跑的是旧的。修复：`cargo clean -p gitwho`；检查 `stat -f "%Sm" target/debug/gitwho`。也不要用同一 `CARGO_TARGET_DIR` 编译本包的第二份源码副本。

## 平台覆盖（不要夸大）

- macOS：日常在用。Linux（Debian/aarch64）：全套测试 + init 流程已验证（rust:1.88 容器）。
- **Windows 从未运行过**：只有纯函数单测。机制是**参数而非 `cfg!`**——`paths::Layout`、`shim::ShimTarget` 是参数，`HOST` 只作入口默认值。`cfg!(windows)` 分支测试够不到，不要写成"已验证"。

## VCS：jj（colocated）

- 用 `jj st` / `jj describe -m` / `jj new` / `jj log` / `jj diff`，不要 `git commit`。
- `git ls-files` 会撒谎（index 反映上次导出）；问"实际跟踪什么"用 `jj file list`；untrack 前文件必须先被 ignore。
- bookmark 不会自动移动：`jj bookmark set main -r @-` 后 `jj git push`。

## 发布（顺序不可乱）

1. 改 `Cargo.toml` version → commit。
2. `cargo test` → `clippy` → `fmt --check` → `dist plan` → `dist generate --check` → **`dist build --artifacts=local --target=<host triple>`**（`dist plan` 不编译，0.1.0 曾因此全挂）→ `cargo publish --dry-run`。
3. `cargo publish` 在前（不可逆，crates.io 无法替换版本）。
4. 打 tag `vX.Y.Z`（必须与 publish 的 commit 一致）→ push 分支+tag 触发 release。
- `release.yml` 由 `dist` 生成，**禁止手改**；改 `dist-workspace.toml` 后 `dist generate`。
- `[profile.dist]` 在 Cargo.toml 里是必需的，本地所有常规检查都发现不了它缺失。
- `[package.metadata.binstall]` 是必需的，否则 `cargo binstall` 静默全量源码构建。
- `Cargo.toml` exclude 里不能加 `docs/accounts.toml.example`——`init::TEMPLATE` 是 `include_str!`，排除会直接编译失败。

## 其他

- 任务追踪用 `dex`/`dex-plan` skill，默认创建，无需被要求；`.dex/` 已 gitignore。
- 多步改动前建议 `qgis_create_checkpoint` 不适用（那是别的工具）——此处等价物是 git/jj 本身，直接用。
- CI 只跑 ubuntu + macos-14，`site/`（gitwho.cc 网站）变更被 paths-ignore 排除，不触发 Rust 矩阵。
