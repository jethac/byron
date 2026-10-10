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

proptest! {
    #![proptest_config(ProptestConfig::with_cases(48))]
    #[test]
    fn arbitrary_explicit_plants_do_not_unlock_other_future_data(
        upto in 1u32..500,
        layout in prop::collection::vec((1u32..1000, any::<bool>()), 1..50)
    ) {
        let store = Store::open_memory().unwrap();
        let entity = Entity { id: EntityId::new(), kind: EntityKind::Character, canonical: "Synthetic entity".into(), notes: "PRIVATE_ENTITY_NOTE".into() };
        store.upsert_entity(&entity).unwrap();
        store.capture_note("PRIVATE_NOTEBOOK").unwrap();
        store.upsert_alias(&Alias { id: AliasId::new(), entity: entity.id.clone(), name: "FUTURE_ALIAS".into(), known_from: Position::new(1,1001,1), known_until: None, register: None }).unwrap();
        let future_scene = Scene { id: SceneId::new(), position: Position::new(1,1001,1), title: "Future".into(), text: "PRIVATE_FUTURE_PROSE".into(), status: SceneStatus::Written };
        store.upsert_scene(&future_scene).unwrap();
        let chunks = chunker::rechunk_scene(&store, &future_scene).unwrap();
        chunker::tag_chunk_entity(&store, &chunks[0], &entity.id).unwrap();
        let facts: Vec<_> = layout.iter().map(|(chapter, selected)| (add_fact(&store, &entity.id, *chapter), *selected)).collect();
        let plants: Vec<_> = facts.iter().filter(|(_, selected)| *selected).map(|(fact, _)| fact.id.as_str().to_string()).collect();
        let reader = Scope::Reader { upto: Position::end_of_chapter(1,upto) };
        let translator = Scope::Translator { upto: Position::end_of_chapter(1,upto), redact: scope::Redaction::default() };
        let drafter = Scope::Drafter { upto: Position::end_of_chapter(1,upto), plant: plants };
        for scope in [reader, translator, drafter] {
            let pack = retrieve::retrieve(&store, &scope, "Flight", std::slice::from_ref(&entity.id), &RetrieveOpts { budget_chars: 100_000, fts_limit: 1000, expand_hops: 1 }).unwrap();
            for (fact, selected) in &facts {
                let expected = fact.revealed_at.chapter <= upto || matches!(&scope, Scope::Drafter { .. }) && *selected;
                prop_assert_eq!(pack.facts.iter().any(|row| row.id == fact.id), expected);
            }
            prop_assert_eq!(pack.facts.len(), facts.iter().filter(|(fact, selected)| fact.revealed_at.chapter <= upto || matches!(&scope, Scope::Drafter { .. }) && *selected).count());
            prop_assert!(pack.chunks.is_empty(), "planting a fact cannot unlock future prose");
            prop_assert!(store.aliases(&scope, None).unwrap().is_empty());
            prop_assert!(store.notebook(&scope).unwrap().is_empty());
            prop_assert!(store.entities(&scope, None).unwrap().iter().all(|row| row.notes.is_empty()));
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
    s.capture_note("PRIVATE_NOTEBOOK_500").unwrap();
    let mut fact_ids = Vec::new();
    s.atomic(|store| {
        for chapter in 1..=500 {
            fact_ids.push(add_fact(store, &e.id, chapter).id);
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
        let plants: Vec<_> = [chapter as usize, 499]
            .into_iter()
            .filter(|index| *index < 500 && *index >= chapter as usize)
            .collect::<std::collections::BTreeSet<_>>()
            .into_iter()
            .map(|index| fact_ids[index].as_str().to_string())
            .collect();
        for scope in [
            Scope::Reader {
                upto: Position::end_of_chapter(1, chapter),
            },
            Scope::Translator {
                upto: Position::end_of_chapter(1, chapter),
                redact: scope::Redaction::default(),
            },
            Scope::Drafter {
                upto: Position::end_of_chapter(1, chapter),
                plant: plants.clone(),
            },
        ] {
            let expected_facts = chapter as usize
                + if matches!(&scope, Scope::Drafter { .. }) {
                    plants.len()
                } else {
                    0
                };
            assert_eq!(s.facts(&scope, None, None).unwrap().len(), expected_facts);
            assert_eq!(s.chunks(&scope, None).unwrap().len(), chapter as usize);
            let pack = retrieve::retrieve(
                &s,
                &scope,
                "Flight",
                std::slice::from_ref(&e.id),
                &RetrieveOpts {
                    budget_chars: 1_000_000,
                    fts_limit: 1000,
                    expand_hops: 1,
                },
            )
            .unwrap();
            assert_eq!(pack.facts.len(), expected_facts);
            assert_eq!(pack.chunks.len(), chapter as usize);
            assert!(pack
                .chunks
                .iter()
                .all(|chunk| chunk.position.chapter <= chapter));
            assert!(pack
                .facts
                .iter()
                .all(|fact| fact.revealed_at.chapter <= chapter
                    || matches!(&scope, Scope::Drafter { .. })
                        && plants.contains(&fact.id.as_str().to_string())));
            assert!(s.notebook(&scope).unwrap().is_empty());
        }
    }
}
