use byron_studio::*;

#[test]
fn reader_voice_card_uses_known_alias_instead_of_unrevealed_canonical_name() {
    let store = Store::open_memory().unwrap();
    let entity = Entity {
        id: EntityId::from_string("pilot"),
        kind: EntityKind::Character,
        canonical: "Secret Identity".into(),
        notes: String::new(),
    };
    store.upsert_entity(&entity).unwrap();
    for (id, name, chapter) in [
        ("current", "Known Callsign", 1),
        ("future", "Secret Identity", 10),
    ] {
        store
            .upsert_alias(&Alias {
                id: AliasId::from_string(id),
                entity: entity.id.clone(),
                name: name.into(),
                known_from: Position::new(1, chapter, 0),
                known_until: None,
                register: None,
            })
            .unwrap();
    }
    let mut card = serde_json::Map::new();
    card.insert("name".into(), "Secret Identity".into());
    card.insert("description".into(), "A pilot".into());
    store
        .upsert_phase(&VoicePhase {
            id: PhaseId::from_string("early"),
            entity: entity.id,
            label: "Early voice".into(),
            from: Position::new(1, 1, 0),
            until: None,
            card,
            examples_from_prose: false,
        })
        .unwrap();
    let dir = tempfile::tempdir().unwrap();
    let kit = dir.path().join("reader");
    byron_formats::export_series(
        &store,
        &Scope::Reader {
            upto: Position::end_of_chapter(1, 2),
        },
        &kit,
    )
    .unwrap();
    let card: serde_json::Value =
        serde_json::from_slice(&std::fs::read(kit.join("style/voice/pilot/early.json")).unwrap())
            .unwrap();
    assert_eq!(card["data"]["name"], "Known Callsign");
    assert!(!serde_json::to_string(&card)
        .unwrap()
        .contains("Secret Identity"));
}

#[test]
fn reader_bound_inside_a_scene_does_not_export_later_chunks() {
    let store = Store::open_memory().unwrap();
    let scene = Scene {
        id: SceneId::from_string("scene"),
        position: Position::new(1, 1, 1),
        title: "Scene".into(),
        text: format!("{}end.\n\nFuture secret.", "Public ".repeat(400)),
        status: SceneStatus::Written,
    };
    store.upsert_scene(&scene).unwrap();
    store.save_scene_text(&scene.id, &scene.text).unwrap();
    assert_eq!(store.chunks(&Scope::Author, None).unwrap().len(), 2);
    let scope = Scope::Reader {
        upto: Position::para_pos(1, 1, 1, 1),
    };
    assert_eq!(store.chunks(&scope, None).unwrap().len(), 1);
    let dir = tempfile::tempdir().unwrap();
    let output = dir.path().join("partial");
    byron_formats::export_series(&store, &scope, &output).unwrap();
    let prose =
        std::fs::read_to_string(output.join("prose/book-01/ch-000001/scene-0001.md")).unwrap();
    assert!(
        !prose.contains("Future secret."),
        "a scoped kit must not include chunks after its bound"
    );
}
