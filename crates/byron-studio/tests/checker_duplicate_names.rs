use byron_studio::*;
use tempfile::tempdir;

#[test]
fn reused_canonical_and_alias_names_do_not_block_durable_checks() {
    for with_alias in [false, true] {
        let dir = tempdir().unwrap();
        let path = dir.path().join("story.byron");
        let project = StudioProject::create(&path, "Story", "original").unwrap();
        for _ in 0..2 {
            let entity = Entity {
                id: EntityId::new(),
                kind: EntityKind::Character,
                canonical: "Maverick".into(),
                notes: String::new(),
            };
            project.upsert_entity(entity.clone()).unwrap();
            if with_alias {
                project
                    .upsert_alias(Alias {
                        id: AliasId::new(),
                        entity: entity.id,
                        name: "Maverick".into(),
                        known_from: Position::new(1, 5, 1),
                        known_until: None,
                        register: None,
                    })
                    .unwrap();
            }
        }
        let scene = project.create_scene("One", "1.1.1").unwrap().scenes[0]
            .id
            .clone();
        project.save_scene(&scene, "Maverick landed.").unwrap();
        let first = project
            .check()
            .expect("ordinary reused names must remain checkable");
        assert_eq!(first.findings.len(), 1);
        assert_eq!(
            project.check().unwrap().findings[0].id,
            first.findings[0].id
        );
        drop(project);
        assert_eq!(
            StudioProject::open(&path)
                .unwrap()
                .snapshot()
                .unwrap()
                .findings
                .len(),
            1
        );
    }
}
