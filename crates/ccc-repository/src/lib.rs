//! `ccc-repository` — repository registration and the Git adapter.
//!
//! Git access goes through the [`GitProvider`] trait behind the [`GitCli`]
//! subprocess implementation. No shell is involved: every argument is passed
//! verbatim to the git executable, so repository content can never inject
//! commands (TIS §4 table, TIS §17.2).

use ccc_domain::{now_rfc3339, CccError, ChangeKind, RepositoryId, RepositoryRecord};
use ccc_storage::RepositoryStore;
use std::path::Path;
use std::process::Command;

/// A single entry of `git status --porcelain` output.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StatusEntry {
    pub index_status: char,
    pub worktree_status: char,
    /// Repository-relative, forward-slash path.
    pub path: String,
    /// Original path for renames.
    pub orig_path: Option<String>,
}

/// A single entry of a normalized change set (SDD §5.15).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChangeEntry {
    pub kind: ChangeKind,
    pub path: String,
    pub old_path: Option<String>,
}

/// One commit from the history log (H feature source, TIS §9.3).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CommitLogEntry {
    /// Abbreviated commit hash.
    pub commit: String,
    /// Committer timestamp, RFC 3339.
    pub timestamp: String,
    /// Paths touched by the commit (repository-relative, forward slashes).
    pub paths: Vec<String>,
}

/// Git access boundary (TIS §14).
pub trait GitProvider: Send + Sync {
    fn is_git_repository(&self, root: &Path) -> bool;
    /// HEAD commit hash; `None` when the repository has no commits yet.
    fn rev_parse_head(&self, root: &Path) -> Result<Option<String>, CccError>;
    /// Recent commit history with touched paths, most recent first
    /// (H feature source). `limit` bounds the number of commits.
    fn log_name_status(&self, root: &Path, limit: u32) -> Result<Vec<CommitLogEntry>, CccError>;
    /// Current branch name; `None` in detached-HEAD state.
    fn current_branch(&self, root: &Path) -> Result<Option<String>, CccError>;
    fn status_porcelain(&self, root: &Path) -> Result<Vec<StatusEntry>, CccError>;
    /// Tracked files (plus untracked non-ignored files when requested).
    /// `.gitignore` is honored inherently (TIS §7.1).
    fn ls_files(&self, root: &Path, include_untracked: bool) -> Result<Vec<String>, CccError>;
    /// Rename-aware diff (`git diff --name-status -M`); `head = None` diffs
    /// the base revision against the working tree.
    fn diff_name_status(
        &self,
        root: &Path,
        base: &str,
        head: Option<&str>,
    ) -> Result<Vec<ChangeEntry>, CccError>;
    fn rev_exists(&self, root: &Path, rev: &str) -> Result<bool, CccError>;
}

/// Git CLI adapter. Commands run without a shell; arguments are passed as
/// literal argv entries.
pub struct GitCli;

impl GitCli {
    /// Runs git with verbatim arguments and returns stdout.
    fn run(&self, root: &Path, args: &[&str]) -> Result<String, CccError> {
        let output = Command::new("git")
            .current_dir(root)
            .args(args)
            .output()
            .map_err(|e| {
                CccError::dependency_unavailable(format!(
                    "cannot execute git (is it on PATH?): {e}"
                ))
            })?;
        if !output.status.success() {
            let stderr = String::from_utf8_lossy(&output.stderr);
            let brief: String = stderr.lines().next().unwrap_or("").to_string();
            return Err(CccError::dependency_unavailable(format!(
                "git {} failed: {brief}",
                args.first().unwrap_or(&"")
            )));
        }
        Ok(String::from_utf8_lossy(&output.stdout).into_owned())
    }
}

impl Default for GitCli {
    fn default() -> Self {
        Self
    }
}

impl GitProvider for GitCli {
    fn is_git_repository(&self, root: &Path) -> bool {
        Command::new("git")
            .current_dir(root)
            .args(["rev-parse", "--is-inside-work-tree"])
            .output()
            .is_ok_and(|o| o.status.success())
    }

    fn rev_parse_head(&self, root: &Path) -> Result<Option<String>, CccError> {
        let out = self.run(root, &["rev-parse", "HEAD"])?;
        let trimmed = out.trim();
        if trimmed.is_empty() {
            Ok(None)
        } else {
            Ok(Some(trimmed.to_string()))
        }
    }

