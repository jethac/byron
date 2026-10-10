//! Checker behavior tests (issue #36, TDD §6). Seeded worlds, true
//! negatives, repeated-run determinism, scope-safety, and range/toggles.

use byron_core::checker::{
    check, check_range, check_with, CheckOpts, RULE_CONTRADICTION, RULE_DROPPED_THREAD,
    RULE_EARLY_REVEAL, RULE_MISSED_BEAT, RULE_OVERDUE_PAYOFF,
};
use byron_core::*;
use model::{Confidence, FactObject, Provenance, Severity};

fn pos(b: u16, c: u32, s: u16) -> Position {
    Position {
        book: b,
        chapter: c,
        scene: s,
        para: None,
    }
}

fn para_pos(b: u16, c: u32, s: u16, p: u32) -> Position {
    Position::para_pos(b, c, s, p)
}

fn reader(c: u32, s: u16) -> Scope {
    Scope::Reader { upto: pos(1, c, s) }
}

fn author() -> Scope {
    Scope::Author
}

/// Deterministic ids for a small fixture so findings are comparable.
fn fixed_id(prefix: &str, n: u8) -> String {
    format!("{prefix}_{n:04}")
}

struct World {
    alice: EntityId,
    bob: EntityId,
    scene1: SceneId,
    scene2: SceneId,
}

/// Two scenes: arrival (1.1.1) and unmasking (1.3.1). Alias "Captain Vane"
/// becomes known at 1.3.1. No facts, threads, or plan nodes.
fn seed_base(store: &Store) -> World {
    let alice = EntityId::from_string(fixed_id("ent", 1));
    let bob = EntityId::from_string(fixed_id("ent", 2));
    store
        .upsert_entity(&Entity {
            id: alice.clone(),
            kind: EntityKind::Character,
            canonical: "Alice Vane".into(),
            notes: "secret notebook:alice-only".into(),
        })
        .unwrap();
    store
        .upsert_entity(&Entity {
            id: bob.clone(),
            kind: EntityKind::Character,
            canonical: "Bob".into(),
            notes: String::new(),
        })
        .unwrap();
    // "Bob" is carried by an alias identical to the canonical name, so the
    // canonical-unrevealed rule stays quiet about it in these fixtures.
    store
        .upsert_alias(&Alias {
            id: AliasId::from_string(fixed_id("alias", 3)),
            entity: bob.clone(),
            name: "Bob".into(),
            known_from: pos(1, 1, 1),
            known_until: None,
            register: None,
        })
        .unwrap();
    store
        .upsert_alias(&Alias {
            id: AliasId::from_string(fixed_id("alias", 1)),
            entity: alice.clone(),
            name: "Alice".into(),
            known_from: pos(1, 1, 1),
            known_until: None,
            register: None,
        })
        .unwrap();
    store
        .upsert_alias(&Alias {
            id: AliasId::from_string(fixed_id("alias", 2)),
            entity: alice.clone(),
            name: "Captain Vane".into(),
            known_from: pos(1, 3, 1),
            known_until: None,
            register: None,
        })
        .unwrap();

    let scene1 = SceneId::from_string(fixed_id("scene", 1));
    store
        .upsert_scene(&Scene {
            id: scene1.clone(),
            position: pos(1, 1, 1),
            title: "Arrival".into(),
            text: String::new(),
            status: SceneStatus::Written,
        })
        .unwrap();
    store
        .save_scene_text(&scene1, "\"Captain Vane,\" said the stranger early.")
        .unwrap();
    let scene2 = SceneId::from_string(fixed_id("scene", 2));
    store
        .upsert_scene(&Scene {
            id: scene2.clone(),
            position: pos(1, 3, 1),
            title: "Unmasking".into(),
            text: String::new(),
            status: SceneStatus::Written,
        })
        .unwrap();
    store
        .save_scene_text(&scene2, "\"Captain Vane,\" Bob breathed at last.")
        .unwrap();
    World {
        alice,
        bob,
        scene1,
        scene2,
    }
}

fn fact(
    id: &str,
    subject: &EntityId,
    predicate: &str,
    object: FactObject,
    true_from: Position,
    true_until: Option<Position>,
    revealed_at: Position,
) -> Fact {
    Fact {
        id: FactId::from_string(id),
        subject: subject.clone(),
        predicate: predicate.into(),
        object,
        true_from,
        true_until,
        revealed_at,
        known_by: vec![],
        provenance: Provenance::Author,
        confidence: Confidence::Asserted,
        note: String::new(),
        when: None,
    }
}

// ---------- early reveal ----------

#[test]
fn early_reveal_fires_on_alias_mentioned_before_known_from() {
    let store = Store::open_memory().unwrap();
    let w = seed_base(&store);
    let findings = check(&store, &author()).unwrap();
    let hits: Vec<_> = findings
        .iter()
        .filter(|f| f.rule == RULE_EARLY_REVEAL)
        .collect();
    assert_eq!(hits.len(), 1, "{findings:#?}");
    let f = hits[0];
    assert_eq!(f.severity, Severity::Error);
    // The mention sits in scene1's first chunk at 1.1.1.1.
    assert_eq!(f.position, Some(para_pos(1, 1, 1, 1)));
    let span = f.span.as_ref().unwrap();
    assert_eq!(span.chunk, store.chunk_ids_for_scene(&w.scene1).unwrap()[0]);
    assert!(span.byte_end > span.byte_start);
    let text = store.chunk(&span.chunk).unwrap().unwrap().text;
    assert_eq!(&text[span.byte_start..span.byte_end], "Captain Vane");
    // Message names the spoiler and the position; evidence cites the chunk.
    assert!(f.message.contains("Captain Vane"), "{}", f.message);
    assert!(f
        .evidence
        .iter()
        .any(|e| matches!(e, EvidenceRef::Chunk(c) if c.as_str() == span.chunk.as_str())));
}

