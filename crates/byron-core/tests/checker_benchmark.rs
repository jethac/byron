//! Seeded-error continuity checker benchmark & rule verification harness
//! (issues #37, #39, #40, #41, #43, #44, #45, #47, #48, #52).

use byron_core::checker::{
    build_free_contradiction_context, check, check_with, parse_free_contradiction_findings,
    CheckOpts, RULE_CONTRADICTION, RULE_DROPPED_THREAD, RULE_EARLY_REVEAL, RULE_FREE_CONTRADICTION,
    RULE_GLOSSARY_DRIFT, RULE_LEVEL_DRIFT, RULE_MISSED_BEAT, RULE_OVERDUE_PAYOFF,
    RULE_UNPLANNED_SPAN, RULE_VOICE_DRIFT,
};
use byron_core::register::derive_register_rules;
use byron_core::stale::{flag_stale_for_fact_edit, flag_stale_for_scene_edit, list_stale_flags};
use byron_core::*;

fn pos(b: u16, c: u32, s: u16) -> Position {
    Position::new(b, c, s)
}

fn add_scene(store: &Store, id: &str, p: Position, title: &str, text: &str) -> SceneId {
    let sid = SceneId::from_string(id);
    store
        .upsert_scene(&Scene {
            id: sid.clone(),
            position: p,
            title: title.into(),
            text: String::new(),
            status: SceneStatus::Written,
        })
        .unwrap();
    store.save_scene_text(&sid, text).unwrap();
    sid
}

/// #39: glossary drift catches near-miss spelling drift without flagging
/// inflections (possessives, plurals, adjectival forms) or known names.
#[test]
fn glossary_drift_catches_misspellings_without_flagging_inflections() {
    let store = Store::open_memory().unwrap();
    let ent = EntityId::from_string("ent_alder");
    store
        .upsert_entity(&Entity {
            id: ent.clone(),
            kind: EntityKind::Place,
            canonical: "Alderhaven".into(),
            notes: String::new(),
        })
        .unwrap();
    store
        .upsert_alias(&Alias {
            id: AliasId::from_string("al_alder"),
            entity: ent.clone(),
            name: "Alderhaven".into(),
            known_from: pos(1, 1, 1),
            known_until: None,
            register: None,
        })
        .unwrap();

    // Legitimate inflections & exact form: zero glossary_drift findings.
    add_scene(
        &store,
        "sc_clean",
        pos(1, 1, 1),
        "Clean",
        "Alderhaven's walls stood tall. The Alderhavenian guards watched Alderhaven.",
    );
    let clean = check(&store, &Scope::Author).unwrap();
    assert!(
        clean.iter().all(|f| f.rule != RULE_GLOSSARY_DRIFT),
        "inflections must not trigger glossary_drift: {clean:#?}"
    );

    // Seeded spelling drift ("Alderhavn" and "Alderhvaen"): caught with fix!
    add_scene(
        &store,
        "sc_drift",
        pos(1, 2, 1),
        "Drift",
        "The courier rode into Alderhavn before dawn and left Alderhvaen by noon.",
    );
    let drifted = check(&store, &Scope::Author).unwrap();
    let hits: Vec<_> = drifted
        .iter()
        .filter(|f| f.rule == RULE_GLOSSARY_DRIFT)
        .collect();
    assert_eq!(hits.len(), 2, "{drifted:#?}");
    assert!(hits.iter().all(|f| f.fix.as_deref() == Some("Alderhaven")));
}

