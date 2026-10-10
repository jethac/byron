//! Scoped prose clipping and voice-card name gating (#14 follow-up).
//!
//! A non-Author export must carry only genuinely visible chunks — never the
//! whole scene payload — and card names must use the alias known at N, never
//! an unrevealed canonical. Scoped imports must not resurrect hidden prose.

mod common;

use byron_core::model::{CharacterCardData, SceneStatus, VoicePhase};
use byron_core::{Position, Scope, Store};
use byron_formats::{export_series, import_series};
use common::*;

fn scene_with_chunks(store: &Store, text: &str) -> SceneId {
    let scene = Scene {
        id: SceneId::new(),
        position: pos(1, 1, 1),
        title: "Scene".into(),
        text: text.into(),
        status: SceneStatus::Written,
    };
    store.upsert_scene(&scene).unwrap();
    store.save_scene_text(&scene.id, &scene.text).unwrap();
    scene.id
}

// ---------- voice-card name gating ----------

#[test]
fn reader_voice_card_uses_known_alias_instead_of_unrevealed_canonical_name() {
    let store = Store::open_memory().unwrap();
    let entity = Entity {
        id: EntityId::from_string("pilot"),
        kind: EntityKind::Character,
        canonical: "Secret Identity".into(),
        notes: String::new(),
    };
    store.upsert_entity(&entity).unwrap();
    for (id, name, chapter) in [
        ("current", "Known Callsign", 1),
        ("future", "Secret Identity", 10),
    ] {
        store
            .upsert_alias(&Alias {
                id: AliasId::from_string(id),
                entity: entity.id.clone(),
                name: name.into(),
                known_from: pos(1, chapter, 0),
                known_until: None,
                register: None,
            })
            .unwrap();
    }
    let mut card = CharacterCardData::new();
    card.insert("name".into(), serde_json::json!("Secret Identity"));
    card.insert("description".into(), serde_json::json!("A pilot"));
    store
        .upsert_phase(&VoicePhase {
            id: PhaseId::from_string("early"),
            entity: entity.id.clone(),
            label: "Early voice".into(),
            from: pos(1, 1, 0),
            until: None,
            card,
            examples_from_prose: false,
        })
        .unwrap();

    let tmp = tempfile::tempdir().unwrap();
    let kit = tmp.path().join("reader");
    export_series(
        &store,
        &Scope::Reader {
            upto: Position::end_of_chapter(1, 2),
        },
        &kit,
    )
    .unwrap();

    let card: serde_json::Value =
        serde_json::from_slice(&std::fs::read(kit.join("style/voice/pilot/early.json")).unwrap())
            .unwrap();
    assert_eq!(
        card["data"]["name"], "Known Callsign",
        "the card name must be the alias known at N"
    );
    let dumped = serde_json::to_string(&card).unwrap();
    assert!(
        !dumped.contains("Secret Identity"),
        "the unrevealed canonical must not survive anywhere in the card: {dumped}"
    );

    // The whole kit is scanned too: no file may carry the future canonical.
    let text = folder_text(&kit);
    assert!(
        !text.contains("Secret Identity"),
        "future canonical leaked somewhere in the kit"
    );
    assert!(text.contains("Known Callsign"));
}

#[test]
fn author_cards_stay_verbatim_and_reader_cards_genericise_without_aliases() {
    let store = Store::open_memory().unwrap();
    let entity = Entity {
        id: EntityId::from_string("ghost"),
        kind: EntityKind::Character,
        canonical: "True Name".into(),
        notes: String::new(),
    };
    store.upsert_entity(&entity).unwrap();
    let mut card = CharacterCardData::new();
    card.insert("name".into(), serde_json::json!("True Name"));
    card.insert("nested".into(), serde_json::json!(["True Name", 3]));
    store
        .upsert_phase(&VoicePhase {
            id: PhaseId::from_string("p"),
            entity: entity.id.clone(),
            label: "label".into(),
            from: pos(1, 1, 0),
            until: None,
            card,
            examples_from_prose: false,
        })
        .unwrap();

    let tmp = tempfile::tempdir().unwrap();
    let backup = tmp.path().join("backup");
    export_series(&store, &Scope::Author, &backup).unwrap();
    let author_card: serde_json::Value =
        serde_json::from_slice(&std::fs::read(backup.join("style/voice/ghost/p.json")).unwrap())
            .unwrap();
    assert_eq!(
        author_card["data"]["name"], "True Name",
        "author archives keep the card verbatim"
    );

    let kit = tmp.path().join("kit");
    export_series(
        &store,
        &Scope::Reader {
            upto: Position::end_of_chapter(1, 1),
        },
        &kit,
    )
    .unwrap();
    let gated: serde_json::Value =
        serde_json::from_slice(&std::fs::read(kit.join("style/voice/ghost/p.json")).unwrap())
            .unwrap();
    assert_ne!(gated["data"]["name"], "True Name");
    assert_eq!(
        gated["data"]["nested"][0], gated["data"]["name"],
        "every string equal to the canonical is gated, including nested ones"
    );
    assert!(
        !serde_json::to_string(&gated).unwrap().contains("True Name"),
        "no unrevealed canonical may survive in a kit"
    );
}

