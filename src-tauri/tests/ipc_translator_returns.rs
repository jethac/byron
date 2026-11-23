//! Real invoke handlers for translator-return notes (#98): import, typed
//! read/list with derived target status, and explicit decisions — all bound
//! to the open project by canonical path under the actual StudioState mutex.
//! Wire shapes here are the contract the frontend codes against.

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

fn app() -> tauri::App<MockRuntime> {
    mock_builder()
        .manage(StudioState::new())
        .invoke_handler(byron_lib::invoke_handler())
        .build(mock_context(noop_assets()))
        .unwrap()
}

/// A project with one written scene and one fact; returns (project path,
/// scene id, fact id).
fn seed(view: &WebviewWindow<MockRuntime>, path: &std::path::Path) -> (String, String, String) {
    invoke(
        view,
        "create_series",
        json!({"path": path, "title": "Translator Returns", "kind": "original"}),
    )
    .unwrap();
    let snapshot = invoke(
        view,
        "create_scene",
        json!({"title": "Opening", "position": {"book": 1, "chapter": 1, "scene": 1, "para": null}}),
    )
    .unwrap();
    let scene = snapshot["scenes"][0]["id"].as_str().unwrap().to_string();
    invoke(
        view,
        "save_scene",
        json!({"id": scene, "text": "First paragraph.\n\nSecond paragraph."}),
    )
    .unwrap();
    invoke(
        view,
        "upsert_entity",
        json!({"entity": {"id": "pilot", "kind": "character", "canonical": "Pilot", "notes": "Private"}}),
    )
    .unwrap();
    invoke(
        view,
        "upsert_fact",
        json!({"fact": {"id": "fact-status", "subject": "pilot", "predicate": "status",
            "object": {"literal": "missing"},
            "true_from": {"book": 1, "chapter": 0, "scene": 0, "para": null}, "true_until": null,
            "revealed_at": {"book": 1, "chapter": 1, "scene": 1, "para": null}, "known_by": [],
            "provenance": "author", "confidence": "asserted", "note": "author only", "when": null}}),
    )
    .unwrap();
    (path.display().to_string(), scene, "fact-status".to_string())
}

fn note_row(id: &str, target_kind: &str, target_id: &str, note: &str, extra: &str) -> String {
    let comma = if extra.is_empty() { "" } else { "," };
    format!(
        r#"{{"v":1,"id":"{id}","target":{{"kind":"{target_kind}","id":"{target_id}"}},"note":{}{comma}{extra}}}"#,
        serde_json::to_string(note).unwrap()
    )
}

