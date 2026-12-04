//! B-50 / #88: deterministic, private-by-construction studio canon bundles.

use byron_core::ids::{
    AliasId, ChunkId, EntityId, FactId, MarkerId, NodeId, PhaseId, SceneId, ThreadId,
};
use byron_core::model::{
    Alias, Chunk, Confidence, Entity, EntityKind, Fact, FactObject, Marker, MarkerKind, NodeStatus,
    NoteVisibility, PlanNode, Provenance, Scene, SceneStatus, Span, Thread, ThreadStatus,
    VoicePhase,
};
use byron_core::{Position, Scope, Store};
use byron_formats::studio::{
    export_studio_bundle, import_studio_bundle, inspect_studio_bundle, ConflictPolicy,
    STUDIO_BUNDLE_FORMAT,
};
use serde_json::Value;

const PRIVATE_NOTEBOOK: &str = "PRIVATE-NOTEBOOK-CAPTURE-7f3a";
const PRIVATE_ENTITY_NOTE: &str = "PRIVATE-ENTITY-NOTE-7f3a";
const PRIVATE_FACT_NOTE: &str = "PRIVATE-FACT-CITATION-7f3a";
const PRIVATE_PLAN_SUMMARY: &str = "PRIVATE-PLAN-SUMMARY-7f3a";
const PRIVATE_THREAD_NOTES: &str = "PRIVATE-THREAD-NOTES-7f3a";
const PRIVATE_BUNNY_TITLE: &str = "PRIVATE-BUNNY-TITLE-7f3a";
const AUTHOR_MARKER_NOTE: &str = "PRIVATE-AUTHOR-MARKER-NOTE-7f3a";
const TRANSLATOR_MARKER_NOTE: &str = "shared translator marker note";

fn pos(chapter: u32) -> Position {
    Position::new(1, chapter, 1)
}

fn entity(id: &str, canonical: &str, notes: &str) -> Entity {
    Entity {
        id: EntityId::from_string(id),
        kind: EntityKind::Character,
        canonical: canonical.to_string(),
        notes: notes.to_string(),
    }
}

fn fact(id: &str, subject: &str, object: &str, note: &str) -> Fact {
    Fact {
        id: FactId::from_string(id),
        subject: EntityId::from_string(subject),
        predicate: "knows".to_string(),
        object: FactObject::Literal(object.to_string()),
        true_from: pos(1),
        true_until: None,
        revealed_at: pos(2),
        known_by: vec![],
        provenance: Provenance::Author,
        confidence: Confidence::Asserted,
        note: note.to_string(),
        when: None,
    }
}

fn node(id: &str, label: &str, summary: &str) -> PlanNode {
    PlanNode {
        id: NodeId::from_string(id),
        parent: None,
        order: 1,
        label: label.to_string(),
        span: (pos(1), Some(Position::new(1, 3, 1))),
        summary: summary.to_string(),
        synopsis: Some("shared synopsis".to_string()),
        synopsis_provenance: Some(Provenance::Author),
        threads: vec![],
        facts_to_establish: vec![FactId::from_string("fact_shared")],
        facts_to_plant: vec![],
        status: NodeStatus::Planned,
    }
}

