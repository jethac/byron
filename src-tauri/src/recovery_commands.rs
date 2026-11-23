//! Thin Tauri adapters over `byron_app::recovery`: the draft journal and
//! checkpoint restore. No logic lives here.

#[allow(unused_imports)]
use byron_app::session::StudioState;
#[allow(unused_imports)]
use byron_studio::journal::{DraftJournal, DraftRecord, DraftSummary};
#[allow(unused_imports)]
use byron_studio::{restore_checkpoint_files, ProjectSnapshot, RestoreInput, RestoredFile};
#[allow(unused_imports)]
use std::path::{Path, PathBuf};
#[allow(unused_imports)]
use tauri::State;

#[allow(unused_imports)]
pub use byron_app::recovery::*;

#[tauri::command(rename_all = "snake_case")]
pub fn journal_record(
    project_path: String,
    scene_id: String,
    draft: String,
    base_text: String,
    expected_generation: u64,
    journal: State<'_, DraftJournalState>,
) -> Result<DraftRecord, String> {
    byron_app::recovery::journal_record(
        project_path,
        scene_id,
        draft,
        base_text,
        expected_generation,
        &journal,
    )
}

#[tauri::command(rename_all = "snake_case")]
pub fn journal_read(
    project_path: String,
    scene_id: String,
    journal: State<'_, DraftJournalState>,
) -> Result<Option<DraftRecord>, String> {
    byron_app::recovery::journal_read(project_path, scene_id, &journal)
}

#[tauri::command(rename_all = "snake_case")]
pub fn journal_list(
    project_path: String,
    journal: State<'_, DraftJournalState>,
) -> Result<Vec<DraftSummary>, String> {
    byron_app::recovery::journal_list(project_path, &journal)
}

#[tauri::command(rename_all = "snake_case")]
pub fn journal_confirm(
    project_path: String,
    scene_id: String,
    saved_text: String,
    expected_generation: u64,
    journal: State<'_, DraftJournalState>,
) -> Result<bool, String> {
    byron_app::recovery::journal_confirm(
        project_path,
        scene_id,
        saved_text,
        expected_generation,
        &journal,
    )
}

#[tauri::command(rename_all = "snake_case")]
pub fn journal_discard(
    project_path: String,
    scene_id: String,
    expected_generation: u64,
    journal: State<'_, DraftJournalState>,
) -> Result<bool, String> {
    byron_app::recovery::journal_discard(project_path, scene_id, expected_generation, &journal)
}

#[tauri::command(rename_all = "snake_case")]
pub fn restore_checkpoint(
    project_path: String,
    commit_id: String,
    destination: String,
    state: State<'_, StudioState>,
) -> Result<ProjectSnapshot, String> {
    byron_app::recovery::restore_checkpoint(project_path, commit_id, destination, &state)
}
