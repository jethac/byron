//! The action registry and the MCP server over it (journeys A-03, A-04,
//! A-06). Everything here goes through `mcp::handle`, the function the
//! `byron mcp` server calls for each message, so what is tested is what an
//! agent gets.

use byron_app::actions::{self, AgentSession};
use byron_app::mcp;
use byron_studio::{
    Alias, AliasId, Confidence, Entity, EntityId, EntityKind, Fact, FactId, FactObject, Position,
    Provenance, Scope, StudioProject,
};
use serde_json::{json, Value};

const CHAPTERS: u32 = 12;
/// The chapter in which the reader learns the heroine's real name.
const NAME_REVEALED: u32 = 5;

/// A series where every chapter adds one scene, one fact and one alias, each
/// carrying its chapter number in its text, so anything from a later chapter
/// is recognisable in a response. The heroine's real name is revealed in
/// chapter 5; before that she has only a generic name.
fn series() -> (tempfile::TempDir, std::path::PathBuf) {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("series.byron");
    let project = StudioProject::create(&path, "The Series", "original").unwrap();
    let heroine = EntityId::from_string("ent_heroine");
    project
        .upsert_entity(Entity {
            id: heroine.clone(),
            kind: EntityKind::Character,
            canonical: "Truename Vance".into(),
            notes: "AUTHOR-ONLY entity note".into(),
        })
        .unwrap();
    project
        .store()
        .set_generic(&heroine, "the stranger")
        .unwrap();
    for chapter in 1..=CHAPTERS {
        let at = Position::new(1, chapter, 1);
        let name = if chapter == NAME_REVEALED {
            "Truename Vance".to_string()
        } else {
            format!("Alias-{chapter:02}")
        };
        project
            .upsert_alias(Alias {
                id: AliasId::from_string(format!("alias_{chapter:02}")),
                entity: heroine.clone(),
                name,
                known_from: at,
                known_until: None,
                register: None,
            })
            .unwrap();
        project
            .upsert_fact(Fact {
                id: FactId::from_string(format!("fact_{chapter:02}")),
                subject: heroine.clone(),
                predicate: "learned".into(),
                object: FactObject::Literal(format!("secret-{chapter:02}")),
                true_from: Position::new(1, 1, 1),
                true_until: None,
                revealed_at: at,
                known_by: vec![],
                provenance: Provenance::Author,
                confidence: Confidence::Asserted,
                note: format!("AUTHOR-ONLY citation {chapter:02}"),
                when: None,
            })
            .unwrap();
        let snapshot = project
            .create_scene(&format!("Scene {chapter:02}"), &at.to_string())
            .unwrap();
        let scene = snapshot
            .scenes
            .iter()
            .find(|s| s.position == at)
            .unwrap()
            .id
            .clone();
        project
            .save_scene(
                &scene,
                &format!("Prose of chapter marker-{chapter:02}.\n\nSecond paragraph."),
            )
            .unwrap();
    }
    (dir, path)
}

fn reader(path: &std::path::Path, chapter: u32) -> AgentSession {
    AgentSession::open(
        path,
        Scope::Reader {
            upto: Position::end_of_chapter(1, chapter),
        },
    )
    .unwrap()
}

fn author(path: &std::path::Path) -> AgentSession {
    AgentSession::open(path, Scope::Author).unwrap()
}

/// Call a tool the way an MCP client does. Returns the structured result
/// and whether it was an error result.
fn tool(session: &AgentSession, name: &str, arguments: Value) -> (Value, bool) {
    let reply = mcp::handle(
        session,
        &json!({"jsonrpc": "2.0", "id": 1, "method": "tools/call", "params": {"name": name, "arguments": arguments}}),
    )
    .expect("a request gets a reply");
    assert_eq!(reply["jsonrpc"], "2.0");
    let result = &reply["result"];
    (
        result["structuredContent"].clone(),
        result["isError"].as_bool().unwrap(),
    )
}

// ---- A-04: an agent inside a reader scope ----------------------------------

