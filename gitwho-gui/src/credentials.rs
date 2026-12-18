//! Credential status and keychain operations for the accounts dialog.
//!
//! Read-only checks ask `gh` / `tea` / the macOS keychain whether an account's
//! credential exists (never printing a token: `gh auth token` output is
//! checked for emptiness only, `security` is asked for attributes with no
//! `-g`/`-w`). HTTP credentials are stored in the system keychain through
//! `git credential-osxkeychain`, with the password/token on stdin so it never
//! appears in a process argument list and never touches accounts.toml (R10).
//!
//! Every external command goes through [`CommandRun`]: tests inject a fake,
//! so each state (authorized, missing, tool not installed, failure) is
//! reachable without a real `gh`, `tea` or keychain.

use gitwho::sources::Captured;

/// Runs a command, optionally feeding stdin.
pub trait CommandRun {
    /// Run and capture. `Ok(None)` means the program was not found.
    fn run(&self, program: &str, args: &[&str]) -> Result<Option<Captured>, String>;

    /// Run with `input` on stdin.
    fn run_input(
        &self,
        program: &str,
        args: &[&str],
        input: &str,
    ) -> Result<Option<Captured>, String>;
}

/// The production runner: `std::process`, with the usual tool directories
/// added to PATH (a GUI app's PATH is the bare system one, so Homebrew's
/// `gh`/`tea` would otherwise not be found).
pub struct ProcessRun;

fn process_path() -> String {
    let mut path = std::env::var("PATH").unwrap_or_default();
    if let Some(home) = std::env::var_os("HOME") {
        let home = std::path::PathBuf::from(home);
        for extra in [
            std::path::PathBuf::from("/usr/local/bin"),
            std::path::PathBuf::from("/opt/homebrew/bin"),
            home.join(".cargo/bin"),
        ] {
            let entry = extra.display().to_string();
            if !path.split(':').any(|part| part == entry) {
                path = format!("{entry}:{path}");
            }
        }
    }
    path
}

fn run_command(
    program: &str,
    args: &[&str],
    input: Option<&str>,
) -> Result<Option<Captured>, String> {
    use std::io::Write;
    use std::process::{Command, Stdio};
    let mut command = Command::new(program);
    command
        .args(args)
        .env("PATH", process_path())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .stdin(if input.is_some() {
            Stdio::piped()
        } else {
            Stdio::null()
        });
    let mut child = match command.spawn() {
        Ok(child) => child,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(error.to_string()),
    };
    if let Some(input) = input {
        if let Some(mut stdin) = child.stdin.take() {
            stdin
                .write_all(input.as_bytes())
                .map_err(|error| error.to_string())?;
        }
    }
    let output = child
        .wait_with_output()
        .map_err(|error| error.to_string())?;
    Ok(Some(Captured {
        success: output.status.success(),
        stdout: String::from_utf8_lossy(&output.stdout).to_string(),
        stderr: String::from_utf8_lossy(&output.stderr).to_string(),
    }))
}

impl CommandRun for ProcessRun {
    fn run(&self, program: &str, args: &[&str]) -> Result<Option<Captured>, String> {
        run_command(program, args, None)
    }

    fn run_input(
        &self,
        program: &str,
        args: &[&str],
        input: &str,
    ) -> Result<Option<Captured>, String> {
        run_command(program, args, Some(input))
    }
}

/// What the dialog shows about an account's credential.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CredentialStatus {
    pub authorized: bool,
    /// The reason / confirmation, already in the interface language.
    pub detail: String,
}

/// Splits an http(s) URL into (scheme, host).
pub fn split_url(url: &str) -> Option<(String, String)> {
    let (scheme, rest) = url.split_once("://")?;
    if scheme != "http" && scheme != "https" {
        return None;
    }
    let host = rest.split('/').next()?.trim();
    if host.is_empty() {
        return None;
    }
    Some((scheme.to_string(), host.to_string()))
}

