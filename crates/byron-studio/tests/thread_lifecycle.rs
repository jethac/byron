//! Thread lifecycle through `StudioProject::upsert_thread` (issue #99):
//! optional validated payoff, ordering after the opening, preserved
//! metadata across edits, bunny no-position invariants, continuity
//! findings around settlement, and Author interchange durability.

use byron_studio::*;
use tempfile::tempdir;

fn entity(id: &str, name: &str) -> Entity {
    Entity {
        id: EntityId::from_string(id),
        kind: EntityKind::Character,
        canonical: name.into(),
        notes: String::new(),
    }
}

fn thread(id: &str, title: &str, status: ThreadStatus) -> Thread {
    Thread {
        id: ThreadId::from_string(id),
        title: title.into(),
        status,
        opened_at: None,
        paid_at: None,
        max_gap: None,
        load_bearing: false,
        entities: vec![],
        notes: String::new(),
    }
}

#[test]
fn payoff_must_be_a_valid_position_not_before_the_opening() {
    let d = tempdir().unwrap();
    let p = StudioProject::create(&d.path().join("story.byron"), "Story", "original").unwrap();
    p.upsert_entity(entity("pilot", "Pilot")).unwrap();

    let mut paid_early = thread("T-early", "The letter", ThreadStatus::Paid);
    paid_early.opened_at = Some(Position::new(1, 2, 0));
    paid_early.paid_at = Some(Position::new(1, 1, 0));
    paid_early.entities = vec![EntityId::from_string("pilot")];
    assert!(p.upsert_thread(paid_early).is_err());
    assert!(
        p.snapshot().unwrap().threads.is_empty(),
        "a refused lifecycle edit must leave no partial thread"
    );

    let mut para_payoff = thread("T-para", "The letter", ThreadStatus::Paid);
    para_payoff.opened_at = Some(Position::new(1, 2, 0));
    para_payoff.paid_at = Some(Position::para_pos(1, 3, 0, 1));
    assert!(p.upsert_thread(para_payoff).is_err());
    assert!(p.snapshot().unwrap().threads.is_empty());

    let mut good = thread("T-good", "The letter", ThreadStatus::Paid);
    good.opened_at = Some(Position::new(1, 2, 0));
    good.paid_at = Some(Position::new(1, 2, 0));
    good.entities = vec![EntityId::from_string("pilot")];
    let snap = p.upsert_thread(good).unwrap();
    assert_eq!(snap.threads[0].paid_at, Some(Position::new(1, 2, 0)));
}

#[test]
fn editing_a_thread_keeps_its_id_and_untouched_metadata() {
    let d = tempdir().unwrap();
    let p = StudioProject::create(&d.path().join("story.byron"), "Story", "original").unwrap();
    p.upsert_entity(entity("pilot", "Pilot")).unwrap();
    p.upsert_entity(entity("duke", "Duke")).unwrap();

    let mut original = thread("T-1", "The letter", ThreadStatus::Open);
    original.opened_at = Some(Position::new(1, 2, 0));
    original.max_gap = Some(3);
    original.load_bearing = true;
    original.entities = vec![EntityId::from_string("pilot")];
    original.notes = "Author-only notebook line".into();
    p.upsert_thread(original.clone()).unwrap();

    let mut retitled = original.clone();
    retitled.title = "The lost letter".into();
    let snap = p.upsert_thread(retitled).unwrap();
    assert_eq!(snap.threads.len(), 1);
    let saved = &snap.threads[0];
    assert_eq!(saved.id, original.id);
    assert_eq!(saved.title, "The lost letter");
    assert_eq!(saved.status, ThreadStatus::Open);
    assert_eq!(saved.opened_at, Some(Position::new(1, 2, 0)));
    assert_eq!(saved.paid_at, None);
    assert_eq!(saved.max_gap, Some(3));
    assert!(saved.load_bearing);
    assert_eq!(saved.entities, vec![EntityId::from_string("pilot")]);
    assert_eq!(saved.notes, "Author-only notebook line");

    // TDD 3.4: paid_at is optional. A paid thread may keep no payoff date,
    // and editing its title must not invent or require one.
    let mut paid = thread("T-2", "Old debt", ThreadStatus::Paid);
    paid.opened_at = Some(Position::new(1, 2, 0));
    p.upsert_thread(paid.clone()).unwrap();
    let mut paid_retitled = paid;
    paid_retitled.title = "Settled debt".into();
    let snap = p.upsert_thread(paid_retitled).unwrap();
    let saved = snap
        .threads
        .iter()
        .find(|t| t.id == ThreadId::from_string("T-2"))
        .unwrap();
    assert_eq!(saved.status, ThreadStatus::Paid);
    assert_eq!(saved.paid_at, None);

    // A recorded payoff survives an unrelated edit.
    let mut dated = thread("T-3", "Favour", ThreadStatus::Paid);
    dated.opened_at = Some(Position::new(1, 2, 0));
    dated.paid_at = Some(Position::new(1, 4, 0));
    p.upsert_thread(dated).unwrap();
    let mut dated_retitled = thread("T-3", "Old favour", ThreadStatus::Paid);
    dated_retitled.opened_at = Some(Position::new(1, 2, 0));
    dated_retitled.paid_at = Some(Position::new(1, 4, 0));
    let snap = p.upsert_thread(dated_retitled).unwrap();
    let saved = snap
        .threads
        .iter()
        .find(|t| t.id == ThreadId::from_string("T-3"))
        .unwrap();
    assert_eq!(saved.paid_at, Some(Position::new(1, 4, 0)));
}

