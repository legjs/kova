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

/// 更新源的构建期地址；没有配置时为 `None`。
pub const DEFAULT_FEED: Option<&str> = option_env!("KOVA_UPDATE_FEED");

/// 当前版本：产品版本跟根包 `gitwho` 走（发布 tag 与它一致）。
pub fn current_version() -> &'static str {
    gitwho::VERSION
}

/// 按版本段落比较两个版本号：前导 `v` 与 `-`/`+` 之后的后缀忽略，
/// 段按数值比（`0.4.3 < 0.4.10`，不是字符串序），缺段当 0。
pub fn compare(a: &str, b: &str) -> Ordering {
    fn core(s: &str) -> &str {
        let s = s.trim().trim_start_matches('v');
        s.split(['-', '+']).next().unwrap_or(s)
    }
    fn numeric(part: &str) -> Option<u64> {
        (!part.is_empty() && part.bytes().all(|b| b.is_ascii_digit()))
            .then(|| part.parse().ok())
            .flatten()
    }
    let a = core(a);
    let b = core(b);
    let a_parts: Vec<&str> = a.split('.').collect();
    let b_parts: Vec<&str> = b.split('.').collect();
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
    Ordering::Equal
}

/// 检查当前版本有没有更新；`fetch` 是 HTTP 替身（测试注入），生产走
/// [`check`]。
fn check_with(
    current: &str,
    feed_url: Option<&str>,
    fetch: &dyn Fn(&str) -> Result<String, String>,
) -> CheckResult {
    let Some(url) = feed_url else {
        return CheckResult::Failed("未配置更新源".to_string());
    };
    let body = match fetch(url) {
        Ok(body) => body,
        Err(error) => return CheckResult::Failed(format!("检查更新失败：{error}")),
    };
    let Some(tag) = latest_tag(&body) else {
        return CheckResult::Failed("更新源返回的数据无法解析".to_string());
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

/// 回包里的 `tag_name`：空或缺失都不算解析成功。
fn latest_tag(body: &str) -> Option<String> {
    let value: serde_json::Value = serde_json::from_str(body).ok()?;
    let tag = value.get("tag_name")?.as_str()?.trim();
    (!tag.is_empty()).then(|| tag.to_string())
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
        // 开发版后缀不影响主版本的比较。
        assert_eq!(compare("0.4.3-dev+abc", "0.4.3"), Ordering::Equal);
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