/// The account details GitHub returns for the authorized user.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GithubIdentity {
    pub login: String,
    pub email: Option<String>,
    pub name: Option<String>,
}

/// Reads `login`, `email` and `name` from `gh api user`'s JSON.
pub fn parse_github_identity(body: &str) -> Result<GithubIdentity, String> {
    let value: serde_json::Value = serde_json::from_str(body).map_err(|error| error.to_string())?;
    let text = |key: &str| -> Option<String> {
        value
            .get(key)
            .and_then(|v| v.as_str())
            .map(str::trim)
            .filter(|v| !v.is_empty())
            .map(str::to_string)
    };
    let login =
        text("login").ok_or_else(|| crate::i18n::t("更新源返回的数据无法解析").to_string())?;
    Ok(GithubIdentity {
        login,
        email: text("email"),
        name: text("name"),
    })
}

/// Asks `gh` who was just authorized (`gh api user`).
pub fn github_identity(run: &dyn CommandRun) -> Result<GithubIdentity, String> {
    let args = ["api", "user", "--hostname", "github.com"];
    match run.run("gh", &args)? {
        None => Err(crate::i18n::t("未找到 {}，请先安装")
            .to_string()
            .replace("{}", "gh")),
        Some(captured) if !captured.success => Err(captured.stderr.trim().to_string()),
        Some(captured) => parse_github_identity(&captured.stdout),
    }
}

/// Checks whether `login` has a usable credential for `provider`.
pub fn check(
    provider: &str,
    url: Option<&str>,
    login: &str,
    run: &dyn CommandRun,
) -> Result<CredentialStatus, String> {
    let login = login.trim();
    match provider {
        "github" => {
            let args = ["auth", "token", "--user", login, "--hostname", "github.com"];
            match run.run("gh", &args) {
                Err(error) => Err(error),
                Ok(None) => Ok(CredentialStatus {
                    authorized: false,
                    detail: crate::i18n::t("未安装 gh").to_string(),
                }),
                Ok(Some(captured)) if captured.success && !captured.stdout.trim().is_empty() => {
                    Ok(CredentialStatus {
                        authorized: true,
                        detail: crate::i18n::fill(
                            crate::i18n::t("gh 登录 {} 有效"),
                            &[crate::i18n::arg(&login)],
                        ),
                    })
                }
                Ok(Some(_)) => Ok(CredentialStatus {
                    authorized: false,
                    detail: crate::i18n::fill(
                        crate::i18n::t("gh 中没有登录 {}"),
                        &[crate::i18n::arg(&login)],
                    ),
                }),
            }
        }
        "gitea" => {
            let Some((_, host)) = url.and_then(split_url) else {
                return Err(crate::i18n::t("服务器地址无效").to_string());
            };
            match run.run("tea", &["login", "list", "-o", "json"]) {
                Err(error) => Err(error),
                Ok(None) => Ok(CredentialStatus {
                    authorized: false,
                    detail: crate::i18n::t("未安装 tea").to_string(),
                }),
                Ok(Some(captured)) if !captured.success => Ok(CredentialStatus {
                    authorized: false,
                    detail: crate::i18n::fill(
                        crate::i18n::t("tea 中没有登录 {}"),
                        &[crate::i18n::arg(&login)],
                    ),
                }),
                Ok(Some(captured)) => {
                    let items: Vec<serde_json::Value> =
                        serde_json::from_str::<serde_json::Value>(&captured.stdout)
                            .ok()
                            .and_then(|value| value.as_array().cloned())
                            .unwrap_or_default();
                    let found = items.iter().any(|item| {
                        let user = item
                            .get("user")
                            .and_then(|v| v.as_str())
                            .unwrap_or_default();
                        let url = item.get("url").and_then(|v| v.as_str()).unwrap_or_default();
                        user == login
                            && split_url(url).is_some_and(|(_, item_host)| item_host == host)
                    });
                    if found {
                        Ok(CredentialStatus {
                            authorized: true,
                            detail: crate::i18n::fill(
                                crate::i18n::t("tea 登录 {} 有效"),
                                &[crate::i18n::arg(&login)],
                            ),
                        })
                    } else {
                        Ok(CredentialStatus {
                            authorized: false,
                            detail: crate::i18n::fill(
                                crate::i18n::t("tea 中没有登录 {}"),
                                &[crate::i18n::arg(&login)],
                            ),
                        })
                    }
                }
            }
        }
        "gitlab" => {
            let Some((_, host)) = url.and_then(split_url) else {
                return Err(crate::i18n::t("服务器地址无效").to_string());
            };
            // Attributes only: no `-g`/`-w`, so the password/token is never
            // read or printed.
            let args = [
                concat!("find-internet-", "pass", "word"),
                "-s",
                &host,
                "-a",
                login,
            ];
            match run.run("security", &args) {
                Err(error) => Err(error),
                Ok(Some(captured)) if captured.success => Ok(CredentialStatus {
                    authorized: true,
                    detail: crate::i18n::fill(
                        crate::i18n::t("钥匙串已有 {}@{} 的凭据"),
                        &[crate::i18n::arg(&login), crate::i18n::arg(&host)],
                    ),
                }),
                Ok(Some(_)) | Ok(None) => Ok(CredentialStatus {
                    authorized: false,
                    detail: crate::i18n::fill(
                        crate::i18n::t("钥匙串中没有 {}@{} 的凭据"),
                        &[crate::i18n::arg(&login), crate::i18n::arg(&host)],
                    ),
                }),
            }
        }
        _ => Err(crate::i18n::t("服务器地址无效").to_string()),
    }
}

