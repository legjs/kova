//! Read Git commit history and lay out its relationships as lanes for the graph view.

use std::collections::HashMap;
use std::fmt;
use std::path::Path;
use std::process::Command;

pub const MAX_COMMITS: usize = 100_000;

#[derive(Clone, Debug)]
pub struct Commit {
    pub hash: String,
    pub parents: Vec<String>,
    pub author: String,
    pub date: String,
    pub subject: String,
    pub refs: Vec<String>,
}

/// A row's commit lane and connecting edges. Straight edges keep the same lane;
/// incoming edges end at `lane`, and outgoing edges start at `lane`.
#[derive(Debug)]
pub struct RowLayout {
    pub lane: usize,
    pub edges: Vec<(usize, usize)>,
}

#[derive(Debug)]
pub struct History {
    pub commits: Vec<Commit>,
    pub rows: Vec<RowLayout>,
    pub lanes: usize,
    pub truncated: bool,
}

#[derive(Debug)]
pub enum HistoryError {
    NotARepository,
    Git(String),
}

impl fmt::Display for HistoryError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NotARepository => f.write_str("不是 Git 仓库；请选择有效的 Git 仓库目录"),
            Self::Git(message) => {
                // Translate known failures completely; an unknown diagnostic must
                // not become an English tail on a Chinese sentence (R8).
                let chinese = if message.contains("bad object") {
                    "仓库引用或对象无效；请在终端运行 git fsck 检查仓库，必要时从备份恢复或重新克隆"
                } else if message.contains("detected dubious ownership") {
                    "仓库所有者与当前用户不一致；请确认仓库可信后，在终端将该路径加入 Git 的 safe.directory 配置"
                } else if message.contains("Permission denied") {
                    "没有读取仓库的权限；请检查仓库目录和 .git 中各文件的读取权限"
                } else if message.contains("No such file or directory") {
                    "找不到 Git 或仓库路径；请确认 Git 已安装且仓库路径仍然存在"
                } else if message == "提交记录不是有效的 UTF-8" {
                    "提交记录不是有效的 UTF-8；请检查仓库提交记录的字符编码"
                } else if message.starts_with("第 ") && message.ends_with(" 行提交记录格式无效")
                {
                    "提交记录格式无效；请更新 Git 后重试"
                } else {
                    "读取 Git 历史时出了问题"
                };
                f.write_str(chinese)
            }
        }
    }
}

impl std::error::Error for HistoryError {}

/// Read at most `max` commits. Reaching the limit is conservatively marked as truncated.
pub fn load(repo: &Path, max: usize) -> Result<History, HistoryError> {
    let output = Command::new("git")
        .arg("-C")
        .arg(repo)
        .args(["log", "--no-show-signature", "--all", "--date-order"])
        .arg(format!("--max-count={max}"))
        .arg("--pretty=format:%H%x01%P%x01%an%x01%aI%x01%s%x01%D")
        .env("LC_ALL", "C")
        .output()
        .map_err(|err| HistoryError::Git(err.to_string()))?;
    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        return Err(if stderr.contains("not a git repository") {
            HistoryError::NotARepository
        } else {
            HistoryError::Git(stderr.trim().to_string())
        });
    }
    let text = String::from_utf8(output.stdout)
        .map_err(|_| HistoryError::Git("提交记录不是有效的 UTF-8".into()))?;
    let mut history = layout(parse(&text)?);
    history.truncated = history.commits.len() == max;
    Ok(history)
}

fn parse(text: &str) -> Result<Vec<Commit>, HistoryError> {
    let mut commits = Vec::new();
    for (line_number, line) in text.lines().enumerate() {
        if line.is_empty() {
            continue;
        }
        let fields: Vec<&str> = line.split('\x01').collect();
        if fields.len() != 6 {
            return Err(HistoryError::Git(format!(
                "第 {} 行提交记录格式无效",
                line_number + 1
            )));
        }
        let refs = fields[5]
            .split(", ")
            .filter(|r| !r.is_empty())
            .map(|r| r.strip_prefix("HEAD -> ").unwrap_or(r))
            .map(|r| r.strip_prefix("tag: ").unwrap_or(r))
            .map(str::to_string)
            .collect();
        commits.push(Commit {
            hash: fields[0].to_string(),
            parents: fields[1].split_whitespace().map(str::to_string).collect(),
            author: fields[2].to_string(),
            date: fields[3].to_string(),
            subject: fields[4].to_string(),
            refs,
        });
    }
    Ok(commits)
}

