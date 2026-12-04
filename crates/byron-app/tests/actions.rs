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
        project
            .upsert_plan(byron_studio::PlanNode {
                id: byron_studio::NodeId::from_string(format!("node_{chapter:02}")),
                parent: None,
                order: chapter,
                label: format!("Plan of chapter {chapter:02}"),
                span: (at, Some(Position::new(1, chapter + 1, 0))),
                summary: format!("AUTHOR-ONLY plan summary {chapter:02}"),
                synopsis: Some(format!("synopsis-{chapter:02}")),
                synopsis_provenance: None,
                threads: vec![],
                facts_to_establish: vec![FactId::from_string(format!("fact_{chapter:02}"))],
                facts_to_plant: vec![],
                status: byron_studio::NodeStatus::Planned,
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
            (
                "canon_true_at",
                json!({"entity": "ent_heroine", "at": "1.1.1"}),
            ),
            (
                "canon_true_at",
                json!({"entity": "Alias-01", "at": "1.1.1"}),
            ),
            ("marker_list", json!({})),
            ("marker_waiting_all", json!({})),
            ("thread_list", json!({})),
            ("note_list", json!({})),
            ("plan_list", json!({})),
            ("voice_phase_list", json!({})),
            ("story_lines", json!({})),
            ("plan_context", json!({"at": "1.1.1"})),
            ("plan_context", json!({"at": format!("1.{n}.1")})),
            ("plan_templates", json!({})),
            ("series_overview", json!({})),
            ("queue_list", json!({})),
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
                format!("synopsis-{later:02}"),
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
            seen.contains(&format!("secret-{n:02}"))
                && seen.contains(&format!("marker-{n:02}"))
                && seen.contains(&format!("synopsis-{n:02}"))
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
        // The check's findings name what is given away too early, and the
        // leak test exports everything: both are the author's.
        ("continuity_check", json!({})),
        ("check", json!({})),
        ("kit_leak_test", json!({})),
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

// ---- A-02 / A-05: the author's journeys, end to end through the tools ------

fn author_tool(session: &AgentSession, name: &str, arguments: Value) -> Value {
    let (value, is_error) = tool(session, name, arguments);
    assert!(!is_error, "{name} failed: {value}");
    value
}

/// Start a project, write, checkpoint, publish, send a kit, take notes back,
/// and move the project to another folder: every step through a tool, every
/// write with a dry run that changes nothing and a repeat that changes
/// nothing.
#[test]
fn an_agent_walks_the_authors_journeys_with_dry_runs_and_repeats() {
    use byron_formats::returns::{write_translator_notes, TranslatorNoteRow};
    let dir = tempfile::tempdir().unwrap();
    let at = |name: &str| dir.path().join(name).to_str().unwrap().to_string();
    let path = dir.path().join("book.byron");

    // B-01: before any project exists.
    let create = json!({"path": path.to_str().unwrap(), "title": "The Book", "kind": "original"});
    let dry = actions::call_without_project(
        "project_create",
        &json!({"path": path.to_str().unwrap(), "title": "The Book", "dry_run": true}),
    )
    .unwrap();
    assert_eq!(dry["changed"], json!(true));
    assert!(!path.exists(), "a dry run created the project");
    assert_eq!(
        actions::call_without_project("project_create", &create).unwrap()["changed"],
        json!(true)
    );
    assert_eq!(
        actions::call_without_project("init", &create).unwrap()["changed"],
        json!(false),
        "the old name still works, and twice is once"
    );
    let wrong = actions::call_without_project(
        "project_create",
        &json!({"path": path.to_str().unwrap(), "title": "Other"}),
    )
    .unwrap_err();
    assert!(wrong.next.contains("another folder"));
    assert!(actions::call_without_project("scene_add", &json!({}))
        .unwrap_err()
        .next
        .contains("project_create"));

    let session = author(&path);
    let all = |session: &AgentSession| {
        serde_json::to_string(&author_tool(session, "prose_read", json!({}))).unwrap()
    };

    // B-10: scenes.
    let add = json!({"title": "Arrival", "chapter": 1, "scene": 1});
    let mut dry = add.clone();
    dry["dry_run"] = json!(true);
    assert_eq!(
        author_tool(&session, "scene_add", dry)["changed"],
        json!(true)
    );
    assert_eq!(
        author_tool(&session, "project_status", json!({}))["visible"]["scenes"],
        0,
        "a dry run added a scene"
    );
    assert_eq!(
        author_tool(&session, "scene_add", add.clone())["changed"],
        json!(true)
    );
    assert_eq!(
        author_tool(&session, "scene_add", add)["changed"],
        json!(false)
    );
    let (taken, is_error) = tool(
        &session,
        "scene_add",
        json!({"title": "Other", "chapter": 1, "scene": 1}),
    );
    assert!(
        is_error
            && taken["next"]
                .as_str()
                .unwrap()
                .contains("next free scene number")
    );
    let (zero, is_error) = tool(
        &session,
        "scene_add",
        json!({"title": "Zero", "chapter": 0, "scene": 1}),
    );
    assert!(is_error && zero["next"].as_str().unwrap().contains("start at 1"));
    author_tool(
        &session,
        "scene_add",
        json!({"title": "Harbour", "chapter": 2, "scene": 1}),
    );

    let prose = "  She came in on the tide. 東京 🌊\n\nSecond paragraph.  ";
    let save = json!({"scene": "1.1.1", "text": prose});
    let mut dry = save.clone();
    dry["dry_run"] = json!(true);
    assert_eq!(
        author_tool(&session, "scene_save", dry)["changed"],
        json!(true)
    );
    assert!(!all(&session).contains("tide"), "a dry run saved the text");
    assert_eq!(
        author_tool(&session, "scene_save", save.clone())["changed"],
        json!(true)
    );
    assert_eq!(
        author_tool(&session, "scene_save", save)["changed"],
        json!(false)
    );
    author_tool(
        &session,
        "scene_save",
        json!({"scene": "1.2.1", "text": "The harbour was empty."}),
    );
    let scenes = StudioProject::open(&path)
        .unwrap()
        .snapshot()
        .unwrap()
        .scenes;
    assert_eq!(
        scenes.iter().find(|s| s.title == "Arrival").unwrap().text,
        prose,
        "stored exactly as given"
    );

    // B-40: checkpoints.
    assert_eq!(
        author_tool(&session, "checkpoint_list", json!({}))["checkpoints"],
        json!([])
    );
    assert_eq!(
        author_tool(&session, "checkpoint_pending", json!({}))["has_checkpoint"],
        json!(false)
    );
    let dry = author_tool(
        &session,
        "checkpoint_record",
        json!({"message": "first", "dry_run": true}),
    );
    assert_eq!(dry["changed"], json!(true));
    assert_eq!(
        author_tool(&session, "checkpoint_list", json!({}))["checkpoints"],
        json!([]),
        "a dry run recorded a checkpoint"
    );
    let first = author_tool(&session, "checkpoint_record", json!({"message": "first"}));
    assert_eq!(first["changed"], json!(true));
    let again = author_tool(
        &session,
        "checkpoint_record",
        json!({"message": "nothing new"}),
    );
    assert_eq!(
        (again["changed"].clone(), again["id"].clone()),
        (json!(false), first["id"].clone())
    );
    assert_eq!(
        author_tool(
            &session,
            "checkpoint_record",
            json!({"message": "x", "dry_run": true})
        )["changed"],
        json!(false)
    );
    author_tool(
        &session,
        "scene_save",
        json!({"scene": "1.2.1", "text": "The harbour was full."}),
    );
    let pending = author_tool(&session, "checkpoint_pending", json!({}));
    let patch = pending["patch"].as_str().unwrap();
    assert!(
        patch.contains("+The harbour was full.") && patch.contains("-The harbour was empty."),
        "{patch}"
    );
    author_tool(&session, "checkpoint_record", json!({"message": "second"}));
    let list = author_tool(&session, "checkpoint_list", json!({}));
    let messages: Vec<&str> = list["checkpoints"]
        .as_array()
        .unwrap()
        .iter()
        .map(|c| c["message"].as_str().unwrap())
        .collect();
    assert_eq!(messages, ["second", "first"]);

    // B-45: publishing.
    let html = at("html");
    assert_eq!(
        author_tool(
            &session,
            "publish",
            json!({"format": "html", "dry_run": true})
        )["scenes"],
        2
    );
    assert!(!std::path::Path::new(&html).exists());
    assert_eq!(
        author_tool(&session, "publish", json!({"format": "html", "out": html}))["changed"],
        json!(true)
    );
    assert_eq!(
        author_tool(&session, "publish", json!({"format": "html", "out": html}))["changed"],
        json!(false)
    );
    let (other, is_error) = tool(&session, "publish", json!({"format": "docx", "out": html}));
    assert!(
        is_error
            && other["next"]
                .as_str()
                .unwrap()
                .contains("does not exist yet")
    );
    assert!(
        std::fs::read_to_string(dir.path().join("html/manuscript.html"))
            .unwrap()
            .contains("The harbour was full.")
    );

    // B-42, B-43, B-44: a kit out, notes back, a second kit, the difference.
    let (kit1, kit2) = (at("kit-1"), at("kit-2"));
    author_tool(
        &session,
        "kit_export",
        json!({"through_chapter": 2, "out": kit1}),
    );
    let kit = byron_formats::read_kit(std::path::Path::new(&kit1)).unwrap();
    let chunk = kit.chunks().last().unwrap();
    let returns = dir.path().join("returns.jsonl");
    write_translator_notes(
        &returns,
        &[TranslatorNoteRow::for_chunk(
            "hc-1",
            &chunk.id,
            "Full of what?",
        )],
    )
    .unwrap();
    let import = json!({"path": returns.to_str().unwrap()});
    let dry = author_tool(
        &session,
        "returns_import",
        json!({"path": returns.to_str().unwrap(), "dry_run": true}),
    );
    assert_eq!(
        (dry["changed"].clone(), dry["imported"].clone()),
        (json!(true), json!(1))
    );
    assert_eq!(
        author_tool(&session, "returns_list", json!({}))["notes"],
        json!([]),
        "a dry run imported the notes"
    );
    assert_eq!(
        author_tool(&session, "returns_import", import.clone())["imported"],
        1
    );
    let repeat = author_tool(&session, "returns_import", import);
    assert_eq!(
        (repeat["changed"].clone(), repeat["duplicates"].clone()),
        (json!(false), json!(1))
    );
    let notes = author_tool(&session, "returns_list", json!({}));
    let note = &notes["notes"][0];
    assert_eq!(
        (
            note["note"].clone(),
            note["target_status"].clone(),
            note["decision"].clone()
        ),
        (json!("Full of what?"), json!("verified"), Value::Null)
    );
    let decide = json!({"id": note["id"], "decision": "resolve"});
    let mut dry = decide.clone();
    dry["dry_run"] = json!(true);
    assert_eq!(
        author_tool(&session, "returns_decide", dry)["changed"],
        json!(true)
    );
    assert_eq!(
        author_tool(&session, "returns_list", json!({}))["notes"][0]["decision"],
        Value::Null
    );
    assert_eq!(
        author_tool(&session, "returns_decide", decide.clone())["changed"],
        json!(true)
    );
    assert_eq!(
        author_tool(&session, "returns_decide", decide)["changed"],
        json!(false)
    );
    let (flip, is_error) = tool(
        &session,
        "returns_decide",
        json!({"id": note["id"], "decision": "reject"}),
    );
    assert!(is_error && flip["error"].as_str().unwrap().contains("already resolved"));

    author_tool(
        &session,
        "scene_save",
        json!({"scene": "1.2.1", "text": "The harbour was full of grey ships."}),
    );
    author_tool(
        &session,
        "kit_export",
        json!({"through_chapter": 2, "out": kit2}),
    );
    let same = author_tool(&session, "kit_diff", json!({"old": kit1, "new": kit1}));
    assert_eq!(same["identical"], json!(true));
    let diff = author_tool(&session, "kit_diff", json!({"old": kit1, "new": kit2}));
    assert_eq!(
        diff["changes"],
        json!([{"change": "~", "table": "prose", "id": "prose/book-01/ch-000002/scene-0001.md"}])
    );
    let affected = diff["affected_chunks"].as_array().unwrap();
    assert!(
        affected
            .iter()
            .any(|c| c["chunk"] == chunk.id.as_str() && c["in_new_kit"] == json!(false)),
        "the old chunk is reported as gone"
    );
    assert_eq!(
        author_tool(&session, "returns_list", json!({}))["notes"][0]["target_status"],
        "missing",
        "the passage the note points at was rewritten"
    );
    let (not_a_kit, is_error) = tool(&session, "kit_diff", json!({"old": kit1, "new": html}));
    assert!(is_error && not_a_kit["next"].as_str().unwrap().contains("kit_export"));

    // B-04: Markdown chapters, in a second project.
    let chapters = dir.path().join("chapters");
    std::fs::create_dir_all(&chapters).unwrap();
    std::fs::write(
        chapters.join("01.md"),
        "# One\n\nFirst.\n\n# Two\n\nSecond. 港\n",
    )
    .unwrap();
    let md_path = dir.path().join("md.byron");
    actions::call_without_project(
        "project_create",
        &json!({"path": md_path.to_str().unwrap(), "title": "From Markdown"}),
    )
    .unwrap();
    let md = author(&md_path);
    let import = json!({"path": chapters.to_str().unwrap()});
    let dry = author_tool(
        &md,
        "manuscript_import",
        json!({"path": chapters.to_str().unwrap(), "dry_run": true}),
    );
    assert_eq!(
        (dry["changed"].clone(), dry["imported"]["scenes"].clone()),
        (json!(true), json!(2))
    );
    assert_eq!(
        author_tool(&md, "project_status", json!({}))["visible"]["scenes"],
        0,
        "a dry run imported"
    );
    assert_eq!(
        author_tool(&md, "manuscript_import", import.clone())["changed"],
        json!(true)
    );
    let repeat = author_tool(&md, "import", import);
    assert_eq!(
        repeat["changed"],
        json!(false),
        "the same folder twice does not double the manuscript: {repeat}"
    );
    assert_eq!(
        author_tool(&md, "project_status", json!({}))["visible"]["scenes"],
        2
    );

    // B-46: the whole project to another folder, through an Author archive.
    let archive = at("archive");
    byron_formats::export_series(
        StudioProject::open(&path).unwrap().store(),
        &Scope::Author,
        std::path::Path::new(&archive),
    )
    .unwrap();
    let moved_path = dir.path().join("moved.byron");
    actions::call_without_project(
        "project_create",
        &json!({"path": moved_path.to_str().unwrap(), "title": "Moved"}),
    )
    .unwrap();
    let moved = author(&moved_path);
    let dry = author_tool(
        &moved,
        "archive_import",
        json!({"path": archive, "dry_run": true}),
    );
    assert_eq!(
        (dry["changed"].clone(), dry["imported"]["scenes"].clone()),
        (json!(true), json!(2))
    );
    assert_eq!(
        author_tool(&moved, "project_status", json!({}))["visible"]["scenes"],
        0
    );
    assert_eq!(
        author_tool(&moved, "archive_import", json!({"path": archive}))["changed"],
        json!(true)
    );
    assert_eq!(
        author_tool(&moved, "archive_import", json!({"path": archive}))["changed"],
        json!(false)
    );
    assert!(all(&moved).contains("東京 🌊"));
    let (scoped, is_error) = tool(&moved, "archive_import", json!({"path": kit1}));
    assert!(
        is_error
            && scoped["error"]
                .as_str()
                .unwrap()
                .contains("Cannot merge a scoped kit")
    );

    // None of it from a reader session.
    let reader = reader(&path, 2);
    for name in actions::registry()
        .iter()
        .filter(|a| a.writes)
        .map(|a| a.name)
    {
        let (refused, is_error) = tool(&reader, name, json!({}));
        assert!(
            is_error
                && refused["error"]
                    .as_str()
                    .unwrap()
                    .contains("Author session"),
            "{name}: {refused}"
        );
    }
    for name in ["checkpoint_list", "checkpoint_pending", "returns_list"] {
        let (refused, is_error) = tool(&reader, name, json!({}));
        assert!(
            is_error
                && refused["error"]
                    .as_str()
                    .unwrap()
                    .contains("Author session"),
            "{name}: {refused}"
        );
    }
}

/// The fix-it writer's journeys through the tools (B-20, B-21, B-27, B-28,
/// B-41, B-46): canon with names, a fork that keeps its reference, the
/// divergence review, a checkpoint restored as a copy, and the archive.
#[test]
fn an_agent_walks_the_fix_it_journeys_with_dry_runs_and_repeats() {
    let dir = tempfile::tempdir().unwrap();
    let at = |name: &str| dir.path().join(name).to_str().unwrap().to_string();
    let source_path = dir.path().join("canon.byron");
    actions::call_without_project(
        "project_create",
        &json!({"path": source_path.to_str().unwrap(), "title": "The Source", "kind": "reference"}),
    )
    .unwrap();
    let source = author(&source_path);

    // B-20, B-21: an entity, a name the reader learns later, a cited fact.
    let entity = json!({"name": "Mira", "kind": "character"});
    let mut dry = entity.clone();
    dry["dry_run"] = json!(true);
    let preview = author_tool(&source, "canon_record_entity", dry);
    assert_eq!(
        (preview["changed"].clone(), preview["id"].clone()),
        (json!(true), Value::Null)
    );
    assert_eq!(
        author_tool(&source, "canon_at", json!({}))["entities"],
        json!([]),
        "a dry run added an entity"
    );
    let created = author_tool(&source, "canon_record_entity", entity.clone());
    let mira = created["id"].as_str().unwrap().to_string();
    // A name alone does not identify an entity: stories have namesakes.
    // The same call again is refused and told the id of the one there is.
    let (taken, is_error) = tool(&source, "canon_record_entity", entity.clone());
    assert!(is_error, "{taken}");
    assert_eq!(
        taken["error"],
        "An entity named Mira (character) already exists."
    );
    let next = taken["next"].as_str().unwrap();
    assert!(
        next.contains("allow_same_name: true") && next.contains(&mira),
        "{next}"
    );
    // A request key makes a retry safe: sent twice, it creates one.
    let keyed = json!({"name": "Mira", "allow_same_name": true, "request_key": "second-mira"});
    let mut dry = keyed.clone();
    dry["dry_run"] = json!(true);
    assert_eq!(
        author_tool(&source, "canon_record_entity", dry)["changed"],
        json!(true)
    );
    let second = author_tool(&source, "canon_record_entity", keyed.clone());
    assert_eq!(second["created"], json!(true));
    assert_ne!(second["id"], json!(mira));
    let retried = author_tool(&source, "canon_record_entity", keyed);
    assert_eq!(
        (retried["changed"].clone(), retried["id"].clone()),
        (json!(false), second["id"].clone())
    );
    // With two of the name, the name no longer says which.
    let (which, is_error) = tool(
        &source,
        "canon_record_fact",
        json!({"subject": "Mira", "predicate": "p", "object": "o", "true_from": "1.1.1"}),
    );
    assert!(is_error, "{which}");
    let (missing, is_error) = tool(
        &source,
        "canon_record_entity",
        json!({"id": "no-such-entity", "name": "Ghost"}),
    );
    assert!(is_error && missing["next"].as_str().unwrap().contains("canon_at"));
    // Rename the namesake so the rest of this test has one Mira.
    author_tool(
        &source,
        "canon_record_entity",
        json!({"id": second["id"], "name": "Mira the Elder"}),
    );
    let renamed = author_tool(
        &source,
        "canon_record_entity",
        json!({"id": mira, "name": "Mira Kanzaki"}),
    );
    assert_eq!(
        (renamed["changed"].clone(), renamed["created"].clone()),
        (json!(true), json!(false))
    );
    let (bad_kind, is_error) = tool(
        &source,
        "canon_record_entity",
        json!({"name": "X", "kind": "dragon"}),
    );
    assert!(is_error && bad_kind["next"].as_str().unwrap().contains("character"));

    let alias =
        json!({"entity": mira, "name": "Mira", "known_from": "1.1.1", "register": "familiar"});
    assert_eq!(
        author_tool(&source, "canon_record_alias", alias.clone())["changed"],
        json!(true)
    );
    assert_eq!(
        author_tool(&source, "canon_record_alias", alias)["changed"],
        json!(false)
    );
    author_tool(
        &source,
        "canon_record_alias",
        json!({"entity": mira, "name": "Mira Kanzaki", "known_from": "1.5.1"}),
    );
    let (nobody, is_error) = tool(
        &source,
        "canon_record_alias",
        json!({"entity": "nobody", "name": "N", "known_from": "1.1.1"}),
    );
    assert!(
        is_error
            && nobody["next"]
                .as_str()
                .unwrap()
                .contains("canon_record_entity")
    );
    let fact = author_tool(
        &source,
        "canon_record_fact",
        json!({"subject": mira, "predicate": "rank", "object": "cadet", "true_from": "1.1.1", "note": "Book 1, p. 12", "source": "Book 1"}),
    );
    let rank = fact["fact"]["id"].as_str().unwrap().to_string();
    // The reader at chapter 2 knows her only as Mira.
    let early = author_tool(&reader(&source_path, 2), "canon_at", json!({}));
    assert_eq!(early["entities"][0]["name"], "[unrevealed character]");
    assert_eq!(early["aliases"].as_array().unwrap().len(), 1);
    assert!(!early.to_string().contains("Kanzaki") && !early.to_string().contains("p. 12"));
    let later = author_tool(&reader(&source_path, 5), "canon_at", json!({}));
    assert_eq!(later["entities"][0]["name"], "Mira Kanzaki");

    // B-28 needs a fork: a reference has nothing to compare with.
    let (no_reference, is_error) = tool(&source, "divergence_compare", json!({}));
    assert!(
        is_error
            && no_reference["next"]
                .as_str()
                .unwrap()
                .contains("project_fork")
    );

    // B-27: the fork.
    let fork_path = at("fix.byron");
    let fork = json!({"title": "The Fix", "out": fork_path});
    assert_eq!(
        author_tool(
            &source,
            "project_fork",
            json!({"title": "The Fix", "dry_run": true})
        )["kind"],
        "fix_it"
    );
    assert!(
        !std::path::Path::new(&fork_path).exists(),
        "a dry run forked"
    );
    let forked = author_tool(&source, "project_fork", fork.clone());
    assert_eq!(
        (forked["changed"].clone(), forked["kind"].clone()),
        (json!(true), json!("fix_it"))
    );
    assert_eq!(
        author_tool(&source, "project_fork", fork)["changed"],
        json!(false)
    );
    let (other, is_error) = tool(
        &source,
        "project_fork",
        json!({"title": "Another", "out": fork_path}),
    );
    assert!(
        is_error
            && other["next"]
                .as_str()
                .unwrap()
                .contains("does not exist yet")
    );

    // B-28: change the fact in the fork, compare, decide.
    let fix = author(std::path::Path::new(&fork_path));
    let fresh = author_tool(&fix, "divergence_compare", json!({}));
    assert_eq!(fresh["reference"], "The Source");
    assert_eq!(fresh["rows"][0]["kind"], "unchanged");
    author_tool(
        &fix,
        "canon_record_fact",
        json!({"id": rank, "subject": mira, "predicate": "rank", "object": "captain", "true_from": "1.1.1"}),
    );
    let compared = author_tool(&fix, "divergence_compare", json!({}));
    let row = &compared["rows"][0];
    assert_eq!(
        (row["kind"].clone(), row["subject"].clone()),
        (json!("changed"), json!("Mira Kanzaki"))
    );
    assert_eq!(
        row["reference"]["note"], "Book 1, p. 12",
        "the source citation is shown to its author"
    );
    assert_eq!(row["decision"], Value::Null);
    let (no_reason, is_error) = tool(
        &fix,
        "divergence_decide",
        json!({"fact": rank, "intentional": true}),
    );
    assert!(is_error && no_reason["next"].as_str().unwrap().contains("`reason`"));
    let decide = json!({"fact": rank, "intentional": true, "reason": "The premise of the fix-it."});
    let mut dry = decide.clone();
    dry["dry_run"] = json!(true);
    assert_eq!(
        author_tool(&fix, "divergence_decide", dry)["changed"],
        json!(true)
    );
    assert_eq!(
        author_tool(&fix, "divergence_compare", json!({}))["rows"][0]["decision"],
        Value::Null
    );
    assert_eq!(
        author_tool(&fix, "divergence_decide", decide.clone())["changed"],
        json!(true)
    );
    assert_eq!(
        author_tool(&fix, "divergence_decide", decide)["changed"],
        json!(false)
    );
    let decided = author_tool(&fix, "divergence_compare", json!({}));
    assert_eq!(
        decided["rows"][0]["decision"],
        json!({"intentional": true, "reason": "The premise of the fix-it.", "stale": false})
    );
    // The reference still says cadet.
    assert!(author_tool(&source, "canon_at", json!({}))
        .to_string()
        .contains("cadet"));

    // B-41: a checkpoint restored as a copy.
    author_tool(
        &fix,
        "scene_add",
        json!({"title": "Bridge", "chapter": 1, "scene": 1}),
    );
    author_tool(
        &fix,
        "scene_save",
        json!({"scene": "1.1.1", "text": "First version."}),
    );
    let first = author_tool(&fix, "checkpoint_record", json!({"message": "first"}));
    author_tool(
        &fix,
        "scene_save",
        json!({"scene": "1.1.1", "text": "Second version."}),
    );
    author_tool(&fix, "checkpoint_record", json!({"message": "second"}));
    let restored_path = at("restored.byron");
    let restore = json!({"id": first["id"], "out": restored_path});
    assert_eq!(
        author_tool(
            &fix,
            "checkpoint_restore",
            json!({"id": first["id"], "dry_run": true})
        )["changed"],
        json!(true)
    );
    assert!(
        !std::path::Path::new(&restored_path).exists(),
        "a dry run restored"
    );
    assert_eq!(
        author_tool(&fix, "checkpoint_restore", restore.clone())["changed"],
        json!(true)
    );
    assert_eq!(
        author_tool(&fix, "checkpoint_restore", restore)["changed"],
        json!(false)
    );
    let copy = author(std::path::Path::new(&restored_path));
    assert!(author_tool(&copy, "prose_read", json!({}))
        .to_string()
        .contains("First version."));
    assert!(
        author_tool(&fix, "prose_read", json!({}))
            .to_string()
            .contains("Second version."),
        "the project itself is untouched"
    );
    assert_eq!(
        author_tool(&fix, "checkpoint_list", json!({}))["checkpoints"]
            .as_array()
            .unwrap()
            .len(),
        2
    );
    let (unknown, is_error) = tool(
        &fix,
        "checkpoint_restore",
        json!({"id": "nope", "out": at("x")}),
    );
    assert!(
        is_error
            && unknown["next"]
                .as_str()
                .unwrap()
                .contains("checkpoint_list")
    );

    // B-46: the archive out, twice, and into a kit diff against itself.
    let archive = at("archive");
    assert_eq!(
        author_tool(&fix, "archive_export", json!({"dry_run": true}))["scenes"],
        1
    );
    assert_eq!(
        author_tool(&fix, "archive_export", json!({"out": archive}))["changed"],
        json!(true)
    );
    assert_eq!(
        author_tool(&fix, "archive_export", json!({"out": archive}))["changed"],
        json!(false)
    );
    assert!(!std::path::Path::new(&archive).join("kit.json").exists());
    let same = actions::call_folders("kit_diff", &json!({"old": archive, "new": archive})).unwrap();
    assert_eq!(
        (same["identical"].clone(), same["affected_chunks"].clone()),
        (json!(true), json!([]))
    );
}

// ---- B-22, B-35, B-42: questions asked of the canon ------------------------

/// A session finds an entity by a name only once its scope knows that name.
#[test]
fn an_entity_is_found_by_a_name_only_where_the_scope_knows_it() {
    let (_dir, path) = series();
    let ask = |session: &AgentSession, entity: &str| {
        tool(
            session,
            "canon_true_at",
            json!({"entity": entity, "at": "1.1.1"}),
        )
    };
    let early = reader(&path, NAME_REVEALED - 1);
    let (refused, is_error) = ask(&early, "Truename Vance");
    assert!(is_error, "the real name found her before it was revealed");
    assert!(refused["next"].as_str().unwrap().contains("canon_at"));
    assert!(!refused.to_string().contains("ent_heroine"));
    let (refused, is_error) = ask(&early, &format!("Alias-{NAME_REVEALED:02}"));
    assert!(is_error, "a later alias found her: {refused}");

    let (found, is_error) = ask(&early, "Alias-02");
    assert!(!is_error, "{found}");
    assert_eq!(found["entity"], "ent_heroine");
    assert_eq!(
        found["facts"].as_array().unwrap().len(),
        (NAME_REVEALED - 1) as usize,
        "only the facts revealed so far"
    );
    assert!(!found.to_string().contains("AUTHOR-ONLY"));

    let later = reader(&path, NAME_REVEALED);
    let (found, is_error) = ask(&later, "Truename Vance");
    assert!(!is_error, "{found}");

    // The old command name is the same action.
    let writer = author(&path);
    let (by_alias, is_error) = tool(
        &writer,
        "facts-at",
        json!({"entity": "Truename Vance", "at": "1.1.1"}),
    );
    assert!(!is_error);
    assert_eq!(
        by_alias["facts"].as_array().unwrap().len(),
        CHAPTERS as usize
    );
    assert!(by_alias.to_string().contains("AUTHOR-ONLY citation"));
}

/// A fact that ends, a fact whose value is another entity, and its
/// confidence, all through the one action, by name.
#[test]
fn a_fact_can_end_point_at_an_entity_and_carry_a_confidence() {
    let (_dir, path) = series();
    let session = author(&path);
    let ship = author_tool(
        &session,
        "canon_record_entity",
        json!({"name": "The Petrel", "kind": "object"}),
    )["id"]
        .clone();
    let serves = json!({
        "subject": "Truename Vance", "predicate": "serves on", "object_entity": "The Petrel",
        "true_from": "1.2.1", "true_until": "1.6.1", "confidence": "proposed"
    });
    let recorded = author_tool(&session, "canon_record_fact", serves.clone());
    assert_eq!(recorded["changed"], json!(true));
    assert_eq!(recorded["fact"]["subject"], "ent_heroine");
    assert_eq!(recorded["fact"]["object"], json!({ "entity": ship }));
    assert_eq!(recorded["fact"]["true_until"], "1.6.1");
    assert_eq!(recorded["fact"]["confidence"], "proposed");
    assert_eq!(
        author_tool(&session, "canon_record_fact", serves)["changed"],
        json!(false),
        "the same statement twice is one fact"
    );

    let on_board = |at: &str| {
        author_tool(
            &session,
            "canon_true_at",
            json!({"entity": "ent_heroine", "at": at}),
        )
        .to_string()
        .contains("serves on")
    };
    assert!(!on_board("1.1.1"), "not yet true");
    assert!(on_board("1.4.1"));
    assert!(!on_board("1.7.1"), "no longer true");

    for (arguments, says) in [
        (
            json!({"subject": "ent_heroine", "predicate": "p", "true_from": "1.1.1"}),
            "`object` is required",
        ),
        (
            json!({"subject": "ent_heroine", "predicate": "p", "object": "o", "object_entity": "The Petrel", "true_from": "1.1.1"}),
            "both given",
        ),
        (
            json!({"subject": "ent_heroine", "predicate": "p", "object": "o", "true_from": "1.1.1", "confidence": "sure"}),
            "`confidence` is `sure`",
        ),
        (
            json!({"subject": "Nobody", "predicate": "p", "object": "o", "true_from": "1.1.1"}),
            "There is no entity `Nobody`",
        ),
    ] {
        let (refused, is_error) = tool(&session, "canon_record_fact", arguments);
        assert!(
            is_error && refused["error"].as_str().unwrap().contains(says),
            "{refused}"
        );
        assert!(!refused["next"].as_str().unwrap().is_empty());
    }
}

/// B-20: a fact carries who in the story knows it and an in-world date.
/// Both have a dry run, are kept when not sent, are cleared by an empty
/// string, and a name that two entities share is refused with their ids.
#[test]
fn a_fact_records_who_knows_it_and_its_in_world_date() {
    let (_dir, path) = series();
    let session = author(&path);
    let add = |name: &str, kind: &str, namesake: bool| {
        author_tool(
            &session,
            "canon_record_entity",
            json!({"name": name, "kind": kind, "allow_same_name": namesake}),
        )["id"]
            .as_str()
            .unwrap()
            .to_string()
    };
    let wren = add("Wren", "character", false);
    let other_wren = add("Wren", "character", true);
    assert_ne!(wren, other_wren);

    let fact = json!({
        "subject": "ent_heroine", "predicate": "carries", "object": "the letter",
        "true_from": "1.2.1", "when": "the night of the storm",
        "known_by": format!("ent_heroine, {wren}, ent_heroine"),
    });
    let mut dry = fact.clone();
    dry["dry_run"] = json!(true);
    let preview = author_tool(&session, "canon_record_fact", dry);
    assert_eq!(
        (preview["changed"].clone(), preview["created"].clone()),
        (json!(true), json!(true))
    );
    assert_eq!(
        preview["fact"]["known_by"],
        json!(["ent_heroine", wren]),
        "ids in the order given, each once"
    );
    let facts =
        |session: &AgentSession| author_tool(session, "canon_at", json!({}))["facts"].to_string();
    assert!(!facts(&session).contains("the letter"), "a dry run wrote");

    let saved = author_tool(&session, "canon_record_fact", fact.clone());
    assert_eq!(saved["changed"], json!(true));
    assert_eq!(saved["fact"]["when"], "the night of the storm");
    assert_eq!(saved["fact"]["known_by"], json!(["ent_heroine", wren]));
    assert_eq!(
        author_tool(&session, "canon_record_fact", fact.clone())["changed"],
        json!(false),
        "the same call twice changes nothing"
    );
    let id = saved["fact"]["id"].clone();

    // Not sent: kept.
    let kept = author_tool(
        &session,
        "canon_record_fact",
        json!({"id": id, "subject": "ent_heroine", "predicate": "carries", "object": "the letter",
               "true_from": "1.2.1", "note": "ch. 2"}),
    );
    assert_eq!(kept["fact"]["known_by"], json!(["ent_heroine", wren]));
    assert_eq!(kept["fact"]["when"], "the night of the storm");

    // A shared name is not an identity: the refusal lists both ids.
    let (refused, is_error) = tool(
        &session,
        "canon_record_fact",
        json!({"id": id, "subject": "ent_heroine", "predicate": "carries", "object": "the letter",
               "true_from": "1.2.1", "known_by": "Wren"}),
    );
    assert!(is_error, "{refused}");
    assert!(
        refused["error"].as_str().unwrap().contains("`known_by`"),
        "{refused}"
    );
    let next = refused["next"].as_str().unwrap();
    assert!(
        next.contains(&wren) && next.contains(&other_wren),
        "{refused}"
    );
    let (refused, is_error) = tool(
        &session,
        "canon_record_fact",
        json!({"id": id, "subject": "ent_heroine", "predicate": "carries", "object": "the letter",
               "true_from": "1.2.1", "known_by": "ent_nobody"}),
    );
    assert!(
        is_error && !refused["next"].as_str().unwrap().is_empty(),
        "{refused}"
    );
    assert!(
        facts(&session).contains("the night of the storm"),
        "a refused call changed the fact"
    );

    // Empty strings clear both.
    let cleared = author_tool(
        &session,
        "canon_record_fact",
        json!({"id": id, "subject": "ent_heroine", "predicate": "carries", "object": "the letter",
               "true_from": "1.2.1", "known_by": "", "when": ""}),
    );
    assert_eq!(cleared["changed"], json!(true));
    assert_eq!(cleared["fact"]["known_by"], json!([]));
    assert_eq!(cleared["fact"]["when"], Value::Null);

    // A reader session cannot write it.
    let (refused, is_error) = tool(&reader(&path, 2), "canon_record_fact", fact);
    assert!(
        is_error && !refused["next"].as_str().unwrap().is_empty(),
        "{refused}"
    );
}

/// B-35: the continuity check finds a name the prose uses before the reader
/// learns it, whole-story and by range, and changes nothing.
#[test]
fn the_continuity_check_reports_findings_and_changes_nothing() {
    let (_dir, path) = series();
    let session = author(&path);
    let before = author_tool(&session, "canon_at", json!({}));
    let clean = author_tool(&session, "continuity_check", json!({}));
    assert_eq!(
        (clean["count"].clone(), clean["findings"].clone()),
        (json!(0), json!([])),
        "{clean}"
    );

    // Chapter 2 now uses a name the reader learns in chapter 9.
    author_tool(
        &session,
        "scene_save",
        json!({"scene": "1.2.1", "text": "Alias-09 walked in."}),
    );
    let found = author_tool(&session, "continuity_check", json!({}));
    assert!(found["count"].as_u64().unwrap() >= 1, "{found}");
    let text = found["findings"].to_string();
    assert!(
        text.contains("early_reveal") && text.contains("Alias-09"),
        "{found}"
    );
    let in_range = author_tool(
        &session,
        "continuity_check",
        json!({"from": "2", "until": "3"}),
    );
    assert!(in_range["findings"].to_string().contains("Alias-09"));
    assert_eq!(
        in_range["checked"],
        json!({"from": "1.2.1", "until": Position::end_of_chapter(1, 3).to_string()})
    );
    let elsewhere = author_tool(
        &session,
        "check",
        json!({"from": "1.5.1", "until": "1.8.1"}),
    );
    assert_eq!(elsewhere["count"], json!(0), "{elsewhere}");

    let (half, is_error) = tool(&session, "continuity_check", json!({"from": "2"}));
    assert!(is_error && half["next"].as_str().unwrap().contains("both"));
    let (bad, is_error) = tool(
        &session,
        "continuity_check",
        json!({"from": "two", "until": "3"}),
    );
    assert!(is_error && bad["next"].as_str().unwrap().contains("chapter number"));
    assert_eq!(
        author_tool(&session, "canon_at", json!({})),
        before,
        "the check changed canon"
    );
}

/// B-42: the leak test passes on a project whose kits are clean, leaves
/// nothing behind, and has nothing to do on an empty project.
#[test]
fn the_kit_leak_test_passes_and_leaves_the_project_alone() {
    let (dir, path) = series();
    let session = author(&path);
    let before = author_tool(&session, "prose_read", json!({}));
    let report = author_tool(&session, "kit_leak_test", json!({}));
    assert_eq!(report["passed"], json!(true), "{report}");
    let checks = report["checks"].as_array().unwrap();
    assert!(!checks.is_empty());
    assert!(checks.iter().all(|c| c["passed"] == json!(true)));
    assert!(report.get("kits_kept_at").is_none());
    // The old command name is the same action.
    assert_eq!(
        author_tool(&session, "leaktest", json!({}))["checks"]
            .as_array()
            .unwrap()
            .len(),
        checks.len()
    );
    assert_eq!(author_tool(&session, "prose_read", json!({})), before);

    let empty = dir.path().join("empty.byron");
    actions::call_without_project(
        "project_create",
        &json!({"path": empty.to_str().unwrap(), "title": "Empty"}),
    )
    .unwrap();
    let nothing = author_tool(&author(&empty), "kit_leak_test", json!({}));
    assert_eq!(
        (nothing["passed"].clone(), nothing["checks"].clone()),
        (json!(true), json!([]))
    );
}

// ---- B-29, B-30: ideas, threads and promises -------------------------------

/// An idea is caught, placed in the story, goes overdue, and is paid; each
/// write has a dry run and is the same twice. A reader's session never
/// sees an idea, a note, or a thread opened after its bound.
#[test]
fn ideas_become_threads_and_the_ledger_shows_what_is_owed() {
    let (_dir, path) = series();
    let session = author(&path);
    let count = |session: &AgentSession, what: &str| {
        author_tool(session, "thread_list", json!({}))["counts"][what]
            .as_u64()
            .unwrap()
    };

    // B-29: catch an idea.
    let idea = json!({"title": "The keeper knows", "notes": "LEDGER-PRIVATE note"});
    let mut dry = idea.clone();
    dry["dry_run"] = json!(true);
    assert_eq!(
        author_tool(&session, "thread_idea_add", dry)["changed"],
        json!(true)
    );
    assert_eq!(count(&session, "ideas"), 0, "a dry run kept the idea");
    let caught = author_tool(&session, "thread_idea_add", idea.clone());
    assert_eq!(
        (
            caught["changed"].clone(),
            caught["thread"]["status"].clone(),
            caught["thread"]["opened_at"].clone()
        ),
        (json!(true), json!("idea"), Value::Null)
    );
    assert_eq!(
        author_tool(&session, "thread_idea_add", idea)["changed"],
        json!(false)
    );
    assert_eq!(count(&session, "ideas"), 1);

    // An idea has no place in the story: it cannot be paid or dropped.
    for (name, arguments) in [
        (
            "thread_pay",
            json!({"thread": "The keeper knows", "paid_at": "1.2.1"}),
        ),
        ("thread_drop", json!({"thread": "The keeper knows"})),
        ("thread_reopen", json!({"thread": "The keeper knows"})),
    ] {
        let (refused, is_error) = tool(&session, name, arguments);
        assert!(
            is_error && refused["next"].as_str().unwrap().contains("thread_promote"),
            "{name}: {refused}"
        );
    }
    let (missing, is_error) = tool(
        &session,
        "thread_promote",
        json!({"thread": "No such idea", "opened_at": "1.2.1"}),
    );
    assert!(is_error && missing["next"].as_str().unwrap().contains("thread_list"));

    // B-29: promote it, with the gap after which it is overdue.
    let promote = json!({"thread": "The keeper knows", "opened_at": "1.2.1", "max_gap": 3});
    let mut dry = promote.clone();
    dry["dry_run"] = json!(true);
    assert_eq!(
        author_tool(&session, "thread_promote", dry)["thread"]["status"],
        "open"
    );
    assert_eq!(count(&session, "ideas"), 1, "a dry run promoted the idea");
    let promoted = author_tool(&session, "thread_promote", promote.clone());
    assert_eq!(
        (
            promoted["changed"].clone(),
            promoted["thread"]["opened_at"].clone(),
            promoted["thread"]["max_gap"].clone()
        ),
        (json!(true), json!("1.2.1"), json!(3))
    );
    assert_eq!(
        author_tool(&session, "thread_promote", promote)["changed"],
        json!(false)
    );

    // B-30: the story is 12 chapters long and never touched it again, so
    // it is overdue, by the continuity check's own rule.
    let ledger = author_tool(&session, "thread_list", json!({}));
    assert_eq!(
        ledger["counts"],
        json!({"ideas": 0, "open": 1, "overdue": 1, "paid": 0, "dropped": 0})
    );
    let thread = &ledger["threads"][0];
    assert_eq!(thread["overdue"], json!(true));
    assert!(thread["attention"][0]
        .as_str()
        .unwrap()
        .contains("The keeper knows"));
    let check = author_tool(&session, "continuity_check", json!({}));
    assert!(
        check["findings"].to_string().contains("dropped_thread"),
        "the Ledger and the check disagree: {check}"
    );

    // A reader sees the thread only from where it opens, and never the
    // note, the warning, or that ideas exist.
    let early = reader(&path, 1);
    let (before, _) = tool(&early, "thread_list", json!({}));
    assert_eq!(before["threads"], json!([]));
    let later = reader(&path, 6);
    let (seen, is_error) = tool(&later, "thread_list", json!({}));
    assert!(!is_error);
    assert_eq!(seen["threads"].as_array().unwrap().len(), 1);
    let shown = seen.to_string();
    for hidden in ["LEDGER-PRIVATE", "attention", "overdue", "ideas", "notes"] {
        assert!(!shown.contains(hidden), "a reader sees {hidden}: {shown}");
    }
    for name in [
        "thread_idea_add",
        "thread_promote",
        "thread_pay",
        "thread_drop",
    ] {
        let (refused, is_error) = tool(
            &later,
            name,
            json!({"title": "x", "thread": "x", "opened_at": "1.1.1", "paid_at": "1.1.1"}),
        );
        assert!(is_error, "{name} ran in a reader session: {refused}");
    }

    // B-30: pay it, not before it opened.
    let (early_pay, is_error) = tool(
        &session,
        "thread_pay",
        json!({"thread": "The keeper knows", "paid_at": "1.1.1"}),
    );
    assert!(
        is_error
            && early_pay["error"]
                .as_str()
                .unwrap()
                .contains("before the thread opens")
    );
    let pay = json!({"thread": "The keeper knows", "paid_at": "1.9.1"});
    assert_eq!(
        author_tool(&session, "thread_pay", pay.clone())["thread"]["status"],
        "paid"
    );
    assert_eq!(
        author_tool(&session, "thread_pay", pay)["changed"],
        json!(false)
    );
    assert_eq!(
        author_tool(&session, "thread_list", json!({}))["counts"],
        json!({"ideas": 0, "open": 0, "overdue": 0, "paid": 1, "dropped": 0})
    );
    // A reader before the payoff still sees it open.
    let (mid, _) = tool(&reader(&path, 6), "thread_list", json!({}));
    assert_eq!(mid["threads"][0]["status"], "open");
    assert_eq!(mid["threads"][0]["paid_at"], Value::Null);

    // Drop and reopen.
    let name = json!({"thread": "The keeper knows"});
    assert_eq!(
        author_tool(&session, "thread_drop", name.clone())["thread"]["status"],
        "dropped"
    );
    assert_eq!(
        author_tool(&session, "thread_drop", name.clone())["changed"],
        json!(false)
    );
    assert_eq!(count(&session, "dropped"), 1);
    let (pay_dropped, is_error) = tool(
        &session,
        "thread_pay",
        json!({"thread": "The keeper knows", "paid_at": "1.9.1"}),
    );
    assert!(
        is_error
            && pay_dropped["next"]
                .as_str()
                .unwrap()
                .contains("thread_reopen")
    );
    assert_eq!(
        author_tool(&session, "thread_reopen", name.clone())["thread"]["status"],
        "open"
    );
    assert_eq!(
        author_tool(&session, "thread_reopen", name)["changed"],
        json!(false)
    );
}

/// The former React Ledger's edit form: a thread's title, notes, quiet
/// limit, weight and the entities it concerns are edited in place. Only what
/// is given changes, a repeat changes nothing, and readers never see who the
/// author tied it to.
#[test]
fn a_thread_is_edited_and_concerns_the_entities_it_names() {
    let (_dir, path) = series();
    let session = author(&path);
    author_tool(
        &session,
        "thread_idea_add",
        json!({"title": "The keeper knows"}),
    );
    author_tool(
        &session,
        "thread_promote",
        json!({"thread": "The keeper knows", "opened_at": "1.2.1"}),
    );
    let edit = json!({
        "thread": "The keeper knows",
        "title": "The keeper knows her name",
        "notes": "AUTHOR-ONLY why it matters",
        "max_gap": "2",
        "load_bearing": true,
        "entities": "Truename Vance",
    });

    // A dry run says what would change and changes nothing.
    let mut dry = edit.clone();
    dry["dry_run"] = json!(true);
    let previewed = author_tool(&session, "thread_edit", dry);
    assert_eq!(previewed["changed"], json!(true));
    assert_eq!(
        author_tool(&session, "thread_list", json!({}))["threads"][0]["title"],
        "The keeper knows"
    );

    let edited = author_tool(&session, "thread_edit", edit.clone());
    let thread = &edited["thread"];
    assert_eq!(edited["changed"], json!(true));
    assert_eq!(thread["title"], "The keeper knows her name");
    assert_eq!(thread["status"], "open", "the status is not an edit");
    assert_eq!(thread["opened_at"], "1.2.1");
    assert_eq!(
        (thread["max_gap"].clone(), thread["load_bearing"].clone()),
        (json!(2), json!(true))
    );
    assert_eq!(
        thread["entities"],
        json!([{"id": "ent_heroine", "name": "Truename Vance"}])
    );
    // The same edit again changes nothing; by id it finds the same thread.
    let mut again = edit.clone();
    again["thread"] = thread["id"].clone();
    assert_eq!(
        author_tool(&session, "thread_edit", again)["changed"],
        json!(false)
    );
    let listed = author_tool(&session, "thread_list", json!({}));
    assert_eq!(listed["threads"][0]["entities"][0]["id"], "ent_heroine");

    // Only what is given changes; an empty list clears who it concerns.
    let cleared = author_tool(
        &session,
        "thread_edit",
        json!({"thread": "The keeper knows her name", "entities": "", "max_gap": ""}),
    );
    assert_eq!(cleared["thread"]["entities"], json!([]));
    assert_eq!(cleared["thread"]["max_gap"], Value::Null);
    assert_eq!(cleared["thread"]["notes"], "AUTHOR-ONLY why it matters");

    // A reader sees the thread but not who the author tied it to, its
    // notes, or a way to change it.
    let reader = reader(&path, 9);
    let (seen, is_error) = tool(&reader, "thread_list", json!({}));
    assert!(!is_error, "{seen}");
    let text = seen.to_string();
    assert!(
        !text.contains("entities") && !text.contains("AUTHOR-ONLY"),
        "{seen}"
    );
    let (refused, is_error) = tool(
        &reader,
        "thread_edit",
        json!({"thread": "The keeper knows her name", "title": "x"}),
    );
    assert!(
        is_error && refused["next"].as_str().unwrap().contains("author"),
        "{refused}"
    );

    // Refusals say what to do next, and change nothing.
    author_tool(
        &session,
        "thread_idea_add",
        json!({"title": "Still an idea"}),
    );
    author_tool(
        &session,
        "thread_pay",
        json!({"thread": "The keeper knows her name", "paid_at": "1.4.1"}),
    );
    for (arguments, next) in [
        (
            json!({"thread": "The keeper knows her name", "entities": "Nobody"}),
            "canon_at",
        ),
        (
            json!({"thread": "The keeper knows her name", "title": "  "}),
            "title",
        ),
        (
            json!({"thread": "The keeper knows her name", "title": "Still an idea"}),
            "title of its own",
        ),
        (
            json!({"thread": "Still an idea", "opened_at": "1.1.1"}),
            "thread_promote",
        ),
        (
            json!({"thread": "The keeper knows her name", "opened_at": "1.5.1"}),
            "before the payoff",
        ),
        (
            json!({"thread": "The keeper knows her name", "max_gap": "lots"}),
            "whole number",
        ),
        (
            json!({"thread": "No such thread", "title": "x"}),
            "thread_list",
        ),
    ] {
        let (refused, is_error) = tool(&session, "thread_edit", arguments.clone());
        assert!(
            is_error && refused["next"].as_str().unwrap().contains(next),
            "{arguments}: {refused}"
        );
    }
    let after = author_tool(&session, "thread_list", json!({}));
    let kept = after["threads"]
        .as_array()
        .unwrap()
        .iter()
        .find(|t| t["id"] == thread["id"])
        .unwrap()
        .clone();
    assert_eq!(
        (
            kept["title"].clone(),
            kept["opened_at"].clone(),
            kept["status"].clone()
        ),
        (
            json!("The keeper knows her name"),
            json!("1.2.1"),
            json!("paid")
        )
    );
}

// ---- B-16, B-31: markers -----------------------------------------------------

/// Words are marked by quoting them; the marker carries a kind, a note and
/// a link. When the words are rewritten the marker waits, with its note
/// and link, until the author reattaches or rejects it. A reader's session
/// sees a marker only on prose it can read, and never the author's note.
#[test]
fn prose_is_marked_and_a_marker_survives_a_rewrite_by_waiting() {
    let (_dir, path) = series();
    let session = author(&path);
    author_tool(
        &session,
        "scene_save",
        json!({"scene": "1.8.1", "text": "The lamp was lit. Nobody saw the lamp go out."}),
    );
    let thread = author_tool(
        &session,
        "thread_idea_add",
        json!({"title": "Who put out the lamp"}),
    )["thread"]["id"]
        .clone();
    author_tool(
        &session,
        "thread_promote",
        json!({"thread": thread, "opened_at": "1.8.1"}),
    );

    // Quoted words that occur twice need to be told apart.
    let (twice, is_error) = tool(
        &session,
        "marker_add",
        json!({"scene": "1.8.1", "kind": "foreshadow", "text": "lamp"}),
    );
    assert!(is_error && twice["next"].as_str().unwrap().contains("occurrence"));
    for (arguments, says) in [
        (
            json!({"scene": "1.8.1", "kind": "foreshadow", "text": "the lantern"}),
            "does not contain",
        ),
        (
            json!({"scene": "1.8.1", "kind": "omen", "text": "Nobody"}),
            "`kind` is `omen`",
        ),
        (
            json!({"scene": "1.8.1", "kind": "note"}),
            "Nothing says which words",
        ),
        (
            json!({"scene": "1.8.1", "kind": "note", "text": "Nobody", "start": 1, "end": 2}),
            "together with",
        ),
        (
            json!({"scene": "1.8.1", "kind": "note", "start": 5, "end": 500}),
            "not a selection",
        ),
        (
            json!({"scene": "9.9.9", "kind": "note", "text": "Nobody"}),
            "There is no scene",
        ),
    ] {
        let (refused, is_error) = tool(&session, "marker_add", arguments);
        assert!(
            is_error && refused["error"].as_str().unwrap().contains(says),
            "{refused}"
        );
        assert!(!refused["next"].as_str().unwrap().is_empty());
    }

    let mark = json!({
        "scene": "1.8.1", "kind": "foreshadow", "text": "lamp", "occurrence": 2,
        "note": "MARKER-PRIVATE: pays off in the finale", "thread": thread
    });
    let mut dry = mark.clone();
    dry["dry_run"] = json!(true);
    assert_eq!(
        author_tool(&session, "marker_add", dry)["changed"],
        json!(true)
    );
    assert_eq!(
        author_tool(&session, "marker_list", json!({}))["markers"],
        json!([]),
        "a dry run marked the prose"
    );
    assert_eq!(
        author_tool(&session, "marker_add", mark.clone())["changed"],
        json!(true)
    );
    assert_eq!(
        author_tool(&session, "marker_add", mark)["changed"],
        json!(false),
        "the same words marked the same way are one marker"
    );
    // The first occurrence is a different marker.
    assert_eq!(
        author_tool(
            &session,
            "marker_add",
            json!({"scene": "1.8.1", "kind": "motif", "text": "lamp", "occurrence": 1})
        )["changed"],
        json!(true)
    );
    let listed = author_tool(&session, "marker_list", json!({"scene": "1.8.1"}));
    let markers = listed["markers"].as_array().unwrap();
    assert_eq!(markers.len(), 2, "{listed}");
    let foreshadow = markers.iter().find(|m| m["kind"] == "foreshadow").unwrap();
    assert_eq!(
        (
            foreshadow["text"].clone(),
            foreshadow["thread"].clone(),
            foreshadow["note"].clone()
        ),
        (
            json!("lamp"),
            thread.clone(),
            json!("MARKER-PRIVATE: pays off in the finale")
        )
    );
    assert_eq!(listed["needs_reattaching"], json!([]));
    assert_eq!(
        author_tool(&session, "marker_list", json!({"scene": "1.2.1"}))["markers"],
        json!([])
    );

    // A reader before chapter 8 sees no marker; one after sees the words
    // and the kind, and never the note or what waits.
    let (before, _) = tool(&reader(&path, 7), "marker_list", json!({}));
    assert_eq!(before["markers"], json!([]));
    let (after, is_error) = tool(&reader(&path, 9), "marker_list", json!({}));
    assert!(!is_error);
    assert_eq!(after["markers"].as_array().unwrap().len(), 2, "{after}");
    let shown = after.to_string();
    assert!(!shown.contains("MARKER-PRIVATE") && !shown.contains("needs_reattaching"));
    for name in ["marker_add", "marker_reattach", "marker_reject"] {
        let (refused, is_error) = tool(
            &reader(&path, 9),
            name,
            json!({"scene": "1.8.1", "kind": "note", "text": "Nobody", "proposal": "x"}),
        );
        assert!(is_error, "{name} ran in a reader session: {refused}");
    }

    // B-31: the scene is rewritten. Both markers wait; nothing is guessed.
    author_tool(
        &session,
        "scene_save",
        json!({"scene": "1.8.1", "text": "The lantern was lit. Nobody saw it go out."}),
    );
    let listed = author_tool(&session, "marker_list", json!({}));
    assert_eq!(listed["markers"], json!([]));
    let waiting = listed["needs_reattaching"].as_array().unwrap().clone();
    assert_eq!(waiting.len(), 2, "{listed}");
    let moved = waiting.iter().find(|w| w["kind"] == "foreshadow").unwrap();
    assert_eq!(
        (moved["was_on"].clone(), moved["note"].clone()),
        (
            json!("lamp"),
            json!("MARKER-PRIVATE: pays off in the finale")
        )
    );
    let other = waiting.iter().find(|w| w["kind"] == "motif").unwrap();

    let reattach = json!({"proposal": moved["proposal"], "text": "it go out"});
    let mut dry = reattach.clone();
    dry["dry_run"] = json!(true);
    assert_eq!(
        author_tool(&session, "marker_reattach", dry)["changed"],
        json!(true)
    );
    assert_eq!(
        author_tool(&session, "marker_list", json!({}))["markers"],
        json!([]),
        "a dry run reattached the marker"
    );
    author_tool(&session, "marker_reattach", reattach.clone());
    let (again, is_error) = tool(&session, "marker_reattach", reattach);
    assert!(
        is_error && again["next"].as_str().unwrap().contains("marker_list"),
        "{again}"
    );
    let listed = author_tool(&session, "marker_list", json!({}));
    let back = &listed["markers"][0];
    assert_eq!(
        (
            back["text"].clone(),
            back["kind"].clone(),
            back["note"].clone(),
            back["thread"].clone()
        ),
        (
            json!("it go out"),
            json!("foreshadow"),
            json!("MARKER-PRIVATE: pays off in the finale"),
            thread
        ),
        "the note and the link came with it"
    );

    let reject = json!({"proposal": other["proposal"]});
    let mut dry = reject.clone();
    dry["dry_run"] = json!(true);
    assert_eq!(
        author_tool(&session, "marker_reject", dry)["changed"],
        json!(true)
    );
    assert_eq!(
        author_tool(&session, "marker_list", json!({}))["needs_reattaching"]
            .as_array()
            .unwrap()
            .len(),
        1,
        "a dry run rejected the marker"
    );
    assert_eq!(
        author_tool(&session, "marker_reject", reject.clone())["changed"],
        json!(true)
    );
    assert_eq!(
        author_tool(&session, "marker_reject", reject)["changed"],
        json!(false)
    );
    let listed = author_tool(&session, "marker_list", json!({}));
    assert_eq!(listed["needs_reattaching"], json!([]));
    assert_eq!(listed["markers"].as_array().unwrap().len(), 1);
}

// ---- B-18: the notebook -------------------------------------------------------

/// A note is kept once, is the author's alone, and never leaves: not in a
/// reader's or translator's session, not in a kit, and the leak test still
/// passes with it there.
#[test]
fn a_note_is_kept_once_and_never_leaves_the_author() {
    let (dir, path) = series();
    let session = author(&path);
    let note = json!({"body": "NOTEBOOK-PRIVATE: what if the keeper is her mother"});
    let mut dry = note.clone();
    dry["dry_run"] = json!(true);
    assert_eq!(
        author_tool(&session, "note_add", dry)["changed"],
        json!(true)
    );
    assert_eq!(
        author_tool(&session, "note_list", json!({}))["notes"],
        json!([]),
        "a dry run kept the note"
    );
    let kept = author_tool(&session, "note_add", note.clone());
    assert_eq!(kept["changed"], json!(true));
    assert!(kept["note"]["id"].is_string());
    assert_eq!(
        author_tool(&session, "note_add", note)["changed"],
        json!(false)
    );
    author_tool(&session, "note_add", json!({"body": "A second note"}));
    let listed = author_tool(&session, "note_list", json!({}));
    let bodies: Vec<&str> = listed["notes"]
        .as_array()
        .unwrap()
        .iter()
        .map(|n| n["body"].as_str().unwrap())
        .collect();
    assert_eq!(
        bodies,
        [
            "NOTEBOOK-PRIVATE: what if the keeper is her mother",
            "A second note"
        ]
    );
    let (empty, is_error) = tool(&session, "note_add", json!({"body": "   "}));
    assert!(is_error && empty["next"].as_str().unwrap().contains("`body`"));

    // No other session has a notebook, and none can write in this one.
    for other in [reader(&path, 1), reader(&path, CHAPTERS)] {
        let (seen, is_error) = tool(&other, "note_list", json!({}));
        assert!(!is_error);
        assert_eq!(seen["notes"], json!([]));
        let (refused, is_error) = tool(&other, "note_add", json!({"body": "x"}));
        assert!(
            is_error
                && refused["error"]
                    .as_str()
                    .unwrap()
                    .contains("Author session")
        );
    }

    // No kit carries it.
    let kit = dir.path().join("kit-with-a-notebook");
    author_tool(
        &session,
        "kit_export",
        json!({"through_chapter": CHAPTERS, "out": kit.to_str().unwrap()}),
    );
    fn files(dir: &std::path::Path, out: &mut Vec<std::path::PathBuf>) {
        for entry in std::fs::read_dir(dir).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                files(&path, out);
            } else {
                out.push(path);
            }
        }
    }
    let mut all = Vec::new();
    files(&kit, &mut all);
    assert!(!all.is_empty());
    for file in all {
        let bytes = std::fs::read(&file).unwrap();
        assert!(
            !String::from_utf8_lossy(&bytes).contains("NOTEBOOK-PRIVATE"),
            "{} carries the note",
            file.display()
        );
    }
    assert_eq!(
        author_tool(&session, "kit_leak_test", json!({}))["passed"],
        json!(true)
    );
}

