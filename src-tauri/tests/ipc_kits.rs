//! Exercise the real invoke handlers for kit export/import, manuscript
//! publish/import, kit diff and local git checkpoints over on-disk SQLite.
//! Wire shapes here are the contract the frontend Kits panel codes against.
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
        .invoke_handler(tauri::generate_handler![
            create_series,
            create_scene,
            save_scene,
            upsert_entity,
            upsert_alias,
            upsert_fact,
            capture_note,
            export_kit,
            import_kit,
            import_manuscript,
            publish_markdown,
            publish_html,
            publish_docx,
            diff_kits,
            checkpoint_project,
            checkpoint_log,
            checkpoint_diff,
            get_snapshot
        ])
        .build(mock_context(noop_assets()))
        .unwrap()
}

/// A project with one written scene, a character with a known alias, an
/// asserted fact and a private notebook capture.
fn seed(view: &WebviewWindow<MockRuntime>, path: &std::path::Path) -> String {
    invoke(
        view,
        "create_series",
        json!({"path": path, "title": "Kit Test", "kind": "original"}),
    )
    .unwrap();
    let snapshot = invoke(
        view,
        "create_scene",
        json!({"title": "Opening", "position": {"book": 1, "chapter": 1, "scene": 1, "para": null}}),
    )
    .unwrap();
    let id = snapshot["scenes"][0]["id"].clone();
    invoke(
        view,
        "save_scene",
        json!({"id": id, "text": "First paragraph.\n\nSecond paragraph."}),
    )
    .unwrap();
    invoke(
        view,
        "upsert_entity",
        json!({"entity": {"id": "pilot", "kind": "character", "canonical": "Pilot", "notes": "Private research"}}),
    )
    .unwrap();
    invoke(
        view,
        "upsert_alias",
        json!({"alias": {"id": "alias-pilot", "entity": "pilot", "name": "Pilot",
            "known_from": {"book": 1, "chapter": 0, "scene": 0, "para": null},
            "known_until": null, "register": null}}),
    )
    .unwrap();
    invoke(
        view,
        "upsert_fact",
        json!({"fact": {"id": "fact-status", "subject": "pilot", "predicate": "status",
            "object": {"literal": "missing"},
            "true_from": {"book": 1, "chapter": 0, "scene": 0, "para": null}, "true_until": null,
            "revealed_at": {"book": 1, "chapter": 1, "scene": 1, "para": null}, "known_by": [],
            "provenance": "author", "confidence": "asserted", "note": "", "when": null}}),
    )
    .unwrap();
    invoke(view, "capture_note", json!({"body": "Private plot bunny"})).unwrap();
    id.as_str().unwrap().to_string()
}

