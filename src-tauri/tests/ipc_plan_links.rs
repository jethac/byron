//! Real invoke-handler validation for plan and marker links (#100): JSON
//! payloads over the registered Tauri commands against on-disk SQLite.
//! Complements the service-level tests in byron-studio/tests/plan_links.rs.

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
            url: "tauri://localhost".parse().unwrap(),
            body: InvokeBody::Json(body),
            headers: Default::default(),
            invoke_key: INVOKE_KEY.into(),
        },
    )
    .map(|response| response.deserialize().unwrap())
}

fn plan_payload(threads: Value, fte: Value, ftp: Value) -> Value {
    json!({
        "id": "arc",
        "parent": null,
        "order": 0,
        "label": "Book One",
        "span": [
            {"book": 1, "chapter": 1, "scene": 1, "para": null},
            {"book": 1, "chapter": 1, "scene": 2, "para": null}
        ],
        "summary": "Outline",
        "synopsis": null,
        "synopsis_provenance": null,
        "threads": threads,
        "facts_to_establish": fte,
        "facts_to_plant": ftp,
        "status": "planned"
    })
}

#[test]
fn real_ipc_plan_links_validate_reopen_and_marker_links() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("story.byron");
    let app = mock_builder()
        .manage(StudioState::new())
        .invoke_handler(tauri::generate_handler![
            create_series,
            open_series,
            create_scene,
            save_scene,
            upsert_entity,
            upsert_fact,
            upsert_thread,
            upsert_plan,
            mark_selection,
            check_series,
            close_series,
            get_snapshot
        ])
        .build(mock_context(noop_assets()))
        .unwrap();
    let view = tauri::WebviewWindowBuilder::new(&app, "main", Default::default())
        .build()
        .unwrap();
    invoke(
        &view,
        "create_series",
        json!({"path": path, "title": "Story", "kind": "original"}),
    )
    .unwrap();
    let snap = invoke(
        &view,
        "create_scene",
        json!({"title": "Scene", "position": {"book": 1, "chapter": 1, "scene": 1, "para": null}}),
    )
    .unwrap();
    let scene = snap["scenes"][0]["id"].clone();
    invoke(
        &view,
        "save_scene",
        json!({"id": scene, "text": "First beat prose.\n\nSecond beat prose.\n\nThird beat."}),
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
        json!({"thread": {"id": "repair", "title": "Repair arc", "status": "open",
            "opened_at": {"book": 1, "chapter": 1, "scene": 1, "para": null}, "paid_at": null,
            "max_gap": null, "load_bearing": false, "entities": [], "notes": ""}}),
    )
    .unwrap();
    invoke(
        &view,
        "upsert_fact",
        json!({"fact": {"id": "status", "subject": "pilot", "predicate": "status",
            "object": {"literal": "grounded"},
            "true_from": {"book": 1, "chapter": 1, "scene": 1, "para": null}, "true_until": null,
            "revealed_at": {"book": 1, "chapter": 1, "scene": 1, "para": null}, "known_by": [],
            "provenance": "author", "confidence": "asserted", "note": "", "when": null}}),
    )
    .unwrap();

    // An unknown thread link is refused over IPC, exactly like unknown facts.
    let err = invoke(
        &view,
        "upsert_plan",
        json!({"plan": plan_payload(json!(["missing-thread"]), json!([]), json!([]))}),
    )
    .unwrap_err();
    assert_eq!(err, json!("Plan thread missing-thread does not exist"));
    assert_eq!(
        invoke(&view, "get_snapshot", json!({})).unwrap()["plans"]
            .as_array()
            .unwrap()
            .len(),
        0
    );

    // Valid links save and survive close/open through the real backend.
    invoke(
        &view,
        "upsert_plan",
        json!({"plan": plan_payload(json!(["repair"]), json!(["status"]), json!([]))}),
    )
    .unwrap();
    let snap = invoke(
        &view,
        "mark_selection",
        json!({"selection": {"scene_id": scene, "start": 0, "end": 5, "kind": "foreshadow",
            "note": "Pay this off", "thread": "repair", "fact": "status", "proposal_id": null}}),
    )
    .unwrap();
    assert_eq!(snap["markers"][0]["thread"], json!("repair"));
    assert_eq!(snap["markers"][0]["fact"], json!("status"));
    invoke(&view, "close_series", json!({})).unwrap();
    let snap = invoke(&view, "open_series", json!({"path": path})).unwrap();
    assert_eq!(snap["plans"][0]["threads"], json!(["repair"]));
    assert_eq!(snap["plans"][0]["facts_to_establish"], json!(["status"]));
    assert_eq!(snap["markers"][0]["thread"], json!("repair"));
    assert_eq!(snap["markers"][0]["fact"], json!("status"));

    // Reattachment with an explicit fact override keeps id/note/thread.
    invoke(
        &view,
        "upsert_fact",
        json!({"fact": {"id": "later", "subject": "pilot", "predicate": "status",
            "object": {"literal": "airborne"},
            "true_from": {"book": 1, "chapter": 1, "scene": 1, "para": null}, "true_until": null,
            "revealed_at": {"book": 1, "chapter": 1, "scene": 2, "para": null}, "known_by": [],
            "provenance": "author", "confidence": "asserted", "note": "", "when": null}}),
    )
    .unwrap();
    invoke(
        &view,
        "save_scene",
        json!({"id": scene, "text": "First beat rewritten.\n\nSecond beat prose.\n\nThird beat."}),
    )
    .unwrap();
    let snap = invoke(&view, "get_snapshot", json!({})).unwrap();
    let proposal = snap["proposals"][0]["id"].clone();
    // An edited marker lives inside its review proposal, not in markers.
    let marker_id = snap["proposals"][0]["payload"]["marker"]["id"].clone();
    let snap = invoke(
        &view,
        "mark_selection",
        json!({"selection": {"scene_id": scene, "start": 0, "end": 5, "kind": "foreshadow",
            "note": "", "thread": null, "fact": "later", "proposal_id": proposal}}),
    )
    .unwrap();
    assert_eq!(snap["markers"][0]["id"], marker_id);
    assert_eq!(snap["markers"][0]["note"], json!("Pay this off"));
    assert_eq!(snap["markers"][0]["thread"], json!("repair"));
    assert_eq!(snap["markers"][0]["fact"], json!("later"));
}

