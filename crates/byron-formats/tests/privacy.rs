//! Scoped export privacy (TDD §4.1, §10): nothing outside the scope's
//! predicate and column gating may reach the exported folder.

mod common;

use byron_core::model::{CharacterCardData, FactObject};
use byron_core::scope::Redaction;
use byron_core::{EntityKind, Scope, Store, ThreadId};
use byron_formats::{export_series, import_series};
use common::*;

#[test]
fn reader_export_contains_no_spoilers_or_notebook() {
    let (store, rich) = rich_store();
    let tmp = tempfile::tempdir().unwrap();
    let kit = tmp.path().join("kit-002.byron");
    export_series(&store, &reader(2, 1), &kit).unwrap();
    let text = folder_text(&kit);

    // Spoilers: the reveal-later alias, the unrevealed canonical, notebook
    // fields, plan summary, marker note, bunny, phase system prompt.
    for secret in [
        "Captain Vane",
        "Alice Vane",
        "protagonist; secret identity",
        "secret: Alice is Vane",
        "lying about the debt",
        "maybe a ghost",
        "bunny notebook",
        "owe context",
        "SECRET direction",
    ] {
        assert!(!text.contains(secret), "leaked {secret:?} in reader kit");
    }

    // Reader-visible material is present.
    assert!(text.contains("deckhand"), "occupation fact must be visible");
    assert!(text.contains("Alice"), "alias known at N must be visible");
    assert!(
        text.contains("Arrival"),
        "prose at or before N must be present"
    );

    // Exactly one fact (the ch3 reveal is future).
    let facts = std::fs::read_to_string(kit.join("facts.jsonl")).unwrap();
    assert_eq!(facts.lines().filter(|l| !l.trim().is_empty()).count(), 1);

    // Entities carry no notebook text.
    let entities = std::fs::read_to_string(kit.join("entities.jsonl")).unwrap();
    for line in entities.lines().filter(|l| !l.trim().is_empty()) {
        let v: serde_json::Value = serde_json::from_str(line).unwrap();
        assert_eq!(v["notes"], "", "entity notes leaked");
        assert_ne!(v["canonical"], "Alice Vane");
    }

    // Threads: no bunnies, no notes, no titles.
    let threads = std::fs::read_to_string(kit.join("threads.jsonl")).unwrap();
    for line in threads.lines().filter(|l| !l.trim().is_empty()) {
        let v: serde_json::Value = serde_json::from_str(line).unwrap();
        assert_eq!(v["status"], "open");
        assert_eq!(v["notes"], "");
        assert_eq!(v["title"], "");
    }

    // Plan summaries are author-only; synopses pass.
    let plans = std::fs::read_to_string(kit.join("plans/tree.jsonl")).unwrap();
    for line in plans.lines().filter(|l| !l.trim().is_empty()) {
        let v: serde_json::Value = serde_json::from_str(line).unwrap();
        assert_eq!(v["summary"], "");
        assert_eq!(v["synopsis"], "Alice arrives in port");
    }
    let _ = rich;
}

#[test]
fn translator_redaction_applies() {
    let (store, _rich) = rich_store();
    let tmp = tempfile::tempdir().unwrap();
    let kit = tmp.path().join("kit-translator.byron");
    let scope = Scope::Translator {
        upto: pos(1, 9, 9),
        redact: Redaction {
            omit_entity_kinds: vec![EntityKind::Place],
            ..Default::default()
        },
    };
    export_series(&store, &scope, &kit).unwrap();
    let text = folder_text(&kit);
    // "The Gilded Eel" is a Place: omitted entirely from the entity table.
    let entities = std::fs::read_to_string(kit.join("entities.jsonl")).unwrap();
    assert!(
        !entities.contains("place"),
        "redacted kind must not appear: {entities}"
    );
    // But scene 2 (Captain Vane) IS included: translator at 1.9.9 sees it.
    assert!(text.contains("Captain Vane"));
}