fn writer_store(writer: &str) -> Store {
    let store = Store::open_memory().unwrap();
    store
        .upsert_entity(&entity("ent_shared", "Mira", PRIVATE_ENTITY_NOTE))
        .unwrap();
    store
        .upsert_alias(&Alias {
            id: AliasId::from_string("alias_shared"),
            entity: EntityId::from_string("ent_shared"),
            name: "Captain Mira".to_string(),
            known_from: pos(1),
            known_until: None,
            register: Some("formal".to_string()),
        })
        .unwrap();
    store
        .insert_fact(&fact(
            "fact_shared",
            "ent_shared",
            "the tide",
            PRIVATE_FACT_NOTE,
        ))
        .unwrap();
    store
        .upsert_phase(&VoicePhase {
            id: PhaseId::from_string("phase_shared"),
            entity: EntityId::from_string("ent_shared"),
            label: "before exile".to_string(),
            from: pos(1),
            until: None,
            card: serde_json::json!({"name": "Mira", "description": "voice"})
                .as_object()
                .unwrap()
                .clone(),
            examples_from_prose: false,
        })
        .unwrap();
    store
        .upsert_thread(&Thread {
            id: ThreadId::from_string("thread_shared"),
            title: "The lighthouse".to_string(),
            status: ThreadStatus::Open,
            opened_at: Some(pos(1)),
            paid_at: None,
            max_gap: Some(4),
            load_bearing: true,
            entities: vec![EntityId::from_string("ent_shared")],
            notes: PRIVATE_THREAD_NOTES.to_string(),
        })
        .unwrap();
    store
        .upsert_thread(&Thread {
            id: ThreadId::from_string("thread_bunny"),
            title: PRIVATE_BUNNY_TITLE.to_string(),
            status: ThreadStatus::Bunny,
            opened_at: None,
            paid_at: None,
            max_gap: None,
            load_bearing: false,
            entities: vec![],
            notes: "bunny scratch".to_string(),
        })
        .unwrap();
    store
        .insert_node(&node("node_shared", "Act I", PRIVATE_PLAN_SUMMARY))
        .unwrap();

    let scene = Scene {
        id: SceneId::from_string(format!("scene_{writer}")),
        position: pos(1),
        title: "Arrival".to_string(),
        text: "The lamp was lit.".to_string(),
        status: SceneStatus::Written,
    };
    store.upsert_scene(&scene).unwrap();
    store
        .insert_chunk(&Chunk {
            id: ChunkId::from_string(format!("chunk_{writer}")),
            scene: scene.id,
            position: pos(1),
            text: "The lamp was lit.".to_string(),
            entities: vec![EntityId::from_string("ent_shared")],
            embedding: None,
        })
        .unwrap();
    for (id, note, visibility) in [
        ("marker_author", AUTHOR_MARKER_NOTE, NoteVisibility::Author),
        (
            "marker_translator",
            TRANSLATOR_MARKER_NOTE,
            NoteVisibility::Translator,
        ),
    ] {
        store
            .insert_marker(&Marker {
                id: MarkerId::from_string(id),
                span: Span {
                    chunk: ChunkId::from_string(format!("chunk_{writer}")),
                    byte_start: 4,
                    byte_end: 8,
                },
                position: pos(1),
                kind: MarkerKind::Foreshadow,
                thread: Some(ThreadId::from_string("thread_shared")),
                fact: Some(FactId::from_string("fact_shared")),
                note: note.to_string(),
                note_visibility: visibility,
            })
            .unwrap();
    }
    store.capture_note(PRIVATE_NOTEBOOK).unwrap();
    store
}

fn bundle_json(path: &std::path::Path) -> Value {
    serde_json::from_slice(&std::fs::read(path).unwrap()).unwrap()
}

#[test]
fn studio_bundle_is_deterministic_and_inspectable() {
    let dir = tempfile::tempdir().unwrap();
    let store = writer_store("a");
    let first = dir.path().join("first.json");
    let second = dir.path().join("second.json");

    let a = export_studio_bundle(&store, &first, "writer-a", false).unwrap();
    let b = export_studio_bundle(&store, &second, "writer-a", false).unwrap();
    assert!(a.changed && b.changed);
    assert_eq!(a.content_sha256, b.content_sha256);
    assert_eq!(
        std::fs::read(&first).unwrap(),
        std::fs::read(&second).unwrap()
    );
    assert_eq!(a.counts.entities, 1);
    assert_eq!(a.counts.aliases, 1);
    assert_eq!(a.counts.facts, 1);
    assert_eq!(a.counts.voice_phases, 1);
    assert_eq!(a.counts.plan_nodes, 1);
    assert_eq!(a.counts.threads, 1);
    assert_eq!(a.counts.markers, 2);

    let inspected = inspect_studio_bundle(&first).unwrap();
    assert_eq!(inspected.format, STUDIO_BUNDLE_FORMAT);
    assert_eq!(inspected.writer_id, "writer-a");
    assert_eq!(inspected.content_sha256, a.content_sha256);
    assert_eq!(inspected.counts, a.counts);

    let again = export_studio_bundle(&store, &first, "writer-a", false).unwrap();
    assert!(!again.changed, "identical export is idempotent");
    let dry = export_studio_bundle(&store, &dir.path().join("dry.json"), "writer-a", true).unwrap();
    assert!(dry.changed);
    assert!(!dir.path().join("dry.json").exists());
}