    fn current_branch(&self, root: &Path) -> Result<Option<String>, CccError> {
        // --show-current prints nothing on detached HEAD.
        let out = self.run(root, &["branch", "--show-current"])?;
        let trimmed = out.trim();
        if trimmed.is_empty() {
            Ok(None)
        } else {
            Ok(Some(trimmed.to_string()))
        }
    }

    fn status_porcelain(&self, root: &Path) -> Result<Vec<StatusEntry>, CccError> {
        let out = self.run(root, &["status", "--porcelain", "-M"])?;
        Ok(out
            .lines()
            .filter(|line| line.len() >= 3)
            .map(|line| {
                let index_status = line.as_bytes()[0] as char;
                let worktree_status = line.as_bytes()[1] as char;
                let rest = &line[3..];
                if rest.contains(" -> ") {
                    let (orig, new) = rest.split_once(" -> ").unwrap_or((rest, ""));
                    StatusEntry {
                        index_status,
                        worktree_status,
                        path: normalize(new),
                        orig_path: Some(normalize(orig)),
                    }
                } else {
                    StatusEntry {
                        index_status,
                        worktree_status,
                        path: normalize(rest),
                        orig_path: None,
                    }
                }
            })
            .collect())
    }

    fn ls_files(&self, root: &Path, include_untracked: bool) -> Result<Vec<String>, CccError> {
        let mut args = vec!["ls-files", "-z", "--cached"];
        if include_untracked {
            args.push("--others");
            args.push("--exclude-standard");
        }
        let out = self.run(root, &args)?;
        Ok(out
            .split('\0')
            .filter(|s| !s.is_empty())
            .map(normalize)
            .collect())
    }

    fn diff_name_status(
        &self,
        root: &Path,
        base: &str,
        head: Option<&str>,
    ) -> Result<Vec<ChangeEntry>, CccError> {
        let mut args = vec!["diff", "--name-status", "-M", "--no-color", base];
        match head {
            Some(h) => args.push(h),
            None => args.push("--"),
        }
        let out = self.run(root, &args)?;
        parse_name_status(&out)
    }

    fn rev_exists(&self, root: &Path, rev: &str) -> Result<bool, CccError> {
        // rev passed as an argument to a git subcommand, never through a shell.
        let output = Command::new("git")
            .current_dir(root)
            .args(["rev-parse", "--verify", "--quiet", rev])
            .output()
            .map_err(|e| CccError::dependency_unavailable(format!("cannot execute git: {e}")))?;
        Ok(output.status.success())
    }

    /// Recent commit history with touched paths, most recent first
    /// (H feature source). `limit` bounds the number of commits.
    fn log_name_status(&self, root: &Path, limit: u32) -> Result<Vec<CommitLogEntry>, CccError> {
        let out = self.run(
            root,
            &[
                "log",
                "--name-only",
                "--format=%h;%cI",
                "--no-color",
                &format!("-{limit}"),
            ],
        )?;
        parse_log_name_only(&out)
    }
}

/// One git worktree entry parsed from `git worktree list --porcelain` (Step 7 T4, FR-114).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WorktreeInfo {
    pub path: String,
    pub head: Option<String>,
    pub branch: Option<String>,
}

impl GitCli {
    /// Returns the shared common `.git` directory across sibling worktrees so
    /// parallel multi-agent worktrees can share BLAKE3 blobs & parse caches (FR-114).
    pub fn git_common_dir(&self, root: &Path) -> Result<Option<std::path::PathBuf>, CccError> {
        let out = self.run(root, &["rev-parse", "--git-common-dir"])?;
        let trimmed = out.trim();
        if trimmed.is_empty() {
            return Ok(None);
        }
        let p = std::path::PathBuf::from(trimmed);
        let abs = if p.is_absolute() { p } else { root.join(p) };
        Ok(Some(std::fs::canonicalize(&abs).unwrap_or(abs)))
    }

    /// Lists all active worktrees for this repository.
    pub fn list_worktrees(&self, root: &Path) -> Result<Vec<WorktreeInfo>, CccError> {
        let out = self.run(root, &["worktree", "list", "--porcelain"])?;
        Ok(parse_worktree_porcelain(&out))
    }
}