#[test]
fn drafter_plant_lane_exports_only_planted_future_facts() {
    let (store, rich) = rich_store();
    let secret = store
        .facts(&Scope::Author, Some(&rich.fixture.alice), None)
        .unwrap()
        .into_iter()
        .find(|f| f.predicate == "is_secretly")
        .unwrap();

    let with_plant = Scope::Drafter {
        upto: pos(1, 1, 5),
        plant: vec![secret.id.as_str().to_string()],
    };
    let tmp = tempfile::tempdir().unwrap();
    let kit = tmp.path().join("kit-plant.byron");
    export_series(&store, &with_plant, &kit).unwrap();
    let facts = std::fs::read_to_string(kit.join("facts.jsonl")).unwrap();
    assert!(
        facts.contains("is_secretly"),
        "planted fact must be exported"
    );

    let without = Scope::Drafter {
        upto: pos(1, 1, 5),
        plant: vec![],
    };
    let kit0 = tmp.path().join("kit-noplant.byron");
    export_series(&store, &without, &kit0).unwrap();
    let facts = std::fs::read_to_string(kit0.join("facts.jsonl")).unwrap();
    assert!(!facts.contains("is_secretly"));
}

#[test]
fn author_export_includes_notebook_fields() {
    let (store, _rich) = rich_store();
    let tmp = tempfile::tempdir().unwrap();
    let kit = tmp.path().join("backup.byron");
    export_series(&store, &Scope::Author, &kit).unwrap();
    let text = folder_text(&kit);
    for expected in [
        "protagonist; secret identity",
        "secret: Alice is Vane",
        "lying about the debt",
        "maybe a ghost",
        "SECRET direction",
    ] {
        assert!(text.contains(expected), "author backup lost {expected:?}");
    }
}

#[test]
fn non_author_export_writes_kit_manifest_author_does_not() {
    let (store, _rich) = rich_store();
    let tmp = tempfile::tempdir().unwrap();
    let kit = tmp.path().join("kit.byron");
    export_series(&store, &reader(2, 1), &kit).unwrap();
    let kit_json = std::fs::read_to_string(kit.join("kit.json")).unwrap();
    assert!(
        kit_json.contains("\"reader\""),
        "kit.json carries the scope"
    );

    let backup = tmp.path().join("backup.byron");
    export_series(&store, &Scope::Author, &backup).unwrap();
    assert!(
        !backup.join("kit.json").exists(),
        "author backups are not kits"
    );
}

#[test]
fn author_only_fact_notes_never_leave_non_author_kits() {
    // A fact may be visible at N while its note stays author-only: the
    // note column must be gated in the kit, not just the row (#14
    // correction 6: author notes never leak).
    let (store, rich) = rich_store();
    // The seeded "is_secretly" fact is revealed at 1.3.1 with the author
    // note "the big reveal". A reader kit at 1.9.9 sees the fact.
    let facts = store
        .facts(&reader(9, 9), Some(&rich.fixture.alice), None)
        .unwrap();
    assert!(
        facts.iter().any(|f| f.note == "the big reveal"),
        "fixture must actually carry a visible-with-note fact"
    );

    let tmp = tempfile::tempdir().unwrap();
    let kit = tmp.path().join("kit.byron");
    export_series(&store, &reader(9, 9), &kit).unwrap();
    let facts_file = std::fs::read_to_string(kit.join("facts.jsonl")).unwrap();
    assert!(
        !facts_file.contains("the big reveal"),
        "fact notes are author-only: {facts_file}"
    );
    let rows: Vec<serde_json::Value> = facts_file
        .lines()
        .filter(|l| !l.trim().is_empty())
        .map(|l| serde_json::from_str(l).unwrap())
        .collect();
    for r in &rows {
        assert_eq!(r["note"], "", "fact note column must be empty in kits");
    }

    // The same holds across every derived file, scanned whole.
    let text = folder_text(&kit);
    for file in ["glossary.tbx", "register.yaml", "lorebook.json"] {
        let body = std::fs::read_to_string(kit.join(file))
            .unwrap_or_else(|e| panic!("{file} must exist in kits: {e}"));
        assert!(!body.contains("the big reveal"), "{file} leaked a note");
    }
    assert!(
        !text.contains("the big reveal"),
        "no file in a reader kit may carry an author fact note"
    );
}

