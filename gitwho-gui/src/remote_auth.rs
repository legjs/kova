//! Authentication for remote repository browsing.
//!
//! GitHub tokens come from the provider's own CLI login (`gh auth token
//! --user <login>`, never `gh auth switch`). GitLab credentials come from the
//! system keychain (`git credential-osxkeychain`, stdin only) and are used as
//! PRIVATE-TOKEN, then exchanged for an OAuth bearer token, then Basic auth,
//! reusing the same flow the repository listing already needs.

use std::fmt;
use std::sync::Arc;

use gitwho::sources::Runner;

use crate::remote_http::{
    encode_query, encode_uri_component, header_value, redact, HttpRequest, HttpTransport,
    RemoteError, RemoteErrorKind,
};

/// Reads the account's GitHub token from gh without mutating global state.
pub fn github_token(
    account: &gitwho::config::Account,
    runner: &dyn Runner,
) -> Result<String, RemoteError> {
    let owner = account.token_owner();
    let token = gitwho::sources::token(runner, &owner)
        .map_err(|error| RemoteError::auth(error.to_string()))?;
    let token = token.trim().to_string();
    if token.is_empty() {
        return Err(RemoteError::auth(crate::i18n::fill(
            crate::i18n::t("{} 返回了空 token"),
            &[crate::i18n::arg(&"gh")],
        )));
    }
    Ok(token)
}

#[derive(Clone)]
enum AuthMode {
    Pat,
    Bearer(String),
    Basic,
}

/// A GitLab API session for one account: resolves the keychain secret once,
/// then handles auth fallback per request and caches the winning mode.
pub struct GitlabSession {
    base_url: String,
    api_base: String,
    login: String,
    secret: String,
    mode: AuthMode,
    http: Arc<dyn HttpTransport>,
}

impl fmt::Debug for GitlabSession {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("GitlabSession")
            .field("base_url", &self.base_url)
            .field("login", &self.login)
            .field(
                "mode",
                &match self.mode {
                    AuthMode::Pat => "pat",
                    AuthMode::Bearer(_) => "bearer",
                    AuthMode::Basic => "basic",
                },
            )
            .finish()
    }
}

fn keychain_secret(
    runner: &dyn Runner,
    scheme: &str,
    host: &str,
    username: &str,
) -> Option<(String, String)> {
    let request = |input: &str| -> Option<(String, String)> {
        let captured = runner
            .run_input("git", &["credential-osxkeychain", "get"], input)
            .ok()
            .flatten()?;
        if !captured.success {
            return None;
        }
        let mut user = String::new();
        let mut secret = String::new();
        for line in captured.stdout.lines() {
            if let Some(value) = line.strip_prefix("username=") {
                user = value.to_string();
            } else if let Some(value) = line.strip_prefix("password=") {
                secret = value.to_string();
            }
        }
        (!secret.is_empty()).then_some((user, secret))
    };
    request(&format!(
        "protocol={scheme}\nhost={host}\nusername={username}\n\n"
    ))
    .or_else(|| request(&format!("protocol={scheme}\nhost={host}\n\n")))
}

fn base64(value: &[u8]) -> String {
    const TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::new();
    for chunk in value.chunks(3) {
        let first = chunk[0];
        let second = chunk.get(1).copied().unwrap_or(0);
        let third = chunk.get(2).copied().unwrap_or(0);
        out.push(TABLE[(first >> 2) as usize] as char);
        out.push(TABLE[(((first & 0b11) << 4) | (second >> 4)) as usize] as char);
        if chunk.len() > 1 {
            out.push(TABLE[(((second & 0b1111) << 2) | (third >> 6)) as usize] as char);
        } else {
            out.push('=');
        }
        if chunk.len() > 2 {
            out.push(TABLE[(third & 0b11_1111) as usize] as char);
        } else {
            out.push('=');
        }
    }
    out
}

