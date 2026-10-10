use byron_studio::*;
use tempfile::tempdir;

fn fact(subject: EntityId, value: &str) -> Fact {
    Fact {
        id: FactId::new(),
        subject,
        predicate: "status".into(),
        object: FactObject::Literal(value.into()),
        true_from: Position::new(1, 1, 1),
        true_until: None,
        revealed_at: Position::new(1, 1, 1),
        known_by: vec![],
        provenance: Provenance::Imported {
            source: "Mission transcript, line 12".into(),
        },
        confidence: Confidence::Asserted,
        note: "Source note".into(),
        when: None,
    }
}

#[test]
fn unicode_and_empty_prose_survive_close_and_reopen() {
    let d = tempdir().unwrap();
    let path = d.path().join("story.byron");
    let project = StudioProject::create(&path, "My story", "original").unwrap();
    let snap = project.create_scene("Scene one", "1.1.1").unwrap();
    let id = snap.scenes[0].id.clone();
    let text = "  The sky…\n\n日本語の台詞。🛩️\n\n";
    project.save_scene(&id, text).unwrap();
    drop(project);
    let project = StudioProject::open(&path).unwrap();
    assert_eq!(project.snapshot().unwrap().scenes[0].text, text);
    project.save_scene(&id, "").unwrap();
    drop(project);
    assert_eq!(
        StudioProject::open(&path)
            .unwrap()
            .snapshot()
            .unwrap()
            .scenes[0]
            .text,
        ""
    );
}

#[test]
fn fix_it_keeps_source_ids_and_provenance_without_editing_source() {
    let d = tempdir().unwrap();
    let path = d.path().join("reference.byron");
    let source = StudioProject::create(&path, "Reference canon", "reference").unwrap();
    let entity = Entity {
        id: EntityId::new(),
        kind: EntityKind::Character,
        canonical: "Pilot".into(),
        notes: "Reference note".into(),
    };
    source.upsert_entity(entity.clone()).unwrap();
    let original = fact(entity.id.clone(), "missing");
    source.upsert_fact(original.clone()).unwrap();
    source.create_scene("Notes", "1.1.1").unwrap();
    source.capture_note("Private research notes").unwrap();
    let fork = source
        .fork_to(&d.path().join("fix-it.byron"), "My fix-it")
        .unwrap();
    let mut changed = original.clone();
    changed.object = FactObject::Literal("rescued".into());
    changed.note = "Intentional divergence: rescue succeeds".into();
    fork.upsert_fact(changed).unwrap();
    let s = source.snapshot().unwrap();
    let f = fork.snapshot().unwrap();
    assert_eq!(s.facts[0].object, FactObject::Literal("missing".into()));
    assert_eq!(f.facts[0].id, original.id);
    assert_eq!(f.facts[0].provenance, original.provenance);
    assert_eq!(f.project.kind, "fix_it");
    assert_eq!(
        f.project.source_path.as_deref(),
        Some(s.project.path.as_str())
    );
    assert_eq!(f.notebook[0].body, "Private research notes");
}

#[test]
fn opening_a_missing_or_unrecognized_directory_does_not_create_a_database() {
    let d = tempdir().unwrap();
    let path = d.path().join("missing.byron");
    assert!(StudioProject::open(&path).is_err());
    assert!(!path.exists());
    std::fs::create_dir(&path).unwrap();
    assert!(StudioProject::open(&path).is_err());
    assert!(!path.join("canon.db").exists());
}

#[test]
fn creation_and_fork_never_overwrite_existing_projects() {
    let d = tempdir().unwrap();
    let path = d.path().join("story.byron");
    let p = StudioProject::create(&path, "Keep me", "original").unwrap();
    p.create_scene("Keep scene", "1.1.1").unwrap();
    assert!(StudioProject::create(&path, "Overwrite", "original").is_err());
    assert!(p.fork_to(&path, "Overwrite").is_err());
    assert_eq!(p.snapshot().unwrap().project.title, "Keep me");
    assert_eq!(p.snapshot().unwrap().scenes.len(), 1);
}