#[test]
fn derived_kit_files_consume_scoped_records_only() {
    let (store, _rich) = rich_store();
    let tmp = tempfile::tempdir().unwrap();
    let kit = tmp.path().join("kit.byron");
    export_series(&store, &reader(2, 1), &kit).unwrap();

    // glossary.tbx: valid TBX with only names known at N.
    let tbx = std::fs::read_to_string(kit.join("glossary.tbx")).unwrap();
    assert!(tbx.contains("martif"), "TBX structure: {tbx}");
    assert!(tbx.contains("Alice"), "alias known at N is a term");
    assert!(
        !tbx.contains("Captain Vane"),
        "alias revealed later must not appear in the glossary"
    );

    // register.yaml: registers for scoped aliases only.
    let reg = std::fs::read_to_string(kit.join("register.yaml")).unwrap();
    assert!(reg.contains("intimate"), "scoped register present: {reg}");
    assert!(!reg.contains("public"), "unscoped alias register absent");

    // lorebook.json: SillyTavern-shaped entries from scoped facts.
    let lb: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(kit.join("lorebook.json")).unwrap())
            .expect("lorebook must be valid JSON");
    let entries = lb["entries"].as_object().expect("entries object");
    assert!(!entries.is_empty(), "scoped entities produce entries");
    let dumped = serde_json::to_string(&lb).unwrap();
    assert!(!dumped.contains("is_secretly"), "future facts excluded");
    assert!(dumped.contains("occupation"), "revealed facts included");
}

#[test]
fn translator_cards_rebuild_examples_from_scoped_chunks_only() {
    // examples_from_prose: the card's mes_example must be rebuilt from
    // chunks at or before N, never from later prose (#14 correction 6).
    let (store, rich) = rich_store();
    let phase = store
        .phases(&Scope::Author, Some(&rich.fixture.alice))
        .unwrap()
        .remove(0);
    let mut card = phase.card.clone();
    card.insert(
        "system_prompt".into(),
        serde_json::json!("SECRET direction"),
    );
    card.insert("mes_example".into(), serde_json::json!("STALE EXAMPLE"));
    let mut updated = phase.clone();
    updated.card = card;
    updated.examples_from_prose = true;
    store.upsert_phase(&updated).unwrap();

    // Tag prose chunks with the entity: scene 1 (visible at N) and scene 2
    // (after N). Only the visible one may feed rebuilt examples.
    for scene_id in [&rich.fixture.scene1, &rich.fixture.scene2] {
        let chunk = store
            .chunk_ids_for_scene(scene_id)
            .unwrap()
            .into_iter()
            .next()
            .unwrap();
        byron_core::chunker::tag_chunk_entity(&store, &chunk, &rich.fixture.alice).unwrap();
    }

    let tmp = tempfile::tempdir().unwrap();
    let kit = tmp.path().join("kit.byron");
    export_series(&store, &reader(2, 1), &kit).unwrap();

    let voice = walk_voice_cards(&kit);
    let dumped: String = voice
        .iter()
        .map(|p| std::fs::read_to_string(p).unwrap())
        .collect();
    assert!(!dumped.contains("system_prompt"), "prompt never exported");
    assert!(!dumped.contains("SECRET direction"));
    assert!(
        !dumped.contains("STALE EXAMPLE"),
        "examples must be rebuilt, not carried stale"
    );
    assert!(
        dumped.contains("Alice stepped off the boat"),
        "rebuilt from prose at or before N"
    );
    assert!(
        !dumped.contains("Captain Vane,\" Bob breathed"),
        "never from later prose"
    );
}

fn walk_voice_cards(root: &std::path::Path) -> Vec<std::path::PathBuf> {
    fn walk(dir: &std::path::Path, out: &mut Vec<std::path::PathBuf>) {
        for e in std::fs::read_dir(dir).unwrap() {
            let e = e.unwrap();
            let p = e.path();
            if p.is_dir() {
                walk(&p, out);
            } else if p.extension().map(|x| x == "json").unwrap_or(false) {
                out.push(p);
            }
        }
    }
    let mut out = Vec::new();
    walk(&root.join("style/voice"), &mut out);
    out
}