#[test]
fn studio_bundle_never_leaks_private_notebook_or_author_notes() {
    let dir = tempfile::tempdir().unwrap();
    let store = writer_store("a");
    let path = dir.path().join("bundle.json");
    export_studio_bundle(&store, &path, "writer-a", false).unwrap();

    let raw = std::fs::read_to_string(&path).unwrap();
    for secret in [
        PRIVATE_NOTEBOOK,
        PRIVATE_ENTITY_NOTE,
        PRIVATE_FACT_NOTE,
        PRIVATE_PLAN_SUMMARY,
        PRIVATE_THREAD_NOTES,
        PRIVATE_BUNNY_TITLE,
        AUTHOR_MARKER_NOTE,
    ] {
        assert!(!raw.contains(secret), "bundle leaked {secret}: {raw}");
    }
    assert!(raw.contains(TRANSLATOR_MARKER_NOTE));

    let value = bundle_json(&path);
    assert_eq!(value["format"], STUDIO_BUNDLE_FORMAT);
    assert!(value.get("notebook").is_none());
    let author_marker = value["markers"]
        .as_array()
        .unwrap()
        .iter()
        .find(|marker| marker["id"] == "marker_author")
        .unwrap();
    assert!(author_marker["note"].is_null());
    assert_eq!(author_marker["note_visibility"], "author");
    let translator_marker = value["markers"]
        .as_array()
        .unwrap()
        .iter()
        .find(|marker| marker["id"] == "marker_translator")
        .unwrap();
    assert_eq!(translator_marker["note"], TRANSLATOR_MARKER_NOTE);
}

#[test]
fn tampered_bundle_is_refused_by_inspect_and_import() {
    let dir = tempfile::tempdir().unwrap();
    let store = writer_store("a");
    let path = dir.path().join("bundle.json");
    export_studio_bundle(&store, &path, "writer-a", false).unwrap();

    let mut value = bundle_json(&path);
    value["facts"][0]["object"] = serde_json::json!({"literal": "tampered"});
    std::fs::write(&path, serde_json::to_vec_pretty(&value).unwrap()).unwrap();

    let inspect = inspect_studio_bundle(&path).unwrap_err().to_string();
    assert!(inspect.contains("content_sha256"), "{inspect}");
    let target = Store::open_memory().unwrap();
    let import = import_studio_bundle(&target, &path, ConflictPolicy::FlagReview, false)
        .unwrap_err()
        .to_string();
    assert!(import.contains("content_sha256"), "{import}");
}

