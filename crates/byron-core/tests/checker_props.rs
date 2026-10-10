//! Synthetic-scope property tests for the checker (issue #36). Random small
//! worlds must produce: total (Ok) checks, deterministic output with stable
//! ids across repeated runs AND across identically rebuilt stores, unique
//! finding ids, and reader-scope runs whose evidence is re-fetchable under
//! the same scope with no notebook leakage.

use byron_core::checker::check;
use byron_core::*;
use model::{Confidence, FactObject, Provenance};
use proptest::prelude::*;

const CANONICALS: [&str; 3] = ["Alpha", "Beta", "Gamma"];
const ALIAS_NAMES: [&str; 3] = ["Ace", "Bee", "Cee"];
const WORDS: [&str; 5] = ["Alpha", "Bee", "Cee", "Gamma", "filler"];

fn arb_pos() -> impl Strategy<Value = Position> {
    (1u16..=2, 0u32..=6, 0u16..=3).prop_map(|(b, c, s)| Position::new(b, c, s))
}

/// `until` strictly after `from` (component-wise), or None.
fn arb_window() -> impl Strategy<Value = Option<Position>> {
    (arb_pos(), (0u32..=3, 0u32..=3, 0u32..=2)).prop_map(|(from, d)| {
        if d == (0, 0, 0) {
            None
        } else {
            Some(Position::new(
                from.book + d.0 as u16,
                from.chapter + d.1,
                from.scene + d.2 as u16,
            ))
        }
    })
}

