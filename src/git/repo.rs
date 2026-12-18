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

/// Returns `None` if git isn't installed, `dir` doesn't exist, or `dir` isn't
/// inside a repo. Works for subdirectories of a repo and for repos with no commits.
pub fn detect(dir: &Path) -> Option<GitInfo> {
    if !dir.is_dir() {
        return None;
    }
    git(dir, &["rev-parse", "--is-inside-work-tree"]).ok()?;

    let head = match git(dir, &["symbolic-ref", "--short", "-q", "HEAD"]) {
        Ok(branch) => Head::Branch(branch.trim().to_string()),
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
    let Some(info) = detect(dir) else {
        return Err(GitError::Failed("not a git repository".into()));
    };

    let files_changed = git(dir, &["status", "--porcelain", "--", "."])?
        .lines()
        .count();

    let last_commit = git(dir, &["log", "-1", "--format=%ct", "--", "."])
        .ok()
        .and_then(|out| out.trim().parse::<i64>().ok())
        .and_then(|secs| DateTime::from_timestamp(secs, 0));

    Ok(Summary {
        head: info.head,
        files_changed,
        last_commit,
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

    let mut vec: Vec<Branch> = Vec::new();

    for branch in branches.lines() {
        let split: Vec<&str> = branch.split('\t').collect();
        let [head, name, time] = split[..] else {
            continue;
        };
        let is_head = head == "*";
        let Some(last_commit) = time
            .parse::<i64>()
            .ok()
            .and_then(|secs| DateTime::from_timestamp(secs, 0))
        else {
            continue;
        };

        vec.push(Branch {
            name: name.to_string(),
            is_head,
            last_commit,
        });
    }

    Ok(vec)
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

    let mut vec: Vec<Commit> = Vec::new();

    for commit in commits.lines() {
        let log: Vec<&str> = commit.splitn(4, '\t').collect();
        let [sha, short_sha, unix_time, subject] = log[..] else {
            continue;
        };

        let Some(time) = unix_time
            .parse::<i64>()
            .ok()
            .and_then(|secs| DateTime::from_timestamp(secs, 0))
        else {
            continue;
        };

        vec.push(Commit {
            sha: sha.to_string(),
            short_sha: short_sha.to_string(),
            subject: subject.to_string(),
            time,
        });
    }

    Ok(vec)
}

pub fn commit_diff(dir: &Path, sha: &str) -> Result<Diff, GitError> {
    let stat = git(dir, &["show", "--stat", "--format=", sha, "--", "."])?;
    let output = git(dir, &["show", "--format=", sha, "--", "."])?;

    let (patch, truncated) = cap_lines(&output);
    Ok(Diff {
        stat,
        patch,
        truncated,
        ..Default::default()
    })
}

pub fn uncommitted_diff(dir: &Path) -> Result<Diff, GitError> {
    let has_commits = git(dir, &["rev-parse", "--verify", "-q", "HEAD"]).is_ok();
    let (stat, patch, truncated) = if has_commits {
        let stat = git(dir, &["diff", "--stat", "HEAD", "--", "."])?;
        let output = git(dir, &["diff", "HEAD", "--", "."])?;
        let (patch, truncated) = cap_lines(&output);
        (stat, patch, truncated)
    } else {
        (String::new(), Vec::new(), false)
    };

    let untracked_files = git(
        dir,
        &["ls-files", "--others", "--exclude-standard", "--", "."],
    )?;
    let untracked = untracked_files
        .lines()
        .map(|line| line.to_string())
        .collect();

    Ok(Diff {
        stat,
        patch,
        truncated,
        untracked,
    })
}

fn cap_lines(text: &str) -> (Vec<String>, bool) {
    (
        text.lines()
            .take(DIFF_LINE_LIMIT)
            .map(|line| line.to_string())
            .collect(),
        text.lines().count() > DIFF_LINE_LIMIT,
    )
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
    detect(dir)?;

    let head = git_bytes(dir, &["log", "-1", "--format=%H", "--", "."])
        .ok()
        .map(|bytes| String::from_utf8_lossy(&bytes).trim().to_string())
        .filter(|sha| !sha.is_empty());

    let status = git_bytes(
        dir,
        &["status", "--porcelain=v1", "-z", "-unormal", "--", "."],
    )
    .ok()?;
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

    let digest = hasher.finalize();
    let mut hex = String::with_capacity(digest.len() * 2);
    for byte in digest {
        use fmt::Write;
        let _ = write!(&mut hex, "{byte:02x}");
    }

    Some(WorkingTreeSnapshot {
        head,
        dirty_hash: Some(hex),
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