#[test]
fn import_merges_shared_canon_and_is_idempotent() {
    let dir = tempfile::tempdir().unwrap();
    let source = writer_store("a");
    let path = dir.path().join("bundle.json");
    export_studio_bundle(&source, &path, "writer-a", false).unwrap();

    let target = Store::open_memory().unwrap();
    target.capture_note("WRITER-B-PRIVATE-NOTEBOOK").unwrap();
    let imported = import_studio_bundle(&target, &path, ConflictPolicy::FlagReview, false).unwrap();
    assert!(imported.changed, "{imported:?}");
    assert_eq!(imported.imported.entities, 1);
    assert_eq!(imported.imported.aliases, 1);
    assert_eq!(imported.imported.facts, 1);
    assert_eq!(imported.imported.voice_phases, 1);
    assert_eq!(imported.imported.plan_nodes, 1);
    assert_eq!(imported.imported.threads, 1);
    // Markers belong to writer A's chunk ids, which writer B does not have.
    assert_eq!(imported.imported.markers, 0);

    let facts = target.facts(&Scope::Author, None, None).unwrap();
    assert_eq!(facts.len(), 1);
    assert_eq!(facts[0].object, FactObject::Literal("the tide".into()));
    assert!(target
        .node(&NodeId::from_string("node_shared"))
        .unwrap()
        .is_some());
    let notebook = target.notebook(&Scope::Author).unwrap();
    assert_eq!(notebook.len(), 1, "writer A's notebook never arrives");
    assert_eq!(notebook[0].1, "WRITER-B-PRIVATE-NOTEBOOK");

    let again = import_studio_bundle(&target, &path, ConflictPolicy::FlagReview, false).unwrap();
    assert!(!again.changed, "re-import must write nothing: {again:?}");
    assert_eq!(again.writes, 0);
    assert!(again.conflicts.is_empty(), "{again:?}");
}

#[test]
fn flag_review_preserves_local_conflicts_and_surfaces_them_once() {
    let dir = tempfile::tempdir().unwrap();
    let source = writer_store("a");
    let path = dir.path().join("bundle.json");
    export_studio_bundle(&source, &path, "writer-a", false).unwrap();

    let target = Store::open_memory().unwrap();
    target
        .upsert_entity(&entity("ent_shared", "Local Mira", "local notes"))
        .unwrap();
    target
        .insert_fact(&fact(
            "fact_shared",
            "ent_shared",
            "a different tide",
            "local citation",
        ))
        .unwrap();
    target
        .upsert_thread(&Thread {
            id: ThreadId::from_string("thread_shared"),
            title: "Local lighthouse".to_string(),
            status: ThreadStatus::Open,
            opened_at: Some(pos(1)),
            paid_at: None,
            max_gap: None,
            load_bearing: false,
            entities: vec![],
            notes: "local thread notes".to_string(),
        })
        .unwrap();
    target
        .insert_node(&node("node_shared", "Local act", "local summary"))
        .unwrap();

    let report = import_studio_bundle(&target, &path, ConflictPolicy::FlagReview, false).unwrap();
    assert!(report.changed);
    assert_eq!(report.conflicts.len(), 4, "{report:?}");
    assert!(report
        .conflicts
        .iter()
        .all(|conflict| conflict.resolution == "local_kept"));
    assert_eq!(
        target
            .entity(&EntityId::from_string("ent_shared"), &Scope::Author)
            .unwrap()
            .unwrap()
            .canonical,
        "Local Mira"
    );
    assert_eq!(
        target
            .fact(&FactId::from_string("fact_shared"), &Scope::Author)
            .unwrap()
            .unwrap()
            .object,
        FactObject::Literal("a different tide".into())
    );
    let proposed = target
        .facts(&Scope::Author, None, None)
        .unwrap()
        .into_iter()
        .filter(|fact| fact.confidence == Confidence::Proposed)
        .count();
    assert_eq!(
        proposed, 0,
        "fact conflicts use the review lane, not synthetic canon"
    );
    let conflicts = target
        .proposals(None, Some(byron_formats::STUDIO_CONFLICT_KIND))
        .unwrap();
    assert_eq!(conflicts.len(), 4, "entity/fact/thread/node conflict items");
    let fact_conflict = conflicts
        .iter()
        .find(|(_, _, payload, _)| payload["kind"] == "fact")
        .expect("fact conflict is queued for review");
    assert_eq!(fact_conflict.2["id"], "fact_shared");
    assert!(fact_conflict.2["local"].is_object());
    assert!(fact_conflict.2["incoming"].is_object());

    let again = import_studio_bundle(&target, &path, ConflictPolicy::FlagReview, false).unwrap();
    assert!(!again.changed, "{again:?}");
    assert_eq!(again.writes, 0);
    assert_eq!(
        target
            .proposals(None, Some(byron_formats::STUDIO_CONFLICT_KIND))
            .unwrap()
            .len(),
        4
    );
}