#[test]
fn import_list_and_decide_roundtrip_through_real_handlers() {
    let dir = tempfile::tempdir().unwrap();
    let project = dir.path().canonicalize().unwrap().join("series.byron");
    let application = app();
    let view = tauri::WebviewWindowBuilder::new(&application, "main", Default::default())
        .build()
        .unwrap();
    let (path, _scene, fact) = seed(&view, &project);

    // A translator kit exists; the return file targets its fact by id with
    // the canonical fingerprint evidence (computed by the studio service).
    let fact_full = byron_studio::StudioProject::open(&project)
        .unwrap()
        .store()
        .fact(
            &byron_studio::FactId::from_string(&fact),
            &byron_studio::Scope::Author,
        )
        .unwrap()
        .unwrap();
    let fingerprint = byron_studio::translator_returns::fact_fingerprint(&fact_full);
    let returns = dir.path().join("translator-returns.jsonl");
    std::fs::write(
        &returns,
        format!(
            "{}\n{}\n",
            note_row(
                "tn-1",
                "fact",
                &fact,
                "Change 'missing' to 'adrift'.",
                &format!(
                    r#""expect":{{"fact_fingerprint":{}}}"#,
                    serde_json::to_string(&fingerprint).unwrap()
                )
            ),
            note_row(
                "tn-2",
                "chunk",
                "chunk-gone",
                "This chunk was edited away.",
                ""
            )
        ),
    )
    .unwrap();

    // ---- import through the real handler, bound to the open project ----
    let result = invoke(
        &view,
        "import_translator_notes",
        json!({"path": returns, "project_path": path}),
    )
    .unwrap();
    assert_eq!(result["report"]["total"], 2);
    assert_eq!(result["report"]["imported"], 2);
    assert_eq!(result["report"]["duplicates"], 0);
    assert_eq!(result["snapshot"]["project"]["path"], json!(path));

    // The notes are pending proposals in the snapshot's queue lane.
    let pending = result["snapshot"]["proposals"].as_array().unwrap();
    assert_eq!(pending.len(), 2);
    assert!(pending.iter().all(|p| p["kind"] == "translator_note"));

    // ---- typed list with derived status ----
    let listed = invoke(
        &view,
        "list_translator_notes",
        json!({"project_path": path}),
    )
    .unwrap();
    let views = listed.as_array().unwrap();
    assert_eq!(views.len(), 2);
    let by_id: std::collections::HashMap<&str, &Value> = views
        .iter()
        .map(|v| (v["proposal_id"].as_str().unwrap(), v))
        .collect();
    assert_eq!(by_id["translator_note:tn-1"]["decision"], Value::Null);
    assert_eq!(by_id["translator_note:tn-1"]["target_status"], "verified");
    assert_eq!(by_id["translator_note:tn-2"]["target_status"], "missing");
    assert_eq!(
        by_id["translator_note:tn-1"]["record"]["note"],
        "Change 'missing' to 'adrift'."
    );

    // ---- explicit resolve; the decision is recorded and pending empties ----
    let snapshot = invoke(
        &view,
        "decide_translator_note",
        json!({"id": "translator_note:tn-1", "decision": "resolve", "project_path": path}),
    )
    .unwrap();
    assert_eq!(snapshot["proposals"].as_array().unwrap().len(), 1);
    let listed = invoke(
        &view,
        "list_translator_notes",
        json!({"project_path": path}),
    )
    .unwrap();
    let by_id: std::collections::HashMap<&str, &Value> = listed
        .as_array()
        .unwrap()
        .iter()
        .map(|v| (v["proposal_id"].as_str().unwrap(), v))
        .collect();
    assert_eq!(by_id["translator_note:tn-1"]["decision"], "accepted");
    assert_eq!(by_id["translator_note:tn-2"]["decision"], Value::Null);

    // Deciding the same note again is refused through the real handler.
    let error = invoke(
        &view,
        "decide_translator_note",
        json!({"id": "translator_note:tn-1", "decision": "reject", "project_path": path}),
    )
    .unwrap_err();
    assert!(
        error.as_str().unwrap().contains("not pending"),
        "got {error}"
    );
}

#[test]
fn import_rejects_a_wrong_project_binding_without_touching_anything() {
    let dir = tempfile::tempdir().unwrap();
    let project_a = dir.path().canonicalize().unwrap().join("a.byron");
    let project_b = dir.path().canonicalize().unwrap().join("b.byron");
    let application = app();
    let view = tauri::WebviewWindowBuilder::new(&application, "main", Default::default())
        .build()
        .unwrap();
    let (path_a, _scene, fact) = seed(&view, &project_a);
    // A second, existing project the stale client might claim. Reopening A
    // keeps A open while B exists on disk.
    invoke(
        &view,
        "create_series",
        json!({"path": project_b, "title": "Other Series", "kind": "original"}),
    )
    .unwrap();
    invoke(&view, "open_series", json!({"path": project_a})).unwrap();

    let returns = dir.path().join("returns.jsonl");
    std::fs::write(
        &returns,
        note_row(
            "tn-1",
            "fact",
            &fact,
            "Must land in the right project only.",
            "",
        ),
    )
    .unwrap();

    // The stale client claims project B while A is open: refused, nothing
    // imported into either project.
    let error = invoke(
        &view,
        "import_translator_notes",
        json!({"path": returns, "project_path": project_b}),
    )
    .unwrap_err();
    assert!(
        error.as_str().unwrap().contains("project binding mismatch"),
        "got {error}"
    );
    let listed = invoke(
        &view,
        "list_translator_notes",
        json!({"project_path": path_a}),
    )
    .unwrap();
    assert_eq!(listed.as_array().unwrap().len(), 0);

    // A project path that does not exist at all is also refused.
    let error = invoke(
        &view,
        "import_translator_notes",
        json!({"path": returns, "project_path": dir.path().join("ghost.byron")}),
    )
    .unwrap_err();
    assert!(
        error.as_str().unwrap().contains("project binding mismatch"),
        "got {error}"
    );

    // The correct binding imports exactly once.
    let result = invoke(
        &view,
        "import_translator_notes",
        json!({"path": returns, "project_path": path_a}),
    )
    .unwrap();
    assert_eq!(result["report"]["imported"], 1);
}

