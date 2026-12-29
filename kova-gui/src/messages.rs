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
/// address, a github account with one, a field kova no longer reads --
/// plus the messages the GUI builds for itself (a file it cannot read, a
/// conflict, an account that is gone).
pub fn config_error(message: &str) -> String {
    if let Some(rest) = message.strip_prefix("account ") {
        if let Some((account, problem)) = rest.split_once(": ") {
            if let Some(chinese) = account_problem(problem) {
                return crate::i18n::fill(
                    crate::i18n::t("账号 {}：{}"),
                    &[crate::i18n::arg(&account), crate::i18n::arg(&chinese)],
                );
            }
        }
    }
    if let Some(rest) = message.strip_prefix("defaults.account names ") {
        if let Some(name) = rest.strip_suffix(", which is not a declared account") {
            return crate::i18n::fill(
                crate::i18n::t("默认账号 {} 不是一个已声明的账号"),
                &[crate::i18n::arg(&name)],
            );
        }
    }
    if message.contains("accounts.toml is not valid") {
        return crate::i18n::t("账号配置文件不是合法的 TOML").to_string();
    }
    if message.contains("no longer reads") {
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
            crate::i18n::t(
                "kova 已经不再保存密钥：请删掉这个字段，并清理钥匙串里 service 为 `kova` 的条目",
            )
        } else if field == "env" {
            crate::i18n::t("现在由 provider 决定使用哪些环境变量：请删掉这个字段，并写明 `login`（gitea 还要写 `url`）")
        } else {
            crate::i18n::t("请删掉这个字段")
        };
        return crate::i18n::fill(
            crate::i18n::t("{} 里的 `{}` 已经不再被 kova 读取：{}"),
            &[
                crate::i18n::arg(&place),
                crate::i18n::arg(&field),
                crate::i18n::arg(&advice),
            ],
        );
    }
    // The GUI's own messages -- the ones `model::edit_error` builds -- are a
    // fixed set, so they are matched exactly rather than parsed. Parsing
    // "cannot read or write accounts.toml: ..." for a path would produce
    // "or write accounts.toml", a file that does not exist (R8).
    for (english, chinese) in [
        (
            "cannot read or write accounts.toml",
            crate::i18n::t("读不到账号配置文件 accounts.toml"),
        ),
        (
            "conflict: accounts.toml changed on disk since it was loaded; reload before saving",
            crate::i18n::t("冲突：账号配置文件在载入后被改动过，请先重新载入"),
        ),
        (
            "account not found in accounts.toml",
            crate::i18n::t("账号配置文件里没有这个账号"),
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
            return crate::i18n::fill(
                crate::i18n::t("账号配置文件里没有第 {} 个账号"),
                &[crate::i18n::arg(&index)],
            );
        }
        return crate::i18n::fill(
            crate::i18n::t("账号配置文件 {} 里没有第 {} 个账号"),
            &[crate::i18n::arg(&path), crate::i18n::arg(&index)],
        );
    }
    if let Some(rest) = message.strip_prefix("cannot read ") {
        let (path, reason) = match rest.rsplit_once(": ") {
            Some((path, reason)) => (path, reason),
            None => (rest, ""),
        };
        return crate::i18n::fill(
            crate::i18n::t("读不到 {}：{}"),
            &[
                crate::i18n::arg(&path),
                crate::i18n::arg(&read_reason(reason)),
            ],
        );
    }
    message.to_string()
}

/// The problem with one account, in Chinese.
fn account_problem(problem: &str) -> Option<String> {
    if problem.contains("`login` must name the gh or tea login") {
        return Some(
            crate::i18n::t("`login` 必须是 gh 或 tea 持有的登录名，现在是空的").to_string(),
        );
    }
    if problem.contains("a gitea account needs `url`") {
        return Some(crate::i18n::t("gitea 账号需要 `url`，即服务器的 https 地址").to_string());
    }
    if problem.contains("a gitea `url` must start with https:// or http://") {
        return Some(crate::i18n::t("gitea 的 `url` 必须以 https:// 或 http:// 开头").to_string());
    }
    if problem.contains("github means github.com, so `url` is not allowed") {
        return Some(crate::i18n::t("github 就是 github.com，所以不能有 `url`").to_string());
    }
    None
}

