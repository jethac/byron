//! Store-free kit reader, kit-diff chunk mapping and the shared
//! translator-returns writer: the surface Housecat consumes (TDD §2.1).

mod common;

use byron_core::model::SceneStatus;
use byron_core::{Position, Scope};
use byron_formats::kit::{affected_chunks, read_kit};
use byron_formats::returns::{
    fact_fingerprint_from_wire, parse_translator_notes, render_translator_notes,
    write_translator_notes, TranslatorNoteRow, TranslatorTargetKind,
};
use byron_formats::{export_series, DiffChange};
use common::*;

fn translator() -> Scope {
    Scope::Translator {
        upto: Position::end_of_chapter(1, 40),
        redact: Default::default(),
    }
}

#[test]
fn read_kit_yields_author_side_chunk_ids_without_writing_anything() {
    let (store, rich) = rich_store();
    let dir = tempfile::tempdir().unwrap();
    let kit_dir = dir.path().join("kit");
    export_series(&store, &translator(), &kit_dir).unwrap();
    let before = dir_snapshot(&kit_dir);

    let kit = read_kit(&kit_dir).unwrap();

    // Read-only: byte-identical tree, no extra files.
    assert_eq!(before, dir_snapshot(&kit_dir));
    assert_eq!(kit.scope, translator());
    assert!(kit.generator.starts_with("byron-formats "));

    // Chunk ids, positions and bodies are exactly the author store's.
    let stored = store.chunks(&translator(), None).unwrap();
    assert!(!stored.is_empty());
    let mut expected: Vec<(String, Position, String)> = stored
        .iter()
        .map(|c| (c.id.as_str().to_string(), c.position, c.text.clone()))
        .collect();
    expected.sort_by_key(|c| c.1);
    let got: Vec<(String, Position, String)> = kit
        .chunks()
        .map(|c| (c.id.clone(), c.position, c.text.clone()))
        .collect();
    assert_eq!(got, expected);
    assert!(got.iter().all(|c| c.1.para.is_some()));

    // Markers in the kit resolve to chunks the reader produced.
    for m in &kit.markers {
        assert!(kit.chunks().any(|c| c.id == m.chunk), "marker {}", m.id);
    }

    // Voice phase with its whole V2 envelope, unknown keys preserved.
    let phase = kit
        .phases
        .iter()
        .find(|p| p.phase.id == rich.phase.as_str())
        .expect("phase in kit");
    assert_eq!(phase.card["spec"], "chara_card_v2");
    assert_eq!(phase.card["data"]["unknown_key"]["nested"][1], 2);
    assert_eq!(phase.card["extensions"]["byron"]["from"], "1.1.1");
    assert!(phase.card["data"].get("system_prompt").is_none());

    // Surface forms are the glossary's term set for the entity.
    let alice = rich.fixture.alice.as_str();
    let forms = kit.surface_forms(alice);
    assert!(forms.contains(&"Alice".to_string()));
    let tbx = std::fs::read_to_string(kit_dir.join("glossary.tbx")).unwrap();
    for f in &forms {
        assert!(tbx.contains(&format!("<term>{f}</term>")), "{f} in TBX");
    }
}

