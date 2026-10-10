//! Project folder helpers: `byron.json` + `canon.db`. Shared by the CLI and
//! the desktop coordinator (#92): ONE live project database path,
//! `<project-folder>/canon.db`, where the project folder itself may be
//! named `series.byron`.

use anyhow::{bail, Context, Result};
use std::path::{Path, PathBuf};

use crate::manifest::{read_project_manifest, write_project_manifest, ProjectManifest};

/// The project kinds shared with the desktop facade (#92): `original`,
/// `reference`, `fix_it`.
pub const PROJECT_KINDS: [&str; 3] = ["original", "reference", "fix_it"];

pub struct Project {
    pub root: PathBuf,
    pub store: byron_core::Store,
    pub manifest: ProjectManifest,
    /// The live database: `<root>/canon.db`.
    pub store_path: PathBuf,
}

/// The project's canon database path: `<root>/canon.db`.
pub fn canon_db_path(root: &Path) -> PathBuf {
    root.join("canon.db")
}

/// Validate a project kind against the shared facade set.
pub fn validate_kind(kind: &str) -> Result<()> {
    if PROJECT_KINDS.contains(&kind) {
        Ok(())
    } else {
        bail!(
            "project kind must be one of {} (got {kind:?})",
            PROJECT_KINDS.join("|")
        )
    }
}

/// Create a new project folder. Refuses non-empty destinations and unknown
/// kinds; writes `byron.json` and the live `canon.db` (never nested).
pub fn create_project(root: &Path, title: &str, kind: &str) -> Result<Project> {
    if title.trim().is_empty() {
        bail!("project title must not be empty");
    }
    validate_kind(kind)?;
    let manifest_path = root.join("byron.json");
    if manifest_path.exists() {
        bail!("project already exists: {}", manifest_path.display());
    }
    if root.exists() && read_dir_nonempty(root)? {
        bail!(
            "refusing to create a project in non-empty directory {}",
            root.display()
        );
    }
    std::fs::create_dir_all(root).with_context(|| format!("creating {}", root.display()))?;
    let manifest = ProjectManifest {
        format: crate::manifest::PROJECT_FORMAT.to_string(),
        version: crate::manifest::FORMAT_VERSION.to_string(),
        title: title.trim().to_string(),
        kind: kind.to_string(),
        source_path: None,
        extensions: Default::default(),
    };
    write_project_manifest(root, &manifest)?;
    let store = byron_core::Store::open(canon_db_path(root))?;
    Ok(Project {
        root: root.to_path_buf(),
        store,
        manifest,
        store_path: canon_db_path(root),
    })
}

fn read_dir_nonempty(dir: &Path) -> Result<bool> {
    Ok(std::fs::read_dir(dir)
        .with_context(|| format!("reading {}", dir.display()))?
        .next()
        .is_some())
}

/// Open an existing project folder.
pub fn open_project(root: &Path) -> Result<Project> {
    let manifest = read_project_manifest(root)
        .with_context(|| format!("not a byron project: {}", root.join("byron.json").display()))?;
    let db = canon_db_path(root);
    if !db.exists() {
        bail!(
            "project {} has no canon.db (the live database is <project>/canon.db; \
             run `byron init` first)",
            root.display()
        );
    }
    let store = byron_core::Store::open(&db)?;
    Ok(Project {
        root: root.to_path_buf(),
        store,
        manifest,
        store_path: db,
    })
}
