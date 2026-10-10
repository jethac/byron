//! Real IPC exercises for divergence comparison and decision recording
//! (issue #95). Runs the actual registered Tauri invoke handlers against
//! on-disk SQLite. The divergence command module is included via `#[path]`
//! behind a `commands` shim because `lib.rs`/`main.rs` registration is
//! coordinator-owned; the file compiles unchanged once the coordinator
//! registers it.

use byron_lib::commands::*;
use serde_json::{json, Value};
use tauri::{
    ipc::{CallbackFn, InvokeBody},
    test::{get_ipc_response, mock_builder, mock_context, noop_assets, MockRuntime, INVOKE_KEY},
    webview::InvokeRequest,
    WebviewWindow,
};

mod commands {
    pub use byron_lib::commands::*;
}
#[path = "../src/divergence_commands.rs"]
pub mod divergence_commands;

#[allow(unused_imports)]
use commands::*;
use divergence_commands::{compare_divergences, record_divergence_decision};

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

fn fact(id: &str, literal: &str) -> Value {
    json!({"id":id,"subject":"pilot","predicate":"status","object":{"literal":literal},
        "true_from":{"book":1,"chapter":1,"scene":0,"para":null},"true_until":null,
        "revealed_at":{"book":1,"chapter":1,"scene":0,"para":null},"known_by":[],
        "provenance":{"imported":{"source":"Reference transcript line 12"}},
        "confidence":"asserted","note":"","when":null})
}

#[test]
fn real_ipc_compares_fixit_against_reference_and_records_decisions() {
    let dir = tempfile::tempdir().unwrap();
    let reference = dir.path().join("reference.byron");
    let fork = dir.path().join("fixit.byron");
    let app = mock_builder()
        .manage(StudioState::new())
        .invoke_handler(tauri::generate_handler![
            create_series,
            create_scene,
            save_scene,
            upsert_entity,
            upsert_fact,
            fork_series,
            open_series,
            close_series,
            get_snapshot,
            compare_divergences,
            record_divergence_decision
        ])
        .build(mock_context(noop_assets()))
        .unwrap();
    let view = tauri::WebviewWindowBuilder::new(&app, "main", Default::default())
        .build()
        .unwrap();

    invoke(
        &view,
        "create_series",
        json!({"path":reference,"title":"Reference Canon","kind":"reference"}),
    )
    .unwrap();
    invoke(
        &view,
        "create_scene",
        json!({"title":"Briefing","position":{"book":1,"chapter":1,"scene":1,"para":null}}),
    )
    .unwrap();
    invoke(
        &view,
        "upsert_entity",
        json!({"entity":{"id":"pilot","kind":"character","canonical":"Pilot","notes":""}}),
    )
    .unwrap();
    invoke(
        &view,
        "upsert_fact",
        json!({"fact":fact("fact-status","missing")}),
    )
    .unwrap();
    invoke(
        &view,
        "upsert_fact",
        json!({"fact":fact("fact-ship","CFA-44")}),
    )
    .unwrap();

    // Fetch the real scene id through a snapshot, then save prose.
    let snapshot = invoke(&view, "get_snapshot", json!({})).unwrap();
    let scene_id = snapshot["scenes"][0]["id"].clone();
    invoke(
        &view,
        "save_scene",
        json!({"id":scene_id,"text":"The pilot is missing."}),
    )
    .unwrap();

    let snapshot = invoke(&view, "fork_series", json!({"path":fork,"title":"Fix-it"})).unwrap();
    assert_eq!(snapshot["project"]["kind"], "fix_it");
    let working_path = snapshot["project"]["path"].as_str().unwrap().to_string();

    // The fix-it changes the status fact intentionally.
    invoke(
        &view,
        "upsert_fact",
        json!({"fact":fact("fact-status","rescued")}),
    )
    .unwrap();

    // Compare through the real command layer.
    let report = invoke(&view, "compare_divergences", json!({})).unwrap();
    assert_eq!(report["working_path"], json!(working_path));
    assert_eq!(report["source_title"], json!("Reference Canon"));
    let rows = report["rows"].as_array().unwrap();
    let changed = rows
        .iter()
        .find(|r| r["fact_id"] == json!("fact-status"))
        .expect("changed row present")
        .clone();
    assert_eq!(changed["kind"], json!("changed"));
    assert_eq!(changed["source"]["object"]["literal"], json!("missing"));
    assert_eq!(changed["working"]["object"]["literal"], json!("rescued"));
    let unchanged = rows
        .iter()
        .find(|r| r["fact_id"] == json!("fact-ship"))
        .expect("unchanged row present")
        .clone();
    assert_eq!(unchanged["kind"], json!("unchanged"));
    assert!(changed["decision"].is_null());

    // Record a decision against the exact compared versions, naming the
    // canonical working path.
    let recorded = invoke(
        &view,
        "record_divergence_decision",
        json!({"decision":{
            "fact_id":"fact-status","status":"accepted",
            "reason":"Intentional rescue arc.",
            "source_version":changed["source_version"],
            "working_version":changed["working_version"],
            "working_path":working_path}}),
    )
    .unwrap();
    let decision = recorded["rows"]
        .as_array()
        .unwrap()
        .iter()
        .find(|r| r["fact_id"] == json!("fact-status"))
        .unwrap()["decision"]
        .clone();
    assert_eq!(decision["status"], json!("accepted"));
    assert_eq!(decision["reason"], json!("Intentional rescue arc."));
    assert_eq!(decision["stale"], json!(false));

    // A decision naming another project is rejected by the backend.
    let error = invoke(
        &view,
        "record_divergence_decision",
        json!({"decision":{
            "fact_id":"fact-ship","status":"accepted","reason":"why not",
            "source_version":unchanged["source_version"],
            "working_version":unchanged["working_version"],
            "working_path":reference}}),
    )
    .unwrap_err();
    assert!(
        error.as_str().unwrap().contains("open project"),
        "wrong-project rejection, got: {error}"
    );

    // Durability: close, reopen, compare again — the decision survives.
    invoke(&view, "close_series", json!({})).unwrap();
    invoke(&view, "open_series", json!({"path":fork})).unwrap();
    let report = invoke(&view, "compare_divergences", json!({})).unwrap();
    let decision = report["rows"]
        .as_array()
        .unwrap()
        .iter()
        .find(|r| r["fact_id"] == json!("fact-status"))
        .unwrap()["decision"]
        .clone();
    assert_eq!(decision["status"], json!("accepted"));
    assert_eq!(decision["reason"], json!("Intentional rescue arc."));
}