/// Lay out commits without I/O. `slots[l]` is the parent row awaited by lane `l`.
pub fn layout(commits: Vec<Commit>) -> History {
    let index: HashMap<&str, usize> = commits
        .iter()
        .enumerate()
        .map(|(i, c)| (c.hash.as_str(), i))
        .collect();
    let mut slots: Vec<Option<usize>> = Vec::new();
    let mut rows = Vec::with_capacity(commits.len());
    let mut lanes = 0;

    for (i, commit) in commits.iter().enumerate() {
        let expecting: Vec<usize> = slots
            .iter()
            .enumerate()
            .filter(|(_, slot)| **slot == Some(i))
            .map(|(lane, _)| lane)
            .collect();
        let lane = expecting.first().copied().unwrap_or_else(|| {
            slots.iter().position(Option::is_none).unwrap_or_else(|| {
                slots.push(None);
                slots.len() - 1
            })
        });
        let mut edges = Vec::new();
        // 同一父提交的所有子线在此结束，必须全部释放，避免多画直行死线。
        for &incoming in &expecting {
            slots[incoming] = None;
            if incoming != lane {
                edges.push((incoming, lane));
            }
        }
        // 时钟偏斜或历史切断留下的过期槽不能继续占用泳道。
        for slot in &mut slots {
            if slot.is_some_and(|j| j < i) {
                *slot = None;
            }
        }
        for (other, slot) in slots.iter().enumerate() {
            if other != lane && slot.is_some() {
                edges.push((other, other));
            }
        }

        slots[lane] = None;
        let mut first = true;
        for parent in &commit.parents {
            let Some(&p) = index.get(parent.as_str()) else {
                continue; // 浅克隆、graft 或截断范围外的父提交。
            };
            if p <= i {
                continue;
            }
            if first {
                edges.push((lane, lane));
                slots[lane] = Some(p);
                first = false;
            } else {
                let slot = slots
                    .iter()
                    .position(|s| *s == Some(p))
                    .or_else(|| slots.iter().position(Option::is_none))
                    .unwrap_or_else(|| {
                        slots.push(None);
                        slots.len() - 1
                    });
                edges.push((lane, slot));
                slots[slot] = Some(p);
            }
        }

        // 保留当前提交本身占用的宽度，再压缩尾部空槽供后续行复用。
        lanes = lanes.max(lane + 1).max(slots.len());
        while slots.last().is_some_and(Option::is_none) {
            slots.pop();
        }
        rows.push(RowLayout { lane, edges });
    }

    History {
        commits,
        rows,
        lanes: lanes.max(1),
        truncated: false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::Path;
    use std::process::Command;

    fn commit(hash: &str, parents: &[&str]) -> Commit {
        Commit {
            hash: hash.into(),
            parents: parents.iter().map(|p| (*p).into()).collect(),
            author: "acme-author".into(),
            date: "2026-12-11T12:00:00+08:00".into(),
            subject: hash.into(),
            refs: Vec::new(),
        }
    }

    fn git(repo: &Path, args: &[&str]) -> String {
        let output = Command::new("git")
            .arg("-C")
            .arg(repo)
            .args(args)
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .env("GIT_CONFIG_SYSTEM", "/dev/null")
            .env("GIT_AUTHOR_NAME", "acme-author")
            .env("GIT_AUTHOR_EMAIL", "acme-author@example.com")
            .env("GIT_COMMITTER_NAME", "acme-author")
            .env("GIT_COMMITTER_EMAIL", "acme-author@example.com")
            .output()
            .expect("run git");
        assert!(
            output.status.success(),
            "git {args:?}: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        String::from_utf8(output.stdout)
            .expect("UTF-8 git output")
            .trim()
            .to_owned()
    }

    fn repository() -> tempfile::TempDir {
        let dir = tempfile::tempdir().expect("tempdir");
        git(dir.path(), &["init", "-q", "-b", "main"]);
        git(dir.path(), &["config", "commit.gpgsign", "false"]);
        dir
    }

    #[test]
    fn parse_splits_fields() {
        let commits =
            parse("abc\x01def ghi\x01acme-author\x012026-12-11T12:00:00+08:00\x01a subject\x01\n")
                .expect("valid log");
        assert_eq!(commits.len(), 1);
        let c = &commits[0];
        assert_eq!(c.hash, "abc");
        assert_eq!(c.parents, ["def", "ghi"]);
        assert_eq!(c.author, "acme-author");
        assert_eq!(c.date, "2026-12-11T12:00:00+08:00");
        assert_eq!(c.subject, "a subject");
        assert!(c.refs.is_empty());
    }

    #[test]
    fn refs_parse_head_and_tags() {
        let commits = parse(
            "abc\x01\x01acme-author\x01date\x01subject\x01HEAD -> main, origin/main, tag: v1.0",
        )
        .expect("valid log");
        assert_eq!(commits[0].refs, ["main", "origin/main", "v1.0"]);
        assert!(commits[0].parents.is_empty());
    }

    #[test]
    fn messages_keep_unicode() {
        let commits = parse("abc\x01\x01作者\x01date\x01修复 🦀，保留 🚀\x01").expect("valid log");
        assert_eq!(commits[0].subject, "修复 🦀，保留 🚀");
        assert_eq!(commits[0].author, "作者");
    }

    #[test]
    fn malformed_records_are_errors_not_silently_dropped() {
        assert!(matches!(
            parse("abc\x01missing fields"),
            Err(HistoryError::Git(_))
        ));
    }

    #[test]
    fn layout_linear_history_uses_one_lane() {
        let history = layout(vec![
            commit("C", &["B"]),
            commit("B", &["A"]),
            commit("A", &[]),
        ]);
        assert_eq!(history.lanes, 1);
        assert!(history.rows.iter().all(|r| r.lane == 0));
        assert_eq!(history.rows[0].edges, [(0, 0)]);
        assert_eq!(history.rows[1].edges, [(0, 0)]);
        assert!(history.rows[2].edges.is_empty());
        assert!(!history.truncated);
    }

    #[test]
    fn layout_a_fork_and_merge_curves() {
        let history = layout(vec![
            commit("M", &["A", "B"]),
            commit("A", &["P"]),
            commit("B", &["P"]),
            commit("P", &[]),
        ]);
        assert_eq!(history.lanes, 2);
        assert_eq!(history.rows[0].edges, [(0, 0), (0, 1)]);
        assert_eq!(history.rows[3].edges, [(1, 0)]);
    }

    #[test]
    fn two_children_of_one_parent_do_not_leak_lanes() {
        // 父提交必须清空所有等待它的槽，否则父行会多出 (1, 1) 直行边。
        // 第二组分叉还验证了这些槽能够被复用。
        let history = layout(vec![
            commit("A", &["P"]),
            commit("B", &["P"]),
            commit("P", &[]),
            commit("C", &["Q"]),
            commit("D", &["Q"]),
            commit("Q", &[]),
        ]);
        assert_eq!(history.lanes, 2);
        assert_eq!(history.rows[2].edges, [(1, 0)]);
        assert_eq!(history.rows[3].lane, 0);
        assert_eq!(history.rows[3].edges, [(0, 0)]);
        assert_eq!(history.rows[5].edges, [(1, 0)]);
    }

    #[test]
    fn missing_parent_edge_is_skipped() {
        let history = layout(vec![commit("C", &["missing", "P"]), commit("P", &[])]);
        assert_eq!(history.rows[0].edges, [(0, 0)]);
        assert!(history.rows[1].edges.is_empty());
        assert_eq!(history.lanes, 1);
        let shallow = layout(vec![commit("C", &["missing"])]);
        assert!(shallow.rows[0].edges.is_empty());
    }

    #[test]
    fn a_parent_above_its_child_does_not_leave_a_dead_line() {
        let history = layout(vec![
            commit("P", &[]),
            commit("C", &["P"]),
            commit("R", &[]),
        ]);
        assert!(history.rows.iter().all(|r| r.edges.is_empty()));
        assert!(history.rows.iter().all(|r| r.lane == 0));
        assert_eq!(history.lanes, 1);
    }

    #[test]
    fn layout_an_empty_history_has_no_rows() {
        let history = layout(Vec::new());
        assert!(history.commits.is_empty());
        assert!(history.rows.is_empty());
        assert!(!history.truncated);
    }

    #[test]
    fn load_truncates_and_sets_the_flag() {
        let dir = repository();
        for i in 0..10 {
            git(
                dir.path(),
                &[
                    "commit",
                    "-q",
                    "--allow-empty",
                    "-m",
                    &format!("提交 {i} 🦀"),
                ],
            );
        }
        git(dir.path(), &["tag", "v1.0"]);
        let short = load(dir.path(), 5).expect("load limited history");
        assert_eq!(short.commits.len(), 5);
        assert_eq!(short.rows.len(), 5);
        assert!(short.truncated);
        assert_eq!(short.commits[0].subject, "提交 9 🦀");
        assert!(short.commits[0].refs.contains(&"main".into()));
        assert!(short.commits[0].refs.contains(&"v1.0".into()));
        assert!(short.rows[4].edges.is_empty());
        let full = load(dir.path(), 100).expect("load full history");
        assert_eq!(full.commits.len(), 10);
        assert!(!full.truncated);
        assert!(load(dir.path(), 10).expect("exact limit").truncated);
    }

    #[test]
    fn load_an_empty_repository_is_empty_not_an_error() {
        let dir = repository();
        let history = load(dir.path(), MAX_COMMITS).expect("empty repo is valid");
        assert!(history.commits.is_empty());
        assert!(history.rows.is_empty());
        assert!(!history.truncated);
    }

    #[test]
    fn load_ignores_signature_display_configuration() {
        let dir = repository();
        let tree = git(dir.path(), &["mktree"]);
        let object = dir.path().join(".git/signed-commit");
        std::fs::write(
            &object,
            format!(
                "tree {tree}\nauthor acme-author <acme-author@example.com> 1730000000 +0000\n\
                 committer acme-author <acme-author@example.com> 1730000000 +0000\n\
                 gpgsig -----BEGIN PGP SIGNATURE-----\n invalid\n -----END PGP SIGNATURE-----\n\n\
                 signed fixture\n"
            ),
        )
        .expect("write signed commit fixture");
        let hash = git(
            dir.path(),
            &[
                "hash-object",
                "-t",
                "commit",
                "-w",
                object.to_str().unwrap(),
            ],
        );
        git(dir.path(), &["update-ref", "refs/heads/main", &hash]);
        git(dir.path(), &["config", "log.showSignature", "true"]);
        git(dir.path(), &["config", "gpg.format", "openpgp"]);
        // 用已有的 git 充当失败的验证器，产生验证诊断而无需安装 GnuPG。
        git(dir.path(), &["config", "gpg.openpgp.program", "git"]);
        let history = load(dir.path(), MAX_COMMITS).expect("signature display must not affect log");
        assert_eq!(history.commits.len(), 1);
        assert_eq!(history.commits[0].hash, hash);
        assert_eq!(history.commits[0].subject, "signed fixture");
    }

    /// A signed commit's verifier must not reach the diff pane: the same
    /// configuration that `load` ignores reaches `git show` too, and its
    /// diagnostics go to stdout, where the pane would read them as diff
    /// lines (R8). The fixture is the one the load test uses: git itself as
    /// a failing verifier, so no GnuPG is needed.
    #[test]
    fn show_detail_ignores_signature_display_configuration() {
        let dir = repository();
        std::fs::write(dir.path().join("f.txt"), "signed content\n").expect("write file");
        let blob = git(dir.path(), &["hash-object", "-w", "f.txt"]);
        let tree = {
            use std::io::Write;
            use std::process::{Command, Stdio};
            let mut child = Command::new("git")
                .arg("-C")
                .arg(dir.path())
                .args(["mktree"])
                .stdin(Stdio::piped())
                .stdout(Stdio::piped())
                .spawn()
                .expect("git mktree runs");
            child
                .stdin
                .as_mut()
                .expect("mktree takes stdin")
                .write_all(format!("100644 blob {blob}\tf.txt\n").as_bytes())
                .expect("write the tree entry");
            let out = child.wait_with_output().expect("mktree finishes");
            assert!(out.status.success(), "mktree failed");
            String::from_utf8_lossy(&out.stdout).trim().to_string()
        };
        let object = dir.path().join(".git/signed-commit");
        std::fs::write(
            &object,
            format!(
                "tree {tree}\nauthor acme-author <acme-author@example.com> 1730000000 +0000\n\
                 committer acme-author <acme-author@example.com> 1730000000 +0000\n\
                 gpgsig -----BEGIN PGP SIGNATURE-----\n invalid\n -----END PGP SIGNATURE-----\n\n\
                 signed fixture\n"
            ),
        )
        .expect("write signed commit fixture");
        let hash = git(
            dir.path(),
            &[
                "hash-object",
                "-t",
                "commit",
                "-w",
                object.to_str().unwrap(),
            ],
        );
        git(dir.path(), &["update-ref", "refs/heads/main", &hash]);
        git(dir.path(), &["config", "log.showSignature", "true"]);
        git(dir.path(), &["config", "gpg.format", "openpgp"]);
        // 用已有的 git 充当失败的验证器，产生验证诊断而无需安装 GnuPG。
        git(dir.path(), &["config", "gpg.openpgp.program", "git"]);

        let commit = Commit {
            hash: hash.clone(),
            parents: Vec::new(),
            author: "acme-author".to_string(),
            date: "2025-10-27T00:00:00Z".to_string(),
            subject: "signed fixture".to_string(),
            refs: Vec::new(),
        };
        let detail = show_detail(dir.path(), &commit);

        assert!(!detail.merge);
        assert!(
            detail.diff.iter().any(|line| line.kind == DiffKind::Add),
            "the fixture's own diff must still be there"
        );
        assert!(
            !detail
                .diff
                .iter()
                .any(|line| line.text.to_lowercase().contains("gpg")),
            "no verifier output may reach the diff pane: {:?}",
            detail.diff
        );
    }

    #[test]
    fn load_a_non_repository_says_so() {
        let dir = tempfile::tempdir().expect("tempdir");
        assert!(matches!(
            load(dir.path(), MAX_COMMITS),
            Err(HistoryError::NotARepository)
        ));
        assert_eq!(
            HistoryError::NotARepository.to_string(),
            "不是 Git 仓库；请选择有效的 Git 仓库目录"
        );
    }

    #[test]
    fn load_a_git_failure_is_an_error_not_empty_history() {
        let dir = repository();
        std::fs::write(dir.path().join(".git/refs/heads/main"), "invalid hash\n")
            .expect("break ref");
        let error = load(dir.path(), MAX_COMMITS).expect_err("invalid ref must fail");
        assert!(matches!(error, HistoryError::Git(_)));
        let message = error.to_string();
        assert!(message.contains("仓库引用或对象无效"));
        assert!(message.contains("git fsck"));
        assert!(!message.contains("fatal:"));
    }

    #[test]
    fn bad_object_error_is_translated_with_advice() {
        assert_eq!(
            HistoryError::Git("fatal: bad object refs/heads/main".into()).to_string(),
            "仓库引用或对象无效；请在终端运行 git fsck 检查仓库，必要时从备份恢复或重新克隆"
        );
    }

    #[test]
    fn dubious_ownership_error_is_translated_with_advice() {
        assert_eq!(
            HistoryError::Git(
                "fatal: detected dubious ownership in repository at '/example/repo'".into()
            )
            .to_string(),
            "仓库所有者与当前用户不一致；请确认仓库可信后，在终端将该路径加入 Git 的 safe.directory 配置"
        );
    }

    #[test]
    fn permission_denied_error_is_translated_with_advice() {
        assert_eq!(
            HistoryError::Git("fatal: cannot open '.git/objects': Permission denied".into())
                .to_string(),
            "没有读取仓库的权限；请检查仓库目录和 .git 中各文件的读取权限"
        );
    }

    #[test]
    fn missing_file_error_is_translated_with_advice() {
        assert_eq!(
            HistoryError::Git("No such file or directory (os error 2)".into()).to_string(),
            "找不到 Git 或仓库路径；请确认 Git 已安装且仓库路径仍然存在"
        );
    }

    #[test]
    fn invalid_utf8_error_is_translated_with_advice() {
        assert_eq!(
            HistoryError::Git("提交记录不是有效的 UTF-8".into()).to_string(),
            "提交记录不是有效的 UTF-8；请检查仓库提交记录的字符编码"
        );
    }

    #[test]
    fn malformed_record_error_is_translated_with_advice() {
        assert_eq!(
            HistoryError::Git("第 2 行提交记录格式无效".into()).to_string(),
            "提交记录格式无效；请更新 Git 后重试"
        );
    }

    #[test]
    fn unknown_git_errors_are_not_half_translated() {
        assert_eq!(
            HistoryError::Git("fatal: something nobody has seen before".into()).to_string(),
            "读取 Git 历史时出了问题"
        );
    }
}

/// A line of a read-only commit patch.
#[derive(Debug)]
pub struct DiffLine {
    pub text: String,
    pub kind: DiffKind,
}

/// The display category of a patch line, without syntax highlighting.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DiffKind {
    Add,
    Del,
    Hunk,
    Context,
    Meta,
}

/// File changes and patch text loaded only for the selected commit.
#[derive(Debug)]
pub struct CommitDetail {
    pub files: Vec<(char, String)>,
    pub diff: Vec<DiffLine>,
    pub merge: bool,
}

/// Load a commit's read-only details; merges deliberately have no patch.
/// Git failures are displayed as metadata instead of an apparently empty diff.
pub fn show_detail(repo: &Path, commit: &Commit) -> CommitDetail {
    let mut detail = CommitDetail {
        files: Vec::new(),
        diff: Vec::new(),
        merge: commit.parents.len() > 1,
    };
    if detail.merge {
        return detail;
    }

    let mut files_args = vec!["diff-tree", "--no-commit-id", "--name-status", "-r"];
    // diff-tree otherwise omits every file in a root commit.
    if commit.parents.is_empty() {
        files_args.push("--root");
    }
    files_args.push(&commit.hash);
    match detail_output(repo, &files_args) {
        Ok(files) => {
            for line in files.lines() {
                let Some((status, path)) = line.split_once('\t') else {
                    detail
                        .diff
                        .push(detail_error("改动文件列表格式无效；请检查仓库后重试"));
                    detail.files.clear();
                    break;
                };
                let Some(status) = status.chars().next() else {
                    detail
                        .diff
                        .push(detail_error("改动文件列表格式无效；请检查仓库后重试"));
                    detail.files.clear();
                    break;
                };
                detail.files.push((status, path.to_owned()));
            }
        }
        Err(()) => detail
            .diff
            .push(detail_error("读取改动文件失败；请确认 Git 和仓库仍然可用")),
    }
    // `log.showSignature` reaches `git show` too, and a verifier's
    // diagnostics go to stdout -- pasted into the diff they would read as
    // context lines, a wrong-and-quiet pane (R8).
    match detail_output(
        repo,
        &[
            "show",
            "--no-show-signature",
            "--pretty=format:",
            &commit.hash,
        ],
    ) {
        Ok(patch) => detail.diff.extend(patch.lines().map(|text| {
            let kind = if text.starts_with("Binary files") {
                DiffKind::Meta
            } else if text.starts_with('+') && !text.starts_with("+++") {
                DiffKind::Add
            } else if text.starts_with('-') && !text.starts_with("---") {
                DiffKind::Del
            } else if text.starts_with("@@") {
                DiffKind::Hunk
            } else {
                DiffKind::Context
            };
            DiffLine {
                text: text.to_owned(),
                kind,
            }
        })),
        Err(()) => detail
            .diff
            .push(detail_error("读取 diff 失败；请确认 Git 和仓库仍然可用")),
    }
    detail
}

fn detail_output(repo: &Path, args: &[&str]) -> Result<String, ()> {
    let output = Command::new("git")
        // Explicit user color settings must not contaminate line prefixes.
        .args(["-c", "color.ui=false", "-c", "color.diff=false"])
        .arg("-C")
        .arg(repo)
        .args(args)
        .output()
        .map_err(|_| ())?;
    if !output.status.success() {
        return Err(());
    }
    String::from_utf8(output.stdout).map_err(|_| ())
}

fn detail_error(message: &str) -> DiffLine {
    DiffLine {
        text: message.into(),
        kind: DiffKind::Meta,
    }
}

#[cfg(test)]
mod detail_tests {
    use super::*;

    fn git(repo: &Path, args: &[&str]) -> String {
        let output = Command::new("git")
            .arg("-C")
            .arg(repo)
            .args(args)
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .env("GIT_CONFIG_SYSTEM", "/dev/null")
            .env("GIT_AUTHOR_NAME", "acme-author")
            .env("GIT_AUTHOR_EMAIL", "acme-author@example.com")
            .env("GIT_COMMITTER_NAME", "acme-author")
            .env("GIT_COMMITTER_EMAIL", "acme-author@example.com")
            .output()
            .expect("run git");
        assert!(
            output.status.success(),
            "git {args:?}: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        String::from_utf8(output.stdout)
            .expect("UTF-8 output")
            .trim()
            .into()
    }

    fn repository() -> tempfile::TempDir {
        let dir = tempfile::tempdir().expect("tempdir");
        git(dir.path(), &["init", "-q", "-b", "main"]);
        git(dir.path(), &["config", "commit.gpgsign", "false"]);
        dir
    }

    fn save(repo: &Path, name: &str, content: &[u8]) {
        std::fs::write(repo.join(name), content).expect("write fixture");
        git(repo, &["add", "--", name]);
        git(repo, &["commit", "-q", "-m", "fixture"]);
    }

    fn two_commits() -> tempfile::TempDir {
        let dir = repository();
        save(dir.path(), "f.txt", b"unchanged\nold\n");
        save(dir.path(), "f.txt", b"unchanged\nnew\n");
        dir
    }

    #[test]
    fn show_detail_lists_files_with_status() {
        let dir = two_commits();
        let history = load(dir.path(), 100).expect("history");
        let changed = show_detail(dir.path(), &history.commits[0]);
        assert_eq!(changed.files, [('M', "f.txt".into())]);
        assert!(!changed.merge);
        let root = show_detail(dir.path(), &history.commits[1]);
        assert_eq!(root.files, [('A', "f.txt".into())]);
    }

    #[test]
    fn diff_lines_are_classified() {
        let dir = two_commits();
        // A diff-specific setting overrides color.ui; the parser still needs plain text.
        git(dir.path(), &["config", "color.diff", "always"]);
        let history = load(dir.path(), 100).expect("history");
        let detail = show_detail(dir.path(), &history.commits[0]);
        for (text, kind) in [
            ("+new", DiffKind::Add),
            ("-old", DiffKind::Del),
            ("@@ -1,2 +1,2 @@", DiffKind::Hunk),
            (" unchanged", DiffKind::Context),
            ("--- a/f.txt", DiffKind::Context),
            ("+++ b/f.txt", DiffKind::Context),
        ] {
            let line = detail
                .diff
                .iter()
                .find(|line| line.text == text)
                .expect(text);
            assert_eq!(line.kind, kind, "{text}");
        }
    }

    #[test]
    fn a_merge_commit_says_so_instead_of_a_diff() {
        let dir = two_commits();
        git(dir.path(), &["checkout", "-q", "-b", "acme-side"]);
        save(dir.path(), "side.txt", b"side\n");
        git(dir.path(), &["checkout", "-q", "main"]);
        save(dir.path(), "main.txt", b"main\n");
        git(
            dir.path(),
            &["merge", "-q", "--no-ff", "acme-side", "-m", "merge"],
        );
        let history = load(dir.path(), 100).expect("history");
        assert_eq!(history.commits[0].parents.len(), 2);
        let detail = show_detail(dir.path(), &history.commits[0]);
        assert!(detail.merge);
        assert!(detail.files.is_empty());
        assert!(detail.diff.is_empty());
        // A merge short-circuits before touching Git, even if the repo disappears.
        let missing = dir.path().join("missing");
        let detail = show_detail(&missing, &history.commits[0]);
        assert!(detail.merge);
        assert!(detail.files.is_empty());
        assert!(detail.diff.is_empty());
    }

    #[test]
    fn binary_diff_is_a_marker_not_lines() {
        let dir = repository();
        // A tab and quote force Git's quoted-path representation.
        let name = "acme\t\".bin";
        save(dir.path(), name, b"\x00\x01");
        let history = load(dir.path(), 100).expect("history");
        let detail = show_detail(dir.path(), &history.commits[0]);
        assert_eq!(detail.files, [('A', "\"acme\\t\\\".bin\"".into())]);
        assert!(!detail.diff.is_empty());
        assert!(!detail
            .diff
            .iter()
            .any(|line| matches!(line.kind, DiffKind::Add | DiffKind::Del)));
        let markers: Vec<_> = detail
            .diff
            .iter()
            .filter(|line| line.kind == DiffKind::Meta)
            .collect();
        assert_eq!(markers.len(), 1);
        assert!(markers[0].text.starts_with("Binary files "));
    }
}
