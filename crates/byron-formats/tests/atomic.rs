//! Import atomicity (#14 correction 2): validation happens first, then ALL
//! store writes run inside `Store::atomic` — a failure mid-apply must leave
//! the store exactly as it was, not half-imported.

mod common;

use byron_core::model::{CharacterCardData, VoicePhase};
use byron_core::{Entity, EntityKind, Position, Scope, Store};
use byron_formats::{export_series, import_series};
use common::*;

/// Seed a store that already carries live data: an entity with a voice
/// phase covering 1.1.1 onward (open-ended), plus prose and a fact.
fn seeded_store() -> (Store, EntityId) {
    let store = Store::open_memory().unwrap();
    let e = Entity {
        id: EntityId::new(),
        kind: EntityKind::Character,
        canonical: "Original Name".into(),
        notes: String::new(),
    };
    store.upsert_entity(&e).unwrap();
    store
        .upsert_phase(&VoicePhase {
            id: byron_core::PhaseId::new(),
            entity: e.id.clone(),
            label: "seed phase".into(),
            from: Position::parse("1.1.1").unwrap(),
            until: None,
            card: CharacterCardData::new(),
            examples_from_prose: false,
        })
        .unwrap();
    store
        .upsert_scene(&Scene {
            id: SceneId::new(),
            position: Position::parse("1.1.1").unwrap(),
            title: "Seed".into(),
            text: "Seed prose.".into(),
            status: SceneStatus::Written,
        })
        .unwrap();
    (store, e.id)
}

/// Build a folder that passes prevalidation but fails mid-apply: its phase
/// for the seeded entity (different id, same open-ended window) collides
/// with the seeded phase, which core rejects at upsert time. Also returns
/// the second (conflict-free) entity staged inside the folder.
fn colliding_folder(
    dir: &std::path::Path,
    seeded_entity: &EntityId,
) -> (std::path::PathBuf, EntityId) {
    let kit = dir.join("kit.byron");
    std::fs::create_dir_all(kit.join("style/voice")).unwrap();
    write_file(
        &kit.join("byron.json"),
        r#"{"format":"byron-canon","version":"0.1","series":{}}"#,
    );
    let second = EntityId::new();
    write_file(
        &kit.join("entities.jsonl"),
        &format!(
            "{}\n{}\n",
            serde_json::to_string(&Entity {
                id: seeded_entity.clone(),
                kind: EntityKind::Character,
                canonical: "Mutated Name".into(),
                notes: String::new(),
            })
            .unwrap(),
            serde_json::to_string(&Entity {
                id: second.clone(),
                kind: EntityKind::Place,
                canonical: "New Place".into(),
                notes: String::new(),
            })
            .unwrap(),
        ),
    );
    let eid = seeded_entity.as_str();
    let voice_dir = kit.join("style/voice").join(eid);
    std::fs::create_dir_all(&voice_dir).unwrap();
    write_file(
        &voice_dir.join("phases.yaml"),
        &format!(
            "- id: phase-collide\n  entity: {eid}\n  label: colliding\n  from: \"1.2.1\"\n  until: null\n  examples_from_prose: false\n"
        ),
    );
    write_file(
        &voice_dir.join("phase-collide.json"),
        &serde_json::to_string_pretty(&serde_json::json!({
            "spec": "chara_card_v2",
            "spec_version": "2.0",
            "data": {},
            "extensions": {"byron": {"entity": eid, "phase": "phase-collide"}}
        }))
        .unwrap(),
    );
    (kit, second)
}

/// Serialized snapshot of the store's author-visible tables; equality means
/// "nothing changed".
fn fingerprint(store: &Store) -> String {
    let entities = store.entities(&Scope::Author, None).unwrap();
    let phases = store.phases(&Scope::Author, None).unwrap();
    let mut scenes = store.scenes(&Scope::Author).unwrap();
    scenes.sort_by_key(|s| s.id.0.clone());
    let chunks = store.chunks(&Scope::Author, None).unwrap();
    format!(
        "{}|{}|{}|{}",
        serde_json::to_string(&entities).unwrap(),
        serde_json::to_string(&phases).unwrap(),
        serde_json::to_string(&scenes).unwrap(),
        serde_json::to_string(&chunks).unwrap(),
    )
}

#[test]
fn failed_apply_rolls_back_to_the_seeded_state() {
    let (store, seeded) = seeded_store();
    let tmp = tempfile::tempdir().unwrap();
    let (kit, _second) = colliding_folder(tmp.path(), &seeded);

    let before = fingerprint(&store);

    let err = import_series(&store, &kit).unwrap_err();
    let msg = err.to_string();
    assert!(
        msg.contains("overlap") || msg.contains("phase"),
        "expected an apply-time phase failure, got: {msg}"
    );

    // Nothing from the folder may survive: the entity upsert and any other
    // writes that happened before the failing phase must be rolled back.
    let after = fingerprint(&store);
    assert_eq!(
        before, after,
        "a failed apply must leave the store unchanged"
    );
}

#[test]
fn the_same_folder_imports_once_the_conflict_is_gone() {
    let (store, seeded) = seeded_store();
    let tmp = tempfile::tempdir().unwrap();
    let (kit, second) = colliding_folder(tmp.path(), &seeded);

    // Retarget the phase at the second (new) entity so the same rows become
    // valid: no overlap with the seeded phase.
    let voice = kit.join("style/voice").join(seeded.as_str());
    let yaml = std::fs::read_to_string(voice.join("phases.yaml")).unwrap();
    let fixed = yaml.replace(
        &format!("entity: {}", seeded.as_str()),
        &format!("entity: {}", second.as_str()),
    );
    std::fs::write(voice.join("phases.yaml"), fixed).unwrap();
    std::fs::rename(&voice, kit.join("style/voice").join(second.as_str())).unwrap();

    let report = import_series(&store, &kit).unwrap();
    assert_eq!(report.entities, 2);
    assert_eq!(report.phases, 1);
    assert_eq!(store.entities(&Scope::Author, None).unwrap().len(), 2);
}

#[test]
fn author_backup_import_is_repeatable_and_atomic() {
    let (store, _rich) = rich_store();
    let tmp = tempfile::tempdir().unwrap();
    let kit = tmp.path().join("backup.byron");
    export_series(&store, &Scope::Author, &kit).unwrap();

    let target = Store::open_memory().unwrap();
    target
        .upsert_scene(&Scene {
            id: SceneId::new(),
            position: Position::parse("5.5.5").unwrap(),
            title: "Pre-existing".into(),
            text: "Do not lose me.".into(),
            status: SceneStatus::Written,
        })
        .unwrap();
    import_series(&target, &kit).unwrap();
    import_series(&target, &kit).unwrap();
    assert!(
        target
            .scenes(&Scope::Author)
            .unwrap()
            .iter()
            .any(|s| s.text == "Do not lose me."),
        "existing rows must survive successful imports"
    );
}
