//! Issue #63: semantic leg, RRF fusion, structured boosts — all under scope.
//! The scope predicate runs in SQL before any scoring; the proptest at the
//! bottom is the dense-path half of the §4.1 leak guarantee.

use byron_core::testkit;
use byron_core::*;
use proptest::prelude::*;

fn pos(b: u16, c: u32, s: u16) -> Position {
    Position {
        book: b,
        chapter: c,
        scene: s,
        para: None,
    }
}

fn para(b: u16, c: u32, s: u16, p: u32) -> Position {
    Position {
        book: b,
        chapter: c,
        scene: s,
        para: Some(p),
    }
}

fn reader(c: u32, s: u16) -> Scope {
    Scope::Reader { upto: pos(1, c, s) }
}

/// Sparse 768-d vector: `pairs` of (dim, value) on a zero base.
fn emb(pairs: &[(usize, f32)]) -> Embedding {
    let mut v = vec![0f32; Embedding::DIMS];
    for (i, x) in pairs {
        v[*i] = *x;
    }
    Embedding::from_f32(&v)
}

fn add_scene(store: &Store, position: Position, title: &str) -> SceneId {
    let id = SceneId::new();
    store
        .upsert_scene(&Scene {
            id: id.clone(),
            position,
            title: title.into(),
            text: String::new(),
            status: SceneStatus::Written,
        })
        .unwrap();
    id
}

fn add_chunk(
    store: &Store,
    scene: &SceneId,
    position: Position,
    text: &str,
    entities: Vec<EntityId>,
    embedding: Option<Embedding>,
) -> ChunkId {
    let c = Chunk {
        id: ChunkId::new(),
        scene: scene.clone(),
        position,
        text: text.into(),
        entities,
        embedding,
    };
    store.insert_chunk(&c).unwrap();
    c.id
}

fn bare_chunk(id: &str, ch: u32) -> Chunk {
    Chunk {
        id: ChunkId::from_string(id),
        scene: SceneId::from_string("sc"),
        position: para(1, ch, 1, 1),
        text: "t".into(),
        entities: vec![],
        embedding: None,
    }
}

#[test]
fn rrf_fusion_scores_ranks_and_order() {
    let (a, b, c) = (bare_chunk("a", 1), bare_chunk("b", 2), bare_chunk("c", 3));
    let lexical = vec![(a.clone(), 9.9), (b.clone(), 1.0)];
    let semantic = vec![(b.clone(), 0.99), (c.clone(), 0.1)];

    let fused = fuse_rrf(&lexical, &semantic, 60.0);
    let ids: Vec<&str> = fused.iter().map(|x| x.0.id.as_str()).collect();
    // b is on both legs -> first; a (lexical #1) beats c (semantic #2).
    assert_eq!(ids, ["b", "a", "c"]);
    let expect_b = 1.0 / 62.0 + 1.0 / 61.0;
    assert!((fused[0].1 - expect_b).abs() < 1e-12, "{}", fused[0].1);
    assert_eq!((fused[0].2, fused[0].3), (Some(2), Some(1)));
    assert_eq!((fused[1].2, fused[1].3), (Some(1), None));
    assert_eq!((fused[2].2, fused[2].3), (None, Some(2)));

    // Empty legs are fine.
    assert!(fuse_rrf(&[], &[], 60.0).is_empty());
}

#[test]
fn semantic_leg_coarse_truncates_then_fine_reranks() {
    let store = Store::open_memory().unwrap();
    testkit::build(&store).unwrap();
    let s = add_scene(&store, pos(1, 1, 5), "rank lab");

    // Query lives partly outside the first 256 dims.
    let q = emb(&[(0, 1.0), (300, 1.0)]);
    // a matches only the coarse prefix; b matches the full profile.
    let a = add_chunk(
        &store,
        &s,
        para(1, 1, 5, 1),
        "alpha",
        vec![],
        Some(emb(&[(0, 1.0)])),
    );
    let b = add_chunk(
        &store,
        &s,
        para(1, 1, 5, 2),
        "beta",
        vec![],
        Some(emb(&[(0, 1.0), (300, 0.9)])),
    );
    // c has no mass in the first 256 dims at all.
    add_chunk(
        &store,
        &s,
        para(1, 1, 5, 3),
        "gamma",
        vec![],
        Some(emb(&[(400, 1.0)])),
    );

    // k=2: a and b tie on the coarse scan (pos order), then the 768-d
    // re-rank puts b on top.
    let out = semantic_leg(&store, &Scope::Author, &q, 2).unwrap();
    let ids: Vec<&str> = out.iter().map(|x| x.0.id.as_str()).collect();
    assert_eq!(ids, [b.as_str(), a.as_str()]);
    assert!(out[0].1 > out[1].1);

    // k=1: only the coarse leader survives to the re-rank.
    let out = semantic_leg(&store, &Scope::Author, &q, 1).unwrap();
    assert_eq!(out.len(), 1);
    assert_eq!(out[0].0.id, a);
}

