//! Byron desktop commands: thin Tauri IPC handlers over the
//! coordinator-owned `byron-studio` facade (contract in coordination issue
//! #92). Every command returns the full project snapshot or a string error;
//! no domain logic lives here.

use std::sync::Mutex;

use byron_studio::{ProjectSnapshot, StudioProject};
use serde::Deserialize;
use tauri::State;

/// The open project. The backend owns exactly one at a time; opening or
/// forking replaces it.
pub struct StudioState(pub Mutex<Option<StudioProject>>);

impl StudioState {
    pub fn new() -> Self {
        Self(Mutex::new(None))
    }

    fn with_project<R>(
        &self,
        op: impl FnOnce(&StudioProject) -> anyhow::Result<R>,
    ) -> Result<R, String> {
        let guard = self
            .0
            .lock()
            .map_err(|_| "studio state poisoned".to_string())?;
        match guard.as_ref() {
            Some(project) => op(project).map_err(|error| error.to_string()),
            None => Err("No project open".to_string()),
        }
    }

    fn replace<R>(
        &self,
        make: impl FnOnce() -> anyhow::Result<(StudioProject, R)>,
    ) -> Result<R, String> {
        let (project, result) = make().map_err(|error| error.to_string())?;
        let mut guard = self
            .0
            .lock()
            .map_err(|_| "studio state poisoned".to_string())?;
        *guard = Some(project);
        Ok(result)
    }
}

impl Default for StudioState {
    fn default() -> Self {
        Self::new()
    }
}

/// Position as sent by the frontend: the `{book, chapter, scene, para?}`
/// object used across the snapshot serde. The studio facade takes positions
/// as `b.c.s[.p]` strings, so this converts at the IPC boundary.
#[derive(Debug, Clone, Copy, Deserialize)]
pub struct PositionWire {
    pub book: u16,
    pub chapter: u32,
    pub scene: u16,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub para: Option<u32>,
}

impl From<PositionWire> for byron_studio::Position {
    fn from(wire: PositionWire) -> Self {
        match wire.para {
            Some(para) => Self::para_pos(wire.book, wire.chapter, wire.scene, para),
            None => Self::new(wire.book, wire.chapter, wire.scene),
        }
    }
}

fn string_arg(value: &str, name: &str) -> Result<String, String> {
    let trimmed = value.trim();
    if trimmed.is_empty() {
        return Err(format!("{name} must not be empty"));
    }
    Ok(trimmed.to_string())
}

#[tauri::command]
pub fn create_series(
    path: String,
    title: String,
    kind: String,
    state: State<'_, StudioState>,
) -> Result<ProjectSnapshot, String> {
    let path = string_arg(&path, "path")?;
    let title = string_arg(&title, "title")?;
    let kind = string_arg(&kind, "kind")?;
    state.replace(|| {
        let project = StudioProject::create(std::path::Path::new(&path), &title, &kind)?;
        let snapshot = project.snapshot()?;
        Ok((project, snapshot))
    })
}

#[tauri::command]
pub fn open_series(path: String, state: State<'_, StudioState>) -> Result<ProjectSnapshot, String> {
    let path = string_arg(&path, "path")?;
    state.replace(|| {
        let project = StudioProject::open(std::path::Path::new(&path))?;
        let snapshot = project.snapshot()?;
        Ok((project, snapshot))
    })
}

#[tauri::command]
pub fn get_snapshot(state: State<'_, StudioState>) -> Result<ProjectSnapshot, String> {
    state.with_project(|project| project.snapshot())
}

#[tauri::command]
pub fn create_scene(
    title: String,
    position: PositionWire,
    state: State<'_, StudioState>,
) -> Result<ProjectSnapshot, String> {
    let title = string_arg(&title, "title")?;
    let position: byron_studio::Position = position.into();
    state.with_project(|project| project.create_scene(&title, &position.to_string()))
}

#[tauri::command]
pub fn save_scene(
    id: String,
    text: String,
    state: State<'_, StudioState>,
) -> Result<ProjectSnapshot, String> {
    state.with_project(|project| project.save_scene(&id, &text))
}

#[tauri::command]
pub fn upsert_entity(
    entity: byron_studio::Entity,
    state: State<'_, StudioState>,
) -> Result<ProjectSnapshot, String> {
    state.with_project(|project| project.upsert_entity(entity))
}

#[tauri::command]
pub fn upsert_alias(
    alias: byron_studio::Alias,
    state: State<'_, StudioState>,
) -> Result<ProjectSnapshot, String> {
    state.with_project(|project| project.upsert_alias(alias))
}

#[tauri::command]
pub fn upsert_fact(
    fact: byron_studio::Fact,
    state: State<'_, StudioState>,
) -> Result<ProjectSnapshot, String> {
    state.with_project(|project| project.upsert_fact(fact))
}

#[tauri::command]
pub fn upsert_thread(
    thread: byron_studio::Thread,
    state: State<'_, StudioState>,
) -> Result<ProjectSnapshot, String> {
    state.with_project(|project| project.upsert_thread(thread))
}

#[tauri::command]
pub fn capture_note(
    body: String,
    state: State<'_, StudioState>,
) -> Result<ProjectSnapshot, String> {
    let body = string_arg(&body, "body")?;
    state.with_project(|project| project.capture_note(&body))
}

#[tauri::command]
pub fn fork_series(
    path: String,
    title: String,
    state: State<'_, StudioState>,
) -> Result<ProjectSnapshot, String> {
    let path = string_arg(&path, "path")?;
    let title = string_arg(&title, "title")?;
    state.replace(|| {
        let guard = state
            .0
            .lock()
            .map_err(|_| anyhow::anyhow!("studio state poisoned"))?;
        let current = guard
            .as_ref()
            .ok_or_else(|| anyhow::anyhow!("No project open"))?;
        // fork_to retains stable canon IDs and source provenance, per #92.
        let forked = current.fork_to(std::path::Path::new(&path), &title)?;
        let snapshot = forked.snapshot()?;
        drop(guard);
        Ok((forked, snapshot))
    })
}

#[tauri::command]
pub fn check_series(state: State<'_, StudioState>) -> Result<ProjectSnapshot, String> {
    state.with_project(|project| project.check())
}

#[tauri::command]
pub fn upsert_plan(
    plan: byron_studio::PlanNode,
    state: State<'_, StudioState>,
) -> Result<ProjectSnapshot, String> {
    state.with_project(|project| project.upsert_plan(plan))
}

#[tauri::command]
pub fn upsert_phase(
    phase: byron_studio::VoicePhase,
    state: State<'_, StudioState>,
) -> Result<ProjectSnapshot, String> {
    state.with_project(|project| project.upsert_phase(phase))
}

/// Editor selection annotation. `start`/`end` are DOM UTF-16 offsets; the
/// studio facade converts them to chunk byte spans. Reattachment carries a
/// pending `marker_reanchor` proposal id; nothing is guessed here.
#[tauri::command]
pub fn mark_selection(
    selection: byron_studio::MarkerSelection,
    state: State<'_, StudioState>,
) -> Result<ProjectSnapshot, String> {
    state.with_project(|project| project.mark_selection(selection))
}

#[tauri::command]
pub fn reject_proposal(
    id: String,
    state: State<'_, StudioState>,
) -> Result<ProjectSnapshot, String> {
    let id = string_arg(&id, "id")?;
    state.with_project(|project| project.reject_proposal(&id))
}