#[test]
fn kit_export_import_publish_diff_and_checkpoints_roundtrip() {
    let dir = tempfile::tempdir().unwrap();
    // Canonical parent up front: StudioProject::create canonicalizes, and the
    // checkpoint_log error message below embeds the project path verbatim.
    let project = dir.path().canonicalize().unwrap().join("series.byron");
    let app = app();
    let view = tauri::WebviewWindowBuilder::new(&app, "main", Default::default())
        .build()
        .unwrap();
    let scene = seed(&view, &project);

    // ---- author archive export: interchange + private lanes on disk ----
    let archive = dir.path().join("archive");
    let report = invoke(
        &view,
        "export_kit",
        json!({"scope": "author", "upto": null, "out": archive}),
    )
    .unwrap();
    assert_eq!(report["scope"], "author");
    assert!(archive.join("byron.json").is_file());
    assert!(archive
        .join("prose/book-01/ch-000001/scene-0001.md")
        .is_file());
    let archive_prose =
        std::fs::read_to_string(archive.join("prose/book-01/ch-000001/scene-0001.md")).unwrap();
    assert!(archive_prose.starts_with("---\n"));
    assert!(archive_prose.contains(&format!("\"scene_id\":\"{scene}\"")));
    assert!(
        archive_prose.ends_with("---\n\nFirst paragraph.\n\nSecond paragraph."),
        "author archive prose must be byte-exact: {archive_prose}"
    );
    assert!(archive.join("notebook/captures.jsonl").is_file());
    assert!(archive.join("review/proposals.jsonl").is_file());
    assert!(archive.join("entities.jsonl").is_file());

    // ---- reader export requires upto; unknown scopes are refused ----
    assert_eq!(
        invoke(
            &view,
            "export_kit",
            json!({"scope": "reader", "upto": null, "out": dir.path().join("r1")})
        )
        .unwrap_err(),
        json!("reader export requires a upto position (b.c.s[.p])")
    );
    assert_eq!(
        invoke(
            &view,
            "export_kit",
            json!({"scope": "drafter", "upto": "1.1.1", "out": dir.path().join("r2")})
        )
        .unwrap_err(),
        json!("unknown kit scope \"drafter\" (author|reader|translator)")
    );

    // ---- reader kit at the end-of-chapter bound: prose present, private
    // lanes absent, scope tagged. (A para-less scene bound b.c.s means
    // "before the scene's prose"; chapter bounds cover whole scenes.) ----
    let reader = dir.path().join("reader-kit");
    let report = invoke(
        &view,
        "export_kit",
        json!({"scope": "reader", "upto": "1", "out": reader}),
    )
    .unwrap();
    assert_eq!(report["scope"], "reader");
    let reader_prose =
        std::fs::read_to_string(reader.join("prose/book-01/ch-000001/scene-0001.md")).unwrap();
    assert!(reader_prose.ends_with("First paragraph.\n\nSecond paragraph."));
    assert!(!reader.join("notebook").exists());
    assert!(reader.join("kit.json").exists());

    // ---- diff between kits: symbols and by-id rows ----
    let author_later = dir.path().join("author-later");
    invoke(
        &view,
        "save_scene",
        json!({"id": scene, "text": "First paragraph.\n\nSecond paragraph.\n\nThird paragraph."}),
    )
    .unwrap();
    invoke(
        &view,
        "export_kit",
        json!({"scope": "author", "upto": null, "out": author_later}),
    )
    .unwrap();
    let diff = invoke(&view, "diff_kits", json!({"a": reader, "b": author_later})).unwrap();
    let entries = diff.as_array().unwrap();
    assert!(
        entries
            .iter()
            .any(|e| e["table"] == "prose" && e["change"] == "~"),
        "expected a changed prose entry, got {entries:?}"
    );

    // ---- publish markdown, then refuse to overwrite ----
    let published = dir.path().join("published");
    let report = invoke(&view, "publish_markdown", json!({"out": published})).unwrap();
    assert!(published
        .join("prose/book-01/ch-000001/scene-0001.md")
        .is_file());
    assert!(report["path"].as_str().unwrap().contains("published"));
    let error = invoke(&view, "publish_markdown", json!({"out": published})).unwrap_err();
    assert!(
        error
            .as_str()
            .unwrap()
            .contains("refusing to publish into non-empty"),
        "got {error}"
    );

    // ---- manuscript import back into the project: same id, same text ----
    let result = invoke(&view, "import_manuscript", json!({"path": published})).unwrap();
    assert_eq!(result["report"]["scenes"], 1);
    assert_eq!(
        result["snapshot"]["scenes"][0]["text"],
        "First paragraph.\n\nSecond paragraph.\n\nThird paragraph."
    );

    // ---- occupied positions are rejected and the store is untouched ----
    let hostile = dir.path().join("hostile-md");
    std::fs::create_dir_all(&hostile).unwrap();
    std::fs::write(
        hostile.join("scene.md"),
        "---\n{\"scene_id\":\"OTHER\",\"position\":\"1.1.1\",\"title\":\"Hijack\",\"status\":\"written\"}\n---\n\nOverwrite attempt.",
    )
    .unwrap();
    let before = invoke(&view, "get_snapshot", json!({})).unwrap();
    let error = invoke(&view, "import_manuscript", json!({"path": hostile})).unwrap_err();
    assert!(
        error
            .as_str()
            .unwrap()
            .contains(&format!("already occupied by scene {scene}")),
        "got {error}"
    );
    assert!(
        error
            .as_str()
            .unwrap()
            .contains("refusing to overwrite it with scene OTHER"),
        "got {error}"
    );
    let after = invoke(&view, "get_snapshot", json!({})).unwrap();
    assert_eq!(
        before["scenes"], after["scenes"],
        "rollback must keep the store verbatim"
    );

    // ---- kit import restores archived canon rows by id ----
    invoke(
        &view,
        "upsert_fact",
        json!({"fact": {"id": "fact-status", "subject": "pilot", "predicate": "status",
            "object": {"literal": "rescued"},
            "true_from": {"book": 1, "chapter": 0, "scene": 0, "para": null}, "true_until": null,
            "revealed_at": {"book": 1, "chapter": 1, "scene": 1, "para": null}, "known_by": [],
            "provenance": "author", "confidence": "asserted", "note": "", "when": null}}),
    )
    .unwrap();
    let result = invoke(&view, "import_kit", json!({"path": archive})).unwrap();
    assert_eq!(
        result["snapshot"]["facts"][0]["object"]["literal"],
        "missing"
    );
    assert!(result["report"]["facts"].as_u64().unwrap() >= 1);

    // ---- checkpoints: history of human-readable state, never SQLite ----
    assert_eq!(
        invoke(&view, "checkpoint_log", json!({"limit": 10})).unwrap_err(),
        json!(format!(
            "no repository at {}; run init or checkpoint first",
            project.display()
        ))
    );
    let report = invoke(
        &view,
        "checkpoint_project",
        json!({"message": "first checkpoint"}),
    )
    .unwrap();
    assert!(report["archive_path"].as_str().unwrap().contains("archive"));
    assert!(report["manuscript_path"]
        .as_str()
        .unwrap()
        .contains("manuscript"));
    assert!(project.join("archive").is_dir());
    assert!(project.join("manuscript").is_dir());
    assert!(project
        .join("manuscript/prose/book-01/ch-000001/scene-0001.md")
        .is_file());

    // Pending human-readable diff is empty after a checkpoint…
    assert_eq!(
        invoke(&view, "checkpoint_diff", json!({})).unwrap(),
        json!("")
    );

    // …but it reflects the CURRENT saved state, not the last checkpoint
    // (#21 ruling): save new Unicode prose and change canon, and the pending
    // diff must show both — with no history recorded and the database
    // intact. The refresh before diffing never commits.
    invoke(
        &view,
        "save_scene",
        json!({"id": scene, "text": "First paragraph.\n\nSecond paragraph.\n\nThird paragraph.\n\nFourth. 海の上 — 東方から。🌊"}),
    )
    .unwrap();
    invoke(
        &view,
        "upsert_entity",
        json!({"entity": {"id": "pilot", "kind": "character", "canonical": "Pilot", "notes": "Private research, updated"}}),
    )
    .unwrap();
    let pending = invoke(&view, "checkpoint_diff", json!({})).unwrap();
    let pending = pending.as_str().unwrap();
    assert!(
        pending.contains("manuscript/prose/book-01/ch-000001/scene-0001.md"),
        "the saved prose change must appear in the pending diff: {pending}"
    );
    assert!(
        pending.contains("海の上"),
        "the new Unicode prose must appear: {pending}"
    );
    assert!(
        pending.contains("archive/entities.jsonl"),
        "the canon change must appear in the refreshed archive: {pending}"
    );
    let log = invoke(&view, "checkpoint_log", json!({"limit": 10})).unwrap();
    assert_eq!(
        log.as_array().unwrap().len(),
        1,
        "diffing must never record history"
    );
    assert!(
        project.join("canon.db").is_file(),
        "the source database stays intact"
    );

    // A second checkpoint refreshes archive/manuscript and appends history.
    let report = invoke(
        &view,
        "checkpoint_project",
        json!({"message": "second checkpoint"}),
    )
    .unwrap();
    assert!(!report["id"].as_str().unwrap().is_empty());
    let manuscript =
        std::fs::read_to_string(project.join("manuscript/prose/book-01/ch-000001/scene-0001.md"))
            .unwrap();
    assert!(
        manuscript.contains("Fourth."),
        "checkpoint must record the current manuscript"
    );
    let log = invoke(&view, "checkpoint_log", json!({"limit": 10})).unwrap();
    let messages: Vec<&str> = log
        .as_array()
        .unwrap()
        .iter()
        .map(|c| c["message"].as_str().unwrap())
        .collect();
    assert_eq!(messages, vec!["second checkpoint", "first checkpoint"]);
    assert_eq!(
        invoke(&view, "checkpoint_diff", json!({})).unwrap(),
        json!("")
    );
}

