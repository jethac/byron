//! Byron desktop shell library: thin Tauri commands over byron-studio and
//! the shared jethaForge window host. Domain logic belongs to the library
//! crates below the IPC layer, never here.

pub mod commands;

pub mod divergence_commands;
pub mod provider_commands;
pub mod recovery_commands;
pub mod translator_return_commands;

/// The production command registry, reused by native IPC workflow tests.
pub fn invoke_handler<R: tauri::Runtime>(
) -> impl Fn(tauri::ipc::Invoke<R>) -> bool + Send + Sync + 'static {
    tauri::generate_handler![
        crate::translator_return_commands::import_translator_notes,
        crate::translator_return_commands::list_translator_notes,
        crate::translator_return_commands::decide_translator_note,
        crate::commands::create_series,
        crate::commands::open_series,
        crate::commands::get_snapshot,
        crate::commands::close_series,
        crate::commands::create_scene,
        crate::commands::save_scene,
        crate::commands::upsert_entity,
        crate::commands::upsert_alias,
        crate::commands::upsert_fact,
        crate::commands::upsert_thread,
        crate::commands::capture_note,
        crate::commands::fork_series,
        crate::commands::check_series,
        crate::commands::upsert_plan,
        crate::commands::upsert_phase,
        crate::commands::mark_selection,
        crate::commands::reject_proposal,
        crate::commands::export_kit,
        crate::commands::import_kit,
        crate::commands::import_manuscript,
        crate::commands::publish_markdown,
        crate::commands::publish_html,
        crate::commands::publish_docx,
        crate::commands::diff_kits,
        crate::commands::checkpoint_project,
        crate::commands::checkpoint_log,
        crate::commands::checkpoint_diff,
        crate::divergence_commands::compare_divergences,
        crate::divergence_commands::record_divergence_decision,
        crate::provider_commands::provider_settings,
        crate::provider_commands::provider_save_config,
        crate::provider_commands::provider_remove_config,
        crate::provider_commands::provider_save_binding,
        crate::provider_commands::provider_remove_binding,
        crate::provider_commands::provider_set_key,
        crate::provider_commands::provider_key_status,
        crate::provider_commands::provider_delete_key,
        crate::provider_commands::provider_execute,
        crate::provider_commands::provider_cancel,
        crate::provider_commands::provider_capture_result,
        crate::provider_commands::provider_accept_suggestion,
        crate::recovery_commands::journal_record,
        crate::recovery_commands::journal_read,
        crate::recovery_commands::journal_list,
        crate::recovery_commands::journal_confirm,
        crate::recovery_commands::journal_discard,
        crate::recovery_commands::restore_checkpoint,
    ]
}