#[test]
fn semantic_leg_reads_only_scope_visible_embeddings() {
    let store = Store::open_memory().unwrap();
    let f = testkit::build(&store).unwrap();

    // A perfect-match chunk beyond the reader's horizon.
    let late = add_scene(&store, pos(1, 9, 9), "far future");
    let late_chunk = add_chunk(
        &store,
        &late,
        para(1, 9, 9, 1),
        "Captain Vane's secret harbour",
        vec![f.alice.clone()],
        Some(emb(&[(0, 1.0), (300, 1.0)])),
    );
    let early = add_scene(&store, pos(1, 1, 5), "harbour gossip");
    let early_chunk = add_chunk(
        &store,
        &early,
        para(1, 1, 5, 1),
        "dockside talk",
        vec![],
        Some(emb(&[(0, 1.0), (300, 0.5)])),
    );

    let q = emb(&[(0, 1.0), (300, 1.0)]);
    // upto = ch2 start: the 1.1.5 chunk is inside scope, 1.9.9 is not.
    let out = semantic_leg(&store, &reader(2, 1), &q, 16).unwrap();
    let ids: Vec<&str> = out.iter().map(|x| x.0.id.as_str()).collect();
    assert!(ids.contains(&early_chunk.as_str()));
    assert!(
        !ids.contains(&late_chunk.as_str()),
        "semantic leg surfaced a chunk beyond upto"
    );

    // Author scope sees both.
    let out = semantic_leg(&store, &Scope::Author, &q, 16).unwrap();
    let ids: Vec<&str> = out.iter().map(|x| x.0.id.as_str()).collect();
    assert!(ids.contains(&late_chunk.as_str()));
}

