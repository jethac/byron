//! Scope leak tests: the TDD §4.1 contract exercised end-to-end through the
//! store. These are the property tests the whole product depends on.

use byron_core::repo::queue::ProposalStatus;
use byron_core::testkit;
use byron_core::*;

fn pos(b: u16, c: u32, s: u16) -> Position {
    Position {
        book: b,
        chapter: c,
        scene: s,
        para: None,
    }
}

fn reader(c: u32, s: u16) -> Scope {
    Scope::Reader { upto: pos(1, c, s) }
}

#[test]
fn position_roundtrip_and_order() {
    let p = pos(2, 14, 3);
    assert_eq!(p.to_string(), "2.14.3");
    assert_eq!(Position::parse("2.14.3").unwrap(), p);
    assert_eq!(Position::parse("14.3").unwrap(), pos(1, 14, 3));
    // zero-padded sort keys give lexicographic == semantic order
    assert!(pos(1, 2, 9).sort_key() < pos(1, 10, 1).sort_key());
    // para-absent sorts before its para children
    let mut with_para = pos(1, 2, 9);
    with_para.para = Some(1);
    assert!(pos(1, 2, 9) < with_para);
    assert!(pos(1, 2, 9).sort_key() < with_para.sort_key());
}

#[test]
fn facts_gate_on_revealed_clock_not_true_clock() {
    let store = Store::open_memory().unwrap();
    let f = testkit::build(&store).unwrap();

    // At ch2 the secret-identity fact is story-true (true_from 1.1.1) but
    // not yet revealed (revealed_at 1.3.1): reader must NOT see it.
    let r2 = reader(2, 1);
    let facts = store.facts(&r2, Some(&f.alice), None).unwrap();
    assert_eq!(facts.len(), 1);
    assert_eq!(facts[0].predicate, "occupation");

    // At ch3 it is revealed.
    let r3 = reader(3, 2);
    let facts = store.facts(&r3, Some(&f.alice), None).unwrap();
    assert_eq!(facts.len(), 2);

    // Author sees all.
    let facts = store.facts(&Scope::Author, Some(&f.alice), None).unwrap();
    assert_eq!(facts.len(), 2);
}

#[test]
fn proposed_facts_never_leave_non_author_scope() {
    let store = Store::open_memory().unwrap();
    let f = testkit::build(&store).unwrap();
    store
        .insert_fact(&Fact {
            id: FactId::new(),
            subject: f.alice.clone(),
            predicate: "hair".into(),
            object: FactObject::Literal("red".into()),
            true_from: pos(1, 1, 1),
            true_until: None,
            revealed_at: pos(1, 1, 1),
            known_by: vec![],
            provenance: Provenance::Extracted {
                model: "m".into(),
                chunk: None,
            },
            confidence: Confidence::Proposed,
            note: String::new(),
            when: None,
        })
        .unwrap();
    let r9 = reader(9, 9);
    assert!(store
        .facts(&r9, Some(&f.alice), None)
        .unwrap()
        .iter()
        .all(|x| x.confidence != Confidence::Proposed));
    assert!(store
        .facts(&Scope::Author, Some(&f.alice), None)
        .unwrap()
        .iter()
        .any(|x| x.confidence == Confidence::Proposed));
}

#[test]
fn drafter_plant_lane() {
    let store = Store::open_memory().unwrap();
    let f = testkit::build(&store).unwrap();
    // Plant the secret-identity fact for a drafter at ch1.
    let secret = store
        .facts(&Scope::Author, Some(&f.alice), None)
        .unwrap()
        .into_iter()
        .find(|x| x.predicate == "is_secretly")
        .unwrap();
    let d = Scope::Drafter {
        upto: pos(1, 1, 5),
        plant: vec![secret.id.as_str().to_string()],
    };
    let preds: Vec<_> = store
        .facts(&d, Some(&f.alice), None)
        .unwrap()
        .into_iter()
        .map(|x| x.predicate)
        .collect();
    assert!(preds.contains(&"is_secretly".to_string()));
    assert!(preds.contains(&"occupation".to_string()));
    // Same scope without the plant: no secret.
    let d0 = Scope::Drafter {
        upto: pos(1, 1, 5),
        plant: vec![],
    };
    assert!(store
        .facts(&d0, Some(&f.alice), None)
        .unwrap()
        .iter()
        .all(|x| x.predicate != "is_secretly"));
}

#[test]
fn aliases_follow_known_from() {
    let store = Store::open_memory().unwrap();
    let f = testkit::build(&store).unwrap();
    let r1 = reader(1, 2);
    let a = store.alias_at(&f.alice, &r1).unwrap().unwrap();
    assert_eq!(a.name, "Alice");
    let r4 = reader(4, 1);
    let a = store.alias_at(&f.alice, &r4).unwrap().unwrap();
    assert_eq!(a.name, "Captain Vane");
}