#[test]
fn early_reveal_true_negatives() {
    let store = Store::open_memory().unwrap();
    seed_base(&store);
    // Scene2 (1.3.1) is exactly where "Captain Vane" becomes known: the
    // mention there is legitimate. Only the scene1 mention is a finding.
    let findings = check(&store, &author()).unwrap();
    assert!(findings
        .iter()
        .filter(|f| f.rule == RULE_EARLY_REVEAL)
        .all(|f| f.position != Some(para_pos(1, 3, 1, 1))));

    // A world where the alias covers the whole mention range: no findings.
    let store2 = Store::open_memory().unwrap();
    let ent = EntityId::from_string("ent_0001");
    store2
        .upsert_entity(&Entity {
            id: ent.clone(),
            kind: EntityKind::Place,
            canonical: "The Gilded Eel".into(),
            notes: String::new(),
        })
        .unwrap();
    store2
        .upsert_alias(&Alias {
            id: AliasId::from_string("alias_0001"),
            entity: ent.clone(),
            name: "The Gilded Eel".into(),
            known_from: pos(1, 1, 1),
            known_until: None,
            register: None,
        })
        .unwrap();
    let scene = SceneId::from_string("scene_0001");
    store2
        .upsert_scene(&Scene {
            id: scene.clone(),
            position: pos(1, 1, 1),
            title: "Tavern".into(),
            text: String::new(),
            status: SceneStatus::Written,
        })
        .unwrap();
    store2
        .save_scene_text(&scene, "The Gilded Eel smelled of tar.")
        .unwrap();
    let findings = check(&store2, &author()).unwrap();
    assert!(findings.is_empty(), "{findings:#?}");
}

#[test]
fn expired_alias_mention_is_not_an_early_reveal() {
    let store = Store::open_memory().unwrap();
    let ent = EntityId::from_string("ent_0001");
    store
        .upsert_entity(&Entity {
            id: ent.clone(),
            kind: EntityKind::Character,
            canonical: "Robin Hallow".into(),
            notes: String::new(),
        })
        .unwrap();
    store
        .upsert_alias(&Alias {
            id: AliasId::from_string("alias_0001"),
            entity: ent.clone(),
            name: "Robin".into(),
            known_from: pos(1, 1, 1),
            known_until: Some(pos(1, 2, 1)),
            register: None,
        })
        .unwrap();
    let scene = SceneId::from_string("scene_0001");
    store
        .upsert_scene(&Scene {
            id: scene.clone(),
            position: pos(1, 3, 1),
            title: "After".into(),
            text: String::new(),
            status: SceneStatus::Written,
        })
        .unwrap();
    // The alias expired at 1.2.1: a character recalling her old callsign —
    // or the canonical name the reader met through it — is not a spoiler.
    store
        .save_scene_text(&scene, "Robin Hallow smiled at the old name: Robin.")
        .unwrap();
    let findings = check(&store, &author()).unwrap();
    assert!(
        findings.iter().all(|f| f.rule != RULE_EARLY_REVEAL),
        "{findings:#?}"
    );

    // A not-yet-known alias on the same world still errors.
    store
        .upsert_alias(&Alias {
            id: AliasId::from_string("alias_0002"),
            entity: ent.clone(),
            name: "The Kestrel".into(),
            known_from: pos(1, 5, 1),
            known_until: None,
            register: None,
        })
        .unwrap();
    store
        .save_scene_text(&scene, "Robin Hallow heard them call her The Kestrel.")
        .unwrap();
    let findings = check(&store, &author()).unwrap();
    let hits: Vec<_> = findings
        .iter()
        .filter(|f| f.rule == RULE_EARLY_REVEAL)
        .collect();
    assert_eq!(hits.len(), 1, "{findings:#?}");
    assert_eq!(hits[0].severity, Severity::Error);
    assert!(
        hits[0].message.contains("The Kestrel"),
        "{}",
        hits[0].message
    );
}

// ---------- dropped thread / overdue payoff ----------

#[test]
fn dropped_thread_fires_past_max_gap() {
    let store = Store::open_memory().unwrap();
    let w = seed_base(&store);
    let thread = ThreadId::from_string("thread_0001");
    store
        .upsert_thread(&Thread {
            id: thread.clone(),
            title: "the debt".into(),
            status: ThreadStatus::Open,
            opened_at: Some(pos(1, 1, 1)),
            paid_at: None,
            max_gap: Some(2),
            load_bearing: false,
            entities: vec![w.alice.clone(), w.bob.clone()],
            notes: "thread-only secret".into(),
        })
        .unwrap();
    // Frontier is scene2 at chapter 3; opened at chapter 1, gap 2 == max_gap,
    // so this is exactly at the limit and must not fire.
    let findings = check(&store, &author()).unwrap();
    assert!(
        findings.iter().all(|f| f.rule != RULE_DROPPED_THREAD),
        "{findings:#?}"
    );

    // One more chapter of prose: gap 3 > 2 -> fires, positioned at the
    // thread's last touch (opened_at here), citing the thread.
    let scene3 = SceneId::from_string("scene_0003");
    store
        .upsert_scene(&Scene {
            id: scene3.clone(),
            position: pos(1, 4, 1),
            title: "Later".into(),
            text: String::new(),
            status: SceneStatus::Written,
        })
        .unwrap();
    store
        .save_scene_text(&scene3, "Time passed; nothing about any debt.")
        .unwrap();
    let findings = check(&store, &author()).unwrap();
    let hits: Vec<_> = findings
        .iter()
        .filter(|f| f.rule == RULE_DROPPED_THREAD)
        .collect();
    assert_eq!(hits.len(), 1, "{findings:#?}");
    assert_eq!(hits[0].severity, Severity::Warning);
    assert_eq!(hits[0].position, Some(pos(1, 1, 1)));
    assert!(hits[0]
        .evidence
        .iter()
        .any(|e| matches!(e, EvidenceRef::Thread(t) if t.as_str() == thread.as_str())));
    // Author scope shows the title; message should use it.
    assert!(hits[0].message.contains("the debt"), "{}", hits[0].message);
}

