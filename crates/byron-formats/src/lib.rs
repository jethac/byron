//! byron-formats: canon interchange for Byron (TDD §5).
//!
//! Owns the versioned `.byron` interchange folder (export/import), the
//! project folder layout (`byron.json` + `canon.db`), lossless Markdown
//! manuscript import/publish, HTML/DOCX manuscript publication, kit diff,
//! the kit leak-test harness, the store-free read-only kit reader (`kit`)
//! and the translator-returns v1 format (`returns`). Format validation lives here; byron-core
//! is consumed, never modified.

pub mod diff;
pub mod export;
pub mod fixture;
pub mod import;
pub mod kit;
pub mod leaktest;
pub mod manifest;
pub mod markdown;
pub mod project;
pub mod publish;
pub mod returns;
pub mod wire;
mod zip;

pub use diff::{diff_kits, format_diff, DiffChange, KitDiffEntry};
pub use export::export_series;
pub use import::{import_series, ImportReport};
pub use kit::{affected_chunks, read_kit, AffectedChunk, Kit, KitChunk, KitPhase, KitScene};
pub use leaktest::{run_leaktest, LeakCheck, LeakReport};
pub use manifest::{
    read_canon_manifest, read_project_manifest, write_canon_manifest, write_project_manifest,
    CanonManifest, ProjectManifest, CANON_FORMAT, FORMAT_VERSION, PROJECT_FORMAT,
};
pub use markdown::{import_markdown, publish_markdown};
pub use project::{
    canon_db_path, create_project, open_project, validate_kind, Project, PROJECT_KINDS,
};
pub use publish::{publish_docx, publish_html};
