//! Kit diff (TDD §5: structural diff by ID) and the leak-test harness
//! (TDD §9/§10).

mod common;

use byron_core::{Position, Scene, SceneId, Store};
use byron_formats::{diff_kits, export_series, run_leaktest, DiffChange};
use common::*;

#[test]
fn kit_diff_reports_structural_changes() {
    let (store, rich) = rich_store();
    let tmp = tempfile::tempdir().unwrap();
    let a = tmp.path().join("a.byron");
    let b = tmp.path().join("b.byron");
    export_series(&store, &reader(2, 1), &a).unwrap();
    export_series(&store, &reader(9, 9), &b).unwrap();

    let diff = diff_kits(&a, &b).unwrap();
    let has = |table: &str, change: DiffChange| {
        diff.iter().any(|e| e.table == table && e.change == change)
    };
    // The ch3 reveal moves between the two kits.
    assert!(has("facts", DiffChange::Added), "{diff:?}");
    assert!(has("aliases", DiffChange::Added), "{diff:?}");
    assert!(has("prose", DiffChange::Added), "{diff:?}");
    // The debt thread is in both (title hidden identically).
    assert!(!has("threads", DiffChange::Changed), "{diff:?}");
    let _ = rich;
}

#[test]
fn diff_identical_kits_is_empty() {
    let (store, _rich) = rich_store();
    let tmp = tempfile::tempdir().unwrap();
    let a = tmp.path().join("a.byron");
    let b = tmp.path().join("b.byron");
    export_series(&store, &reader(4, 1), &a).unwrap();
    export_series(&store, &reader(4, 1), &b).unwrap();
    assert!(diff_kits(&a, &b).unwrap().is_empty());
}

#[test]
fn diff_rejects_non_interchange_folders() {
    let tmp = tempfile::tempdir().unwrap();
    let a = tmp.path().join("a");
    std::fs::create_dir_all(&a).unwrap();
    assert!(diff_kits(&a, &a).is_err());
}

#[test]
fn diff_covers_derived_kit_files() {
    let (store, _rich) = rich_store();
    let tmp = tempfile::tempdir().unwrap();
    let a = tmp.path().join("a.byron");
    let b = tmp.path().join("b.byron");
    export_series(&store, &reader(9, 9), &a).unwrap();
    export_series(&store, &reader(9, 9), &b).unwrap();

    // Tamper one derived file in b.
    let glossary = b.join("glossary.tbx");
    let text = std::fs::read_to_string(&glossary).unwrap();
    std::fs::write(&glossary, text.replace("Alice", "Alicia")).unwrap();

    let diff = diff_kits(&a, &b).unwrap();
    assert!(
        diff.iter()
            .any(|e| e.id.contains("glossary") && e.change == DiffChange::Changed),
        "derived files must be diffed: {diff:?}"
    );
    // Removing one is also visible.
    std::fs::remove_file(b.join("lorebook.json")).unwrap();
    let diff = diff_kits(&a, &b).unwrap();
    assert!(
        diff.iter()
            .any(|e| e.id.contains("lorebook") && e.change == DiffChange::Removed),
        "{diff:?}"
    );
}

#[test]
fn leaktest_passes_on_clean_fixture() {
    let (store, _rich) = rich_store();
    let tmp = tempfile::tempdir().unwrap();
    let report = run_leaktest(
        &store,
        &[reader(1, 2), reader(9, 9)],
        &tmp.path().join("work"),
    )
    .unwrap();
    assert!(report.is_clean(), "clean fixture must pass: {report:?}");
}

#[test]
fn leaktest_detects_spoiler_in_reader_visible_prose() {
    // An authoring error: the alias "Captain Vane" is revealed at 1.3.1 but
    // the prose at 1.1.1 already uses it. A Reader(1.2) kit leaks it.
    let store = Store::open_memory().unwrap();
    let alice = EntityId::new();
    store
        .upsert_entity(&Entity {
            id: alice.clone(),
            kind: EntityKind::Character,
            canonical: "Alice".into(),
            notes: String::new(),
        })
        .unwrap();
    store
        .upsert_alias(&Alias {
            id: AliasId::new(),
            entity: alice.clone(),
            name: "Captain Vane".into(),
            known_from: Position::parse("1.3.1").unwrap(),
            known_until: None,
            register: None,
        })
        .unwrap();
    store
        .upsert_scene(&Scene {
            id: SceneId::new(),
            position: Position::parse("1.1.1").unwrap(),
            title: "Early".into(),
            text: "Captain Vane smoked on deck.".into(),
            status: SceneStatus::Written,
        })
        .unwrap();

    let tmp = tempfile::tempdir().unwrap();
    let report = run_leaktest(&store, &[reader(1, 2)], &tmp.path().join("work")).unwrap();
    assert!(!report.is_clean(), "spoiler in prose must be detected");
    let leaked: Vec<_> = report
        .results
        .iter()
        .filter(|c| !c.passed)
        .flat_map(|c| c.detail.lines())
        .collect();
    assert!(
        leaked.iter().any(|d| d.contains("Captain Vane")),
        "{leaked:?}"
    );
}

#[test]
fn leaktest_empty_store_passes() {
    let store = Store::open_memory().unwrap();
    let tmp = tempfile::tempdir().unwrap();
    let report = run_leaktest(&store, &[reader(9, 9)], &tmp.path().join("work")).unwrap();
    assert!(report.is_clean(), "{report:?}");
}