/// For every bound N, nothing any read tool returns comes from after N: no
/// later fact, alias, name or prose, and never an author-only note. This is
/// the sweep the scope property tests make on the store, made through the
/// MCP tools.
#[test]
fn no_tool_returns_canon_or_prose_past_the_sessions_scope() {
    let (_dir, path) = series();
    for n in 1..=CHAPTERS {
        let session = reader(&path, n);
        let mut seen = String::new();
        for (name, arguments) in [
            ("project_status", json!({})),
            ("canon_at", json!({})),
            ("canon_at", json!({"about": "ent_heroine"})),
            ("prose_read", json!({})),
            ("prose_read", json!({"from": "1.1.1"})),
        ] {
            let (value, is_error) = tool(&session, name, arguments);
            assert!(!is_error, "{name} failed at N={n}: {value}");
            seen.push_str(&value.to_string());
        }
        for later in (n + 1)..=CHAPTERS {
            for needle in [
                format!("secret-{later:02}"),
                format!("Alias-{later:02}"),
                format!("marker-{later:02}"),
                format!("fact_{later:02}"),
                format!("1.{later}.1"),
            ] {
                assert!(!seen.contains(&needle), "N={n}: `{needle}` leaked");
            }
        }
        assert!(
            !seen.contains("AUTHOR-ONLY"),
            "N={n}: an author-only note leaked"
        );
        assert_eq!(
            seen.contains("Truename"),
            n >= NAME_REVEALED,
            "N={n}: the real name is shown exactly from the chapter that reveals it"
        );
        // What is in scope is there.
        assert!(
            seen.contains(&format!("secret-{n:02}")) && seen.contains(&format!("marker-{n:02}"))
        );
        if n < NAME_REVEALED {
            assert!(seen.contains("the stranger"), "N={n}: no generic name");
        }
    }
}

/// A session can look earlier than its bound and never later, and it cannot
/// change the project. Each refusal says what to do next.
#[test]
fn a_reader_session_can_narrow_but_not_widen_or_write() {
    let (_dir, path) = series();
    let session = reader(&path, 6);

    let (earlier, is_error) = tool(&session, "canon_at", json!({"upto": "1.2.1"}));
    assert!(!is_error);
    assert_eq!(earlier["facts"].as_array().unwrap().len(), 2);
    assert_eq!(earlier["as_of"], "1.2.1");

    let (refused, is_error) = tool(&session, "canon_at", json!({"upto": "1.9.1"}));
    assert!(is_error);
    assert!(refused["error"]
        .as_str()
        .unwrap()
        .contains("past this session's bound"));
    assert!(refused["next"].as_str().unwrap().contains("at or before"));

    for (name, arguments) in [
        (
            "canon_record_fact",
            json!({"subject": "ent_heroine", "predicate": "p", "object": "o", "true_from": "1.1.1"}),
        ),
        (
            "canon_record_fact",
            json!({"subject": "ent_heroine", "predicate": "p", "object": "o", "true_from": "1.1.1", "dry_run": true}),
        ),
        (
            "kit_export",
            json!({"through_chapter": 12, "dry_run": true}),
        ),
    ] {
        let (refused, is_error) = tool(&session, name, arguments);
        assert!(is_error, "{name} ran in a reader session");
        assert!(refused["error"]
            .as_str()
            .unwrap()
            .contains("needs an Author session"));
        assert!(refused["next"].as_str().unwrap().contains("scope `author`"));
    }
    let facts = author(&path);
    let (all, _) = tool(&facts, "canon_at", json!({}));
    assert_eq!(
        all["facts"].as_array().unwrap().len(),
        CHAPTERS as usize,
        "nothing was written"
    );
}

// ---- A-06: preview before an agent changes anything ------------------------

