<!-- sparkle-sign-warning:
IMPORTANT: This file was signed by Sparkle. Any modifications to this file requires updating signatures in appcasts that reference this file! This will involve re-running generate_appcast or sign_update.
-->
### 中文
- `kova doctor` 的检查结果全面双语：等级（正常/警告/失败）、检查项（权限/凭据/配置/环境/git 接线/身份/遗留文件）与每条结论正文均随 CLI 语言输出。
- 帮助文本补全：所有子命令的长说明、参数帮助、exec/publish 示例块、-h/-V 文案与 `config lang` 报错均双语；修复了因构建顺序导致 `accounts --quiet` 被误解析为帮助请求的回归。

### English
- `kova doctor` findings are fully bilingual: the level (正常/警告/失败), the check name (权限/凭据/…), and every message body follow the CLI language.
- Help coverage completed: every subcommand's long help, argument help, the exec/publish example blocks, the -h/-V wording and the `config lang` error are bilingual; fixed a regression where `accounts --quiet` parsed as a help request due to command build ordering.