// ---------- intra-scene prose clipping ----------

#[test]
fn reader_bound_inside_a_scene_does_not_export_later_chunks() {
    let store = Store::open_memory().unwrap();
    let text = format!("{}end.\n\nFuture secret.", "Public ".repeat(400));
    let scene = scene_with_chunks(&store, &text);
    assert_eq!(store.chunks(&Scope::Author, None).unwrap().len(), 2);

    let scope = Scope::Reader {
        upto: Position::para_pos(1, 1, 1, 1),
    };
    assert_eq!(store.chunks(&scope, None).unwrap().len(), 1);

    let tmp = tempfile::tempdir().unwrap();
    let output = tmp.path().join("partial");
    export_series(&store, &scope, &output).unwrap();
    let prose =
        std::fs::read_to_string(output.join("prose/book-01/ch-000001/scene-0001.md")).unwrap();
    assert!(
        !prose.contains("Future secret."),
        "a scoped kit must not include chunks after its bound"
    );
    assert!(prose.contains("end."));

    // And a scoped import must not restore the hidden prose either.
    let fresh = Store::open_memory().unwrap();
    import_series(&fresh, &output).unwrap();
    let restored = fresh.scene(&scene).unwrap().unwrap();
    assert!(
        !restored.text.contains("Future secret."),
        "scoped import must not resurrect hidden prose"
    );
    assert_eq!(
        fresh.chunks(&Scope::Author, None).unwrap().len(),
        1,
        "only the visible chunk exists after a scoped import"
    );
}

#[test]
fn clip_survives_hard_splits_trailing_whitespace_and_preserves_marker_ids() {
    // A long paragraph hard-splits into several chunks; the scoped bound
    // lands after the second piece plus one more paragraph. The visible
    // paragraph is long enough to close its own chunk group, so the hidden
    // tail is a separate chunk. The exported prose must re-chunk to exactly
    // the visible chunks (same ids) so the marker on the second piece still
    // validates and keeps its id.
    let store = Store::open_memory().unwrap();
    let mut long_para = String::new();
    for i in 0..65 {
        long_para.push_str(&format!("Sentence number {i} carries some plot words. "));
    }
    let visible_para = "Visible continuation paragraph. ".repeat(60);
    let text = format!("{long_para}   \n\n{visible_para}\n\nHidden secret tail — never ship.");
    let scene = scene_with_chunks(&store, &text);
    let all = store.chunks(&Scope::Author, Some(&scene)).unwrap();
    assert_eq!(all.len(), 4, "fixture: 2 hard-split pieces + 2 paragraphs");

    // Marker on the second (hard-split) piece, reader-visible note.
    let marker = Marker {
        id: MarkerId::new(),
        span: Span {
            chunk: all[1].id.clone(),
            byte_start: 0,
            byte_end: 12.min(all[1].text.len()),
        },
        position: Position::para_pos(1, 1, 1, 2),
        kind: MarkerKind::Foreshadow,
        thread: None,
        fact: None,
        note: "kept annotation".into(),
        note_visibility: NoteVisibility::Reader,
    };
    store.insert_marker(&marker).unwrap();

    let scope = Scope::Reader {
        upto: Position::para_pos(1, 1, 1, 3),
    };
    assert_eq!(store.chunks(&scope, None).unwrap().len(), 3);

    let tmp = tempfile::tempdir().unwrap();
    let kit = tmp.path().join("kit");
    export_series(&store, &scope, &kit).unwrap();
    let prose = std::fs::read_to_string(kit.join("prose/book-01/ch-000001/scene-0001.md")).unwrap();
    assert!(prose.contains("Visible continuation paragraph."));
    assert!(
        !prose.contains("Hidden secret tail"),
        "the chunk after the bound must not leak"
    );

    // Roundtrip: the clipped prose re-chunks to the same visible chunk ids
    // and the marker survives validation with its id intact.
    let fresh = Store::open_memory().unwrap();
    import_series(&fresh, &kit).unwrap();
    let restored_chunks = fresh
        .chunks(&Scope::Author, None)
        .unwrap()
        .into_iter()
        .map(|c| c.id)
        .collect::<Vec<_>>();
    assert_eq!(
        restored_chunks,
        vec![all[0].id.clone(), all[1].id.clone(), all[2].id.clone()],
        "visible chunk ids must survive the clip roundtrip"
    );
    let markers = fresh.markers(&Scope::Author, None).unwrap();
    assert_eq!(markers.len(), 1);
    assert_eq!(markers[0].id, marker.id);
    assert_eq!(markers[0].note, "kept annotation");

    // Structural stability: re-exporting the imported store yields the same
    // prose bytes for the scene.
    let kit2 = tmp.path().join("kit2");
    export_series(&fresh, &scope, &kit2).unwrap();
    let prose2 =
        std::fs::read_to_string(kit2.join("prose/book-01/ch-000001/scene-0001.md")).unwrap();
    assert_eq!(
        prose, prose2,
        "scoped re-export must be structurally stable"
    );
}