#[test]
fn invalid_edits_leave_existing_work_untouched() {
    let d = tempdir().unwrap();
    let p = StudioProject::create(&d.path().join("story.byron"), "Story", "original").unwrap();
    p.create_scene("One", "1.1.1").unwrap();
    assert!(p.create_scene("Duplicate position", "1.1.1").is_err());
    assert!(p.create_scene("Paragraph position", "1.1.1.2").is_err());
    assert!(p.save_scene("unknown", "Should not be inserted").is_err());
    assert!(p.upsert_fact(fact(EntityId::new(), "missing")).is_err());
    assert_eq!(p.snapshot().unwrap().scenes.len(), 1);
    assert!(p.snapshot().unwrap().facts.is_empty());
}

#[test]
fn manifest_versions_and_project_kind_are_validated() {
    let d = tempdir().unwrap();
    assert!(StudioProject::create(&d.path().join("invalid"), "Story", "anything").is_err());
    let path = d.path().join("story.byron");
    let p = StudioProject::create(&path, "Story", "original").unwrap();
    drop(p);
    let meta = path.join("byron.json");
    let mut v: serde_json::Value = serde_json::from_slice(&std::fs::read(&meta).unwrap()).unwrap();
    v["version"] = serde_json::json!("999");
    std::fs::write(meta, serde_json::to_vec(&v).unwrap()).unwrap();
    assert!(StudioProject::open(&path).is_err());
}

#[test]
fn markers_validate_unicode_selection_boundaries_and_keep_evidence() {
    let d = tempdir().unwrap();
    let p = StudioProject::create(&d.path().join("story.byron"), "Story", "original").unwrap();
    let s = p.create_scene("One", "1.1.1").unwrap();
    p.save_scene(&s.scenes[0].id, "日本語の約束。 Later payoff.")
        .unwrap();
    let chunk = p.store().chunks(&Scope::Author, None).unwrap().remove(0);
    let marker = Marker {
        id: MarkerId::new(),
        span: Span {
            chunk: chunk.id.clone(),
            byte_start: 0,
            byte_end: 6,
        },
        position: chunk.position,
        kind: MarkerKind::Foreshadow,
        thread: None,
        fact: None,
        note: "Keep this promise".into(),
        note_visibility: NoteVisibility::Author,
    };
    assert_eq!(p.upsert_marker(marker.clone()).unwrap().markers.len(), 1);
    let mut bad = marker;
    bad.id = MarkerId::new();
    bad.span.byte_start = 1;
    assert!(p.upsert_marker(bad).is_err());
    assert_eq!(p.snapshot().unwrap().markers.len(), 1);
}

#[test]
fn plans_and_voice_phases_can_be_saved_without_a_model() {
    let d = tempdir().unwrap();
    let p = StudioProject::create(&d.path().join("story.byron"), "Story", "original").unwrap();
    let entity = Entity {
        id: EntityId::new(),
        kind: EntityKind::Character,
        canonical: "Pilot".into(),
        notes: String::new(),
    };
    p.upsert_entity(entity.clone()).unwrap();
    let plan = PlanNode {
        id: NodeId::new(),
        parent: None,
        order: 0,
        label: "chapter".into(),
        span: (Position::new(1, 1, 1), Some(Position::new(1, 2, 1))),
        summary: "The author outlines a rescue".into(),
        synopsis: None,
        synopsis_provenance: None,
        threads: vec![],
        facts_to_establish: vec![],
        facts_to_plant: vec![],
        status: NodeStatus::Planned,
    };
    p.upsert_plan(plan).unwrap();
    p.upsert_phase(VoicePhase {
        id: PhaseId::new(),
        entity: entity.id.clone(),
        label: "Before rescue".into(),
        from: Position::new(1, 1, 1),
        until: None,
        card: serde_json::Map::new(),
        examples_from_prose: false,
    })
    .unwrap();
    assert_eq!(p.snapshot().unwrap().plans.len(), 1);
    assert_eq!(p.snapshot().unwrap().phases[0].label, "Before rescue");
    assert!(p
        .upsert_phase(VoicePhase {
            id: PhaseId::new(),
            entity: entity.id,
            label: "Overlapping".into(),
            from: Position::new(1, 1, 2),
            until: None,
            card: serde_json::Map::new(),
            examples_from_prose: false
        })
        .is_err());
}

