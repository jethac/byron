//! Plan and marker link acceptance (#100): explicit valid thread/fact
//! choices at the service boundary, links durable across reopen and the
//! Author archive, Author-only plan context kept out of scoped kits, and
//! UI-created links reaching the missed-beat checker rule.

use byron_formats::{export_series, import_series};
use byron_studio::*;
use tempfile::tempdir;

fn pilot(id: &str) -> Entity {
    Entity {
        id: EntityId::from_string(id),
        kind: EntityKind::Character,
        canonical: "Pilot".into(),
        notes: String::new(),
    }
}

fn status_fact(id: &str, revealed: Position) -> Fact {
    Fact {
        id: FactId::from_string(id),
        subject: EntityId::from_string("pilot"),
        predicate: "status".into(),
        object: FactObject::Literal("grounded".into()),
        true_from: Position::new(1, 1, 1),
        true_until: None,
        revealed_at: revealed,
        known_by: vec![],
        provenance: Provenance::Author,
        confidence: Confidence::Asserted,
        note: String::new(),
        when: None,
    }
}

fn open_thread(id: &str) -> Thread {
    Thread {
        id: ThreadId::from_string(id),
        title: "Repair arc".into(),
        status: ThreadStatus::Open,
        opened_at: Some(Position::new(1, 1, 1)),
        paid_at: None,
        max_gap: None,
        load_bearing: false,
        entities: vec![],
        notes: String::new(),
    }
}

fn plan_with_links(threads: Vec<ThreadId>, fte: Vec<FactId>, ftp: Vec<FactId>) -> PlanNode {
    PlanNode {
        id: NodeId::from_string("arc"),
        parent: None,
        order: 0,
        label: "Book One".into(),
        span: (Position::new(1, 1, 1), Some(Position::new(1, 1, 2))),
        summary: "The author outlines a repair".into(),
        synopsis: None,
        synopsis_provenance: None,
        threads,
        facts_to_establish: fte,
        facts_to_plant: ftp,
        status: NodeStatus::Planned,
    }
}

fn project_with_prose(path: &std::path::Path) -> (StudioProject, String) {
    let project = StudioProject::create(path, "Story", "original").unwrap();
    let snap = project.create_scene("Scene one", "1.1.1").unwrap();
    let id = snap.scenes[0].id.clone();
    project
        .save_scene(
            &id,
            "First beat prose.\n\nSecond beat prose.\n\nThird beat.",
        )
        .unwrap();
    (project, id)
}

#[test]
fn plan_links_reject_unknown_thread_and_fact_choices() {
    let d = tempdir().unwrap();
    let (project, _) = project_with_prose(&d.path().join("story.byron"));
    project.upsert_entity(pilot("pilot")).unwrap();
    let fact = status_fact("status", Position::new(1, 1, 1));
    project.upsert_fact(fact).unwrap();

    // An unknown fact choice is already refused; the same must hold for an
    // unknown thread choice, or the Map form could save dangling links.
    let err = project
        .upsert_plan(plan_with_links(
            vec![],
            vec![FactId::from_string("missing-fact")],
            vec![],
        ))
        .unwrap_err();
    assert!(
        err.to_string().contains("missing-fact"),
        "unexpected error: {err}"
    );
    let err = project
        .upsert_plan(plan_with_links(
            vec![ThreadId::from_string("missing-thread")],
            vec![],
            vec![FactId::from_string("status")],
        ))
        .unwrap_err();
    assert!(
        err.to_string().contains("missing-thread"),
        "unexpected error: {err}"
    );
    // A failed link edit must not half-write the node.
    assert!(project.snapshot().unwrap().plans.is_empty());
}

#[test]
fn plan_and_marker_links_survive_close_and_reopen() {
    let d = tempdir().unwrap();
    let path = d.path().join("story.byron");
    let (project, scene) = project_with_prose(&path);
    project.upsert_entity(pilot("pilot")).unwrap();
    project.upsert_thread(open_thread("repair")).unwrap();
    project
        .upsert_fact(status_fact("status", Position::new(1, 1, 1)))
        .unwrap();
    project
        .upsert_plan(plan_with_links(
            vec![ThreadId::from_string("repair")],
            vec![FactId::from_string("status")],
            vec![FactId::from_string("status")],
        ))
        .unwrap();
    project
        .mark_selection(MarkerSelection {
            scene_id: scene.clone(),
            start: 0,
            end: 5,
            kind: MarkerKind::Foreshadow,
            note: "Pay this off".into(),
            thread: Some("repair".into()),
            fact: Some("status".into()),
            proposal_id: None,
            clear_thread: false,
            clear_fact: false,
        })
        .unwrap();
    drop(project);
    let reopened = StudioProject::open(&path).unwrap();
    let snap = reopened.snapshot().unwrap();
    let plan = &snap.plans[0];
    assert_eq!(plan.threads, vec![ThreadId::from_string("repair")]);
    assert_eq!(plan.facts_to_establish, vec![FactId::from_string("status")]);
    assert_eq!(plan.facts_to_plant, vec![FactId::from_string("status")]);
    let marker = &snap.markers[0];
    assert_eq!(marker.thread.as_ref().map(|t| t.as_str()), Some("repair"));
    assert_eq!(marker.fact.as_ref().map(|f| f.as_str()), Some("status"));
}

