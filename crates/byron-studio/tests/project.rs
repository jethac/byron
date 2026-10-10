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
    let meta = path.join("studio.json");
    let mut v: serde_json::Value = serde_json::from_slice(&std::fs::read(&meta).unwrap()).unwrap();
    v["version"] = serde_json::json!(999);
    std::fs::write(meta, serde_json::to_vec(&v).unwrap()).unwrap();
    assert!(StudioProject::open(&path).is_err());
}
