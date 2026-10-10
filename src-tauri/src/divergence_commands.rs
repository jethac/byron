//! Divergence IPC commands (issue #95): thin Tauri handlers over the
//! byron-studio divergence service. Both commands resolve the open project
//! through `StudioState`'s mutex, so the backend's canonical-path and
//! stale-version verifications run under the project lock — the frontend
//! check alone is never trusted. Like every command here, no domain logic
//! lives in this module.

use byron_studio::{DivergenceDecisionInput, DivergenceReport};
use tauri::State;

use super::commands::StudioState;

/// Resolve the open project under the studio state's mutex. Mirrors the
/// shared `StudioState` helper so this module stays self-contained next to
/// the coordinator-owned commands module; the lock (and therefore the
/// backend verifications) is the same one every project command uses.
fn with_project<R>(
    state: &StudioState,
    op: impl FnOnce(&byron_studio::StudioProject) -> anyhow::Result<R>,
) -> Result<R, String> {
    let guard = state
        .0
        .lock()
        .map_err(|_| "studio state poisoned".to_string())?;
    match guard.as_ref() {
        Some(project) => op(project).map_err(|error| error.to_string()),
        None => Err("No project open".to_string()),
    }
}

/// Author-only source-versus-working canon comparison for the open fix-it
/// project. Read-only on both sides; errors (missing/moved source, no
/// recorded reference) are returned as string errors and change nothing.
#[tauri::command]
pub fn compare_divergences(state: State<'_, StudioState>) -> Result<DivergenceReport, String> {
    with_project(&state, |project| project.compare_source_divergences())
}

/// Record an explicit author decision for one divergence row. The backend
/// re-verifies, under the studio lock: the decision names the open project
/// by canonical working path, the source is still readable, and the
/// compared source/working versions are still current. Returns the fresh
/// comparison report with the decision attached.
#[tauri::command]
pub fn record_divergence_decision(
    decision: DivergenceDecisionInput,
    state: State<'_, StudioState>,
) -> Result<DivergenceReport, String> {
    with_project(&state, |project| {
        project.record_divergence_decision(&decision)
    })
}