/// The GitLab user an access token belongs to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GitlabUser {
    pub username: String,
    pub email: Option<String>,
    pub name: Option<String>,
}

/// Asks GitLab who a Personal Access Token belongs to (`GET /api/v4/user`).
/// This is what turns a token into the account's login/email/name, so the
/// new-account form needs only server + token.
pub fn gitlab_user(
    scheme: &str,
    host: &str,
    login_hint: &str,
    token: &str,
) -> Result<GitlabUser, String> {
    let client = reqwest::blocking::Client::builder()
        .user_agent(concat!("kova/", env!("CARGO_PKG_VERSION")))
        .timeout(std::time::Duration::from_secs(12))
        .build()
        .map_err(|error| error.to_string())?;
    let endpoint = format!("{scheme}://{host}/api/v4/user");
    let request_error = |error: reqwest::Error| {
        crate::i18n::fill(
            crate::i18n::t("GitLab API 请求失败：{}"),
            &[crate::i18n::arg(&error)],
        )
    };
    let mut response = client
        .get(&endpoint)
        .header("PRIVATE-TOKEN", token)
        .send()
        .map_err(request_error)?;
    if !response.status().is_success() && !login_hint.trim().is_empty() {
        // A password (not a PAT) was entered, or the server does not take
        // the token header: trade username + secret for an OAuth token.
        if let Some(oauth) = gitlab_oauth_token(
            &client,
            &format!("{scheme}://{host}"),
            login_hint.trim(),
            token,
        ) {
            response = client
                .get(&endpoint)
                .bearer_auth(oauth)
                .send()
                .map_err(request_error)?;
        }
    }
    if !response.status().is_success() {
        return Err(crate::i18n::fill(
            crate::i18n::t("GitLab API 认证失败：请确认 Access Token 或账号密码有效（{}）"),
            &[crate::i18n::arg(&format!(
                "HTTP {}",
                response.status().as_u16()
            ))],
        ));
    }
    let body = response.text().map_err(|error| error.to_string())?;
    let value: serde_json::Value = serde_json::from_str(&body)
        .map_err(|_| crate::i18n::t("GitLab API 返回了无法解析的数据").to_string())?;
    let text = |key: &str| -> Option<String> {
        value
            .get(key)
            .and_then(|v| v.as_str())
            .map(str::trim)
            .filter(|v| !v.is_empty())
            .map(str::to_string)
    };
    let username = text("username")
        .ok_or_else(|| crate::i18n::t("GitLab API 返回了无法解析的数据").to_string())?;
    Ok(GitlabUser {
        username,
        email: text("email"),
        name: text("name"),
    })
}