#[test]
fn reveal_gate_and_genericise() {
    let store = Store::open_memory().unwrap();
    let _f = testkit::build(&store).unwrap();
    let r1 = reader(1, 2);
    let spoilers = reveal::gate(&store, &r1, "Captain Vane watched Alice work.").unwrap();
    assert!(spoilers.iter().any(|s| s.found == "Captain Vane"));
    let out = reveal::genericise(&store, &r1, "Captain Vane watched Alice work.").unwrap();
    assert!(out.contains("the stranger"), "{out}");
    assert!(out.contains("Alice"));
    assert!(!out.contains("Captain Vane"));
    // Author scope: no gating.
    let out = reveal::genericise(&store, &Scope::Author, "Captain Vane watched.").unwrap();
    assert!(out.contains("Captain Vane"));
}

#[test]
fn bunnies_have_no_position_and_no_scope() {
    let store = Store::open_memory().unwrap();
    let f = testkit::build(&store).unwrap();
    let mut bunny = Thread::new_bunny("maybe a ghost?", "idea only");
    assert!(bunny.opened_at.is_none());
    store.upsert_thread(&bunny).unwrap();
    // Non-Author scopes can never satisfy a position predicate on a bunny.
    for scope in [
        reader(9, 9),
        Scope::Drafter {
            upto: pos(9, 9, 9),
            plant: vec![],
        },
    ] {
        let ts = store.threads(&scope, true).unwrap();
        assert!(ts.iter().all(|t| t.status != ThreadStatus::Bunny));
    }
    // The Author sees the hutch.
    let ts = store.threads(&Scope::Author, true).unwrap();
    assert!(ts.iter().any(|t| t.status == ThreadStatus::Bunny));
    // promote -> now visible
    bunny.promote(pos(1, 1, 1));
    store.upsert_thread(&bunny).unwrap();
    let ts = store.threads(&reader(2, 1), true).unwrap();
    assert!(ts.iter().any(|t| t.id == bunny.id));
    let _ = f;
}

#[test]
fn notebook_fields_never_selected_for_non_author() {
    let store = Store::open_memory().unwrap();
    let f = testkit::build(&store).unwrap();
    let r9 = reader(9, 9);
    let e = store.entity(&f.alice, &r9).unwrap().unwrap();
    assert!(e.notes.is_empty(), "notes leaked: {}", e.notes);
    let e = store.entity(&f.alice, &Scope::Author).unwrap().unwrap();
    assert_eq!(e.notes, "protagonist; secret identity");
    // Thread notes same treatment.
    let t = store.threads(&r9, true).unwrap();
    assert!(t.iter().all(|x| x.notes.is_empty()));
}

#[test]
fn translator_redaction_omit_kinds() {
    let store = Store::open_memory().unwrap();
    let f = testkit::build(&store).unwrap();
    let redact = Redaction {
        omit_entity_kinds: vec![EntityKind::Place],
        ..Default::default()
    };
    let t = Scope::Translator {
        upto: pos(1, 9, 9),
        redact,
    };
    let ents = store.entities(&t, None).unwrap();
    assert!(ents.iter().all(|e| e.kind != EntityKind::Place));
    assert!(ents.iter().any(|e| e.id == f.alice));
}

#[test]
fn scenes_rechunk_stable_ids() {
    let store = Store::open_memory().unwrap();
    let f = testkit::build(&store).unwrap();
    let before = store.chunk_ids_for_scene(&f.scene1).unwrap();
    // Re-save identical text -> identical ids.
    let scene = store.scene(&f.scene1).unwrap().unwrap();
    let after = byron_core::chunker::rechunk_scene(&store, &scene).unwrap();
    assert_eq!(before, after);
}

#[test]
fn chunk_fts_is_scoped() {
    let store = Store::open_memory().unwrap();
    let f = testkit::build(&store).unwrap();
    let hits = store.search_chunks(&reader(1, 5), "\"Alice\"", 10).unwrap();
    assert!(!hits.is_empty());
    let hits_late = store
        .search_chunks(&reader(4, 1), "\"Captain Vane\"", 10)
        .unwrap();
    assert!(!hits_late.is_empty());
    // ch2 reader: scene2 (pos 1.3.1) is beyond upto=1.2.x -> no hit
    let hits_early = store
        .search_chunks(&reader(2, 1), "\"Captain Vane\"", 10)
        .unwrap();
    assert!(hits_early.is_empty());
    let _ = f;
}

#[test]
fn markers_gate_notes_by_visibility() {
    let store = Store::open_memory().unwrap();
    let f = testkit::build(&store).unwrap();
    let chunk = store.chunk_ids_for_scene(&f.scene1).unwrap().remove(0);
    let m = Marker {
        id: MarkerId::new(),
        span: Span {
            chunk: chunk.clone(),
            byte_start: 0,
            byte_end: 5,
        },
        position: pos(1, 1, 1),
        kind: MarkerKind::Foreshadow,
        thread: Some(f.thread_debt.clone()),
        fact: None,
        note: "she is lying about the debt".into(),
        note_visibility: NoteVisibility::Author,
    };
    store.insert_marker(&m).unwrap();
    let r9 = reader(9, 9);
    let got = store.markers(&r9, None).unwrap();
    assert!(got.iter().all(|x| x.note.is_empty()));
    let got = store.markers(&Scope::Author, None).unwrap();
    assert!(got.iter().any(|x| x.note.contains("lying")));
}

