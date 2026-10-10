//! Author-scope backup roundtrip and scoped kit roundtrip (TDD §5, §9).

mod common;

use byron_core::{Scope, Store};
use byron_formats::{export_series, import_series};
use common::*;

#[test]
fn author_roundtrip_preserves_ids_and_content() {
    let (store, _rich) = rich_store();
    let tmp = tempfile::tempdir().unwrap();
    let kit = tmp.path().join("backup.byron");
    export_series(&store, &Scope::Author, &kit).unwrap();

    let restored = Store::open_memory().unwrap();
    let report = import_series(&restored, &kit).unwrap();
    assert_eq!(report.entities, 3);
    assert_eq!(report.aliases, 2);
    assert_eq!(report.facts, 2);
    assert_eq!(report.threads, 2, "open debt thread + bunny");
    assert_eq!(report.markers, 1);
    assert_eq!(report.scenes, 2);
    assert_eq!(report.nodes, 1);
    assert_eq!(report.phases, 1);

    // Full content equality, including stable ULIDs, at Author scope.
    assert_eq!(
        json_of(&store.entities(&Scope::Author, None).unwrap()),
        json_of(&restored.entities(&Scope::Author, None).unwrap())
    );
    assert_eq!(
        json_of(&store.aliases(&Scope::Author, None).unwrap()),
        json_of(&restored.aliases(&Scope::Author, None).unwrap())
    );
    assert_eq!(
        json_of(&store.facts(&Scope::Author, None, None).unwrap()),
        json_of(&restored.facts(&Scope::Author, None, None).unwrap())
    );
    assert_eq!(
        json_of(&store.threads(&Scope::Author, true).unwrap()),
        json_of(&restored.threads(&Scope::Author, true).unwrap())
    );
    assert_eq!(
        json_of(&store.markers(&Scope::Author, None).unwrap()),
        json_of(&restored.markers(&Scope::Author, None).unwrap())
    );
    assert_eq!(
        json_of(&store.nodes(&Scope::Author, None).unwrap()),
        json_of(&restored.nodes(&Scope::Author, None).unwrap())
    );
    assert_eq!(
        json_of(&store.phases(&Scope::Author, None).unwrap()),
        json_of(&restored.phases(&Scope::Author, None).unwrap())
    );
    let mut sa = store.scenes(&Scope::Author).unwrap();
    let mut sb = restored.scenes(&Scope::Author).unwrap();
    sa.sort_by_key(|s| (s.position, s.id.0.clone()));
    sb.sort_by_key(|s| (s.position, s.id.0.clone()));
    assert_eq!(json_of(&sa), json_of(&sb));
    assert_eq!(
        json_of(&store.chunks(&Scope::Author, None).unwrap()),
        json_of(&restored.chunks(&Scope::Author, None).unwrap()),
        "content-derived chunk ids must regenerate identically"
    );

    // Re-export is byte-stable.
    let kit2 = tmp.path().join("backup2.byron");
    export_series(&restored, &Scope::Author, &kit2).unwrap();
    assert_eq!(dir_snapshot(&kit), dir_snapshot(&kit2));
}

#[test]
fn scoped_kit_roundtrip_is_structurally_stable() {
    let (store, _rich) = rich_store();
    let tmp = tempfile::tempdir().unwrap();
    let kit = tmp.path().join("kit-002.byron");
    export_series(&store, &reader(2, 1), &kit).unwrap();

    let fresh = Store::open_memory().unwrap();
    import_series(&fresh, &kit).unwrap();
    let kit2 = tmp.path().join("kit-002-again.byron");
    export_series(&fresh, &reader(2, 1), &kit2).unwrap();
    assert_eq!(
        dir_snapshot(&kit),
        dir_snapshot(&kit2),
        "export -> import -> export at the same scope must be structurally identical"
    );
}

#[test]
fn empty_store_export_import_roundtrip() {
    let store = Store::open_memory().unwrap();
    let tmp = tempfile::tempdir().unwrap();
    let kit = tmp.path().join("empty.byron");
    export_series(&store, &Scope::Author, &kit).unwrap();
    let restored = Store::open_memory().unwrap();
    let report = import_series(&restored, &kit).unwrap();
    assert_eq!(
        report,
        byron_formats::ImportReport::default(),
        "empty interchange imports nothing"
    );
    let kit2 = tmp.path().join("empty2.byron");
    export_series(&restored, &Scope::Author, &kit2).unwrap();
    assert_eq!(dir_snapshot(&kit), dir_snapshot(&kit2));
}

#[test]
fn export_refuses_nonempty_target() {
    let (store, _rich) = rich_store();
    let tmp = tempfile::tempdir().unwrap();
    let kit = tmp.path().join("kit.byron");
    export_series(&store, &Scope::Author, &kit).unwrap();
    let before = dir_snapshot(&kit);
    assert!(export_series(&store, &Scope::Author, &kit).is_err());
    assert_eq!(before, dir_snapshot(&kit), "target must be untouched");
}

#[test]
fn merge_import_updates_by_id_and_keeps_existing_rows() {
    let (store, rich) = rich_store();
    let tmp = tempfile::tempdir().unwrap();
    let kit = tmp.path().join("kit.byron");
    export_series(&store, &Scope::Author, &kit).unwrap();

    // Diverge the copy: change a canonical name on the same entity id.
    let fresh = Store::open_memory().unwrap();
    import_series(&fresh, &kit).unwrap();
    let mut e = fresh
        .entity(&rich.fixture.alice, &Scope::Author)
        .unwrap()
        .unwrap();
    e.canonical = "Alicia Vane".into();
    fresh.upsert_entity(&e).unwrap();

    // Re-import the same kit: upsert by id overwrites the change.
    import_series(&fresh, &kit).unwrap();
    let e = fresh
        .entity(&rich.fixture.alice, &Scope::Author)
        .unwrap()
        .unwrap();
    assert_eq!(e.canonical, "Alice Vane");
}