#[test]
fn dropped_thread_reset_by_marker_and_skips_paid_dropped() {
    let store = Store::open_memory().unwrap();
    let w = seed_base(&store);
    let thread = ThreadId::from_string("thread_0001");
    store
        .upsert_thread(&Thread {
            id: thread.clone(),
            title: "the debt".into(),
            status: ThreadStatus::Open,
            opened_at: Some(pos(1, 1, 1)),
            paid_at: None,
            max_gap: Some(1),
            load_bearing: false,
            entities: vec![],
            notes: String::new(),
        })
        .unwrap();
    // A marker touches the thread in chapter 3 (frontier): gap from last
    // touch is 0 -> no finding.
    let chunk = store.chunk_ids_for_scene(&w.scene2).unwrap().remove(0);
    store
        .insert_marker(&Marker {
            id: MarkerId::from_string("marker_0001"),
            span: Span {
                chunk: chunk.clone(),
                byte_start: 0,
                byte_end: 1,
            },
            position: pos(1, 3, 1),
            kind: MarkerKind::Foreshadow,
            thread: Some(thread.clone()),
            fact: None,
            note: String::new(),
            note_visibility: NoteVisibility::Author,
        })
        .unwrap();
    let findings = check(&store, &author()).unwrap();
    assert!(findings.iter().all(|f| f.rule != RULE_DROPPED_THREAD));

    // Same thread but Paid: never fires regardless of gaps.
    let mut t = store.threads(&author(), true).unwrap().remove(0);
    t.status = ThreadStatus::Paid;
    t.paid_at = Some(pos(1, 3, 1));
    store.upsert_thread(&t).unwrap();
    let findings = check(&store, &author()).unwrap();
    assert!(findings.iter().all(|f| f.rule != RULE_DROPPED_THREAD));
}

#[test]
fn overdue_payoff_fires_past_bounded_plan_span() {
    let store = Store::open_memory().unwrap();
    let w = seed_base(&store);
    let thread = ThreadId::from_string("thread_0001");
    store
        .upsert_thread(&Thread {
            id: thread.clone(),
            title: "the debt".into(),
            status: ThreadStatus::Open,
            opened_at: Some(pos(1, 1, 1)),
            paid_at: None,
            max_gap: None,
            load_bearing: true,
            entities: vec![],
            notes: String::new(),
        })
        .unwrap();
    let node = NodeId::from_string("node_0001");
    store
        .insert_node(&PlanNode {
            id: node.clone(),
            parent: None,
            order: 0,
            label: "act one".into(),
            // Bounded past the current frontier: chunk positions inside a
            // canon position sort after it, so prose at 1.3.1.1 is still
            // within the half-open span ending at 1.4.1.
            span: (pos(1, 1, 1), Some(pos(1, 4, 1))),
            summary: String::new(),
            synopsis: Some("Alice arrives".into()),
            synopsis_provenance: None,
            threads: vec![thread.clone()],
            facts_to_establish: vec![],
            facts_to_plant: vec![],
            status: NodeStatus::Written,
        })
        .unwrap();
    // Frontier (1.3.1.1) is inside the span: not yet overdue.
    let findings = check(&store, &author()).unwrap();
    assert!(
        findings.iter().all(|f| f.rule != RULE_OVERDUE_PAYOFF),
        "{findings:#?}"
    );

    // Extend prose past the act end (chunk 1.4.1.1 > span end 1.4.1).
    let scene3 = SceneId::from_string("scene_0003");
    store
        .upsert_scene(&Scene {
            id: scene3.clone(),
            position: pos(1, 4, 1),
            title: "Later".into(),
            text: String::new(),
            status: SceneStatus::Written,
        })
        .unwrap();
    store
        .save_scene_text(&scene3, "Still no repayment.")
        .unwrap();
    let findings = check(&store, &author()).unwrap();
    let hits: Vec<_> = findings
        .iter()
        .filter(|f| f.rule == RULE_OVERDUE_PAYOFF)
        .collect();
    assert_eq!(hits.len(), 1, "{findings:#?}");
    assert_eq!(hits[0].position, Some(pos(1, 4, 1)));
    assert!(hits[0]
        .evidence
        .iter()
        .any(|e| matches!(e, EvidenceRef::Node(n) if n.as_str() == node.as_str())));

    // Not load-bearing -> no payoff finding.
    let mut t = store.threads(&author(), true).unwrap().remove(0);
    t.load_bearing = false;
    store.upsert_thread(&t).unwrap();
    let findings = check(&store, &author()).unwrap();
    assert!(
        findings.iter().all(|f| f.rule != RULE_OVERDUE_PAYOFF),
        "{findings:#?}"
    );
    let _ = w;
}

