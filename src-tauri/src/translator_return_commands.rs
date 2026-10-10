//! Translator-return IPC commands (issue #98): thin Tauri handlers over the
//! byron-studio translator-returns service. Every command resolves the open
//! project through `StudioState`'s mutex AND binds the caller-declared
//! canonical project path under that same lock — the frontend check alone is
//! never trusted, and a stale action (e.g. replayed against a fork that
//! shares stable ids) cannot touch the wrong project's notes. No domain
//! logic lives in this module.

use byron_studio::translator_returns::{
    self, TranslatorImportReport, TranslatorNoteDecision, TranslatorNoteView,
};
use byron_studio::{ProjectSnapshot, StudioProject};
use serde::Deserialize;
use tauri::State;

use super::commands::StudioState;

/// Resolve the open project under the studio state's mutex and verify the
/// caller's canonical project binding before running `op`. Mirrors the
/// shared `StudioState` helper so this module stays self-contained next to
/// the coordinator-owned commands module; the lock (and therefore the
/// binding verification) is the same one every project command uses.
fn with_bound_project<R>(
    state: &StudioState,
    project_path: &str,
    op: impl FnOnce(&StudioProject) -> anyhow::Result<R>,
) -> Result<R, String> {
    let guard = state
        .0
        .lock()
        .map_err(|_| "studio state poisoned".to_string())?;
    let project = match guard.as_ref() {
        Some(project) => project,
        None => return Err("No project open".to_string()),
    };
    let claimed = std::path::Path::new(project_path);
    let canonical = claimed.canonicalize().map_err(|_| {
        format!(
            "project binding mismatch: requested project path {project_path} does not exist \
             (the open project is {})",
            project.path().display()
        )
    })?;
    if canonical != project.path() {
        return Err(format!(
            "project binding mismatch: requested project {} but the open project is {}; \
             reload the queue for the open project",
            canonical.display(),
            project.path().display()
        ));
    }
    op(project).map_err(|error| error.to_string())
}

/// Validate that a wire argument is nonempty while preserving its EXACT
/// bytes (#98 corrective M3): a file path with meaningful leading/trailing
/// spaces is a legal filesystem path, and trimming it would silently break
/// both the import and the canonical project binding.
fn string_arg(value: &str, name: &str) -> Result<String, String> {
    if value.trim().is_empty() {
        return Err(format!("{name} must not be empty"));
    }
    Ok(value.to_string())
}

/// The import report plus the fresh snapshot, mirroring the kit-import
/// report shape so the frontend hydrates the authoritative queue state.
#[derive(Debug, Clone, serde::Serialize)]
pub struct TranslatorImportResult {
    pub report: TranslatorImportReport,
    pub snapshot: ProjectSnapshot,
}

#[derive(Debug, Clone, Copy, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TranslatorDecisionWire {
    Resolve,
    Reject,
}

impl From<TranslatorDecisionWire> for TranslatorNoteDecision {
    fn from(wire: TranslatorDecisionWire) -> Self {
        match wire {
            TranslatorDecisionWire::Resolve => TranslatorNoteDecision::Resolve,
            TranslatorDecisionWire::Reject => TranslatorNoteDecision::Reject,
        }
    }
}

/// Import a translator-returns JSONL file into the open project's Author
/// review queue. `project_path` must name the open project by canonical
/// path; the whole file is validated first and applied in one transaction,
/// so a rejected import leaves the project verbatim.
#[tauri::command(rename_all = "snake_case")]
pub fn import_translator_notes(
    path: String,
    project_path: String,
    state: State<'_, StudioState>,
) -> Result<TranslatorImportResult, String> {
    let path = string_arg(&path, "path")?;
    let project_path = string_arg(&project_path, "project_path")?;
    with_bound_project(&state, &project_path, |project| {
        let report = translator_returns::import_translator_notes(
            project.store(),
            std::path::Path::new(&path),
        )?;
        let snapshot = project.snapshot()?;
        Ok(TranslatorImportResult { report, snapshot })
    })
}

/// Typed read of every queued translator note with its CURRENT derived
/// target status and recorded decision. Read-only: deriving status never
/// mutates stored history.
#[tauri::command(rename_all = "snake_case")]
pub fn list_translator_notes(
    project_path: String,
    state: State<'_, StudioState>,
) -> Result<Vec<TranslatorNoteView>, String> {
    let project_path = string_arg(&project_path, "project_path")?;
    with_bound_project(&state, &project_path, |project| {
        translator_returns::list_translator_notes(project.store())
    })
}

/// Resolve or reject one pending translator note. The binding is verified
/// under the lock (a stale decision must not resolve a fork's copy), the
/// typed record is verified before deciding, and nothing but the proposal
/// status changes.
#[tauri::command(rename_all = "snake_case")]
pub fn decide_translator_note(
    id: String,
    decision: TranslatorDecisionWire,
    project_path: String,
    state: State<'_, StudioState>,
) -> Result<ProjectSnapshot, String> {
    let id = string_arg(&id, "id")?;
    let project_path = string_arg(&project_path, "project_path")?;
    with_bound_project(&state, &project_path, |project| {
        translator_returns::decide_translator_note(project.store(), &id, decision.into())?;
        project.snapshot()
    })
}