#[test]
fn author_archive_roundtrip_preserves_plan_and_marker_links() {
    let d = tempdir().unwrap();
    let (project, scene) = project_with_prose(&d.path().join("story.byron"));
    project.upsert_entity(pilot("pilot")).unwrap();
    project.upsert_thread(open_thread("repair")).unwrap();
    project
        .upsert_fact(status_fact("status", Position::new(1, 1, 1)))
        .unwrap();
    project
        .upsert_plan(plan_with_links(
            vec![ThreadId::from_string("repair")],
            vec![FactId::from_string("status")],
            vec![],
        ))
        .unwrap();
    project
        .mark_selection(MarkerSelection {
            scene_id: scene,
            start: 0,
            end: 5,
            kind: MarkerKind::Foreshadow,
            note: "Pay this off".into(),
            thread: Some("repair".into()),
            fact: Some("status".into()),
            proposal_id: None,
            clear_thread: false,
            clear_fact: false,
        })
        .unwrap();
    let archive = d.path().join("archive");
    export_series(project.store(), &Scope::Author, &archive).unwrap();
    drop(project);
    let fresh =
        StudioProject::create(&d.path().join("restored.byron"), "Restored", "original").unwrap();
    import_series(fresh.store(), &archive).unwrap();
    let snap = fresh.snapshot().unwrap();
    assert_eq!(snap.plans[0].threads, vec![ThreadId::from_string("repair")]);
    assert_eq!(
        snap.plans[0].facts_to_establish,
        vec![FactId::from_string("status")]
    );
    assert_eq!(
        snap.markers[0].thread.as_ref().map(|t| t.as_str()),
        Some("repair")
    );
    assert_eq!(
        snap.markers[0].fact.as_ref().map(|f| f.as_str()),
        Some("status")
    );
}

#[test]
fn reader_kit_omits_author_plan_context_and_private_marker_notes() {
    let d = tempdir().unwrap();
    let (project, scene) = project_with_prose(&d.path().join("story.byron"));
    project.upsert_entity(pilot("pilot")).unwrap();
    project
        .upsert_fact(status_fact("status", Position::new(1, 1, 1)))
        .unwrap();
    let mut plan = plan_with_links(vec![], vec![], vec![FactId::from_string("status")]);
    plan.summary = "PRIVATE outline with a future twist".into();
    project.upsert_plan(plan).unwrap();
    project
        .mark_selection(MarkerSelection {
            scene_id: scene,
            start: 0,
            end: 5,
            kind: MarkerKind::Foreshadow,
            note: "PRIVATE payoff plan".into(),
            thread: None,
            fact: Some("status".into()),
            proposal_id: None,
            clear_thread: false,
            clear_fact: false,
        })
        .unwrap();
    let kit = d.path().join("reader-kit");
    let scope = Scope::Reader {
        upto: Position::new(1, 1, 2),
    };
    export_series(project.store(), &scope, &kit).unwrap();
    for entry in walk(&kit) {
        let body = std::fs::read_to_string(&entry).unwrap_or_default();
        assert!(
            !body.contains("PRIVATE outline"),
            "Author plan summary leaked into {}",
            entry.display()
        );
        assert!(
            !body.contains("PRIVATE payoff plan"),
            "Author marker note leaked into {}",
            entry.display()
        );
    }
}

fn walk(dir: &std::path::Path) -> Vec<std::path::PathBuf> {
    let mut out = Vec::new();
    for entry in std::fs::read_dir(dir).unwrap() {
        let entry = entry.unwrap().path();
        if entry.is_dir() {
            out.extend(walk(&entry));
        } else {
            out.push(entry);
        }
    }
    out
}