// ---- B-32, B-17: the plan, and what it says about a position ---------------

#[test]
fn the_plan_has_spans_summaries_and_links_and_covers_the_desk() {
    let (_dir, path) = series();
    let session = author(&path);
    let thread = author_tool(
        &session,
        "thread_idea_add",
        json!({"title": "The keeper's debt"}),
    );
    let thread_id = thread["thread"]["id"].as_str().unwrap().to_string();
    author_tool(
        &session,
        "thread_promote",
        json!({"thread": thread_id, "opened_at": "1.2.1"}),
    );

    // B-32: an act over chapters 2 to 4, with a summary, a thread and facts.
    let act = json!({
        "label": "Act two",
        "from": "1.2.1",
        "until": "1.5.1",
        "summary": "AUTHOR-ONLY the keeper is found out",
        "synopsis": "The keeper is tested.",
        "threads": "The keeper's debt",
        "facts_to_establish": "fact_03",
        "facts_to_plant": "fact_04",
        "request_key": "act-two",
    });
    let mut dry = act.clone();
    dry["dry_run"] = json!(true);
    let previewed = author_tool(&session, "plan_save", dry);
    assert_eq!(
        (previewed["changed"].clone(), previewed["created"].clone()),
        (json!(true), json!(true))
    );
    let count = |s: &AgentSession| {
        author_tool(s, "plan_list", json!({}))["nodes"]
            .as_array()
            .unwrap()
            .len()
    };
    assert_eq!(count(&session), CHAPTERS as usize, "a dry run planned");
    let saved = author_tool(&session, "plan_save", act.clone());
    let id = saved["node"]["id"].as_str().unwrap().to_string();
    assert_eq!(saved["changed"], json!(true));
    assert_eq!(saved["node"]["threads"][0]["title"], "The keeper's debt");
    assert_eq!(
        saved["node"]["facts_to_establish"][0]["label"],
        "Truename Vance · learned · secret-03"
    );
    // The same request again changes nothing and adds nothing.
    let again = author_tool(&session, "plan_save", act);
    assert_eq!(
        (again["changed"].clone(), again["node"]["id"].clone()),
        (json!(false), json!(id))
    );
    assert_eq!(count(&session), CHAPTERS as usize + 1);

    // A scene under it: a child node.
    let scene = author_tool(
        &session,
        "plan_save",
        json!({"label": "The confrontation", "from": "1.3.1", "until": "1.4.1", "parent": id, "summary": "She asks."}),
    );
    assert_eq!(scene["node"]["parent"], json!(id));
    // Without a key the same label at the same start is the same node.
    let same = author_tool(
        &session,
        "plan_save",
        json!({"label": "The confrontation", "from": "1.3.1", "parent": id}),
    );
    assert_eq!(
        (
            same["changed"].clone(),
            same["node"]["id"].clone(),
            same["node"]["until"].clone()
        ),
        (json!(false), scene["node"]["id"].clone(), json!("1.4.1"))
    );

    // Editing by id keeps what is not sent; an empty string clears.
    let edited = author_tool(
        &session,
        "plan_save",
        json!({"id": id, "status": "drafted", "until": "", "facts_to_plant": ""}),
    );
    assert_eq!(edited["node"]["status"], "drafted");
    assert_eq!(edited["node"]["until"], Value::Null);
    assert_eq!(edited["node"]["facts_to_plant"], json!([]));
    assert_eq!(
        edited["node"]["summary"],
        "AUTHOR-ONLY the keeper is found out"
    );
    assert_eq!(edited["node"]["threads"][0]["id"], json!(thread_id));

    // Refusals say what to do next, and change nothing.
    for (arguments, next) in [
        (json!({"label": "x"}), "from"),
        (json!({"from": "1.1.1"}), "label"),
        (json!({"id": "node_none", "status": "cut"}), "plan_list"),
        (
            json!({"label": "x", "from": "1.1.1", "parent": "node_none"}),
            "plan_list",
        ),
        (
            json!({"label": "x", "from": "1.1.1", "threads": "No such thread"}),
            "thread_list",
        ),
        (
            json!({"label": "x", "from": "1.1.1", "facts_to_establish": "fact_none"}),
            "canon_at",
        ),
        (
            json!({"label": "x", "from": "1.1.1", "status": "maybe"}),
            "planned",
        ),
        (
            json!({"label": "x", "from": "1.3.1", "until": "1.2.1"}),
            "Fix",
        ),
    ] {
        let (refused, is_error) = tool(&session, "plan_save", arguments.clone());
        assert!(
            is_error && refused["next"].as_str().unwrap().contains(next),
            "{arguments}: {refused}"
        );
    }
    assert_eq!(count(&session), CHAPTERS as usize + 2);

    // B-17: at 1.3.1 the chapter's own plan and the scene's node both
    // start latest; the chapter's ends first, so it is innermost.
    let here = author_tool(&session, "plan_context", json!({"at": "1.3.1"}));
    let labels: Vec<&str> = here["nodes"]
        .as_array()
        .unwrap()
        .iter()
        .map(|n| n["label"].as_str().unwrap())
        .collect();
    assert_eq!(
        labels,
        ["Plan of chapter 03", "The confrontation", "Act two"],
        "innermost first: latest start, then earliest end"
    );
    assert_eq!(here["nodes"][1]["summary"], "She asks.");
    let (refused, is_error) = tool(&session, "plan_context", json!({"at": "soon"}));
    assert!(is_error && refused["next"].as_str().unwrap().contains("1.3.1"));

    // A reader sees the synopsis, never the summary or the links, and
    // cannot ask past its bound or write.
    let reader = reader(&path, 3);
    let (seen, is_error) = tool(&reader, "plan_context", json!({"at": "1.3.1"}));
    assert!(!is_error, "{seen}");
    let text = seen.to_string();
    assert!(text.contains("The keeper is tested.") && !text.contains("AUTHOR-ONLY"));
    assert!(!text.contains("facts_to_establish") && !text.contains("summary"));
    let (refused, is_error) = tool(&reader, "plan_context", json!({"at": "1.9.1"}));
    assert!(
        is_error && refused["error"].as_str().unwrap().contains("`at`"),
        "{refused}"
    );
    let (refused, is_error) = tool(&reader, "plan_save", json!({"label": "x", "from": "1.1.1"}));
    assert!(is_error && refused["next"].as_str().unwrap().contains("author"));
}

