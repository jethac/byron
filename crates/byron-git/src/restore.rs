//! Read-only checkpoint extraction for safe restore (#94).
//!
//! Restoring a checkpoint consumes one commit's tree without ever checking
//! it out, resetting or mutating the source project. The extraction API
//! validates the commit id and every path and refuses anything that is not a
//! regular file: symlinks, submodules, traversal names and oversized blobs.

use std::path::Path;

use anyhow::{bail, Context, Result};
use git2::{ObjectType, Oid, Repository, Tree};

/// A regular file extracted from a commit tree. `path` is the validated
/// repository-relative path with forward slashes; `bytes` are the exact
/// committed contents.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TreeFile {
    pub path: String,
    pub bytes: Vec<u8>,
}

/// Per-file extraction cap, aligned with the interchange import limit so a
/// checkpoint can never smuggle an unbounded payload into restore.
pub const MAX_EXTRACT_BYTES: usize = 64 * 1024 * 1024;

/// Validates a repository-relative tree path. Returns the same path on
/// success. Refuses absolute paths, traversal (`..`), current-directory
/// markers, backslashes and empty components, so extracted names can only
/// address regular files inside the restored copy.
pub fn validate_tree_path(path: &str) -> Result<String> {
    let reject = |reason: &str| anyhow::anyhow!("Unsafe tree path {path:?}: {reason}");
    if path.is_empty() {
        return Err(reject("empty path"));
    }
    if path.starts_with('/') {
        return Err(reject("absolute path"));
    }
    for component in path.split('/') {
        if component.is_empty() {
            return Err(reject("empty component"));
        }
        if component == "." || component == ".." {
            return Err(reject("traversal"));
        }
        if component.contains('\\') {
            return Err(reject("backslash"));
        }
    }
    Ok(path.to_string())
}

/// Extracts every regular file of one commit's tree below `prefix` (an empty
/// prefix selects the whole tree). Read-only: the repository, worktree and
/// refs are never modified.
pub fn extract_commit_tree(
    repo_path: &Path,
    commit_id: &str,
    prefix: &str,
) -> Result<Vec<TreeFile>> {
    let trimmed = commit_id.trim();
    let oid =
        Oid::from_str(trimmed).with_context(|| format!("Invalid checkpoint id {trimmed:?}"))?;
    let repo = crate::open_existing(repo_path)?;
    let commit = repo
        .find_commit(oid)
        .with_context(|| format!("Checkpoint {trimmed} not found in {}", repo_path.display()))?;
    let tree = commit.tree()?;

    let (base_prefix, root) = if prefix.is_empty() {
        (String::new(), tree)
    } else {
        let entry = tree
            .get_path(Path::new(prefix))
            .with_context(|| format!("Checkpoint has no {prefix:?} entry"))?;
        if entry.kind() != Some(ObjectType::Tree) {
            bail!("Checkpoint entry {prefix:?} is not a directory");
        }
        let sub = repo.find_tree(entry.id())?;
        (format!("{}/", prefix.trim_matches('/')), sub)
    };

    let mut files = Vec::new();
    walk_tree(&repo, &root, &base_prefix, &mut files)?;
    Ok(files)
}

fn walk_tree(
    repo: &Repository,
    tree: &Tree<'_>,
    prefix: &str,
    files: &mut Vec<TreeFile>,
) -> Result<()> {
    for entry in tree.iter() {
        let name = entry
            .name()
            .context("Checkpoint tree entry has a non-UTF-8 name")?;
        let path = validate_tree_path(&format!("{prefix}{name}"))?;
        // Tree entry modes are raw POSIX mode bits; classify by type bits so
        // regular-file variants (0644/0664/0755) are all accepted.
        match entry.filemode() & 0o170_000 {
            0o040_000 => {
                let sub = repo.find_tree(entry.id())?;
                walk_tree(repo, &sub, &format!("{path}/"), files)?;
            }
            0o100_000 => {
                let blob = repo.find_blob(entry.id())?;
                let size = blob.size();
                if size > MAX_EXTRACT_BYTES {
                    bail!(
                        "Checkpoint file {path} is too large ({size} bytes); refusing files over \
                         {MAX_EXTRACT_BYTES} bytes"
                    );
                }
                files.push(TreeFile {
                    path,
                    bytes: blob.content().to_vec(),
                });
            }
            0o120_000 => {
                bail!("Checkpoint contains a symlink {path}; only regular files can be restored")
            }
            0o160_000 => {
                bail!("Checkpoint contains a submodule {path}; only regular files can be restored")
            }
            other => bail!("Checkpoint entry {path} is not a regular file (mode {other:o})"),
        }
    }
    Ok(())
}
