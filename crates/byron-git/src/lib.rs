//! Embedded git checkpoints for Byron projects.
//!
//! Byron projects are plain folders (for example `series.byron/`) holding
//! human-readable exports — interchange JSON, scene Markdown, studio
//! metadata. This crate records their history with libgit2 so checkpoints
//! work with no system git installation and no network.
//!
//! Design rules:
//!
//! - A repository is created exactly at the given project path, never
//!   discovered upward, so an unrelated parent repository is never touched.
//! - Only human-readable files are committed. SQLite databases and their
//!   WAL/SHM companions, environment files and key material are excluded by
//!   name, so canon data and secrets can never leak into history.
//! - Working data is sacred: checkpoints stage and commit, they never
//!   reset, restore, force or delete anything.

use std::path::Path;

use git2::{Diff, DiffFormat, DiffOptions, IndexAddOption, Oid, Repository, Signature, Sort, Tree};
use serde::{Deserialize, Serialize};

/// A recorded checkpoint: one local commit on the project history.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Checkpoint {
    pub id: String,
    pub message: String,
    pub timestamp: i64,
}

/// File names that must never enter a checkpoint. Canonical Byron database
/// names cover the common layout; the extension list keeps other database
/// engines out as well.
fn is_excluded_name(name: &str) -> bool {
    let excluded_files = [
        "canon.db",
        "canon.db-wal",
        "canon.db-shm",
        "id_rsa",
        "id_dsa",
        "id_ecdsa",
        "id_ed25519",
    ];
    if excluded_files.iter().any(|f| name.eq_ignore_ascii_case(f)) {
        return true;
    }
    if name.starts_with(".env") {
        return true;
    }
    let excluded_extensions = [
        "db",
        "db-wal",
        "db-shm",
        "sqlite",
        "sqlite3",
        "sqlite-wal",
        "sqlite-shm",
        "key",
        "pem",
        "p12",
        "pfx",
    ];
    Path::new(name)
        .extension()
        .and_then(|ext| ext.to_str())
        .map(|ext| {
            excluded_extensions
                .iter()
                .any(|e| ext.eq_ignore_ascii_case(e))
        })
        .unwrap_or(false)
}

/// Decide whether a repository-relative path may be committed. Paths use
/// forward slashes as produced by git.
fn is_excluded(path: &Path) -> bool {
    path.file_name()
        .and_then(|name| name.to_str())
        .map(is_excluded_name)
        .unwrap_or(true)
}

/// Open the repository rooted exactly at `path`, creating one if needed.
///
/// Opening never walks parent directories: if `path` has no `.git`, a fresh
/// repository is initialised there, so checkpoints in a nested project can
/// never reach an unrelated enclosing repository.
fn open_or_init(path: &Path) -> anyhow::Result<Repository> {
    anyhow::ensure!(
        path.is_dir(),
        "project path {} is not a directory",
        path.display()
    );
    if path.join(".git").exists() {
        Ok(Repository::open(path)?)
    } else {
        Ok(Repository::init(path)?)
    }
}

fn open_existing(path: &Path) -> anyhow::Result<Repository> {
    anyhow::ensure!(
        path.is_dir(),
        "project path {} is not a directory",
        path.display()
    );
    anyhow::ensure!(
        path.join(".git").exists(),
        "no repository at {}; run init or checkpoint first",
        path.display()
    );
    Ok(Repository::open(path)?)
}

/// Commit identity for checkpoint commits. A user-configured identity wins;
/// otherwise a stable project-local identity is used so checkpoints never
/// depend on global git configuration.
fn commit_signature(repo: &Repository) -> anyhow::Result<Signature<'static>> {
    let config = repo.config()?;
    let name = config
        .get_string("user.name")
        .unwrap_or_else(|_| "Byron".to_string());
    let email = config
        .get_string("user.email")
        .unwrap_or_else(|_| "byron@localhost".to_string());
    Ok(Signature::now(&name, &email)?)
}

fn head_tree(repo: &Repository) -> anyhow::Result<Option<Tree<'_>>> {
    match repo.head() {
        Ok(head) => Ok(Some(head.peel_to_commit()?.tree()?)),
        Err(err) if err.code() == git2::ErrorCode::UnbornBranch => Ok(None),
        Err(err) => Err(err.into()),
    }
}