#[test]
fn real_ipc_reattachment_link_keep_replace_clear_and_legacy_default() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("story.byron");
    let app = mock_builder()
        .manage(StudioState::new())
        .invoke_handler(tauri::generate_handler![
            create_series,
            create_scene,
            save_scene,
            upsert_entity,
            upsert_fact,
            upsert_thread,
            mark_selection,
            get_snapshot
        ])
        .build(mock_context(noop_assets()))
        .unwrap();
    let view = tauri::WebviewWindowBuilder::new(&app, "main", Default::default())
        .build()
        .unwrap();
    invoke(
        &view,
        "create_series",
        json!({"path": path, "title": "Story", "kind": "original"}),
    )
    .unwrap();
    let snap = invoke(
        &view,
        "create_scene",
        json!({"title": "Scene", "position": {"book": 1, "chapter": 1, "scene": 1, "para": null}}),
    )
    .unwrap();
    let scene = snap["scenes"][0]["id"].clone();
    invoke(
        &view,
        "save_scene",
        json!({"id": scene, "text": "First beat prose.\n\nSecond beat prose.\n\nThird beat."}),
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
        json!({"thread": {"id": "repair", "title": "Repair arc", "status": "open",
            "opened_at": {"book": 1, "chapter": 1, "scene": 1, "para": null}, "paid_at": null,
            "max_gap": null, "load_bearing": false, "entities": [], "notes": ""}}),
    )
    .unwrap();
    invoke(
        &view,
        "upsert_fact",
        json!({"fact": {"id": "status", "subject": "pilot", "predicate": "status",
            "object": {"literal": "grounded"},
            "true_from": {"book": 1, "chapter": 1, "scene": 1, "para": null}, "true_until": null,
            "revealed_at": {"book": 1, "chapter": 1, "scene": 1, "para": null}, "known_by": [],
            "provenance": "author", "confidence": "asserted", "note": "", "when": null}}),
    )
    .unwrap();
    invoke(
        &view,
        "mark_selection",
        json!({"selection": {"scene_id": scene, "start": 0, "end": 5, "kind": "foreshadow",
            "note": "Linked note", "thread": "repair", "fact": "status", "proposal_id": null}}),
    )
    .unwrap();

    // Legacy wire payload: no clear fields at all — absent means keep.
    invoke(
        &view,
        "save_scene",
        json!({"id": scene, "text": "First beat rewritten.\n\nSecond beat prose.\n\nThird beat."}),
    )
    .unwrap();
    let snap = invoke(&view, "get_snapshot", json!({})).unwrap();
    let proposal = snap["proposals"][0]["id"].clone();
    let snap = invoke(
        &view,
        "mark_selection",
        json!({"selection": {"scene_id": scene, "start": 0, "end": 5, "kind": "foreshadow",
            "note": "", "thread": null, "fact": null, "proposal_id": proposal}}),
    )
    .unwrap();
    assert_eq!(snap["markers"][0]["thread"], json!("repair"));
    assert_eq!(snap["markers"][0]["fact"], json!("status"));

    // Explicit clear_thread removes only that link.
    invoke(
        &view,
        "save_scene",
        json!({"id": scene, "text": "First beat redrafted.\n\nSecond beat prose.\n\nThird beat."}),
    )
    .unwrap();
    let snap = invoke(&view, "get_snapshot", json!({})).unwrap();
    let proposal = snap["proposals"][0]["id"].clone();
    let snap = invoke(
        &view,
        "mark_selection",
        json!({"selection": {"scene_id": scene, "start": 0, "end": 5, "kind": "foreshadow",
            "note": "", "thread": null, "fact": null, "proposal_id": proposal,
            "clear_thread": true, "clear_fact": false}}),
    )
    .unwrap();
    assert_eq!(snap["markers"][0]["thread"], json!(null));
    assert_eq!(snap["markers"][0]["fact"], json!("status"));

    // Replace + clear on the same link is refused over the wire.
    invoke(
        &view,
        "save_scene",
        json!({"id": scene, "text": "First beat retouched.\n\nSecond beat prose.\n\nThird beat."}),
    )
    .unwrap();
    let snap = invoke(&view, "get_snapshot", json!({})).unwrap();
    let proposal = snap["proposals"][0]["id"].clone();
    let err = invoke(
        &view,
        "mark_selection",
        json!({"selection": {"scene_id": scene, "start": 0, "end": 5, "kind": "foreshadow",
            "note": "", "thread": "repair", "fact": null, "proposal_id": proposal,
            "clear_thread": true, "clear_fact": false}}),
    )
    .unwrap_err();
    assert_eq!(err, json!("Choose either a thread link or clearing it"));
    assert_eq!(
        invoke(&view, "get_snapshot", json!({})).unwrap()["proposals"]
            .as_array()
            .unwrap()
            .len(),
        1
    );
}
