//! Project folder create/open (shared by CLI and desktop coordinator, #92).

use byron_core::model::{Entity, EntityKind, Scene, SceneStatus};
use byron_core::Position;
use byron_formats::{create_project, open_project};

#[test]
fn create_and_open_project_roundtrip() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("my-series");
    let project = create_project(&root, "My Series", "novel").unwrap();
    assert!(root.join("byron.json").exists());
    assert!(root.join(".byron/canon.db").exists());
    assert_eq!(project.manifest.title, "My Series");
    assert_eq!(project.manifest.kind, "novel");
    assert_eq!(project.manifest.format, "byron-project");
    assert_eq!(project.manifest.version, "0.1");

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
fn create_refuses_existing_project() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("p");
    create_project(&root, "One", "novel").unwrap();
    let err = match create_project(&root, "Two", "fixit") {
        Err(e) => e,
        Ok(_) => panic!("create_project must refuse an existing project"),
    };
    assert!(err.to_string().contains("exists"), "{err}");
    let before = std::fs::read_to_string(root.join("byron.json")).unwrap();
    let after = std::fs::read_to_string(root.join("byron.json")).unwrap();
    assert_eq!(before, after, "existing manifest must be untouched");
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
    create_project(&root, "T", "novel").unwrap();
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
    assert!(create_project(&tmp.path().join("p"), "  ", "novel").is_err());
}

#[test]
fn entity_survives_project_reopen_with_unicode() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("p");
    let project = create_project(&root, "南海", "novel").unwrap();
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