/// #41: unplanned span reports exact position ranges of prose outside plan nodes.
#[test]
fn unplanned_span_reports_exact_uncovered_position_ranges() {
    let store = Store::open_memory().unwrap();
    store
        .insert_node(&PlanNode {
            id: NodeId::from_string("node_ch1"),
            parent: None,
            order: 0,
            label: "Chapter 1".into(),
            span: (pos(1, 1, 1), Some(pos(1, 2, 1))),
            summary: String::new(),
            synopsis: None,
            synopsis_provenance: None,
            threads: vec![],
            facts_to_establish: vec![],
            facts_to_plant: vec![],
            status: NodeStatus::Written,
        })
        .unwrap();
    add_scene(&store, "s1", pos(1, 1, 1), "Planned", "Covered chapter.");
    add_scene(&store, "s2", pos(1, 3, 1), "Detour 1", "Unplanned ch 3.");
    add_scene(&store, "s3", pos(1, 4, 1), "Detour 2", "Unplanned ch 4.");

    let findings = check(&store, &Scope::Author).unwrap();
    let hits: Vec<_> = findings
        .iter()
        .filter(|f| f.rule == RULE_UNPLANNED_SPAN)
        .collect();
    assert_eq!(hits.len(), 1, "{findings:#?}");
    assert!(
        hits[0].message.contains("1.3.1..1.4.1"),
        "expected exact range: {}",
        hits[0].message
    );
}

/// #44: level drift fires on seeded plan/prose divergence and NOT on stubs.
#[test]
fn level_drift_fires_on_divergence_and_ignores_stubs() {
    let store = Store::open_memory().unwrap();
    let mira = EntityId::from_string("ent_mira");
    let voss = EntityId::from_string("ent_voss");
    for (id, name) in [(&mira, "Mira"), (&voss, "Voss")] {
        store
            .upsert_entity(&Entity {
                id: id.clone(),
                kind: EntityKind::Character,
                canonical: name.into(),
                notes: String::new(),
            })
            .unwrap();
        store
            .upsert_alias(&Alias {
                id: AliasId::from_string(format!("al_{name}")),
                entity: id.clone(),
                name: name.into(),
                known_from: pos(1, 1, 1),
                known_until: None,
                register: None,
            })
            .unwrap();
    }

    // Stub node (short prose < 20 words): MUST NOT fire level_drift.
    store
        .insert_node(&PlanNode {
            id: NodeId::from_string("node_stub"),
            parent: None,
            order: 0,
            label: "Stub".into(),
            span: (pos(1, 1, 1), Some(pos(1, 2, 1))),
            summary: "Mira inspects the lighthouse.".into(),
            synopsis: None,
            synopsis_provenance: None,
            threads: vec![],
            facts_to_establish: vec![],
            facts_to_plant: vec![],
            status: NodeStatus::Drafted,
        })
        .unwrap();
    add_scene(&store, "s_stub", pos(1, 1, 1), "Stub", "Voss Voss Voss.");
    let stub_findings = check(&store, &Scope::Author).unwrap();
    assert!(
        stub_findings.iter().all(|f| f.rule != RULE_LEVEL_DRIFT),
        "stub should not trigger level_drift: {stub_findings:#?}"
    );

    // Substantial prose (>= 20 words) dominated by Voss while plan only mentions Mira: MUST fire.
    store
        .insert_node(&PlanNode {
            id: NodeId::from_string("node_real"),
            parent: None,
            order: 1,
            label: "Council".into(),
            span: (pos(1, 2, 1), Some(pos(1, 3, 1))),
            summary: "Mira argues with the harbor council alone.".into(),
            synopsis: None,
            synopsis_provenance: None,
            threads: vec![],
            facts_to_establish: vec![],
            facts_to_plant: vec![],
            status: NodeStatus::Written,
        })
        .unwrap();
    add_scene(
        &store,
        "s_real",
        pos(1, 2, 1),
        "Council",
        "Voss stepped forward and slammed his lantern onto the oak table while the room fell silent. Voss demanded the ledger at once. Neither guard dared interrupt Voss as he read every line aloud.",
    );
    let real_findings = check(&store, &Scope::Author).unwrap();
    assert!(
        real_findings
            .iter()
            .any(|f| f.rule == RULE_LEVEL_DRIFT && f.message.contains("Voss")),
        "expected level_drift for Voss: {real_findings:#?}"
    );
}