#[test]
fn decisions_reject_a_wrong_project_binding_through_the_real_handler() {
    let dir = tempfile::tempdir().unwrap();
    let project_a = dir.path().canonicalize().unwrap().join("a.byron");
    let project_b = dir.path().canonicalize().unwrap().join("b.byron");
    let application = app();
    let view = tauri::WebviewWindowBuilder::new(&application, "main", Default::default())
        .build()
        .unwrap();
    let (path_a, _scene, fact) = seed(&view, &project_a);
    invoke(
        &view,
        "create_series",
        json!({"path": project_b, "title": "Fork Target", "kind": "fix_it"}),
    )
    .unwrap();
    invoke(&view, "open_series", json!({"path": project_a})).unwrap();

    let returns = dir.path().join("returns.jsonl");
    std::fs::write(
        &returns,
        note_row(
            "tn-1",
            "fact",
            &fact,
            "Stale actions never resolve a fork copy.",
            "",
        ),
    )
    .unwrap();
    invoke(
        &view,
        "import_translator_notes",
        json!({"path": returns, "project_path": path_a}),
    )
    .unwrap();

    // A UI action captured while A was open but replayed against B (forks
    // share stable ids) is refused under the lock; A's note stays pending.
    let error = invoke(
        &view,
        "decide_translator_note",
        json!({"id": "translator_note:tn-1", "decision": "resolve", "project_path": project_b}),
    )
    .unwrap_err();
    assert!(
        error.as_str().unwrap().contains("project binding mismatch"),
        "got {error}"
    );
    let listed = invoke(
        &view,
        "list_translator_notes",
        json!({"project_path": path_a}),
    )
    .unwrap();
    assert_eq!(listed[0]["decision"], Value::Null, "still pending in A");

    // The correctly bound decision still works afterwards.
    invoke(
        &view,
        "decide_translator_note",
        json!({"id": "translator_note:tn-1", "decision": "resolve", "project_path": path_a}),
    )
    .unwrap();
    let listed = invoke(
        &view,
        "list_translator_notes",
        json!({"project_path": path_a}),
    )
    .unwrap();
    assert_eq!(listed[0]["decision"], "accepted");
}

#[test]
fn translator_commands_require_an_open_project() {
    let dir = tempfile::tempdir().unwrap();
    let application = app();
    let view = tauri::WebviewWindowBuilder::new(&application, "main", Default::default())
        .build()
        .unwrap();
    let project = dir.path().canonicalize().unwrap().join("never.byron");
    assert_eq!(
        invoke(
            &view,
            "import_translator_notes",
            json!({"path": dir.path().join("r.jsonl"), "project_path": project})
        )
        .unwrap_err(),
        json!("No project open")
    );
    assert_eq!(
        invoke(
            &view,
            "list_translator_notes",
            json!({"project_path": project})
        )
        .unwrap_err(),
        json!("No project open")
    );
    assert_eq!(
        invoke(
            &view,
            "decide_translator_note",
            json!({"id": "translator_note:x", "decision": "resolve", "project_path": project})
        )
        .unwrap_err(),
        json!("No project open")
    );
}

