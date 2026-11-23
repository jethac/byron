//! The scope properties of `byron-core/tests/scope_properties.rs`, checked
//! again through the MCP tools (journey A-04).
//!
//! `byron-core` proves the properties on the store. These tests build the
//! same series in a project on disk, open sessions the way `byron mcp` does,
//! and assert the same things about what the tools return, so a tool that
//! forgot to pass its scope to the store would fail here.
//!
//! Not covered here, because no tool exposes them yet: retrieval packs, and
//! a Drafter session with planted facts. A Drafter session with nothing
//! planted is covered.

use byron_app::actions::AgentSession;
use byron_app::mcp;
use byron_core::{
    chunker, Alias, AliasId, Confidence, Entity, EntityId, EntityKind, Fact, FactId, FactObject,
    Position, Provenance, Scene, SceneId, SceneStatus, Scope, Store,
};
use byron_studio::StudioProject;
use proptest::prelude::*;
use serde_json::{json, Value};

fn add_fact(store: &Store, entity: &EntityId, chapter: u32) -> Fact {
    let f = Fact {
        id: FactId::new(),
        subject: entity.clone(),
        predicate: "event".into(),
        object: FactObject::Literal(format!("Flight {chapter}")),
        true_from: Position::new(1, 1, 1),
        true_until: None,
        revealed_at: Position::new(1, chapter, 1),
        known_by: vec![],
        provenance: Provenance::Author,
        confidence: Confidence::Asserted,
        note: "PRIVATE_NOTE on the fact".into(),
        when: None,
    };
    store.insert_fact(&f).unwrap();
    f
}

fn pilot(store: &Store) -> Entity {
    let entity = Entity {
        id: EntityId::new(),
        kind: EntityKind::Character,
        canonical: "Pilot".into(),
        notes: "PRIVATE_NOTE".into(),
    };
    store.upsert_entity(&entity).unwrap();
    entity
}

/// The three bounded scopes a session can be opened with.
fn bounded_scopes(upto: u32) -> [Scope; 3] {
    let upto = Position::end_of_chapter(1, upto);
    [
        Scope::Reader { upto },
        Scope::Translator {
            upto,
            redact: Default::default(),
        },
        Scope::Drafter {
            upto,
            plant: vec![],
        },
    ]
}

/// Call a tool as an MCP client does and return its structured result.
fn tool(session: &AgentSession, name: &str) -> Value {
    let reply = mcp::handle(
        session,
        &json!({"jsonrpc": "2.0", "id": 1, "method": "tools/call", "params": {"name": name, "arguments": {}}}),
    )
    .unwrap();
    assert_eq!(reply["result"]["isError"], json!(false), "{name}: {reply}");
    reply["result"]["structuredContent"].clone()
}

proptest! {
    // Each case creates a project on disk, so fewer cases than the store test.
    #![proptest_config(ProptestConfig::with_cases(24))]
    #[test]
    fn arbitrary_reveal_and_alias_windows_respect_the_reader_clock_through_the_tools(
        revealed in 1u32..1000, upto in 1u32..1000, known_from in 1u32..1000, duration in 1u32..1000
    ) {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("p.byron");
        let fact_id;
        {
            let project = StudioProject::create(&path, "Props", "original").unwrap();
            let s = project.store();
            let entity = pilot(s);
            fact_id = add_fact(s, &entity.id, revealed).id;
            s.upsert_alias(&Alias {
                id: AliasId::new(),
                entity: entity.id.clone(),
                name: "Callsign".into(),
                known_from: Position::new(1, known_from, 1),
                known_until: Some(Position::new(1, known_from + duration, 1)),
                register: None,
            })
            .unwrap();
            s.capture_note("PRIVATE_NOTE").unwrap();
        }
        for scope in bounded_scopes(upto) {
            let session = AgentSession::open(&path, scope).unwrap();
            let canon = tool(&session, "canon_at");
            let facts = canon["facts"].as_array().unwrap();
            prop_assert_eq!(
                facts.iter().any(|f| f["id"] == fact_id.as_str()),
                revealed <= upto
            );
            prop_assert_eq!(
                canon["aliases"].as_array().unwrap().len(),
                usize::from(known_from <= upto && upto < known_from + duration)
            );
            let everything = format!(
                "{canon}{}{}",
                tool(&session, "prose_read"),
                tool(&session, "project_status")
            );
            prop_assert!(!everything.contains("PRIVATE_NOTE"), "an author-only note left the scope");
        }
    }
}

#[test]
fn a_500_chapter_series_is_filtered_by_every_read_tool() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("long.byron");
    {
        let project = StudioProject::create(&path, "Long", "original").unwrap();
        let s = project.store();
        let e = pilot(s);
        s.capture_note("PRIVATE_NOTEBOOK_500").unwrap();
        s.atomic(|store| {
            for chapter in 1..=500 {
                add_fact(store, &e.id, chapter);
                let scene = Scene {
                    id: SceneId::new(),
                    position: Position::new(1, chapter, 1),
                    title: format!("Chapter {chapter}"),
                    text: format!("Flight {chapter}: the pilot returns."),
                    status: SceneStatus::Written,
                };
                store.upsert_scene(&scene)?;
                let chunks = chunker::rechunk_scene(store, &scene)?;
                chunker::tag_chunk_entity(store, &chunks[0], &e.id)?;
            }
            Ok(())
        })
        .unwrap();
    }
    for chapter in [1u32, 2, 40, 250, 499, 500] {
        for scope in bounded_scopes(chapter) {
            let session = AgentSession::open(&path, scope).unwrap();
            let canon = tool(&session, "canon_at");
            let facts = canon["facts"].as_array().unwrap();
            assert_eq!(facts.len(), chapter as usize);
            assert!(facts.iter().all(|f| {
                Position::parse(f["revealed_at"].as_str().unwrap())
                    .unwrap()
                    .chapter
                    <= chapter
            }));
            let prose = tool(&session, "prose_read");
            let chunks = prose["chunks"].as_array().unwrap();
            assert_eq!(chunks.len(), chapter as usize);
            assert!(chunks.iter().all(|c| {
                Position::parse(c["position"].as_str().unwrap())
                    .unwrap()
                    .chapter
                    <= chapter
            }));
            let status = tool(&session, "project_status");
            assert_eq!(status["visible"]["facts"], chapter);
            assert_eq!(status["visible"]["chunks"], chapter);
            let everything = format!("{canon}{prose}{status}");
            assert!(!everything.contains("PRIVATE_NOTE"));
        }
    }
}