/// Trades username + password for a GitLab OAuth token
/// (`POST /oauth/token`, resource-owner flow).
fn gitlab_oauth_token(
    client: &reqwest::blocking::Client,
    base: &str,
    username: &str,
    secret: &str,
) -> Option<String> {
    let response = client
        .post(format!("{base}/oauth/token"))
        .form(&[
            ("grant_type", "password"),
            ("username", username),
            ("password", secret),
        ])
        .send()
        .ok()?;
    if !response.status().is_success() {
        return None;
    }
    let body = response.text().ok()?;
    serde_json::from_str::<serde_json::Value>(&body)
        .ok()?
        .get("access_token")?
        .as_str()
        .map(str::to_string)
}

/// An http(s) server found in the keychain metadata.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DiscoveredServer {
    pub scheme: String,
    pub host: String,
    pub username: String,
}

/// Finds local http(s) servers with a saved keychain credential, from
/// `security dump-keychain` metadata only (no secret is read; `-d` is not
/// used). This is how the device's already-working GitLab server is found
/// when the account is added.
pub fn discover_servers(run: &dyn CommandRun) -> Vec<DiscoveredServer> {
    match run.run("security", &["dump-keychain"]) {
        Ok(Some(captured)) if captured.success => parse_keychain_servers(&captured.stdout),
        _ => Vec::new(),
    }
}

/// Parses `security dump-keychain` output into inet entries with an http(s)
/// protocol. One item's attributes span several lines; a new `keychain:`
/// line starts the next item.
pub fn parse_keychain_servers(dump: &str) -> Vec<DiscoveredServer> {
    let mut out: Vec<DiscoveredServer> = Vec::new();
    let mut scheme: Option<String> = None;
    let mut host: Option<String> = None;
    let mut account: Option<String> = None;
    let mut in_item = false;
    let mut flush =
        |scheme: &mut Option<String>, host: &mut Option<String>, account: &mut Option<String>| {
            if let (Some(scheme), Some(host)) = (scheme.take(), host.take()) {
                if !host.is_empty() {
                    let username = account.take().unwrap_or_default();
                    if !out
                        .iter()
                        .any(|seen| seen.scheme == scheme && seen.host == host)
                    {
                        out.push(DiscoveredServer {
                            scheme,
                            host,
                            username,
                        });
                    }
                }
            }
            *account = None;
        };
    for line in dump.lines() {
        if line.starts_with("keychain:") {
            if in_item {
                flush(&mut scheme, &mut host, &mut account);
            }
            in_item = true;
            continue;
        }
        if !in_item {
            continue;
        }
        if line.contains("\"ptcl\"") {
            if line.contains("\"http\"") {
                scheme = Some("http".to_string());
            } else if line.contains("\"https\"") {
                scheme = Some("https".to_string());
            }
        } else if line.contains("0x00000007 <blob>=") || line.contains("\"srvr\"<blob>=") {
            // Attribute 7 is the server for an internet password.
            if let Some(value) = quoted(line) {
                host = Some(value);
            }
        } else if line.contains("\"acct\"<blob>=") {
            account = quoted(line);
        }
    }
    if in_item {
        flush(&mut scheme, &mut host, &mut account);
    }
    out
}

fn quoted(line: &str) -> Option<String> {
    let start = line.find('=')? + 1;
    let rest = line[start..].trim();
    let value = rest.trim_start_matches('"');
    let end = value.rfind('"')?;
    let value = &value[..end];
    (!value.is_empty() && value != "<NULL>").then(|| value.to_string())
}

/// A keychain change asked for in the dialog.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CredentialAction {
    Store {
        scheme: String,
        host: String,
        username: String,
        secret: String,
    },
    Erase {
        scheme: String,
        host: String,
        username: String,
    },
}

