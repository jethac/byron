//! Thin Tauri adapters over `byron_app::session`: project lifecycle, canon
//! edits, kits, publishing and checkpoints. No logic lives here.

#[allow(unused_imports)]
use byron_studio::{ProjectSnapshot, StudioProject};
#[allow(unused_imports)]
use serde::Deserialize;
#[allow(unused_imports)]
use std::fs;
#[allow(unused_imports)]
use std::sync::Mutex;
#[allow(unused_imports)]
use tauri::State;

#[allow(unused_imports)]
pub use byron_app::session::*;

#[tauri::command]
pub fn create_series(
    path: String,
    title: String,
    kind: String,
    state: State<'_, StudioState>,
) -> Result<ProjectSnapshot, String> {
    byron_app::session::create_series(path, title, kind, &state)
}

#[tauri::command]
pub fn open_series(path: String, state: State<'_, StudioState>) -> Result<ProjectSnapshot, String> {
    byron_app::session::open_series(path, &state)
}

#[tauri::command]
pub fn get_snapshot(state: State<'_, StudioState>) -> Result<ProjectSnapshot, String> {
    byron_app::session::get_snapshot(&state)
}

#[tauri::command]
pub fn close_series(state: State<'_, StudioState>) -> Result<(), String> {
    byron_app::session::close_series(&state)
}

#[tauri::command]
pub fn create_scene(
    title: String,
    position: PositionWire,
    state: State<'_, StudioState>,
) -> Result<ProjectSnapshot, String> {
    byron_app::session::create_scene(title, position, &state)
}

#[tauri::command]
pub fn save_scene(
    id: String,
    text: String,
    state: State<'_, StudioState>,
) -> Result<ProjectSnapshot, String> {
    byron_app::session::save_scene(id, text, &state)
}

#[tauri::command]
pub fn upsert_entity(
    entity: byron_studio::Entity,
    state: State<'_, StudioState>,
) -> Result<ProjectSnapshot, String> {
    byron_app::session::upsert_entity(entity, &state)
}

#[tauri::command]
pub fn upsert_alias(
    alias: byron_studio::Alias,
    state: State<'_, StudioState>,
) -> Result<ProjectSnapshot, String> {
    byron_app::session::upsert_alias(alias, &state)
}

#[tauri::command]
pub fn upsert_fact(
    fact: byron_studio::Fact,
    state: State<'_, StudioState>,
) -> Result<ProjectSnapshot, String> {
    byron_app::session::upsert_fact(fact, &state)
}

#[tauri::command]
pub fn upsert_thread(
    thread: byron_studio::Thread,
    state: State<'_, StudioState>,
) -> Result<ProjectSnapshot, String> {
    byron_app::session::upsert_thread(thread, &state)
}

#[tauri::command]
pub fn capture_note(
    body: String,
    state: State<'_, StudioState>,
) -> Result<ProjectSnapshot, String> {
    byron_app::session::capture_note(body, &state)
}

#[tauri::command]
pub fn fork_series(
    path: String,
    title: String,
    state: State<'_, StudioState>,
) -> Result<ProjectSnapshot, String> {
    byron_app::session::fork_series(path, title, &state)
}

#[tauri::command]
pub fn check_series(state: State<'_, StudioState>) -> Result<ProjectSnapshot, String> {
    byron_app::session::check_series(&state)
}

#[tauri::command]
pub fn upsert_plan(
    plan: byron_studio::PlanNode,
    state: State<'_, StudioState>,
) -> Result<ProjectSnapshot, String> {
    byron_app::session::upsert_plan(plan, &state)
}

#[tauri::command]
pub fn upsert_phase(
    phase: byron_studio::VoicePhase,
    state: State<'_, StudioState>,
) -> Result<ProjectSnapshot, String> {
    byron_app::session::upsert_phase(phase, &state)
}

#[tauri::command]
pub fn mark_selection(
    selection: byron_studio::MarkerSelection,
    state: State<'_, StudioState>,
) -> Result<ProjectSnapshot, String> {
    byron_app::session::mark_selection(selection, &state)
}

#[tauri::command]
pub fn reject_proposal(
    id: String,
    state: State<'_, StudioState>,
) -> Result<ProjectSnapshot, String> {
    byron_app::session::reject_proposal(id, &state)
}

#[tauri::command]
pub fn export_kit(
    scope: String,
    upto: Option<String>,
    out: String,
    state: State<'_, StudioState>,
) -> Result<ExportReport, String> {
    byron_app::session::export_kit(scope, upto, out, &state)
}

#[tauri::command]
pub fn import_kit(path: String, state: State<'_, StudioState>) -> Result<ImportResult, String> {
    byron_app::session::import_kit(path, &state)
}

#[tauri::command]
pub fn import_manuscript(
    path: String,
    state: State<'_, StudioState>,
) -> Result<ImportResult, String> {
    byron_app::session::import_manuscript(path, &state)
}

#[tauri::command]
pub fn publish_markdown(
    out: String,
    state: State<'_, StudioState>,
) -> Result<PublishReport, String> {
    byron_app::session::publish_markdown(out, &state)
}

#[tauri::command]
pub fn publish_html(out: String, state: State<'_, StudioState>) -> Result<PublishReport, String> {
    byron_app::session::publish_html(out, &state)
}

#[tauri::command]
pub fn publish_docx(out: String, state: State<'_, StudioState>) -> Result<PublishReport, String> {
    byron_app::session::publish_docx(out, &state)
}

#[tauri::command]
pub fn diff_kits(a: String, b: String) -> Result<Vec<KitDiffWire>, String> {
    byron_app::session::diff_kits(a, b)
}

#[tauri::command]
pub fn checkpoint_project(
    message: String,
    state: State<'_, StudioState>,
) -> Result<CheckpointReport, String> {
    byron_app::session::checkpoint_project(message, &state)
}

#[tauri::command]
pub fn checkpoint_log(
    limit: Option<u32>,
    state: State<'_, StudioState>,
) -> Result<Vec<byron_git::Checkpoint>, String> {
    byron_app::session::checkpoint_log(limit, &state)
}

#[tauri::command]
pub fn checkpoint_diff(state: State<'_, StudioState>) -> Result<String, String> {
    byron_app::session::checkpoint_diff(&state)
}