#[test]
fn take_incoming_replaces_shared_fields_but_keeps_private_notes() {
    let dir = tempfile::tempdir().unwrap();
    let source = writer_store("a");
    let path = dir.path().join("bundle.json");
    export_studio_bundle(&source, &path, "writer-a", false).unwrap();

    let target = Store::open_memory().unwrap();
    target
        .upsert_entity(&entity("ent_shared", "Local Mira", "local entity notes"))
        .unwrap();
    target
        .insert_fact(&fact(
            "fact_shared",
            "ent_shared",
            "a different tide",
            "local citation",
        ))
        .unwrap();

    let report = import_studio_bundle(&target, &path, ConflictPolicy::TakeIncoming, false).unwrap();
    assert!(report.changed);
    assert!(report
        .conflicts
        .iter()
        .all(|conflict| conflict.resolution == "incoming_taken"));
    let entity = target
        .entity(&EntityId::from_string("ent_shared"), &Scope::Author)
        .unwrap()
        .unwrap();
    assert_eq!(entity.canonical, "Mira");
    assert_eq!(entity.notes, "local entity notes");
    let fact = target
        .fact(&FactId::from_string("fact_shared"), &Scope::Author)
        .unwrap()
        .unwrap();
    assert_eq!(fact.object, FactObject::Literal("the tide".into()));
    assert_eq!(fact.note, "local citation");
}

#[test]
fn dry_run_import_reports_without_writing() {
    let dir = tempfile::tempdir().unwrap();
    let source = writer_store("a");
    let path = dir.path().join("bundle.json");
    export_studio_bundle(&source, &path, "writer-a", false).unwrap();

    let target = Store::open_memory().unwrap();
    let preview = import_studio_bundle(&target, &path, ConflictPolicy::FlagReview, true).unwrap();
    assert!(preview.changed);
    assert_eq!(preview.imported.entities, 1);
    assert!(target.entities(&Scope::Author, None).unwrap().is_empty());
    assert!(target.facts(&Scope::Author, None, None).unwrap().is_empty());
}

fn scene_with_chunk(store: &Store, scene_id: &str, chunk_id: &str) {
    let scene = Scene {
        id: SceneId::from_string(scene_id),
        position: pos(1),
        title: "Arrival".to_string(),
        text: "The lamp was lit.".to_string(),
        status: SceneStatus::Written,
    };
    store.upsert_scene(&scene).unwrap();
    store
        .insert_chunk(&Chunk {
            id: ChunkId::from_string(chunk_id),
            scene: scene.id,
            position: pos(1),
            text: "The lamp was lit.".to_string(),
            entities: vec![],
            embedding: None,
        })
        .unwrap();
}

fn marker_record(id: &str, chunk: &str, note: &str, note_visibility: NoteVisibility) -> Marker {
    Marker {
        id: MarkerId::from_string(id),
        span: Span {
            chunk: ChunkId::from_string(chunk),
            byte_start: 0,
            byte_end: 4,
        },
        position: pos(1),
        kind: MarkerKind::Foreshadow,
        thread: None,
        fact: None,
        note: note.to_string(),
        note_visibility,
    }
}

fn phase_record(id: &str, entity: &str, from: u32, until: Option<u32>) -> VoicePhase {
    VoicePhase {
        id: PhaseId::from_string(id),
        entity: EntityId::from_string(entity),
        label: format!("phase {id}"),
        from: pos(from),
        until: until.map(pos),
        card: serde_json::json!({"name": "Mira"})
            .as_object()
            .unwrap()
            .clone(),
        examples_from_prose: false,
    }
}