#[test]
fn real_ipc_rejects_stale_versions_and_missing_source_without_losing_work() {
    let dir = tempfile::tempdir().unwrap();
    let reference = dir.path().join("reference.byron");
    let fork = dir.path().join("fixit.byron");
    let app = mock_builder()
        .manage(StudioState::new())
        .invoke_handler(tauri::generate_handler![
            create_series,
            create_scene,
            save_scene,
            upsert_entity,
            upsert_fact,
            fork_series,
            open_series,
            close_series,
            get_snapshot,
            compare_divergences,
            record_divergence_decision
        ])
        .build(mock_context(noop_assets()))
        .unwrap();
    let view = tauri::WebviewWindowBuilder::new(&app, "main", Default::default())
        .build()
        .unwrap();

    invoke(
        &view,
        "create_series",
        json!({"path":reference,"title":"Reference Canon","kind":"reference"}),
    )
    .unwrap();
    invoke(
        &view,
        "create_scene",
        json!({"title":"Briefing","position":{"book":1,"chapter":1,"scene":1,"para":null}}),
    )
    .unwrap();
    invoke(
        &view,
        "upsert_entity",
        json!({"entity":{"id":"pilot","kind":"character","canonical":"Pilot","notes":""}}),
    )
    .unwrap();
    invoke(
        &view,
        "upsert_fact",
        json!({"fact":fact("fact-status","missing")}),
    )
    .unwrap();
    let snapshot = invoke(&view, "get_snapshot", json!({})).unwrap();
    let scene_id = snapshot["scenes"][0]["id"].clone();
    invoke(
        &view,
        "save_scene",
        json!({"id":scene_id,"text":"The pilot is missing."}),
    )
    .unwrap();
    let snapshot = invoke(&view, "fork_series", json!({"path":fork,"title":"Fix-it"})).unwrap();
    let working_path = snapshot["project"]["path"].as_str().unwrap().to_string();
    invoke(
        &view,
        "upsert_fact",
        json!({"fact":fact("fact-status","rescued")}),
    )
    .unwrap();

    let report = invoke(&view, "compare_divergences", json!({})).unwrap();
    let changed = report["rows"]
        .as_array()
        .unwrap()
        .iter()
        .find(|r| r["fact_id"] == json!("fact-status"))
        .unwrap()
        .clone();

    // Stale working versions: the working fact moves after the comparison.
    invoke(
        &view,
        "upsert_fact",
        json!({"fact":fact("fact-status","rescued at dawn")}),
    )
    .unwrap();
    let error = invoke(
        &view,
        "record_divergence_decision",
        json!({"decision":{
            "fact_id":"fact-status","status":"accepted","reason":"Intentional rescue arc.",
            "source_version":changed["source_version"],
            "working_version":changed["working_version"],
            "working_path":working_path}}),
    )
    .unwrap_err();
    assert!(
        error.as_str().unwrap().contains("changed since"),
        "stale rejection through real IPC, got: {error}"
    );

    // Missing/moved source: comparison errors actionably; working prose and
    // canon survive untouched.
    let moved = dir.path().join("reference-moved.byron");
    std::fs::rename(&reference, &moved).unwrap();
    let error = invoke(&view, "compare_divergences", json!({})).unwrap_err();
    assert!(
        error.as_str().unwrap().contains("missing or moved"),
        "missing-source rejection, got: {error}"
    );
    let snapshot = invoke(&view, "get_snapshot", json!({})).unwrap();
    assert_eq!(
        snapshot["scenes"][0]["text"],
        json!("The pilot is missing.")
    );
    assert_eq!(snapshot["project"]["kind"], json!("fix_it"));
    // Prose stays editable while the source is away.
    let saved = invoke(
        &view,
        "save_scene",
        json!({"id":scene_id,"text":"Rewritten while the source is away."}),
    )
    .unwrap();
    assert_eq!(
        saved["scenes"][0]["text"],
        json!("Rewritten while the source is away.")
    );
}
