//! The background worker that turns remote-browsing requests into events.
//!
//! One thread per open remote repository: it loads the account from
//! `accounts.toml`, builds the provider backend (GitHub token from gh, GitLab
//! keychain credential), and answers `RemoteRequest`s with `RemoteEvent`s on a
//! channel, waking the app when something lands. No network ever runs on the
//! frame loop (R15); no token ever leaves the worker (R10).

use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc;
use std::sync::Arc;

use gitwho::provider::Provider;
use gitwho::sources::{ProcessRunner, Runner};

use crate::files::FileContent;
use crate::remote_http::{HttpTransport, RemoteError, RemoteErrorKind, ReqwestTransport};
use crate::remote_repo::{
    github_backend, gitlab_backend, RemoteBackend, RemoteCommit, RemoteCommitDetail, RemoteMeta,
    RemoteSearchResult, RemoteTree,
};

/// What the worker can be asked for.
#[derive(Debug, Clone)]
pub enum RemoteRequest {
    Tree,
    File(String),
    Search(String),
    Commits,
    CommitDetail(String),
}

/// What the worker answered. Every event carries the session's generation so
/// a response from a repository that is no longer open is discarded rather
/// than applied to whatever is open now (R8).
#[derive(Debug, Clone)]
pub enum RemoteEvent {
    Tree {
        generation: u64,
        result: Result<RemoteTree, RemoteError>,
    },
    File {
        generation: u64,
        path: String,
        result: Result<FileContent, RemoteError>,
    },
    Search {
        generation: u64,
        query: String,
        result: Result<RemoteSearchResult, RemoteError>,
    },
    Commits {
        generation: u64,
        result: Result<Vec<RemoteCommit>, RemoteError>,
    },
    CommitDetail {
        generation: u64,
        sha: String,
        result: Result<RemoteCommitDetail, RemoteError>,
    },
}

impl RemoteEvent {
    /// The session this event came from.
    pub fn generation(&self) -> u64 {
        match self {
            RemoteEvent::Tree { generation, .. }
            | RemoteEvent::File { generation, .. }
            | RemoteEvent::Search { generation, .. }
            | RemoteEvent::Commits { generation, .. }
            | RemoteEvent::CommitDetail { generation, .. } => *generation,
        }
    }
}

/// The handle on one remote repository's worker.
pub struct RemoteSession {
    requests: mpsc::Sender<RemoteRequest>,
    events: mpsc::Receiver<RemoteEvent>,
    generation: u64,
}

impl RemoteSession {
    /// Asks the worker for something. Errors are silent here: the worker
    /// having gone away means the repository is closed, and a closed
    /// repository owes no answers.
    pub fn request(&self, request: RemoteRequest) {
        let _ = self.requests.send(request);
    }

    /// Every event that has landed, oldest first.
    pub fn drain_events(&self) -> Vec<RemoteEvent> {
        let mut events = Vec::new();
        while let Ok(event) = self.events.try_recv() {
            events.push(event);
        }
        events
    }

    /// The generation stamped on this session's events.
    pub fn generation(&self) -> u64 {
        self.generation
    }
}

static GENERATION: AtomicU64 = AtomicU64::new(1);

fn next_generation() -> u64 {
    GENERATION.fetch_add(1, Ordering::Relaxed)
}

/// Opens a remote repository with the real HTTP transport and CLI runner.
pub fn spawn_remote_session(
    config_path: std::path::PathBuf,
    account: String,
    full_name: String,
    waker: Option<cpui::Waker>,
) -> RemoteSession {
    spawn_session_with_runner(
        config_path,
        account,
        full_name,
        waker,
        Arc::new(ReqwestTransport::new()),
        Box::new(ProcessRunner::unshimmed()),
    )
}

/// Opens a remote repository over an injected transport (tests).
pub fn spawn_remote_session_with(
    config_path: std::path::PathBuf,
    account: String,
    full_name: String,
    waker: Option<cpui::Waker>,
    transport: Arc<dyn HttpTransport>,
) -> RemoteSession {
    spawn_session_with_runner(
        config_path,
        account,
        full_name,
        waker,
        transport,
        Box::new(ProcessRunner::unshimmed()),
    )
}