#[test]
fn publish_html_and_docx_native_commands() {
    let dir = tempfile::tempdir().unwrap();
    let project = dir.path().canonicalize().unwrap().join("series.byron");
    let app = app();
    let view = tauri::WebviewWindowBuilder::new(&app, "main", Default::default())
        .build()
        .unwrap();
    seed(&view, &project);

    // ---- native HTML publication writes the single manuscript.html artifact ----
    let html_out = dir.path().join("html");
    let report = invoke(&view, "publish_html", json!({"out": html_out})).unwrap();
    assert!(report["path"].as_str().unwrap().contains("html"));
    let html = std::fs::read_to_string(html_out.join("manuscript.html")).unwrap();
    assert!(
        html.contains("First paragraph."),
        "scene prose present: {html}"
    );
    assert!(html.contains("Opening"), "scene heading present: {html}");
    assert!(
        !html.contains("---\n"),
        "no markdown front matter leaks into HTML"
    );

    // ---- native DOCX publication writes a real OOXML ZIP ----
    let docx_out = dir.path().join("docx");
    invoke(&view, "publish_docx", json!({"out": docx_out})).unwrap();
    let docx = std::fs::read(docx_out.join("manuscript.docx")).unwrap();
    assert!(
        docx.starts_with(b"PK\x03\x04"),
        "a real ZIP container, got {:?}",
        &docx[..8.min(docx.len())]
    );
    assert!(docx.len() > 1000, "a substantive document, not a stub");

    // ---- destination refusal preserved for both formats ----
    let error = invoke(&view, "publish_html", json!({"out": html_out})).unwrap_err();
    assert!(
        error
            .as_str()
            .unwrap()
            .contains("refusing to publish into non-empty"),
        "got {error}"
    );
    let error = invoke(&view, "publish_docx", json!({"out": docx_out})).unwrap_err();
    assert!(
        error
            .as_str()
            .unwrap()
            .contains("refusing to publish into non-empty"),
        "got {error}"
    );
}

