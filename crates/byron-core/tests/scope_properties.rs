use byron_core::*;
use proptest::prelude::*;

fn add_fact(store: &Store, entity: &EntityId, chapter: u32) -> Fact {
    let f = Fact {
        id: FactId::new(),
        subject: entity.clone(),
        predicate: "event".into(),
        object: FactObject::Literal(format!("Flight {chapter}")),
        true_from: Position::new(1, 1, 1),
        true_until: None,
        revealed_at: Position::new(1, chapter, 1),
        known_by: vec![],
        provenance: Provenance::Author,
        confidence: Confidence::Asserted,
        note: String::new(),
        when: None,
    };
    store.insert_fact(&f).unwrap();
    f
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(48))]
    #[test]
    fn arbitrary_reveal_and_alias_windows_respect_the_reader_clock(
        revealed in 1u32..1000, upto in 1u32..1000, known_from in 1u32..1000, duration in 1u32..1000
    ) {
        let s = Store::open_memory().unwrap();
        let entity = Entity { id: EntityId::new(), kind: EntityKind::Character, canonical: "Pilot".into(), notes: "PRIVATE_NOTE".into() };
        s.upsert_entity(&entity).unwrap();
        let fact = add_fact(&s, &entity.id, revealed);
        s.upsert_alias(&Alias { id: AliasId::new(), entity: entity.id.clone(), name: "Callsign".into(),
            known_from: Position::new(1,known_from,1), known_until: Some(Position::new(1,known_from+duration,1)), register: None }).unwrap();
        s.capture_note("PRIVATE_NOTE").unwrap();
        for scope in [Scope::Reader { upto: Position::end_of_chapter(1,upto) },
            Scope::Translator { upto: Position::end_of_chapter(1,upto), redact: scope::Redaction::default() },
            Scope::Drafter { upto: Position::end_of_chapter(1,upto), plant: vec![] }] {
            let facts = s.facts(&scope, None, None).unwrap();
            prop_assert_eq!(facts.iter().any(|f| f.id==fact.id), revealed<=upto);
            prop_assert_eq!(s.aliases(&scope,None).unwrap().len(), usize::from(known_from<=upto && upto<known_from+duration));
            prop_assert!(s.notebook(&scope).unwrap().is_empty());
            prop_assert!(s.entities(&scope,None).unwrap().iter().all(|e| e.notes.is_empty()));
        }
    }
}

#[test]
fn a_500_chapter_series_filters_before_lexical_and_entity_retrieval() {
    let s = Store::open_memory().unwrap();
    let e = Entity {
        id: EntityId::new(),
        kind: EntityKind::Character,
        canonical: "Pilot".into(),
        notes: "PRIVATE_NOTE".into(),
    };
    s.upsert_entity(&e).unwrap();
    s.atomic(|store| {
        for chapter in 1..=500 {
            add_fact(store, &e.id, chapter);
            let scene = Scene {
                id: SceneId::new(),
                position: Position::new(1, chapter, 1),
                title: format!("Chapter {chapter}"),
                text: format!("Flight {chapter}: the pilot returns."),
                status: SceneStatus::Written,
            };
            store.upsert_scene(&scene)?;
            let chunks = chunker::rechunk_scene(store, &scene)?;
            chunker::tag_chunk_entity(store, &chunks[0], &e.id)?;
        }
        Ok(())
    })
    .unwrap();
    for chapter in [1, 2, 40, 250, 499, 500] {
        let scope = Scope::Reader {
            upto: Position::end_of_chapter(1, chapter),
        };
        assert_eq!(s.facts(&scope, None, None).unwrap().len(), chapter as usize);
        assert_eq!(s.chunks(&scope, None).unwrap().len(), chapter as usize);
        let opts = RetrieveOpts {
            budget_chars: 1_000_000,
            fts_limit: 1000,
            expand_hops: 1,
        };
        let pack =
            retrieve::retrieve(&s, &scope, "Flight", std::slice::from_ref(&e.id), &opts).unwrap();
        assert_eq!(pack.facts.len(), chapter as usize);
        assert_eq!(pack.chunks.len(), chapter as usize);
        assert!(pack.chunks.iter().all(|c| c.position.chapter <= chapter));
    }
}