#[test]
fn voice_phases_reject_overlap_and_strip_system_prompt() {
    let store = Store::open_memory().unwrap();
    let f = testkit::build(&store).unwrap();
    let mut card: CharacterCardData = Default::default();
    card.insert(
        "system_prompt".into(),
        serde_json::json!("SECRET direction"),
    );
    card.insert("description".into(), serde_json::json!("deckhand voice"));
    let ph = VoicePhase {
        id: PhaseId::new(),
        entity: f.alice.clone(),
        label: "as deckhand".into(),
        from: pos(1, 1, 1),
        until: Some(pos(1, 5, 1)),
        card: card.clone(),
        examples_from_prose: false,
    };
    store.upsert_phase(&ph).unwrap();
    // Overlapping -> rejected
    let mut bad = ph.clone();
    bad.id = PhaseId::new();
    bad.from = pos(1, 2, 1);
    assert!(store.upsert_phase(&bad).is_err());
    // Translator scope strips system_prompt.
    let t = Scope::Translator {
        upto: pos(1, 9, 9),
        redact: Redaction::default(),
    };
    let phases = store.phases(&t, Some(&f.alice)).unwrap();
    assert!(phases[0].card.get("system_prompt").is_none());
    assert!(phases[0].card.get("description").is_some());
    // Author keeps it.
    let phases = store.phases(&Scope::Author, Some(&f.alice)).unwrap();
    assert!(phases[0].card.get("system_prompt").is_some());
}

#[test]
fn plan_nodes_span_containment_and_summary_gate() {
    let store = Store::open_memory().unwrap();
    let root = PlanNode {
        id: NodeId::new(),
        parent: None,
        order: 0,
        label: "book 1".into(),
        span: (pos(1, 1, 1), Some(pos(1, 10, 1))),
        summary: "secret: Alice is Vane".into(),
        synopsis: Some("Alice arrives in port".into()),
        synopsis_provenance: Some(Provenance::Author),
        threads: vec![],
        facts_to_establish: vec![],
        facts_to_plant: vec![],
        status: NodeStatus::Planned,
    };
    store.insert_node(&root).unwrap();
    // child escaping parent span -> rejected
    let bad = PlanNode {
        id: NodeId::new(),
        parent: Some(root.id.clone()),
        order: 0,
        label: "rogue".into(),
        span: (pos(2, 1, 1), None),
        summary: String::new(),
        synopsis: None,
        synopsis_provenance: None,
        threads: vec![],
        facts_to_establish: vec![],
        facts_to_plant: vec![],
        status: NodeStatus::Planned,
    };
    assert!(store.insert_node(&bad).is_err());
    let ok = PlanNode {
        span: (pos(1, 3, 1), Some(pos(1, 4, 1))),
        ..bad
    };
    store.insert_node(&ok).unwrap();
    // reader scope: summary blanked, synopsis present
    let r = reader(9, 9);
    let nodes = store.nodes(&r, None).unwrap();
    assert!(nodes.iter().all(|n| n.summary.is_empty()));
    assert_eq!(nodes[0].synopsis.as_deref(), Some("Alice arrives in port"));
}

#[test]
fn proposals_decide_exactly_once() {
    let store = Store::open_memory().unwrap();
    testkit::build(&store).unwrap();
    let id = store
        .insert_proposal("fact", &serde_json::json!({"predicate": "eyes"}), 0.9)
        .unwrap();
    assert!(store
        .decide_proposal(&id, ProposalStatus::Accepted)
        .unwrap());
    // second decision fails — no re-emission
    assert!(!store
        .decide_proposal(&id, ProposalStatus::Rejected)
        .unwrap());
}

#[test]
fn chapter_reorder_rewrites_positions() {
    let store = Store::open_memory().unwrap();
    let f = testkit::build(&store).unwrap();
    store.reorder_chapters(1, &[(1, 2), (3, 1)]).unwrap();
    // scene at old ch1 is now ch2; scene2 at old ch3 -> ch1
    let s1 = store.scene(&f.scene1).unwrap().unwrap();
    let s2 = store.scene(&f.scene2).unwrap().unwrap();
    assert_eq!(s1.position.chapter, 2);
    assert_eq!(s2.position.chapter, 1);
    // and the reveal gate moved the secret reveal with it: at reader 1.5.x
    // the secret fact (old revealed 1.3.1 -> new 1.1.1) is now visible
    let facts = store.facts(&reader(1, 5), Some(&f.alice), None).unwrap();
    assert!(facts.iter().any(|x| x.predicate == "is_secretly"));
}
