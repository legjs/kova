//! 更新检测（档 A）：问 GitHub Releases 要最新版本，和当前版本比。
//!
//! 只查版本，不下载安装（发布流水线就绪前的第一档）。更新源的地址
//! 来自构建配置 `KOVA_UPDATE_FEED`（GitHub `releases/latest` 的 API 地址）；
//! 没配时如实报告"未配置更新源"，不假装是最新（R8）。

use std::cmp::Ordering;

/// 一次检查的结局。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CheckResult {
    /// 当前已经是最新（或比源上的还新）。
    UpToDate,
    /// 源上有一个更新的版本（tag 名，原样保留，如 `v0.5.0`）。
    Newer(String),
    /// 没查成：未配置更新源、网络失败或回包看不懂。原因给用户看。
    Failed(String),
}

/// 更新源地址：默认指向 kova 自己的 GitHub Releases 列表（含 beta 等
/// 预发布），可用构建期环境变量 `KOVA_UPDATE_FEED` 覆盖。
/// The default feed is the releases Atom feed rather than the REST API:
/// the API is rate-limited per IP without a token (a shared address gets
/// HTTP 403 and the check cannot see the new version at all), while the
/// Atom feed is public, unthrottled and lists pre-releases too.
pub const DEFAULT_FEED: Option<&str> = match option_env!("KOVA_UPDATE_FEED") {
    Some(url) => Some(url),
    None => Some("https://github.com/legjs/kova/releases.atom"),
};

/// 当前版本：产品版本跟根包 `gitwho` 走（发布 tag 与它一致）。
pub fn current_version() -> &'static str {
    gitwho::VERSION
}

/// Compares two versions as SemVer: leading `v` and build metadata
/// (`+...`) are ignored, numeric core parts compare numerically
/// (`0.4.3 < 0.4.10`), missing core parts count as 0, and a pre-release
/// (`-beta.1`) sorts before its release (`0.5.0-beta.1 < 0.5.0`).
/// Pre-release identifiers compare dot by dot: numeric ones numerically
/// (beta.2 < beta.10), numeric before alphanumeric, alphanumeric
/// lexically.
pub fn compare(a: &str, b: &str) -> Ordering {
    fn split(s: &str) -> (&str, Option<&str>) {
        let s = s.trim().trim_start_matches(['v', 'V']);
        let s = s.split('+').next().unwrap_or(s);
        match s.split_once('-') {
            Some((core, pre)) => (core, Some(pre)),
            None => (s, None),
        }
    }
    fn numeric(part: &str) -> Option<u64> {
        (!part.is_empty() && part.bytes().all(|b| b.is_ascii_digit()))
            .then(|| part.parse().ok())
            .flatten()
    }
    let (a_core, a_pre) = split(a);
    let (b_core, b_pre) = split(b);
    let a_parts: Vec<&str> = a_core.split('.').collect();
    let b_parts: Vec<&str> = b_core.split('.').collect();
    for index in 0..a_parts.len().max(b_parts.len()) {
        let left = a_parts.get(index).copied().unwrap_or("0");
        let right = b_parts.get(index).copied().unwrap_or("0");
        let ordering = match (numeric(left), numeric(right)) {
            (Some(left), Some(right)) => left.cmp(&right),
            _ => left.cmp(right),
        };
        if ordering != Ordering::Equal {
            return ordering;
        }
    }
    match (a_pre, b_pre) {
        (None, None) => Ordering::Equal,
        (None, Some(_)) => Ordering::Greater,
        (Some(_), None) => Ordering::Less,
        (Some(a_pre), Some(b_pre)) => {
            let mut a_parts = a_pre.split('.');
            let mut b_parts = b_pre.split('.');
            loop {
                match (a_parts.next(), b_parts.next()) {
                    (None, None) => return Ordering::Equal,
                    (None, Some(_)) => return Ordering::Less,
                    (Some(_), None) => return Ordering::Greater,
                    (Some(left), Some(right)) => {
                        let ordering = match (numeric(left), numeric(right)) {
                            (Some(left), Some(right)) => left.cmp(&right),
                            (Some(_), None) => Ordering::Less,
                            (None, Some(_)) => Ordering::Greater,
                            (None, None) => left.cmp(right),
                        };
                        if ordering != Ordering::Equal {
                            return ordering;
                        }
                    }
                }
            }
        }
    }
}