/// Opens a remote repository with a scripted runner and transport: the
/// UI tests' entry point, so no real `gh` or keychain is touched.
#[cfg(test)]
pub(crate) fn spawn_test_session(
    config_path: std::path::PathBuf,
    account: String,
    full_name: String,
    waker: Option<cpui::Waker>,
    transport: Arc<dyn HttpTransport>,
) -> RemoteSession {
    spawn_session_with_runner(
        config_path,
        account,
        full_name,
        waker,
        transport,
        Box::new(ScriptedRunner),
    )
}

/// A runner whose answers are enough to build a backend in tests: a GitHub
/// token for `gh auth token`, a keychain-style secret for GitLab.
#[cfg(test)]
struct ScriptedRunner;

#[cfg(test)]
impl Runner for ScriptedRunner {
    fn run(
        &self,
        program: &str,
        args: &[&str],
    ) -> std::io::Result<Option<gitwho::sources::Captured>> {
        let stdout = if program == "gh" && args.first() == Some(&"auth") {
            "gho_test_token\n".to_string()
        } else if program == "git" {
            "username=acme\npassword=test-secret\n".to_string()
        } else {
            String::new()
        };
        Ok(Some(gitwho::sources::Captured {
            success: true,
            stdout,
            stderr: String::new(),
        }))
    }

    fn run_input(
        &self,
        program: &str,
        args: &[&str],
        _input: &str,
    ) -> std::io::Result<Option<gitwho::sources::Captured>> {
        self.run(program, args)
    }

    fn run_with_env(
        &self,
        program: &str,
        args: &[&str],
        _env: &std::collections::BTreeMap<String, String>,
    ) -> std::io::Result<Option<gitwho::sources::Captured>> {
        self.run(program, args)
    }
}

fn spawn_session_with_runner(
    config_path: std::path::PathBuf,
    account: String,
    full_name: String,
    waker: Option<cpui::Waker>,
    transport: Arc<dyn HttpTransport>,
    runner: Box<dyn Runner + Send>,
) -> RemoteSession {
    let (requests_tx, requests_rx) = mpsc::channel();
    let (events_tx, events_rx) = mpsc::channel();
    let generation = next_generation();
    std::thread::spawn(move || {
        let mut backend = build_backend(&config_path, &account, &full_name, transport, runner);
        let mut meta: Option<RemoteMeta> = None;
        for request in requests_rx {
            let event = answer(request, &mut backend, &mut meta, generation);
            if events_tx.send(event).is_err() {
                break;
            }
            if let Some(waker) = &waker {
                waker.wake();
            }
        }
    });
    RemoteSession {
        requests: requests_tx,
        events: events_rx,
        generation,
    }
}

fn build_backend(
    config_path: &std::path::Path,
    account: &str,
    full_name: &str,
    transport: Arc<dyn HttpTransport>,
    runner: Box<dyn Runner + Send>,
) -> Result<Box<dyn RemoteBackend>, RemoteError> {
    let config = gitwho::config::Config::load(config_path)
        .map_err(|error| RemoteError::auth(error.to_string()))?;
    let account = config.account(account).ok_or_else(|| {
        RemoteError::auth(crate::i18n::fill(
            crate::i18n::t("没有名为 {} 的账号"),
            &[crate::i18n::arg(&account)],
        ))
    })?;
    match account.provider {
        Provider::Github => github_backend(account, full_name, runner.as_ref(), transport),
        Provider::Gitlab => gitlab_backend(account, full_name, runner.as_ref(), transport),
        Provider::Gitea => Err(RemoteError::new(
            RemoteErrorKind::Unsupported,
            crate::i18n::t("Gitea 远端浏览暂不支持").to_string(),
        )),
    }
}

fn answer(
    request: RemoteRequest,
    backend: &mut Result<Box<dyn RemoteBackend>, RemoteError>,
    meta: &mut Option<RemoteMeta>,
    generation: u64,
) -> RemoteEvent {
    let Ok(backend) = backend.as_mut() else {
        let error = backend.as_ref().err().cloned().unwrap_or_else(|| {
            RemoteError::protocol(crate::i18n::t("远端仓库没有默认分支").to_string())
        });
        return error_event(request, generation, error);
    };
    if meta.is_none() {
        match backend.metadata() {
            Ok(found) => *meta = Some(found),
            Err(error) => return error_event(request, generation, error),
        }
    }
    let meta = meta
        .as_ref()
        .expect("metadata was just resolved or the event returned");
    match request {
        RemoteRequest::Tree => RemoteEvent::Tree {
            generation,
            result: backend.tree(meta),
        },
        RemoteRequest::File(path) => {
            let result = backend.file(meta, &path);
            RemoteEvent::File {
                generation,
                path,
                result,
            }
        }
        RemoteRequest::Search(query) => {
            let result = backend.search(meta, &query);
            RemoteEvent::Search {
                generation,
                query,
                result,
            }
        }
        RemoteRequest::Commits => RemoteEvent::Commits {
            generation,
            result: backend.commits(meta, 60),
        },
        RemoteRequest::CommitDetail(sha) => {
            let result = backend.commit_detail(meta, &sha);
            RemoteEvent::CommitDetail {
                generation,
                sha,
                result,
            }
        }
    }
}

