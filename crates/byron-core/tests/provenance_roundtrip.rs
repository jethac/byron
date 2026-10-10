use byron_core::{ids::*, model::*, Position, Scope, Store};

#[test]
fn extracted_provenance_preserves_colons_in_model_names_with_and_without_chunks() {
    let store = Store::open_memory().unwrap();
    let entity = Entity {
        id: EntityId::new(),
        kind: EntityKind::Character,
        canonical: "Pilot".into(),
        notes: String::new(),
    };
    store.upsert_entity(&entity).unwrap();
    for chunk in [None, Some(ChunkId::from_string("ch_original"))] {
        let provenance = Provenance::Extracted {
            model: "ollama/llama3.3:70b".into(),
            chunk,
        };
        let fact = Fact {
            id: FactId::new(),
            subject: entity.id.clone(),
            predicate: "status".into(),
            object: FactObject::Literal("alive".into()),
            true_from: Position::new(1, 0, 0),
            true_until: None,
            revealed_at: Position::new(1, 0, 0),
            known_by: vec![],
            provenance: provenance.clone(),
            confidence: Confidence::Proposed,
            note: String::new(),
            when: None,
        };
        store.insert_fact(&fact).unwrap();
        let restored = store
            .facts(&Scope::Author, Some(&entity.id), None)
            .unwrap()
            .into_iter()
            .find(|candidate| candidate.id == fact.id)
            .unwrap();
        assert_eq!(restored.provenance, provenance);
    }
}

#[test]
fn old_delimited_provenance_remains_readable() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("canon.db");
    let store = Store::open(&path).unwrap();
    let entity = Entity {
        id: EntityId::new(),
        kind: EntityKind::Character,
        canonical: "Pilot".into(),
        notes: String::new(),
    };
    store.upsert_entity(&entity).unwrap();
    let fact = Fact {
        id: FactId::new(),
        subject: entity.id,
        predicate: "status".into(),
        object: FactObject::Literal("alive".into()),
        true_from: Position::new(1, 0, 0),
        true_until: None,
        revealed_at: Position::new(1, 0, 0),
        known_by: vec![],
        provenance: Provenance::Extracted {
            model: "legacy-model".into(),
            chunk: Some(ChunkId::from_string("ch_original")),
        },
        confidence: Confidence::Proposed,
        note: String::new(),
        when: None,
    };
    store.insert_fact(&fact).unwrap();
    drop(store);
    let connection = rusqlite::Connection::open(&path).unwrap();
    connection
        .execute(
            "UPDATE facts SET provenance_detail=?1 WHERE id=?2",
            rusqlite::params!["legacy-model:ch_original", fact.id.as_str()],
        )
        .unwrap();
    drop(connection);
    let store = Store::open(&path).unwrap();
    assert_eq!(
        store.facts(&Scope::Author, None, None).unwrap()[0].provenance,
        fact.provenance
    );
}
