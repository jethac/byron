//! Thin Tauri adapters over `byron_app::divergences`. No logic lives here.

#[allow(unused_imports)]
use byron_app::session::StudioState;
#[allow(unused_imports)]
use byron_studio::{DivergenceDecisionInput, DivergenceReport};
#[allow(unused_imports)]
use tauri::State;

#[allow(unused_imports)]
pub use byron_app::divergences::*;

#[tauri::command]
pub fn compare_divergences(state: State<'_, StudioState>) -> Result<DivergenceReport, String> {
    byron_app::divergences::compare_divergences(&state)
}

#[tauri::command]
pub fn record_divergence_decision(
    decision: DivergenceDecisionInput,
    state: State<'_, StudioState>,
) -> Result<DivergenceReport, String> {
    byron_app::divergences::record_divergence_decision(decision, &state)
}
