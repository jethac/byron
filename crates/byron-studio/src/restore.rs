//! Safe checkpoint restore into a NEW project copy (#94).
//!
//! The service consumes checkpoint bytes extracted by the read-only git
//! layer: a root `byron.json` project manifest (distinct from the archive's
//! CanonManifest), the `archive/` Author interchange and an optional
//! `manuscript/` tree. Everything is staged in a sibling temporary
//! directory, validated and imported there, and only a complete, successful
//! restore is renamed into place. Any failure removes the staging directory
//! and never touches the destination or the source project.

use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};

use anyhow::{bail, Context, Result};

use crate::{write_metadata, Metadata, StudioProject, VERSION};

/// Per-file restore cap, aligned with the git extraction limit.
pub const MAX_RESTORE_BYTES: usize = 64 * 1024 * 1024;

/// One validated regular file delivered by the checkpoint extraction layer.
/// Paths are relative to their own tree root (e.g. `byron.json`,
/// `prose/book-01/ch-000001/scene-0001.md`); the service places them under
/// `archive/` and `manuscript/` itself, so tree files can never overwrite
/// the service-controlled root manifest or database.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RestoredFile {
    pub path: String,
    pub bytes: Vec<u8>,
}

/// Checkpoint content for one restore.
#[derive(Debug, Clone)]
pub struct RestoreInput {
    /// Bytes of the checkpoint's root `byron.json` (ProjectManifest).
    pub manifest_json: Vec<u8>,
    /// Files under the checkpoint's `archive/` directory.
    pub archive: Vec<RestoredFile>,
    /// Files under the checkpoint's `manuscript/` directory (may be empty).
    pub manuscript: Vec<RestoredFile>,
}

/// Validates a relative tree path from the extraction layer. The git layer
/// already enforces this; restore re-checks before touching the filesystem.
fn validate_tree_path(path: &str) -> Result<String> {
    let reject = |reason: &str| anyhow::anyhow!("Unsafe restore path {path:?}: {reason}");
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

fn sync_dir(dir: &Path) {
    if let Ok(handle) = fs::File::open(dir) {
        let _ = handle.sync_all();
    }
}

/// Writes validated files below `root`, creating parent directories.
fn write_tree(root: &Path, files: &[RestoredFile]) -> Result<()> {
    for file in files {
        let path = validate_tree_path(&file.path)?;
        if file.bytes.len() > MAX_RESTORE_BYTES {
            bail!(
                "Checkpoint file {} is too large ({} bytes); refusing files over {} bytes",
                file.path,
                file.bytes.len(),
                MAX_RESTORE_BYTES
            );
        }
        let target = root.join(&path);
        if !target.starts_with(root) {
            bail!("Unsafe restore path {:?}", file.path);
        }
        if let Some(parent) = target.parent() {
            fs::create_dir_all(parent)
                .with_context(|| format!("Creating restored directory {}", parent.display()))?;
        }
        let mut out = fs::File::create(&target)
            .with_context(|| format!("Writing restored file {}", target.display()))?;
        out.write_all(&file.bytes)
            .with_context(|| format!("Writing restored file {}", target.display()))?;
        out.sync_all().ok();
    }
    Ok(())
}

/// The unique staging directory name for one restore, kept out of the
/// destination until the new copy is complete.
fn staging_dir(destination: &Path) -> PathBuf {
    destination.parent().unwrap_or(Path::new(".")).join(format!(
        ".{}-restore-{}",
        destination
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_else(|| "destination".into()),
        ulid::Ulid::new()
    ))
}

fn cleanup_staging(stage: &Path) {
    let _ = fs::remove_dir_all(stage);
}

/// Restores a checkpoint into the NEW directory `destination` and returns
/// the opened project. The destination must not exist or must be an empty
/// directory; failures roll back completely.
pub fn restore_checkpoint_files(destination: &Path, input: RestoreInput) -> Result<StudioProject> {
    // The destination may be absent or an empty directory; anything else is
    // refused so existing author work can never be overwritten.
    if destination.exists() {
        if !destination.is_dir() {
            bail!("Destination is not a directory");
        }
        if fs::read_dir(destination)
            .with_context(|| format!("Reading destination {}", destination.display()))?
            .next()
            .is_some()
        {
            bail!("Destination is not empty; existing work will not be overwritten");
        }
    }
    let parent = destination.parent().with_context(|| {
        format!(
            "Destination {} has no parent directory",
            destination.display()
        )
    })?;
    fs::create_dir_all(parent).context("Create restore parent directory")?;
    let parent = parent.canonicalize().context("Resolve restore parent")?;
    let name = destination
        .file_name()
        .with_context(|| format!("Destination {} has no file name", destination.display()))?;
    let destination = parent.join(name);

    let stage = staging_dir(&destination);
    let result = (|| -> Result<StudioProject> {
        fs::create_dir_all(&stage).context("Create restore staging directory")?;

        // Root project metadata is parsed from the checkpoint's own
        // byron.json — a ProjectManifest, distinct from archive/ byron.json.
        fs::write(stage.join("byron.json"), &input.manifest_json)
            .context("Write checkpoint project manifest")?;
        let manifest = byron_formats::read_project_manifest(&stage)?;
        byron_formats::validate_kind(&manifest.kind)?;

        // Tree files are placed in their own directories; their relative
        // paths cannot escape or shadow service-controlled files.
        write_tree(&stage.join("archive"), &input.archive)?;
        write_tree(&stage.join("manuscript"), &input.manuscript)?;

        // Build the live database from the validated Author archive.
        let store = crate::Store::open(stage.join("canon.db"))?;
        byron_formats::import_series(&store, &stage.join("archive"))
            .context("Import checkpoint Author archive")?;
        // Close the database connection before the staging rename so no WAL
        // companion files are open while the copy is exposed.
        drop(store);

        // Preserve the checkpoint's title/kind/source_path/extensions
        // verbatim in the restored copy's metadata.
        write_metadata(
            &stage,
            &Metadata {
                version: VERSION,
                title: manifest.title,
                kind: manifest.kind,
                source_path: manifest.source_path,
                extensions: manifest.extensions,
            },
        )?;

        sync_dir(&stage);
        // Expose the completed copy atomically. A destination directory that
        // appeared meanwhile (or was left empty) is removed only if empty.
        if destination.is_dir() {
            fs::remove_dir(&destination)
                .with_context(|| format!("Removing empty destination {}", destination.display()))?;
        }
        fs::rename(&stage, &destination)
            .with_context(|| format!("Expose restored project at {}", destination.display()))?;
        sync_dir(&parent);
        StudioProject::open(&destination)
    })();
    if result.is_err() {
        cleanup_staging(&stage);
    }
    result
}