#[test]
fn hybrid_retrieve_fuses_and_applies_structured_boosts() {
    let store = Store::open_memory().unwrap();
    let f = testkit::build(&store).unwrap();
    let s = add_scene(&store, pos(1, 1, 5), "observatory");

    // Two chunks, identical text and embedding: equal on both legs, so any
    // difference in the fused order comes from structure alone. t1 mentions
    // Alice (open thread + target-node entity); t2 mentions nobody.
    let q = emb(&[(7, 1.0), (311, 0.8)]);
    let t1 = add_chunk(
        &store,
        &s,
        para(1, 1, 5, 1),
        "the telescope gleams",
        vec![f.alice.clone()],
        Some(q.clone()),
    );
    let t2 = add_chunk(
        &store,
        &s,
        para(1, 1, 5, 2),
        "the telescope gleams",
        vec![],
        Some(q.clone()),
    );

    // Plan: root over the book, leaf over ch1-2 -> drafting target.
    let root = PlanNode {
        id: NodeId::new(),
        parent: None,
        order: 0,
        label: "book 1".into(),
        span: (pos(1, 1, 1), Some(pos(1, 10, 1))),
        summary: String::new(),
        synopsis: None,
        synopsis_provenance: None,
        threads: vec![],
        facts_to_establish: vec![],
        facts_to_plant: vec![],
        status: NodeStatus::Planned,
    };
    store.insert_node(&root).unwrap();
    let leaf = PlanNode {
        id: NodeId::new(),
        parent: Some(root.id.clone()),
        order: 0,
        label: "arrival arc".into(),
        span: (pos(1, 1, 1), Some(pos(1, 2, 1))),
        summary: String::new(),
        synopsis: None,
        synopsis_provenance: None,
        threads: vec![f.thread_debt.clone()],
        facts_to_establish: vec![],
        facts_to_plant: vec![],
        status: NodeStatus::Drafted,
    };
    store.insert_node(&leaf).unwrap();

    let opts = HybridOpts::default();
    let res = hybrid_retrieve(
        &store,
        &Scope::Author,
        "telescope",
        Some(&q),
        Some(&leaf.id),
        &opts,
    )
    .unwrap();
    assert_eq!(res.len(), 2);
    assert_eq!(res[0].chunk.id, t1, "boosted chunk should lead");
    assert_eq!(res[0].chunk.id, res[0].chunk.id);
    // entity boost (alice in leaf span) + thread boost (alice on open thread)
    assert!((res[0].boost - (opts.entity_boost + opts.thread_boost)).abs() < 1e-12);
    assert_eq!(res[1].boost, 0.0);
    assert!(res[0].score > res[1].score);
    // Both legs saw both chunks.
    assert!(res
        .iter()
        .all(|r| r.lexical_rank.is_some() && r.semantic_rank.is_some()));

    // Marker on t2 tied to the open thread: t2 gets the thread boost only.
    store
        .insert_marker(&Marker {
            id: MarkerId::new(),
            span: Span {
                chunk: t2.clone(),
                byte_start: 0,
                byte_end: 4,
            },
            position: pos(1, 1, 5),
            kind: MarkerKind::Foreshadow,
            thread: Some(f.thread_debt.clone()),
            fact: None,
            note: String::new(),
            note_visibility: NoteVisibility::Author,
        })
        .unwrap();
    let res = hybrid_retrieve(
        &store,
        &Scope::Author,
        "telescope",
        Some(&q),
        Some(&leaf.id),
        &opts,
    )
    .unwrap();
    let t2r = res.iter().find(|r| r.chunk.id == t2).unwrap();
    assert!(
        (t2r.boost - opts.thread_boost).abs() < 1e-12,
        "{}",
        t2r.boost
    );
    // t1 still leads: it gets both boosts.
    assert_eq!(res[0].chunk.id, t1);

    // Without a query embedding the fused list is the lexical leg alone.
    let res = hybrid_retrieve(&store, &Scope::Author, "telescope", None, None, &opts).unwrap();
    assert_eq!(res.len(), 2);
    assert!(res.iter().all(|r| r.semantic_rank.is_none()));
}

#[test]
fn hybrid_retrieve_never_leaks_beyond_upto() {
    let store = Store::open_memory().unwrap();
    let f = testkit::build(&store).unwrap();

    // Lexically distinctive, perfectly embedded — and strictly in the future.
    let late = add_scene(&store, pos(1, 8, 1), "the reveal party");
    let late_chunk = add_chunk(
        &store,
        &late,
        para(1, 8, 1, 1),
        "zanzibar telescope confession",
        vec![f.alice.clone()],
        Some(emb(&[(3, 1.0)])),
    );
    let scope = reader(1, 5);
    let res = hybrid_retrieve(
        &store,
        &scope,
        "zanzibar telescope confession",
        Some(&emb(&[(3, 1.0)])),
        None,
        &HybridOpts::default(),
    )
    .unwrap();
    assert!(
        res.iter().all(|r| r.chunk.id != late_chunk),
        "hybrid retrieval surfaced a chunk beyond upto"
    );
}