pub fn parse_worktree_porcelain(out: &str) -> Vec<WorktreeInfo> {
    let mut list = Vec::new();
    let mut cur: Option<WorktreeInfo> = None;
    for line in out.lines() {
        let line = line.trim();
        if line.is_empty() {
            if let Some(w) = cur.take() {
                list.push(w);
            }
        } else if let Some(p) = line.strip_prefix("worktree ") {
            if let Some(w) = cur.take() {
                list.push(w);
            }
            cur = Some(WorktreeInfo {
                path: normalize(p.trim()),
                head: None,
                branch: None,
            });
        } else if let Some(h) = line.strip_prefix("HEAD ") {
            if let Some(w) = cur.as_mut() {
                w.head = Some(h.trim().to_string());
            }
        } else if let Some(b) = line.strip_prefix("branch ") {
            if let Some(w) = cur.as_mut() {
                w.branch = Some(b.trim().trim_start_matches("refs/heads/").to_string());
            }
        }
    }
    if let Some(w) = cur {
        list.push(w);
    }
    list
}

/// Parses `git log --name-only --format=%h;%cI` output: header lines
/// `hash;timestamp`, then one path per line. A header is recognized by a
/// short hex hash before the `;` so file paths containing `;` stay paths.
fn parse_log_name_only(out: &str) -> Result<Vec<CommitLogEntry>, CccError> {
    let mut entries = Vec::new();
    let mut current: Option<CommitLogEntry> = None;
    for line in out.lines() {
        if is_log_header(line) {
            if let Some(entry) = current.take() {
                entries.push(entry);
            }
            let mut parts = line.splitn(2, ';');
            let commit = parts.next().unwrap_or("").trim().to_string();
            let timestamp = parts.next().unwrap_or("").trim().to_string();
            current = Some(CommitLogEntry {
                commit,
                timestamp,
                paths: Vec::new(),
            });
        } else if !line.trim().is_empty() {
            match &mut current {
                Some(entry) => entry.paths.push(normalize(line.trim())),
                None => {
                    return Err(CccError::internal_error(format!(
                        "git log path before header: {line:?}"
                    )))
                }
            }
        }
    }
    if let Some(entry) = current {
        entries.push(entry);
    }
    Ok(entries)
}

fn is_log_header(line: &str) -> bool {
    match line.split_once(';') {
        Some((hash, stamp)) => {
            (7..=40).contains(&hash.len())
                && hash.bytes().all(|b| b.is_ascii_hexdigit())
                && stamp.len() >= 10
        }
        None => false,
    }
}

/// Recency score per path (H feature, TIS §9.3): reciprocal-rank by commit
/// position — the most recent commit scores 1000, the next 500, then 333…;
/// a path takes its best score. Deterministic; documented fixed choice.
pub fn history_recency_millis(log: &[CommitLogEntry]) -> std::collections::BTreeMap<String, u64> {
    let mut scores = std::collections::BTreeMap::new();
    for (position, entry) in log.iter().enumerate() {
        let score = 1000u64 / (position as u64 + 1);
        for path in &entry.paths {
            let best = scores.get(path).copied().unwrap_or(0);
            if score > best {
                scores.insert(path.clone(), score);
            }
        }
    }
    scores
}

/// Normalizes a git-reported path to repo-relative forward-slash form.
fn normalize(path: &str) -> String {
    path.replace('\\', "/")
}

fn parse_name_status(out: &str) -> Result<Vec<ChangeEntry>, CccError> {
    let mut entries = Vec::new();
    for line in out.lines() {
        if line.trim().is_empty() {
            continue;
        }
        let mut parts = line.splitn(2, '\t');
        let code = parts.next().unwrap_or("").trim();
        let paths = parts.next().unwrap_or("");
        let (kind, path, old_path) = if code.starts_with('R') {
            let mut p = paths.splitn(2, '\t');
            let old = p.next().unwrap_or("");
            let new = p.next().unwrap_or("");
            (ChangeKind::Renamed, normalize(new), Some(normalize(old)))
        } else if code.starts_with('C') {
            // Copies are treated as additions of the destination.
            let mut p = paths.splitn(2, '\t');
            let _old = p.next().unwrap_or("");
            let new = p.next().unwrap_or("");
            (ChangeKind::Added, normalize(new), None)
        } else {
            match code.chars().next() {
                Some('A') => (ChangeKind::Added, normalize(paths), None),
                Some('D') => (ChangeKind::Deleted, normalize(paths), None),
                Some('M') => (ChangeKind::Modified, normalize(paths), None),
                Some('T') => (ChangeKind::Modified, normalize(paths), None),
                _ => {
                    return Err(CccError::internal_error(format!(
                        "unrecognized diff status code {code:?}"
                    )))
                }
            }
        };
        entries.push(ChangeEntry {
            kind,
            path,
            old_path,
        });
    }
    Ok(entries)
}