#[test]
fn malformed_returns_reject_atomically_and_canon_stays_verbatim() {
    let dir = tempfile::tempdir().unwrap();
    let project = dir.path().canonicalize().unwrap().join("series.byron");
    let application = app();
    let view = tauri::WebviewWindowBuilder::new(&application, "main", Default::default())
        .build()
        .unwrap();
    let (path, _scene, fact) = seed(&view, &project);

    // A valid first row followed by a broken row: the WHOLE file is refused.
    let returns = dir.path().join("broken.jsonl");
    std::fs::write(
        &returns,
        format!(
            "{}\n{{\"v\":1,\"id\":\n",
            note_row("tn-1", "fact", &fact, "would-be partial import", "")
        ),
    )
    .unwrap();
    let before = invoke(&view, "get_snapshot", json!({})).unwrap();
    let error = invoke(
        &view,
        "import_translator_notes",
        json!({"path": returns, "project_path": path}),
    )
    .unwrap_err();
    assert!(error.as_str().unwrap().contains("line 2"), "got {error}");
    let after = invoke(&view, "get_snapshot", json!({})).unwrap();
    assert_eq!(
        before, after,
        "a rejected return file leaves every project lane verbatim"
    );
}

#[test]
fn notes_stay_out_of_scoped_kits_and_reappear_from_author_archives_only() {
    let dir = tempfile::tempdir().unwrap();
    let project = dir.path().canonicalize().unwrap().join("series.byron");
    let application = app();
    let view = tauri::WebviewWindowBuilder::new(&application, "main", Default::default())
        .build()
        .unwrap();
    let (path, _scene, fact) = seed(&view, &project);

    let secret = "PRIVATE-RETURNED-NOTE-海の上";
    let returns = dir.path().join("returns.jsonl");
    std::fs::write(&returns, note_row("tn-1", "fact", &fact, secret, "")).unwrap();
    invoke(
        &view,
        "import_translator_notes",
        json!({"path": returns, "project_path": path}),
    )
    .unwrap();
    invoke(
        &view,
        "decide_translator_note",
        json!({"id": "translator_note:tn-1", "decision": "reject", "project_path": path}),
    )
    .unwrap();

    // Translator/reader kits never contain the note or a review lane.
    for (name, scope, upto) in [("translator", "translator", "1"), ("reader", "reader", "1")] {
        let out = dir.path().join(name);
        invoke(
            &view,
            "export_kit",
            json!({"scope": scope, "upto": upto, "out": out}),
        )
        .unwrap();
        for entry in walk(&out) {
            let bytes = std::fs::read(&entry).unwrap();
            assert!(
                !String::from_utf8_lossy(&bytes).contains(secret),
                "{name} kit leaked a private returned note into {}",
                entry.display()
            );
        }
        assert!(!out.join("review").exists());
    }

    // The Author archive carries the decided note; importing that archive
    // into a fresh project preserves it (Author-only roundtrip machinery).
    let archive = dir.path().join("archive");
    invoke(
        &view,
        "export_kit",
        json!({"scope": "author", "upto": null, "out": archive}),
    )
    .unwrap();
    assert!(archive.join("review/proposals.jsonl").is_file());
    let other = dir.path().canonicalize().unwrap().join("other.byron");
    invoke(
        &view,
        "create_series",
        json!({"path": other, "title": "Fresh", "kind": "original"}),
    )
    .unwrap();
    let result = invoke(&view, "import_kit", json!({"path": archive})).unwrap();
    assert!(result["report"]["proposals"].as_u64().unwrap() >= 1);
    let listed = invoke(
        &view,
        "list_translator_notes",
        json!({"project_path": other.display().to_string()}),
    )
    .unwrap();
    let views = listed.as_array().unwrap();
    assert_eq!(views.len(), 1);
    assert_eq!(views[0]["record"]["note"], secret, "history preserved");
    assert_eq!(
        views[0]["decision"], "rejected",
        "decisions survive archives"
    );
}

fn walk(dir: &std::path::Path) -> Vec<std::path::PathBuf> {
    let mut out = Vec::new();
    let mut stack = vec![dir.to_path_buf()];
    while let Some(current) = stack.pop() {
        for entry in std::fs::read_dir(&current).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                stack.push(path);
            } else {
                out.push(path);
            }
        }
    }
    out
}