/// #45: voice drift is OFF by default and catches violations when enabled.
#[test]
fn voice_drift_is_off_by_default_and_fires_when_enabled() {
    let store = Store::open_memory().unwrap();
    let duke = EntityId::from_string("ent_duke");
    store
        .upsert_entity(&Entity {
            id: duke.clone(),
            kind: EntityKind::Character,
            canonical: "Archon Vey".into(),
            notes: String::new(),
        })
        .unwrap();
    store
        .upsert_alias(&Alias {
            id: AliasId::from_string("al_duke"),
            entity: duke.clone(),
            name: "Archon Vey".into(),
            known_from: pos(1, 1, 1),
            known_until: None,
            register: Some("formal".into()),
        })
        .unwrap();
    let mut card = serde_json::Map::new();
    card.insert(
        "personality".into(),
        serde_json::json!("Formal court register; never contracts words."),
    );
    store
        .upsert_phase(&VoicePhase {
            id: PhaseId::from_string("ph_duke"),
            entity: duke.clone(),
            label: "Formal court".into(),
            from: pos(1, 1, 1),
            until: None,
            card,
            examples_from_prose: false,
        })
        .unwrap();
    add_scene(
        &store,
        "s_voice",
        pos(1, 1, 1),
        "Audience",
        "Archon Vey frowned. \"I don't care what the council thinks,\" he snapped.",
    );

    // Default check: voice_drift is OFF.
    let default_findings = check(&store, &Scope::Author).unwrap();
    assert!(default_findings.iter().all(|f| f.rule != RULE_VOICE_DRIFT));

    // Explicitly enabled (empty skip list): voice_drift fires!
    let opts = CheckOpts {
        skip: vec![],
        ..CheckOpts::default()
    };
    let enabled_findings = check_with(&store, &Scope::Author, &opts).unwrap();
    assert!(
        enabled_findings
            .iter()
            .any(|f| f.rule == RULE_VOICE_DRIFT && f.message.contains("don't")),
        "{enabled_findings:#?}"
    );
}

/// #43: critic free-contradiction context assembly & parsing with exact context_sent.
#[test]
fn free_contradiction_builds_scoped_context_and_records_context_sent() {
    let store = Store::open_memory().unwrap();
    let ent = EntityId::from_string("ent_mira");
    store
        .upsert_entity(&Entity {
            id: ent.clone(),
            kind: EntityKind::Character,
            canonical: "Mira".into(),
            notes: String::new(),
        })
        .unwrap();
    store
        .insert_fact(&Fact {
            id: FactId::from_string("f_eyes"),
            subject: ent.clone(),
            predicate: "eye_color".into(),
            object: FactObject::Literal("green".into()),
            true_from: pos(1, 1, 1),
            true_until: None,
            revealed_at: pos(1, 1, 1),
            known_by: vec![],
            provenance: Provenance::Author,
            confidence: Confidence::Asserted,
            note: String::new(),
            when: None,
        })
        .unwrap();
    let sc = add_scene(
        &store,
        "s_critic",
        pos(1, 2, 1),
        "Mirror",
        "Mira stared at her bright blue eyes in the mirror.",
    );
    let ctx = build_free_contradiction_context(&store, &Scope::Author, &sc)
        .unwrap()
        .expect("context should be built");
    assert!(ctx.context_sent.contains("green"));
    assert!(ctx.context_sent.contains("bright blue eyes"));

    let mock_reply = serde_json::json!({
        "contradictions": [{
            "fact_id": "f_eyes",
            "chunk_id": ctx.chunk_ids[0].as_str(),
            "severity": "error",
            "message": "Prose describes Mira's eyes as blue, contradicting f_eyes (green)."
        }]
    })
    .to_string();
    let findings = parse_free_contradiction_findings(&ctx, &mock_reply);
    assert_eq!(findings.len(), 1);
    assert_eq!(findings[0].rule, RULE_FREE_CONTRADICTION);
    assert_eq!(
        findings[0].context_sent.as_deref(),
        Some(ctx.context_sent.as_str())
    );
}