#[test]
fn kit_commands_require_an_open_project() {
    let dir = tempfile::tempdir().unwrap();
    let app = app();
    let view = tauri::WebviewWindowBuilder::new(&app, "main", Default::default())
        .build()
        .unwrap();
    assert_eq!(
        invoke(
            &view,
            "export_kit",
            json!({"scope": "author", "upto": null, "out": dir.path().join("x")})
        )
        .unwrap_err(),
        json!("No project open")
    );
    assert_eq!(
        invoke(&view, "import_kit", json!({"path": dir.path().join("k")})).unwrap_err(),
        json!("No project open")
    );
    assert_eq!(
        invoke(&view, "checkpoint_project", json!({"message": "orphan"})).unwrap_err(),
        json!("No project open")
    );
    assert_eq!(
        invoke(&view, "publish_html", json!({"out": dir.path().join("h")})).unwrap_err(),
        json!("No project open")
    );
    assert_eq!(
        invoke(&view, "publish_docx", json!({"out": dir.path().join("d")})).unwrap_err(),
        json!("No project open")
    );
}

#[test]
fn malformed_kit_import_preserves_entire_project_snapshot() {
    let dir = tempfile::tempdir().unwrap();
    let application = app();
    let view = tauri::WebviewWindowBuilder::new(
        &application,
        "main",
        tauri::WebviewUrl::App("index.html".into()),
    )
    .build()
    .unwrap();
    seed(&view, &dir.path().join("project"));
    let archive = dir.path().join("malformed-archive");
    invoke(
        &view,
        "export_kit",
        json!({"scope": "author", "upto": null, "out": archive}),
    )
    .unwrap();
    // Valid earlier rows must never partially replace live state when a later
    // interchange file is malformed. Compare all snapshot lanes, not just prose.
    std::fs::write(archive.join("entities.jsonl"),
        "{\"id\":\"pilot\",\"kind\":\"character\",\"canonical\":\"Changed by corrupt archive\",\"notes\":\"replacement\"}\n").unwrap();
    std::fs::write(archive.join("facts.jsonl"), "{\"id\":").unwrap();
    let before = invoke(&view, "get_snapshot", json!({})).unwrap();
    let error = invoke(&view, "import_kit", json!({"path": archive})).unwrap_err();
    assert!(error.as_str().unwrap().contains("facts"), "got {error}");
    let after = invoke(&view, "get_snapshot", json!({})).unwrap();
    assert_eq!(
        before, after,
        "malformed kit must leave every project lane intact"
    );
}