/// Corrective ruling I2 at the production boundary: the evidence a
/// translator-side producer computes from an actually exported kit's
/// `facts.jsonl` rows (WireFact wire encoding — position strings, private
/// note redacted) imports as `verified` through the real handler.
#[test]
fn producer_evidence_from_an_exported_kit_imports_as_verified() {
    let dir = tempfile::tempdir().unwrap();
    let project = dir.path().canonicalize().unwrap().join("series.byron");
    let application = app();
    let view = tauri::WebviewWindowBuilder::new(&application, "main", Default::default())
        .build()
        .unwrap();
    let (path, _scene, fact) = seed(&view, &project);

    // The translator exports a real scoped kit from the open project.
    let kit = dir.path().join("translator-kit");
    byron_formats::export_series(
        byron_studio::StudioProject::open(&project).unwrap().store(),
        &byron_studio::Scope::Translator {
            upto: byron_studio::Position::end_of_chapter(1, 40),
            redact: Default::default(),
        },
        &kit,
    )
    .unwrap();

    // The producer computes the documented recipe straight from the kit row.
    let raw = std::fs::read_to_string(kit.join("facts.jsonl")).unwrap();
    let wire: serde_json::Value = raw
        .lines()
        .filter(|l| !l.trim().is_empty())
        .map(|l| serde_json::from_str::<serde_json::Value>(l).unwrap())
        .find(|r| r["id"] == fact.as_str())
        .unwrap();
    let mut known_by: Vec<String> = wire["known_by"]
        .as_array()
        .unwrap()
        .iter()
        .map(|v| v.as_str().unwrap().to_string())
        .collect();
    known_by.sort();
    let evidence = serde_json::json!({
        "confidence": wire["confidence"],
        "known_by": known_by,
        "object": wire["object"],
        "predicate": wire["predicate"],
        "provenance": wire["provenance"],
        "revealed_at": wire["revealed_at"],
        "subject": wire["subject"],
        "true_from": wire["true_from"],
        "true_until": wire["true_until"],
        "when": wire["when"],
    })
    .to_string();

    let returns = dir.path().join("producer-returns.jsonl");
    std::fs::write(
        &returns,
        note_row(
            "tn-producer",
            "fact",
            &fact,
            "Evidence computed from the kit file.",
            &format!(
                r#""expect":{{"fact_fingerprint":{}}}"#,
                serde_json::to_string(&evidence).unwrap()
            ),
        ),
    )
    .unwrap();
    invoke(
        &view,
        "import_translator_notes",
        json!({"path": returns, "project_path": path}),
    )
    .unwrap();
    let listed = invoke(
        &view,
        "list_translator_notes",
        json!({"project_path": path}),
    )
    .unwrap();
    assert_eq!(listed[0]["target_status"], "verified");
}

/// Corrective ruling M3: exact filesystem path bytes are preserved — a
/// returns file whose name carries meaningful leading/trailing spaces
/// imports when addressed exactly, and empty arguments still refuse.
#[test]
fn exact_file_path_bytes_are_preserved_and_empty_args_refuse() {
    let dir = tempfile::tempdir().unwrap();
    let project = dir.path().canonicalize().unwrap().join("series.byron");
    let application = app();
    let view = tauri::WebviewWindowBuilder::new(&application, "main", Default::default())
        .build()
        .unwrap();
    let (path, _scene, _fact) = seed(&view, &project);

    let spaced = dir.path().join(" spaced returns.jsonl ");
    std::fs::write(
        &spaced,
        note_row("tn-1", "chunk", "chunk-1", "Exact path bytes.", ""),
    )
    .unwrap();
    let result = invoke(
        &view,
        "import_translator_notes",
        json!({"path": spaced.display().to_string(), "project_path": path}),
    )
    .unwrap();
    assert_eq!(result["report"]["imported"], 1);

    let refused = invoke(
        &view,
        "import_translator_notes",
        json!({"path": "   ", "project_path": path}),
    )
    .unwrap_err();
    assert!(
        refused.as_str().unwrap().contains("path"),
        "a whitespace-only path is refused: {refused}"
    );

    let listed = invoke(
        &view,
        "list_translator_notes",
        json!({"project_path": format!(" {path} ")}),
    )
    .unwrap_err();
    assert!(
        listed
            .as_str()
            .unwrap()
            .contains("project binding mismatch"),
        "a padded project path must not silently bind: {listed}"
    );
}
