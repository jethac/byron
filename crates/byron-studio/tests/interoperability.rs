use byron_studio::*;
use tempfile::tempdir;

#[test]
fn desktop_projects_have_standard_manifests_and_preserve_extensions_in_forks() {
    let dir = tempdir().unwrap();
    let path = dir.path().join("reference.byron");
    let project = StudioProject::create(&path, "Reference", "reference").unwrap();
    let mut manifest = byron_formats::read_project_manifest(&path).unwrap();
    assert_eq!(manifest.kind, "reference");
    manifest
        .extensions
        .insert("research_source".into(), "Mission transcript".into());
    byron_formats::write_project_manifest(&path, &manifest).unwrap();
    drop(project);
    let project = StudioProject::open(&path).unwrap();
    let fork_path = dir.path().join("fork.byron");
    project.fork_to(&fork_path, "Fix-it").unwrap();
    let fork = byron_formats::read_project_manifest(&fork_path).unwrap();
    assert_eq!(fork.extensions["research_source"], "Mission transcript");
    assert_eq!(fork.kind, "fix_it");
}

#[test]
fn desktop_opens_standard_cli_projects_without_private_studio_metadata() {
    let dir = tempdir().unwrap();
    let path = dir.path().join("story.byron");
    std::fs::create_dir(&path).unwrap();
    byron_formats::write_project_manifest(
        &path,
        &byron_formats::ProjectManifest {
            format: byron_formats::PROJECT_FORMAT.into(),
            version: byron_formats::FORMAT_VERSION.into(),
            title: "Shared project".into(),
            kind: "original".into(),
            source_path: None,
            extensions: Default::default(),
        },
    )
    .unwrap();
    let store = Store::open(path.join("canon.db")).unwrap();
    store.capture_note("My untouched idea").unwrap();
    drop(store);
    let project = StudioProject::open(&path).unwrap();
    assert_eq!(
        project.snapshot().unwrap().notebook[0].body,
        "My untouched idea"
    );
    assert!(!path.join(".byron").exists());
}

#[test]
fn editing_fact_subject_persists_the_selected_character() {
    let dir = tempdir().unwrap();
    let project = StudioProject::create(&dir.path().join("story"), "Story", "original").unwrap();
    let entities: Vec<_> = ["First", "Second"]
        .into_iter()
        .map(|name| Entity {
            id: EntityId::new(),
            kind: EntityKind::Character,
            canonical: name.into(),
            notes: String::new(),
        })
        .collect();
    for entity in &entities {
        project.upsert_entity(entity.clone()).unwrap();
    }
    let mut fact = Fact {
        id: FactId::new(),
        subject: entities[0].id.clone(),
        predicate: "status".into(),
        object: FactObject::Literal("alive".into()),
        true_from: Position::new(1, 0, 0),
        true_until: None,
        revealed_at: Position::new(1, 0, 0),
        known_by: vec![],
        provenance: Provenance::Author,
        confidence: Confidence::Asserted,
        note: String::new(),
        when: None,
    };
    project.upsert_fact(fact.clone()).unwrap();
    fact.subject = entities[1].id.clone();
    project.upsert_fact(fact).unwrap();
    assert_eq!(project.snapshot().unwrap().facts[0].subject, entities[1].id);
}

#[test]
fn cli_and_desktop_share_the_same_canon_database() {
    let dir = tempdir().unwrap();
    let cli_path = dir.path().join("cli.byron");
    let cli = byron_formats::create_project(&cli_path, "CLI project", "original").unwrap();
    cli.store.capture_note("Recorded from CLI").unwrap();
    drop(cli);
    let desktop = StudioProject::open(&cli_path).unwrap();
    assert_eq!(
        desktop.snapshot().unwrap().notebook[0].body,
        "Recorded from CLI"
    );
    let desktop_path = dir.path().join("desktop.byron");
    let desktop = StudioProject::create(&desktop_path, "Desktop project", "original").unwrap();
    desktop.capture_note("Recorded from desktop").unwrap();
    drop(desktop);
    let cli = byron_formats::open_project(&desktop_path).unwrap();
    assert_eq!(
        cli.store.notebook(&Scope::Author).unwrap()[0].1,
        "Recorded from desktop"
    );
}