#[test]
fn cross_process_snapshot_reader() {
    let Some(path) = std::env::var_os("BYRON_WAL_TEST_PROJECT") else {
        return;
    };
    let output = std::env::var_os("BYRON_WAL_TEST_OUTPUT").unwrap();
    let project = byron_studio::StudioProject::open(std::path::Path::new(&path)).unwrap();
    std::fs::write(
        output,
        serde_json::to_vec(&project.snapshot().unwrap()).unwrap(),
    )
    .unwrap();
}

#[test]
fn checkpoint_keeps_live_sqlite_wal_visible_to_other_processes() {
    let dir = tempfile::tempdir().unwrap();
    let application = app();
    let view = tauri::WebviewWindowBuilder::new(
        &application,
        "main",
        tauri::WebviewUrl::App("index.html".into()),
    )
    .build()
    .unwrap();
    let path = dir.path().join("project");
    seed(&view, &path);
    let read = || {
        let output = dir.path().join("child-snapshot.json");
        let status = std::process::Command::new(std::env::current_exe().unwrap())
            .args(["--exact", "cross_process_snapshot_reader", "--nocapture"])
            .env("BYRON_WAL_TEST_PROJECT", &path)
            .env("BYRON_WAL_TEST_OUTPUT", &output)
            .status()
            .unwrap();
        assert!(status.success());
        serde_json::from_slice::<Value>(&std::fs::read(output).unwrap()).unwrap()
    };
    let expected = invoke(&view, "get_snapshot", json!({})).unwrap();
    assert_eq!(
        read(),
        expected,
        "fresh writer must be visible before checkpoint"
    );
    invoke(
        &view,
        "checkpoint_project",
        json!({"message":"Synthetic WAL checkpoint"}),
    )
    .unwrap();
    assert_eq!(
        read(),
        expected,
        "checkpoint must preserve external visibility"
    );
    invoke(&view,"upsert_entity",json!({"entity":{"id":"pilot","kind":"character","canonical":"After checkpoint mutation","notes":"private"}})).unwrap();
    let expected = invoke(&view, "get_snapshot", json!({})).unwrap();
    assert_eq!(
        read(),
        expected,
        "mutation after checkpoint and child close must remain durable and externally visible"
    );
}

#[test]
fn scoped_kit_import_cannot_truncate_live_author_prose() {
    let dir = tempfile::tempdir().unwrap();
    let application = app();
    let view = tauri::WebviewWindowBuilder::new(
        &application,
        "main",
        tauri::WebviewUrl::App("index.html".into()),
    )
    .build()
    .unwrap();
    let scene = seed(&view, &dir.path().join("project"));
    let full_text = format!(
        "{}end.\n\nHidden later paragraph — 東京.",
        "Visible ".repeat(400)
    );
    invoke(&view, "save_scene", json!({"id":scene,"text":full_text})).unwrap();
    let kit = dir.path().join("reader-kit");
    invoke(
        &view,
        "export_kit",
        json!({"scope":"reader","upto":"1.1.1.1","out":kit}),
    )
    .unwrap();
    let clipped =
        std::fs::read_to_string(kit.join("prose/book-01/ch-000001/scene-0001.md")).unwrap();
    assert!(!clipped.contains("Hidden later"));
    let before = invoke(&view, "get_snapshot", json!({})).unwrap();
    let error = invoke(&view, "import_kit", json!({"path":kit})).unwrap_err();
    assert!(
        error.as_str().unwrap().contains("Author archive"),
        "got {error}"
    );
    assert_eq!(invoke(&view, "get_snapshot", json!({})).unwrap(), before);
    let error = invoke(
        &view,
        "import_manuscript",
        json!({"path":kit.join("prose")}),
    )
    .unwrap_err();
    assert!(error.as_str().unwrap().contains("scoped"), "got {error}");
    assert_eq!(invoke(&view, "get_snapshot", json!({})).unwrap(), before);
}