fn pseudo_vec(seed: u64) -> Vec<f32> {
    // xorshift64* — deterministic pseudo-random dims in [-1, 1).
    let mut s = seed | 1;
    (0..Embedding::DIMS)
        .map(|_| {
            s ^= s >> 12;
            s ^= s << 25;
            s ^= s >> 27;
            let v = s.wrapping_mul(0x2545_f491_4f6c_dd1d);
            (v >> 40) as f32 / (1u64 << 24) as f32 - 1.0
        })
        .collect()
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(48))]
    /// The semantic leg — alone and inside hybrid_retrieve — must never
    /// return a chunk outside the scope's position bound, whatever the
    /// embeddings look like.
    #[test]
    fn semantic_path_never_leaks_out_of_scope(
        specs in prop::collection::vec((1u32..30u32, any::<u64>()), 1..20),
        upto_ch in 1u32..30u32,
        qseed in any::<u64>(),
    ) {
        let store = Store::open_memory().unwrap();
        testkit::build(&store).unwrap();
        for (i, (ch, seed)) in specs.iter().enumerate() {
            let sid = add_scene(&store, pos(1, *ch, (i % 3 + 1) as u16), "prop");
            let v = pseudo_vec(*seed);
            add_chunk(
                &store,
                &sid,
                para(1, *ch, (i % 3 + 1) as u16, 1),
                "proptest words zanzibar",
                vec![],
                Some(Embedding::from_f32(&v)),
            );
        }
        let upto = pos(1, upto_ch, u16::MAX);
        let bound = upto.sort_key();
        let scope = Scope::Reader { upto };
        let q = Embedding::from_f32(&pseudo_vec(qseed));

        for (c, _) in semantic_leg(&store, &scope, &q, 16).unwrap() {
            prop_assert!(
                c.position.sort_key() <= bound,
                "semantic leg leaked {} beyond {}",
                c.position,
                upto
            );
        }
        let res = hybrid_retrieve(
            &store,
            &scope,
            "zanzibar proptest",
            Some(&q),
            None,
            &HybridOpts::default(),
        )
        .unwrap();
        prop_assert!(res.iter().all(|r| r.chunk.position.sort_key() <= bound));

        // Translator scope obeys the exact same position bound.
        let tscope = Scope::Translator {
            upto,
            redact: Redaction::default(),
        };
        for (c, _) in semantic_leg(&store, &tscope, &q, 16).unwrap() {
            prop_assert!(
                c.position.sort_key() <= bound,
                "translator semantic leg leaked {} beyond {}",
                c.position,
                upto
            );
        }
        let tres = hybrid_retrieve(
            &store,
            &tscope,
            "zanzibar proptest",
            Some(&q),
            None,
            &HybridOpts::default(),
        )
        .unwrap();
        prop_assert!(tres.iter().all(|r| r.chunk.position.sort_key() <= bound));
    }
}

#[test]
fn reader_hybrid_retrieve_does_not_leak_future_plan_links_into_boosts() {
    let store = Store::open_memory().unwrap();
    let f = testkit::build(&store).unwrap();
    let s = add_scene(&store, pos(1, 1, 5), "early dock");

    let q = emb(&[(11, 1.0), (315, 0.8)]);
    // Both chunks are visible at ch 1.1.5 and identical on text/embedding.
    // c1 mentions Alice; c2 mentions nobody.
    let c1 = add_chunk(
        &store,
        &s,
        para(1, 1, 5, 1),
        "silent lantern harbor",
        vec![f.alice.clone()],
        Some(q.clone()),
    );
    let _c2 = add_chunk(
        &store,
        &s,
        para(1, 1, 5, 2),
        "silent lantern harbor",
        vec![],
        Some(q.clone()),
    );

    // Future plan node starting in ch 9 references a future fact about Alice.
    let future_fact = Fact {
        id: FactId::new(),
        subject: f.alice.clone(),
        predicate: "betrays_crown".into(),
        object: FactObject::Literal("at the summit".into()),
        true_from: pos(1, 9, 1),
        true_until: None,
        revealed_at: pos(1, 9, 1),
        known_by: vec![],
        confidence: Confidence::Asserted,
        provenance: Provenance::Author,
        note: String::new(),
        when: None,
    };
    store.insert_fact(&future_fact).unwrap();
    let future_node = PlanNode {
        id: NodeId::new(),
        parent: None,
        order: 0,
        label: "secret finale".into(),
        span: (pos(1, 9, 1), Some(pos(1, 10, 1))),
        summary: String::new(),
        synopsis: None,
        synopsis_provenance: None,
        threads: vec![f.thread_debt.clone()],
        facts_to_establish: vec![future_fact.id.clone()],
        facts_to_plant: vec![],
        status: NodeStatus::Planned,
    };
    store.insert_node(&future_node).unwrap();

    // At Reader(1.2.1), passing a future plan node must NOT grant entity_boost from future plan links.
    let opts = HybridOpts {
        thread_boost: 0.0, // isolate entity_boost
        ..Default::default()
    };
    let res = hybrid_retrieve(
        &store,
        &reader(2, 1),
        "silent lantern harbor",
        Some(&q),
        Some(&future_node.id),
        &opts,
    )
    .unwrap();
    let c1r = res.iter().find(|r| r.chunk.id == c1).unwrap();
    assert_eq!(
        c1r.boost, 0.0,
        "reader scope must not boost chunks using future plan node links"
    );
}