/// The former React app's `planContext` tests "excludes a node at its end
/// (half-open span)", "an open-ended node covers every later position" and
/// "breaks ties by the greatest id".
#[test]
fn plan_context_is_half_open_and_breaks_ties_by_greatest_id() {
    let (_dir, path) = series();
    let session = author(&path);
    let save = |label: &str, from: &str, until: Option<&str>, key: &str| {
        let mut args = json!({"label": label, "from": from, "request_key": key});
        if let Some(until) = until {
            args["until"] = json!(until);
        }
        author_tool(&session, "plan_save", args)["node"]["id"]
            .as_str()
            .unwrap()
            .to_string()
    };
    save("Ends where it is asked", "1.2.1", Some("1.3.1"), "ends");
    save("Starts later", "1.4.1", None, "later");
    save("Open-ended", "1.1.1", None, "open");
    let twin_a = save("Twin", "1.3.1", Some("1.3.5"), "twin-a");
    let twin_b = save("Twin", "1.3.1", Some("1.3.5"), "twin-b");
    assert_ne!(twin_a, twin_b);

    let labels_at = |at: &str| -> Vec<(String, String)> {
        author_tool(&session, "plan_context", json!({"at": at}))["nodes"]
            .as_array()
            .unwrap()
            .iter()
            .map(|n| {
                (
                    n["label"].as_str().unwrap().to_string(),
                    n["id"].as_str().unwrap().to_string(),
                )
            })
            .collect()
    };
    let here = labels_at("1.3.1");
    let names: Vec<&str> = here.iter().map(|(label, _)| label.as_str()).collect();
    assert_eq!(
        names,
        ["Twin", "Twin", "Plan of chapter 03", "Open-ended"],
        "the node ending at 1.3.1 and the one starting later are left out"
    );
    let (greater, lesser) = if twin_a > twin_b {
        (twin_a, twin_b)
    } else {
        (twin_b, twin_a)
    };
    assert_eq!((here[0].1.clone(), here[1].1.clone()), (greater, lesser));

    // The open-ended node covers every later position.
    let late = labels_at("1.12.1");
    assert!(
        late.iter().any(|(label, _)| label == "Open-ended"),
        "{late:?}"
    );
    assert!(
        late.iter().any(|(label, _)| label == "Starts later"),
        "{late:?}"
    );
}

