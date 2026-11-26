//! byron-formats: canon interchange for Byron (TDD §5).
//!
//! Owns the versioned `.byron` interchange folder (export/import), the
//! project folder layout (`byron.json` + `canon.db`), lossless Markdown
//! manuscript import/publish, HTML/DOCX manuscript publication, kit diff,
//! the kit leak-test harness, the store-free read-only kit reader (`kit`)
//! and the translator-returns v1 format (`returns`). Format validation lives here; byron-core
//! is consumed, never modified.

pub mod cards;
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
pub mod templates;
pub mod wire;
mod zip;

pub use cards::{
    embed_card_in_png, export_card_json_bytes, export_card_png_bytes, export_phase_card,
    import_card, import_card_file, import_lorebook_entries, import_lorebook_file, parse_card_json,
    parse_card_png, parse_card_value, parse_lorebook_json, parse_lorebook_value, read_card_file,
    CardImportOptions, CardImportReport, CardVersion, CharacterCard, LorebookEntry,
    LorebookImportOptions, LorebookImportReport,
};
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
pub use templates::{
    apply_story_template, build_story_template, list_story_templates, StoryTemplateInfo,
    TemplateApplyOptions, TemplateApplyReport,
};
