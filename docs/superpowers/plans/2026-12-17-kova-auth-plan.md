# Kova 账号授权与 HTTP 凭据（第四轮）

目标：把「外部安装/登录 gh/tea、钥匙串里存 HTTP 密码」变成软件内可完成的操作，
同时不把密码/token 写进仓库或 accounts.toml（R10）。

## Task P1 凭据状态与钥匙串操作（`gitwho-gui/src/credentials.rs`）

- `CommandRun` trait（注入命令执行，测试用 FakeRun；生产 `ProcessRun` 给 PATH
  补 `~/.cargo/bin:/opt/homebrew/bin:/usr/local/bin`）。
- `check(provider, url, login, run) -> CredentialStatus`：
  - github：`gh auth token --user <login> --hostname github.com`（不打印 token）；
  - gitea：`tea login list -o json` 匹配 login/host；
  - gitlab：`security find-internet-<PASSWORD> -s host -a login`（只读属性，不带 -g/-w）；
  - 工具缺失/未登录/已授权分别给出清楚状态与原因。
- HTTP 钥匙串：`git credential-osxkeychain store/erase` 经 stdin 传递
  `protocol/host/username/<PASSWORD>`（密码不进 argv）；纯函数构造
  stdin 文本并测试；`CredentialAction::{Save,Clear}`。
- 单测：假 runner 覆盖三种 provider 的已授权/未登录/工具缺失，钥匙串 stdin 文本。

## Task P2 内嵌 CLI 授权会话（`auth_session.rs`）

- macOS PTY（`posix_openpt`/`grantpt`/`unlockpt`/`ptsname` + 从属端接
  stdin/stdout/stderr）启动 `gh auth login --web …` / `tea login add`。
- 后台线程读取输出，剥离 ANSI 控制序列写入共享输出缓冲；EOF 记录退出码；
  变化与结束时调用 `cpui::Waker::wake()`。
- `write_line(input)` 写 stdin；`kill()` 结束会话。
- 单测：`/bin/sh` 交互 `read` 后回显，验证输出/输入/结束/清洗 ANSI。

## Task P3 账号对话框「授权与凭据」UI + app 接线

- 账号对话框表单下加「授权与凭据」区：
  - 状态行（已授权/未授权/原因）+「重新检查」；
  - GitHub「登录 GitHub（gh）」、Gitea「登录 Gitea（tea）」按钮（拉起内嵌
    授权会话；对话框内浮层显示输出、输入框 +「发送」、关闭）；
  - GitLab / Gitea（有 url 时）HTTP 凭据表单：用户名、密码（掩码输入）、
    「保存到钥匙串」「清除钥匙串凭据」，结果提示；密码只在内存中，保存后清空。
- app.update 驱动：对话框产生 pending 请求 → `AuthSession::spawn`（带 waker）/
  刷新凭据状态 / 执行钥匙串动作；`ProcessRun` 在后台执行不阻塞帧循环（状态
  刷新与钥匙串操作放线程 + 通道，waker 唤醒）。
- 新增 i18n 条目（简/繁/英）。
- 离屏测试：假 runner 注入的凭据状态刷新、按钮产生 pending、钥匙串保存/清除、
  授权浮层渲染与关闭。

## Task P4 验证与收尾

- 全量 `cargo test --workspace`（离屏、nice -n 10、--test-threads=4）、clippy 0、fmt。
- 更新 ledger 与 README（账号授权与 HTTP 凭据说明）；构建 release，等用户「替换」。