/// Stage the pending human-readable state: new and modified files are added,
/// removed files are dropped from the index. Excluded paths are left alone
/// in both directions.
fn stage_human_readable(repo: &Repository) -> anyhow::Result<()> {
    let mut index = repo.index()?;
    let mut add_filter = |path: &Path, _spec: &[u8]| -> i32 {
        if is_excluded(path) {
            1 // skip
        } else {
            0 // add / update
        }
    };
    index.add_all(["*"], IndexAddOption::DEFAULT, Some(&mut add_filter))?;
    // `add_all` covers additions and modifications; `update_all` processes
    // deletions the same way. Excluded paths are skipped so, for example, a
    // canon.db tracked by hand outside this crate stays untouched.
    index.update_all(["*"], Some(&mut add_filter))?;
    index.write()?;
    Ok(())
}

/// Build the tree reflecting the staged index.
fn staged_tree(repo: &Repository) -> anyhow::Result<Tree<'_>> {
    let mut index = repo.index()?;
    let tree_id = index.write_tree()?;
    Ok(repo.find_tree(tree_id)?)
}

fn print_diff(diff: &Diff) -> anyhow::Result<String> {
    let mut out = String::new();
    let mut skip = false;
    diff.print(DiffFormat::Patch, |delta, _hunk, line| {
        skip = delta.new_file().path().map(is_excluded).unwrap_or(false)
            || delta.old_file().path().map(is_excluded).unwrap_or(false);
        if !skip {
            let text = String::from_utf8_lossy(line.content());
            out.push_str(&text);
        }
        true
    })?;
    Ok(out)
}

/// Create a repository at `path` if none exists yet.
pub fn init(path: &Path) -> anyhow::Result<()> {
    open_or_init(path)?;
    Ok(())
}

/// Record the current human-readable state of the project as one local
/// commit, creating the repository first if needed.
///
/// Returns the full commit id. With no human-readable change pending, the
/// current head id is returned unchanged: checkpoints never invent empty
/// commits, and excluded files (databases, secrets) can never trigger one.
pub fn checkpoint(path: &Path, message: &str) -> anyhow::Result<String> {
    let message = message.trim();
    anyhow::ensure!(!message.is_empty(), "checkpoint message must be non-empty");

    let repo = open_or_init(path)?;
    stage_human_readable(&repo)?;

    let tree = staged_tree(&repo)?;
    let parent_tree = head_tree(&repo)?;

    let unchanged = match &parent_tree {
        Some(parent) => parent.id() == tree.id(),
        None => tree.is_empty(),
    };
    if unchanged {
        // Either a parent exists and the staged state matches it, or there
        // is no history and nothing human-readable to start one with.
        return match repo.head() {
            Ok(head) => Ok(head.peel_to_commit()?.id().to_string()),
            Err(_) => anyhow::bail!(
                "nothing to checkpoint: no human-readable files in {}",
                path.display()
            ),
        };
    }

    let signature = commit_signature(&repo)?;
    let parent_commit = match repo.head() {
        Ok(head) => Some(head.peel_to_commit()?),
        Err(err) if err.code() == git2::ErrorCode::UnbornBranch => None,
        Err(err) => return Err(err.into()),
    };
    let parents: Vec<&git2::Commit<'_>> = parent_commit.iter().collect();
    let commit = repo.commit(
        Some("HEAD"),
        &signature,
        &signature,
        message,
        &tree,
        &parents,
    )?;
    Ok(commit.to_string())
}

/// Return up to `limit` checkpoints, newest first.
pub fn log(path: &Path, limit: usize) -> anyhow::Result<Vec<Checkpoint>> {
    let repo = open_existing(path)?;
    let mut revwalk = repo.revwalk()?;
    revwalk.push_head()?;
    revwalk.set_sorting(Sort::TIME | Sort::TOPOLOGICAL)?;

    let mut checkpoints = Vec::new();
    for oid in revwalk {
        let oid: Oid = oid?;
        let commit = repo.find_commit(oid)?;
        if checkpoints.len() >= limit {
            break;
        }
        checkpoints.push(Checkpoint {
            id: commit.id().to_string(),
            message: commit.message().unwrap_or_default().trim().to_string(),
            timestamp: commit.time().seconds(),
        });
    }
    Ok(checkpoints)
}

/// Render the pending (uncommitted) human-readable changes as a unified
/// patch, including untracked files. Excluded paths never appear.
pub fn diff(path: &Path) -> anyhow::Result<String> {
    let repo = open_existing(path)?;
    let mut options = DiffOptions::new();
    options
        .include_untracked(true)
        .recurse_untracked_dirs(true)
        .show_untracked_content(true);

    let pending = match head_tree(&repo)? {
        Some(tree) => repo.diff_tree_to_workdir_with_index(Some(&tree), Some(&mut options))?,
        None => repo.diff_tree_to_workdir_with_index(None, Some(&mut options))?,
    };
    print_diff(&pending)
}