/// Every write tool takes `dry_run`, a dry run changes nothing, and running
/// a write twice is the same as running it once.
#[test]
fn writes_have_a_dry_run_and_are_idempotent() {
    let (dir, path) = series();
    let session = author(&path);
    for action in actions::registry().iter().filter(|a| a.writes) {
        let schema = actions::input_schema(action);
        assert_eq!(
            schema["properties"]["dry_run"]["type"], "boolean",
            "{} has no dry run",
            action.name
        );
    }
    let count = |session: &AgentSession| {
        tool(session, "canon_at", json!({})).0["facts"]
            .as_array()
            .unwrap()
            .len()
    };
    let before = count(&session);

    let fact = json!({"subject": "ent_heroine", "predicate": "rank", "object": "captain", "true_from": "1.3.1", "note": "ch. 3"});
    let mut dry = fact.clone();
    dry["dry_run"] = json!(true);
    let (preview, is_error) = tool(&session, "canon_record_fact", dry);
    assert!(!is_error, "{preview}");
    assert_eq!(
        (
            preview["dry_run"].clone(),
            preview["changed"].clone(),
            preview["created"].clone()
        ),
        (json!(true), json!(true), json!(true))
    );
    assert_eq!(count(&session), before, "a dry run wrote a fact");

    let (first, _) = tool(&session, "canon_record_fact", fact.clone());
    assert_eq!(
        (first["changed"].clone(), first["created"].clone()),
        (json!(true), json!(true))
    );
    assert_eq!(
        first["fact"]["id"], preview["fact"]["id"],
        "the dry run named the fact it would write"
    );
    let (second, _) = tool(&session, "canon_record_fact", fact.clone());
    assert_eq!(
        (second["changed"].clone(), second["created"].clone()),
        (json!(false), json!(false))
    );
    assert_eq!(
        count(&session),
        before + 1,
        "the same statement twice is one fact"
    );

    // Correcting it by id changes it once.
    let mut corrected = fact.clone();
    corrected["id"] = first["fact"]["id"].clone();
    corrected["object"] = json!("commander");
    let (changed, _) = tool(&session, "canon_record_fact", corrected.clone());
    assert_eq!(
        (changed["changed"].clone(), changed["created"].clone()),
        (json!(true), json!(false))
    );
    let (again, _) = tool(&session, "canon_record_fact", corrected);
    assert_eq!(again["changed"], json!(false));
    assert_eq!(count(&session), before + 1);

    // A missing argument or an unknown entity says what to send.
    let (refused, is_error) = tool(
        &session,
        "canon_record_fact",
        json!({"subject": "ent_heroine", "predicate": "rank"}),
    );
    assert!(is_error);
    assert!(
        refused["next"].as_str().unwrap().contains("`object`"),
        "{refused}"
    );
    let (refused, _) = tool(
        &session,
        "canon_record_fact",
        json!({"subject": "nobody", "predicate": "p", "object": "o", "true_from": "1.1.1"}),
    );
    assert!(refused["next"].as_str().unwrap().contains("canon_at"));

    // Kit export: the dry run writes nothing; the same export twice is fine;
    // a folder holding something else is never overwritten.
    let out = dir.path().join("kit");
    let args = json!({"through_chapter": 4, "out": out.to_str().unwrap()});
    let mut dry = args.clone();
    dry["dry_run"] = json!(true);
    let (preview, is_error) = tool(&session, "kit_export", dry);
    assert!(!is_error, "{preview}");
    assert_eq!(preview["would_export"]["chunks"], 4);
    assert_eq!(preview["would_export"]["total_chunks"], CHAPTERS);
    assert!(!out.exists(), "a dry run wrote a kit");
    let (first, is_error) = tool(&session, "kit_export", args.clone());
    assert!(!is_error, "{first}");
    assert_eq!(first["changed"], json!(true));
    assert!(out.join("kit.json").is_file());
    let (second, is_error) = tool(&session, "kit_export", args.clone());
    assert!(!is_error, "{second}");
    assert_eq!(second["changed"], json!(false));
    let (other, is_error) = tool(
        &session,
        "kit_export",
        json!({"through_chapter": 9, "out": out.to_str().unwrap()}),
    );
    assert!(is_error);
    assert!(other["next"]
        .as_str()
        .unwrap()
        .contains("does not exist yet"));
    // The exported kit holds what the reader tools showed, and no more.
    let kit = byron_formats::read_kit(&out).unwrap();
    // Four chapters of facts, plus the rank recorded above at 1.3.1.
    assert_eq!(kit.facts.len(), 5);
    assert!(kit.facts.iter().all(|f| f.note.is_empty()));
    let (no_bound, _) = tool(&session, "kit_export", json!({"dry_run": true}));
    assert!(no_bound["next"]
        .as_str()
        .unwrap()
        .contains("through_chapter"));
}