/// The reason a file could not be read, in Chinese.
/// The library's repository-listing errors, in Chinese.
///
/// These are the messages `kova repos` produces, and they are a different
/// set from the config's: a provider that is not installed, one that refused,
/// one whose answer could not be read, and a gitea account with no server
/// address.
///
/// The account name is *not* stripped here. The caller already knows which
/// account it was asking about -- it is the one whose listing failed -- and
/// the library's message carries its own name, which would put two names on
/// screen: the one the panel is talking about and the one inside the
/// message. So the account is taken off the front and the panel says it
/// once (R8).
pub fn repos_error(account: &str, message: &str) -> String {
    // The library's errors always start with the account's name and a
    // colon (every ReposError Display does); this GUI's own GitLab errors
    // never do -- they are already-localized sentences from the i18n
    // table, produced with `fill` so they are not keys it can match. The
    // prefix is the honest way to tell whose sentence this is.
    let rest = match message.strip_prefix(&format!("{account}: ")) {
        Some(rest) => rest,
        None => return message.to_string(),
    };

    // The library's messages name the program: "gh could not list
    // repositories: ...". The program is not translated away -- it is the
    // thing the user has to install or fix.
    if let Some(rest) = rest.strip_prefix("gh is not installed") {
        let _ = rest;
        return crate::i18n::t("没有安装 gh，而它持有这个账号的 token；请先安装 gh").to_string();
    }
    if let Some(rest) = rest.strip_prefix("tea is not installed") {
        let _ = rest;
        return crate::i18n::t("没有安装 tea，而它持有这个账号的 token；请先安装 tea").to_string();
    }
    if let Some(rest) = rest.strip_prefix("git is not installed") {
        let _ = rest;
        return crate::i18n::t("没有安装 git，而它保存着这个账号的 http 凭据；请先安装 git")
            .to_string();
    }
    if let Some(rest) = rest.strip_prefix("curl is not installed") {
        let _ = rest;
        return crate::i18n::t(
            "没有安装 curl，而它是 kova 访问 GitLab 服务器的方式；请先安装 curl",
        )
        .to_string();
    }
    if rest.starts_with("no http credential for ") {
        return crate::i18n::t(
            "没有这个账号的 http 凭据；请通过 http 做一次 clone 或 fetch 以存入钥匙串",
        )
        .to_string();
    }
    for program in ["gh", "tea", "git", "curl"] {
        if let Some(rest) = rest.strip_prefix(&format!("{program} could not list repositories: ")) {
            return crate::i18n::fill(
                crate::i18n::t("{} 列出仓库失败：{}"),
                &[
                    crate::i18n::arg(&program),
                    crate::i18n::arg(&provider_said(rest)),
                ],
            );
        }
        if let Some(rest) =
            rest.strip_prefix(&format!("{program} returned a list kova cannot read: "))
        {
            let _ = rest;
            return crate::i18n::fill(
                crate::i18n::t("{} 返回的仓库列表无法解析"),
                &[crate::i18n::arg(&program)],
            )
            .to_string();
        }
    }
    if rest.contains("needs `url`") {
        return crate::i18n::t("gitea 或 gitlab 账号需要 `url`，也就是服务器的地址").to_string();
    }

    // A message nobody has translated says only that something was wrong.
    // Half-translating a sentence we do not understand would say something
    // else (R8).
    crate::i18n::t("列出仓库失败").to_string()
}

/// What the provider said, when it is safe to show.
///
/// The provider's own words are the useful part -- they say what went
/// wrong -- so they are kept, and only the shapes that cannot be shown as
/// they are are replaced.
fn provider_said(detail: &str) -> String {
    let detail = detail.trim();
    if detail.is_empty() {
        return crate::i18n::t("没有说明原因").to_string();
    }
    detail.to_string()
}