// ---------- missed beats ----------

#[test]
fn missed_beat_flags_unestablished_fact_and_satisfied_negatives() {
    let store = Store::open_memory().unwrap();
    seed_base(&store);
    let fact_id = "fact_0001";
    // Established late (revealed 1.4.x, outside the node span 1.1-1.3).
    store
        .insert_fact(&fact(
            fact_id,
            &EntityId::from_string("ent_0001"),
            "homeport",
            FactObject::Literal("Saltmere".into()),
            pos(1, 1, 1),
            None,
            pos(1, 4, 1),
        ))
        .unwrap();
    let node = NodeId::from_string("node_0001");
    store
        .insert_node(&PlanNode {
            id: node.clone(),
            parent: None,
            order: 0,
            label: "opening".into(),
            span: (pos(1, 1, 1), Some(pos(1, 3, 1))),
            summary: String::new(),
            synopsis: None,
            synopsis_provenance: None,
            threads: vec![],
            facts_to_establish: vec![FactId::from_string(fact_id)],
            facts_to_plant: vec![],
            status: NodeStatus::Written,
        })
        .unwrap();
    let findings = check(&store, &author()).unwrap();
    let hits: Vec<_> = findings
        .iter()
        .filter(|f| f.rule == RULE_MISSED_BEAT)
        .collect();
    assert_eq!(hits.len(), 1, "{findings:#?}");
    assert_eq!(hits[0].position, Some(pos(1, 1, 1)));
    assert!(hits[0]
        .evidence
        .iter()
        .any(|e| matches!(e, EvidenceRef::Node(n) if n.as_str() == node.as_str())));
    assert!(hits[0]
        .evidence
        .iter()
        .any(|e| matches!(e, EvidenceRef::Fact(f) if f.as_str() == fact_id)));

    // Move the reveal inside the span -> satisfied, no finding.
    let mut f = store
        .fact(&FactId::from_string(fact_id), &author())
        .unwrap()
        .unwrap();
    f.revealed_at = pos(1, 2, 1);
    store.insert_fact(&f).unwrap();
    let findings = check(&store, &author()).unwrap();
    assert!(
        findings.iter().all(|x| x.rule != RULE_MISSED_BEAT),
        "{findings:#?}"
    );
}

#[test]
fn missed_beat_plant_satisfied_by_marker() {
    let store = Store::open_memory().unwrap();
    let w = seed_base(&store);
    let fact_id = "fact_0001";
    store
        .insert_fact(&fact(
            fact_id,
            &w.alice,
            "owes_bob",
            FactObject::Literal("eleven coins".into()),
            pos(1, 1, 1),
            None,
            pos(1, 9, 9),
        ))
        .unwrap();
    let node = NodeId::from_string("node_0001");
    store
        .insert_node(&PlanNode {
            id: node.clone(),
            parent: None,
            order: 0,
            label: "opening".into(),
            span: (pos(1, 1, 1), Some(pos(1, 3, 1))),
            summary: String::new(),
            synopsis: None,
            synopsis_provenance: None,
            threads: vec![],
            facts_to_establish: vec![],
            facts_to_plant: vec![FactId::from_string(fact_id)],
            status: NodeStatus::Written,
        })
        .unwrap();
    let findings = check(&store, &author()).unwrap();
    assert!(
        findings.iter().any(|f| f.rule == RULE_MISSED_BEAT),
        "{findings:#?}"
    );

    // A marker referencing the fact inside the span plants it.
    let chunk = store.chunk_ids_for_scene(&w.scene1).unwrap().remove(0);
    store
        .insert_marker(&Marker {
            id: MarkerId::from_string("marker_0001"),
            span: Span {
                chunk: chunk.clone(),
                byte_start: 0,
                byte_end: 1,
            },
            position: para_pos(1, 1, 1, 1),
            kind: MarkerKind::Foreshadow,
            thread: None,
            fact: Some(FactId::from_string(fact_id)),
            note: String::new(),
            note_visibility: NoteVisibility::Author,
        })
        .unwrap();
    let findings = check(&store, &author()).unwrap();
    assert!(findings.iter().all(|f| f.rule != RULE_MISSED_BEAT));
}

#[test]
fn missed_beat_skips_nodes_without_prose_in_span() {
    let store = Store::open_memory().unwrap();
    seed_base(&store);
    let fact_id = "fact_0001";
    store
        .insert_fact(&fact(
            fact_id,
            &EntityId::from_string("ent_0001"),
            "homeport",
            FactObject::Literal("Saltmere".into()),
            pos(1, 9, 1),
            None,
            pos(1, 9, 1),
        ))
        .unwrap();
    store
        .insert_node(&PlanNode {
            id: NodeId::from_string("node_0001"),
            parent: None,
            order: 0,
            label: "unwritten future".into(),
            span: (pos(1, 9, 1), Some(pos(1, 10, 1))),
            summary: String::new(),
            synopsis: None,
            synopsis_provenance: None,
            threads: vec![],
            facts_to_establish: vec![FactId::from_string(fact_id)],
            facts_to_plant: vec![],
            status: NodeStatus::Planned,
        })
        .unwrap();
    let findings = check(&store, &author()).unwrap();
    assert!(
        findings.iter().all(|f| f.rule != RULE_MISSED_BEAT),
        "{findings:#?}"
    );
}

// ---------- structured contradictions ----------