/// The former React app's `threadLifecycle` test "marks dropped without
/// discarding a recorded payoff". A reader still never sees the payoff of a
/// thread that is not paid.
#[test]
fn dropping_a_paid_thread_keeps_its_recorded_payoff() {
    let (_dir, path) = series();
    let session = author(&path);
    author_tool(
        &session,
        "thread_idea_add",
        json!({"title": "The keeper knows"}),
    );
    author_tool(
        &session,
        "thread_promote",
        json!({"thread": "The keeper knows", "opened_at": "1.1.1"}),
    );
    author_tool(
        &session,
        "thread_pay",
        json!({"thread": "The keeper knows", "paid_at": "1.4.1"}),
    );
    let dropped = author_tool(
        &session,
        "thread_drop",
        json!({"thread": "The keeper knows"}),
    );
    assert_eq!(dropped["thread"]["status"], "dropped");
    assert_eq!(dropped["thread"]["paid_at"], "1.4.1");
    let listed = author_tool(&session, "thread_list", json!({}));
    assert_eq!(listed["threads"][0]["paid_at"], "1.4.1");

    let (seen, is_error) = tool(&reader(&path, 9), "thread_list", json!({}));
    assert!(!is_error, "{seen}");
    for thread in seen["threads"].as_array().unwrap() {
        assert_eq!(thread["paid_at"], Value::Null, "{seen}");
    }
}

