use byron_core::*;

#[test]
fn reveal_gate_can_scan_past_a_nonword_unicode_match_without_panicking() {
    let store = Store::open_memory().unwrap();
    let e = Entity {
        id: EntityId::new(),
        kind: EntityKind::Character,
        canonical: "日本語".into(),
        notes: String::new(),
    };
    store.upsert_entity(&e).unwrap();
    store.set_generic(&e.id, "the pilot").unwrap();
    let scope = Scope::Reader {
        upto: Position::new(1, 1, 1),
    };
    let text = "x日本語! 日本語!";
    let spoilers = reveal::gate(&store, &scope, text).unwrap();
    assert_eq!(spoilers.len(), 1);
    assert_eq!(
        reveal::genericise(&store, &scope, text).unwrap(),
        "x日本語! the pilot!"
    );
}