#[test]
fn multivalued_predicates_are_not_contradictions() {
    let store = Store::open_memory().unwrap();
    let alice = EntityId::from_string("ent_0001");
    let cutlass = EntityId::from_string("ent_0002");
    let compass = EntityId::from_string("ent_0003");
    let corsairs = EntityId::from_string("ent_0004");
    let freeports = EntityId::from_string("ent_0005");
    for (id, canonical, kind) in [
        (&alice, "Alice", EntityKind::Character),
        (&cutlass, "Cutlass", EntityKind::Object),
        (&compass, "Compass", EntityKind::Object),
        (&corsairs, "The Corsairs", EntityKind::Faction),
        (&freeports, "The Freeports", EntityKind::Faction),
    ] {
        store
            .upsert_entity(&Entity {
                id: id.clone(),
                kind,
                canonical: canonical.into(),
                notes: String::new(),
            })
            .unwrap();
    }
    // One character owning two objects and belonging to two factions, with
    // fully overlapping windows, is legitimate multi-valued canon — not a
    // contradiction — under the default functional-predicate allowlist.
    store
        .insert_fact(&fact(
            "fact_0001",
            &alice,
            "owns",
            FactObject::Entity(cutlass.clone()),
            pos(1, 1, 1),
            None,
            pos(1, 1, 1),
        ))
        .unwrap();
    store
        .insert_fact(&fact(
            "fact_0002",
            &alice,
            "owns",
            FactObject::Entity(compass.clone()),
            pos(1, 1, 1),
            None,
            pos(1, 1, 1),
        ))
        .unwrap();
    store
        .insert_fact(&fact(
            "fact_0003",
            &alice,
            "member_of",
            FactObject::Entity(corsairs.clone()),
            pos(1, 1, 1),
            None,
            pos(1, 1, 1),
        ))
        .unwrap();
    store
        .insert_fact(&fact(
            "fact_0004",
            &alice,
            "member_of",
            FactObject::Entity(freeports.clone()),
            pos(1, 1, 1),
            None,
            pos(1, 1, 1),
        ))
        .unwrap();
    let findings = check(&store, &author()).unwrap();
    assert!(
        findings.iter().all(|f| f.rule != RULE_CONTRADICTION),
        "{findings:#?}"
    );
}

#[test]
fn contradiction_fires_on_overlapping_windows_conflicting_objects() {
    let store = Store::open_memory().unwrap();
    let alice = EntityId::from_string("ent_0001");
    store
        .upsert_entity(&Entity {
            id: alice.clone(),
            kind: EntityKind::Character,
            canonical: "Alice".into(),
            notes: String::new(),
        })
        .unwrap();
    store
        .insert_fact(&fact(
            "fact_0001",
            &alice,
            "status",
            FactObject::Literal("deckhand".into()),
            pos(1, 1, 1),
            None,
            pos(1, 1, 1),
        ))
        .unwrap();
    store
        .insert_fact(&fact(
            "fact_0002",
            &alice,
            "status",
            FactObject::Literal("smuggler".into()),
            pos(1, 2, 1),
            None,
            pos(1, 2, 1),
        ))
        .unwrap();
    let findings = check(&store, &author()).unwrap();
    let hits: Vec<_> = findings
        .iter()
        .filter(|f| f.rule == RULE_CONTRADICTION)
        .collect();
    assert_eq!(hits.len(), 1, "{findings:#?}");
    assert_eq!(hits[0].severity, Severity::Error);
    assert_eq!(hits[0].position, Some(pos(1, 2, 1)));
    let ids: Vec<_> = hits[0]
        .evidence
        .iter()
        .filter_map(|e| match e {
            EvidenceRef::Fact(f) => Some(f.as_str().to_string()),
            _ => None,
        })
        .collect();
    assert_eq!(ids, vec!["fact_0001", "fact_0002"]);
    assert!(hits[0].message.contains("status"));
}

#[test]
fn contradiction_true_negatives() {
    let store = Store::open_memory().unwrap();
    let alice = EntityId::from_string("ent_0001");
    store
        .upsert_entity(&Entity {
            id: alice.clone(),
            kind: EntityKind::Character,
            canonical: "Alice".into(),
            notes: String::new(),
        })
        .unwrap();
    // Disjoint truth windows on a functional predicate: a deliberate change
    // over time, not a conflict.
    store
        .insert_fact(&fact(
            "fact_0001",
            &alice,
            "status",
            FactObject::Literal("deckhand".into()),
            pos(1, 1, 1),
            Some(pos(1, 3, 1)),
            pos(1, 1, 1),
        ))
        .unwrap();
    store
        .insert_fact(&fact(
            "fact_0002",
            &alice,
            "status",
            FactObject::Literal("captain".into()),
            pos(1, 3, 1),
            None,
            pos(1, 3, 1),
        ))
        .unwrap();
    let bob = EntityId::from_string("ent_0002");
    store
        .upsert_entity(&Entity {
            id: bob.clone(),
            kind: EntityKind::Character,
            canonical: "Bob".into(),
            notes: String::new(),
        })
        .unwrap();
    store
        .insert_fact(&fact(
            "fact_0003",
            &bob,
            "status",
            FactObject::Literal("deckhand".into()),
            pos(1, 1, 1),
            None,
            pos(1, 1, 1),
        ))
        .unwrap();
    // Disputed fact pair on a functional predicate with overlapping
    // windows: the author already flagged it; not re-reported.
    let mut disputed = fact(
        "fact_0004",
        &alice,
        "age",
        FactObject::Literal("34".into()),
        pos(1, 1, 1),
        None,
        pos(1, 1, 1),
    );
    disputed.confidence = Confidence::Disputed;
    store.insert_fact(&disputed).unwrap();
    store
        .insert_fact(&fact(
            "fact_0005",
            &alice,
            "age",
            FactObject::Literal("35".into()),
            pos(1, 1, 1),
            None,
            pos(1, 1, 1),
        ))
        .unwrap();
    // Same object, overlapping windows: no conflict.
    store
        .insert_fact(&fact(
            "fact_0006",
            &alice,
            "alive",
            FactObject::Literal("true".into()),
            pos(1, 1, 1),
            None,
            pos(1, 1, 1),
        ))
        .unwrap();
    store
        .insert_fact(&fact(
            "fact_0007",
            &alice,
            "alive",
            FactObject::Literal("  true ".into()),
            pos(1, 2, 1),
            None,
            pos(1, 2, 1),
        ))
        .unwrap();
    let findings = check(&store, &author()).unwrap();
    assert!(
        findings.iter().all(|f| f.rule != RULE_CONTRADICTION),
        "{findings:#?}"
    );
}