/// The removed Tauri test `exact_file_path_bytes_are_preserved_and_empty_args_refuse`
/// (issue #98): a path keeps leading and trailing spaces, which are legal in
/// a file name, and a path of only whitespace is refused.
#[test]
fn path_arguments_keep_their_exact_bytes_and_blank_ones_refuse() {
    let (dir, path) = series();
    let session = author(&path);
    // A leading space: Windows drops trailing ones from every file name.
    let out = dir.path().join(" kit with a leading space");
    let done = author_tool(
        &session,
        "kit_export",
        json!({"through_chapter": 3, "out": out.to_str().unwrap()}),
    );
    assert_eq!(done["changed"], json!(true), "{done}");
    assert!(out.is_dir(), "the folder is created with its exact name");
    assert!(!dir.path().join("kit with a leading space").exists());

    for (name, arguments) in [
        ("kit_export", json!({"through_chapter": 3, "out": "   "})),
        ("returns_import", json!({"path": " 	 "})),
        ("publish", json!({"format": "markdown", "out": "  "})),
    ] {
        let (refused, is_error) = tool(&session, name, arguments.clone());
        assert!(
            is_error && refused["next"].is_string(),
            "{name} {arguments}: {refused}"
        );
    }
}

// ---- B-34: voice phases -----------------------------------------------------

