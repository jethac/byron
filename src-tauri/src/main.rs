//! Byron - Tauri application entry point.

#![cfg_attr(
    all(not(debug_assertions), target_os = "windows"),
    windows_subsystem = "windows"
)]

use byron_lib::commands::StudioState;

fn main() {
    tauri::Builder::default()
        // Native multi-window docking: the shared stack owns session
        // ownership, panel transfer and its rollback.
        .plugin(tools_frontend_host_tauri::init())
        // Native folder pickers for create/open/fork.
        .plugin(tauri_plugin_dialog::init())
        .manage(StudioState::new())
        .invoke_handler(tauri::generate_handler![
            byron_lib::commands::create_series,
            byron_lib::commands::open_series,
            byron_lib::commands::get_snapshot,
            byron_lib::commands::close_series,
            byron_lib::commands::create_scene,
            byron_lib::commands::save_scene,
            byron_lib::commands::upsert_entity,
            byron_lib::commands::upsert_alias,
            byron_lib::commands::upsert_fact,
            byron_lib::commands::upsert_thread,
            byron_lib::commands::capture_note,
            byron_lib::commands::fork_series,
            byron_lib::commands::check_series,
            byron_lib::commands::upsert_plan,
            byron_lib::commands::upsert_phase,
            byron_lib::commands::mark_selection,
            byron_lib::commands::reject_proposal,
            byron_lib::commands::export_kit,
            byron_lib::commands::import_kit,
            byron_lib::commands::import_manuscript,
            byron_lib::commands::publish_markdown,
            byron_lib::commands::publish_html,
            byron_lib::commands::publish_docx,
            byron_lib::commands::diff_kits,
            byron_lib::commands::checkpoint_project,
            byron_lib::commands::checkpoint_log,
            byron_lib::commands::checkpoint_diff,
        ])
        .run(tauri::generate_context!())
        .expect("error while running tauri application");
}