#[test]
fn read_kit_refuses_author_archives_and_private_lanes() {
    let (store, _) = rich_store();
    let dir = tempfile::tempdir().unwrap();

    let archive = dir.path().join("archive");
    export_series(&store, &Scope::Author, &archive).unwrap();
    let err = read_kit(&archive).unwrap_err().to_string();
    assert!(err.contains("no kit.json"), "{err}");

    // A kit that somehow carries a private lane is refused, not trimmed.
    let kit_dir = dir.path().join("kit");
    export_series(&store, &translator(), &kit_dir).unwrap();
    write_file(&kit_dir.join("notebook/captures.jsonl"), "");
    let err = format!("{:#}", read_kit(&kit_dir).unwrap_err());
    assert!(err.contains("notebook"), "{err}");
    std::fs::remove_dir_all(kit_dir.join("notebook")).unwrap();
    read_kit(&kit_dir).unwrap();

    // kit.json claiming Author scope is not a kit either.
    write_file(&kit_dir.join("kit.json"), r#"{"scope":"Author"}"#);
    assert!(read_kit(&kit_dir).is_err());
}

#[test]
fn affected_chunks_maps_fact_and_prose_changes_to_chunk_ids() {
    let (store, rich) = rich_store();
    let dir = tempfile::tempdir().unwrap();
    let (old_dir, new_dir) = (dir.path().join("old"), dir.path().join("new"));
    export_series(&store, &translator(), &old_dir).unwrap();
    let old = read_kit(&old_dir).unwrap();

    // No change: nothing affected.
    assert!(affected_chunks(&old, &old).unwrap().is_empty());

    // The author edits a fact about Alice and rewrites the second scene.
    let mut fact = store
        .facts(&Scope::Author, None, None)
        .unwrap()
        .into_iter()
        .find(|f| f.predicate == "occupation")
        .unwrap();
    fact.object = FactObject::Literal("first mate".into());
    store.insert_fact(&fact).unwrap();
    let scene2 = rich.fixture.scene2.clone();
    store
        .upsert_scene(&Scene {
            id: scene2.clone(),
            position: pos(1, 3, 1),
            title: "Unmasking".into(),
            text: "Nobody spoke.".into(),
            status: SceneStatus::Written,
        })
        .unwrap();
    store.save_scene_text(&scene2, "Nobody spoke.").unwrap();

    export_series(&store, &translator(), &new_dir).unwrap();
    let new = read_kit(&new_dir).unwrap();
    let affected = affected_chunks(&old, &new).unwrap();

    // Scene 1 names Alice: implicated by the fact change, and only by it.
    let scene1_chunk = &old.scenes[0].chunks[0];
    assert!(scene1_chunk.text.contains("Alice"));
    let hit = affected
        .iter()
        .find(|a| a.chunk_id == scene1_chunk.id)
        .expect("chunk naming Alice is affected");
    assert!(hit.in_new_kit);
    assert!(hit.reasons.iter().any(|r| r.table == "facts"
        && r.id == fact.id.as_str()
        && r.change == DiffChange::Changed));
    assert!(hit.reasons.iter().all(|r| r.table != "prose"));

    // Scene 2 was rewritten: its old chunk is gone, its new chunk is new.
    let old_chunk = &old.scenes[1].chunks[0];
    let new_chunk = &new.scenes[1].chunks[0];
    assert_ne!(old_chunk.id, new_chunk.id);
    let gone = affected
        .iter()
        .find(|a| a.chunk_id == old_chunk.id)
        .unwrap();
    assert!(!gone.in_new_kit);
    assert!(gone.reasons.iter().all(|r| r.table == "prose"));
    let fresh = affected
        .iter()
        .find(|a| a.chunk_id == new_chunk.id)
        .unwrap();
    assert!(fresh.in_new_kit);
    assert!(fresh.reasons.iter().any(|r| r.table == "prose"));

    // Reading order, and never an id that is in neither kit.
    let positions: Vec<Position> = affected.iter().map(|a| a.position).collect();
    let mut sorted = positions.clone();
    sorted.sort();
    assert_eq!(positions, sorted);
    for a in &affected {
        assert!(old.chunks().chain(new.chunks()).any(|c| c.id == a.chunk_id));
    }
}

#[test]
fn returns_writer_emits_exactly_what_the_importer_parses() {
    let (store, _) = rich_store();
    let dir = tempfile::tempdir().unwrap();
    let kit_dir = dir.path().join("kit");
    export_series(&store, &translator(), &kit_dir).unwrap();
    let kit = read_kit(&kit_dir).unwrap();
    let fact = &kit.facts[0];
    let chunk = kit.chunks().next().unwrap();

    let rows = vec![
        TranslatorNoteRow::for_fact("hc-1", fact, "訳注: 階級は?\nsecond line")
            .with_source(serde_json::json!({"kit": "kit", "tool": "housecat"})),
        TranslatorNoteRow::for_chunk("hc-2", &chunk.id, "  leading space kept"),
    ];
    assert_eq!(rows[0].target.kind, TranslatorTargetKind::Fact);
    assert_eq!(
        rows[0].expect.as_ref().unwrap().fact_fingerprint.as_deref(),
        Some(fact_fingerprint_from_wire(fact).as_str())
    );
    assert!(rows[1].expect.is_none());

    let out = dir.path().join("returns.jsonl");
    write_translator_notes(&out, &rows).unwrap();
    let bytes = std::fs::read(&out).unwrap();
    assert!(!bytes.starts_with(&[0xEF, 0xBB, 0xBF]));
    assert!(!bytes.contains(&b'\r'));
    assert_eq!(bytes.iter().filter(|b| **b == b'\n').count(), 2);
    assert_eq!(parse_translator_notes(&bytes).unwrap(), rows);
    assert!(!dir.path().join(".returns.jsonl.tmp").exists());

    // The writer refuses what the importer would refuse.
    let dup = vec![rows[1].clone(), rows[1].clone()];
    assert!(render_translator_notes(&dup).is_err());
    let mut bad = rows[1].clone();
    bad.note = " \n".into();
    assert!(render_translator_notes(&[bad]).is_err());
    let mut bad = rows[1].clone();
    bad.v = 2;
    assert!(render_translator_notes(&[bad]).is_err());
    let mut bad = rows[1].clone();
    bad.expect = rows[0].expect.clone();
    assert!(render_translator_notes(&[bad]).is_err());
    let mut bad = rows[1].clone();
    bad.source = Some(serde_json::json!("not an object"));
    assert!(render_translator_notes(&[bad]).is_err());
}

// ---------- the shared cross-repo fixture ----------

#[test]
fn fixture_kit_is_deterministic_scoped_and_diffable() {
    use byron_formats::fixture::*;

    let dir = tempfile::tempdir().unwrap();
    let (a, b, new_dir) = (
        dir.path().join("a"),
        dir.path().join("b"),
        dir.path().join("new"),
    );
    export_fixture_kit(&a).unwrap();
    let store = export_fixture_kit_pair(&b, &new_dir).unwrap();

    // Deterministic: two exports are byte-identical, chunk ids included.
    assert_eq!(dir_snapshot(&a), dir_snapshot(&b));
    let old = read_kit(&a).unwrap();
    assert_eq!(old.scope, fixture_scope());

    // Scoped: nothing past chapter 2, no author-only material.
    let scenes: Vec<&str> = old
        .scenes
        .iter()
        .map(|s| s.meta.scene_id.as_str())
        .collect();
    assert_eq!(scenes, vec![SCENE_1, SCENE_2]);
    let facts: Vec<&str> = old.facts.iter().map(|f| f.id.as_str()).collect();
    assert_eq!(facts, vec![FACT_COMMAND, FACT_RANK, FACT_SHIP]);
    let text = folder_text(&a);
    for secret in ["Kanzaki", "dmiral", "author-only", SCENE_3, FACT_HIDDEN] {
        assert!(
            !text.contains(secret),
            "{secret} leaked into the fixture kit"
        );
    }
    assert!(old.facts.iter().all(|f| f.note.is_empty()));

    // What Housecat builds from: CJK prose, a mid-kit phase boundary, an
    // entity-object fact, source-language surface forms.
    assert!(old.scenes[1].chunks[0].text.contains("ミラ艦長"));
    let phases: Vec<(&str, &str, Option<&str>)> = old
        .phases
        .iter()
        .map(|p| {
            (
                p.phase.id.as_str(),
                p.phase.from.as_str(),
                p.phase.until.as_deref(),
            )
        })
        .collect();
    assert_eq!(
        phases,
        vec![
            (PHASE_CADET, "1.1.1", Some("1.2.1")),
            (PHASE_CAPTAIN, "1.2.1", None)
        ]
    );
    for p in &old.phases {
        assert_eq!(
            serde_json::from_str::<serde_json::Value>(&p.raw).unwrap(),
            p.card
        );
        assert_eq!(p.card["data"]["x_fixture"]["keep"][0], "me");
    }
    assert!(matches!(
        &old.fact(FACT_SHIP).unwrap().object,
        FactObject::Entity(e) if e.as_str() == SHIP
    ));
    assert_eq!(old.surface_forms(MIRA), vec!["Mira", "the cadet", "ミラ"]);

    // The revision: one fact changed, one chunk replaced, nothing else.
    let new = read_kit(&new_dir).unwrap();
    let affected = affected_chunks(&old, &new).unwrap();
    let old_scene2 = &old.scenes[1].chunks;
    let new_scene2 = &new.scenes[1].chunks;
    assert_eq!(old_scene2.len(), 1);
    assert_ne!(old_scene2[0].id, new_scene2[0].id);
    let mut summary: Vec<(String, bool, Vec<String>)> = affected
        .iter()
        .map(|a| {
            (
                a.chunk_id.clone(),
                a.in_new_kit,
                a.reasons
                    .iter()
                    .map(|r| format!("{} {} {}", r.change, r.table, r.id))
                    .collect(),
            )
        })
        .collect();
    let rank = format!("~ facts {FACT_RANK}");
    let prose = "~ prose prose/book-01/ch-000002/scene-0001.md".to_string();
    let mut expected = vec![
        (old.scenes[0].chunks[0].id.clone(), true, vec![rank.clone()]),
        (old_scene2[0].id.clone(), false, vec![prose.clone()]),
        (new_scene2[0].id.clone(), true, vec![rank, prose]),
    ];
    summary.sort();
    expected.sort();
    assert_eq!(summary, expected);

    // And the kit's chunk ids are the author store's.
    let stored: Vec<String> = store
        .chunks(&fixture_scope(), None)
        .unwrap()
        .iter()
        .map(|c| c.id.as_str().to_string())
        .collect();
    for c in new.chunks() {
        assert!(stored.contains(&c.id));
    }
}
