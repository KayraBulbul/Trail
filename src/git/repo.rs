use chrono::{DateTime, Utc};
use sha2::{Digest, Sha256};
use std::{
    fmt, fs,
    io::{self, Read},
    path::Path,
    process::Command,
};

pub const COMMIT_LIMIT: usize = 50;
pub const DIFF_LINE_LIMIT: usize = 5000;

#[derive(Debug, PartialEq)]
pub enum Head {
    Branch(String),
    Detached(String),
}

#[derive(Debug)]
pub struct GitInfo {
    pub head: Head,
}

#[derive(Debug)]
pub struct Summary {
    pub head: Head,
    pub files_changed: usize,
    pub last_commit: Option<DateTime<Utc>>,
}

#[derive(Debug)]
pub struct Branch {
    pub name: String,
    pub is_head: bool,
    pub last_commit: DateTime<Utc>,
}

#[derive(Debug)]
pub struct Commit {
    pub sha: String,
    pub short_sha: String,
    pub subject: String,
    pub time: DateTime<Utc>,
}

#[derive(Debug, Default)]
pub struct Diff {
    pub stat: String,
    pub patch: Vec<String>,
    pub untracked: Vec<String>,
    pub truncated: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WorkingTreeSnapshot {
    /// Full sha of the latest commit touching this folder, if any.
    pub head: Option<String>,
    /// SHA-256 of uncommitted status, diffs, and untracked files under this folder,
    /// or `None` when the working tree is clean.
    pub dirty_hash: Option<String>,
}

#[derive(Debug)]
pub enum GitError {
    NotInstalled,
    Io(io::Error),
    Failed(String),
}

impl fmt::Display for GitError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            GitError::NotInstalled => write!(f, "git is not installed"),
            GitError::Io(error) => write!(f, "couldn't run git: {error}"),
            GitError::Failed(stderr) => write!(f, "git failed: {stderr}"),
        }
    }
}

fn git(dir: &Path, args: &[&str]) -> Result<String, GitError> {
    git_bytes(dir, args).map(|bytes| String::from_utf8_lossy(&bytes).into_owned())
}

/// A Unix time printed by git, such as `%ct`.
fn timestamp(seconds: &str) -> Option<DateTime<Utc>> {
    DateTime::from_timestamp(seconds.parse().ok()?, 0)
}

/// Whether `dir` exists and is inside a repo. It's a single git call, so use it
/// rather than `detect` when the branch isn't needed, like when listing projects.
pub fn is_repo(dir: &Path) -> bool {
    dir.is_dir() && git(dir, &["rev-parse", "--is-inside-work-tree"]).is_ok()
}

/// Returns `None` if git isn't installed, `dir` doesn't exist, or `dir` isn't
/// inside a repo. Works for subdirectories of a repo and for repos with no commits.
pub fn detect(dir: &Path) -> Option<GitInfo> {
    if !dir.is_dir() {
        return None;
    }
    // There's no separate check for a repo: outside one both calls fail, and
    // git's usual message for that skips the second.
    let head = match git(dir, &["symbolic-ref", "--short", "-q", "HEAD"]) {
        Ok(branch) => Head::Branch(branch.trim().to_string()),
        Err(GitError::Failed(error)) if error.contains("not a git repository") => return None,
        Err(_) => Head::Detached(
            git(dir, &["rev-parse", "--short", "HEAD"])
                .ok()?
                .trim()
                .to_string(),
        ),
    };

    Some(GitInfo { head })
}

pub fn summary(dir: &Path) -> Result<Summary, GitError> {
    let info = detect(dir).ok_or_else(|| GitError::Failed("not a git repository".into()))?;
    Ok(Summary {
        head: info.head,
        files_changed: git(dir, &["status", "--porcelain", "--", "."])?
            .lines()
            .count(),
        last_commit: git(dir, &["log", "-1", "--format=%ct", "--", "."])
            .ok()
            .and_then(|out| timestamp(out.trim())),
    })
}

/// The full sha of `HEAD`, or `None` if `dir` isn't a repo or has no commits yet.
pub fn head_commit(dir: &Path) -> Option<String> {
    git(dir, &["rev-parse", "--verify", "-q", "HEAD"])
        .ok()
        .map(|sha| sha.trim().to_string())
}

pub fn branches(dir: &Path) -> Result<Vec<Branch>, GitError> {
    let branches = git(
        dir,
        &[
            "for-each-ref",
            "--sort=-committerdate",
            "--format=%(HEAD)%09%(refname:short)%09%(committerdate:unix)",
            "refs/heads",
        ],
    )?;

    // Lines that don't have exactly these fields are skipped.
    Ok(branches
        .lines()
        .filter_map(|branch| {
            let [head, name, time] = branch.split('\t').collect::<Vec<_>>()[..] else {
                return None;
            };
            Some(Branch {
                name: name.to_string(),
                is_head: head == "*",
                last_commit: timestamp(time)?,
            })
        })
        .collect())
}

pub fn commits(dir: &Path, branch: &str, limit: usize) -> Result<Vec<Commit>, GitError> {
    let commits = git(
        dir,
        &[
            "log",
            branch,
            "-n",
            limit.to_string().as_str(),
            "--format=%H%x09%h%x09%ct%x09%s",
            "--",
            ".",
        ],
    )?;

    Ok(commits
        .lines()
        .filter_map(|commit| {
            let [sha, short_sha, time, subject] = commit.splitn(4, '\t').collect::<Vec<_>>()[..]
            else {
                return None;
            };
            Some(Commit {
                sha: sha.to_string(),
                short_sha: short_sha.to_string(),
                subject: subject.to_string(),
                time: timestamp(time)?,
            })
        })
        .collect())
}