#[test]
fn editing_marked_prose_saves_the_text_and_preserves_the_annotation_in_review() {
    let d = tempdir().unwrap();
    let p = StudioProject::create(&d.path().join("story.byron"), "Story", "original").unwrap();
    let s = p.create_scene("One", "1.1.1").unwrap();
    let scene_id = &s.scenes[0].id;
    p.save_scene(scene_id, "A promise is made.").unwrap();
    let chunk = p.store().chunks(&Scope::Author, None).unwrap().remove(0);
    let marker = Marker {
        id: MarkerId::new(),
        span: Span {
            chunk: chunk.id,
            byte_start: 2,
            byte_end: 9,
        },
        position: chunk.position,
        kind: MarkerKind::Foreshadow,
        thread: None,
        fact: None,
        note: "This promise needs a payoff".into(),
        note_visibility: NoteVisibility::Author,
    };
    p.upsert_marker(marker.clone()).unwrap();
    let snap = p
        .save_scene(scene_id, "A difficult promise is made.")
        .unwrap();
    assert_eq!(snap.scenes[0].text, "A difficult promise is made.");
    let proposals = p.store().proposals(None, Some("marker_reanchor")).unwrap();
    assert_eq!(proposals.len(), 1);
    assert_eq!(
        proposals[0].2["marker"]["note"],
        "This promise needs a payoff"
    );
    assert_eq!(proposals[0].2["selected_text"], "promise");
    assert_eq!(proposals[0].2["marker"]["id"], marker.id.as_str());
    assert!(snap.markers.is_empty());
    assert_eq!(snap.proposals.len(), 1);
    assert_eq!(snap.proposals[0].kind, "marker_reanchor");
    drop(p);
    assert_eq!(
        StudioProject::open(&d.path().join("story.byron"))
            .unwrap()
            .snapshot()
            .unwrap()
            .proposals
            .len(),
        1
    );
}

#[test]
fn editor_selection_uses_utf16_and_anchors_the_correct_repeated_phrase() {
    let d = tempdir().unwrap();
    let p = StudioProject::create(&d.path().join("story.byron"), "Story", "original").unwrap();
    let s = p.create_scene("One", "1.1.1").unwrap();
    p.save_scene(&s.scenes[0].id, "🛩️ A promise.\n\n  A promise again.  ")
        .unwrap();
    let selection = MarkerSelection {
        scene_id: s.scenes[0].id.clone(),
        start: 20,
        end: 27,
        kind: MarkerKind::Foreshadow,
        note: "The second promise".into(),
        thread: None,
        fact: None,
        proposal_id: None,
        clear_thread: false,
        clear_fact: false,
    };
    let snapshot = p.mark_selection(selection).unwrap();
    assert_eq!(snapshot.markers[0].span.byte_start, 22);
    assert_eq!(snapshot.markers[0].span.byte_end, 29);
    assert_eq!(snapshot.markers[0].note, "The second promise");
    let invalid = MarkerSelection {
        scene_id: s.scenes[0].id.clone(),
        start: 1,
        end: 2,
        kind: MarkerKind::Note,
        note: String::new(),
        thread: None,
        fact: None,
        proposal_id: None,
        clear_thread: false,
        clear_fact: false,
    };
    assert!(p.mark_selection(invalid).is_err());
    assert_eq!(p.snapshot().unwrap().markers.len(), 1);
}

#[test]
fn reattaching_an_edited_marker_preserves_its_id_and_note_and_closes_review() {
    let d = tempdir().unwrap();
    let p = StudioProject::create(&d.path().join("story.byron"), "Story", "original").unwrap();
    let s = p.create_scene("One", "1.1.1").unwrap();
    let id = s.scenes[0].id.clone();
    p.save_scene(&id, "A promise is made.").unwrap();
    let first = p
        .mark_selection(MarkerSelection {
            scene_id: id.clone(),
            start: 2,
            end: 9,
            kind: MarkerKind::Foreshadow,
            note: "Keep this annotation".into(),
            thread: None,
            fact: None,
            proposal_id: None,
            clear_thread: false,
            clear_fact: false,
        })
        .unwrap();
    let old_id = first.markers[0].id.clone();
    let changed = p.save_scene(&id, "A difficult promise is made.").unwrap();
    let proposal_id = changed.proposals[0].id.clone();
    let reattached = p
        .mark_selection(MarkerSelection {
            scene_id: id,
            start: 12,
            end: 19,
            kind: MarkerKind::Note,
            note: String::new(),
            thread: None,
            fact: None,
            proposal_id: Some(proposal_id),
            clear_thread: false,
            clear_fact: false,
        })
        .unwrap();
    assert_eq!(reattached.markers[0].id, old_id);
    assert_eq!(reattached.markers[0].note, "Keep this annotation");
    assert_eq!(reattached.markers[0].kind, MarkerKind::Foreshadow);
    assert!(reattached.proposals.is_empty());
    assert!(!reattached
        .findings
        .iter()
        .any(|f| f.rule == "marker_needs_review"));
}