impl GitlabSession {
    pub fn open(
        account: &gitwho::config::Account,
        runner: &dyn Runner,
        http: Arc<dyn HttpTransport>,
    ) -> Result<Self, RemoteError> {
        let url = account
            .url
            .as_deref()
            .ok_or_else(|| RemoteError::auth(crate::i18n::t("服务器地址无效").to_string()))?;
        let (scheme, host) = crate::credentials::split_url(url)
            .ok_or_else(|| RemoteError::auth(crate::i18n::t("服务器地址无效").to_string()))?;
        let Some((keychain_user, secret)) =
            keychain_secret(runner, &scheme, &host, account.login.trim())
        else {
            return Err(RemoteError::auth(crate::i18n::t(
                "GitLab：没有钥匙串凭据，请在账号对话框的 HTTP 凭据里保存用户名和 Personal Access Token（scope api）",
            ).to_string()));
        };
        let login = if keychain_user.trim().is_empty() {
            account.login.trim().to_string()
        } else {
            keychain_user
        };
        let base_url = format!("{scheme}://{host}");
        Ok(Self {
            api_base: format!("{base_url}/api/v4"),
            base_url,
            login,
            secret,
            mode: AuthMode::Pat,
            http,
        })
    }

    fn secrets(&self) -> Vec<String> {
        let mut out = vec![self.secret.clone()];
        if let AuthMode::Bearer(token) = &self.mode {
            if !token.is_empty() {
                out.push(token.clone());
            }
        }
        out
    }

    /// Redacts known credentials from provider text.
    pub fn redact(&self, text: &str) -> String {
        let secrets = self.secrets();
        let refs: Vec<&str> = secrets.iter().map(String::as_str).collect();
        redact(text, &refs)
    }

    fn headers(&self) -> Vec<(String, String)> {
        let mut headers = vec![("Accept".to_string(), "application/json".to_string())];
        match &self.mode {
            AuthMode::Pat => headers.push(("PRIVATE-TOKEN".to_string(), self.secret.clone())),
            AuthMode::Bearer(token) => {
                headers.push(("Authorization".to_string(), format!("Bearer {token}")));
            }
            AuthMode::Basic => headers.push((
                "Authorization".to_string(),
                format!(
                    "Basic {}",
                    base64(format!("{}:{}", self.login, self.secret).as_bytes())
                ),
            )),
        }
        headers
    }

    fn send_get(
        &self,
        api_path: &str,
        query: &[(&str, &str)],
        max_bytes: Option<usize>,
    ) -> Result<crate::remote_http::HttpResponse, RemoteError> {
        let mut url = format!("{}{api_path}", self.api_base);
        if !query.is_empty() {
            url.push('?');
            url.push_str(&encode_query(query));
        }
        let request = HttpRequest {
            url,
            headers: self.headers(),
            form: None,
            max_bytes,
        };
        self.http
            .send(&request)
            .map_err(|error| RemoteError::new(RemoteErrorKind::Network, error))
    }

    fn oauth_token(&self) -> Option<String> {
        if self.login.is_empty() {
            return None;
        }
        let request = HttpRequest {
            url: format!("{}/oauth/token", self.base_url),
            headers: vec![("Accept".to_string(), "application/json".to_string())],
            form: Some(vec![
                ("grant_type".to_string(), "password".to_string()),
                ("username".to_string(), self.login.clone()),
                ("password".to_string(), self.secret.clone()),
            ]),
            max_bytes: Some(64 * 1024),
        };
        let response = self.http.send(&request).ok()?;
        if !(200..300).contains(&response.status) {
            return None;
        }
        let value: serde_json::Value = serde_json::from_slice(&response.body).ok()?;
        value
            .get("access_token")
            .and_then(|token| token.as_str())
            .map(str::trim)
            .filter(|token| !token.is_empty())
            .map(str::to_string)
    }

    fn is_auth_failure(&self, response: &crate::remote_http::HttpResponse) -> bool {
        if response.status == 401 {
            return true;
        }
        if response.status == 403 {
            let rate_limited = header_value(response, "x-ratelimit-remaining")
                .is_some_and(|value| value.trim() == "0")
                || header_value(response, "retry-after").is_some();
            return !rate_limited;
        }
        false
    }

