//! Versioned manifests: the interchange `byron.json` (`byron-canon`) and the
//! project `byron.json` (`byron-project`). Unknown top-level keys are
//! preserved on read/write (extension metadata; #92).

use anyhow::{bail, Context, Result};
use serde::{Deserialize, Serialize};
use std::path::Path;

pub const CANON_FORMAT: &str = "byron-canon";
pub const PROJECT_FORMAT: &str = "byron-project";
/// The only interchange/project version this build reads and writes.
/// Newer versions are rejected with a clear error; migration hooks land here.
pub const FORMAT_VERSION: &str = "0.1";

/// Manifest of an interchange folder (`<kit>.byron/byron.json`).
/// `extensions.generic_names` (map entity id -> term) carries the
/// per-project genericisation lexicon (TDD §3.2) so scoped re-exports are
/// structurally stable after import.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CanonManifest {
    pub format: String,
    pub version: String,
    #[serde(default)]
    pub series: serde_json::Value,
    #[serde(flatten, default, skip_serializing_if = "serde_json::Map::is_empty")]
    pub extensions: serde_json::Map<String, serde_json::Value>,
}

/// Manifest of a project folder (`<project>/byron.json`).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ProjectManifest {
    pub format: String,
    pub version: String,
    pub title: String,
    pub kind: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source_path: Option<String>,
    #[serde(flatten, default, skip_serializing_if = "serde_json::Map::is_empty")]
    pub extensions: serde_json::Map<String, serde_json::Value>,
}

fn check_manifest(format: &str, version: &str) -> Result<()> {
    if format != CANON_FORMAT && format != PROJECT_FORMAT {
        bail!(
            "unknown manifest format {format:?} (expected {CANON_FORMAT:?} or {PROJECT_FORMAT:?})"
        );
    }
    if version != FORMAT_VERSION {
        bail!(
            "unsupported manifest version {version:?} (this build reads/writes {FORMAT_VERSION:?})"
        );
    }
    Ok(())
}

fn read_json_file(path: &Path) -> Result<serde_json::Value> {
    let bytes = std::fs::read(path).with_context(|| format!("reading {}", path.display()))?;
    if bytes.len() > MAX_MANIFEST_BYTES {
        bail!("{} is implausibly large", path.display());
    }
    serde_json::from_slice(&bytes).with_context(|| format!("parsing {}", path.display()))
}

pub(crate) const MAX_MANIFEST_BYTES: usize = 4 * 1024 * 1024;

/// Read and validate an interchange manifest from `dir/byron.json`.
pub fn read_canon_manifest(dir: &Path) -> Result<CanonManifest> {
    let path = dir.join("byron.json");
    let m: CanonManifest = serde_json::from_value(read_json_file(&path)?)
        .with_context(|| format!("invalid manifest {}", path.display()))?;
    check_manifest(&m.format, &m.version)
        .map_err(|e| anyhow::anyhow!("{e} ({})", path.display()))?;
    Ok(m)
}

/// Write an interchange manifest to `dir/byron.json`.
pub fn write_canon_manifest(dir: &Path, manifest: &CanonManifest) -> Result<()> {
    let path = dir.join("byron.json");
    let mut m = manifest.clone();
    m.format = CANON_FORMAT.to_string();
    m.version = FORMAT_VERSION.to_string();
    let data = serde_json::to_vec_pretty(&m)?;
    std::fs::write(&path, data).with_context(|| format!("writing {}", path.display()))
}

/// Read and validate a project manifest from `root/byron.json`.
pub fn read_project_manifest(root: &Path) -> Result<ProjectManifest> {
    let path = root.join("byron.json");
    let m: ProjectManifest = serde_json::from_value(read_json_file(&path)?)
        .with_context(|| format!("invalid manifest {}", path.display()))?;
    check_manifest(&m.format, &m.version)
        .map_err(|e| anyhow::anyhow!("{e} ({})", path.display()))?;
    if m.title.trim().is_empty() {
        bail!("project manifest {} has an empty title", path.display());
    }
    Ok(m)
}

/// Write a project manifest to `root/byron.json` (preserves extension keys
/// captured in `manifest.extensions`).
pub fn write_project_manifest(root: &Path, manifest: &ProjectManifest) -> Result<()> {
    let path = root.join("byron.json");
    let mut m = manifest.clone();
    m.format = PROJECT_FORMAT.to_string();
    m.version = FORMAT_VERSION.to_string();
    let data = serde_json::to_vec_pretty(&m)?;
    std::fs::write(&path, data).with_context(|| format!("writing {}", path.display()))
}
