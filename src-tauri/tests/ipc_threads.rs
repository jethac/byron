//! Issue #99: exercise the real production invoke handler and SQLite
//! through JSON wire payloads for the Ledger thread lifecycle — settle,
//! refuse malformed lifecycle requests, keep prior state, preserve
//! metadata across reopen, and reach continuity rules from UI-shaped
//! structured data.

use byron_lib::commands::*;
use serde_json::{json, Value};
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
            // The app origin a local webview reports: Windows serves it over http.
            url: if cfg!(windows) {
                "http://tauri.localhost"
            } else {
                "tauri://localhost"
            }
            .parse()
            .unwrap(),
            body: InvokeBody::Json(body),
            headers: Default::default(),
            invoke_key: INVOKE_KEY.into(),
        },
    )
    .map(|response| response.deserialize().unwrap())
}

/// The production registry exactly as the desktop registers it.
fn app() -> tauri::App<MockRuntime> {
    mock_builder()
        .manage(StudioState::new())
        .invoke_handler(byron_lib::invoke_handler())
        .build(mock_context(noop_assets()))
        .unwrap()
}

fn open_thread(id: &str, title: &str, chapter: u32) -> Value {
    json!({
        "id": id,
        "title": title,
        "status": "open",
        "opened_at": {"book": 1, "chapter": chapter, "scene": 0, "para": null},
        "paid_at": null,
        "max_gap": 1,
        "load_bearing": true,
        "entities": ["pilot"],
        "notes": "Author-only note"
    })
}

#[test]
fn real_ipc_settles_a_thread_and_reaches_continuity_rules() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("story.byron");
    let app = app();
    let view = tauri::WebviewWindowBuilder::new(&app, "main", Default::default())
        .build()
        .unwrap();
    invoke(
        &view,
        "create_series",
        json!({"path": path, "title": "Story", "kind": "original"}),
    )
    .unwrap();
    invoke(
        &view,
        "upsert_entity",
        json!({"entity": {"id": "pilot", "kind": "character", "canonical": "Pilot", "notes": ""}}),
    )
    .unwrap();
    let snapshot = invoke(
        &view,
        "create_scene",
        json!({"title": "Quiet", "position": {"book": 1, "chapter": 3, "scene": 1, "para": null}}),
    )
    .unwrap();
    let scene_id = snapshot["scenes"][0]["id"].clone();
    invoke(
        &view,
        "save_scene",
        json!({"id": scene_id, "text": "Nothing about the promise."}),
    )
    .unwrap();
    invoke(
        &view,
        "upsert_thread",
        json!({"thread": open_thread("T-arc", "The promise", 1)}),
    )
    .unwrap();

    // Continuity runs on UI-created structured data before settlement.
    let checked = invoke(&view, "check_series", json!({})).unwrap();
    let rules: Vec<&str> = checked["findings"]
        .as_array()
        .unwrap()
        .iter()
        .map(|f| f["rule"].as_str().unwrap())
        .collect();
    assert!(
        rules.contains(&"dropped_thread") || rules.contains(&"overdue_payoff"),
        "expected a thread continuity finding, got {rules:?}"
    );

    let mut settled = open_thread("T-arc", "The promise", 1);
    settled["status"] = json!("paid");
    settled["paid_at"] = json!({"book": 1, "chapter": 3, "scene": 1, "para": null});
    let snapshot = invoke(&view, "upsert_thread", json!({"thread": settled})).unwrap();
    assert_eq!(snapshot["threads"][0]["status"], "paid");
    assert_eq!(snapshot["threads"][0]["paid_at"]["chapter"], 3);
    assert_eq!(snapshot["threads"][0]["notes"], "Author-only note");

    let checked = invoke(&view, "check_series", json!({})).unwrap();
    let rules: Vec<&str> = checked["findings"]
        .as_array()
        .unwrap()
        .iter()
        .map(|f| f["rule"].as_str().unwrap())
        .collect();
    assert!(
        !rules.contains(&"dropped_thread"),
        "settled thread still flagged: {rules:?}"
    );
    assert!(
        !rules.contains(&"overdue_payoff"),
        "paid thread still owes payoff: {rules:?}"
    );

    // Settlement survives close and reopen with the same identity.
    invoke(&view, "close_series", json!({})).unwrap();
    let reopened = invoke(&view, "open_series", json!({"path": path})).unwrap();
    assert_eq!(reopened["threads"][0]["id"], "T-arc");
    assert_eq!(reopened["threads"][0]["status"], "paid");
    assert_eq!(reopened["threads"][0]["paid_at"]["chapter"], 3);
    assert_eq!(reopened["threads"][0]["max_gap"], 1);
    assert_eq!(reopened["threads"][0]["notes"], "Author-only note");
    assert_eq!(reopened["threads"][0]["entities"][0], "pilot");
}