#[test]
fn a_voice_phase_has_a_span_and_a_card_and_a_reader_sees_only_its_own() {
    let (_dir, path) = series();
    let session = author(&path);
    let phase = json!({
        "entity": "ent_heroine",
        "label": "as the stranger",
        "from": "1.1.1",
        "until": "1.5.1",
        "description": "Guarded, clipped.",
        "personality": "wary",
        "mes_example": "<START>\n{{char}}: Who asks?",
        "system_prompt": "AUTHOR-ONLY voice direction",
        "request_key": "stranger-voice",
    });
    let mut dry = phase.clone();
    dry["dry_run"] = json!(true);
    let previewed = author_tool(&session, "voice_phase_save", dry);
    assert_eq!(previewed["changed"], json!(true));
    let list = |s: &AgentSession| author_tool(s, "voice_phase_list", json!({}))["phases"].clone();
    assert_eq!(list(&session), json!([]), "a dry run kept the phase");
    let saved = author_tool(&session, "voice_phase_save", phase.clone());
    let id = saved["phase"]["id"].as_str().unwrap().to_string();
    assert_eq!(saved["phase"]["card"]["name"], "Truename Vance");
    assert_eq!(saved["phase"]["card"]["personality"], "wary");
    assert_eq!(saved["phase"]["until"], "1.5.1");
    assert_eq!(
        author_tool(&session, "voice_phase_save", phase)["changed"],
        json!(false)
    );

    // A second phase from the reveal, open-ended.
    author_tool(
        &session,
        "voice_phase_save",
        json!({"entity": "ent_heroine", "label": "as herself", "from": "1.5.1", "description": "Warm, at last.", "examples_from_prose": true}),
    );
    assert_eq!(list(&session).as_array().unwrap().len(), 2);

    // An edit keeps what is not sent; an empty field leaves the card.
    let edited = author_tool(
        &session,
        "voice_phase_save",
        json!({"id": id, "personality": "", "scenario": "a harbour town"}),
    );
    let card = &edited["phase"]["card"];
    assert!(card.get("personality").is_none());
    assert_eq!(card["scenario"], "a harbour town");
    assert_eq!(card["description"], "Guarded, clipped.");

    for (arguments, next) in [
        (json!({"label": "x", "from": "1.1.1"}), "entity"),
        (json!({"entity": "ent_heroine", "from": "1.1.1"}), "label"),
        (json!({"entity": "ent_heroine", "label": "x"}), "from"),
        (
            json!({"entity": "nobody", "label": "x", "from": "1.1.1"}),
            "canon_at",
        ),
        (json!({"id": "phase_none"}), "voice_phase_list"),
        (
            json!({"entity": "ent_heroine", "label": "x", "from": "1.3.1", "until": "1.2.1"}),
            "Fix",
        ),
    ] {
        let (refused, is_error) = tool(&session, "voice_phase_save", arguments.clone());
        assert!(
            is_error && refused["next"].as_str().unwrap().contains(next),
            "{arguments}: {refused}"
        );
    }

    // A reader at chapter 3 sees the first phase, by the name it knows,
    // without the author's direction, and not the phase from the reveal.
    let reader = reader(&path, 3);
    let (seen, is_error) = tool(&reader, "voice_phase_list", json!({}));
    assert!(!is_error, "{seen}");
    let text = seen.to_string();
    assert_eq!(seen["phases"].as_array().unwrap().len(), 1, "{seen}");
    assert!(
        !text.contains("AUTHOR-ONLY") && !text.contains("as herself"),
        "{seen}"
    );
    assert!(!text.contains("Truename"), "the real name leaked: {seen}");
    assert!(seen["phases"][0]["entity_name"].is_string(), "{seen}");
    let (refused, is_error) = tool(
        &reader,
        "voice_phase_save",
        json!({"entity": "ent_heroine", "label": "x", "from": "1.1.1"}),
    );
    assert!(is_error && refused["next"].as_str().unwrap().contains("author"));
}

// ---- B-14, B-15: the Desk's sidebar and early names -------------------------

#[test]
fn the_desk_knows_who_is_here_and_which_names_come_too_early() {
    let (_dir, path) = series();
    let session = author(&path);
    let text = "Alias-02 met Truename Vance, then Alias-03 and Alias-03 again.";

    // B-15: every early mention, with the chapter that reveals the name.
    let found = author_tool(
        &session,
        "prose_early_names",
        json!({"at": "1.2.1", "text": text}),
    );
    let names: Vec<(String, Value, String)> = found["names"]
        .as_array()
        .unwrap()
        .iter()
        .map(|n| {
            let (s, e) = (
                n["byte_start"].as_u64().unwrap() as usize,
                n["byte_end"].as_u64().unwrap() as usize,
            );
            (
                text[s..e].to_string(),
                n["known_from"].clone(),
                n["reason"].as_str().unwrap().to_string(),
            )
        })
        .collect();
    assert_eq!(
        names
            .iter()
            .map(|(t, k, _)| (t.as_str(), k.clone()))
            .collect::<Vec<_>>(),
        [
            ("Truename Vance", json!("1.5.1")),
            ("Alias-03", json!("1.3.1")),
            ("Alias-03", json!("1.3.1")),
        ]
    );
    assert!(names[0].2.contains("until 1.5.1"), "{}", names[0].2);
    // At the reveal it is not early any more.
    let later = author_tool(
        &session,
        "prose_early_names",
        json!({"at": "1.5.1", "text": "Truename Vance."}),
    );
    assert_eq!(later["count"], 0);

    // B-14: the heroine, as the reader knows her at 1.2.1.
    let here = author_tool(&session, "canon_here", json!({"at": "1.2.1", "text": text}));
    let rows = here["entities"].as_array().unwrap();
    assert_eq!(rows.len(), 1, "{here}");
    let heroine = &rows[0];
    assert_eq!(heroine["met"], true);
    assert_eq!(heroine["known_as"], json!(["Alias-02", "Alias-01"]));
    let true_here = heroine["true_here"].to_string();
    assert!(true_here.contains("secret-01") && true_here.contains("secret-02"));
    assert!(
        !true_here.contains("secret-03"),
        "a later fact is true here: {true_here}"
    );
    let later_facts = heroine["later"].as_array().unwrap();
    assert_eq!(later_facts.len(), (CHAPTERS - 2) as usize);
    assert_eq!(later_facts[0]["revealed_at"], "1.3.1");
    // Prose that mentions nobody has nobody beside it.
    let empty = author_tool(
        &session,
        "canon_here",
        json!({"at": "1.2.1", "text": "Rain."}),
    );
    assert_eq!(empty["entities"], json!([]));

    // Both read the author's canon: a reader's session is refused.
    let reader = reader(&path, 2);
    for name in ["canon_here", "prose_early_names"] {
        let (refused, is_error) = tool(&reader, name, json!({"at": "1.1.1", "text": text}));
        assert!(
            is_error && refused["next"].as_str().unwrap().contains("author"),
            "{name}: {refused}"
        );
    }
}

// ---- B-33: Story Lines --------------------------------------------------------

#[test]
fn story_lines_draw_each_thread_across_the_chapters_with_shared_scenes() {
    let (_dir, path) = series();
    let session = author(&path);
    let mut ids = Vec::new();
    for (title, opened) in [("The keeper's debt", "1.2.1"), ("The lighthouse", "1.3.1")] {
        let idea = author_tool(&session, "thread_idea_add", json!({ "title": title }));
        let id = idea["thread"]["id"].as_str().unwrap().to_string();
        author_tool(
            &session,
            "thread_promote",
            json!({"thread": id, "opened_at": opened}),
        );
        ids.push(id);
    }
    // Both threads are touched in chapter 4's scene; the first is kept in 6.
    let scene = "1.4.1";
    for (quote, id) in [("Prose", &ids[0]), ("paragraph", &ids[1])] {
        author_tool(
            &session,
            "marker_add",
            json!({"scene": scene, "text": quote, "kind": "foreshadow", "thread": id}),
        );
    }
    author_tool(
        &session,
        "thread_pay",
        json!({"thread": ids[0], "paid_at": "1.6.1"}),
    );

    let lines = author_tool(&session, "story_lines", json!({}));
    assert_eq!(
        lines["columns"].as_array().unwrap().len(),
        CHAPTERS as usize
    );
    assert_eq!(lines["columns"][3]["label"], "ch 4");
    let titles: Vec<&str> = lines["threads"]
        .as_array()
        .unwrap()
        .iter()
        .map(|t| t["title"].as_str().unwrap())
        .collect();
    let keeper = titles
        .iter()
        .position(|t| *t == "The keeper's debt")
        .unwrap();
    let light = titles.iter().position(|t| *t == "The lighthouse").unwrap();
    assert_eq!(lines["threads"][keeper]["status"], "paid");
    let beats = lines["beats"].as_array().unwrap();
    let kinds = |thread: usize| -> Vec<(String, f64)> {
        beats
            .iter()
            .filter(|b| b["thread"] == json!(thread))
            .map(|b| {
                (
                    b["kind"].as_str().unwrap().to_string(),
                    b["at"].as_f64().unwrap(),
                )
            })
            .collect()
    };
    assert_eq!(
        kinds(keeper),
        [
            ("raised".to_string(), 1.0),
            ("beat".to_string(), 3.0),
            ("paid".to_string(), 5.0)
        ]
    );
    // The open thread runs on past the last chapter.
    let spans = lines["spans"].as_array().unwrap();
    assert!(spans
        .iter()
        .any(|s| s["thread"] == json!(light) && s["style"] == "continues"));
    // Chapter 4's scene carries both.
    let shared = lines["shared"].as_array().unwrap();
    assert_eq!(shared.len(), 1, "{lines}");
    assert_eq!(shared[0]["at"], 3.0);
    assert_eq!(shared[0]["threads"].as_array().unwrap().len(), 2);
    // Story words only.
    let text = lines.to_string().to_lowercase();
    for word in [
        "station", "track", "railway", "stop ", "junction", "terminus",
    ] {
        assert!(!text.contains(word), "railway word {word:?} in {text}");
    }

    // A reader at chapter 3 sees the map up to chapter 3, with nothing
    // the author planned or the check says.
    let reader = reader(&path, 3);
    let (seen, is_error) = tool(&reader, "story_lines", json!({}));
    assert!(!is_error, "{seen}");
    assert_eq!(seen["columns"].as_array().unwrap().len(), 3, "{seen}");
    assert!(seen["shared"].as_array().unwrap().is_empty());
}

// ---- X-04, Byron's side: a character's voice at every point --------------