/// Referential closure for entity redaction (#100 corrective audit): a
/// Translator kit that omits an entity kind must not ship any row
/// referencing the omitted entity, so importing it into an empty store
/// succeeds instead of failing validation.
#[test]
fn translator_omitted_entities_leave_no_dangling_references() {
    let tmp = tempfile::tempdir().unwrap();
    let store = Store::open(tmp.path().join("story.db")).unwrap();
    let place = Entity {
        id: EntityId::from_string("place_hidden"),
        kind: EntityKind::Place,
        canonical: "Saltmere".into(),
        notes: String::new(),
    };
    store.upsert_entity(&place).unwrap();
    let pilot = Entity {
        id: EntityId::from_string("pilot_visible"),
        kind: EntityKind::Character,
        canonical: "Idris".into(),
        notes: String::new(),
    };
    store.upsert_entity(&pilot).unwrap();
    // A fact, thread, alias and voice phase all referencing the omitted
    // entity, plus one fully visible fact to prove nothing over-filters.
    for (subject, predicate) in [(place.id.clone(), "located"), (pilot.id.clone(), "status")] {
        store
            .insert_fact(&Fact {
                id: FactId::from_string(format!("fact_{}", predicate)),
                subject: subject.clone(),
                predicate: predicate.into(),
                object: FactObject::Literal("fine".into()),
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
        .upsert_thread(&Thread {
            id: ThreadId::from_string("thread_about_place"),
            title: "Saltmere arc".into(),
            status: ThreadStatus::Open,
            opened_at: Some(pos(1, 1, 1)),
            paid_at: None,
            max_gap: None,
            load_bearing: false,
            entities: vec![place.id.clone()],
            notes: String::new(),
        })
        .unwrap();
    store
        .upsert_alias(&Alias {
            id: AliasId::from_string("alias_place"),
            entity: place.id.clone(),
            name: "The Gilded Eel".into(),
            known_from: pos(1, 1, 1),
            known_until: None,
            register: Some("neutral".into()),
        })
        .unwrap();
    store
        .upsert_phase(&VoicePhase {
            id: PhaseId::from_string("phase_place"),
            entity: place.id.clone(),
            label: "tavern keeper".into(),
            from: pos(1, 1, 1),
            until: None,
            card: CharacterCardData::new(),
            examples_from_prose: false,
        })
        .unwrap();

    let scope = Scope::Translator {
        upto: pos(1, 9, 9),
        redact: Redaction {
            omit_entity_kinds: vec![EntityKind::Place],
            ..Default::default()
        },
    };
    let kit = tmp.path().join("kit-translator-closure");
    export_series(&store, &scope, &kit).unwrap();
    for file in [
        "entities.jsonl",
        "aliases.jsonl",
        "facts.jsonl",
        "threads.jsonl",
        "markers.jsonl",
    ] {
        let body = std::fs::read_to_string(kit.join(file)).unwrap();
        assert!(
            !body.contains("place_hidden"),
            "omitted entity id leaked into {file}: {body}"
        );
    }
    // The visible fact survives; the dangling ones are dropped.
    let facts = std::fs::read_to_string(kit.join("facts.jsonl")).unwrap();
    assert!(
        facts.contains("fact_status"),
        "visible fact dropped: {facts}"
    );
    assert!(!facts.contains("fact_located"), "{facts}");

    // Closure proof: the kit imports into an empty store.
    let fresh = Store::open(tmp.path().join("fresh.db")).unwrap();
    import_series(&fresh, &kit).unwrap();

    // Author archives are untouched by the filter.
    let archive = tmp.path().join("archive-author");
    export_series(&store, &Scope::Author, &archive).unwrap();
    let author_facts = std::fs::read_to_string(archive.join("facts.jsonl")).unwrap();
    assert!(
        author_facts.contains("fact_located"),
        "Author archive must keep every fact: {author_facts}"
    );
}
