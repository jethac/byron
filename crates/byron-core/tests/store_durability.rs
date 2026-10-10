use byron_core::*;

#[test]
fn atomic_changes_rollback_when_later_operation_fails() {
    let store = Store::open_memory().unwrap();
    let entity = Entity {
        id: EntityId::new(),
        kind: EntityKind::Character,
        canonical: "Pilot".into(),
        notes: String::new(),
    };
    let result: Result<()> = store.atomic(|s| {
        s.upsert_entity(&entity)?;
        Err(Error::Other("Later save failed".into()))
    });
    assert!(result.is_err());
    assert!(store.entities(&Scope::Author, None).unwrap().is_empty());
}

#[test]
fn backup_includes_uncheckpointed_wal_and_preserves_source() {
    let d = tempfile::tempdir().unwrap();
    let source = Store::open(d.path().join("source.db")).unwrap();
    source.capture_note("Saved in WAL").unwrap();
    let target_path = d.path().join("target.db");
    source.backup_to(&target_path).unwrap();
    let target = Store::open(&target_path).unwrap();
    assert_eq!(
        target.notebook(&Scope::Author).unwrap()[0].1,
        "Saved in WAL"
    );
    target.capture_note("Fork only").unwrap();
    assert_eq!(source.notebook(&Scope::Author).unwrap().len(), 1);
}

#[test]
fn story_positions_reject_overflow_instead_of_wrapping_to_other_chapters() {
    for bad in [
        "65536.1.1",
        "1.4294967296.1",
        "1.1.65536",
        "1.1.1.4294967296",
        "4294967296",
    ] {
        assert!(Position::parse(bad).is_err(), "accepted overflow: {bad}");
    }
}

#[test]
fn nested_atomic_operations_do_not_commit_an_outer_failed_save() {
    let store = Store::open_memory().unwrap();
    let result: Result<()> = store.atomic(|s| {
        s.atomic(|inner| inner.capture_note("Nested save"))?;
        assert_eq!(s.notebook(&Scope::Author)?.len(), 1);
        Err(Error::Other("Outer save failed".into()))
    });
    assert!(matches!(result, Err(Error::Other(ref message)) if message == "Outer save failed"));
    assert!(store.notebook(&Scope::Author).unwrap().is_empty());
}
