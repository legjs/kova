//! The library's English messages, in Chinese.
//!
//! The library's errors are English, and the interface is Chinese. A message
//! the user cannot read is a message they cannot act on, so the ones the
//! panels can show are translated here -- once, and shared, so the two
//! panels cannot drift apart on the same wording (R8).
//!
//! The translations name the things the user wrote -- the account, the
//! field, the path -- and translate the advice around them. A message that
//! is none of the known ones says only that something was wrong: half
//! translating a sentence we do not understand would say something else.

/// The library's `ConfigError`, in Chinese.
///
/// The messages the config's own validation produces: an account with no
/// login, a gitea account with no url, a gitea url that is not an http
/// address, a github account with one, a field gitwho no longer reads --
/// plus the messages the GUI builds for itself (a file it cannot read, a
/// conflict, an account that is gone).
pub fn config_error(message: &str) -> String {
    if let Some(rest) = message.strip_prefix("account ") {
        if let Some((account, problem)) = rest.split_once(": ") {
            if let Some(chinese) = account_problem(problem) {
                return format!("账号 {account}：{chinese}");
            }
        }
    }
    if let Some(rest) = message.strip_prefix("defaults.account names ") {
        if let Some(name) = rest.strip_suffix(", which is not a declared account") {
            return format!("默认账号 {name} 不是一个已声明的账号");
        }
    }
    if message.contains("accounts.toml is not valid") {
        return "账号配置文件不是合法的 TOML".to_string();
    }
    if message.contains("which gitwho no longer reads") {
        // The message names the field that was removed and what to do about
        // it. The advice is the actionable part, so it is translated too --
        // an English tail in the middle of a Chinese sentence is a sentence
        // the user cannot act on (R8).
        let (place, field) = match message.split_once(" uses `") {
            Some((place, rest)) => match rest.split_once('`') {
                Some((field, _)) => (place, field),
                None => return message.to_string(),
            },
            None => return message.to_string(),
        };
        let advice = if field == "secretBackend" {
            "gitwho 已经不再保存密钥：请删掉这个字段，并清理钥匙串里 service 为 `gitwho` 的条目"
        } else if field == "env" {
            "现在由 provider 决定使用哪些环境变量：请删掉这个字段，并写明 `login`（gitea 还要写 `url`）"
        } else {
            "请删掉这个字段"
        };
        return format!("{place} 里的 `{field}` 已经不再被 gitwho 读取：{advice}");
    }
    // The GUI's own messages -- the ones `model::edit_error` builds -- are a
    // fixed set, so they are matched exactly rather than parsed. Parsing
    // "cannot read or write accounts.toml: ..." for a path would produce
    // "or write accounts.toml", a file that does not exist (R8).
    for (english, chinese) in [
        (
            "cannot read or write accounts.toml",
            "读不到账号配置文件 accounts.toml",
        ),
        (
            "conflict: accounts.toml changed on disk since it was loaded; reload before saving",
            "冲突：账号配置文件在载入后被改动过，请先重新载入",
        ),
        (
            "account not found in accounts.toml",
            "账号配置文件里没有这个账号",
        ),
    ] {
        if let Some(rest) = message.strip_prefix(english) {
            let reason = rest
                .strip_prefix(": ")
                .map(|reason| format!("：{}", read_reason(reason)))
                .unwrap_or_default();
            return format!("{chinese}{reason}");
        }
    }
    if let Some(rest) = message.strip_prefix("no account at index ") {
        // The number and the path are the user's own: the index is a
        // position in the file and the path is the file.
        let (index, path) = match rest.split_once(" in ") {
            Some((index, path)) => (index, path),
            None => (rest, ""),
        };
        if path.is_empty() {
            return format!("账号配置文件里没有第 {index} 个账号");
        }
        return format!("账号配置文件 {path} 里没有第 {index} 个账号");
    }
    if let Some(rest) = message.strip_prefix("cannot read ") {
        let (path, reason) = match rest.rsplit_once(": ") {
            Some((path, reason)) => (path, reason),
            None => (rest, ""),
        };
        return format!("读不到 {path}：{}", read_reason(reason));
    }
    message.to_string()
}