/// A predicate the author declares functional for a run is compared even
/// though it is not in the built-in defaults — and left alone otherwise.
#[test]
fn custom_functional_predicate_is_configurable() {
    let store = Store::open_memory().unwrap();
    let alice = EntityId::from_string("ent_0001");
    store
        .upsert_entity(&Entity {
            id: alice.clone(),
            kind: EntityKind::Character,
            canonical: "Alice".into(),
            notes: String::new(),
        })
        .unwrap();
    store
        .insert_fact(&fact(
            "fact_0001",
            &alice,
            "homeport",
            FactObject::Literal("Saltmere".into()),
            pos(1, 1, 1),
            None,
            pos(1, 1, 1),
        ))
        .unwrap();
    store
        .insert_fact(&fact(
            "fact_0002",
            &alice,
            "homeport",
            FactObject::Literal("Kess".into()),
            pos(1, 2, 1),
            None,
            pos(1, 2, 1),
        ))
        .unwrap();
    // Default run: "homeport" is not functional -> no contradiction.
    let findings = check(&store, &author()).unwrap();
    assert!(
        findings.iter().all(|f| f.rule != RULE_CONTRADICTION),
        "{findings:#?}"
    );
    // Run with "homeport" in the allowlist: the overlapping windows and
    // different objects are reported.
    let findings = check_with(
        &store,
        &author(),
        &CheckOpts {
            functional_predicates: vec!["homeport".to_string()],
            ..Default::default()
        },
    )
    .unwrap();
    let hits: Vec<_> = findings
        .iter()
        .filter(|f| f.rule == RULE_CONTRADICTION)
        .collect();
    assert_eq!(hits.len(), 1, "{findings:#?}");
    assert!(hits[0].message.contains("homeport"), "{}", hits[0].message);
}

/// Book boundaries are one chapter of reading distance, not billions: a
/// thread opened in the last observed chapter of book 1 stays quiet across
/// the start of book 2, while a genuinely long same-book silence fires.
#[test]
fn dropped_thread_cross_book_boundary_is_not_spurious() {
    let store = Store::open_memory().unwrap();
    for (b, c) in [(1u16, 1u32), (1, 2), (1, 3), (2, 1)] {
        let scene = SceneId::from_string(format!("scene_{b}_{c}"));
        store
            .upsert_scene(&Scene {
                id: scene.clone(),
                position: pos(b, c, 1),
                title: format!("s{b}.{c}"),
                text: String::new(),
                status: SceneStatus::Written,
            })
            .unwrap();
        store.save_scene_text(&scene, "Prose continues.").unwrap();
    }
    let thread = ThreadId::from_string("thread_0001");
    store
        .upsert_thread(&Thread {
            id: thread.clone(),
            title: "the debt".into(),
            status: ThreadStatus::Open,
            opened_at: Some(pos(1, 3, 1)),
            paid_at: None,
            max_gap: Some(3),
            load_bearing: false,
            entities: vec![],
            notes: String::new(),
        })
        .unwrap();
    // Opened in book 1's last observed chapter (3), frontier at 2.1: exactly
    // one chapter of reading distance (1 <= max_gap) -> not dropped.
    let findings = check(&store, &author()).unwrap();
    assert!(
        findings.iter().all(|f| f.rule != RULE_DROPPED_THREAD),
        "{findings:#?}"
    );

    // Opened in book 1 chapter 1 instead: (3 - 1) + 1 = 3 observed chapter
    // starts lie between 1.1 and the 2.1 frontier (1.2, 1.3, 2.1) — the
    // same number a same-book 1.1..2.1-equivalent span would give. With
    // max_gap 2 that is a real drop with a grounded count.
    let mut t = store.threads(&author(), true).unwrap().remove(0);
    t.opened_at = Some(pos(1, 1, 1));
    t.max_gap = Some(2);
    store.upsert_thread(&t).unwrap();
    let findings = check(&store, &author()).unwrap();
    let hits: Vec<_> = findings
        .iter()
        .filter(|f| f.rule == RULE_DROPPED_THREAD)
        .collect();
    assert_eq!(hits.len(), 1, "{findings:#?}");
    assert!(
        hits[0].message.contains("3 chapters"),
        "{}",
        hits[0].message
    );
}