pub fn commit_diff(dir: &Path, sha: &str) -> Result<Diff, GitError> {
    let stat = git(dir, &["show", "--stat", "--format=", sha, "--", "."])?;
    let (patch, truncated) = cap_lines(&git(dir, &["show", "--format=", sha, "--", "."])?);
    Ok(Diff {
        stat,
        patch,
        truncated,
        ..Default::default()
    })
}

pub fn uncommitted_diff(dir: &Path) -> Result<Diff, GitError> {
    // Before the first commit there's no `HEAD` to diff against.
    let mut diff = Diff::default();
    if head_commit(dir).is_some() {
        diff.stat = git(dir, &["diff", "--stat", "HEAD", "--", "."])?;
        (diff.patch, diff.truncated) = cap_lines(&git(dir, &["diff", "HEAD", "--", "."])?);
    }
    let untracked = ["ls-files", "--others", "--exclude-standard", "--", "."];
    diff.untracked = git(dir, &untracked)?.lines().map(str::to_string).collect();
    Ok(diff)
}

/// The first `DIFF_LINE_LIMIT` lines, and whether there were more.
fn cap_lines(text: &str) -> (Vec<String>, bool) {
    let mut lines = text.lines();
    let kept = lines.by_ref().take(DIFF_LINE_LIMIT).map(str::to_string);
    (kept.collect(), lines.next().is_some())
}

pub fn commits_since(dir: &Path, sha: &str) -> Option<usize> {
    let range = format!("{sha}..HEAD");
    git(dir, &["rev-list", "--count", &range, "--", "."])
        .ok()?
        .trim()
        .parse::<usize>()
        .ok()
}

/// Cap per-file reads when hashing untracked files so huge binaries never stall a hook.
const UNTRACKED_HASH_LIMIT: u64 = 64 * 1024;

/// Captures the latest commit and a hash of uncommitted changes under `dir`.
/// Returns `None` if `dir` is not inside a git repository.
pub fn working_tree_snapshot(dir: &Path) -> Option<WorkingTreeSnapshot> {
    // This fails outside a repo, so it's also the check for one.
    let status = git_bytes(
        dir,
        &["status", "--porcelain=v1", "-z", "-unormal", "--", "."],
    )
    .ok()?;
    let head = git(dir, &["log", "-1", "--format=%H", "--", "."])
        .ok()
        .map(|sha| sha.trim().to_string())
        .filter(|sha| !sha.is_empty());
    if status.is_empty() {
        return Some(WorkingTreeSnapshot {
            head,
            dirty_hash: None,
        });
    }

    let mut hasher = Sha256::new();
    hash_chunk(&mut hasher, b"status", &status);

    let staged = git_bytes(
        dir,
        &[
            "diff",
            "--cached",
            "--no-ext-diff",
            "--no-textconv",
            "--binary",
            "--",
            ".",
        ],
    )
    .ok()?;
    hash_chunk(&mut hasher, b"diff-cached", &staged);

    let unstaged = git_bytes(
        dir,
        &[
            "diff",
            "--no-ext-diff",
            "--no-textconv",
            "--binary",
            "--",
            ".",
        ],
    )
    .ok()?;
    hash_chunk(&mut hasher, b"diff-worktree", &unstaged);

    let untracked = git_bytes(
        dir,
        &[
            "ls-files",
            "--others",
            "--exclude-standard",
            "-z",
            "--",
            ".",
        ],
    )
    .ok()?;
    let mut entries: Vec<&[u8]> = untracked
        .split(|&b| b == 0)
        .filter(|entry| !entry.is_empty())
        .collect();
    entries.sort_unstable();
    for entry in entries {
        hash_chunk(&mut hasher, b"untracked-name", entry);
        if let Ok(rel) = std::str::from_utf8(entry) {
            let path = dir.join(rel);
            if let Ok(meta) = fs::symlink_metadata(&path) {
                let file_type = meta.file_type();
                if file_type.is_symlink() {
                    if let Ok(target) = fs::read_link(&path) {
                        hash_chunk(
                            &mut hasher,
                            b"untracked-symlink",
                            target.as_os_str().as_encoded_bytes(),
                        );
                    }
                } else if file_type.is_file() {
                    hash_chunk(&mut hasher, b"untracked-len", &meta.len().to_le_bytes());
                    if let Ok(file) = fs::File::open(&path) {
                        let mut buf = Vec::new();
                        let _ = file.take(UNTRACKED_HASH_LIMIT).read_to_end(&mut buf);
                        hash_chunk(&mut hasher, b"untracked-bytes", &buf);
                    }
                } else {
                    // Never open FIFOs, sockets, or device nodes.
                    hash_chunk(&mut hasher, b"untracked-special", b"1");
                }
            }
        }
    }

    Some(WorkingTreeSnapshot {
        head,
        dirty_hash: Some(crate::format::hex(&hasher.finalize())),
    })
}

fn git_bytes(dir: &Path, args: &[&str]) -> Result<Vec<u8>, GitError> {
    let output = Command::new("git")
        .env("GIT_OPTIONAL_LOCKS", "0")
        .arg("-C")
        .arg(dir)
        .args(args)
        .output()
        .map_err(|error| match error.kind() {
            io::ErrorKind::NotFound => GitError::NotInstalled,
            _ => GitError::Io(error),
        })?;

    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr).trim().to_string();
        return Err(GitError::Failed(stderr));
    }

    Ok(output.stdout)
}

fn hash_chunk(hasher: &mut Sha256, label: &[u8], data: &[u8]) {
    hasher.update(label);
    hasher.update((data.len() as u64).to_le_bytes());
    hasher.update(data);
}

#[cfg(test)]
mod tests;