/// 检查当前版本有没有更新；`fetch` 是 HTTP 替身（测试注入），生产走
/// [`check`]。
fn check_with(
    current: &str,
    feed_url: Option<&str>,
    fetch: &dyn Fn(&str) -> Result<String, String>,
) -> CheckResult {
    let Some(url) = feed_url else {
        return CheckResult::Failed(crate::i18n::t("未配置更新源").to_string());
    };
    let body = match fetch(url) {
        Ok(body) => body,
        Err(error) => {
            return CheckResult::Failed(crate::i18n::fill(
                crate::i18n::t("检查更新失败：{}"),
                &[crate::i18n::arg(&error)],
            ))
        }
    };
    let Some(tag) = latest_tag(&body) else {
        return CheckResult::Failed(crate::i18n::t("更新源返回的数据无法解析").to_string());
    };
    if compare(&tag, current) == Ordering::Greater {
        CheckResult::Newer(tag)
    } else {
        CheckResult::UpToDate
    }
}

/// 检查更新。阻塞：调用方放在后台线程里。
pub fn check(current: &str, feed_url: Option<&str>) -> CheckResult {
    check_with(current, feed_url, &fetch_latest)
}

/// GitHub `releases/latest` 的实际请求。
fn fetch_latest(url: &str) -> Result<String, String> {
    let client = reqwest::blocking::Client::builder()
        .user_agent(concat!("kova/", env!("CARGO_PKG_VERSION")))
        .timeout(std::time::Duration::from_secs(10))
        .build()
        .map_err(|error| error.to_string())?;
    let response = client
        .get(url)
        .header("Accept", "application/vnd.github+json")
        .send()
        .map_err(|error| error.to_string())?;
    if !response.status().is_success() {
        return Err(format!("HTTP {}", response.status().as_u16()));
    }
    response.text().map_err(|error| error.to_string())
}

/// Atom feed 里的 tag：每个 `<entry>` 的链接是
/// `.../releases/tag/<tag>`，取 SemVer 最高的一个。
fn latest_atom_tag(body: &str) -> Option<String> {
    let mut best: Option<String> = None;
    let mut rest = body;
    while let Some(at) = rest.find("/releases/tag/") {
        let after = &rest[at + "/releases/tag/".len()..];
        let end = after
            .find(|c: char| c == '"' || c == '<' || c == '\'' || c.is_whitespace())
            .unwrap_or(after.len());
        let tag = after[..end].trim();
        if !tag.is_empty()
            && best
                .as_deref()
                .is_none_or(|current| compare(tag, current) == Ordering::Greater)
        {
            best = Some(tag.to_string());
        }
        rest = &after[end..];
    }
    best
}

/// What a system dialog should show for one update check outcome.
/// Pure data so the offscreen tests can check it without opening AppKit.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UpdateAlert {
    pub title: String,
    pub message: String,
    /// The default button: its label and, when non-empty, the URL to open
    /// if it is chosen (a newer version opens its release page).
    pub primary: String,
    pub primary_url: Option<String>,
    /// The optional second button ("Later"); `None` means a one-button
    /// acknowledgment dialog.
    pub secondary: Option<String>,
}

/// The GitHub release page for a tag. Tags normally contain only safe
/// characters; anything else is percent-encoded rather than injected into
/// the URL.
pub fn release_url(tag: &str) -> String {
    let mut encoded = String::new();
    for byte in tag.trim().trim_start_matches(['v', 'V']).bytes() {
        if byte.is_ascii_alphanumeric() || matches!(byte, b'.' | b'-' | b'_' | b'+') {
            encoded.push(byte as char);
        } else {
            encoded.push_str(&format!("%{byte:02X}"));
        }
    }
    format!("https://github.com/legjs/kova/releases/tag/v{encoded}")
}