#[test]
fn continuity_runs_are_durable_and_replace_prior_results_without_duplicates() {
    let d = tempdir().unwrap();
    let path = d.path().join("story.byron");
    let p = StudioProject::create(&path, "Story", "original").unwrap();
    let e = Entity {
        id: EntityId::new(),
        kind: EntityKind::Character,
        canonical: "Secret Pilot".into(),
        notes: String::new(),
    };
    p.upsert_entity(e.clone()).unwrap();
    p.upsert_alias(Alias {
        id: AliasId::new(),
        entity: e.id,
        name: "Secret Pilot".into(),
        known_from: Position::new(1, 5, 1),
        known_until: None,
        register: None,
    })
    .unwrap();
    let snap = p.create_scene("One", "1.1.1").unwrap();
    let id = snap.scenes[0].id.clone();
    p.save_scene(&id, "Secret Pilot landed.").unwrap();
    let first = p.check().unwrap();
    let second = p.check().unwrap();
    assert!(!first.findings.is_empty());
    assert_eq!(first.findings.len(), second.findings.len());
    assert_eq!(first.findings[0].id, second.findings[0].id);
    drop(p);
    let p = StudioProject::open(&path).unwrap();
    assert_eq!(p.snapshot().unwrap().findings.len(), first.findings.len());
    p.save_scene(&id, "A figure landed.").unwrap();
    assert!(p.check().unwrap().findings.is_empty());
}

#[test]
fn running_continuity_does_not_discard_pending_annotation_review() {
    let d = tempdir().unwrap();
    let p = StudioProject::create(&d.path().join("story.byron"), "Story", "original").unwrap();
    let s = p.create_scene("One", "1.1.1").unwrap();
    let id = s.scenes[0].id.clone();
    p.save_scene(&id, "A promise.").unwrap();
    p.mark_selection(MarkerSelection {
        scene_id: id.clone(),
        start: 2,
        end: 9,
        kind: MarkerKind::Foreshadow,
        note: "Keep me".into(),
        thread: None,
        fact: None,
        proposal_id: None,
        clear_thread: false,
        clear_fact: false,
    })
    .unwrap();
    p.save_scene(&id, "A difficult promise.").unwrap();
    let checked = p.check().unwrap();
    assert_eq!(checked.proposals.len(), 1);
    assert!(checked
        .findings
        .iter()
        .any(|f| f.rule == "marker_needs_review"));
    let rejected = p.reject_proposal(&checked.proposals[0].id).unwrap();
    assert!(rejected.proposals.is_empty());
    assert!(!rejected
        .findings
        .iter()
        .any(|f| f.rule == "marker_needs_review"));
}

#[test]
fn canon_supports_chapter_boundaries_and_pre_story_history() {
    let d = tempdir().unwrap();
    let p =
        StudioProject::create(&d.path().join("reference.byron"), "Reference", "reference").unwrap();
    let e = Entity {
        id: EntityId::new(),
        kind: EntityKind::Character,
        canonical: "Pilot".into(),
        notes: String::new(),
    };
    p.upsert_entity(e.clone()).unwrap();
    p.upsert_alias(Alias {
        id: AliasId::new(),
        entity: e.id.clone(),
        name: "Callsign".into(),
        known_from: Position::chapter_start(1, 1),
        known_until: None,
        register: None,
    })
    .unwrap();
    let mut f = fact(e.id, "active");
    f.true_from = Position::new(1, 0, 0);
    f.revealed_at = Position::chapter_start(1, 1);
    let snap = p.upsert_fact(f).unwrap();
    assert_eq!(snap.facts[0].true_from, Position::new(1, 0, 0));
    assert_eq!(snap.aliases[0].known_from, Position::chapter_start(1, 1));
}
