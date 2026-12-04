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
pub mod docx;
pub mod export;
pub mod fixture;
pub mod fountain;
pub mod import;
pub mod kit;
pub mod leaktest;
pub mod manifest;
pub mod manuskript;
pub mod markdown;
pub mod obsidian;
pub mod plottr;
pub mod project;
pub mod publish;
pub mod returns;
pub mod scrivener;
pub mod studio;
pub mod templates;
pub mod wire;
mod xml_util;
pub mod ywriter;
mod zip;

pub use cards::{
    embed_card_in_png, export_card_json_bytes, export_card_png_bytes, export_phase_card,
    import_card, import_card_file, import_lorebook_entries, import_lorebook_file, parse_card_json,
    parse_card_png, parse_card_value, parse_lorebook_json, parse_lorebook_value, read_card_file,
    CardImportOptions, CardImportReport, CardVersion, CharacterCard, LorebookEntry,
    LorebookImportOptions, LorebookImportReport,
};
pub use diff::{diff_kits, format_diff, DiffChange, KitDiffEntry};
pub use docx::{import_docx, import_docx_bytes, DocxImportReport};
pub use export::export_series;
pub use fountain::{import_fountain, import_fountain_str, render_fountain, FountainImportReport};
pub use import::{import_series, ImportReport};
pub use kit::{affected_chunks, read_kit, AffectedChunk, Kit, KitChunk, KitPhase, KitScene};
pub use leaktest::{run_leaktest, LeakCheck, LeakReport};
pub use manifest::{
    read_canon_manifest, read_project_manifest, write_canon_manifest, write_project_manifest,
    CanonManifest, ProjectManifest, CANON_FORMAT, FORMAT_VERSION, PROJECT_FORMAT,
};
pub use manuskript::{import_manuskript, ManuskriptImportReport};
pub use markdown::{import_markdown, publish_markdown};
pub use obsidian::{
    export_obsidian, import_obsidian, render_obsidian_vault, ObsidianExportReport,
    ObsidianImportOptions, ObsidianImportReport,
};
pub use plottr::{import_plottr, import_plottr_value, render_plottr_json, PlottrImportReport};
pub use project::{
    canon_db_path, create_project, open_project, validate_kind, Project, PROJECT_KINDS,
};
pub use publish::{publish_docx, publish_html};
pub use scrivener::{import_scrivener, rtf_to_text, ScrivenerImportReport};
pub use studio::{
    export_studio_bundle, import_studio_bundle, inspect_studio_bundle, ConflictPolicy,
    StudioBundle, StudioBundleCounts, StudioConflict, StudioExportReport, StudioImportReport,
    StudioInspectReport, StudioMarker, StudioPhase, STUDIO_BUNDLE_FORMAT, STUDIO_CONFLICT_KIND,
};
pub use templates::{
    apply_story_template, build_story_template, list_story_templates, StoryTemplateInfo,
    TemplateApplyOptions, TemplateApplyReport,
};
pub use ywriter::{import_ywriter, import_ywriter_xml, render_ywriter_xml, YWriterImportReport};