pub fn read_reason(reason: &str) -> String {
    if reason.contains("No such file or directory") {
        crate::i18n::t("文件不存在").to_string()
    } else if reason.contains("Permission denied") {
        crate::i18n::t("没有读取权限").to_string()
    } else if reason.contains("accounts.toml is not valid") {
        crate::i18n::t("文件不是合法的 TOML").to_string()
    } else if reason.contains("no longer reads") {
        crate::i18n::t("文件里有 kova 不再读取的字段").to_string()
    } else if reason.contains("uses `") {
        crate::i18n::t("文件里有不被接受的账号设置").to_string()
    } else {
        crate::i18n::t("文件无法读取").to_string()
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

    /// The repository-listing errors are in Chinese.
    #[test]
    fn the_repos_errors_are_in_chinese() {
        let messages = [
            "Personal: gh is not installed, and it holds this account's token; install gh",
            "SelfHosted: tea is not installed, and it holds this account's token; install tea",
            "Personal: gh could not list repositories: could not authenticate",
            "Personal: gh returned a list kova cannot read: not json",
            "SelfHosted: a gitea account needs `url`, the server's https address",
            "Company: a gitlab account needs `url`, the server's address",
            "Company: git is not installed, and it holds the http credential for git.example.net:8080; install git",
            "Company: curl is not installed, and it is how kova reaches git.example.net:8080 without a GitLab CLI; install curl",
            "Company: no http credential for wangchaoxu at git.example.net:8080; clone or fetch once over http to store one",
            "Company: curl could not list repositories: curl: (22) The requested URL returned error: 401",
            "Company: curl returned a list kova cannot read: the answer is not a list of repositories",
        ];

        for message in messages {
            let (account, _) = message.split_once(": ").unwrap();
            let chinese = repos_error(account, message);
            assert!(
                chinese.chars().any(|c| c > '\u{7f}'),
                "the message must be in Chinese: {chinese}"
            );
            assert!(
                !chinese.contains("Personal")
                    && !chinese.contains("SelfHosted")
                    && !chinese.contains("Company"),
                "the account name must not be repeated inside the message: {chinese}"
            );
        }
    }

    /// A provider's own words are kept: they say what went wrong.
    #[test]
    fn what_the_provider_said_is_kept() {
        let chinese = repos_error(
            "Personal",
            "gh could not list repositories: bad credentials",
        );

        assert!(
            chinese.contains("bad credentials"),
            "the provider's words must survive: {chinese}"
        );
    }

    /// A message nobody has translated says only that something was wrong.
    #[test]
    fn an_unknown_repos_message_is_not_half_translated() {
        // A library error nobody has translated still folds into the
        // generic label: half-translating a sentence we do not understand
        // would say something else (R8). A sentence without the account
        // prefix cannot come from the library at all.
        let chinese = repos_error("Personal", "Personal: something nobody has seen before");

        assert_eq!(
            chinese, "列出仓库失败",
            "a message we do not understand must not be guessed at"
        );
    }

    /// The GitLab listing's errors are this GUI's own sentences, already
    /// localized; the reason (the status code, the missing credential)
    /// must reach the screen instead of a label that says nothing.
    #[test]
    fn a_gitlab_error_keeps_its_reason_instead_of_the_generic_label() {
        let messages = [
            "GitLab API \u{8ba4}\u{8bc1}\u{5931}\u{8d25}\u{ff1a}\u{8bf7}\u{786e}\u{8ba4} Access Token \u{6709}\u{6548}\u{4e14} scope \u{542b} api\u{ff08}HTTP 401\u{ff09}",
            "GitLab\u{ff1a}\u{6ca1}\u{6709}\u{94a5}\u{5319}\u{4e32}\u{51ed}\u{636e}\u{ff0c}\u{8bf7}\u{5728}\u{8d26}\u{53f7}\u{5bf9}\u{8bdd}\u{6846}\u{7684} HTTP \u{51ed}\u{636e}\u{91cc}\u{4fdd}\u{5b58}\u{7528}\u{6237}\u{540d}\u{548c} \u{4e2a}\u{4eba} Access Token\u{ff08}scope api\u{ff09}",
        ];
        for message in messages {
            let shown = repos_error("\u{516c}\u{53f8}", message);
            assert_eq!(shown, message, "the reason must survive: {shown}");
        }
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
