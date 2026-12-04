//! The scope properties of `byron-core/tests/scope_properties.rs`, checked
//! again through the MCP tools (journey A-04).
//!
//! `byron-core` proves the properties on the store. These tests build the
//! same series (from the one generator both use,
//! `byron_core::testkit::scope_series`) in a project on disk, open sessions the way `byron mcp` does,
//! and assert the same things about what the tools return, so a tool that
//! forgot to pass its scope to the store would fail here.
//!
//! Not covered here, because no tool exposes them yet: retrieval packs, and
//! a Drafter session with planted facts. A Drafter session with nothing
//! planted is covered.

use byron_app::actions::AgentSession;
use byron_app::mcp;
use byron_core::testkit::scope_series;
use byron_core::{Position, Scope};
use byron_studio::StudioProject;
use proptest::prelude::*;
use serde_json::{json, Value};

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
            let (_entity, fact) =
                scope_series::reader_clock_case(project.store(), revealed, known_from, duration).unwrap();
            fact_id = fact.id;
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
            prop_assert!(!everything.contains(scope_series::PRIVATE), "an author-only note left the scope");
        }
    }
}

#[test]
fn a_500_chapter_series_is_filtered_by_every_read_tool() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("long.byron");
    {
        let project = StudioProject::create(&path, "Long", "original").unwrap();
        scope_series::long_series(project.store(), 500).unwrap();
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
            assert!(!everything.contains(scope_series::PRIVATE));
        }
    }
}

/// B-50: studio bundle actions are Author-only writes and expose the
/// registry's dry-run contract. A reader session is refused before any
/// bundle path is read.
#[test]
fn studio_bundle_actions_are_author_only_and_have_dry_runs() {
    use byron_app::actions;

    let names = [
        "studio_bundle_export",
        "studio_bundle_inspect",
        "studio_bundle_import",
    ];
    for name in names {
        let action = actions::find(name).unwrap_or_else(|| panic!("{name} is registered"));
        assert_eq!(action.journey, "B-50", "{name}");
        assert_eq!(
            action.writes,
            name != "studio_bundle_inspect",
            "{name} write flag"
        );
        assert_eq!(
            actions::input_schema(action)["properties"]["dry_run"]["type"],
            "boolean",
            "{name} supports dry_run"
        );
    }

    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("scope.byron");
    {
        let project = StudioProject::create(&path, "Scope", "original").unwrap();
        scope_series::reader_clock_case(project.store(), 1, 1, 1).unwrap();
    }
    let session = AgentSession::open(
        &path,
        Scope::Reader {
            upto: Position::end_of_chapter(1, 1),
        },
    )
    .unwrap();
    for name in names {
        let reply = mcp::handle(
            &session,
            &json!({"jsonrpc": "2.0", "id": 1, "method": "tools/call", "params": {"name": name, "arguments": {}}}),
        )
        .unwrap();
        assert_eq!(reply["result"]["isError"], json!(true), "{name}: {reply}");
        assert!(reply["result"]["structuredContent"]["error"]
            .as_str()
            .unwrap()
            .contains("Author session"));
    }
}