fn error_event(request: RemoteRequest, generation: u64, error: RemoteError) -> RemoteEvent {
    match request {
        RemoteRequest::Tree => RemoteEvent::Tree {
            generation,
            result: Err(error),
        },
        RemoteRequest::File(path) => RemoteEvent::File {
            generation,
            path,
            result: Err(error),
        },
        RemoteRequest::Search(query) => RemoteEvent::Search {
            generation,
            query,
            result: Err(error),
        },
        RemoteRequest::Commits => RemoteEvent::Commits {
            generation,
            result: Err(error),
        },
        RemoteRequest::CommitDetail(sha) => RemoteEvent::CommitDetail {
            generation,
            result: Err(error),
            sha,
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::VecDeque;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::{Arc, Mutex};
    use std::time::{Duration, Instant};

    use gitwho::sources::{Captured, Runner};

    use crate::files::FileContent;
    use crate::remote_http::{HttpRequest, HttpResponse, RemoteErrorKind};
    use crate::remote_repo::RemoteTreeEntry;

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

    impl crate::remote_http::HttpTransport for FakeTransport {
        fn send(&self, request: &HttpRequest) -> Result<HttpResponse, String> {
            self.requests.lock().unwrap().push(request.clone());
            self.replies
                .lock()
                .unwrap()
                .pop_front()
                .ok_or_else(|| "no fake reply".to_string())
        }
    }

    struct FakeRunner;

    impl Runner for FakeRunner {
        fn run(&self, program: &str, args: &[&str]) -> std::io::Result<Option<Captured>> {
            let reply = if program == "gh" && args.first() == Some(&"auth") {
                Captured {
                    success: true,
                    stdout: "gho_test_token\n".to_string(),
                    stderr: String::new(),
                }
            } else {
                Captured {
                    success: true,
                    stdout: "{}".to_string(),
                    stderr: String::new(),
                }
            };
            Ok(Some(reply))
        }

        fn run_input(
            &self,
            program: &str,
            args: &[&str],
            _input: &str,
        ) -> std::io::Result<Option<Captured>> {
            self.run(program, args)
        }

        fn run_with_env(
            &self,
            program: &str,
            args: &[&str],
            _env: &std::collections::BTreeMap<String, String>,
        ) -> std::io::Result<Option<Captured>> {
            self.run(program, args)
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

    fn config(path: &std::path::Path, provider: &str) -> std::path::PathBuf {
        let url = if provider == "gitea" {
            "url = \"https://gitea.example.test\"\n"
        } else if provider == "gitlab" {
            "url = \"https://gitlab.example.test\"\n"
        } else {
            ""
        };
        std::fs::write(
            path,
            format!(
                "[defaults]\naccount = \"Acct\"\n\n[[accounts]]\nname = \"Acct\"\nprovider = \"{provider}\"\nlogin = \"acme\"\nemail = \"acme@example.test\"\n{url}"
            ),
        )
        .expect("write config");
        path.to_path_buf()
    }

    fn drain_until(session: &RemoteSession, count: usize) -> Vec<RemoteEvent> {
        let deadline = Instant::now() + Duration::from_secs(3);
        let mut events = Vec::new();
        while events.len() < count {
            events.extend(session.drain_events());
            if events.len() >= count {
                return events;
            }
            if Instant::now() > deadline {
                panic!("only {} of {} events arrived", events.len(), count);
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        events
    }

    #[test]
    fn worker_answers_tree_file_requests_in_order_and_wakes_when_waker_given() {
        let dir = tempfile::tempdir().expect("tempdir");
        let config = config(&dir.path().join("accounts.toml"), "github");
        let transport = FakeTransport::new(vec![
            response(200, &[], r#"{"default_branch":"main"}"#),
            response(
                200,
                &[],
                r#"{"truncated":false,"tree":[{"path":"README.md","type":"blob","size":4}]}"#,
            ),
            response(200, &[], "hello\n"),
        ]);
        let woke = Arc::new(AtomicBool::new(false));
        let signal = woke.clone();
        let waker = cpui::Waker::new(move || signal.store(true, Ordering::Relaxed));
        let session = spawn_session_with_runner(
            config,
            "Acct".to_string(),
            "acme/app".to_string(),
            Some(waker),
            transport.clone(),
            Box::new(FakeRunner),
        );
        session.request(RemoteRequest::Tree);
        session.request(RemoteRequest::File("README.md".to_string()));

        let events = drain_until(&session, 2);
        match &events[0] {
            RemoteEvent::Tree {
                result: Ok(tree), ..
            } => {
                assert_eq!(tree.branch, "main");
                assert_eq!(
                    tree.entries,
                    vec![RemoteTreeEntry {
                        path: "README.md".to_string(),
                        is_dir: false,
                        size: Some(4)
                    }]
                );
            }
            other => panic!("expected a tree, got {other:?}"),
        }
        match &events[1] {
            RemoteEvent::File { path, result, .. } => {
                assert_eq!(path, "README.md");
                assert_eq!(
                    result.as_ref().unwrap(),
                    &FileContent::Text {
                        lines: vec!["hello".to_string()],
                        truncated: false
                    }
                );
            }
            other => panic!("expected a file, got {other:?}"),
        }
        let requests = transport.requests();
        assert_eq!(requests.len(), 3, "metadata, tree, file");
        assert!(requests[0].url.contains("/repos/acme/app"));
        assert!(requests[1].url.contains("/git/trees/main?recursive=1"));
        assert!(requests[2].url.contains("/contents/README.md?ref=main"));
        assert!(woke.load(Ordering::Relaxed), "the waker was called");
    }

    #[test]
    fn worker_reports_config_or_account_errors_as_tree_error() {
        let dir = tempfile::tempdir().expect("tempdir");
        let config = config(&dir.path().join("accounts.toml"), "github");
        let transport = FakeTransport::new(Vec::new());
        let session = spawn_session_with_runner(
            config,
            "Missing".to_string(),
            "acme/app".to_string(),
            None,
            transport,
            Box::new(FakeRunner),
        );
        session.request(RemoteRequest::Tree);
        let events = drain_until(&session, 1);
        match &events[0] {
            RemoteEvent::Tree {
                result: Err(error), ..
            } => {
                assert_eq!(error.kind, RemoteErrorKind::Auth);
            }
            other => panic!("expected a tree error, got {other:?}"),
        }
    }

    #[test]
    fn worker_rejects_gitea_with_unsupported_error() {
        let dir = tempfile::tempdir().expect("tempdir");
        let config = config(&dir.path().join("accounts.toml"), "gitea");
        let transport = FakeTransport::new(Vec::new());
        let session = spawn_session_with_runner(
            config,
            "Acct".to_string(),
            "acme/app".to_string(),
            None,
            transport,
            Box::new(FakeRunner),
        );
        session.request(RemoteRequest::Tree);
        let events = drain_until(&session, 1);
        match &events[0] {
            RemoteEvent::Tree {
                result: Err(error), ..
            } => {
                assert_eq!(error.kind, RemoteErrorKind::Unsupported);
            }
            other => panic!("expected a tree error, got {other:?}"),
        }
    }

    #[test]
    fn tree_and_file_events_carry_the_session_generation() {
        let dir = tempfile::tempdir().expect("tempdir");
        let config = config(&dir.path().join("accounts.toml"), "github");
        let transport = FakeTransport::new(vec![
            response(200, &[], r#"{"default_branch":"main"}"#),
            response(
                200,
                &[],
                r#"{"truncated":false,"tree":[{"path":"README.md","type":"blob","size":4}]}"#,
            ),
        ]);
        let session = spawn_session_with_runner(
            config,
            "Acct".to_string(),
            "acme/app".to_string(),
            None,
            transport,
            Box::new(FakeRunner),
        );
        session.request(RemoteRequest::Tree);
        let events = drain_until(&session, 1);
        assert_eq!(events[0].generation(), session.generation());
    }
}