/// When the length of the book the thread was opened in cannot be inferred
/// from visible prose, the cross-book gap is unknowable: the rule must skip
/// rather than invent a distance.
#[test]
fn dropped_thread_skips_uninferable_cross_book_distance() {
    let store = Store::open_memory().unwrap();
    for (b, c) in [(1u16, 1u32), (2, 1)] {
        let scene = SceneId::from_string(format!("scene_{b}_{c}"));
        store
            .upsert_scene(&Scene {
                id: scene.clone(),
                position: pos(b, c, 1),
                title: format!("s{b}.{c}"),
                text: String::new(),
                status: SceneStatus::Written,
            })
            .unwrap();
        store.save_scene_text(&scene, "Prose continues.").unwrap();
    }
    store
        .upsert_thread(&Thread {
            id: ThreadId::from_string("thread_0001"),
            title: "the debt".into(),
            status: ThreadStatus::Open,
            // Book 1 has no visible prose at or after chapter 7, so the
            // number of chapters between 1.7 and the book 2 frontier cannot
            // be established from the store.
            opened_at: Some(pos(1, 7, 1)),
            paid_at: None,
            max_gap: Some(1),
            load_bearing: false,
            entities: vec![],
            notes: String::new(),
        })
        .unwrap();
    let findings = check(&store, &author()).unwrap();
    assert!(
        findings.iter().all(|f| f.rule != RULE_DROPPED_THREAD),
        "{findings:#?}"
    );
}

// ---------- determinism, ids, ranges, toggles ----------

#[test]
fn repeated_runs_are_identical_including_ids() {
    let store = Store::open_memory().unwrap();
    let w = seed_base(&store);
    let thread = ThreadId::from_string("thread_0001");
    store
        .upsert_thread(&Thread {
            id: thread.clone(),
            title: "the debt".into(),
            status: ThreadStatus::Open,
            opened_at: Some(pos(1, 1, 1)),
            paid_at: None,
            max_gap: Some(1),
            load_bearing: true,
            entities: vec![],
            notes: String::new(),
        })
        .unwrap();
    store
        .insert_fact(&fact(
            "fact_0001",
            &w.alice,
            "status",
            FactObject::Literal("sailing".into()),
            pos(1, 1, 1),
            None,
            pos(1, 1, 1),
        ))
        .unwrap();
    store
        .insert_fact(&fact(
            "fact_0002",
            &w.alice,
            "status",
            FactObject::Literal("retired".into()),
            pos(1, 2, 1),
            None,
            pos(1, 2, 1),
        ))
        .unwrap();
    let a = check(&store, &author()).unwrap();
    let b = check(&store, &author()).unwrap();
    // Finding does not derive PartialEq; the serialized form is the
    // contract surface anyway.
    let ja = serde_json::to_string(&a).unwrap();
    let jb = serde_json::to_string(&b).unwrap();
    assert_eq!(ja, jb, "repeated runs must be identical");
    assert!(!a.is_empty());
    for f in &a {
        // Stable, reproducible ids carry the rule and position.
        assert!(f.id.as_str().starts_with(&format!("{}:", f.rule)));
        assert!(f.id.as_str().len() > f.rule.len() + 2);
    }
    // Output is deterministic in order, too.
    let mut sorted = a.clone();
    sorted.sort_by(|x, y| x.id.as_str().cmp(y.id.as_str()));
    let by_pos: Vec<_> = a
        .iter()
        .map(|f| (f.position.as_ref().map(|p| p.sort_key()), f.rule.clone()))
        .collect();
    let mut by_pos_sorted = by_pos.clone();
    by_pos_sorted.sort();
    assert_eq!(by_pos, by_pos_sorted);
}

#[test]
fn distinct_findings_have_distinct_ids() {
    let store = Store::open_memory().unwrap();
    seed_base(&store);
    let findings = check(&store, &author()).unwrap();
    let mut ids: Vec<_> = findings.iter().map(|f| f.id.as_str()).collect();
    let n = ids.len();
    ids.sort();
    ids.dedup();
    assert_eq!(ids.len(), n);
}

#[test]
fn check_range_limits_findings() {
    let store = Store::open_memory().unwrap();
    seed_base(&store); // early reveal at 1.1.1 (alias known from 1.3.1)
    let all = check(&store, &author()).unwrap();
    assert!(all
        .iter()
        .any(|f| f.rule == RULE_EARLY_REVEAL && f.position == Some(para_pos(1, 1, 1, 1))));

    // Range covering the whole store keeps the finding.
    let in_range = check_range(&store, &author(), &pos(1, 1, 1), &pos(1, 9, 9)).unwrap();
    assert_eq!(in_range.len(), all.len());

    // Range ending before scene2 still sees the scene1 mention.
    let early_only = check_range(&store, &author(), &pos(1, 1, 1), &pos(1, 2, 9)).unwrap();
    assert!(early_only.iter().any(|f| f.rule == RULE_EARLY_REVEAL));

    // Range starting after the mention: finding not reported.
    let later = check_range(&store, &author(), &pos(1, 3, 1), &pos(1, 9, 9)).unwrap();
    assert!(later
        .iter()
        .all(|f| !(f.rule == RULE_EARLY_REVEAL && f.position == Some(para_pos(1, 1, 1, 1)))));
}

#[test]
fn check_with_skip_toggles_rules_off() {
    let store = Store::open_memory().unwrap();
    seed_base(&store);
    let all = check(&store, &author()).unwrap();
    assert!(all.iter().any(|f| f.rule == RULE_EARLY_REVEAL));
    let without = check_with(
        &store,
        &author(),
        &CheckOpts {
            range: None,
            skip: vec![RULE_EARLY_REVEAL.to_string()],
            ..Default::default()
        },
    )
    .unwrap();
    assert!(without.iter().all(|f| f.rule != RULE_EARLY_REVEAL));
    assert_eq!(without.len() + 1, all.len());
}

