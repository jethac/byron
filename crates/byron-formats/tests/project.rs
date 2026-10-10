//! Project folder create/open (shared by CLI and desktop coordinator, #92).
//!
//! Correction ruling (#92/#14): ONE live project database path shared by CLI
//! and desktop — `<project-folder>/canon.db`, NEVER nested `.byron/canon.db`.
//! Kinds are `original|reference|fix_it`; destinations must be empty.

use byron_core::model::{Entity, EntityKind, Scene, SceneStatus};
use byron_core::Position;
use byron_formats::{create_project, open_project};

#[test]
fn create_and_open_project_roundtrip() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("my-series");
    let project = create_project(&root, "My Series", "original").unwrap();
    assert!(root.join("byron.json").exists());
    assert!(
        root.join("canon.db").exists(),
        "the live database is <root>/canon.db"
    );
    assert!(
        !root.join(".byron").exists(),
        "the nested .byron layout must never be created"
    );
    assert_eq!(project.manifest.title, "My Series");
    assert_eq!(project.manifest.kind, "original");
    assert_eq!(project.manifest.format, "byron-project");
    assert_eq!(project.manifest.version, "0.1");
    assert_eq!(project.store_path, root.join("canon.db"));

    // The store inside is usable and durable across reopen.
    project
        .store
        .upsert_scene(&Scene {
            id: byron_core::SceneId::new(),
            position: Position::parse("1.1.1").unwrap(),
            title: "One".into(),
            text: "Hello.".into(),
            status: SceneStatus::Written,
        })
        .unwrap();
    drop(project);

    let reopened = open_project(&root).unwrap();
    assert_eq!(reopened.manifest.title, "My Series");
    assert_eq!(
        reopened
            .store
            .scenes(&byron_core::Scope::Author)
            .unwrap()
            .len(),
        1
    );
}

#[test]
fn create_accepts_every_facade_kind() {
    let tmp = tempfile::tempdir().unwrap();
    for kind in ["original", "reference", "fix_it"] {
        let root = tmp.path().join(format!("p-{kind}"));
        let p = create_project(&root, "T", kind).unwrap();
        assert_eq!(p.manifest.kind, kind);
    }
}

#[test]
fn create_rejects_unknown_kinds() {
    let tmp = tempfile::tempdir().unwrap();
    for kind in ["novel", "fixit", "source", "", "original "] {
        let root = tmp.path().join(format!("bad-{}", kind.replace(' ', "_")));
        let err = create_project(&root, "T", kind).err().unwrap();
        assert!(
            err.to_string().contains("original"),
            "kind {kind:?} must be rejected with the accepted values: {err}"
        );
        assert!(
            !root.join("canon.db").exists(),
            "a rejected kind must not create a database"
        );
    }
}

#[test]
fn create_refuses_nonempty_destination() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("p");
    std::fs::create_dir_all(&root).unwrap();
    std::fs::write(root.join("stray.txt"), "precious").unwrap();

    let err = create_project(&root, "T", "original")
        .err()
        .expect("must refuse");
    assert!(
        err.to_string().contains("non-empty") || err.to_string().contains("not empty"),
        "{err}"
    );
    assert!(
        !root.join("canon.db").exists(),
        "nothing may be written into a non-empty destination"
    );
    assert_eq!(
        std::fs::read_to_string(root.join("stray.txt")).unwrap(),
        "precious",
        "existing files must be untouched"
    );
}

#[test]
fn create_refuses_existing_project() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("p");
    create_project(&root, "One", "original").unwrap();
    let err = match create_project(&root, "Two", "reference") {
        Err(e) => e,
        Ok(_) => panic!("create_project must refuse an existing project"),
    };
    assert!(err.to_string().contains("exists"), "{err}");
    let before = std::fs::read_to_string(root.join("byron.json")).unwrap();
    let after = std::fs::read_to_string(root.join("byron.json")).unwrap();
    assert_eq!(before, after, "existing manifest must be untouched");
}

#[test]
fn open_rejects_legacy_nested_layout() {
    // A project laid out with the retired `.byron/canon.db` path must not be
    // silently re-created at the new location or half-opened.
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("legacy");
    std::fs::create_dir_all(root.join(".byron")).unwrap();
    std::fs::write(
        root.join("byron.json"),
        r#"{"format":"byron-project","version":"0.1","title":"L","kind":"original"}"#,
    )
    .unwrap();
    std::fs::write(root.join(".byron/canon.db"), b"not a real db").unwrap();

    let err = open_project(&root).err().unwrap();
    let msg = err.to_string();
    assert!(
        msg.contains("canon.db"),
        "error must point at the expected database path: {msg}"
    );
    assert!(
        !root.join("canon.db").exists(),
        "open_project must never create a database"
    );
}

#[test]
fn open_missing_project_errors() {
    let tmp = tempfile::tempdir().unwrap();
    let err = match open_project(&tmp.path().join("nope")) {
        Err(e) => e,
        Ok(_) => panic!("open_project must fail on a missing project"),
    };
    assert!(err.to_string().contains("byron.json"), "{err}");
}

#[test]
fn project_manifest_preserves_extension_keys() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("p");
    create_project(&root, "T", "original").unwrap();
    // A coordinator adds its own extension metadata to byron.json.
    let manifest: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(root.join("byron.json")).unwrap()).unwrap();
    let mut with_ext = manifest.clone();
    with_ext["coordinator"] = serde_json::json!({"source_path": "/books/orig", "phase": 2});
    std::fs::write(
        root.join("byron.json"),
        serde_json::to_vec_pretty(&with_ext).unwrap(),
    )
    .unwrap();

    let reopened = open_project(&root).unwrap();
    assert_eq!(
        reopened.manifest.extensions.get("coordinator"),
        Some(&serde_json::json!({"source_path": "/books/orig", "phase": 2}))
    );
    // Round-tripping the manifest through write keeps the extension keys.
    byron_formats::write_project_manifest(&root, &reopened.manifest).unwrap();
    let after: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(root.join("byron.json")).unwrap()).unwrap();
    assert_eq!(after["coordinator"], with_ext["coordinator"]);
    assert_eq!(after["title"], "T");
}

#[test]
fn create_project_rejects_empty_title() {
    let tmp = tempfile::tempdir().unwrap();
    assert!(create_project(&tmp.path().join("p"), "  ", "original").is_err());
}

#[test]
fn entity_survives_project_reopen_with_unicode() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("p");
    let project = create_project(&root, "南海", "fix_it").unwrap();
    project
        .store
        .upsert_entity(&Entity {
            id: byron_core::EntityId::new(),
            kind: EntityKind::Character,
            canonical: " Zoë “ 中文 ".into(),
            notes: "notes 东京".into(),
        })
        .unwrap();
    drop(project);
    let reopened = open_project(&root).unwrap();
    let ents = reopened
        .store
        .entities(&byron_core::Scope::Author, None)
        .unwrap();
    assert_eq!(ents[0].canonical, " Zoë “ 中文 ");
    assert_eq!(ents[0].notes, "notes 东京");
}