#[test]
fn reattachment_overrides_links_only_when_explicitly_supplied() {
    let d = tempdir().unwrap();
    let (project, scene) = project_with_prose(&d.path().join("story.byron"));
    project.upsert_entity(pilot("pilot")).unwrap();
    project.upsert_thread(open_thread("repair")).unwrap();
    project
        .upsert_fact(status_fact("status", Position::new(1, 1, 1)))
        .unwrap();
    project
        .upsert_fact(status_fact("later", Position::new(1, 1, 2)))
        .unwrap();

    // Original marker: linked to the repair thread, no fact.
    project
        .mark_selection(MarkerSelection {
            scene_id: scene.clone(),
            start: 0,
            end: 5,
            kind: MarkerKind::Foreshadow,
            note: "Original note".into(),
            thread: Some("repair".into()),
            fact: None,
            proposal_id: None,
            clear_thread: false,
            clear_fact: false,
        })
        .unwrap();
    let original = project.snapshot().unwrap().markers[0].clone();

    // Editing the prose detaches the marker into review.
    project
        .save_scene(
            &scene,
            "First beat rewritten.\n\nSecond beat prose.\n\nThird beat.",
        )
        .unwrap();
    let proposal = project.snapshot().unwrap().proposals[0].id.clone();

    // Reattach with an EXPLICIT fact link: the link changes, the note and
    // id are preserved.
    let snap = project
        .mark_selection(MarkerSelection {
            scene_id: scene.clone(),
            start: 0,
            end: 5,
            kind: MarkerKind::Foreshadow,
            note: String::new(),
            thread: None,
            fact: Some("later".into()),
            proposal_id: Some(proposal.clone()),
            clear_thread: false,
            clear_fact: false,
        })
        .unwrap();
    let marker = &snap.markers[0];
    assert_eq!(
        marker.id, original.id,
        "reattachment must keep the marker id"
    );
    assert_eq!(marker.note, "Original note");
    assert_eq!(marker.thread.as_ref().map(|t| t.as_str()), Some("repair"));
    assert_eq!(marker.fact.as_ref().map(|f| f.as_str()), Some("later"));

    // Editing again and reattaching WITHOUT links preserves the original.
    project
        .save_scene(
            &scene,
            "First beat redrafted.\n\nSecond beat prose.\n\nThird beat.",
        )
        .unwrap();
    let proposal = project.snapshot().unwrap().proposals[0].id.clone();
    let snap = project
        .mark_selection(MarkerSelection {
            scene_id: scene.clone(),
            start: 0,
            end: 5,
            kind: MarkerKind::Foreshadow,
            note: String::new(),
            thread: None,
            fact: None,
            proposal_id: Some(proposal),
            clear_thread: false,
            clear_fact: false,
        })
        .unwrap();
    let marker = &snap.markers[0];
    assert_eq!(marker.thread.as_ref().map(|t| t.as_str()), Some("repair"));
    assert_eq!(marker.fact.as_ref().map(|f| f.as_str()), Some("later"));

    // An explicitly supplied unknown choice is refused on reattachment too.
    project
        .save_scene(
            &scene,
            "First beat retouched.\n\nSecond beat prose.\n\nThird beat.",
        )
        .unwrap();
    let proposal = project.snapshot().unwrap().proposals[0].id.clone();
    let before = project.snapshot().unwrap();
    let err = project
        .mark_selection(MarkerSelection {
            scene_id: scene.clone(),
            start: 0,
            end: 5,
            kind: MarkerKind::Foreshadow,
            note: String::new(),
            thread: Some("missing-thread".into()),
            fact: None,
            proposal_id: Some(proposal),
            clear_thread: false,
            clear_fact: false,
        })
        .unwrap_err();
    // upsert_marker's existing validation message style (no ID echoed).
    assert!(
        err.to_string().contains("thread does not exist"),
        "unexpected error: {err}"
    );
    // The refused reattach left the review item pending and the marker as-is.
    let after = project.snapshot().unwrap();
    let same = after
        .markers
        .iter()
        .zip(before.markers.iter())
        .all(|(a, b)| a.id == b.id && a.span == b.span && a.thread == b.thread && a.fact == b.fact);
    assert!(same);
    assert_eq!(after.proposals.len(), 1);
}

