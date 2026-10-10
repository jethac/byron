mod common;
use byron_core::{Position, Scope, Store};
use byron_formats::{export_series, import_series};
use common::*;

fn manuscript() -> (Store, SceneId) {
    let store = Store::open_memory().unwrap();
    let scene = Scene {
        id: SceneId::new(),
        position: pos(1, 1, 1),
        title: "Full scene".into(),
        text: format!(
            "{}end.\n\nHidden later paragraph — 東京.",
            "Visible ".repeat(400)
        ),
        status: SceneStatus::Written,
    };
    store.upsert_scene(&scene).unwrap();
    store.save_scene_text(&scene.id, &scene.text).unwrap();
    (store, scene.id)
}

#[test]
fn scoped_exports_cannot_replace_existing_author_manuscript() {
    for scope in [
        Scope::Reader {
            upto: Position::para_pos(1, 1, 1, 1),
        },
        Scope::Translator {
            upto: Position::para_pos(1, 1, 1, 1),
            redact: Default::default(),
        },
        Scope::Drafter {
            upto: Position::para_pos(1, 1, 1, 1),
            plant: vec![],
        },
    ] {
        let (store, id) = manuscript();
        let before = store.scenes(&Scope::Author).unwrap();
        let dir = tempfile::tempdir().unwrap();
        let kit = dir.path().join("scoped");
        export_series(&store, &scope, &kit).unwrap();
        let error = import_series(&store, &kit)
            .expect_err("clipped kit must not overwrite full author prose");
        assert!(error.to_string().contains("Author archive"), "{error:#}");
        assert_eq!(
            json_of(&store.scenes(&Scope::Author).unwrap()),
            json_of(&before)
        );
        let fresh = Store::open_memory().unwrap();
        import_series(&fresh, &kit).unwrap();
        assert_eq!(fresh.scenes(&Scope::Author).unwrap()[0].id, id);
        assert!(!fresh.scenes(&Scope::Author).unwrap()[0]
            .text
            .contains("Hidden later"));
    }
}

#[test]
fn missing_kit_metadata_still_cannot_strip_scope_provenance() {
    let (store, _) = manuscript();
    let dir = tempfile::tempdir().unwrap();
    let kit = dir.path().join("reader");
    export_series(
        &store,
        &Scope::Reader {
            upto: Position::para_pos(1, 1, 1, 1),
        },
        &kit,
    )
    .unwrap();
    std::fs::remove_file(kit.join("kit.json")).unwrap();
    assert!(import_series(&store, &kit).is_err());
}

#[test]
fn malformed_or_conflicting_scope_metadata_is_rejected_even_for_empty_store() {
    for scope_value in [serde_json::json!("unknown"), serde_json::json!("author")] {
        let (store, _) = manuscript();
        let dir = tempfile::tempdir().unwrap();
        let kit = dir.path().join("reader");
        export_series(
            &store,
            &Scope::Reader {
                upto: Position::para_pos(1, 1, 1, 1),
            },
            &kit,
        )
        .unwrap();
        std::fs::write(
            kit.join("kit.json"),
            serde_json::to_vec(&serde_json::json!({"scope":scope_value})).unwrap(),
        )
        .unwrap();
        let fresh = Store::open_memory().unwrap();
        assert!(import_series(&fresh, &kit).is_err());
        assert!(fresh.scenes(&Scope::Author).unwrap().is_empty());
    }
}

#[test]
fn copied_scoped_prose_cannot_bypass_guard_via_markdown_import() {
    let (store, _) = manuscript();
    let before = store.scenes(&Scope::Author).unwrap();
    let dir = tempfile::tempdir().unwrap();
    let kit = dir.path().join("reader");
    export_series(
        &store,
        &Scope::Reader {
            upto: Position::para_pos(1, 1, 1, 1),
        },
        &kit,
    )
    .unwrap();
    let copied = dir.path().join("copied-manuscript");
    std::fs::create_dir(&copied).unwrap();
    std::fs::copy(
        kit.join("prose/book-01/ch-000001/scene-0001.md"),
        copied.join("scene.md"),
    )
    .unwrap();
    let error = byron_formats::import_markdown(&store, &copied)
        .expect_err("copied scoped prose must not replace the original");
    assert!(error.to_string().contains("scoped"), "{error:#}");
    assert_eq!(
        json_of(&store.scenes(&Scope::Author).unwrap()),
        json_of(&before)
    );
    let fresh = Store::open_memory().unwrap();
    byron_formats::import_markdown(&fresh, &copied).unwrap();
    assert!(!fresh.scenes(&Scope::Author).unwrap()[0]
        .text
        .contains("Hidden later"));
}
