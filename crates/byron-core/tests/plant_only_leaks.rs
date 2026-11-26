//! Dedicated PlantOnly lane leak property tests (issue #72).
//!
//! Proves across random bounds, random plan trees carrying `facts_to_plant`,
//! and all non-Author scopes (`Reader`, `Translator`, `Drafter`) that:
//! 1. Only explicitly listed `plant` fact IDs cross `upto` in `Scope::Drafter`.
//! 2. `Scope::Reader` and `Scope::Translator` NEVER admit `PlantOnly` facts,
//!    even when a `PlanNode` lists them in `facts_to_plant`.
//! 3. Planting a future fact NEVER unlocks its subject's unrevealed aliases,
//!    future prose chunks, entity notes, notebook entries, or non-planted
//!    future facts.

use byron_core::*;
use proptest::prelude::*;

proptest! {
    #![proptest_config(ProptestConfig::with_cases(48))]
    #[test]
    fn plant_only_lane_never_leaks_to_reader_translator_or_unplanted_drafter(
        upto in 1u32..40,
        future_count in 2usize..12,
        plant_mask in prop::collection::vec(any::<bool>(), 12),
    ) {
        let store = Store::open_memory().unwrap();
        let ent = EntityId::from_string("ent_plant");
        store.upsert_entity(&Entity {
            id: ent.clone(),
            kind: EntityKind::Character,
            canonical: "CANARY_CANONICAL_SECRET".into(),
            notes: "CANARY_ENTITY_NOTE".into(),
        }).unwrap();
        store.capture_note("CANARY_NOTEBOOK_SECRET").unwrap();
        store.upsert_alias(&Alias {
            id: AliasId::from_string("al_early"),
            entity: ent.clone(),
            name: "KnownName".into(),
            known_from: Position::new(1, 1, 1),
            known_until: None,
            register: None,
        }).unwrap();
        store.upsert_alias(&Alias {
            id: AliasId::from_string("al_future"),
            entity: ent.clone(),
            name: "CANARY_FUTURE_ALIAS".into(),
            known_from: Position::new(1, upto + 5, 1),
            known_until: None,
            register: None,
        }).unwrap();

        // Future scene past `upto`.
        let future_sc = Scene {
            id: SceneId::from_string("sc_future"),
            position: Position::new(1, upto + 5, 1),
            title: "Future Reveal".into(),
            text: "CANARY_FUTURE_PROSE mentioning CANARY_FUTURE_ALIAS.".into(),
            status: SceneStatus::Written,
        };
        store.upsert_scene(&future_sc).unwrap();
        let chunks = chunker::rechunk_scene(&store, &future_sc).unwrap();
        chunker::tag_chunk_entity(&store, &chunks[0], &ent).unwrap();

        let mut planted_ids = Vec::new();
        let mut unplanted_ids = Vec::new();
        for idx in 0..future_count {
            let fid = FactId::from_string(format!("f_future_{idx}"));
            let is_planted = plant_mask[idx % plant_mask.len()];
            store.insert_fact(&Fact {
                id: fid.clone(),
                subject: ent.clone(),
                predicate: "secret".into(),
                object: FactObject::Literal(format!("FUTURE_VAL_{idx}")),
                true_from: Position::new(1, 1, 1),
                true_until: None,
                revealed_at: Position::new(1, upto + 1 + idx as u32, 1),
                known_by: vec![],
                provenance: Provenance::Author,
                confidence: Confidence::Asserted,
                note: "CANARY_CITATION".into(),
                when: None,
            }).unwrap();
            if is_planted {
                planted_ids.push(fid);
            } else {
                unplanted_ids.push(fid);
            }
        }

        // Plan node explicitly lists `planted_ids` in `facts_to_plant`.
        store.insert_node(&PlanNode {
            id: NodeId::from_string("node_plant"),
            parent: None,
            order: 0,
            label: "Planting Chapter".into(),
            span: (Position::new(1, 1, 1), Some(Position::new(1, upto + 1, 1))),
            summary: "CANARY_PLAN_SUMMARY".into(),
            synopsis: Some("Reader-safe synopsis.".into()),
            synopsis_provenance: Some(Provenance::Author),
            threads: vec![],
            facts_to_establish: vec![],
            facts_to_plant: planted_ids.clone(),
            status: NodeStatus::Planned,
        }).unwrap();

        let bound = Position::end_of_chapter(1, upto);
        let reader = Scope::Reader { upto: bound };
        let translator = Scope::Translator { upto: bound, redact: Redaction::default() };
        let drafter = Scope::Drafter {
            upto: bound,
            plant: planted_ids.iter().map(|f| f.0.clone()).collect(),
        };

        // 1. Reader & Translator NEVER see ANY planted or unplanted future fact.
        for scope in [&reader, &translator] {
            let visible = store.facts(scope, None, None).unwrap();
            prop_assert!(visible.is_empty(), "Reader/Translator saw future/planted facts: {visible:?}");
            let nodes = store.nodes(scope, None).unwrap();
            prop_assert!(nodes.iter().all(|n| n.facts_to_plant.is_empty() && n.summary.is_empty()));
        }

        // 2. Drafter sees EXACTLY planted_ids and NEVER unplanted_ids, future aliases,
        //    future prose, entity notes, or notebook entries.
        let d_facts = store.facts(&drafter, None, None).unwrap();
        for pid in &planted_ids {
            prop_assert!(d_facts.iter().any(|f| &f.id == pid));
        }
        for uid in &unplanted_ids {
            prop_assert!(!d_facts.iter().any(|f| &f.id == uid), "unplanted fact {uid} leaked into Drafter");
        }
        prop_assert!(store.aliases(&drafter, None).unwrap().iter().all(|a| !a.name.contains("CANARY")));
        prop_assert!(store.chunks(&drafter, None).unwrap().is_empty());
        prop_assert!(store.notebook(&drafter).unwrap().is_empty());
        prop_assert!(store.entities(&drafter, None).unwrap().iter().all(|e| e.notes.is_empty()));
    }
}
