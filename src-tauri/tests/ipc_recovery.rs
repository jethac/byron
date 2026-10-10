//! Recovery IPC tests (#94): the draft journal and checkpoint restore
//! commands over REAL registered Tauri invoke handlers, with on-disk state.

use byron_lib::commands::*;
use byron_lib::recovery_commands::*;
use serde_json::{json, Value};
use std::path::Path;
use std::sync::OnceLock;
use tauri::{
    ipc::{CallbackFn, InvokeBody},
    test::{get_ipc_response, mock_builder, mock_context, noop_assets, MockRuntime, INVOKE_KEY},
    webview::InvokeRequest,
    WebviewWindow,
};

fn invoke(view: &WebviewWindow<MockRuntime>, command: &str, body: Value) -> Result<Value, Value> {
    get_ipc_response(
        view,
        InvokeRequest {
            cmd: command.into(),
            callback: CallbackFn(0),
            error: CallbackFn(1),
            url: "tauri://localhost".parse().unwrap(),
            body: InvokeBody::Json(body),
            headers: Default::default(),
            invoke_key: INVOKE_KEY.into(),
        },
    )
    .map(|response| response.deserialize().unwrap())
}

/// One journal root per test binary; project keys are unique temp paths, so
/// tests stay isolated without racing process-global environment.
fn journal_root() -> &'static std::path::Path {
    static ROOT: OnceLock<std::path::PathBuf> = OnceLock::new();
    ROOT.get_or_init(|| {
        let dir = tempfile::tempdir().expect("journal root tempdir");
        let path = dir.path().to_path_buf();
        std::mem::forget(dir); // keep the root alive for the whole test run
        path
    })
}

fn app() -> tauri::App<MockRuntime> {
    mock_builder()
        .manage(StudioState::new())
        .manage(DraftJournalState::open(journal_root().to_path_buf()))
        .invoke_handler(tauri::generate_handler![
            create_series,
            open_series,
            create_scene,
            save_scene,
            get_snapshot,
            close_series,
            checkpoint_project,
            journal_record,
            journal_read,
            journal_list,
            journal_confirm,
            journal_discard,
            restore_checkpoint,
        ])
        .build(mock_context(noop_assets()))
        .unwrap()
}

fn window(app: &tauri::App<MockRuntime>) -> WebviewWindow<MockRuntime> {
    tauri::WebviewWindowBuilder::new(app, "main", Default::default())
        .build()
        .unwrap()
}

/// Seeds a project through real IPC and records one checkpoint; returns
/// (canonical project path, scene id, first checkpoint id).
fn seed_project(view: &WebviewWindow<MockRuntime>, root: &Path) -> (String, String, String) {
    let path = root.join("series.byron");
    let snapshot = invoke(
        view,
        "create_series",
        json!({ "path": path.to_string_lossy(), "title": "Recovery Story", "kind": "original" }),
    )
    .expect("create_series must succeed");
    let project_path = snapshot["project"]["path"].as_str().unwrap().to_string();

    let scene_snapshot = invoke(
        view,
        "create_scene",
        json!({ "title": "Opening", "position": { "book": 1, "chapter": 1, "scene": 1 } }),
    )
    .unwrap();
    let scene_id = scene_snapshot["scenes"][0]["id"]
        .as_str()
        .unwrap()
        .to_string();

    invoke(
        view,
        "save_scene",
        json!({ "id": scene_id, "text": "first prose 東京\r\n  exact  \n" }),
    )
    .unwrap();
    let first = invoke(
        view,
        "checkpoint_project",
        json!({ "message": "first checkpoint" }),
    )
    .expect("first checkpoint must succeed");
    let first_id = first["id"].as_str().unwrap().to_string();

    invoke(
        view,
        "save_scene",
        json!({ "id": scene_id, "text": "second prose 東京" }),
    )
    .unwrap();
    let _second = invoke(
        view,
        "checkpoint_project",
        json!({ "message": "second checkpoint" }),
    )
    .expect("second checkpoint must succeed");

    (project_path, scene_id, first_id)
}