/// Builds the native dialog description for a finished check. A newer
/// version carries the matching changelog entry in the interface language
/// and a primary button that opens its release page.
pub fn alert_for(result: &CheckResult) -> UpdateAlert {
    match result {
        CheckResult::Newer(version) => {
            let mut message = summary(result);
            if let Some(notes) = crate::changelog::notes(version, crate::i18n::current()) {
                message.push_str("\n\n");
                message.push_str(&notes);
            }
            UpdateAlert {
                title: crate::i18n::fill(
                    crate::i18n::t("发现新版本 {}"),
                    &[crate::i18n::arg(version)],
                ),
                message,
                primary: crate::i18n::t("前往下载").to_string(),
                primary_url: Some(release_url(version)),
                secondary: Some(crate::i18n::t("稍后").to_string()),
            }
        }
        CheckResult::UpToDate | CheckResult::Failed(_) => UpdateAlert {
            title: crate::i18n::t("检查更新").to_string(),
            message: summary(result),
            primary: crate::i18n::t("确定").to_string(),
            primary_url: None,
            secondary: None,
        },
    }
}

/// 一次检查结果给用户看的一句话（横幅与设置页共用）。
pub fn summary(result: &CheckResult) -> String {
    match result {
        CheckResult::UpToDate => crate::i18n::fill(
            crate::i18n::t("已是最新版本（{}）"),
            &[crate::i18n::arg(&current_version())],
        ),
        CheckResult::Newer(version) => crate::i18n::fill(
            crate::i18n::t("发现新版本 {}（当前 {}）"),
            &[
                crate::i18n::arg(&version),
                crate::i18n::arg(&current_version()),
            ],
        ),
        CheckResult::Failed(reason) => reason.clone(),
    }
}

