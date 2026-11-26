//! Tests for B-08 built-in story-method plan tree templates (#81).

use byron_core::ids::NodeId;
use byron_core::model::{NodeStatus, PlanNode};
use byron_core::{Position, Scope, Store};
use byron_formats::{apply_story_template, list_story_templates, TemplateApplyOptions};

#[test]
fn every_builtin_template_instantiates_a_valid_tree_with_empty_summaries() {
    let templates = list_story_templates();
    let ids: Vec<&str> = templates.iter().map(|t| t.id).collect();
    for expected in [
        "three_act",
        "save_the_cat",
        "heros_journey",
        "kishotenketsu",
        "seven_point",
        "snowflake",
    ] {
        assert!(ids.contains(&expected), "missing template `{expected}`");
    }

    for info in &templates {
        let store = Store::open_memory().unwrap();
        let report = apply_story_template(&store, info.id, &TemplateApplyOptions::default(), false)
            .unwrap_or_else(|e| panic!("template `{}` failed: {e:#}", info.id));

        assert!(report.changed);
        assert_eq!(report.created, info.node_count);
        assert_eq!(report.nodes.len(), info.node_count);

        let stored = store.nodes(&Scope::Author, None).unwrap();
        assert_eq!(stored.len(), info.node_count);
        for node in &stored {
            assert!(
                node.summary.is_empty(),
                "template `{}` node `{}` must have an empty summary",
                info.id,
                node.label
            );
            assert!(node.synopsis.is_none());
            assert_eq!(node.status, NodeStatus::Planned);
            assert!(
                node.span.1.is_some_and(|u| u > node.span.0),
                "template `{}` node `{}` must have a positive-length span",
                info.id,
                node.label
            );
        }

        // Dry run on already-applied template reports changed = false.
        let dry =
            apply_story_template(&store, info.id, &TemplateApplyOptions::default(), true).unwrap();
        assert!(!dry.changed);
        assert_eq!(dry.created, 0);

        // Re-applying is strictly idempotent.
        let again =
            apply_story_template(&store, info.id, &TemplateApplyOptions::default(), false).unwrap();
        assert!(!again.changed);
        assert_eq!(again.created, 0);
        assert_eq!(
            store.nodes(&Scope::Author, None).unwrap().len(),
            info.node_count
        );
    }
}

#[test]
fn template_handles_fewer_chapters_than_beats_and_nesting_under_parent() {
    let store = Store::open_memory().unwrap();

    // Save the Cat has 15 beats; apply inside just 3 chapters (subdivides by scene).
    let report = apply_story_template(
        &store,
        "save_the_cat",
        &TemplateApplyOptions {
            book: 2,
            start_chapter: 1,
            chapters: Some(3),
            parent: None,
            request_key: Some("book2-stc".into()),
        },
        false,
    )
    .unwrap();
    assert!(report.changed);
    assert_eq!(report.nodes[0].span.0, Position::new(2, 1, 1));
    assert_eq!(report.nodes[0].span.1, Some(Position::new(2, 4, 1)));

    // Nest Kishōtenketsu under an existing parent node.
    let parent_id = NodeId::from_string("node_arc_1");
    store
        .insert_node(&PlanNode {
            id: parent_id.clone(),
            parent: None,
            order: 0,
            label: "Arc 1".into(),
            span: (Position::new(1, 1, 1), Some(Position::new(1, 9, 1))),
            summary: String::new(),
            synopsis: None,
            synopsis_provenance: None,
            threads: vec![],
            facts_to_establish: vec![],
            facts_to_plant: vec![],
            status: NodeStatus::Planned,
        })
        .unwrap();

    let nested = apply_story_template(
        &store,
        "kishotenketsu",
        &TemplateApplyOptions {
            book: 1,
            start_chapter: 1,
            chapters: None,
            parent: Some(parent_id.clone()),
            request_key: None,
        },
        false,
    )
    .unwrap();
    assert_eq!(nested.nodes[0].parent.as_ref(), Some(&parent_id));
    assert_eq!(nested.nodes[0].span.0, Position::new(1, 1, 1));
    assert_eq!(nested.nodes[0].span.1, Some(Position::new(1, 9, 1)));
}

#[test]
fn dry_run_leaves_store_completely_unchanged() {
    let store = Store::open_memory().unwrap();
    let preview = apply_story_template(
        &store,
        "heros_journey",
        &TemplateApplyOptions::default(),
        true,
    )
    .unwrap();
    assert!(preview.changed);
    assert!(preview.created > 0);
    assert!(
        store.nodes(&Scope::Author, None).unwrap().is_empty(),
        "dry run must not write any plan nodes"
    );
}