#[test]
fn journal_round_trip_confirm_and_isolation_over_ipc() {
    let app = app();
    let view = window(&app);
    let root = tempfile::tempdir().unwrap();
    let project_a = root.path().join("a.byron");
    let project_b = root.path().join("b.byron");
    let pa = project_a.to_string_lossy().to_string();
    let pb = project_b.to_string_lossy().to_string();

    // Record: exact empty/Unicode/whitespace text survives the IPC boundary.
    let written = invoke(
        &view,
        "journal_record",
        json!({ "project_path": pa, "scene_id": "scene1", "draft": "東京 draft \t\r\n", "base_text": "saved base", "expected_generation": 0 }),
    )
    .expect("journal_record must succeed");
    assert_eq!(written["generation"], 1);
    let emptied = invoke(
        &view,
        "journal_record",
        json!({ "project_path": pa, "scene_id": "scene2", "draft": "", "base_text": "old text", "expected_generation": 0 }),
    )
    .expect("empty drafts are journaled too");
    assert_eq!(emptied["generation"], 1);

    let record = invoke(
        &view,
        "journal_read",
        json!({ "project_path": pa, "scene_id": "scene1" }),
    )
    .expect("journal_read must succeed");
    assert!(!record.is_null(), "entry exists");
    assert_eq!(record["draft"], "東京 draft \t\r\n");
    assert_eq!(record["base_text"], "saved base");
    assert_eq!(record["scene_id"], "scene1");
    assert_eq!(record["generation"], 1);

    // A stale out-of-order record is refused over IPC and the newer entry
    // survives untouched.
    let error = invoke(
        &view,
        "journal_record",
        json!({ "project_path": pa, "scene_id": "scene1", "draft": "stale", "base_text": "saved base", "expected_generation": 0 }),
    )
    .expect_err("stale record must be refused");
    assert!(error.as_str().unwrap().contains("conflict"), "{error}");
    assert_eq!(
        invoke(
            &view,
            "journal_read",
            json!({ "project_path": pa, "scene_id": "scene1" })
        )
        .unwrap()["generation"],
        1
    );

    // Confirm with a different saved text keeps the journal (newer typing
    // during an in-flight save stays journaled).
    let cleared = invoke(
        &view,
        "journal_confirm",
        json!({ "project_path": pa, "scene_id": "scene1", "saved_text": "saved base", "expected_generation": 1 }),
    )
    .unwrap();
    assert_eq!(cleared, Value::Bool(false));
    assert!(!invoke(
        &view,
        "journal_read",
        json!({ "project_path": pa, "scene_id": "scene1" })
    )
    .unwrap()
    .is_null());

    // Confirm with the exact confirmed version and generation clears
    // exactly that entry.
    let cleared = invoke(
        &view,
        "journal_confirm",
        json!({ "project_path": pa, "scene_id": "scene1", "saved_text": "東京 draft \t\r\n", "expected_generation": 1 }),
    )
    .unwrap();
    assert_eq!(cleared, Value::Bool(true));
    assert!(invoke(
        &view,
        "journal_read",
        json!({ "project_path": pa, "scene_id": "scene1" })
    )
    .unwrap()
    .is_null());

    // Project isolation: lists only their own entries.
    let list_a = invoke(&view, "journal_list", json!({ "project_path": pa })).unwrap();
    let ids: Vec<&str> = list_a
        .as_array()
        .unwrap()
        .iter()
        .map(|s| s["scene_id"].as_str().unwrap())
        .collect();
    assert_eq!(ids, vec!["scene2"]);
    let list_b = invoke(&view, "journal_list", json!({ "project_path": pb })).unwrap();
    assert!(list_b.as_array().unwrap().is_empty());

    // Explicit discard of the exact generation removes only the selected
    // entry; a delayed discard aimed at a replaced generation is refused.
    let replaced = invoke(
        &view,
        "journal_record",
        json!({ "project_path": pa, "scene_id": "scene2", "draft": "replaced draft", "base_text": "old text", "expected_generation": 1 }),
    )
    .unwrap();
    assert_eq!(replaced["generation"], 2);
    let removed = invoke(
        &view,
        "journal_discard",
        json!({ "project_path": pa, "scene_id": "scene2", "expected_generation": 1 }),
    )
    .unwrap();
    assert_eq!(
        removed,
        Value::Bool(false),
        "delayed discard of a replaced entry"
    );
    assert!(!invoke(
        &view,
        "journal_read",
        json!({ "project_path": pa, "scene_id": "scene2" })
    )
    .unwrap()
    .is_null());
    let removed = invoke(
        &view,
        "journal_discard",
        json!({ "project_path": pa, "scene_id": "scene2", "expected_generation": 2 }),
    )
    .unwrap();
    assert_eq!(removed, Value::Bool(true));
    assert!(invoke(
        &view,
        "journal_read",
        json!({ "project_path": pa, "scene_id": "scene2" })
    )
    .unwrap()
    .is_null());
    assert!(invoke(&view, "journal_list", json!({ "project_path": pa }))
        .unwrap()
        .as_array()
        .unwrap()
        .is_empty());
}