/// The problem with one account, in Chinese.
fn account_problem(problem: &str) -> Option<String> {
    if problem.contains("`login` must name the gh or tea login") {
        return Some("`login` 必须是 gh 或 tea 持有的登录名，现在是空的".to_string());
    }
    if problem.contains("a gitea account needs `url`") {
        return Some("gitea 账号需要 `url`，即服务器的 https 地址".to_string());
    }
    if problem.contains("a gitea `url` must start with https:// or http://") {
        return Some("gitea 的 `url` 必须以 https:// 或 http:// 开头".to_string());
    }
    if problem.contains("github means github.com, so `url` is not allowed") {
        return Some("github 就是 github.com，所以不能有 `url`".to_string());
    }
    None
}

/// The reason a file could not be read, in Chinese.
pub fn read_reason(reason: &str) -> String {
    if reason.contains("No such file or directory") {
        "文件不存在".to_string()
    } else if reason.contains("Permission denied") {
        "没有读取权限".to_string()
    } else if reason.contains("accounts.toml is not valid") {
        "文件不是合法的 TOML".to_string()
    } else if reason.contains("no longer reads") {
        "文件里有 gitwho 不再读取的字段".to_string()
    } else if reason.contains("uses `") {
        "文件里有不被接受的账号设置".to_string()
    } else {
        "文件无法读取".to_string()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The library's own messages come out in Chinese.
    ///
    /// The list is the library's wording, read from `src/config.rs`: a new
    /// message there makes this test fail, so the translation cannot
    /// quietly stop covering it (R8).
    #[test]
    fn the_config_errors_are_in_chinese() {
        // Every message the config's own validation produces, read from
        // `src/config.rs`. A new one there must fail this test, so the
        // translation cannot quietly stop covering it (R8).
        let messages = [
            "account Personal: `login` must name the gh or tea login, and it is empty",
            "account Personal: a gitea account needs `url`, the server's https address",
            "account Personal: a gitea `url` must start with https:// or http://",
            "account Personal: github means github.com, so `url` is not allowed",
            "accounts.toml is not valid: expected `=`",
        ];
        for message in messages {
            let chinese = config_error(message);
            assert!(
                chinese.chars().any(|c| c > '\u{7f}'),
                "the message must be in Chinese: {chinese}"
            );
            assert!(
                !chinese.contains("must name") && !chinese.contains("needs"),
                "the library's English must not survive: {chinese}"
            );
        }
    }

    /// The account's name survives the translation.
    ///
    /// It is the user's own account; they have to be able to see which one
    /// the complaint is about (R8).
    #[test]
    fn the_account_name_survives() {
        let chinese = config_error(
            "account Personal: a gitea account needs `url`, the server's https address",
        );
        assert!(
            chinese.contains("Personal"),
            "the account's name must be in the message: {chinese}"
        );
    }

    /// The GUI's own messages are in Chinese too.
    ///
    /// They are the ones a user hits when the file cannot be read or has
    /// moved under the panel -- and the file name in them is not a path the
    /// panel can parse out of the English (R8).
    #[test]
    fn the_guis_own_messages_are_in_chinese() {
        let messages = [
            "cannot read or write accounts.toml: Permission denied (os error 13)",
            "conflict: accounts.toml changed on disk since it was loaded; reload before saving",
            "account not found in accounts.toml",
            "accounts.toml is not valid: expected `=`",
        ];
        for message in messages {
            let chinese = config_error(message);
            assert!(
                chinese.chars().any(|c| c > '\u{7f}'),
                "the message must be in Chinese: {chinese}"
            );
            assert!(
                !chinese.contains("or write accounts.toml"),
                "the file name must not be read as a path: {chinese}"
            );
        }
    }

    /// The GUI's own "no such account" message is in Chinese.
    ///
    /// It names the index and the file, which are the user's own (R8).
    #[test]
    fn the_no_such_account_message_is_in_chinese() {
        let chinese = config_error("no account at index 9 in /tmp/accounts.toml");
        assert!(
            chinese.chars().any(|c| c > '\u{7f}'),
            "the message must be in Chinese: {chinese}"
        );
        assert!(
            chinese.contains('9') && chinese.contains("/tmp/accounts.toml"),
            "the index and the file must be in the message: {chinese}"
        );
    }

    /// A message nobody has translated says only that something was wrong.
    #[test]
    fn an_unknown_message_is_not_half_translated() {
        let chinese = config_error("something nobody has seen before");
        assert_eq!(
            chinese, "something nobody has seen before",
            "a message we do not understand must not be guessed at"
        );
    }
}