fn plan_span(id: &str, parent: Option<&str>, label: &str, from: u32, until: u32) -> PlanNode {
    PlanNode {
        id: NodeId::from_string(id),
        parent: parent.map(NodeId::from_string),
        order: 1,
        label: label.to_string(),
        span: (pos(from), Some(pos(until))),
        summary: format!("PRIVATE-{id}"),
        synopsis: None,
        synopsis_provenance: None,
        threads: vec![],
        facts_to_establish: vec![],
        facts_to_plant: vec![],
        status: NodeStatus::Planned,
    }
}

#[test]
fn export_refuses_to_clobber_a_different_existing_file() {
    let dir = tempfile::tempdir().unwrap();
    let store = writer_store("a");
    let out = dir.path().join("bundle.json");
    std::fs::write(&out, b"local bytes").unwrap();

    for dry_run in [false, true] {
        let error = export_studio_bundle(&store, &out, "writer-a", dry_run)
            .unwrap_err()
            .to_string();
        assert!(error.contains("refusing to overwrite"), "{error}");
        assert_eq!(std::fs::read(&out).unwrap(), b"local bytes");
    }
}

#[test]
fn take_incoming_preserves_nonempty_author_marker_note() {
    let dir = tempfile::tempdir().unwrap();
    let source = Store::open_memory().unwrap();
    source
        .upsert_entity(&entity("ent_shared", "Mira", ""))
        .unwrap();
    scene_with_chunk(&source, "scene_source", "chunk_shared");
    source
        .insert_marker(&marker_record(
            "marker_shared",
            "chunk_shared",
            "shared translator note",
            NoteVisibility::Translator,
        ))
        .unwrap();
    let path = dir.path().join("bundle.json");
    export_studio_bundle(&source, &path, "writer-a", false).unwrap();

    let target = Store::open_memory().unwrap();
    scene_with_chunk(&target, "scene_target", "chunk_shared");
    target
        .insert_marker(&marker_record(
            "marker_shared",
            "chunk_shared",
            "PRIVATE-AUTHOR-MARKER-NOTE",
            NoteVisibility::Author,
        ))
        .unwrap();

    let report = import_studio_bundle(&target, &path, ConflictPolicy::TakeIncoming, false).unwrap();
    let marker = target
        .marker(&MarkerId::from_string("marker_shared"))
        .unwrap()
        .unwrap();
    assert_eq!(marker.note, "PRIVATE-AUTHOR-MARKER-NOTE");
    assert_eq!(marker.note_visibility, NoteVisibility::Author);
    assert!(report
        .conflicts
        .iter()
        .any(|conflict| conflict.id == "marker_shared"
            && conflict.resolution == "local_author_note_kept"));

    let conflicts = target
        .proposals(None, Some(byron_formats::STUDIO_CONFLICT_KIND))
        .unwrap();
    assert_eq!(conflicts.len(), 1);
    let payload = &conflicts[0].2;
    assert_eq!(payload["kind"], "marker");
    assert_eq!(payload["id"], "marker_shared");
    assert_eq!(payload["incoming"]["note"], "shared translator note");
    assert!(
        !payload.to_string().contains("PRIVATE-AUTHOR-MARKER-NOTE"),
        "the private note must not be copied into the review lane"
    );
}

#[test]
fn take_incoming_marker_with_missing_chunk_keeps_local_marker() {
    let dir = tempfile::tempdir().unwrap();
    let source = Store::open_memory().unwrap();
    source
        .upsert_entity(&entity("ent_shared", "Mira", ""))
        .unwrap();
    scene_with_chunk(&source, "scene_source", "chunk_source");
    source
        .insert_marker(&marker_record(
            "marker_shared",
            "chunk_source",
            "incoming note",
            NoteVisibility::Translator,
        ))
        .unwrap();
    let path = dir.path().join("bundle.json");
    export_studio_bundle(&source, &path, "writer-a", false).unwrap();

    let target = Store::open_memory().unwrap();
    scene_with_chunk(&target, "scene_target", "chunk_target");
    target
        .insert_marker(&marker_record(
            "marker_shared",
            "chunk_target",
            "local note",
            NoteVisibility::Reader,
        ))
        .unwrap();

    let report = import_studio_bundle(&target, &path, ConflictPolicy::TakeIncoming, false).unwrap();
    let marker = target
        .marker(&MarkerId::from_string("marker_shared"))
        .unwrap()
        .unwrap();
    assert_eq!(marker.span.chunk, ChunkId::from_string("chunk_target"));
    assert_eq!(marker.note, "local note");
    assert_eq!(report.skipped, 1);
    assert!(report.conflicts.iter().any(|conflict| {
        conflict.kind == "marker"
            && conflict.id == "marker_shared"
            && conflict.resolution == "skipped_missing_chunk"
    }));
}