/// #52: relationship change at chapter 31 appears as a derived register rule
/// change at 1.31.1 and never leaks to a scope before chapter 31.
#[test]
fn register_rules_derive_from_relationship_facts_respecting_scope() {
    let store = Store::open_memory().unwrap();
    let a = EntityId::from_string("ent_a");
    let b = EntityId::from_string("ent_b");
    for (id, name) in [(&a, "Kael"), (&b, "Sera")] {
        store
            .upsert_entity(&Entity {
                id: id.clone(),
                kind: EntityKind::Character,
                canonical: name.into(),
                notes: String::new(),
            })
            .unwrap();
    }
    store
        .insert_fact(&Fact {
            id: FactId::from_string("f_rel_1"),
            subject: a.clone(),
            predicate: "relationship_to".into(),
            object: FactObject::Literal("formal superior to Sera".into()),
            true_from: pos(1, 1, 1),
            true_until: Some(pos(1, 31, 1)),
            revealed_at: pos(1, 1, 1),
            known_by: vec![],
            provenance: Provenance::Author,
            confidence: Confidence::Asserted,
            note: String::new(),
            when: None,
        })
        .unwrap();
    store
        .insert_fact(&Fact {
            id: FactId::from_string("f_rel_31"),
            subject: a.clone(),
            predicate: "relationship_to".into(),
            object: FactObject::Literal("sworn equal to Sera".into()),
            true_from: pos(1, 31, 1),
            true_until: None,
            revealed_at: pos(1, 31, 1),
            known_by: vec![],
            provenance: Provenance::Author,
            confidence: Confidence::Asserted,
            note: String::new(),
            when: None,
        })
        .unwrap();

    let ch30 = derive_register_rules(
        &store,
        &Scope::Translator {
            upto: Position::end_of_chapter(1, 30),
            redact: Default::default(),
        },
    )
    .unwrap();
    assert_eq!(ch30.len(), 1);
    assert!(ch30[0].register.contains("formal superior"));

    let ch31 = derive_register_rules(
        &store,
        &Scope::Translator {
            upto: Position::end_of_chapter(1, 31),
            redact: Default::default(),
        },
    )
    .unwrap();
    assert_eq!(ch31.len(), 2);
    assert!(ch31
        .iter()
        .any(|r| r.from == pos(1, 31, 1) && r.register.contains("sworn equal")));
}

/// #47: editing chapter 8 flags facts sourced in chapter 8; retconning a fact
/// flags dependent facts and chunks.
#[test]
fn stale_fact_flagging_on_chapter_and_provenance_edits() {
    let store = Store::open_memory().unwrap();
    let ent = EntityId::from_string("ent_hero");
    store
        .upsert_entity(&Entity {
            id: ent.clone(),
            kind: EntityKind::Character,
            canonical: "Rowan".into(),
            notes: String::new(),
        })
        .unwrap();
    let sc8 = add_scene(
        &store,
        "sc_8",
        pos(1, 8, 1),
        "Ch 8",
        "Rowan crossed the bridge.",
    );
    let ch8_id = store.chunk_ids_for_scene(&sc8).unwrap()[0].clone();
    let _sc9 = add_scene(
        &store,
        "sc_9",
        pos(1, 9, 1),
        "Ch 9",
        "Rowan reached the tower.",
    );

    let f8 = Fact {
        id: FactId::from_string("f_ch8"),
        subject: ent.clone(),
        predicate: "crossed".into(),
        object: FactObject::Literal("bridge".into()),
        true_from: pos(1, 8, 1),
        true_until: None,
        revealed_at: pos(1, 8, 1),
        known_by: vec![],
        provenance: Provenance::Extracted {
            model: "local".into(),
            chunk: Some(ch8_id.clone()),
        },
        confidence: Confidence::Asserted,
        note: String::new(),
        when: None,
    };
    let f9 = Fact {
        id: FactId::from_string("f_ch9"),
        subject: ent.clone(),
        predicate: "reached".into(),
        object: FactObject::Literal("tower".into()),
        true_from: pos(1, 9, 1),
        true_until: None,
        revealed_at: pos(1, 9, 1),
        known_by: vec![],
        provenance: Provenance::Author,
        confidence: Confidence::Asserted,
        note: String::new(),
        when: None,
    };
    store.insert_fact(&f8).unwrap();
    store.insert_fact(&f9).unwrap();

    // Editing chapter 8 flags f_ch8 and NOT f_ch9.
    let flagged = flag_stale_for_scene_edit(&store, &sc8, &pos(1, 8, 1), &[ch8_id]).unwrap();
    assert_eq!(flagged, vec![FactId::from_string("f_ch8")]);

    // Retconning f_ch8 flags dependent f_ch9 and chunks mentioning Rowan.
    let rep = flag_stale_for_fact_edit(&store, &f8, "Retcon").unwrap();
    assert!(rep.flagged_facts.contains(&FactId::from_string("f_ch9")));
    assert!(!rep.flagged_chunks.is_empty());

    // Non-Author scopes never see stale flags.
    assert!(list_stale_flags(
        &store,
        &Scope::Reader {
            upto: Position::end_of_chapter(1, 10)
        }
    )
    .unwrap()
    .is_empty());
    assert!(!list_stale_flags(&store, &Scope::Author).unwrap().is_empty());
}