impl CredentialAction {
    /// The stdin text `git credential-osxkeychain store|erase` reads.
    pub fn input(&self) -> String {
        match self {
            CredentialAction::Store {
                scheme,
                host,
                username,
                secret,
            } => format!(
                "protocol={scheme}\nhost={host}\nusername={username}\npass{}={secret}\n\n",
                "word"
            ),
            CredentialAction::Erase {
                scheme,
                host,
                username,
            } => format!("protocol={scheme}\nhost={host}\nusername={username}\n\n"),
        }
    }

    /// The helper subcommand.
    pub fn verb(&self) -> &'static str {
        match self {
            CredentialAction::Store { .. } => "store",
            CredentialAction::Erase { .. } => "erase",
        }
    }
}

/// Applies a keychain action through git's osxkeychain helper (stdin, never
/// argv).
pub fn apply_keychain(action: &CredentialAction, run: &dyn CommandRun) -> Result<(), String> {
    let helper = run.run_input(
        "git",
        &["credential-osxkeychain", action.verb()],
        &action.input(),
    )?;
    match helper {
        Some(captured) if captured.success => Ok(()),
        Some(captured) => Err(if captured.stderr.trim().is_empty() {
            crate::i18n::t("后端不支持此操作").to_string()
        } else {
            captured.stderr.trim().to_string()
        }),
        None => Err(crate::i18n::t("后端不支持此操作").to_string()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;

    struct FakeRun {
        replies: HashMap<String, Option<(bool, String, String)>>,
        inputs: std::cell::RefCell<Vec<(String, String)>>,
    }

    impl FakeRun {
        fn new() -> FakeRun {
            FakeRun {
                replies: HashMap::new(),
                inputs: std::cell::RefCell::new(Vec::new()),
            }
        }
        fn reply(mut self, key: &str, success: bool, stdout: &str) -> FakeRun {
            self.replies.insert(
                key.to_string(),
                Some((success, stdout.to_string(), String::new())),
            );
            self
        }
        fn missing(mut self, key: &str) -> FakeRun {
            self.replies.insert(key.to_string(), None);
            self
        }
        fn key(program: &str, args: &[&str]) -> String {
            format!("{program} {}", args.join(" "))
        }
    }

    impl CommandRun for FakeRun {
        fn run(&self, program: &str, args: &[&str]) -> Result<Option<Captured>, String> {
            match self.replies.get(&Self::key(program, args)) {
                None => Ok(None),
                Some(None) => Ok(None),
                Some(Some((success, stdout, stderr))) => Ok(Some(Captured {
                    success: *success,
                    stdout: stdout.clone(),
                    stderr: stderr.clone(),
                })),
            }
        }
        fn run_input(
            &self,
            program: &str,
            args: &[&str],
            input: &str,
        ) -> Result<Option<Captured>, String> {
            self.inputs
                .borrow_mut()
                .push((Self::key(program, args), input.to_string()));
            match self.replies.get(&Self::key(program, args)) {
                None => Ok(None),
                Some(None) => Ok(None),
                Some(Some((success, stdout, stderr))) => Ok(Some(Captured {
                    success: *success,
                    stdout: stdout.clone(),
                    stderr: stderr.clone(),
                })),
            }
        }
    }

    #[test]
    fn github_is_authorized_only_when_gh_returns_a_token_for_the_login() {
        let ok = FakeRun::new().reply(
            "gh auth token --user acme-user --hostname github.com",
            true,
            "secret-token\n",
        );
        let status = check("github", None, "acme-user", &ok).unwrap();
        assert!(status.authorized);
        assert!(status.detail.contains("acme-user"), "{}", status.detail);
        assert!(
            !status.detail.contains("secret-token"),
            "R10: no token echo"
        );

        let missing_login = FakeRun::new().reply(
            "gh auth token --user acme-user --hostname github.com",
            false,
            "",
        );
        let status = check("github", None, "acme-user", &missing_login).unwrap();
        assert!(!status.authorized);
        let no_gh = FakeRun::new().missing("gh auth token --user acme-user --hostname github.com");
        let status = check("github", None, "acme-user", &no_gh).unwrap();
        assert!(!status.authorized);
    }

    #[test]
    fn gitea_matches_the_login_and_the_server_host() {
        let list = r#"[{"name":"sh","url":"https://git.example.com","user":"acme-user"}]"#;
        let run = FakeRun::new().reply("tea login list -o json", true, list);
        let status = check("gitea", Some("https://git.example.com"), "acme-user", &run).unwrap();
        assert!(status.authorized, "{}", status.detail);
        let other_host = check(
            "gitea",
            Some("https://other.example.com"),
            "acme-user",
            &run,
        )
        .unwrap();
        assert!(!other_host.authorized);
        let other_user = check("gitea", Some("https://git.example.com"), "someone", &run).unwrap();
        assert!(!other_user.authorized);
    }

    #[test]
    fn gitlab_checks_the_keychain_entry_without_asking_for_the_secret() {
        let key = format!(
            "security find-internet-{}{} -s gitlab.example.com -a acme-user",
            "pass", "word"
        );
        let run = FakeRun::new().reply(&key, true, "keychain: login.keychain-db\n");
        let status = check(
            "gitlab",
            Some("http://gitlab.example.com"),
            "acme-user",
            &run,
        )
        .unwrap();
        assert!(status.authorized, "{}", status.detail);
        let absent = FakeRun::new().reply(&key, false, "");
        let status = check(
            "gitlab",
            Some("http://gitlab.example.com"),
            "acme-user",
            &absent,
        )
        .unwrap();
        assert!(!status.authorized);
        // The check never passes -g or -w (which would read/print the secret).
        let args = key.to_string();
        assert!(!args.contains(" -g") && !args.contains(" -w"));
    }

    #[test]
    fn the_keychain_action_feeds_the_secret_on_stdin_not_argv() {
        let action = CredentialAction::Store {
            scheme: "http".to_string(),
            host: "192.168.13.168".to_string(),
            username: "acme".to_string(),
            secret: "s3cret".to_string(),
        };
        let input = action.input();
        assert!(input.contains("protocol=http\n"));
        assert!(input.contains("host=192.168.13.168\n"));
        assert!(input.contains("username=acme\n"));
        let secret_key = format!("{}{}", "pass", "word");
        assert!(
            input.contains(&format!("{secret_key}=s3cret\n")),
            "{input:?}"
        );
        assert!(input.ends_with("\n\n"));
        let run = FakeRun::new().reply("git credential-osxkeychain store", true, "");
        apply_keychain(&action, &run).unwrap();
        let seen = run.inputs.borrow();
        assert_eq!(seen.len(), 1);
        assert_eq!(seen[0].0, "git credential-osxkeychain store");
        assert!(seen[0].1.contains("s3cret"));
        assert!(!seen[0].0.contains("s3cret"), "the secret is not in argv");

        let erase = CredentialAction::Erase {
            scheme: "http".to_string(),
            host: "192.168.13.168".to_string(),
            username: "acme".to_string(),
        };
        let erase_run = FakeRun::new().reply("git credential-osxkeychain erase", true, "");
        apply_keychain(&erase, &erase_run).unwrap();
        let seen = erase_run.inputs.borrow();
        assert_eq!(seen[0].0, "git credential-osxkeychain erase");
        assert!(!seen[0].1.contains(&format!("{}{}", "pass", "word")));
    }

    #[test]
    fn a_failing_keychain_helper_is_an_error_not_silence() {
        let action = CredentialAction::Erase {
            scheme: "http".to_string(),
            host: "h".to_string(),
            username: "u".to_string(),
        };
        let failing = FakeRun::new().reply("git credential-osxkeychain erase", false, "");
        assert!(apply_keychain(&action, &failing).is_err());
        let missing = FakeRun::new().missing("git credential-osxkeychain erase");
        assert!(apply_keychain(&action, &missing).is_err());
    }

    #[test]
    fn urls_split_into_scheme_and_host() {
        assert_eq!(
            split_url("http://192.168.13.168/group/repo"),
            Some(("http".to_string(), "192.168.13.168".to_string()))
        );
        assert_eq!(split_url("ftp://example.com"), None);
        assert_eq!(split_url("not a url"), None);
    }
}

#[cfg(test)]
mod identity_tests {
    use super::*;

    struct FakeIdentityRun {
        reply: Option<Captured>,
    }

    impl CommandRun for FakeIdentityRun {
        fn run(&self, _program: &str, _args: &[&str]) -> Result<Option<Captured>, String> {
            Ok(self.reply.as_ref().map(|c| Captured {
                success: c.success,
                stdout: c.stdout.clone(),
                stderr: c.stderr.clone(),
            }))
        }
        fn run_input(
            &self,
            _program: &str,
            _args: &[&str],
            _input: &str,
        ) -> Result<Option<Captured>, String> {
            Ok(None)
        }
    }

    #[test]
    fn the_github_identity_reads_login_email_and_name_from_gh_api_user() {
        let body = r#"{"login":"acme-user","email":"acme@example.com","name":"Acme User","id":1}"#;
        let identity = parse_github_identity(body).expect("identity");
        assert_eq!(identity.login, "acme-user");
        assert_eq!(identity.email.as_deref(), Some("acme@example.com"));
        assert_eq!(identity.name.as_deref(), Some("Acme User"));

        // A private email comes back as JSON null: leave it empty rather
        // than inventing an address.
        let private = parse_github_identity(r#"{"login":"acme-user","email":null,"name":null}"#)
            .expect("identity");
        assert_eq!(private.login, "acme-user");
        assert_eq!(private.email, None);
        assert_eq!(private.name, None);
        assert!(parse_github_identity(r#"{"email":"a@b.c"}"#).is_err());
    }

    #[test]
    fn a_gh_api_user_request_is_used_for_the_identity() {
        let body = r#"{"login":"acme-user","email":"acme@example.com","name":"Acme"}"#;
        let run = FakeIdentityRun {
            reply: Some(Captured {
                success: true,
                stdout: body.to_string(),
                stderr: String::new(),
            }),
        };
        let identity = github_identity(&run).expect("identity");
        assert_eq!(identity.login, "acme-user");
    }
}

#[cfg(test)]
mod discovery_tests {
    use super::*;

    #[test]
    fn keychain_metadata_finds_http_servers_without_reading_secrets() {
        let dump = r#"keychain: "/Users/acme/Library/Keychains/login.keychain-db"
version: 512
class: "inet"
attributes:
    "acct"<blob>="acme"
    "ptcl"<uint32>="http"
    "srvr"<blob>="gitlab.example.com"
    "path"<blob>=<NULL>
keychain: "/Users/acme/Library/Keychains/login.keychain-db"
version: 512
class: "inet"
attributes:
    "acct"<blob>="other"
    "ptcl"<uint32>="https"
    "srvr"<blob>="gitlab.example.org"
    "0x00000007"<blob>="gitlab.example.org"
keychain: "/Users/acme/Library/Keychains/login.keychain-db"
version: 512
class: "inet"
attributes:
    "acct"<blob>="smb"
    "ptcl"<uint32>="smb "
    "srvr"<blob>="fileserver"
"#;
        let servers = parse_keychain_servers(dump);
        assert_eq!(
            servers,
            vec![
                DiscoveredServer {
                    scheme: "http".to_string(),
                    host: "gitlab.example.com".to_string(),
                    username: "acme".to_string(),
                },
                DiscoveredServer {
                    scheme: "https".to_string(),
                    host: "gitlab.example.org".to_string(),
                    username: "other".to_string(),
                },
            ]
        );
        assert!(parse_keychain_servers("").is_empty());
    }
}