#[test]
fn missed_beat_fires_from_plan_plant_links_and_clears_with_a_linked_marker() {
    let d = tempdir().unwrap();
    let (project, scene) = project_with_prose(&d.path().join("story.byron"));
    project.upsert_entity(pilot("pilot")).unwrap();
    project
        .upsert_fact(status_fact("status", Position::new(1, 2, 1)))
        .unwrap();
    // A bounded span whose end is visible (prose exists at 1.1.2) is judged;
    // the planted fact reveals after the span, so nothing covers it yet.
    let snap = project.create_scene("Scene two", "1.1.2").unwrap();
    let second = snap
        .scenes
        .iter()
        .find(|s| s.position == Position::new(1, 1, 2))
        .unwrap()
        .id
        .clone();
    project.save_scene(&second, "Later prose.").unwrap();
    project
        .upsert_plan(plan_with_links(
            vec![],
            vec![],
            vec![FactId::from_string("status")],
        ))
        .unwrap();

    // The planted fact is neither revealed nor marked inside the plan span:
    // the deterministic checker must report the missed beat from the
    // UI-created link.
    let snap = project.check().unwrap();
    let missed: Vec<_> = snap
        .findings
        .iter()
        .filter(|f| f.rule == "missed_beat")
        .collect();
    assert_eq!(missed.len(), 1, "expected a missed_beat finding");
    assert!(missed[0].message.contains("Book One"));

    // An explicitly linked marker covers the beat; the finding clears.
    project
        .mark_selection(MarkerSelection {
            scene_id: scene,
            start: 0,
            end: 5,
            kind: MarkerKind::Foreshadow,
            note: "Beat marker".into(),
            thread: None,
            fact: Some("status".into()),
            proposal_id: None,
            clear_thread: false,
            clear_fact: false,
        })
        .unwrap();
    let snap = project.check().unwrap();
    assert!(
        snap.findings.iter().all(|f| f.rule != "missed_beat"),
        "linked marker must cover the planned beat"
    );
}

#[test]
fn reattachment_clears_a_link_only_when_explicitly_requested() {
    let d = tempdir().unwrap();
    let (project, scene) = project_with_prose(&d.path().join("story.byron"));
    project.upsert_entity(pilot("pilot")).unwrap();
    project.upsert_thread(open_thread("repair")).unwrap();
    project
        .upsert_fact(status_fact("status", Position::new(1, 1, 1)))
        .unwrap();
    project
        .mark_selection(MarkerSelection {
            scene_id: scene.clone(),
            start: 0,
            end: 5,
            kind: MarkerKind::Foreshadow,
            note: "Original note".into(),
            thread: Some("repair".into()),
            fact: Some("status".into()),
            proposal_id: None,
            clear_thread: false,
            clear_fact: false,
        })
        .unwrap();

    // Explicit clear of the thread link; the fact link is kept.
    project
        .save_scene(
            &scene,
            "First beat rewritten.\n\nSecond beat prose.\n\nThird beat.",
        )
        .unwrap();
    let proposal = project.snapshot().unwrap().proposals[0].id.clone();
    let snap = project
        .mark_selection(MarkerSelection {
            scene_id: scene.clone(),
            start: 0,
            end: 5,
            kind: MarkerKind::Foreshadow,
            note: String::new(),
            thread: None,
            fact: None,
            proposal_id: Some(proposal),
            clear_thread: true,
            clear_fact: false,
        })
        .unwrap();
    let marker = &snap.markers[0];
    assert_eq!(marker.note, "Original note");
    assert_eq!(marker.thread, None, "explicit clear must remove the link");
    assert_eq!(marker.fact.as_ref().map(|f| f.as_str()), Some("status"));

    // Replacing and clearing the same link is refused — no guessing.
    project
        .save_scene(
            &scene,
            "First beat redrafted.\n\nSecond beat prose.\n\nThird beat.",
        )
        .unwrap();
    let proposal = project.snapshot().unwrap().proposals[0].id.clone();
    let err = project
        .mark_selection(MarkerSelection {
            scene_id: scene.clone(),
            start: 0,
            end: 5,
            kind: MarkerKind::Foreshadow,
            note: String::new(),
            thread: Some("repair".into()),
            fact: None,
            proposal_id: Some(proposal),
            clear_thread: true,
            clear_fact: false,
        })
        .unwrap_err();
    assert!(
        err.to_string().contains("either a thread link or clearing"),
        "unexpected error: {err}"
    );
    assert_eq!(project.snapshot().unwrap().proposals.len(), 1);

    // A brand-new marker has nothing to clear: the flags are refused.
    let err = project
        .mark_selection(MarkerSelection {
            scene_id: scene.clone(),
            start: 0,
            end: 5,
            kind: MarkerKind::Foreshadow,
            note: String::new(),
            thread: None,
            fact: None,
            proposal_id: None,
            clear_thread: true,
            clear_fact: false,
        })
        .unwrap_err();
    assert!(
        err.to_string()
            .contains("Only a reattachment can clear a marker link"),
        "unexpected error: {err}"
    );
}
