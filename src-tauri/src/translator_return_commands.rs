//! Thin Tauri adapters over `byron_app::translator_returns`. No logic lives
//! here.

#[allow(unused_imports)]
use byron_app::session::StudioState;
#[allow(unused_imports)]
use byron_studio::translator_returns::{
    self, TranslatorImportReport, TranslatorNoteDecision, TranslatorNoteView,
};
#[allow(unused_imports)]
use byron_studio::{ProjectSnapshot, StudioProject};
#[allow(unused_imports)]
use serde::Deserialize;
#[allow(unused_imports)]
use tauri::State;

#[allow(unused_imports)]
pub use byron_app::translator_returns::*;

#[tauri::command(rename_all = "snake_case")]
pub fn import_translator_notes(
    path: String,
    project_path: String,
    state: State<'_, StudioState>,
) -> Result<TranslatorImportResult, String> {
    byron_app::translator_returns::import_translator_notes(path, project_path, &state)
}

#[tauri::command(rename_all = "snake_case")]
pub fn list_translator_notes(
    project_path: String,
    state: State<'_, StudioState>,
) -> Result<Vec<TranslatorNoteView>, String> {
    byron_app::translator_returns::list_translator_notes(project_path, &state)
}

#[tauri::command(rename_all = "snake_case")]
pub fn decide_translator_note(
    id: String,
    decision: TranslatorDecisionWire,
    project_path: String,
    state: State<'_, StudioState>,
) -> Result<ProjectSnapshot, String> {
    byron_app::translator_returns::decide_translator_note(id, decision, project_path, &state)
}