#[test]
fn translator_and_drafter_scopes_clip_prose_too() {
    // The 400x "Public " run forces a real chunk split: two short
    // paragraphs would merge into one chunk (chunk granularity is the
    // store's own visibility unit) and there would be nothing to clip.
    let store = Store::open_memory().unwrap();
    scene_with_chunks(
        &store,
        &format!(
            "Public opening.{}\n\nFuture secret ending.",
            " More public. ".repeat(300)
        ),
    );
    for scope in [
        Scope::Translator {
            upto: Position::para_pos(1, 1, 1, 1),
            redact: Default::default(),
        },
        Scope::Drafter {
            upto: Position::para_pos(1, 1, 1, 1),
            plant: vec![],
        },
    ] {
        let tmp = tempfile::tempdir().unwrap();
        let kit = tmp.path().join("kit");
        export_series(&store, &scope, &kit).unwrap();
        let prose =
            std::fs::read_to_string(kit.join("prose/book-01/ch-000001/scene-0001.md")).unwrap();
        assert!(prose.contains("Public opening."));
        assert!(
            !prose.contains("Future secret ending"),
            "{scope:?} leaked prose beyond its bound"
        );
    }
}

// ---------- duplicate-position preflight on export/publish ----------

#[test]
fn export_and_publish_reject_duplicate_scene_positions_before_writing() {
    let store = Store::open_memory().unwrap();
    for id in ["dup-a", "dup-b"] {
        store
            .upsert_scene(&Scene {
                id: SceneId::from_string(id.to_string()),
                position: pos(1, 1, 1),
                title: "Dup".into(),
                text: format!("{id} prose."),
                status: SceneStatus::Written,
            })
            .unwrap();
    }
    let tmp = tempfile::tempdir().unwrap();
    let out = tmp.path().join("out");
    let err = export_series(&store, &Scope::Author, &out).unwrap_err();
    assert!(
        err.to_string().contains("1.1.1"),
        "duplicate positions must be reported before writing: {err}"
    );
    assert!(!out.exists(), "nothing may be written on rejection");

    let pub_out = tmp.path().join("pub");
    assert!(byron_formats::publish_markdown(&store, &pub_out).is_err());
    assert!(!pub_out.exists(), "nothing may be written on rejection");
}

// ---------- import vs. existing store: position ownership ----------

#[test]
fn import_series_rejects_occupied_position_with_different_scene_id() {
    // Donor archive carrying a scene at 1.1.1.
    let donor = Store::open_memory().unwrap();
    donor
        .upsert_scene(&Scene {
            id: SceneId::from_string("donor-scene".to_string()),
            position: pos(1, 1, 1),
            title: "Donor".into(),
            text: "Donor prose.".into(),
            status: SceneStatus::Written,
        })
        .unwrap();
    donor
        .save_scene_text(
            &SceneId::from_string("donor-scene".to_string()),
            "Donor prose.",
        )
        .unwrap();
    let tmp = tempfile::tempdir().unwrap();
    let kit = tmp.path().join("archive");
    export_series(&donor, &Scope::Author, &kit).unwrap();

    // Target store occupies 1.1.1 with a different id: import must refuse
    // and leave the store untouched.
    let target = Store::open_memory().unwrap();
    target
        .upsert_scene(&Scene {
            id: SceneId::from_string("resident-scene".to_string()),
            position: pos(1, 1, 1),
            title: "Resident".into(),
            text: "Resident prose.".into(),
            status: SceneStatus::Written,
        })
        .unwrap();
    assert!(import_series(&target, &kit).is_err());
    let scenes = target.scenes(&Scope::Author).unwrap();
    assert_eq!(scenes.len(), 1);
    assert_eq!(scenes[0].id.0, "resident-scene");
    assert_eq!(scenes[0].text, "Resident prose.");

    // Same id at the same position is an intentional update.
    target
        .upsert_scene(&Scene {
            id: SceneId::from_string("donor-scene".to_string()),
            position: pos(1, 1, 1),
            title: "Donor".into(),
            text: "Old text.".into(),
            status: SceneStatus::Written,
        })
        .unwrap();
    import_series(&target, &kit).unwrap();
    let scenes = target.scenes(&Scope::Author).unwrap();
    assert!(scenes.iter().any(|s| s.text == "Donor prose."));
}
