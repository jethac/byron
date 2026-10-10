use byron_core::*;

fn node(parent: Option<NodeId>, end: Option<Position>) -> PlanNode {
    PlanNode {
        id: NodeId::new(),
        parent,
        order: 0,
        label: "arc".into(),
        span: (Position::new(1, 1, 1), end),
        summary: String::new(),
        synopsis: None,
        synopsis_provenance: None,
        threads: vec![],
        facts_to_establish: vec![],
        facts_to_plant: vec![],
        status: NodeStatus::Planned,
    }
}

#[test]
fn an_open_ended_series_root_can_contain_a_bounded_chapter() {
    let store = Store::open_memory().unwrap();
    let root = node(None, None);
    store.insert_node(&root).unwrap();
    let child = node(Some(root.id), Some(Position::new(1, 2, 1)));
    store.insert_node(&child).unwrap();
}

#[test]
fn a_plan_cannot_reparent_itself_under_its_descendant() {
    let store = Store::open_memory().unwrap();
    let mut root = node(None, Some(Position::new(1, 9, 1)));
    store.insert_node(&root).unwrap();
    let child = node(Some(root.id.clone()), root.span.1);
    store.insert_node(&child).unwrap();
    root.parent = Some(child.id);
    assert!(store.insert_node(&root).is_err());
    assert!(store.node(&root.id).unwrap().unwrap().parent.is_none());
}

#[test]
fn shrinking_a_plan_cannot_leave_its_child_outside_the_span() {
    let store = Store::open_memory().unwrap();
    let mut root = node(None, Some(Position::new(1, 9, 1)));
    store.insert_node(&root).unwrap();
    let child = node(Some(root.id.clone()), Some(Position::new(1, 8, 1)));
    store.insert_node(&child).unwrap();
    root.span.1 = Some(Position::new(1, 2, 1));
    assert!(store.insert_node(&root).is_err());
    assert_eq!(
        store.node(&root.id).unwrap().unwrap().span.1,
        Some(Position::new(1, 9, 1))
    );
}