/// The author defines a character's voice phases; a translator kit carries
/// each phase the bound reaches as a decided boundary with its card, never
/// the author's direction, never a phase past the bound, and nothing for
/// the translator's tool to infer from the text.
#[test]
fn a_translator_kit_carries_each_voice_phase_as_a_decided_boundary() {
    let (dir, path) = series();
    let session = author(&path);
    author_tool(
        &session,
        "voice_phase_save",
        json!({
            "entity": "ent_heroine", "label": "as the stranger", "from": "1.1.1", "until": "1.5.1",
            "personality": "wary", "mes_example": "<START>\n{{char}}: Who asks?",
            "system_prompt": "AUTHOR-ONLY voice direction",
        }),
    );
    author_tool(
        &session,
        "voice_phase_save",
        json!({
            "entity": "ent_heroine", "label": "as herself", "from": "1.5.1",
            "personality": "warm", "mes_example": "<START>\n{{char}}: I am home.",
        }),
    );
    let export = |chapter: u32| {
        let out = dir.path().join(format!("kit-through-{chapter}"));
        let done = author_tool(
            &session,
            "kit_export",
            json!({"scope": "translator", "through_chapter": chapter, "out": out.to_string_lossy()}),
        );
        assert_eq!(done["changed"], json!(true), "{done}");
        byron_formats::read_kit(&out).unwrap()
    };

    // Through chapter 3: only the first voice, cut at nothing it cannot see.
    let early = export(3);
    assert_eq!(early.phases.len(), 1, "{:?}", early.phases);
    let first = &early.phases[0];
    assert_eq!(first.phase.entity, "ent_heroine");
    assert_eq!(first.phase.from, "1.1.1");
    assert!(first.raw.contains("Who asks?"), "{}", first.raw);
    for leak in ["AUTHOR-ONLY", "I am home", "as herself", "Truename"] {
        assert!(!first.raw.contains(leak), "{leak:?} in {}", first.raw);
    }

    // Through chapter 6: both voices, the boundary between them decided by
    // the author at 1.5.1, each line of example dialogue in its own phase.
    let later = export(6);
    let phases: Vec<_> = later
        .phases
        .iter()
        .filter(|p| p.phase.entity == "ent_heroine")
        .collect();
    assert_eq!(phases.len(), 2, "{:?}", later.phases);
    let (a, b) = (&phases[0], &phases[1]);
    assert_eq!(a.phase.until.as_deref(), Some(b.phase.from.as_str()));
    assert_eq!(b.phase.from, "1.5.1");
    assert!(b.phase.until.is_none());
    assert!(a.raw.contains("Who asks?") && !a.raw.contains("I am home"));
    assert!(b.raw.contains("I am home") && !b.raw.contains("Who asks?"));
    assert!(phases.iter().all(|p| !p.raw.contains("AUTHOR-ONLY")));
}

/// PR #2: B-14 caret-level canon sidebar + unlinked alias candidate Link/Ignore,
/// and B-15 early-name fix (replace and reveal modes).
#[test]
fn b14_caret_alias_linking_and_b15_early_name_fix() {
    let (_dir, path) = series();
    let session = author(&path);
    // Reader session cannot call Author-only B-14/B-15/checker_rules/draft_list actions.
    let r = reader(&path, 3);
    for (name, args) in [
        ("canon_here", json!({"at": "1.2.1"})),
        ("canon_at_offset", json!({"at": "1.2.1", "caret": 0})),
        ("checker_rules", json!({})),
        ("draft_list", json!({})),
    ] {
        let (err, is_err) = tool(&r, name, args);
        assert!(is_err, "{name} should be refused for reader: {err}");
        assert!(err["error"].as_str().unwrap().contains("Author session"));
    }

    // Save prose with an unlinked capitalized alias candidate ("Captain Kestrel")
    // and an early name ("Truename Vance") at chapter 2 (revealed at chapter 5).
    let text = "In the quiet hall, Alias-01 spoke with Captain Kestrel about Truename Vance.";
    author_tool(
        &session,
        "scene_save",
        json!({"scene": "1.2.1", "text": text}),
    );

    // Caret positioned directly on Alias-01 focuses ent_heroine and surfaces Captain Kestrel as unlinked candidate.
    let caret = text.find("Alias-01").unwrap();
    let here = author_tool(
        &session,
        "canon_at_offset",
        json!({"at": "1.2.1", "caret": caret}),
    );
    assert_eq!(here["focused_entity"], json!("ent_heroine"));
    assert_eq!(here["entities"][0]["at_caret"], json!(true));
    let candidates: Vec<&str> = here["alias_candidates"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|c| c["text"].as_str())
        .collect();
    assert!(candidates.contains(&"Captain Kestrel"), "{candidates:?}");

    // Ignore Captain Kestrel -> disappears from alias_candidates; unignore restores it.
    let ignored = author_tool(&session, "alias_ignore", json!({"name": "Captain Kestrel"}));
    assert_eq!(ignored["changed"], json!(true));
    let here_after_ignore = author_tool(&session, "canon_here", json!({"at": "1.2.1"}));
    let c2: Vec<&str> = here_after_ignore["alias_candidates"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|c| c["text"].as_str())
        .collect();
    assert!(!c2.contains(&"Captain Kestrel"), "{c2:?}");

    // Link Captain Kestrel to ent_heroine -> clears ignore and records alias.
    let linked = author_tool(
        &session,
        "alias_link",
        json!({"entity": "ent_heroine", "name": "Captain Kestrel", "known_from": "1.2.1"}),
    );
    assert_eq!(linked["changed"], json!(true));
    assert_eq!(linked["linked"], json!(true));

    // Early name check reports Truename Vance with suggested_replacement.
    let early = author_tool(&session, "prose_early_names", json!({"at": "1.2.1"}));
    assert_eq!(early["count"], json!(1));
    assert_eq!(early["names"][0]["name"], json!("Truename Vance"));
    assert!(early["names"][0]["suggested_replacement"]
        .as_str()
        .is_some());

    // B-15 fix in replace mode swaps Truename Vance to the active alias ("Captain Kestrel" or "Alias-02").
    let dry = author_tool(
        &session,
        "early_name_fix",
        json!({"scene": "1.2.1", "name": "Truename Vance", "mode": "replace", "dry_run": true}),
    );
    assert_eq!(dry["changed"], json!(true));
    assert_eq!(dry["replacements"], json!(1));
    let fixed = author_tool(
        &session,
        "early_name_fix",
        json!({"scene": "1.2.1", "name": "Truename Vance", "mode": "replace"}),
    );
    assert_eq!(fixed["changed"], json!(true));
    assert_eq!(
        author_tool(&session, "prose_early_names", json!({"at": "1.2.1"}))["count"],
        json!(0)
    );

    // B-15 fix in reveal mode moves known_from earlier.
    author_tool(
        &session,
        "scene_save",
        json!({"scene": "1.2.1", "text": "She whispered Alias-09 in the dark."}),
    );
    let revealed = author_tool(
        &session,
        "early_name_fix",
        json!({"scene": "1.2.1", "name": "Alias-09", "mode": "reveal"}),
    );
    assert_eq!(revealed["changed"], json!(true));
    assert_eq!(revealed["known_from"], json!("1.2.1"));
    assert_eq!(
        author_tool(&session, "prose_early_names", json!({"at": "1.2.1"}))["count"],
        json!(0)
    );
}

/// PR #2: lower #137 gaps — CRUD for facts/markers/notes/aliases/plans,
/// provenance back to authored, checker rule toggles + apply fix, waiting
/// markers across scenes, enriched story_lines, and draft discard.
#[test]
fn ship_adjacent_crud_checker_toggles_and_draft_discard() {
    let (dir, path) = series();
    let journal = std::sync::Arc::new(byron_studio::journal::DraftJournal::open(
        dir.path().join("drafts"),
    ));
    let session = author(&path).with_journal(std::sync::Arc::clone(&journal));

    // Note edit & delete.
    let added = author_tool(&session, "note_add", json!({"body": "First draft idea"}));
    let note_id = added["note"]["id"].as_str().unwrap().to_string();
    let edited = author_tool(
        &session,
        "note_edit",
        json!({"id": note_id, "body": "Refined draft idea"}),
    );
    assert_eq!(edited["changed"], json!(true));
    assert_eq!(edited["note"]["body"], json!("Refined draft idea"));
    let deleted = author_tool(&session, "note_delete", json!({"id": note_id}));
    assert_eq!(deleted["changed"], json!(true));
    assert_eq!(
        author_tool(&session, "note_delete", json!({"id": note_id}))["changed"],
        json!(false)
    );

    // Marker edit, delete, and marker_waiting_all across scenes.
    author_tool(
        &session,
        "marker_add",
        json!({"scene": "1.1.1", "kind": "foreshadow", "text": "marker-01", "note": "clue"}),
    );
    let mlist = author_tool(&session, "marker_list", json!({"scene": "1.1.1"}));
    let mid = mlist["markers"][0]["id"].as_str().unwrap().to_string();
    let medited = author_tool(
        &session,
        "marker_edit",
        json!({"id": mid, "kind": "motif", "note": "updated clue", "note_visibility": "translator"}),
    );
    assert_eq!(medited["changed"], json!(true));
    assert_eq!(medited["marker"]["kind"], json!("motif"));
    // Rewrite scene 1.1.1 so the marker becomes waiting, then check marker_waiting_all.
    author_tool(
        &session,
        "scene_save",
        json!({"scene": "1.1.1", "text": "Completely rewritten opening paragraph."}),
    );
    let waiting = author_tool(&session, "marker_waiting_all", json!({}));
    assert_eq!(waiting["count"], json!(1));
    assert_eq!(waiting["waiting"][0]["scene_title"], json!("Scene 01"));
    // Add another marker and delete it directly.
    author_tool(
        &session,
        "marker_add",
        json!({"scene": "1.1.1", "kind": "note", "text": "rewritten"}),
    );
    let mlist2 = author_tool(&session, "marker_list", json!({"scene": "1.1.1"}));
    let mid2 = mlist2["markers"][0]["id"].as_str().unwrap().to_string();
    assert_eq!(
        author_tool(&session, "marker_delete", json!({"id": mid2}))["changed"],
        json!(true)
    );

    // Provenance back to authored + delete fact.
    let imp = author_tool(
        &session,
        "canon_record_fact",
        json!({"subject": "ent_heroine", "predicate": "title", "object": "Envoy", "true_from": "1.1.1", "source": "lorebook.json", "confidence": "proposed"}),
    );
    let fid = imp["fact"]["id"].as_str().unwrap().to_string();
    let prov = author_tool(
        &session,
        "canon_set_provenance",
        json!({"fact": fid, "provenance": "author", "confidence": "asserted"}),
    );
    assert_eq!(prov["changed"], json!(true));
    assert_eq!(prov["fact"]["provenance"], json!("author"));
    assert_eq!(prov["fact"]["confidence"], json!("asserted"));
    assert_eq!(
        author_tool(&session, "canon_delete_fact", json!({"id": fid}))["changed"],
        json!(true)
    );
    assert_eq!(
        author_tool(&session, "canon_delete_fact", json!({"id": fid}))["changed"],
        json!(false)
    );

    // Alias delete.
    assert_eq!(
        author_tool(
            &session,
            "alias_delete",
            json!({"entity": "ent_heroine", "name": "Alias-12"})
        )["changed"],
        json!(true)
    );

    // Plan reorder and delete.
    let reordered = author_tool(&session, "plan_reorder", json!({"ids": "node_02,node_01"}));
    assert_eq!(reordered["changed"], json!(true));
    assert_eq!(
        author_tool(&session, "plan_delete", json!({"id": "node_12"}))["changed"],
        json!(true)
    );

    // Checker rule toggles & apply_fix.
    author_tool(
        &session,
        "scene_save",
        json!({"scene": "1.1.1", "text": "Early mention of Truename Vance here."}),
    );
    let check_all = author_tool(&session, "continuity_check", json!({}));
    let early_finding = check_all["findings"]
        .as_array()
        .unwrap()
        .iter()
        .find(|f| f["rule"] == "early_reveal")
        .expect("expected early_reveal finding");
    let finding_id = early_finding["id"].as_str().unwrap().to_string();

    // Disabling early_reveal hides it from continuity_check.
    author_tool(
        &session,
        "checker_set_rule",
        json!({"rule": "early_reveal", "enabled": false}),
    );
    let rules = author_tool(&session, "checker_rules", json!({}));
    assert!(rules["rules"]
        .as_array()
        .unwrap()
        .iter()
        .any(|r| r["id"] == "early_reveal" && r["enabled"] == false));
    let check_skipped = author_tool(&session, "continuity_check", json!({}));
    assert!(!check_skipped["findings"]
        .as_array()
        .unwrap()
        .iter()
        .any(|f| f["rule"] == "early_reveal"));

    // Re-enable and apply fix.
    author_tool(
        &session,
        "checker_set_rule",
        json!({"rule": "early_reveal", "enabled": true}),
    );
    let applied = author_tool(
        &session,
        "checker_apply_fix",
        json!({"finding": finding_id, "mode": "replace"}),
    );
    assert_eq!(applied["changed"], json!(true));

    // Story lines enriched data (bands, writing_position, load_bearing, notes).
    let lines = author_tool(&session, "story_lines", json!({}));
    assert!(lines["bands"].as_array().is_some());
    assert!(lines["writing_position"]["at"].is_number());
    let r_lines = tool(&reader(&path, 4), "story_lines", json!({})).0;
    assert!(r_lines["kit_bound"]["position"].is_string());

    // Draft list & discard using isolated tempdir journal.
    let scenes = author_tool(&session, "prose_read", json!({}));
    let first_scene = byron_studio::StudioProject::open(&path)
        .unwrap()
        .snapshot()
        .unwrap()
        .scenes[0]
        .id
        .clone();
    assert!(!scenes["chunks"].as_array().unwrap().is_empty());
    journal
        .record(&path, &first_scene, "Unsaved crash draft", "old", 0)
        .unwrap();
    let dlist = author_tool(&session, "draft_list", json!({}));
    assert_eq!(dlist["count"], json!(1));
    assert_eq!(dlist["drafts"][0]["scene_id"], json!(first_scene));
    let discarded = author_tool(&session, "draft_discard", json!({"scene": first_scene}));
    assert_eq!(discarded["changed"], json!(true));
    assert_eq!(
        author_tool(&session, "draft_list", json!({}))["count"],
        json!(0)
    );
}

