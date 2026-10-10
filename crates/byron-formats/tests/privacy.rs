//! Scoped export privacy (TDD §4.1, §10): nothing outside the scope's
//! predicate and column gating may reach the exported folder.

mod common;

use byron_core::scope::Redaction;
use byron_core::{EntityKind, Scope};
use byron_formats::export_series;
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