#[test]
fn real_ipc_refuses_malformed_lifecycle_requests_and_keeps_prior_state() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("story.byron");
    let app = app();
    let view = tauri::WebviewWindowBuilder::new(&app, "main", Default::default())
        .build()
        .unwrap();
    invoke(
        &view,
        "create_series",
        json!({"path": path, "title": "Story", "kind": "original"}),
    )
    .unwrap();
    invoke(
        &view,
        "upsert_entity",
        json!({"entity": {"id": "pilot", "kind": "character", "canonical": "Pilot", "notes": ""}}),
    )
    .unwrap();
    invoke(
        &view,
        "upsert_thread",
        json!({"thread": open_thread("T-1", "The letter", 2)}),
    )
    .unwrap();

    // Payoff before the opening is refused.
    let mut early = open_thread("T-1", "The letter", 2);
    early["status"] = json!("paid");
    early["paid_at"] = json!({"book": 1, "chapter": 1, "scene": 0, "para": null});
    let error = invoke(&view, "upsert_thread", json!({"thread": early})).unwrap_err();
    let message = error.as_str().unwrap();
    assert!(
        message.contains("payoff") || message.to_lowercase().contains("paid"),
        "unexpected refusal reason: {message}"
    );

    // A paragraph-bearing payoff position is refused.
    let mut para = open_thread("T-1", "The letter", 2);
    para["status"] = json!("paid");
    para["paid_at"] = json!({"book": 1, "chapter": 3, "scene": 0, "para": 2});
    let error = invoke(&view, "upsert_thread", json!({"thread": para})).unwrap_err();
    assert!(
        error.as_str().unwrap().to_lowercase().contains("paragraph"),
        "unexpected refusal reason: {error}"
    );

    // Bunnies never gain a position.
    let mut bunny = open_thread("T-b", "Weather omen", 2);
    bunny["status"] = json!("bunny");
    bunny["opened_at"] = Value::Null;
    bunny["paid_at"] = json!({"book": 1, "chapter": 3, "scene": 0, "para": null});
    assert!(invoke(&view, "upsert_thread", json!({"thread": bunny})).is_err());

    // Every refusal left the originally saved thread untouched.
    let snapshot = invoke(&view, "get_snapshot", json!({})).unwrap();
    assert_eq!(snapshot["threads"].as_array().unwrap().len(), 1);
    assert_eq!(snapshot["threads"][0]["id"], "T-1");
    assert_eq!(snapshot["threads"][0]["status"], "open");
    assert_eq!(snapshot["threads"][0]["paid_at"], Value::Null);
}

#[test]
fn real_ipc_promotes_a_bunny_with_an_explicit_position() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("story.byron");
    let app = app();
    let view = tauri::WebviewWindowBuilder::new(&app, "main", Default::default())
        .build()
        .unwrap();
    invoke(
        &view,
        "create_series",
        json!({"path": path, "title": "Story", "kind": "original"}),
    )
    .unwrap();
    let mut bunny = open_thread("T-b", "Harbour lights", 2);
    bunny["status"] = json!("bunny");
    bunny["opened_at"] = Value::Null;
    bunny["max_gap"] = Value::Null;
    bunny["load_bearing"] = json!(false);
    bunny["entities"] = json!([]);
    invoke(&view, "upsert_thread", json!({"thread": bunny})).unwrap();

    let promoted = json!({
        "id": "T-b",
        "title": "Harbour lights",
        "status": "open",
        "opened_at": {"book": 2, "chapter": 7, "scene": 1, "para": null},
        "paid_at": null,
        "max_gap": null,
        "load_bearing": false,
        "entities": [],
        "notes": ""
    });
    let snapshot = invoke(&view, "upsert_thread", json!({"thread": promoted})).unwrap();
    assert_eq!(snapshot["threads"][0]["status"], "open");
    assert_eq!(snapshot["threads"][0]["opened_at"]["book"], 2);
    assert_eq!(snapshot["threads"][0]["opened_at"]["chapter"], 7);
    assert_eq!(snapshot["threads"][0]["opened_at"]["scene"], 1);
}