/// 回包里最新的版本标签：支持 GitHub 的 releases Atom feed、发布列表
/// JSON（数组，跳过 draft，含预发布，按 SemVer 取最高）以及单个 release
/// 对象（`releases/latest` 的格式）。空标签不算解析成功。
fn latest_tag(body: &str) -> Option<String> {
    if body.trim_start().starts_with('<') {
        return latest_atom_tag(body);
    }
    let value: serde_json::Value = serde_json::from_str(body).ok()?;
    let tag_of = |item: &serde_json::Value| -> Option<String> {
        if item.get("draft").and_then(|d| d.as_bool()).unwrap_or(false) {
            return None;
        }
        let tag = item.get("tag_name")?.as_str()?.trim();
        (!tag.is_empty()).then(|| tag.to_string())
    };
    if let Some(items) = value.as_array() {
        let mut best: Option<String> = None;
        for item in items {
            let Some(tag) = tag_of(item) else { continue };
            if best
                .as_deref()
                .is_none_or(|current| compare(&tag, current) == Ordering::Greater)
            {
                best = Some(tag);
            }
        }
        return best;
    }
    tag_of(&value)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn versions_compare_by_number_not_by_string() {
        assert_eq!(compare("0.4.3", "0.4.10"), Ordering::Less);
        assert_eq!(compare("0.4.10", "0.4.3"), Ordering::Greater);
        assert_eq!(compare("0.4.3", "0.4.3"), Ordering::Equal);
        assert_eq!(compare("v0.4.10", "0.4.10"), Ordering::Equal);
        assert_eq!(compare("0.4", "0.4.0"), Ordering::Equal);
        assert_eq!(compare("0.5.0", "0.4.99"), Ordering::Greater);
        assert_eq!(compare("1.0.0", "0.9.9"), Ordering::Greater);
        // Pre-releases sort before their release; build metadata is ignored.
        assert_eq!(compare("0.4.3-dev+abc", "0.4.3"), Ordering::Less);
        assert_eq!(compare("0.5.0-beta.1", "0.5.0"), Ordering::Less);
        assert_eq!(compare("0.5.0", "0.5.0-beta.1"), Ordering::Greater);
        assert_eq!(compare("0.5.0-beta.1", "0.4.3"), Ordering::Greater);
        assert_eq!(compare("0.5.0-beta.2", "0.5.0-beta.1"), Ordering::Greater);
        assert_eq!(compare("0.5.0-beta.10", "0.5.0-beta.2"), Ordering::Greater);
        assert_eq!(compare("v0.5.0-beta.1", "0.5.0-beta.1"), Ordering::Equal);
        assert_eq!(compare("0.5.0-rc.1", "0.5.0-beta.9"), Ordering::Greater);
        assert_eq!(compare("0.5.0-alpha", "0.5.0-beta"), Ordering::Less);
    }

    /// A GitHub release list: drafts skipped, pre-releases included, the
    /// highest SemVer tag wins; a single release object still parses.
    #[test]
    fn the_latest_tag_reads_a_release_list_or_one_release() {
        let list = r#"[
            {"tag_name":"v0.5.0-beta.1","draft":false,"prerelease":true},
            {"tag_name":"v0.6.0-beta.99","draft":true,"prerelease":true},
            {"tag_name":"v0.4.3","draft":false,"prerelease":false},
            {"tag_name":"v0.5.0-beta.2","draft":false,"prerelease":true}
        ]"#;
        assert_eq!(latest_tag(list), Some("v0.5.0-beta.2".to_string()));
        assert_eq!(
            latest_tag(r#"{"tag_name":"v0.5.0"}"#),
            Some("v0.5.0".to_string())
        );
        assert_eq!(latest_tag("[]"), None);
        assert_eq!(latest_tag(r#"[{"tag_name":"","draft":false}]"#), None);
    }

    /// The Atom feed: the newest tag link wins, pre-releases included.
    #[test]
    fn the_atom_feed_yields_the_highest_release_tag() {
        let feed = r#"<feed>
            <entry><link rel="alternate" type="text/html" href="https://github.com/legjs/kova/releases/tag/v0.5.0-beta.2"/><title>kova v0.5.0-beta.2</title></entry>
            <entry><link rel="alternate" type="text/html" href="https://github.com/legjs/kova/releases/tag/v0.5.0-beta.1"/><title>kova v0.5.0-beta.1</title></entry>
        </feed>"#;
        assert_eq!(latest_tag(feed), Some("v0.5.0-beta.2".to_string()));
        assert_eq!(latest_tag("<feed></feed>"), None);
    }

    /// The default feed now points at kova's own releases (overridable at
    /// build time), so checking for updates works out of the box.
    #[test]
    fn a_newer_version_alert_carries_its_changelog_and_release_link() {
        let result = CheckResult::Newer("v0.5.0-beta.4".to_string());
        let alert = alert_for(&result);
        assert_eq!(alert.title, "发现新版本 v0.5.0-beta.4");
        assert!(
            alert.message.contains("新增更新日志"),
            "the Chinese changelog is in the alert: {}",
            alert.message
        );
        assert_eq!(alert.primary, "前往下载");
        assert_eq!(
            alert.primary_url.as_deref(),
            Some("https://github.com/legjs/kova/releases/tag/v0.5.0-beta.4")
        );
        assert_eq!(alert.secondary.as_deref(), Some("稍后"));
    }

    #[test]
    fn an_unknown_newer_version_still_has_a_standalone_alert_and_link() {
        let result = CheckResult::Newer("v9.9.9".to_string());
        let alert = alert_for(&result);
        assert!(alert.message.contains("发现新版本 v9.9.9"));
        assert_eq!(
            alert.primary_url.as_deref(),
            Some("https://github.com/legjs/kova/releases/tag/v9.9.9")
        );
    }

    #[test]
    fn up_to_date_and_failure_alerts_are_single_button_dialogs() {
        let up = alert_for(&CheckResult::UpToDate);
        assert_eq!(up.title, "检查更新");
        assert!(up.message.contains("已是最新版本"));
        assert_eq!(up.primary, "确定");
        assert!(up.primary_url.is_none());
        assert!(up.secondary.is_none());
        let failed = alert_for(&CheckResult::Failed("未配置更新源".to_string()));
        assert_eq!(failed.message, "未配置更新源");
        assert!(failed.primary_url.is_none());
    }

    #[test]
    fn release_urls_encode_unusual_tags() {
        assert_eq!(
            release_url("v0.5.0-beta.4"),
            "https://github.com/legjs/kova/releases/tag/v0.5.0-beta.4"
        );
        assert_eq!(
            release_url("v1.0.0/../../evil"),
            "https://github.com/legjs/kova/releases/tag/v1.0.0%2F..%2F..%2Fevil"
        );
    }

    #[test]
    fn the_default_feed_is_kovas_own_releases() {
        match DEFAULT_FEED {
            Some(url) => assert!(
                url.contains("releases"),
                "the default feed names a releases endpoint: {url}"
            ),
            None => panic!("the product's default feed must be configured"),
        }
    }

    #[test]
    fn a_prerelease_from_the_feed_is_newer_than_the_older_version() {
        let fetch = |_url: &str| {
            Ok(r#"[{"tag_name":"v0.5.0-beta.1","draft":false},{"tag_name":"v0.4.3","draft":false}]"#.to_string())
        };
        assert_eq!(
            check_with("0.4.3", Some("https://api.example.test/releases"), &fetch),
            CheckResult::Newer("v0.5.0-beta.1".to_string())
        );
        assert_eq!(
            check_with(
                "0.5.0-beta.1",
                Some("https://api.example.test/releases"),
                &fetch
            ),
            CheckResult::UpToDate
        );
    }

    #[test]
    fn no_feed_is_reported_as_unconfigured_not_up_to_date() {
        assert_eq!(
            check("0.4.3", None),
            CheckResult::Failed("未配置更新源".to_string())
        );
    }

    #[test]
    fn a_newer_tag_injected_from_the_feed_is_newer() {
        let fetch = |url: &str| {
            assert_eq!(url, "https://api.example.test/releases/latest");
            Ok(r#"{"tag_name":"v0.5.0","name":"0.5.0"}"#.to_string())
        };
        assert_eq!(
            check_with(
                "0.4.3",
                Some("https://api.example.test/releases/latest"),
                &fetch
            ),
            CheckResult::Newer("v0.5.0".to_string())
        );
    }

    #[test]
    fn the_same_or_older_tag_is_up_to_date() {
        let same = |_url: &str| Ok(r#"{"tag_name":"v0.4.3"}"#.to_string());
        assert_eq!(
            check_with("0.4.3", Some("https://api.example.test/"), &same),
            CheckResult::UpToDate
        );
        let older = |_url: &str| Ok(r#"{"tag_name":"v0.4.2"}"#.to_string());
        assert_eq!(
            check_with("0.4.3", Some("https://api.example.test/"), &older),
            CheckResult::UpToDate
        );
    }

    #[test]
    fn a_failed_request_or_unreadable_body_is_a_failure_with_a_reason() {
        let offline = |_url: &str| Err("connection refused".to_string());
        let result = check_with("0.4.3", Some("https://api.example.test/"), &offline);
        assert!(
            matches!(result, CheckResult::Failed(ref reason) if reason.contains("connection refused")),
            "a network error must be a failure naming it: {result:?}"
        );
        let garbage = |_url: &str| Ok("not json".to_string());
        assert_eq!(
            check_with("0.4.3", Some("https://api.example.test/"), &garbage),
            CheckResult::Failed("更新源返回的数据无法解析".to_string())
        );
        let no_tag = |_url: &str| Ok(r#"{"message":"Not Found"}"#.to_string());
        assert_eq!(
            check_with("0.4.3", Some("https://api.example.test/"), &no_tag),
            CheckResult::Failed("更新源返回的数据无法解析".to_string())
        );
    }

    #[test]
    fn the_current_version_is_the_products_version() {
        assert_eq!(current_version(), gitwho::VERSION);
        assert!(!current_version().is_empty());
    }
}
