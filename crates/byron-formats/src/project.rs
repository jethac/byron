//! Project folder helpers: `byron.json` + `.byron/canon.db`. Shared by the
//! CLI and the desktop coordinator (#92).

use anyhow::{bail, Context, Result};
use std::path::{Path, PathBuf};

use crate::manifest::{read_project_manifest, write_project_manifest, ProjectManifest};

pub struct Project {
    pub root: PathBuf,
    pub store: byron_core::Store,
    pub manifest: ProjectManifest,
}

/// The project's canon database path: `<root>/.byron/canon.db`.
pub fn canon_db_path(root: &Path) -> PathBuf {
    root.join(".byron").join("canon.db")
}

/// Create a new project folder (refuses to clobber an existing manifest).
pub fn create_project(root: &Path, title: &str, kind: &str) -> Result<Project> {
    if title.trim().is_empty() {
        bail!("project title must not be empty");
    }
    if kind.trim().is_empty() {
        bail!("project kind must not be empty");
    }
    let manifest_path = root.join("byron.json");
    if manifest_path.exists() {
        bail!("project already exists: {}", manifest_path.display());
    }
    std::fs::create_dir_all(root).with_context(|| format!("creating {}", root.display()))?;
    std::fs::create_dir_all(root.join(".byron"))?;
    let manifest = ProjectManifest {
        format: crate::manifest::PROJECT_FORMAT.to_string(),
        version: crate::manifest::FORMAT_VERSION.to_string(),
        title: title.to_string(),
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
    })
}

/// Open an existing project folder.
pub fn open_project(root: &Path) -> Result<Project> {
    let manifest = read_project_manifest(root)
        .with_context(|| format!("not a byron project: {}", root.join("byron.json").display()))?;
    let db = canon_db_path(root);
    if !db.exists() {
        bail!(
            "project {} has no .byron/canon.db (run `byron init` first)",
            root.display()
        );
    }
    let store = byron_core::Store::open(&db)?;
    Ok(Project {
        root: root.to_path_buf(),
        store,
        manifest,
    })
}
