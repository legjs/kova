//! Provider-agnostic REST backend for read-only remote repository browsing.
//!
//! GitHub and GitLab are implemented; Gitea is deliberately not yet supported
//! (callers show an honest error rather than an empty tree). All payloads are
//! parsed from `serde_json::Value` with explicit protocol errors on malformed
//! data, and every provider error body is passed through token redaction.

use std::sync::Arc;

use serde_json::Value;

use crate::files::{self, FileContent, MAX_BYTES};
use crate::history::ChangedFile;
use crate::remote_auth::{github_token, GitlabSession};
use crate::remote_http::{
    classify_status, encode_uri_component, header_value, redact, HttpRequest, HttpTransport,
    RemoteError, RemoteErrorKind,
};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RemoteMeta {
    pub default_branch: String,
    pub project_id: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RemoteTreeEntry {
    pub path: String,
    pub is_dir: bool,
    pub size: Option<u64>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RemoteTree {
    pub entries: Vec<RemoteTreeEntry>,
    pub branch: String,
    pub truncated: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RemoteSearchHit {
    pub path: String,
    pub line: Option<usize>,
    pub snippet: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RemoteSearchResult {
    pub hits: Vec<RemoteSearchHit>,
    pub truncated: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RemoteCommit {
    pub sha: String,
    pub short: String,
    pub author: String,
    pub when: String,
    pub summary: String,
    pub stats: Option<(u32, u32)>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RemoteCommitDetail {
    pub files: Vec<ChangedFile>,
    pub patches: Vec<Option<String>>,
    pub truncated: bool,
}

pub trait RemoteBackend: Send {
    fn metadata(&mut self) -> Result<RemoteMeta, RemoteError>;
    fn tree(&mut self, meta: &RemoteMeta) -> Result<RemoteTree, RemoteError>;
    fn file(&mut self, meta: &RemoteMeta, path: &str) -> Result<FileContent, RemoteError>;
    fn search(&mut self, meta: &RemoteMeta, query: &str)
        -> Result<RemoteSearchResult, RemoteError>;
    fn commits(
        &mut self,
        meta: &RemoteMeta,
        limit: usize,
    ) -> Result<Vec<RemoteCommit>, RemoteError>;
    fn commit_detail(
        &mut self,
        meta: &RemoteMeta,
        sha: &str,
    ) -> Result<RemoteCommitDetail, RemoteError>;
}

fn parse_error(detail: impl AsRef<str>) -> RemoteError {
    RemoteError::protocol(crate::i18n::fill(
        crate::i18n::t("远端返回的数据无法解析：{}"),
        &[crate::i18n::arg(&detail.as_ref())],
    ))
}

fn text_of(value: &Value, key: &str) -> Option<String> {
    value
        .get(key)
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|text| !text.is_empty())
        .map(str::to_string)
}

fn date_part(value: &str) -> String {
    let trimmed = value.trim();
    if trimmed.len() >= 10 && trimmed.is_char_boundary(10) {
        trimmed[..10].to_string()
    } else {
        trimmed.to_string()
    }
}

fn snippet_of(text: &str) -> String {
    text.split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .chars()
        .take(160)
        .collect()
}

fn ensure_ok(
    response: &crate::remote_http::HttpResponse,
    secrets: &[&str],
) -> Result<(), RemoteError> {
    if (200..300).contains(&response.status) {
        return Ok(());
    }
    let body = redact(&String::from_utf8_lossy(&response.body), secrets);
    let excerpt: String = body.trim().chars().take(240).collect();
    let mut message = format!("HTTP {}", response.status);
    if !excerpt.is_empty() {
        message.push_str(": ");
        message.push_str(&excerpt);
    }
    let kind = classify_status(response.status, &response.headers);
    Err(RemoteError::new(kind, message))
}

fn parse_json_response(
    response: &crate::remote_http::HttpResponse,
    secrets: &[&str],
) -> Result<Value, RemoteError> {
    ensure_ok(response, secrets)?;
    serde_json::from_slice(&response.body).map_err(|error| parse_error(error.to_string()))
}

fn github_repo_path(full_name: &str) -> String {
    full_name
        .split('/')
        .map(encode_uri_component)
        .collect::<Vec<_>>()
        .join("/")
}

fn encode_github_path(path: &str) -> String {
    path.split('/')
        .map(encode_uri_component)
        .collect::<Vec<_>>()
        .join("/")
}

fn metadata_default_branch(value: &Value) -> Result<String, RemoteError> {
    text_of(value, "default_branch")
        .ok_or_else(|| RemoteError::protocol(crate::i18n::t("远端仓库没有默认分支")))
}

// ---------------------------------------------------------------------------
// GitHub
// ---------------------------------------------------------------------------

struct GithubBackend {
    token: String,
    full_name: String,
    http: Arc<dyn HttpTransport>,
}

impl GithubBackend {
    fn get(
        &self,
        url: &str,
        accept: &str,
        max_bytes: Option<usize>,
    ) -> Result<crate::remote_http::HttpResponse, RemoteError> {
        let request = HttpRequest {
            url: url.to_string(),
            headers: vec![
                (
                    "Authorization".to_string(),
                    format!("Bearer {}", self.token),
                ),
                ("Accept".to_string(), accept.to_string()),
                ("X-GitHub-Api-Version".to_string(), "2022-11-28".to_string()),
            ],
            form: None,
            max_bytes,
        };
        self.http
            .send(&request)
            .map_err(|error| RemoteError::new(RemoteErrorKind::Network, error))
    }

    fn get_json(&self, url: &str, accept: &str) -> Result<Value, RemoteError> {
        let response = self.get(url, accept, None)?;
        parse_json_response(&response, &[&self.token])
    }

    fn repo(&self) -> String {
        github_repo_path(&self.full_name)
    }
}

impl RemoteBackend for GithubBackend {
    fn metadata(&mut self) -> Result<RemoteMeta, RemoteError> {
        let value = self.get_json(
            &format!("https://api.github.com/repos/{}", self.repo()),
            "application/vnd.github+json",
        )?;
        Ok(RemoteMeta {
            default_branch: metadata_default_branch(&value)?,
            project_id: None,
        })
    }

    fn tree(&mut self, meta: &RemoteMeta) -> Result<RemoteTree, RemoteError> {
        let url = format!(
            "https://api.github.com/repos/{}/git/trees/{}?recursive=1",
            self.repo(),
            encode_uri_component(&meta.default_branch)
        );
        let value = self.get_json(&url, "application/vnd.github+json")?;
        let entries = value
            .get("tree")
            .and_then(Value::as_array)
            .ok_or_else(|| parse_error("missing tree array"))?
            .iter()
            .filter_map(|item| {
                let path = text_of(item, "path")?;
                let kind = item.get("type").and_then(Value::as_str)?;
                let is_dir = match kind {
                    "tree" => true,
                    "blob" => false,
                    _ => return None,
                };
                Some(RemoteTreeEntry {
                    path,
                    is_dir,
                    size: item.get("size").and_then(Value::as_u64),
                })
            })
            .collect();
        Ok(RemoteTree {
            entries,
            branch: meta.default_branch.clone(),
            truncated: value
                .get("truncated")
                .and_then(Value::as_bool)
                .unwrap_or(false),
        })
    }

    fn file(&mut self, meta: &RemoteMeta, path: &str) -> Result<FileContent, RemoteError> {
        let url = format!(
            "https://api.github.com/repos/{}/contents/{}?ref={}",
            self.repo(),
            encode_github_path(path),
            encode_uri_component(&meta.default_branch)
        );
        let response = self.get(
            &url,
            "application/vnd.github.raw+json",
            Some(MAX_BYTES as usize + 1),
        )?;
        ensure_ok(&response, &[&self.token])?;
        Ok(files::content_from_bytes(
            &response.body,
            response.truncated,
        ))
    }

    fn search(
        &mut self,
        _meta: &RemoteMeta,
        query: &str,
    ) -> Result<RemoteSearchResult, RemoteError> {
        let query = query.trim();
        if query.is_empty() {
            return Ok(RemoteSearchResult {
                hits: Vec::new(),
                truncated: false,
            });
        }
        let url = format!(
            "https://api.github.com/search/code?q={}&per_page=100",
            encode_uri_component(&format!("repo:{} {query}", self.full_name))
        );
        let response = self.get(&url, "application/vnd.github.text-match+json", None)?;
        if response.status == 422 {
            let body = redact(&String::from_utf8_lossy(&response.body), &[&self.token]);
            return Err(RemoteError::new(RemoteErrorKind::Unsupported, body));
        }
        let value = parse_json_response(&response, &[&self.token])?;
        let items = value
            .get("items")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();
        let raw_len = items.len();
        let hits = items
            .iter()
            .take(100)
            .filter_map(|item| {
                let path = text_of(item, "path")?;
                let snippet = item
                    .get("text_matches")
                    .and_then(Value::as_array)
                    .and_then(|matches| matches.first())
                    .and_then(|first| text_of(first, "fragment"))
                    .map(|fragment| snippet_of(&fragment))
                    .unwrap_or_default();
                Some(RemoteSearchHit {
                    path,
                    line: None,
                    snippet,
                })
            })
            .collect::<Vec<_>>();
        let total = value
            .get("total_count")
            .and_then(Value::as_u64)
            .unwrap_or(raw_len as u64);
        let truncated = raw_len > hits.len()
            || total > hits.len() as u64
            || value
                .get("incomplete_results")
                .and_then(Value::as_bool)
                .unwrap_or(false);
        Ok(RemoteSearchResult { hits, truncated })
    }

    fn commits(
        &mut self,
        meta: &RemoteMeta,
        limit: usize,
    ) -> Result<Vec<RemoteCommit>, RemoteError> {
        let url = format!(
            "https://api.github.com/repos/{}/commits?sha={}&per_page={}",
            self.repo(),
            encode_uri_component(&meta.default_branch),
            limit
        );
        let value = self.get_json(&url, "application/vnd.github+json")?;
        let mut commits = Vec::new();
        for item in value
            .as_array()
            .ok_or_else(|| parse_error("commit list is not an array"))?
            .iter()
            .take(limit)
        {
            let Some(sha) = text_of(item, "sha") else {
                continue;
            };
            let commit = item.get("commit").cloned().unwrap_or(Value::Null);
            let author = commit
                .get("author")
                .and_then(|author| text_of(author, "name"))
                .or_else(|| {
                    item.get("author")
                        .and_then(|author| text_of(author, "login"))
                })
                .unwrap_or_default();
            let when = commit
                .get("author")
                .and_then(|author| text_of(author, "date"))
                .map(|date| date_part(&date))
                .unwrap_or_default();
            let summary = commit
                .get("message")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .lines()
                .next()
                .unwrap_or_default()
                .to_string();
            commits.push(RemoteCommit {
                short: sha.chars().take(7).collect(),
                sha,
                author,
                when,
                summary,
                stats: None,
            });
        }
        Ok(commits)
    }

    fn commit_detail(
        &mut self,
        _meta: &RemoteMeta,
        sha: &str,
    ) -> Result<RemoteCommitDetail, RemoteError> {
        let url = format!(
            "https://api.github.com/repos/{}/commits/{}",
            self.repo(),
            encode_uri_component(sha)
        );
        let value = self.get_json(&url, "application/vnd.github+json")?;
        let raw_files = value
            .get("files")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();
        let truncated = raw_files.len() >= 300;
        let mut files = Vec::new();
        let mut patches = Vec::new();
        for item in raw_files.iter().take(300) {
            let Some(path) = text_of(item, "filename") else {
                continue;
            };
            let added = item.get("additions").and_then(Value::as_u64).unwrap_or(0) as u32;
            let deleted = item.get("deletions").and_then(Value::as_u64).unwrap_or(0) as u32;
            let patch = item
                .get("patch")
                .and_then(Value::as_str)
                .filter(|patch| !patch.is_empty())
                .map(str::to_string);
            files.push(ChangedFile {
                path,
                added,
                deleted,
            });
            patches.push(patch);
        }
        Ok(RemoteCommitDetail {
            files,
            patches,
            truncated,
        })
    }
}

// ---------------------------------------------------------------------------
// GitLab
// ---------------------------------------------------------------------------

struct GitlabBackend {
    session: GitlabSession,
    full_name: String,
}

impl GitlabBackend {
    fn project_id(meta: &RemoteMeta) -> Result<&str, RemoteError> {
        meta.project_id
            .as_deref()
            .ok_or_else(|| parse_error("missing GitLab project id"))
    }

    fn get(
        &mut self,
        api_path: &str,
        query: &[(&str, &str)],
        max_bytes: Option<usize>,
    ) -> Result<crate::remote_http::HttpResponse, RemoteError> {
        self.session.get(api_path, query, max_bytes)
    }

    fn ensure_ok(&self, response: &crate::remote_http::HttpResponse) -> Result<(), RemoteError> {
        if (200..300).contains(&response.status) {
            return Ok(());
        }
        let body = self
            .session
            .redact(&String::from_utf8_lossy(&response.body));
        let excerpt: String = body.trim().chars().take(240).collect();
        let mut message = format!("HTTP {}", response.status);
        if !excerpt.is_empty() {
            message.push_str(": ");
            message.push_str(&excerpt);
        }
        Err(RemoteError::new(
            classify_status(response.status, &response.headers),
            message,
        ))
    }

    fn get_json(&mut self, api_path: &str, query: &[(&str, &str)]) -> Result<Value, RemoteError> {
        let response = self.get(api_path, query, Some(16 * 1024 * 1024))?;
        self.ensure_ok(&response)?;
        serde_json::from_slice(&response.body).map_err(|error| parse_error(error.to_string()))
    }

    fn file_path(&self, project_id: &str, suffix: &str) -> String {
        format!("/projects/{project_id}{suffix}")
    }
}

fn diff_counts(patch: &str) -> (u32, u32) {
    let mut added = 0u32;
    let mut deleted = 0u32;
    for line in patch.lines() {
        if line.starts_with("+++") || line.starts_with("---") {
            continue;
        }
        if line.starts_with('+') {
            added += 1;
        } else if line.starts_with('-') {
            deleted += 1;
        }
    }
    (added, deleted)
}

fn gitlab_search_unsupported(status: u16, body: &str) -> bool {
    if !matches!(status, 400 | 403 | 404 | 422) {
        return false;
    }
    let lower = body.to_ascii_lowercase();
    lower.contains("not supported")
        || lower.contains("unsupported")
        || lower.contains("disabled")
        || lower.contains("elasticsearch")
        || lower.contains("advanced search")
}

impl RemoteBackend for GitlabBackend {
    fn metadata(&mut self) -> Result<RemoteMeta, RemoteError> {
        let path = format!("/projects/{}", encode_uri_component(&self.full_name));
        let value = self.get_json(&path, &[])?;
        let project_id = value
            .get("id")
            .and_then(|id| {
                id.as_u64()
                    .map(|number| number.to_string())
                    .or_else(|| id.as_str().map(str::to_string))
            })
            .ok_or_else(|| parse_error("missing GitLab project id"))?;
        Ok(RemoteMeta {
            default_branch: metadata_default_branch(&value)?,
            project_id: Some(project_id),
        })
    }

    fn tree(&mut self, meta: &RemoteMeta) -> Result<RemoteTree, RemoteError> {
        let project_id = Self::project_id(meta)?.to_string();
        let path = self.file_path(&project_id, "/repository/tree");
        let mut entries = Vec::new();
        let mut truncated = false;
        for page in 1..=100 {
            let page_text = page.to_string();
            let response = self.get(
                &path,
                &[
                    ("ref", &meta.default_branch),
                    ("recursive", "true"),
                    ("per_page", "100"),
                    ("page", &page_text),
                ],
                Some(16 * 1024 * 1024),
            )?;
            self.ensure_ok(&response)?;
            let value: Value = serde_json::from_slice(&response.body)
                .map_err(|error| parse_error(error.to_string()))?;
            let items = value
                .as_array()
                .ok_or_else(|| parse_error("GitLab tree is not an array"))?;
            for item in items {
                let Some(entry_path) = text_of(item, "path") else {
                    continue;
                };
                let kind = item.get("type").and_then(Value::as_str).unwrap_or("");
                let is_dir = match kind {
                    "tree" => true,
                    "blob" => false,
                    _ => continue,
                };
                entries.push(RemoteTreeEntry {
                    path: entry_path,
                    is_dir,
                    size: item.get("size").and_then(Value::as_u64),
                });
            }
            let next = header_value(&response, "x-next-page")
                .map(str::trim)
                .unwrap_or_default();
            if next.is_empty() {
                break;
            }
            if page == 100 {
                truncated = true;
                break;
            }
        }
        Ok(RemoteTree {
            entries,
            branch: meta.default_branch.clone(),
            truncated,
        })
    }

    fn file(&mut self, meta: &RemoteMeta, path: &str) -> Result<FileContent, RemoteError> {
        let project_id = Self::project_id(meta)?.to_string();
        let api_path = self.file_path(
            &project_id,
            &format!("/repository/files/{}/raw", encode_uri_component(path)),
        );
        let response = self.get(
            &api_path,
            &[("ref", &meta.default_branch)],
            Some(MAX_BYTES as usize + 1),
        )?;
        self.ensure_ok(&response)?;
        Ok(files::content_from_bytes(
            &response.body,
            response.truncated,
        ))
    }

    fn search(
        &mut self,
        meta: &RemoteMeta,
        query: &str,
    ) -> Result<RemoteSearchResult, RemoteError> {
        let query = query.trim();
        if query.is_empty() {
            return Ok(RemoteSearchResult {
                hits: Vec::new(),
                truncated: false,
            });
        }
        let project_id = Self::project_id(meta)?.to_string();
        let api_path = self.file_path(&project_id, "/search");
        let response = self.get(
            &api_path,
            &[("scope", "blobs"), ("search", query), ("per_page", "100")],
            Some(16 * 1024 * 1024),
        )?;
        let body_text = String::from_utf8_lossy(&response.body).to_string();
        if gitlab_search_unsupported(response.status, &body_text) {
            return Err(RemoteError::new(
                RemoteErrorKind::Unsupported,
                crate::i18n::t("此服务器不支持内容搜索").to_string(),
            ));
        }
        self.ensure_ok(&response)?;
        let value: Value = serde_json::from_slice(&response.body)
            .map_err(|error| parse_error(error.to_string()))?;
        let items = value
            .as_array()
            .ok_or_else(|| parse_error("GitLab search is not an array"))?;
        let raw_len = items.len();
        let hits = items
            .iter()
            .take(100)
            .filter_map(|item| {
                let path = text_of(item, "path")?;
                let line = item
                    .get("startline")
                    .and_then(Value::as_u64)
                    .map(|line| line as usize);
                let snippet = item
                    .get("data")
                    .and_then(Value::as_str)
                    .map(snippet_of)
                    .unwrap_or_default();
                Some(RemoteSearchHit {
                    path,
                    line,
                    snippet,
                })
            })
            .collect::<Vec<_>>();
        Ok(RemoteSearchResult {
            hits,
            truncated: raw_len >= 100,
        })
    }

    fn commits(
        &mut self,
        meta: &RemoteMeta,
        limit: usize,
    ) -> Result<Vec<RemoteCommit>, RemoteError> {
        let project_id = Self::project_id(meta)?.to_string();
        let api_path = self.file_path(&project_id, "/repository/commits");
        let limit_text = limit.to_string();
        let value = self.get_json(
            &api_path,
            &[
                ("ref_name", &meta.default_branch),
                ("per_page", &limit_text),
                ("with_stats", "true"),
            ],
        )?;
        let mut commits = Vec::new();
        for item in value
            .as_array()
            .ok_or_else(|| parse_error("GitLab commits is not an array"))?
            .iter()
            .take(limit)
        {
            let Some(sha) = text_of(item, "id") else {
                continue;
            };
            let short = text_of(item, "short_id").unwrap_or_else(|| sha.chars().take(7).collect());
            let author = text_of(item, "author_name").unwrap_or_default();
            let when = text_of(item, "authored_date")
                .map(|date| date_part(&date))
                .unwrap_or_default();
            let summary = text_of(item, "title")
                .or_else(|| {
                    item.get("message")
                        .and_then(Value::as_str)
                        .and_then(|message| message.lines().next())
                        .map(str::to_string)
                })
                .unwrap_or_default();
            let stats = item.get("stats").and_then(|stats| {
                let additions = stats.get("additions")?.as_u64()? as u32;
                let deletions = stats.get("deletions")?.as_u64()? as u32;
                Some((additions, deletions))
            });
            commits.push(RemoteCommit {
                sha,
                short,
                author,
                when,
                summary,
                stats,
            });
        }
        Ok(commits)
    }

    fn commit_detail(
        &mut self,
        meta: &RemoteMeta,
        sha: &str,
    ) -> Result<RemoteCommitDetail, RemoteError> {
        let project_id = Self::project_id(meta)?.to_string();
        let api_path = self.file_path(
            &project_id,
            &format!("/repository/commits/{}/diff", encode_uri_component(sha)),
        );
        let value = self.get_json(&api_path, &[])?;
        let items = value
            .as_array()
            .ok_or_else(|| parse_error("GitLab diff is not an array"))?;
        let truncated = items.len() > 300;
        let mut files = Vec::new();
        let mut patches = Vec::new();
        for item in items.iter().take(300) {
            let old_path = text_of(item, "old_path").unwrap_or_default();
            let new_path = text_of(item, "new_path").unwrap_or_default();
            let deleted_file = item
                .get("deleted_file")
                .and_then(Value::as_bool)
                .unwrap_or(false);
            let path = if deleted_file || new_path.is_empty() {
                old_path
            } else {
                new_path
            };
            if path.is_empty() {
                continue;
            }
            let too_large = item
                .get("too_large")
                .and_then(Value::as_bool)
                .unwrap_or(false);
            let patch = if too_large {
                None
            } else {
                item.get("diff")
                    .and_then(Value::as_str)
                    .filter(|diff| !diff.is_empty())
                    .map(str::to_string)
            };
            let (added, deleted) = patch.as_deref().map(diff_counts).unwrap_or((0, 0));
            files.push(ChangedFile {
                path,
                added,
                deleted,
            });
            patches.push(patch);
        }
        Ok(RemoteCommitDetail {
            files,
            patches,
            truncated,
        })
    }
}

/// The rows the remote tree shows: every open directory's direct children,
/// in tree order, directories before files then names in order -- the same
/// shape the local tree's rows have, so one renderer draws both.
pub fn flatten_remote_tree(
    entries: &[RemoteTreeEntry],
    expanded: &std::collections::HashSet<String>,
) -> Vec<crate::files::Row> {
    let mut rows = Vec::new();
    walk_remote(entries, "", 0, expanded, &mut rows);
    // The rows of deeper directories are appended as their parents are
    // found, so a parent's children follow it even when another directory
    // was opened in between -- the same fix the local flatten applies.
    let mut index = 0;
    while index < rows.len() {
        let (depth, path, is_open) = {
            let row = &rows[index];
            (
                row.depth,
                row.entry.path.clone(),
                row.expanded && row.entry.is_dir,
            )
        };
        index += 1;
        if is_open {
            let at = rows.len();
            walk_remote(entries, &path, depth + 1, expanded, &mut rows);
            let children: Vec<crate::files::Row> = rows.drain(at..).collect();
            let insert = rows[index..]
                .iter()
                .position(|row| row.depth <= depth)
                .map(|offset| index + offset)
                .unwrap_or(rows.len());
            rows.splice(insert..insert, children);
        }
    }
    rows
}

fn walk_remote(
    entries: &[RemoteTreeEntry],
    parent: &str,
    depth: usize,
    expanded: &std::collections::HashSet<String>,
    rows: &mut Vec<crate::files::Row>,
) {
    for entry in direct_children(entries, parent) {
        let name = entry
            .path
            .rsplit('/')
            .next()
            .unwrap_or(&entry.path)
            .to_string();
        let is_open = entry.is_dir && expanded.contains(&entry.path);
        rows.push(crate::files::Row {
            depth,
            expanded: is_open,
            entry: crate::files::Entry {
                name,
                path: entry.path.clone(),
                is_dir: entry.is_dir,
            },
        });
    }
}

/// The entries whose direct parent is `parent` (the root's are `""`).
fn direct_children(entries: &[RemoteTreeEntry], parent: &str) -> Vec<RemoteTreeEntry> {
    let mut children: Vec<RemoteTreeEntry> = entries
        .iter()
        .filter(|entry| parent_of(&entry.path) == parent)
        .cloned()
        .collect();
    children.sort_by(|a, b| {
        b.is_dir.cmp(&a.is_dir).then_with(|| {
            let name = |entry: &RemoteTreeEntry| {
                entry
                    .path
                    .rsplit('/')
                    .next()
                    .unwrap_or(&entry.path)
                    .to_lowercase()
            };
            name(a).cmp(&name(b))
        })
    });
    children
}

fn parent_of(path: &str) -> &str {
    path.rsplit_once('/')
        .map(|(parent, _)| parent)
        .unwrap_or("")
}

/// The repository's README among remote tree entries: top-level only, as
/// GitHub's own page opens -- the remote twin of `files::find_readme`.
pub fn find_readme_in_entries(entries: &[RemoteTreeEntry]) -> Option<String> {
    let mut candidates: Vec<&RemoteTreeEntry> = entries
        .iter()
        .filter(|entry| !entry.is_dir && parent_of(&entry.path).is_empty())
        .filter(|entry| {
            let lower = entry
                .path
                .rsplit('/')
                .next()
                .unwrap_or(&entry.path)
                .to_lowercase();
            lower.starts_with("readme") && (lower == "readme" || lower.contains('.'))
        })
        .collect();
    candidates.sort_by_key(|entry| {
        let lower = entry.path.to_lowercase();
        if lower.ends_with(".md") || lower.ends_with(".markdown") {
            3
        } else if lower.ends_with(".rst") {
            2
        } else {
            1
        }
    });
    candidates
        .into_iter()
        .next()
        .map(|entry| entry.path.clone())
}

pub fn github_backend(
    account: &gitwho::config::Account,
    full_name: &str,
    runner: &dyn gitwho::sources::Runner,
    http: Arc<dyn HttpTransport>,
) -> Result<Box<dyn RemoteBackend>, RemoteError> {
    let token = github_token(account, runner)?;
    Ok(Box::new(GithubBackend {
        token,
        full_name: full_name.to_string(),
        http,
    }))
}

pub fn gitlab_backend(
    account: &gitwho::config::Account,
    full_name: &str,
    runner: &dyn gitwho::sources::Runner,
    http: Arc<dyn HttpTransport>,
) -> Result<Box<dyn RemoteBackend>, RemoteError> {
    let session = GitlabSession::open(account, runner, http)?;
    Ok(Box::new(GitlabBackend {
        session,
        full_name: full_name.to_string(),
    }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::{HashMap, VecDeque};
    use std::sync::{Arc, Mutex};

    use gitwho::config::Account;
    use gitwho::provider::Provider;
    use gitwho::sources::{Captured, MapRunner};

    use crate::files::FileContent;
    use crate::remote_http::{HttpRequest, HttpResponse, RemoteErrorKind};

    struct FakeTransport {
        replies: Mutex<VecDeque<Result<HttpResponse, String>>>,
        requests: Mutex<Vec<HttpRequest>>,
    }

    impl FakeTransport {
        fn new(replies: Vec<HttpResponse>) -> Arc<Self> {
            Arc::new(Self {
                replies: Mutex::new(replies.into_iter().map(Ok).collect()),
                requests: Mutex::new(Vec::new()),
            })
        }
        fn failing(error: &str) -> Arc<Self> {
            Arc::new(Self {
                replies: Mutex::new(vec![Err(error.to_string())].into()),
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
                .unwrap_or_else(|| Err("no fake reply".to_string()))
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

    fn account(provider: Provider) -> Account {
        Account {
            name: "Acct".to_string(),
            provider,
            login: if provider == Provider::Github {
                "octocat"
            } else {
                "acme"
            }
            .to_string(),
            url: if provider == Provider::Github {
                None
            } else {
                Some("https://gitlab.example.test".to_string())
            },
            email: "acct@example.test".to_string(),
            ssh_key: None,
            git_name: None,
            match_patterns: Vec::new(),
            paths: Vec::new(),
        }
    }

    fn github_runner() -> MapRunner {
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
        MapRunner::new(replies)
    }

    fn gitlab_runner() -> MapRunner {
        let mut replies = HashMap::new();
        replies.insert(
            MapRunner::key("git", &["credential-osxkeychain", "get"]),
            Captured {
                success: true,
                stdout: "username=acme\npassword=pat-secret\n".to_string(),
                stderr: String::new(),
            },
        );
        MapRunner::new(replies)
    }

    fn github_backend_with(transport: Arc<dyn HttpTransport>) -> Box<dyn RemoteBackend> {
        let runner = github_runner();
        github_backend(&account(Provider::Github), "acme/app", &runner, transport).unwrap()
    }

    fn gitlab_backend_with(transport: Arc<dyn HttpTransport>) -> Box<dyn RemoteBackend> {
        let runner = gitlab_runner();
        // metadata resolves project id 42; scripted callers should include it.
        gitlab_backend(&account(Provider::Gitlab), "acme/app", &runner, transport).unwrap()
    }

    fn gitlab_meta() -> RemoteMeta {
        RemoteMeta {
            default_branch: "main".to_string(),
            project_id: Some("42".to_string()),
        }
    }

    #[test]
    fn flatten_remote_tree_expands_directories_sorted_dirs_first() {
        let entries = vec![
            RemoteTreeEntry {
                path: "z.txt".to_string(),
                is_dir: false,
                size: None,
            },
            RemoteTreeEntry {
                path: "src".to_string(),
                is_dir: true,
                size: None,
            },
            RemoteTreeEntry {
                path: "Readme.md".to_string(),
                is_dir: false,
                size: None,
            },
            RemoteTreeEntry {
                path: "src/zz.rs".to_string(),
                is_dir: false,
                size: None,
            },
            RemoteTreeEntry {
                path: "src/aa.rs".to_string(),
                is_dir: false,
                size: None,
            },
            RemoteTreeEntry {
                path: "src/sub".to_string(),
                is_dir: true,
                size: None,
            },
            RemoteTreeEntry {
                path: "src/sub/x.rs".to_string(),
                is_dir: false,
                size: None,
            },
        ];
        let mut expanded = std::collections::HashSet::new();
        expanded.insert("src".to_string());
        let rows = flatten_remote_tree(&entries, &expanded);
        let rows: Vec<(usize, &str, bool)> = rows
            .iter()
            .map(|row| (row.depth, row.entry.path.as_str(), row.entry.is_dir))
            .collect();
        assert_eq!(
            rows,
            vec![
                (0, "src", true),
                (1, "src/sub", true),
                (1, "src/aa.rs", false),
                (1, "src/zz.rs", false),
                (0, "Readme.md", false),
                (0, "z.txt", false),
            ],
            "directories come first, then names; a closed directory hides its children"
        );
        expanded.insert("src/sub".to_string());
        let rows = flatten_remote_tree(&entries, &expanded);
        assert!(
            rows.iter().any(|row| row.entry.path == "src/sub/x.rs"),
            "opening the directory shows its child"
        );
    }

    #[test]
    fn github_tree_parses_entries_and_truncated() {
        let transport = FakeTransport::new(vec![response(
            200,
            &[],
            r#"{
                "sha":"root",
                "truncated":true,
                "tree":[
                    {"path":"src","type":"tree","sha":"t1"},
                    {"path":"src/main.rs","type":"blob","size":123},
                    {"path":"README.md","type":"blob","size":10}
                ]
            }"#,
        )]);
        let mut backend = github_backend_with(transport.clone());
        let meta = RemoteMeta {
            default_branch: "feature/x".to_string(),
            project_id: None,
        };
        let tree = backend.tree(&meta).unwrap();
        assert!(tree.truncated);
        assert_eq!(tree.branch, "feature/x");
        assert_eq!(
            tree.entries,
            vec![
                RemoteTreeEntry {
                    path: "src".to_string(),
                    is_dir: true,
                    size: None
                },
                RemoteTreeEntry {
                    path: "src/main.rs".to_string(),
                    is_dir: false,
                    size: Some(123)
                },
                RemoteTreeEntry {
                    path: "README.md".to_string(),
                    is_dir: false,
                    size: Some(10)
                }
            ]
        );
        let requests = transport.requests();
        assert!(requests[0]
            .url
            .contains("/repos/acme/app/git/trees/feature%2Fx?recursive=1"));
        assert!(requests[0]
            .headers
            .iter()
            .any(|(name, value)| name == "Authorization" && value == "Bearer gho_test_token"));
    }

    #[test]
    fn gitlab_tree_follows_pagination_and_caps_pages() {
        let transport = FakeTransport::new(vec![
            response(
                200,
                &[("X-Next-Page", "2")],
                r#"[{"path":"src","type":"tree"},{"path":"README.md","type":"blob"}]"#,
            ),
            response(200, &[], r#"[{"path":"src/lib.rs","type":"blob"}]"#),
        ]);
        let mut backend = gitlab_backend_with(transport.clone());
        let tree = backend.tree(&gitlab_meta()).unwrap();
        assert!(!tree.truncated);
        assert_eq!(tree.branch, "main");
        assert_eq!(tree.entries.len(), 3);
        let requests = transport.requests();
        assert!(requests[0].url.contains("/projects/42/repository/tree"));
        assert!(requests[0].url.contains("recursive=true"));
        assert!(requests[0].url.contains("page=1"));
        assert!(requests[1].url.contains("page=2"));

        // Hard cap: 100 pages with a next-page header each time stops at 100
        // and marks the tree truncated instead of looping forever.
        let mut replies = Vec::new();
        for page in 1..=100 {
            replies.push(response(
                200,
                &[("X-Next-Page", &(page + 1).to_string())],
                r#"[{"path":"f","type":"blob"}]"#,
            ));
        }
        let transport = FakeTransport::new(replies);
        let mut backend = gitlab_backend_with(transport);
        let tree = backend.tree(&gitlab_meta()).unwrap();
        assert!(tree.truncated);
    }

    #[test]
    fn file_paths_and_branches_are_percent_encoded() {
        let transport = FakeTransport::new(vec![
            response(200, &[], "hello"),
            response(200, &[], "hello"),
        ]);
        let mut github = github_backend_with(transport.clone());
        let meta = RemoteMeta {
            default_branch: "feat/a b#?".to_string(),
            project_id: None,
        };
        let content = github.file(&meta, "dir/中文 #?.txt").unwrap();
        assert_eq!(
            content,
            FileContent::Text {
                lines: vec!["hello".to_string()],
                truncated: false
            }
        );
        let requests = transport.requests();
        assert!(requests[0]
            .url
            .contains("dir/%E4%B8%AD%E6%96%87%20%23%3F.txt"));
        assert!(requests[0].url.contains("ref=feat%2Fa%20b%23%3F"));
        // The raw body was a file with no trailing newline: one line.
        // (No newline means one line in FileContent.)

        let transport = FakeTransport::new(vec![response(200, &[], "hello")]);
        let mut gitlab = gitlab_backend_with(transport.clone());
        gitlab.file(&gitlab_meta(), "dir/中文 #?.txt").unwrap();
        let requests = transport.requests();
        assert!(requests[0]
            .url
            .contains("/projects/42/repository/files/dir%2F%E4%B8%AD%E6%96%87%20%23%3F.txt/raw"));
        assert!(requests[0].url.contains("ref=main"));
    }

    #[test]
    fn github_search_parses_snippets_and_truncates_at_100() {
        let items: Vec<String> = (0..100)
            .map(|i| {
                format!(
                    r#"{{"path":"src/file{i}.rs","text_matches":[{{"fragment":"needle line {i}"}}]}}"#
                )
            })
            .collect();
        let body = format!(
            r#"{{"total_count":120,"incomplete_results":true,"items":[{}]}}"#,
            items.join(",")
        );
        let transport = FakeTransport::new(vec![response(200, &[], &body)]);
        let mut backend = github_backend_with(transport.clone());
        let meta = RemoteMeta {
            default_branch: "main".to_string(),
            project_id: None,
        };
        let result = backend.search(&meta, "needle").unwrap();
        assert_eq!(result.hits.len(), 100);
        assert!(result.truncated);
        assert_eq!(result.hits[0].path, "src/file0.rs");
        assert_eq!(result.hits[0].line, None);
        assert!(result.hits[0].snippet.contains("needle line 0"));
        let requests = transport.requests();
        assert!(requests[0].url.contains("/search/code"));
        assert!(requests[0].url.contains("repo%3Aacme%2Fapp"));
        assert!(requests[0].url.contains("q="));
    }

    #[test]
    fn gitlab_search_maps_unsupported_to_unsupported_error() {
        let transport = FakeTransport::new(vec![response(
            400,
            &[],
            r#"{"message":"Scope blobs is not supported on this server"}"#,
        )]);
        let mut backend = gitlab_backend_with(transport);
        let error = backend.search(&gitlab_meta(), "needle").unwrap_err();
        assert_eq!(error.kind, RemoteErrorKind::Unsupported);
        assert!(!error.message.is_empty());
    }

    #[test]
    fn commits_map_stats_and_dates() {
        let github_transport = FakeTransport::new(vec![response(
            200,
            &[],
            r#"[{"sha":"abcdef123456","commit":{"author":{"name":"Ada","date":"2026-12-01T10:02:03Z"},"message":"fix: one\n\ndetail"}}]"#,
        )]);
        let mut github = github_backend_with(github_transport);
        let commits = github
            .commits(
                &RemoteMeta {
                    default_branch: "main".to_string(),
                    project_id: None,
                },
                60,
            )
            .unwrap();
        assert_eq!(commits.len(), 1);
        assert_eq!(commits[0].sha, "abcdef123456");
        assert_eq!(commits[0].short, "abcdef1");
        assert_eq!(commits[0].author, "Ada");
        assert_eq!(commits[0].when, "2026-12-01");
        assert_eq!(commits[0].summary, "fix: one");
        assert_eq!(commits[0].stats, None);

        let gitlab_transport = FakeTransport::new(vec![response(
            200,
            &[],
            r#"[{"id":"1234567890","short_id":"1234567","author_name":"Ada","authored_date":"2026-12-02T01:00:00Z","title":"feat: two","stats":{"additions":7,"deletions":2,"total":9}}]"#,
        )]);
        let mut gitlab = gitlab_backend_with(gitlab_transport);
        let commits = gitlab.commits(&gitlab_meta(), 60).unwrap();
        assert_eq!(commits[0].sha, "1234567890");
        assert_eq!(commits[0].short, "1234567");
        assert_eq!(commits[0].when, "2026-12-02");
        assert_eq!(commits[0].summary, "feat: two");
        assert_eq!(commits[0].stats, Some((7, 2)));
    }

    #[test]
    fn github_commit_detail_maps_files_and_missing_patches() {
        let transport = FakeTransport::new(vec![response(
            200,
            &[],
            r#"{"sha":"abc","files":[
                {"filename":"src/a.rs","additions":3,"deletions":1,"patch":"@@ -1 +1,3 @@\n-old\n+new"},
                {"filename":"assets/logo.png","additions":0,"deletions":0}
            ]}"#,
        )]);
        let mut backend = github_backend_with(transport);
        let detail = backend
            .commit_detail(
                &RemoteMeta {
                    default_branch: "main".to_string(),
                    project_id: None,
                },
                "abc",
            )
            .unwrap();
        assert_eq!(detail.files.len(), 2);
        assert_eq!(detail.files[0].path, "src/a.rs");
        assert_eq!(detail.files[0].added, 3);
        assert_eq!(detail.files[0].deleted, 1);
        assert!(detail.patches[0].is_some());
        assert_eq!(detail.files[1].path, "assets/logo.png");
        assert!(detail.patches[1].is_none());
        assert!(!detail.truncated);
    }

    #[test]
    fn gitlab_commit_detail_maps_diffs_and_too_large() {
        let transport = FakeTransport::new(vec![response(
            200,
            &[],
            r#"[
                {"old_path":"src/old.rs","new_path":"src/new.rs","new_file":false,"renamed_file":true,"deleted_file":false,"diff":"@@ -1 +1,2 @@\n-old\n+new\n+more"},
                {"old_path":"big.bin","new_path":"big.bin","new_file":false,"renamed_file":false,"deleted_file":false,"too_large":true,"diff":""},
                {"old_path":"old.txt","new_path":"old.txt","new_file":false,"renamed_file":false,"deleted_file":true,"diff":"@@ -1 +0,0 @@\n-gone"}
            ]"#,
        )]);
        let mut backend = gitlab_backend_with(transport);
        let detail = backend.commit_detail(&gitlab_meta(), "abc").unwrap();
        assert_eq!(detail.files.len(), 3);
        assert_eq!(detail.files[0].path, "src/new.rs");
        assert_eq!(detail.files[0].added, 2);
        assert_eq!(detail.files[0].deleted, 1);
        assert!(detail.patches[0].is_some());
        assert_eq!(detail.files[1].path, "big.bin");
        assert!(detail.patches[1].is_none());
        assert_eq!(detail.files[2].path, "old.txt");
        assert_eq!(detail.files[2].deleted, 1);
    }

    #[test]
    fn malformed_payload_is_protocol_error_not_panic() {
        let transport = FakeTransport::new(vec![response(200, &[], "not json")]);
        let mut backend = github_backend_with(transport);
        let error = backend.metadata().unwrap_err();
        assert_eq!(error.kind, RemoteErrorKind::Protocol);
    }

    #[test]
    fn network_error_is_a_network_error() {
        let transport = FakeTransport::failing("connection refused");
        let mut backend = github_backend_with(transport);
        let error = backend.metadata().unwrap_err();
        assert_eq!(error.kind, RemoteErrorKind::Network);
        assert!(error.message.contains("connection refused"));
    }

    #[test]
    fn provider_errors_redact_the_token() {
        let transport = FakeTransport::new(vec![response(
            401,
            &[],
            "bad token gho_test_token for acme",
        )]);
        let mut backend = github_backend_with(transport);
        let error = backend.metadata().unwrap_err();
        assert_eq!(error.kind, RemoteErrorKind::Auth);
        assert!(!error.message.contains("gho_test_token"));
    }
}