#[test]
fn restore_replaces_state_with_exact_earlier_copy() {
    let app = app();
    let view = window(&app);
    let root = tempfile::tempdir().unwrap();
    let (project_path, _scene_id, first_id) = seed_project(&view, root.path());

    let destination = root.path().join("restored.byron");
    let restored = invoke(
        &view,
        "restore_checkpoint",
        json!({
            "project_path": project_path,
            "commit_id": first_id,
            "destination": destination.to_string_lossy(),
        }),
    )
    .expect("restore must succeed");
    assert_eq!(
        restored["scenes"][0]["text"], "first prose 東京\r\n  exact  \n",
        "restored copy carries the exact earlier prose"
    );
    assert_eq!(
        restored["project"]["path"].as_str().unwrap(),
        destination.canonicalize().unwrap().to_string_lossy(),
        "restored copy has its own canonical path"
    );

    // The live backend context is now the restored copy.
    let snapshot = invoke(&view, "get_snapshot", json!({})).unwrap();
    assert_eq!(
        snapshot["project"]["path"].as_str().unwrap(),
        restored["project"]["path"].as_str().unwrap()
    );

    // The original project is unchanged and still opens with the second
    // state.
    let original = invoke(&view, "open_series", json!({ "path": project_path })).unwrap();
    assert_eq!(original["scenes"][0]["text"], "second prose 東京");
}

#[test]
fn restore_guards_project_identity_and_occupied_destinations() {
    let app = app();
    let view = window(&app);
    let root = tempfile::tempdir().unwrap();
    let (project_path, _scene_id, first_id) = seed_project(&view, root.path());

    // A stale invocation whose project path no longer matches the open
    // project is refused and keeps the current project and its state.
    let other = root.path().join("other.byron");
    let error = invoke(
        &view,
        "restore_checkpoint",
        json!({
            "project_path": other.to_string_lossy(),
            "commit_id": first_id,
            "destination": root.path().join("never.byron").to_string_lossy(),
        }),
    )
    .expect_err("stale project path must be refused");
    let snapshot = invoke(&view, "get_snapshot", json!({})).unwrap();
    assert_eq!(
        snapshot["project"]["path"].as_str().unwrap(),
        project_path,
        "state unchanged after refusal"
    );
    assert!(
        !root.path().join("never.byron").exists(),
        "no destination touched"
    );
    let _ = error;

    // Occupied destination: refused, state unchanged.
    let occupied = root.path().join("occupied.byron");
    std::fs::create_dir_all(&occupied).unwrap();
    std::fs::write(occupied.join("author-file.txt"), "precious").unwrap();
    invoke(
        &view,
        "restore_checkpoint",
        json!({
            "project_path": project_path,
            "commit_id": first_id,
            "destination": occupied.to_string_lossy(),
        }),
    )
    .expect_err("occupied destination must be refused");
    assert_eq!(
        std::fs::read(occupied.join("author-file.txt")).unwrap(),
        b"precious",
        "occupied destination untouched"
    );
    let snapshot = invoke(&view, "get_snapshot", json!({})).unwrap();
    assert_eq!(snapshot["project"]["path"].as_str().unwrap(), project_path);

    // A corrupt/unknown commit id is refused with the state intact.
    invoke(
        &view,
        "restore_checkpoint",
        json!({
            "project_path": project_path,
            "commit_id": "0123456789abcdef0123456789abcdef01234567",
            "destination": root.path().join("never2.byron").to_string_lossy(),
        }),
    )
    .expect_err("unknown commit must be refused");
    assert!(!root.path().join("never2.byron").exists());
    let snapshot = invoke(&view, "get_snapshot", json!({})).unwrap();
    assert_eq!(snapshot["project"]["path"].as_str().unwrap(), project_path);
}

#[test]
fn restore_requires_an_open_project() {
    let app = app();
    let view = window(&app);
    let root = tempfile::tempdir().unwrap();
    let (project_path, _scene_id, first_id) = seed_project(&view, root.path());
    invoke(&view, "close_series", json!({})).unwrap();

    let error = invoke(
        &view,
        "restore_checkpoint",
        json!({
            "project_path": project_path,
            "commit_id": first_id,
            "destination": root.path().join("never3.byron").to_string_lossy(),
        }),
    )
    .expect_err("restore without an open project must be refused");
    assert!(
        error.as_str().unwrap().contains("No project open"),
        "unexpected error: {error}"
    );
}
