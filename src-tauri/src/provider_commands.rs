//! Thin Tauri adapters over `byron_app::provider`, the provider service.
//! No logic lives here.

#[allow(unused_imports)]
use byron_app::session::StudioState;
#[allow(unused_imports)]
use byron_providers::{
    CompletionRequest, CompletionResponse, Message, OpenAiCompatibleProvider, Provider,
    ProviderConfig, Role, RoleBinding, RoleSettings,
};
#[allow(unused_imports)]
use byron_studio::{Confidence, Fact, FactObject, ProjectSnapshot, Provenance, StudioProject};
#[allow(unused_imports)]
use serde::{Deserialize, Serialize};
#[allow(unused_imports)]
use std::collections::{HashMap, HashSet, VecDeque};
#[allow(unused_imports)]
use std::path::PathBuf;
#[allow(unused_imports)]
use std::sync::atomic::{AtomicU64, Ordering};
#[allow(unused_imports)]
use std::sync::{Arc, Mutex};
#[allow(unused_imports)]
use tauri::State;

#[allow(unused_imports)]
pub use byron_app::provider::*;

#[tauri::command]
pub fn provider_settings(state: State<'_, ProviderState>) -> Result<SettingsView, String> {
    byron_app::provider::provider_settings(&state)
}

#[tauri::command]
pub async fn provider_save_config(
    config: ProviderConfig,
    state: State<'_, ProviderState>,
) -> Result<SettingsView, String> {
    byron_app::provider::provider_save_config(config, &state).await
}

#[tauri::command]
pub async fn provider_remove_config(
    name: String,
    state: State<'_, ProviderState>,
) -> Result<SettingsView, String> {
    byron_app::provider::provider_remove_config(name, &state).await
}

#[tauri::command]
pub async fn provider_save_binding(
    binding: RoleBinding,
    state: State<'_, ProviderState>,
) -> Result<SettingsView, String> {
    byron_app::provider::provider_save_binding(binding, &state).await
}

#[tauri::command]
pub async fn provider_remove_binding(
    role: Role,
    state: State<'_, ProviderState>,
) -> Result<SettingsView, String> {
    byron_app::provider::provider_remove_binding(role, &state).await
}

#[tauri::command]
pub async fn provider_set_key(
    name: String,
    value: String,
    state: State<'_, ProviderState>,
) -> Result<(), String> {
    byron_app::provider::provider_set_key(name, value, &state).await
}

#[tauri::command]
pub async fn provider_key_status(
    name: String,
    state: State<'_, ProviderState>,
) -> Result<bool, String> {
    byron_app::provider::provider_key_status(name, &state).await
}

#[tauri::command]
pub async fn provider_delete_key(
    name: String,
    state: State<'_, ProviderState>,
) -> Result<(), String> {
    byron_app::provider::provider_delete_key(name, &state).await
}

#[tauri::command]
pub async fn provider_execute(
    request: ExecuteRequest,
    state: State<'_, ProviderState>,
    studio: State<'_, StudioState>,
) -> Result<ExecutedResult, String> {
    byron_app::provider::provider_execute(request, &state, &studio).await
}

#[tauri::command]
pub fn provider_cancel(id: String, state: State<'_, ProviderState>) -> Result<bool, String> {
    byron_app::provider::provider_cancel(id, &state)
}

#[tauri::command]
pub fn provider_capture_result(
    capture: CaptureRequest,
    state: State<'_, ProviderState>,
    studio: State<'_, StudioState>,
) -> Result<ProjectSnapshot, String> {
    byron_app::provider::provider_capture_result(capture, &state, &studio)
}

#[tauri::command]
pub fn provider_accept_suggestion(
    accept: AcceptSuggestion,
    state: State<'_, ProviderState>,
    studio: State<'_, StudioState>,
) -> Result<ProjectSnapshot, String> {
    byron_app::provider::provider_accept_suggestion(accept, &state, &studio)
}