#[test]
fn empty_store_yields_no_findings() {
    let store = Store::open_memory().unwrap();
    let findings = check(&store, &author()).unwrap();
    assert!(findings.is_empty());
    let findings = check(&store, &reader(9, 9)).unwrap();
    assert!(findings.is_empty());
}

// ---------- scope safety ----------

#[test]
fn reader_scope_check_cannot_see_hidden_data() {
    let store = Store::open_memory().unwrap();
    let w = seed_base(&store);
    // Hidden fact (revealed 1.9.9) whose note and object must not leak.
    let mut hidden = fact(
        "fact_hidden",
        &w.alice,
        "buried_treasure",
        FactObject::Literal("under the chapel floor".into()),
        pos(1, 1, 1),
        None,
        pos(1, 9, 9),
    );
    hidden.note = "super secret author note".into();
    store.insert_fact(&hidden).unwrap();
    // Hidden thread (opened beyond the reader frontier).
    store
        .upsert_thread(&Thread {
            id: ThreadId::from_string("thread_hidden"),
            title: "secret finale thread".into(),
            status: ThreadStatus::Open,
            opened_at: Some(pos(1, 8, 1)),
            paid_at: None,
            max_gap: Some(1),
            load_bearing: true,
            entities: vec![],
            notes: "hidden thread note".into(),
        })
        .unwrap();

    let r2 = reader(2, 9);
    let findings = check(&store, &r2).unwrap();
    let blob = format!("{findings:#?}");
    for secret in [
        "super secret author note",
        "secret notebook:alice-only",
        "buried_treasure",
        "under the chapel floor",
        "secret finale thread",
        "hidden thread note",
        "thread_hidden",
        "fact_hidden",
    ] {
        assert!(!blob.contains(secret), "leaked {secret}:\n{blob}");
    }

    // The alias "Captain Vane" is hidden at Reader(2) (known_from 1.3.1), so
    // its mention in visible prose cannot be flagged there — no finding that
    // quotes it beyond what visible prose already contains is produced; the
    // reader-scope run must not cite the hidden alias window at all.
    let r4 = reader(4, 9);
    let findings = check(&store, &r4).unwrap();
    let blob = format!("{findings:#?}");
    for secret in [
        "super secret author note",
        "secret notebook:alice-only",
        "buried_treasure",
        "under the chapel floor",
        "secret finale thread",
        "hidden thread note",
        "thread_hidden",
        "fact_hidden",
    ] {
        assert!(!blob.contains(secret), "leaked {secret}:\n{blob}");
    }
}

#[test]
fn reader_scope_flags_provable_early_reveal_within_window() {
    // Alias known at 1.3.1; a Reader(4) scope can see both the alias row and
    // the early mention at 1.1.1, so the finding is provable there.
    let store = Store::open_memory().unwrap();
    seed_base(&store);
    let findings = check(&store, &reader(4, 9)).unwrap();
    assert!(
        findings
            .iter()
            .any(|f| f.rule == RULE_EARLY_REVEAL && f.position == Some(para_pos(1, 1, 1, 1))),
        "{findings:#?}"
    );
}

#[test]
fn drafter_scope_check_stays_within_lane() {
    let store = Store::open_memory().unwrap();
    let w = seed_base(&store);
    let secret = fact(
        "fact_plant",
        &w.alice,
        "is_secretly",
        FactObject::Literal("Captain Vane".into()),
        pos(1, 1, 1),
        None,
        pos(1, 9, 9),
    );
    store.insert_fact(&secret).unwrap();
    let d = Scope::Drafter {
        upto: pos(1, 4, 9),
        plant: vec![secret.id.as_str().to_string()],
    };
    let findings = check(&store, &d).unwrap();
    let blob = format!("{findings:#?}");
    // Non-plant future canon stays invisible: nothing else is planted, so no
    // finding may reference it.
    assert!(!blob.contains("fact_plant"));
    assert!(check(
        &store,
        &Scope::Drafter {
            upto: pos(1, 4, 9),
            plant: vec![]
        }
    )
    .is_ok());
}

#[test]
fn translator_scope_check_hides_thread_titles_and_restricted_entities() {
    let store = Store::open_memory().unwrap();
    let w = seed_base(&store);
    store
        .upsert_thread(&Thread {
            id: ThreadId::from_string("thread_0001"),
            title: "the debt".into(),
            status: ThreadStatus::Open,
            opened_at: Some(pos(1, 1, 1)),
            paid_at: None,
            max_gap: Some(1),
            load_bearing: false,
            entities: vec![],
            notes: String::new(),
        })
        .unwrap();
    store
        .upsert_entity(&Entity {
            id: EntityId::from_string("ent_place_0001"),
            kind: EntityKind::Place,
            canonical: "Saltmere-on-the-Wash".into(),
            notes: "place note".into(),
        })
        .unwrap();
    let t = Scope::Translator {
        upto: pos(1, 4, 9),
        redact: Redaction {
            omit_entity_kinds: vec![EntityKind::Place],
            ..Default::default()
        },
    };
    let findings = check(&store, &t).unwrap();
    let blob = format!("{findings:#?}");
    assert!(!blob.contains("the debt"));
    assert!(!blob.contains("Saltmere-on-the-Wash"));
    assert!(!blob.contains("place note"));
    let _ = w;
}