/// Registration service (TIS §4.1).
pub struct RepositoryRegistry<'a> {
    store: &'a dyn RepositoryStore,
    git: &'a dyn GitProvider,
}

impl<'a> RepositoryRegistry<'a> {
    pub fn new(store: &'a dyn RepositoryStore, git: &'a dyn GitProvider) -> Self {
        Self { store, git }
    }

    /// Registers (or re-resolves) a repository. Idempotent per root path.
    /// When the effective configuration changed, `configuration_hash` is
    /// refreshed. Submodules are recorded as a detected limitation, not
    /// indexed.
    pub async fn register(
        &self,
        root: &Path,
        configuration_hash: &str,
    ) -> Result<RepositoryRecord, CccError> {
        let canonical = std::fs::canonicalize(root).map_err(|e| {
            CccError::invalid_request(format!("cannot resolve repository path: {e}"))
        })?;
        // Strip the Windows extended-length prefix for readable records.
        let canonical_str = canonical.to_string_lossy().replace('\\', "/");
        let root_str = canonical_str
            .strip_prefix("//?/")
            .unwrap_or(&canonical_str)
            .to_string();

        if !self.git.is_git_repository(&canonical) {
            return Err(CccError::invalid_request(format!(
                "not a git repository: {root_str}"
            )));
        }

        let mut limitations = Vec::new();
        if canonical.join(".gitmodules").exists() {
            limitations.push("submodules detected; submodule contents are not indexed".to_string());
        }

        if let Some(existing) = self.store.find_repository_by_path(&root_str).await? {
            if existing.configuration_hash != configuration_hash
                || existing.limitations != limitations
            {
                self.store
                    .update_repository_configuration(
                        existing.repository_id,
                        configuration_hash,
                        &now_rfc3339(),
                    )
                    .await?;
            }
            let branch = self.git.current_branch(&canonical)?;
            let mut updated = existing;
            updated.limitations = limitations;
            updated.default_branch = branch.or(updated.default_branch);
            updated.configuration_hash = configuration_hash.to_string();
            updated.updated_at = now_rfc3339();
            return Ok(updated);
        }

        let now = now_rfc3339();
        let branch = self.git.current_branch(&canonical)?;
        let record = RepositoryRecord {
            repository_id: RepositoryId::generate(),
            root_path: root_str,
            canonical_uri: None,
            default_branch: branch,
            configuration_hash: configuration_hash.to_string(),
            limitations,
            created_at: now.clone(),
            updated_at: now,
        };
        self.store.insert_repository(&record).await?;
        Ok(record)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ccc_domain::ErrorCode;
    use ccc_storage::{RepositoryStore, StoreResult};
    use std::collections::HashMap;
    use std::sync::Mutex;

    struct FakeStore(Mutex<HashMap<String, RepositoryRecord>>);

    #[async_trait::async_trait]
    impl RepositoryStore for FakeStore {
        async fn insert_repository(&self, record: &RepositoryRecord) -> StoreResult<()> {
            self.0
                .lock()
                .unwrap()
                .insert(record.root_path.clone(), record.clone());
            Ok(())
        }
        async fn find_repository_by_path(
            &self,
            root_path: &str,
        ) -> StoreResult<Option<RepositoryRecord>> {
            Ok(self.0.lock().unwrap().get(root_path).cloned())
        }
        async fn get_repository(&self, _id: RepositoryId) -> StoreResult<Option<RepositoryRecord>> {
            Ok(None)
        }
        async fn list_repositories(&self) -> StoreResult<Vec<RepositoryRecord>> {
            Ok(self.0.lock().unwrap().values().cloned().collect())
        }
        async fn update_repository_configuration(
            &self,
            id: RepositoryId,
            configuration_hash: &str,
            updated_at: &str,
        ) -> StoreResult<()> {
            let mut map = self.0.lock().unwrap();
            if let Some(record) = map.values_mut().find(|r| r.repository_id == id) {
                record.configuration_hash = configuration_hash.to_string();
                record.updated_at = updated_at.to_string();
            }
            Ok(())
        }
    }

    fn git_init_repo(dir: &Path) {
        let git = GitCli;
        assert!(!git.is_git_repository(dir));
        run(dir, &["init", "--initial-branch=main"]);
        run(dir, &["config", "user.email", "test@example.com"]);
        run(dir, &["config", "user.name", "test"]);
    }

    fn run(dir: &Path, args: &[&str]) {
        let out = Command::new("git")
            .current_dir(dir)
            .args(args)
            .output()
            .expect("git runs");
        assert!(
            out.status.success(),
            "git {args:?} failed: {}",
            String::from_utf8_lossy(&out.stderr)
        );
    }

    fn commit_all(dir: &Path, message: &str) {
        run(dir, &["add", "-A"]);
        run(dir, &["commit", "-m", message]);
    }

    #[test]
    fn rev_parse_head_and_branch_on_clean_repo() {
        let dir = tempfile::tempdir().unwrap();
        git_init_repo(dir.path());
        std::fs::write(dir.path().join("a.txt"), "hello\n").unwrap();
        commit_all(dir.path(), "init");
        let git = GitCli;
        let head = git
            .rev_parse_head(dir.path())
            .unwrap()
            .expect("head exists");
        assert_eq!(head.len(), 40);
        assert_eq!(
            git.current_branch(dir.path()).unwrap().as_deref(),
            Some("main")
        );
    }

    #[test]
    fn ls_files_honors_gitignore_and_reports_forward_slashes() {
        let dir = tempfile::tempdir().unwrap();
        git_init_repo(dir.path());
        std::fs::create_dir_all(dir.path().join("src/nested")).unwrap();
        std::fs::write(dir.path().join("src/lib.rs"), "fn main() {}\n").unwrap();
        std::fs::write(dir.path().join("src/nested/util.rs"), "// util\n").unwrap();
        std::fs::write(dir.path().join("ignored.rs"), "// ignored\n").unwrap();
        std::fs::write(dir.path().join(".gitignore"), "ignored.rs\n").unwrap();
        commit_all(dir.path(), "init");
        let git = GitCli;
        let files = git.ls_files(dir.path(), true).unwrap();
        assert!(files.contains(&"src/lib.rs".to_string()));
        assert!(files.contains(&"src/nested/util.rs".to_string()));
        assert!(!files.iter().any(|f| f.contains("ignored.rs")));
    }

    #[test]
    fn rename_is_reported_as_rename_not_delete_add() {
        let dir = tempfile::tempdir().unwrap();
        git_init_repo(dir.path());
        std::fs::write(dir.path().join("old_name.rs"), "pub fn kept() {}\n").unwrap();
        commit_all(dir.path(), "init");
        // git mv keeps content identical so -M detects the rename
        run(dir.path(), &["mv", "old_name.rs", "new_name.rs"]);
        commit_all(dir.path(), "rename");
        let head = GitCli.rev_parse_head(dir.path()).unwrap().unwrap();
        let changes = GitCli
            .diff_name_status(dir.path(), "HEAD~1", Some(&head))
            .unwrap();
        assert_eq!(changes.len(), 1);
        assert_eq!(changes[0].kind, ChangeKind::Renamed);
        assert_eq!(changes[0].path, "new_name.rs");
        assert_eq!(changes[0].old_path.as_deref(), Some("old_name.rs"));
    }

    #[test]
    fn diff_against_working_tree_detects_modification() {
        let dir = tempfile::tempdir().unwrap();
        git_init_repo(dir.path());
        std::fs::write(dir.path().join("file.rs"), "pub fn a() {}\n").unwrap();
        commit_all(dir.path(), "init");
        std::fs::write(dir.path().join("file.rs"), "pub fn b() {}\n").unwrap();
        let changes = GitCli.diff_name_status(dir.path(), "HEAD", None).unwrap();
        assert_eq!(changes.len(), 1);
        assert_eq!(changes[0].kind, ChangeKind::Modified);
        assert_eq!(changes[0].path, "file.rs");
    }

    #[test]
    fn status_porcelain_reports_dirty_state() {
        let dir = tempfile::tempdir().unwrap();
        git_init_repo(dir.path());
        std::fs::write(dir.path().join("file.rs"), "pub fn a() {}\n").unwrap();
        commit_all(dir.path(), "init");
        let git = GitCli;
        assert!(git.status_porcelain(dir.path()).unwrap().is_empty());
        std::fs::write(dir.path().join("file.rs"), "pub fn changed() {}\n").unwrap();
        let status = git.status_porcelain(dir.path()).unwrap();
        assert_eq!(status.len(), 1);
        assert_eq!(status[0].path, "file.rs");
    }

    #[test]
    fn log_name_status_lists_recent_commits_most_recent_first() {
        let dir = tempfile::tempdir().unwrap();
        git_init_repo(dir.path());
        std::fs::write(dir.path().join("older.rs"), "pub fn a() {}\n").unwrap();
        commit_all(dir.path(), "older");
        std::fs::write(dir.path().join("newer.rs"), "pub fn b() {}\n").unwrap();
        commit_all(dir.path(), "newer");
        let git = GitCli;
        let log = git.log_name_status(dir.path(), 10).unwrap();
        assert_eq!(log.len(), 2);
        assert_eq!(log[0].paths, vec!["newer.rs".to_string()]);
        assert_eq!(log[1].paths, vec!["older.rs".to_string()]);
        assert!(
            log[0].timestamp.contains('T') || log[0].timestamp.contains('+'),
            "timestamp is RFC 3339-ish: {:?}",
            log[0].timestamp
        );
        // Limit truncates to the most recent N commits.
        let log = git.log_name_status(dir.path(), 1).unwrap();
        assert_eq!(log.len(), 1);
        assert_eq!(log[0].paths, vec!["newer.rs".to_string()]);
    }

    #[test]
    fn recency_scores_follow_reciprocal_rank_per_path() {
        let log = vec![
            CommitLogEntry {
                commit: "a".into(),
                timestamp: "2026-10-17T00:00:00Z".into(),
                paths: vec!["src/recent.rs".into()],
            },
            CommitLogEntry {
                commit: "b".into(),
                timestamp: "2026-10-16T00:00:00Z".into(),
                paths: vec!["src/older.rs".into(), "src/recent.rs".into()],
            },
            CommitLogEntry {
                commit: "c".into(),
                timestamp: "2026-10-15T00:00:00Z".into(),
                paths: vec!["src/oldest.rs".into()],
            },
        ];
        let scores = history_recency_millis(&log);
        // Best rank wins per path: rank 0 → 1000, rank 1 → 500, rank 2 → 333.
        assert_eq!(scores.get("src/recent.rs"), Some(&1000));
        assert_eq!(scores.get("src/older.rs"), Some(&500));
        assert_eq!(scores.get("src/oldest.rs"), Some(&333));
        // Paths absent from history have no entry (H = 0 there).
        assert!(!scores.contains_key("src/unknown.rs"));
        // Empty log → empty map.
        assert!(history_recency_millis(&[]).is_empty());
    }

    #[tokio::test]
    async fn register_is_idempotent_and_records_limitations() {
        let dir = tempfile::tempdir().unwrap();
        git_init_repo(dir.path());
        std::fs::write(dir.path().join("lib.rs"), "pub fn x() {}\n").unwrap();
        std::fs::write(dir.path().join(".gitmodules"), "").unwrap();
        commit_all(dir.path(), "init");

        let store = FakeStore(Mutex::new(HashMap::new()));
        let registry = RepositoryRegistry::new(&store, &GitCli);
        let first = registry.register(dir.path(), "hash-1").await.unwrap();
        assert!(first.limitations.iter().any(|l| l.contains("submodules")));
        let second = registry.register(dir.path(), "hash-1").await.unwrap();
        assert_eq!(first.repository_id, second.repository_id);

        let third = registry.register(dir.path(), "hash-2").await.unwrap();
        assert_eq!(first.repository_id, third.repository_id);
        assert_eq!(third.configuration_hash, "hash-2");
    }

    #[tokio::test]
    async fn register_rejects_non_git_directory() {
        let dir = tempfile::tempdir().unwrap();
        let store = FakeStore(Mutex::new(HashMap::new()));
        let registry = RepositoryRegistry::new(&store, &GitCli);
        let err = registry.register(dir.path(), "hash").await.unwrap_err();
        assert_eq!(err.code, ErrorCode::InvalidRequest);
    }
}