fn arb_text() -> impl Strategy<Value = String> {
    prop::collection::vec(0usize..WORDS.len(), 1..5)
        .prop_map(|idxs| idxs.iter().map(|i| WORDS[*i]).collect::<Vec<_>>().join(" "))
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(64))]

    #[test]
    fn total_deterministic_scope_safe(
        aliases in prop::collection::vec((0usize..3, 0usize..3, arb_pos(), arb_window()), 0..5),
        facts in prop::collection::vec((0usize..3, 0usize..2, 0usize..3, arb_pos(), arb_window(), arb_pos(), any::<bool>()), 0..4),
        threads in prop::collection::vec((0usize..2, 0usize..3, arb_pos(), proptest::option::of(0u32..4), any::<bool>()), 0..3),
        nodes in prop::collection::vec((arb_pos(), proptest::option::of(arb_pos()), prop::collection::vec(0usize..2, 0..2), prop::collection::vec(0usize..4, 0..2)), 0..3),
        markers in prop::collection::vec((proptest::option::of(0usize..4), proptest::option::of(0usize..3)), 0..3),
        scene_a in arb_pos(),
        scene_b in arb_pos(),
        text_a in arb_text(),
        text_b in arb_text(),
    ) {
        let build = |store: &Store| -> Result<()> {
            for (i, name) in CANONICALS.iter().enumerate() {
                store.upsert_entity(&Entity {
                    id: EntityId::from_string(format!("ent{i}")),
                    kind: EntityKind::Character,
                    canonical: name.to_string(),
                    notes: format!("NOTE_ent{i}"),
                })?;
            }
            for (e, a, from, until) in &aliases {
                store.upsert_alias(&Alias {
                    id: AliasId::from_string(format!("alias{e}{a}")),
                    entity: EntityId::from_string(format!("ent{e}")),
                    name: ALIAS_NAMES[*a].to_string(),
                    known_from: *from,
                    known_until: *until,
                    register: None,
                })?;
            }
            for (i, (subject, pred, obj, true_from, true_until, revealed, proposed)) in
                facts.iter().enumerate()
            {
                store.insert_fact(&Fact {
                    id: FactId::from_string(format!("fact{i}")),
                    subject: EntityId::from_string(format!("ent{subject}")),
                    predicate: if *proposed { "PROPPRED".into() } else { format!("pred{pred}") },
                    object: FactObject::Literal(format!("obj{obj}")),
                    true_from: *true_from,
                    true_until: *true_until,
                    revealed_at: *revealed,
                    known_by: vec![],
                    provenance: Provenance::Author,
                    confidence: if *proposed { Confidence::Proposed } else { Confidence::Asserted },
                    note: String::new(),
                    when: None,
                })?;
            }
            for (i, (entity_idx, status_idx, opened, max_gap, load_bearing)) in
                threads.iter().enumerate()
            {
                let status = match status_idx {
                    0 => ThreadStatus::Open,
                    1 => ThreadStatus::Paid,
                    _ => ThreadStatus::Dropped,
                };
                store.upsert_thread(&Thread {
                    id: ThreadId::from_string(format!("thread{i}")),
                    title: format!("thread title {i}"),
                    status,
                    opened_at: Some(*opened),
                    paid_at: None,
                    max_gap: *max_gap,
                    load_bearing: *load_bearing,
                    entities: vec![EntityId::from_string(format!("ent{entity_idx}"))],
                    notes: format!("TNOTE_thread{i}"),
                })?;
            }
            for (i, (from, until, thread_idx, fact_idx)) in nodes.iter().enumerate() {
                store.insert_node(&PlanNode {
                    id: NodeId::from_string(format!("node{i}")),
                    parent: None,
                    order: 0,
                    label: format!("node {i}"),
                    // Generated optional endpoints are independent; normalize invalid
                    // windows to open-ended so this fixture exercises valid plans.
                    span: (*from, until.filter(|end| *end > *from)),
                    summary: format!("NSUMMARY{i}"),
                    synopsis: None,
                    synopsis_provenance: None,
                    threads: thread_idx.iter().map(|t| ThreadId::from_string(format!("thread{t}"))).collect(),
                    facts_to_establish: fact_idx.iter().map(|f| FactId::from_string(format!("fact{f}"))).collect(),
                    facts_to_plant: vec![],
                    status: NodeStatus::Written,
                })?;
            }
            let scene_ids = [SceneId::from_string("scene0"), SceneId::from_string("scene1")];
            for (i, (pos, text)) in [(scene_a, &text_a), (scene_b, &text_b)]
                .into_iter()
                .enumerate()
            {
                store.upsert_scene(&Scene {
                    id: scene_ids[i].clone(),
                    position: pos,
                    title: format!("scene {i}"),
                    text: String::new(),
                    status: SceneStatus::Written,
                })?;
                store.save_scene_text(&scene_ids[i], text)?;
            }
            // Markers ride on real chunks so FKs hold.
            for (j, (fact_idx, thread_idx)) in markers.iter().enumerate() {
                let chunk = store
                    .chunk_ids_for_scene(&scene_ids[j % 2])?
                    .first()
                    .cloned();
                let Some(chunk) = chunk else { continue };
                let pos = store.chunk(&chunk).unwrap().unwrap().position;
                store.insert_marker(&Marker {
                    id: MarkerId::from_string(format!("marker{j}")),
                    span: Span { chunk: chunk.clone(), byte_start: 0, byte_end: 1 },
                    position: pos,
                    kind: MarkerKind::Foreshadow,
                    thread: thread_idx
                        .filter(|t| *t < threads.len())
                        .map(|t| ThreadId::from_string(format!("thread{t}"))),
                    fact: fact_idx
                        .filter(|f| *f < facts.len())
                        .map(|f| FactId::from_string(format!("fact{f}"))),
                    note: String::new(),
                    note_visibility: NoteVisibility::Author,
                })?;
            }
            Ok(())
        };

        let store = Store::open_memory().unwrap();
        build(&store).unwrap();
        let author = check(&store, &Scope::Author).unwrap();
        let blob = serde_json::to_string(&author).unwrap();

        // Determinism: same store twice, and a rebuilt identical store.
        let again = check(&store, &Scope::Author).unwrap();
        prop_assert_eq!(blob.clone(), serde_json::to_string(&again).unwrap());
        let store2 = Store::open_memory().unwrap();
        build(&store2).unwrap();
        let rebuilt = check(&store2, &Scope::Author).unwrap();
        prop_assert_eq!(blob, serde_json::to_string(&rebuilt).unwrap());

        // Finding ids are unique.
        let ids: std::collections::BTreeSet<&str> =
            author.iter().map(|f| f.id.as_str()).collect();
        prop_assert_eq!(ids.len(), author.len());

        // Reader scopes: total, leak-free, evidence re-fetchable, no hidden
        // canon (proposed facts, notebook summaries) in any message.
        for book in 1u16..=2 {
            for c in 0u32..=7 {
                for s in 0u16..=3 {
                    let scope = Scope::Reader { upto: Position::new(book, c, s) };
                    let findings = check(&store, &scope).unwrap();
                    let fblob = serde_json::to_string(&findings).unwrap();
                    prop_assert!(!fblob.contains("NOTE_"), "entity note leaked: {fblob}");
                    prop_assert!(!fblob.contains("TNOTE_"), "thread note leaked: {fblob}");
                    prop_assert!(!fblob.contains("PROPPRED"), "proposed fact leaked: {fblob}");
                    prop_assert!(!fblob.contains("NSUMMARY"), "plan summary leaked: {fblob}");
                    let visible_threads: Vec<_> =
                        store.threads(&scope, true).unwrap().iter().map(|t| t.id.clone()).collect();
                    let visible_nodes: Vec<_> =
                        store.nodes(&scope, None).unwrap().iter().map(|n| n.id.clone()).collect();
                    for f in &findings {
                        for e in &f.evidence {
                            match e {
                                EvidenceRef::Chunk(id) => prop_assert!(
                                    store.chunk(id).unwrap().map(|ch| ch.position.within(&Position::new(book, c, s))).unwrap_or(false),
                                    "chunk {id} not visible at {}.{c}.{s}", book
                                ),
                                EvidenceRef::Fact(id) => prop_assert!(
                                    store.fact(id, &scope).unwrap().is_some(),
                                    "fact {id} not visible at {book}.{c}.{s}"
                                ),
                                EvidenceRef::Thread(id) => prop_assert!(
                                    visible_threads.contains(id),
                                    "thread {id} not visible at {book}.{c}.{s}"
                                ),
                                EvidenceRef::Node(id) => prop_assert!(
                                    visible_nodes.contains(id),
                                    "node {id} not visible at {book}.{c}.{s}"
                                ),
                            }
                        }
                    }
                }
            }
        }
    }
}