// ---- A-03: one registry, and nothing but JSON-RPC --------------------------

/// The server lists exactly the registry, answers one line per request,
/// stays silent on notifications, and writes nothing that is not a JSON-RPC
/// message, even for input it cannot parse.
#[test]
fn the_server_speaks_only_json_rpc_and_lists_the_registry() {
    let (_dir, path) = series();
    let session = reader(&path, 3);
    let input = [
        r#"{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2025-06-18","capabilities":{},"clientInfo":{"name":"test","version":"0"}}}"#,
        r#"{"jsonrpc":"2.0","method":"notifications/initialized"}"#,
        "",
        r#"{"jsonrpc":"2.0","id":2,"method":"tools/list"}"#,
        "this is not json",
        r#"{"jsonrpc":"2.0","id":3,"method":"resources/list"}"#,
        r#"{"jsonrpc":"2.0","id":4,"method":"tools/call","params":{"name":"no_such_tool","arguments":{}}}"#,
        r#"{"jsonrpc":"2.0","id":5,"method":"tools/call","params":{"name":"canon_at","arguments":{"chapter":3}}}"#,
        r#"{"jsonrpc":"2.0","id":6,"method":"ping"}"#,
    ]
    .join("\n");
    let mut output = Vec::new();
    mcp::serve(&session, input.as_bytes(), &mut output).unwrap();
    let text = String::from_utf8(output).unwrap();
    let replies: Vec<Value> = text
        .lines()
        .map(|line| serde_json::from_str(line).expect("every output line is JSON"))
        .collect();
    assert_eq!(
        replies.len(),
        7,
        "one reply per request, none for the notification or the blank line"
    );
    assert!(replies.iter().all(|r| r["jsonrpc"] == "2.0"));

    let init = &replies[0]["result"];
    assert_eq!(init["protocolVersion"], "2025-06-18");
    assert_eq!(init["serverInfo"]["name"], "byron");
    assert!(init["instructions"]
        .as_str()
        .unwrap()
        .contains("only up to 1.3."));

    let listed: Vec<&str> = replies[1]["result"]["tools"]
        .as_array()
        .unwrap()
        .iter()
        .map(|t| t["name"].as_str().unwrap())
        .collect();
    let registered: Vec<&str> = actions::registry().iter().map(|a| a.name).collect();
    assert_eq!(listed, registered);
    for tool in replies[1]["result"]["tools"].as_array().unwrap() {
        let action = actions::find(tool["name"].as_str().unwrap()).unwrap();
        assert_eq!(tool["annotations"]["readOnlyHint"], json!(!action.writes));
        assert!(tool["description"]
            .as_str()
            .unwrap()
            .contains(action.journey));
        assert_eq!(tool["inputSchema"]["additionalProperties"], json!(false));
    }

    assert_eq!(replies[2]["error"]["code"], -32700);
    assert_eq!(replies[3]["error"]["code"], -32601);
    // A wrong tool name or argument is a result the agent can act on.
    assert_eq!(replies[4]["result"]["isError"], json!(true));
    assert!(replies[4]["result"]["structuredContent"]["next"]
        .as_str()
        .unwrap()
        .contains("canon_at"));
    assert_eq!(replies[5]["result"]["isError"], json!(true));
    assert!(replies[5]["result"]["structuredContent"]["next"]
        .as_str()
        .unwrap()
        .contains("upto"));
    assert_eq!(replies[6]["result"], json!({}));
}