    /// Calls one API endpoint (path beginning with `/projects...`), adding
    /// `/api/v4`, encoding query parameters and applying the auth fallback.
    pub fn get(
        &mut self,
        api_path: &str,
        query: &[(&str, &str)],
        max_bytes: Option<usize>,
    ) -> Result<crate::remote_http::HttpResponse, RemoteError> {
        let mut tried_oauth = false;
        let mut tried_basic = false;
        loop {
            let response = self.send_get(api_path, query, max_bytes)?;
            if !self.is_auth_failure(&response) {
                return Ok(response);
            }
            if matches!(self.mode, AuthMode::Pat) && !tried_oauth {
                tried_oauth = true;
                if let Some(token) = self.oauth_token() {
                    self.mode = AuthMode::Bearer(token);
                    continue;
                }
                tried_basic = true;
                self.mode = AuthMode::Basic;
                continue;
            }
            if matches!(self.mode, AuthMode::Bearer(_)) && !tried_basic {
                tried_basic = true;
                self.mode = AuthMode::Basic;
                continue;
            }
            let body = self.redact(&String::from_utf8_lossy(&response.body));
            let body_excerpt: String = body.trim().chars().take(200).collect();
            let status_text = format!("HTTP {}", response.status);
            let message = if body_excerpt.is_empty() {
                crate::i18n::fill(
                    crate::i18n::t(
                        "GitLab API 认证失败：请确认 Access Token 有效且 scope 含 api（{}）",
                    ),
                    &[crate::i18n::arg(&status_text)],
                )
            } else {
                crate::i18n::fill(
                    crate::i18n::t("GitLab API 认证失败：请确认 Access Token 或账号密码有效（{}）"),
                    &[crate::i18n::arg(&format!("{status_text}: {body_excerpt}"))],
                )
            };
            return Err(RemoteError::new(RemoteErrorKind::Auth, message));
        }
    }