#[test]
fn plan_span_conflict_skips_dependent_child_without_aborting_merge() {
    let dir = tempfile::tempdir().unwrap();
    let source = Store::open_memory().unwrap();
    source
        .upsert_entity(&entity("ent_shared", "Mira", ""))
        .unwrap();
    source
        .insert_node(&plan_span("node_parent", None, "Widened parent", 1, 5))
        .unwrap();
    source
        .insert_node(&plan_span(
            "node_child",
            Some("node_parent"),
            "Incoming child",
            3,
            4,
        ))
        .unwrap();
    source
        .insert_fact(&fact("fact_new", "ent_shared", "unrelated fact", ""))
        .unwrap();
    let path = dir.path().join("bundle.json");
    export_studio_bundle(&source, &path, "writer-a", false).unwrap();

    let target = Store::open_memory().unwrap();
    target
        .insert_node(&plan_span("node_parent", None, "Local parent", 1, 2))
        .unwrap();

    let report = import_studio_bundle(&target, &path, ConflictPolicy::FlagReview, false).unwrap();
    let parent = target
        .node(&NodeId::from_string("node_parent"))
        .unwrap()
        .unwrap();
    assert_eq!(parent.label, "Local parent");
    assert_eq!(parent.span, (pos(1), Some(pos(2))));
    assert!(target
        .node(&NodeId::from_string("node_child"))
        .unwrap()
        .is_none());
    assert!(target
        .fact(&FactId::from_string("fact_new"), &Scope::Author)
        .unwrap()
        .is_some());
    assert_eq!(report.skipped, 1);
    assert!(report.conflicts.iter().any(|conflict| {
        conflict.kind == "plan_node"
            && conflict.id == "node_child"
            && conflict.resolution == "skipped_parent_span"
    }));
}

#[test]
fn overlapping_voice_phase_is_skipped_without_aborting_merge() {
    let dir = tempfile::tempdir().unwrap();
    let source = Store::open_memory().unwrap();
    source
        .upsert_entity(&entity("ent_shared", "Mira", ""))
        .unwrap();
    source
        .upsert_phase(&phase_record("phase_incoming", "ent_shared", 2, Some(4)))
        .unwrap();
    source
        .insert_fact(&fact("fact_new", "ent_shared", "unrelated fact", ""))
        .unwrap();
    let path = dir.path().join("bundle.json");
    export_studio_bundle(&source, &path, "writer-a", false).unwrap();

    let target = Store::open_memory().unwrap();
    target
        .upsert_entity(&entity("ent_shared", "Mira", ""))
        .unwrap();
    target
        .upsert_phase(&phase_record("phase_local", "ent_shared", 1, Some(3)))
        .unwrap();

    let report = import_studio_bundle(&target, &path, ConflictPolicy::FlagReview, false).unwrap();
    let phases = target.phases(&Scope::Author, None).unwrap();
    assert_eq!(phases.len(), 1);
    assert_eq!(phases[0].id, PhaseId::from_string("phase_local"));
    assert!(target
        .fact(&FactId::from_string("fact_new"), &Scope::Author)
        .unwrap()
        .is_some());
    assert_eq!(report.skipped, 1);
    assert!(report.conflicts.iter().any(|conflict| {
        conflict.kind == "voice_phase"
            && conflict.id == "phase_incoming"
            && conflict.resolution == "skipped_overlap"
    }));
}
