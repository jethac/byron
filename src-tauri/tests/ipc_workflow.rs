//! Exercise the real invoke handlers and SQLite through JSON wire payloads.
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

#[test]
fn real_ipc_preserves_writing_canon_review_and_source_forks() {
    let dir = tempfile::tempdir().unwrap();
    let source = dir.path().join("reference.byron");
    let fork = dir.path().join("fix-it.byron");
    let app = mock_builder()
        .manage(StudioState::new())
        .invoke_handler(tauri::generate_handler![
            create_series,
            open_series,
            create_scene,
            save_scene,
            upsert_entity,
            upsert_fact,
            capture_note,
            mark_selection,
            reject_proposal,
            fork_series,
            check_series,
            close_series,
            get_snapshot
        ])
        .build(mock_context(noop_assets()))
        .unwrap();
    let view = tauri::WebviewWindowBuilder::new(&app, "main", Default::default())
        .build()
        .unwrap();
    assert!(invoke(
        &view,
        "create_series",
        json!({"path":source,"title":"Reference","kind":"source"})
    )
    .is_err());
    assert!(!source.exists());
    invoke(
        &view,
        "create_series",
        json!({"path":source,"title":"Reference","kind":"reference"}),
    )
    .unwrap();
    let snapshot = invoke(
        &view,
        "create_scene",
        json!({"title":"Scene","position":{"book":1,"chapter":1,"scene":1,"para":null}}),
    )
    .unwrap();
    assert_eq!(snapshot["scenes"][0]["status"], "drafting");
    let id = snapshot["scenes"][0]["id"].clone();
    let prose = "  🛩️ A promise.\n\n日本語。\n";
    invoke(&view, "save_scene", json!({"id":id,"text":prose})).unwrap();
    invoke(&view, "capture_note", json!({"body":"Private fix-it idea"})).unwrap();
    invoke(&view,"upsert_entity",json!({"entity":{"id":"pilot","kind":"character","canonical":"Pilot","notes":"Private research"}})).unwrap();
    let fact = json!({"id":"status","subject":"pilot","predicate":"status","object":{"literal":"missing"},
        "true_from":{"book":1,"chapter":0,"scene":0,"para":null},"true_until":null,
        "revealed_at":{"book":1,"chapter":0,"scene":0,"para":null},"known_by":[],
        "provenance":{"imported":{"source":"Mission transcript line 12"}},"confidence":"asserted","note":"Source citation","when":null});
    invoke(&view, "upsert_fact", json!({"fact":fact})).unwrap();
    invoke(&view,"mark_selection",json!({"selection":{"scene_id":id,"start":6,"end":15,"kind":"foreshadow","note":"Pay off later","thread":null,"fact":null,"proposal_id":null}})).unwrap();
    let edited = "  🛩️ A different promise.\n\n日本語。\n";
    let snapshot = invoke(&view, "save_scene", json!({"id":id,"text":edited})).unwrap();
    assert_eq!(snapshot["proposals"].as_array().unwrap().len(), 1);
    let snapshot = invoke(&view, "open_series", json!({"path":source})).unwrap();
    assert_eq!(snapshot["scenes"][0]["text"], edited);
    invoke(&view, "close_series", json!({})).unwrap();
    assert_eq!(
        invoke(&view, "get_snapshot", json!({})).unwrap_err(),
        json!("No project open")
    );
    invoke(&view, "close_series", json!({})).unwrap();
    let reopened = invoke(&view, "open_series", json!({"path":source})).unwrap();
    assert_eq!(reopened["scenes"][0]["text"], edited);
    assert_eq!(snapshot["notebook"][0]["body"], "Private fix-it idea");
    let snapshot = invoke(&view, "fork_series", json!({"path":fork,"title":"Fix-it"})).unwrap();
    assert_eq!(snapshot["project"]["kind"], "fix_it");
    assert_eq!(snapshot["facts"][0]["id"], "status");
    assert_eq!(
        snapshot["proposals"][0]["payload"]["marker"]["note"],
        "Pay off later"
    );
    let mut changed = fact;
    changed["object"] = json!({"literal":"rescued"});
    invoke(&view, "upsert_fact", json!({"fact":changed})).unwrap();
    invoke(&view, "check_series", json!({})).unwrap();
    let snapshot = invoke(&view, "open_series", json!({"path":source})).unwrap();
    assert_eq!(snapshot["facts"][0]["object"]["literal"], "missing");
    assert_eq!(snapshot["scenes"][0]["text"], edited);
}
