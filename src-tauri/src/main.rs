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
        .invoke_handler(byron_lib::invoke_handler())
        .run(tauri::generate_context!())
        .expect("error while running tauri application");
}
