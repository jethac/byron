//! Focused tests for the read-only source inspection API (issue #95).
//! A reference project opened for divergence comparison must never be
//! mutated: no journal-mode writes, no migrations, no schema creation, and
//! byte-stable database and manifest files. Reads must stay WAL-aware, so
//! an actively edited reference is compared with its committed state.

use byron_core::*;
use model::{Confidence, EntityKind, FactObject, Provenance};
use std::path::Path;

fn seed_reference(path: &Path) -> Store {
    let store = Store::open(path).unwrap();
    store
        .upsert_entity(&Entity {
            id: EntityId::from_string("ent-pilot"),
            kind: EntityKind::Character,
            canonical: "Pilot".into(),
            notes: "reference canon".into(),
        })
        .unwrap();
    store
        .insert_fact(&Fact {
            id: FactId::from_string("fact-status"),
            subject: EntityId::from_string("ent-pilot"),
            predicate: "status".into(),
            object: FactObject::Literal("missing".into()),
            true_from: Position::new(1, 1, 0),
            true_until: None,
            revealed_at: Position::new(1, 1, 0),
            known_by: vec![],
            provenance: Provenance::Imported {
                source: "Transcript line 12".into(),
            },
            confidence: Confidence::Asserted,
            note: String::new(),
            when: None,
        })
        .unwrap();
    store
}

fn file_bytes(path: &Path) -> Vec<u8> {
    std::fs::read(path).unwrap()
}

#[test]
fn read_only_open_reads_facts_without_touching_source_bytes() {
    let d = tempfile::tempdir().unwrap();
    let db = d.path().join("canon.db");
    let source = seed_reference(&db);
    drop(source);

    let before_db = file_bytes(&db);
    assert!(!before_db.is_empty());

    let reader = Store::open_read_only(&db).unwrap();
    let facts = reader.facts(&Scope::Author, None, None).unwrap();
    assert_eq!(facts.len(), 1);
    assert_eq!(facts[0].id.as_str(), "fact-status");
    assert_eq!(facts[0].predicate, "status");
    drop(reader);

    assert_eq!(
        file_bytes(&db),
        before_db,
        "read-only comparison mutated the source database bytes"
    );
}

#[test]
fn read_only_open_fails_for_missing_file_and_creates_nothing() {
    let d = tempfile::tempdir().unwrap();
    let missing = d.path().join("moved-away.byron").join("canon.db");
    let Err(error) = Store::open_read_only(&missing) else {
        panic!("read-only open must fail")
    };
    assert!(
        !missing.exists(),
        "a read-only open must never create the database file"
    );
    let message = error.to_string();
    assert!(
        message.contains("Source project database") || message.contains("read-only"),
        "error should be actionable, got: {message}"
    );
}

#[test]
fn read_only_open_rejects_a_foreign_database() {
    let d = tempfile::tempdir().unwrap();
    let foreign = d.path().join("foreign.db");
    let conn = rusqlite::Connection::open(&foreign).unwrap();
    conn.execute_batch("CREATE TABLE unrelated (id INTEGER);")
        .unwrap();
    drop(conn);
    let Err(error) = Store::open_read_only(&foreign) else {
        panic!("read-only open must fail")
    };
    let message = error.to_string();
    assert!(
        message.contains("not a Byron canon database"),
        "error should identify a foreign database, got: {message}"
    );
}

#[test]
fn read_only_open_rejects_unsupported_schema_version_with_upgrade_hint() {
    let d = tempfile::tempdir().unwrap();
    let db = d.path().join("canon.db");
    let source = seed_reference(&db);
    drop(source);
    {
        let conn = rusqlite::Connection::open(&db).unwrap();
        conn.execute(
            "UPDATE meta SET value = '999' WHERE key = 'schema_version'",
            [],
        )
        .unwrap();
    }
    let Err(error) = Store::open_read_only(&db) else {
        panic!("read-only open must fail")
    };
    let message = error.to_string();
    assert!(
        message.contains("999") && message.contains("upgrade"),
        "error should name the version and how to upgrade, got: {message}"
    );
}

#[test]
fn read_only_open_sees_uncheckpointed_wal_data_of_an_active_source() {
    let d = tempfile::tempdir().unwrap();
    let db = d.path().join("canon.db");
    let source = seed_reference(&db);
    // Keep the writable connection open: the fact below lives only in WAL.
    source
        .insert_fact(&Fact {
            id: FactId::from_string("fact-live"),
            subject: EntityId::from_string("ent-pilot"),
            predicate: "stationed".into(),
            object: FactObject::Literal("Selma Base".into()),
            true_from: Position::new(1, 2, 0),
            true_until: None,
            revealed_at: Position::new(1, 2, 0),
            known_by: vec![],
            provenance: Provenance::Author,
            confidence: Confidence::Asserted,
            note: String::new(),
            when: None,
        })
        .unwrap();

    let reader = Store::open_read_only(&db).unwrap();
    let ids: Vec<String> = reader
        .facts(&Scope::Author, None, None)
        .unwrap()
        .into_iter()
        .map(|f| f.id.0)
        .collect();
    assert!(
        ids.contains(&"fact-live".to_string()),
        "read-only comparison must see committed WAL pages, got {ids:?}"
    );
}

#[test]
fn read_only_open_preserves_manifest_and_logical_state_across_reads() {
    let d = tempfile::tempdir().unwrap();
    let root = d.path().join("reference.byron");
    std::fs::create_dir_all(&root).unwrap();
    let db = root.join("canon.db");
    let source = seed_reference(&db);
    source
        .upsert_scene(&Scene {
            id: SceneId::from_string("scene-1"),
            position: Position::new(1, 1, 1),
            title: "Briefing".into(),
            text: "The pilot is missing.".into(),
            status: SceneStatus::Written,
        })
        .unwrap();
    drop(source);
    let manifest = root.join("byron.json");
    std::fs::write(&manifest, b"{\"format\":\"byron-project\"}").unwrap();

    let before_db = file_bytes(&db);
    let before_manifest = file_bytes(&manifest);

    for _ in 0..2 {
        let reader = Store::open_read_only(&db).unwrap();
        let scenes = reader.scenes(&Scope::Author).unwrap();
        assert_eq!(scenes.len(), 1);
        assert_eq!(scenes[0].text, "The pilot is missing.");
        let facts = reader.facts(&Scope::Author, None, None).unwrap();
        assert_eq!(facts.len(), 1);
        drop(reader);
    }

    assert_eq!(file_bytes(&db), before_db);
    assert_eq!(file_bytes(&manifest), before_manifest);

    // The logical state still opens writable and intact afterwards.
    let reopened = Store::open(&db).unwrap();
    assert_eq!(
        reopened.scenes(&Scope::Author).unwrap()[0].title,
        "Briefing"
    );
    assert_eq!(reopened.facts(&Scope::Author, None, None).unwrap().len(), 1);
}