/// PR #3: B-09 series_overview, B-11 chapter_new, B-19 chapter_finish,
/// B-36 unified queue_list / queue_act, B-26 retcon stale flagging,
/// B-25 backfill_plan / backfill_step, and #71 plan_expand / plan_collapse /
/// plan_synopsise.
#[test]
fn pr3_ux_workflow_actions_and_planner_operations() {
    let (_dir, path) = series();
    let session = author(&path);

    // B-09: series_overview reports writing position, word counts, queue counts.
    let overview = author_tool(&session, "series_overview", json!({}));
    assert_eq!(overview["title"], json!("The Series"));
    assert_eq!(overview["counts"]["chapters"], json!(CHAPTERS));
    assert!(overview["counts"]["words"].as_u64().unwrap() > 0);
    assert_eq!(overview["writing_position"]["chapter"], json!(CHAPTERS));

    // Reader overview sees only chapters up to its bound and no author-only fields.
    let r_ov = tool(&reader(&path, 3), "series_overview", json!({})).0;
    assert_eq!(r_ov["counts"]["chapters"], json!(3));
    assert!(r_ov.get("overdue_threads").is_none());

    // B-11: chapter_new atomically creates chapter 13 plan node + first scene.
    let dry_ch = author_tool(
        &session,
        "chapter_new",
        json!({"title": "The Crossing", "dry_run": true}),
    );
    assert_eq!(dry_ch["changed"], json!(true));
    assert_eq!(dry_ch["chapter"], json!(13));
    let new_ch = author_tool(
        &session,
        "chapter_new",
        json!({"title": "The Crossing", "summary": "Heroine confronts the harbor."}),
    );
    assert_eq!(new_ch["changed"], json!(true));
    assert_eq!(new_ch["position"], json!("1.13.1"));
    // Repeating with same explicit chapter is idempotent.
    let repeat_ch = author_tool(
        &session,
        "chapter_new",
        json!({"chapter": 13, "title": "The Crossing"}),
    );
    assert_eq!(repeat_ch["changed"], json!(false));

    // Save prose in chapter 13 and run B-19 chapter_finish.
    author_tool(
        &session,
        "scene_save",
        json!({"scene": "1.13.1", "text": "Truename Vance stood on the pier."}),
    );
    let fin = author_tool(&session, "chapter_finish", json!({"chapter": 13}));
    assert_eq!(fin["chapter"], json!(13));
    assert_eq!(
        fin["checkpoint_prompt"]["suggested_message"],
        json!("Finished chapter 13")
    );

    // B-26 / #47: Retconning fact_01 flags dependent facts & chunks -> visible in queue_list -> dismiss via queue_act.
    let retcon = author_tool(
        &session,
        "canon_record_fact",
        json!({
            "id": "fact_01",
            "subject": "ent_heroine",
            "predicate": "learned",
            "object": "retconned-secret-01",
            "true_from": "1.1.1",
            "revealed_at": "1.1.1"
        }),
    );
    assert_eq!(retcon["changed"], json!(true));
    assert!(!retcon["flagged_stale"]["facts"]
        .as_array()
        .unwrap()
        .is_empty());

    // B-36: Unified triage queue surfaces stale_review items and dismisses via queue_act.
    let q = author_tool(&session, "queue_list", json!({"kind": "stale_review"}));
    assert!(q["counts"]["stale_review"].as_u64().unwrap() > 0);
    let stale_id = q["items"][0]["id"].as_str().unwrap().to_string();
    let dismissed = author_tool(
        &session,
        "queue_act",
        json!({"kind": "stale_review", "id": stale_id, "action": "dismiss"}),
    );
    assert_eq!(dismissed["changed"], json!(true));

    // B-25 / #70: backfill_plan & backfill_step walk chapter by chapter with progress.
    let bp = author_tool(&session, "backfill_plan", json!({"budget_tokens": 500}));
    assert_eq!(bp["chapters_done"], json!(0));
    assert_eq!(bp["next_chapter"], json!("1.1"));
    let step = author_tool(&session, "backfill_step", json!({"max_chapters": 2}));
    assert_eq!(step["changed"], json!(true));
    assert_eq!(step["chapters_done"], json!(2));

    // #71: plan_expand, plan_collapse, and reveal-gated plan_synopsise.
    let plan_id = new_ch["plan_node"].as_str().unwrap().to_string();
    let expanded = author_tool(
        &session,
        "plan_expand",
        json!({"id": plan_id, "labels": "Setup, Confrontation, Departure"}),
    );
    assert_eq!(expanded["changed"], json!(true));
    assert_eq!(expanded["children"].as_array().unwrap().len(), 3);

    let collapsed = author_tool(&session, "plan_collapse", json!({"id": plan_id}));
    assert_eq!(collapsed["changed"], json!(true));
    assert_eq!(collapsed["collapsed_children"], json!(3));

    // plan_synopsise on node_01 (chapter 1, BEFORE Truename Vance is revealed at ch 5!)
    // MUST gate "Truename Vance" into the generic name "the stranger"!
    let syn = author_tool(
        &session,
        "plan_synopsise",
        json!({"id": "node_01", "text": "Truename Vance arrives in secret."}),
    );
    assert_eq!(syn["changed"], json!(true));
    let syn_text = syn["synopsis"].as_str().unwrap();
    assert!(
        !syn_text.contains("Truename Vance"),
        "spoiler leaked into synopsis: {syn_text}"
    );
    assert!(
        syn_text.contains("the stranger"),
        "expected genericised name: {syn_text}"
    );
}

// ---- B-50: multi-writer studio canon bundles ------------------------------

#[test]
fn studio_bundle_actions_share_canon_without_private_notes_and_are_idempotent() {
    let (dir, path) = series();
    let session = author(&path);
    author_tool(
        &session,
        "note_add",
        json!({"body": "PRIVATE-STUDIO-NOTEBOOK-91"}),
    );
    author_tool(
        &session,
        "marker_add",
        json!({
            "scene": "1.8.1",
            "kind": "note",
            "text": "marker-08",
            "note": "PRIVATE-STUDIO-AUTHOR-MARKER-91"
        }),
    );
    let out = dir.path().join("studio-bundle.json");
    let exported = author_tool(
        &session,
        "studio_bundle_export",
        json!({"out": out.to_string_lossy(), "writer_id": "writer-a"}),
    );
    assert_eq!(exported["changed"], json!(true), "{exported}");
    assert_eq!(exported["writer_id"], json!("writer-a"));
    assert_eq!(exported["counts"]["facts"], json!(CHAPTERS));
    let raw = std::fs::read_to_string(&out).unwrap();
    assert!(!raw.contains("PRIVATE-STUDIO-NOTEBOOK-91"), "{raw}");
    assert!(!raw.contains("PRIVATE-STUDIO-AUTHOR-MARKER-91"), "{raw}");
    assert!(!raw.contains("AUTHOR-ONLY"), "{raw}");

    let inspected = author_tool(
        &session,
        "studio_bundle_inspect",
        json!({"path": out.to_string_lossy()}),
    );
    assert_eq!(inspected["valid"], json!(true), "{inspected}");
    assert_eq!(inspected["writer_id"], json!("writer-a"));
    assert_eq!(inspected["counts"]["facts"], json!(CHAPTERS));

    let target_dir = tempfile::tempdir().unwrap();
    let target_path = target_dir.path().join("writer-b.byron");
    StudioProject::create(&target_path, "Writer B", "original").unwrap();
    let target = author(&target_path);
    let imported = author_tool(
        &target,
        "studio_bundle_import",
        json!({"path": out.to_string_lossy()}),
    );
    assert_eq!(imported["changed"], json!(true), "{imported}");
    assert_eq!(imported["conflict_policy"], json!("flag_review"));
    assert_eq!(imported["counts"]["facts"], json!(CHAPTERS));
    assert!(
        author_tool(&target, "canon_at", json!({}))["facts"]
            .as_array()
            .unwrap()
            .len()
            >= CHAPTERS as usize
    );
    assert_eq!(
        author_tool(&target, "note_list", json!({}))["notes"],
        json!([]),
        "writer A's notebook never arrives"
    );
    let again = author_tool(
        &target,
        "studio_bundle_import",
        json!({"path": out.to_string_lossy()}),
    );
    assert_eq!(again["changed"], json!(false), "{again}");
    assert_eq!(again["writes"], json!(0), "{again}");

    let dry_out = dir.path().join("writer-b-dry-run.json");
    let dry = author_tool(
        &target,
        "studio_bundle_export",
        json!({"out": dry_out.to_string_lossy(), "dry_run": true}),
    );
    assert_eq!(dry["dry_run"], json!(true), "{dry}");
    assert_eq!(dry["changed"], json!(true), "{dry}");
    assert!(!dry_out.exists(), "a dry run wrote a bundle");
}

#[test]
fn studio_fact_conflicts_accept_or_dismiss_without_synthetic_canon() {
    use byron_core::Store;

    fn write_conflict_bundle(path: &std::path::Path) {
        let source = Store::open_memory().unwrap();
        source
            .upsert_entity(&Entity {
                id: EntityId::from_string("ent_heroine"),
                kind: EntityKind::Character,
                canonical: "Truename Vance".into(),
                notes: String::new(),
            })
            .unwrap();
        source
            .insert_fact(&Fact {
                id: FactId::from_string("fact_01"),
                subject: EntityId::from_string("ent_heroine"),
                predicate: "learned".into(),
                object: FactObject::Literal("source tide".into()),
                true_from: Position::new(1, 1, 1),
                true_until: None,
                revealed_at: Position::new(1, 1, 1),
                known_by: vec![],
                provenance: Provenance::Author,
                confidence: Confidence::Asserted,
                note: String::new(),
                when: None,
            })
            .unwrap();
        byron_formats::studio::export_studio_bundle(&source, path, "writer-a", false).unwrap();
    }

    let fact_in = |session: &AgentSession| {
        author_tool(session, "canon_at", json!({}))["facts"]
            .as_array()
            .unwrap()
            .iter()
            .find(|fact| fact["id"] == "fact_01")
            .cloned()
            .unwrap()
    };
    let conflict_item = |session: &AgentSession| {
        author_tool(session, "queue_list", json!({"kind": "studio_conflict"}))["items"]
            .as_array()
            .unwrap()
            .iter()
            .find(|item| item["detail"]["kind"] == "fact" && item["detail"]["id"] == "fact_01")
            .cloned()
            .unwrap()
    };

    let (dir, path) = series();
    let bundle = dir.path().join("fact-conflict.json");
    write_conflict_bundle(&bundle);
    let session = author(&path);
    let imported = author_tool(
        &session,
        "studio_bundle_import",
        json!({"path": bundle.to_string_lossy()}),
    );
    assert_eq!(imported["changed"], json!(true), "{imported}");
    assert!(fact_in(&session)["predicate"]
        .as_str()
        .is_some_and(|predicate| !predicate.starts_with("studio_conflict:")));

    let item = conflict_item(&session);
    assert_eq!(item["actions"], json!(["accept", "dismiss"]));
    assert!(item["detail"]["local"].is_object());
    assert!(item["detail"]["incoming"].is_object());

    let dry = author_tool(
        &session,
        "queue_act",
        json!({"kind": "studio_conflict", "id": item["id"], "action": "accept", "dry_run": true}),
    );
    assert_eq!(dry["changed"], json!(true), "{dry}");
    assert_eq!(fact_in(&session)["object"], json!({"literal": "secret-01"}));

    let accepted = author_tool(
        &session,
        "queue_act",
        json!({"kind": "studio_conflict", "id": item["id"], "action": "accept"}),
    );
    assert_eq!(accepted["action"], json!("accepted"), "{accepted}");
    let fact = fact_in(&session);
    assert_eq!(fact["object"], json!({"literal": "source tide"}));
    assert_eq!(fact["note"], json!("AUTHOR-ONLY citation 01"));
    assert_eq!(
        author_tool(&session, "queue_list", json!({"kind": "studio_conflict"}))["counts"]
            ["studio_conflict"],
        json!(0)
    );

    let (_dismiss_dir, dismiss_path) = series();
    let dismiss_session = author(&dismiss_path);
    author_tool(
        &dismiss_session,
        "studio_bundle_import",
        json!({"path": bundle.to_string_lossy()}),
    );
    let dismiss_item = conflict_item(&dismiss_session);
    let dismissed = author_tool(
        &dismiss_session,
        "queue_act",
        json!({"kind": "studio_conflict", "id": dismiss_item["id"], "action": "dismiss"}),
    );
    assert_eq!(dismissed["action"], json!("dismissed"), "{dismissed}");
    let fact = fact_in(&dismiss_session);
    assert_eq!(fact["object"], json!({"literal": "secret-01"}));
    assert_eq!(fact["note"], json!("AUTHOR-ONLY citation 01"));
}

#[test]
fn marker_notes_are_author_only_until_promoted_to_a_translator_kit() {
    let (dir, path) = series();
    let session = author(&path);
    let text = "The lamp was lit. Nobody saw the lamp go out.";
    author_tool(
        &session,
        "scene_save",
        json!({"scene": "1.8.1", "text": text}),
    );
    author_tool(
        &session,
        "marker_add",
        json!({
            "scene": "1.8.1",
            "kind": "foreshadow",
            "text": "lamp",
            "occurrence": 1,
            "note": "MARKER-AUTHOR-ONLY-59"
        }),
    );
    let listed = author_tool(&session, "marker_list", json!({"scene": "1.8.1"}));
    assert_eq!(
        listed["markers"][0]["note_visibility"],
        json!("author"),
        "{listed}"
    );
    let marker_id = listed["markers"][0]["id"].as_str().unwrap().to_string();

    let first_kit = dir.path().join("kit-before.byron");
    let first = author_tool(
        &session,
        "kit_export",
        json!({"through_chapter": 8, "out": first_kit.to_string_lossy()}),
    );
    assert_eq!(first["changed"], json!(true), "{first}");
    let kit = byron_formats::read_kit(&first_kit).unwrap();
    assert!(kit
        .markers
        .iter()
        .all(|marker| !marker.note.contains("MARKER-AUTHOR-ONLY-59")));

    let promoted = author_tool(
        &session,
        "marker_edit",
        json!({"id": marker_id, "note_visibility": "translator"}),
    );
    assert_eq!(promoted["changed"], json!(true), "{promoted}");
    assert_eq!(
        promoted["marker"]["note_visibility"],
        json!("translator"),
        "{promoted}"
    );

    let second_kit = dir.path().join("kit-after.byron");
    let second = author_tool(
        &session,
        "kit_export",
        json!({"through_chapter": 8, "out": second_kit.to_string_lossy()}),
    );
    assert_eq!(second["changed"], json!(true), "{second}");
    let kit = byron_formats::read_kit(&second_kit).unwrap();
    assert!(kit
        .markers
        .iter()
        .any(|marker| marker.note.contains("MARKER-AUTHOR-ONLY-59")));
}