/// #48 & #37 & #40: Seeded-error benchmark computing precision & recall across
/// deterministic checker rules and asserting M2 precision targets (>= 90%).
#[test]
fn seeded_error_benchmark_meets_m2_precision_and_recall_targets() {
    let store = Store::open_memory().unwrap();
    let mira = EntityId::from_string("ent_mira");
    let ship = EntityId::from_string("ent_ship");
    for (id, kind, name) in [
        (&mira, EntityKind::Character, "Commander Vale"),
        (&ship, EntityKind::Object, "Starlight"),
    ] {
        store
            .upsert_entity(&Entity {
                id: id.clone(),
                kind,
                canonical: name.into(),
                notes: String::new(),
            })
            .unwrap();
    }
    store
        .upsert_alias(&Alias {
            id: AliasId::from_string("a1"),
            entity: mira.clone(),
            name: "Mira".into(),
            known_from: pos(1, 1, 1),
            known_until: None,
            register: None,
        })
        .unwrap();
    store
        .upsert_alias(&Alias {
            id: AliasId::from_string("a2"),
            entity: mira.clone(),
            name: "Commander Vale".into(),
            known_from: pos(1, 5, 1),
            known_until: None,
            register: None,
        })
        .unwrap();
    store
        .upsert_alias(&Alias {
            id: AliasId::from_string("a3"),
            entity: ship.clone(),
            name: "Starlight".into(),
            known_from: pos(1, 1, 1),
            known_until: None,
            register: None,
        })
        .unwrap();

    // Seeded errors (expected true positives):
    // 1. early_reveal at 1.1.1 ("Commander Vale" before 1.5.1)
    // 2. early_reveal at 1.2.1 ("Commander Vale" before 1.5.1)
    // 3. glossary_drift at 1.3.1 ("Starlgiht" -> "Starlight")
    // 4. contradiction_structured (status alive vs dead overlapping)
    // 5. dropped_thread (opened at 1.1.1, max_gap 2, frontier at 1.6.1)
    // 6. overdue_payoff (load_bearing thread unpaid past node end 1.4.1)
    // 7. missed_beat (fact f_beat planned for 1.1.1..1.4.1, never revealed/marked there)
    // 8. unplanned_span (scene at 1.6.1 outside plan nodes)
    add_scene(
        &store,
        "s1",
        pos(1, 1, 1),
        "Ch1",
        "Mira heard Commander Vale aboard Starlight.",
    );
    add_scene(
        &store,
        "s2",
        pos(1, 2, 1),
        "Ch2",
        "Commander Vale checked Starlight's helm.",
    );
    add_scene(
        &store,
        "s3",
        pos(1, 3, 1),
        "Ch3",
        "Mira inspected Starlgiht before departure.",
    );
    add_scene(
        &store,
        "s5",
        pos(1, 5, 1),
        "Ch5",
        "Commander Vale took command of Starlight.",
    );
    add_scene(
        &store,
        "s6",
        pos(1, 6, 1),
        "Ch6",
        "Mira sailed Starlight past the reef.",
    );

    for (fid, val) in [("f_alive", "alive"), ("f_dead", "dead")] {
        store
            .insert_fact(&Fact {
                id: FactId::from_string(fid),
                subject: mira.clone(),
                predicate: "status".into(),
                object: FactObject::Literal(val.into()),
                true_from: pos(1, 1, 1),
                true_until: None,
                revealed_at: pos(1, 1, 1),
                known_by: vec![],
                provenance: Provenance::Author,
                confidence: Confidence::Asserted,
                note: String::new(),
                when: None,
            })
            .unwrap();
    }
    store
        .insert_fact(&Fact {
            id: FactId::from_string("f_beat"),
            subject: ship.clone(),
            predicate: "engine".into(),
            object: FactObject::Literal("damaged".into()),
            true_from: pos(1, 5, 1),
            true_until: None,
            revealed_at: pos(1, 5, 1),
            known_by: vec![],
            provenance: Provenance::Author,
            confidence: Confidence::Asserted,
            note: String::new(),
            when: None,
        })
        .unwrap();
    let tid = ThreadId::from_string("t_drop");
    store
        .upsert_thread(&Thread {
            id: tid.clone(),
            title: "Missing key".into(),
            status: ThreadStatus::Open,
            opened_at: Some(pos(1, 1, 1)),
            paid_at: None,
            max_gap: Some(2),
            load_bearing: true,
            entities: vec![mira.clone()],
            notes: String::new(),
        })
        .unwrap();
    store
        .insert_node(&PlanNode {
            id: NodeId::from_string("n_act1"),
            parent: None,
            order: 0,
            label: "Act 1".into(),
            span: (pos(1, 1, 1), Some(pos(1, 4, 1))),
            summary: String::new(),
            synopsis: None,
            synopsis_provenance: None,
            threads: vec![tid],
            facts_to_establish: vec![FactId::from_string("f_beat")],
            facts_to_plant: vec![],
            status: NodeStatus::Written,
        })
        .unwrap();
    store
        .insert_node(&PlanNode {
            id: NodeId::from_string("n_ch5"),
            parent: None,
            order: 1,
            label: "Ch 5".into(),
            span: (pos(1, 5, 1), Some(pos(1, 6, 1))),
            summary: String::new(),
            synopsis: None,
            synopsis_provenance: None,
            threads: vec![],
            facts_to_establish: vec![],
            facts_to_plant: vec![],
            status: NodeStatus::Written,
        })
        .unwrap();

    let findings = check(&store, &Scope::Author).unwrap();
    let expected_rules = [
        RULE_EARLY_REVEAL,
        RULE_GLOSSARY_DRIFT,
        RULE_CONTRADICTION,
        RULE_DROPPED_THREAD,
        RULE_OVERDUE_PAYOFF,
        RULE_MISSED_BEAT,
        RULE_UNPLANNED_SPAN,
    ];
    let mut tp = 0usize;
    let mut fp = 0usize;
    let mut early_tp = 0usize;
    let mut early_fp = 0usize;

    for f in &findings {
        if f.rule == RULE_EARLY_REVEAL {
            let ch = f.position.map(|p| p.chapter).unwrap_or(0);
            if ch == 1 || ch == 2 {
                early_tp += 1;
                tp += 1;
            } else {
                early_fp += 1;
                fp += 1;
            }
        } else if expected_rules.contains(&f.rule.as_str()) {
            tp += 1;
        } else {
            fp += 1;
        }
    }

    let early_precision = early_tp as f64 / (early_tp + early_fp).max(1) as f64;
    let overall_precision = tp as f64 / (tp + fp).max(1) as f64;
    let overall_recall = tp as f64 / 8.0;

    assert!(
        early_precision >= 0.90,
        "early_reveal precision {early_precision:.2} < 0.90 (tp={early_tp}, fp={early_fp})"
    );
    assert!(
        overall_precision >= 0.90,
        "overall precision {overall_precision:.2} < 0.90 (tp={tp}, fp={fp})"
    );
    assert!(
        overall_recall >= 0.85,
        "overall recall {overall_recall:.2} < 0.85 (tp={tp}/8, findings={findings:#?})"
    );
}