    /// Convenience for URL encoding in callers/tests.
    pub fn encode_component(value: &str) -> String {
        encode_uri_component(value)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::{HashMap, VecDeque};
    use std::sync::{Arc, Mutex};

    use gitwho::config::Account;
    use gitwho::provider::Provider;
    use gitwho::sources::{Captured, MapRunner};

    use crate::remote_http::{HttpRequest, HttpResponse};

    struct FakeTransport {
        replies: Mutex<VecDeque<HttpResponse>>,
        requests: Mutex<Vec<HttpRequest>>,
    }

    impl FakeTransport {
        fn new(replies: Vec<HttpResponse>) -> Arc<Self> {
            Arc::new(Self {
                replies: Mutex::new(replies.into()),
                requests: Mutex::new(Vec::new()),
            })
        }
        fn requests(&self) -> Vec<HttpRequest> {
            self.requests.lock().unwrap().clone()
        }
    }

    impl HttpTransport for FakeTransport {
        fn send(&self, request: &HttpRequest) -> Result<HttpResponse, String> {
            self.requests.lock().unwrap().push(request.clone());
            self.replies
                .lock()
                .unwrap()
                .pop_front()
                .ok_or_else(|| "no fake reply".to_string())
        }
    }

    fn response(status: u16, headers: &[(&str, &str)], body: &str) -> HttpResponse {
        HttpResponse {
            status,
            headers: headers
                .iter()
                .map(|(name, value)| (name.to_string(), value.to_string()))
                .collect(),
            body: body.as_bytes().to_vec(),
            truncated: false,
        }
    }

    fn gitlab_account() -> Account {
        Account {
            name: "Company".to_string(),
            provider: Provider::Gitlab,
            login: "acme".to_string(),
            url: Some("https://gitlab.example.test".to_string()),
            email: "acme@example.test".to_string(),
            ssh_key: None,
            git_name: None,
            match_patterns: Vec::new(),
            paths: Vec::new(),
        }
    }

    fn github_account() -> Account {
        Account {
            name: "Personal".to_string(),
            provider: Provider::Github,
            login: "octocat".to_string(),
            url: None,
            email: "octo@example.test".to_string(),
            ssh_key: None,
            git_name: None,
            match_patterns: Vec::new(),
            paths: Vec::new(),
        }
    }

    fn keychain_runner() -> MapRunner {
        let mut replies = HashMap::new();
        replies.insert(
            MapRunner::key("git", &["credential-osxkeychain", "get"]),
            Captured {
                success: true,
                stdout: "username=acme\npassword=s3cret-token\n".to_string(),
                stderr: String::new(),
            },
        );
        MapRunner::new(replies)
    }

    #[test]
    fn gitlab_session_switches_pat_to_oauth_then_uses_bearer() {
        let transport = FakeTransport::new(vec![
            response(401, &[], "{\"message\":\"401 Unauthorized\"}"),
            response(200, &[], "{\"access_token\":\"oauth-abc\"}"),
            response(
                200,
                &[],
                "{\"id\":7,\"path_with_namespace\":\"acme/base\",\"default_branch\":\"main\"}",
            ),
            response(200, &[], "{\"id\":8}"),
        ]);
        let runner = keychain_runner();
        let mut session =
            GitlabSession::open(&gitlab_account(), &runner, transport.clone()).unwrap();

        let first = session.get("/projects/7", &[], None).unwrap();
        assert_eq!(first.status, 200);
        assert_eq!(
            String::from_utf8_lossy(&first.body),
            "{\"id\":7,\"path_with_namespace\":\"acme/base\",\"default_branch\":\"main\"}"
        );
        let requests = transport.requests();
        assert_eq!(requests.len(), 3, "401 + oauth token + retry");
        assert!(requests[0]
            .headers
            .iter()
            .any(|(name, value)| name == "PRIVATE-TOKEN" && value == "s3cret-token"));
        assert!(requests[1].url.ends_with("/oauth/token"));
        let form = requests[1].form.as_ref().expect("form body");
        assert!(form
            .iter()
            .any(|(key, value)| key == "grant_type" && value == "password"));
        assert!(form
            .iter()
            .any(|(key, value)| key == "username" && value == "acme"));
        assert!(form
            .iter()
            .any(|(key, value)| key == "password" && value == "s3cret-token"));
        assert!(requests[2]
            .headers
            .iter()
            .any(|(name, value)| name == "Authorization" && value == "Bearer oauth-abc"));

        // The winning bearer mode is reused on the next request.
        let second = session.get("/projects/8", &[], None).unwrap();
        assert_eq!(second.status, 200);
        let requests = transport.requests();
        assert_eq!(requests.len(), 4);
        assert!(requests[3]
            .headers
            .iter()
            .any(|(name, value)| name == "Authorization" && value == "Bearer oauth-abc"));
        assert!(!format!("{:?}", session).contains("s3cret-token"));
    }

    #[test]
    fn gitlab_session_falls_back_to_basic_and_reports_failure() {
        let transport = FakeTransport::new(vec![
            response(401, &[], "401"),
            response(401, &[], "oauth refused"),
            response(401, &[], "still unauthorized"),
        ]);
        let runner = keychain_runner();
        let mut session =
            GitlabSession::open(&gitlab_account(), &runner, transport.clone()).unwrap();
        let error = session.get("/projects/7", &[], None).unwrap_err();
        assert_eq!(error.kind, RemoteErrorKind::Auth);
        assert!(!error.message.contains("s3cret-token"));
        let requests = transport.requests();
        assert_eq!(requests.len(), 3);
        assert!(requests[2]
            .headers
            .iter()
            .any(|(name, value)| name == "Authorization" && value.starts_with("Basic ")));
    }

    #[test]
    fn github_token_never_uses_global_switch() {
        let account = github_account();
        let mut replies = HashMap::new();
        replies.insert(
            MapRunner::key(
                "gh",
                &[
                    "auth",
                    "token",
                    "--hostname",
                    "github.com",
                    "--user",
                    "octocat",
                ],
            ),
            Captured {
                success: true,
                stdout: "gho_test_token\n".to_string(),
                stderr: String::new(),
            },
        );
        let runner = MapRunner::new(replies);
        let token = github_token(&account, &runner).unwrap();
        assert_eq!(token, "gho_test_token");
        let calls = runner.calls();
        assert_eq!(calls.len(), 1);
        assert!(!calls[0].0.contains("switch"));
        assert!(calls[0].0.contains("--user octocat"));
    }

    #[test]
    fn github_token_failure_is_an_auth_error() {
        let account = github_account();
        let runner = MapRunner::new(HashMap::new());
        let error = github_token(&account, &runner).unwrap_err();
        assert_eq!(error.kind, RemoteErrorKind::Auth);
    }
}