#[test]
fn bunnies_never_gain_a_position() {
    let d = tempdir().unwrap();
    let p = StudioProject::create(&d.path().join("story.byron"), "Story", "original").unwrap();
    p.upsert_entity(entity("pilot", "Pilot")).unwrap();

    let mut bunny_with_open = thread("T-b1", "Weather omen", ThreadStatus::Bunny);
    bunny_with_open.opened_at = Some(Position::new(1, 1, 0));
    assert!(p.upsert_thread(bunny_with_open).is_err());

    let mut bunny_with_payoff = thread("T-b2", "Weather omen", ThreadStatus::Bunny);
    bunny_with_payoff.paid_at = Some(Position::new(1, 1, 0));
    assert!(p.upsert_thread(bunny_with_payoff).is_err());

    assert!(p.snapshot().unwrap().threads.is_empty());
}

#[test]
fn continuity_findings_precede_settlement_and_clear_after_it() {
    let d = tempdir().unwrap();
    let path = d.path().join("story.byron");
    let p = StudioProject::create(&path, "Story", "original").unwrap();
    p.upsert_entity(entity("pilot", "Pilot")).unwrap();
    let mut t = thread("T-arc", "The promise", ThreadStatus::Open);
    t.opened_at = Some(Position::new(1, 1, 0));
    t.max_gap = Some(1);
    t.load_bearing = true;
    t.entities = vec![EntityId::from_string("pilot")];
    p.upsert_thread(t).unwrap();
    let snap = p.create_scene("Quiet chapters", "1.3.1").unwrap();
    p.save_scene(&snap.scenes[0].id, "Nothing about the promise.")
        .unwrap();
    p.upsert_plan(PlanNode {
        id: NodeId::from_string("N-arc"),
        parent: None,
        order: 0,
        label: "Arc one".into(),
        span: (Position::new(1, 1, 0), Some(Position::new(1, 2, 0))),
        summary: "The promise is kept".into(),
        synopsis: None,
        synopsis_provenance: None,
        threads: vec![ThreadId::from_string("T-arc")],
        facts_to_establish: vec![],
        facts_to_plant: vec![],
        status: NodeStatus::Planned,
    })
    .unwrap();

    let checked = p.check().unwrap();
    let rules: Vec<&str> = checked.findings.iter().map(|f| f.rule.as_str()).collect();
    assert!(
        rules.contains(&"dropped_thread") || rules.contains(&"overdue_payoff"),
        "UI-created structured data must reach the continuity rules, got {rules:?}"
    );

    let mut settled = thread("T-arc", "The promise", ThreadStatus::Paid);
    settled.opened_at = Some(Position::new(1, 1, 0));
    settled.paid_at = Some(Position::new(1, 3, 1));
    settled.max_gap = Some(1);
    settled.load_bearing = true;
    settled.entities = vec![EntityId::from_string("pilot")];
    p.upsert_thread(settled).unwrap();
    let checked = p.check().unwrap();
    assert!(
        !checked.findings.iter().any(|f| f.rule == "dropped_thread"),
        "a settled thread is no longer overdue: {:?}",
        checked.findings
    );
    assert!(
        !checked.findings.iter().any(|f| f.rule == "overdue_payoff"),
        "a paid thread no longer owes a payoff: {:?}",
        checked.findings
    );
}

#[test]
fn reopen_and_author_interchange_preserve_thread_lifecycle() {
    let d = tempdir().unwrap();
    let path = d.path().join("story.byron");
    let p = StudioProject::create(&path, "Story", "original").unwrap();
    p.upsert_entity(entity("pilot", "Pilot")).unwrap();

    let mut bunny = thread("T-b", "Weather omen", ThreadStatus::Bunny);
    bunny.notes = "Maybe a motif".into();
    let mut open = thread("T-o", "The letter", ThreadStatus::Open);
    open.opened_at = Some(Position::new(1, 2, 0));
    open.max_gap = Some(3);
    open.load_bearing = true;
    open.entities = vec![EntityId::from_string("pilot")];
    open.notes = "Author note".into();
    let mut paid = thread("T-p", "Old debt", ThreadStatus::Paid);
    paid.opened_at = Some(Position::new(1, 2, 0));
    paid.paid_at = Some(Position::new(1, 4, 0));
    let mut dropped = thread("T-d", "Harbour lights", ThreadStatus::Dropped);
    dropped.opened_at = Some(Position::new(1, 2, 0));
    for t in [bunny, open, paid, dropped] {
        p.upsert_thread(t).unwrap();
    }
    let before = format!("{:?}", p.snapshot().unwrap().threads);

    drop(p);
    let reopened = StudioProject::open(&path).unwrap();
    let after = format!("{:?}", reopened.snapshot().unwrap().threads);
    assert_eq!(before, after, "reopen must preserve every lifecycle field");

    let kit = d.path().join("author-kit");
    byron_formats::export_series(reopened.store(), &Scope::Author, &kit).unwrap();
    let restored_store = Store::open_memory().unwrap();
    byron_formats::import_series(&restored_store, &kit).unwrap();
    let mut imported = restored_store.threads(&Scope::Author, true).unwrap();
    imported.sort_by(|a, b| a.id.as_str().cmp(b.id.as_str()));
    let mut expected = reopened.snapshot().unwrap().threads;
    expected.sort_by(|a, b| a.id.as_str().cmp(b.id.as_str()));
    assert_eq!(format!("{imported:?}"), format!("{expected:?}"));
}
