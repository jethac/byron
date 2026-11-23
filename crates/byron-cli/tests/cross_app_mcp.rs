//! A-05: one agent drives the kit round trip across both apps, through
//! nothing but their MCP servers. Byron is `byron mcp`; Housecat is
//! `housecat-headless --db <scratch> mcp`. Each cross-app journey is one
//! scenario here:
//!
//! - X-01 Hand my translator a kit.
//! - X-02 Ask the author a question.
//! - X-03 Update the translator after a retcon.
//!
//! The test needs a built Housecat, so it is ignored unless asked for:
//!
//! ```text
//! HOUSECAT_HEADLESS=<path to housecat-headless> \
//!   cargo test -p byron-cli --test cross_app_mcp -- --ignored
//! ```

use std::io::{BufRead, BufReader, Write};
use std::path::Path;
use std::process::{Child, ChildStdin, ChildStdout, Command, Stdio};

use serde_json::{json, Value};

/// What a reader does not know at the kit's bound, and the author's private
/// note. None of it may reach the translator's side.
const HIDDEN: [&str; 3] = ["Duke", "PRIVATE-SOURCE", "letter from the palace"];

struct Server {
    name: &'static str,
    child: Child,
    stdin: ChildStdin,
    stdout: BufReader<ChildStdout>,
    next_id: u64,
    /// Every line the server wrote, so a scenario can search all of it.
    transcript: String,
}

impl Server {
    fn start(name: &'static str, mut command: Command) -> Self {
        let mut child = command
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .unwrap_or_else(|e| panic!("start the {name} MCP server: {e}"));
        let mut server = Self {
            name,
            stdin: child.stdin.take().unwrap(),
            stdout: BufReader::new(child.stdout.take().unwrap()),
            child,
            next_id: 0,
            transcript: String::new(),
        };
        let hello = server.request(
            "initialize",
            json!({
                "protocolVersion": "2025-06-18",
                "capabilities": {},
                "clientInfo": {"name": "cross-app-test", "version": "0"}
            }),
        );
        assert!(
            hello["result"]["capabilities"]["tools"].is_object(),
            "{name} did not offer tools: {hello}"
        );
        server
    }

    fn request(&mut self, method: &str, params: Value) -> Value {
        self.next_id += 1;
        let id = self.next_id;
        let message = json!({"jsonrpc": "2.0", "id": id, "method": method, "params": params});
        writeln!(self.stdin, "{message}").unwrap();
        self.stdin.flush().unwrap();
        let mut line = String::new();
        let read = self.stdout.read_line(&mut line).unwrap();
        assert!(read > 0, "{} closed its output on {method}", self.name);
        self.transcript.push_str(&line);
        // Nothing but JSON-RPC may appear on stdout.
        let reply: Value = serde_json::from_str(&line).unwrap_or_else(|e| {
            panic!(
                "{} wrote something that is not JSON-RPC: {e}: {line}",
                self.name
            )
        });
        assert_eq!(reply["id"], json!(id), "{} answered out of turn", self.name);
        reply
    }

    /// Call a tool; returns its result as JSON and whether it failed.
    fn call(&mut self, tool: &str, arguments: Value) -> (Value, bool) {
        let reply = self.request("tools/call", json!({"name": tool, "arguments": arguments}));
        let result = &reply["result"];
        assert!(
            result.is_object(),
            "{} {tool}: no result: {reply}",
            self.name
        );
        let failed = result["isError"] == json!(true);
        let value = if result["structuredContent"].is_object() {
            result["structuredContent"].clone()
        } else {
            let text = result["content"][0]["text"].as_str().unwrap_or_default();
            serde_json::from_str(text).unwrap_or_else(|_| json!({ "text": text }))
        };
        (value, failed)
    }

    fn ok(&mut self, tool: &str, arguments: Value) -> Value {
        let (value, failed) = self.call(tool, arguments.clone());
        assert!(!failed, "{} {tool} {arguments} failed: {value}", self.name);
        value
    }

    fn tools(&mut self) -> Vec<String> {
        let reply = self.request("tools/list", json!({}));
        reply["result"]["tools"]
            .as_array()
            .unwrap()
            .iter()
            .map(|t| t["name"].as_str().unwrap().to_string())
            .collect()
    }
}

impl Drop for Server {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

fn text(path: &Path) -> String {
    path.to_str().unwrap().to_string()
}

#[test]
#[ignore = "needs HOUSECAT_HEADLESS=<path to a built housecat-headless>"]
fn an_agent_drives_the_kit_round_trip_across_both_apps() {
    let housecat_bin = std::env::var("HOUSECAT_HEADLESS")
        .expect("set HOUSECAT_HEADLESS to a built housecat-headless");
    assert!(
        Path::new(&housecat_bin).is_file(),
        "HOUSECAT_HEADLESS does not name a file: {housecat_bin}"
    );
    let dir = tempfile::tempdir().unwrap();
    let at = |name: &str| dir.path().join(name);
    let book = at("book.byron");

    // The author's side starts with `byron do`, the same registry as the
    // server, because a server needs a project to open.
    let created = Command::new(env!("CARGO_BIN_EXE_byron"))
        .args(["do", "project_create", "--args"])
        .arg(json!({"path": text(&book), "title": "The Book"}).to_string())
        .output()
        .unwrap();
    assert!(created.status.success(), "{created:?}");

    let mut byron = {
        let mut command = Command::new(env!("CARGO_BIN_EXE_byron"));
        command
            .args(["mcp", "--scope", "author", "--project"])
            .arg(&book);
        Server::start("byron", command)
    };
    let mut housecat = {
        let mut command = Command::new(&housecat_bin);
        command.arg("--db").arg(at("housecat.db")).arg("mcp");
        Server::start("housecat", command)
    };

    // The tools this journey is named for exist on each side.
    let byron_tools = byron.tools();
    for tool in [
        "kit_export",
        "kit_diff",
        "returns_import",
        "returns_list",
        "returns_decide",
    ] {
        assert!(byron_tools.iter().any(|t| t == tool), "byron lacks {tool}");
    }
    let housecat_tools = housecat.tools();
    for tool in [
        "kit_import",
        "kit_diff",
        "kit_note_add",
        "kit_note_list",
        "returns_export",
    ] {
        assert!(
            housecat_tools.iter().any(|t| t == tool),
            "housecat lacks {tool}"
        );
    }

    // The story: three chapters, a secret the reader learns in the third.
    for (chapter, title, prose) in [
        (1, "Arrival", "Mara arrived at the harbour."),
        (2, "The harbour", "The harbour was full."),
        (
            3,
            "The letter",
            "A letter from the palace named Mara as the Duke's daughter.",
        ),
    ] {
        byron.ok(
            "scene_add",
            json!({"title": title, "chapter": chapter, "scene": 1}),
        );
        byron.ok(
            "scene_save",
            json!({"scene": format!("1.{chapter}.1"), "text": prose}),
        );
    }
    let mara = byron.ok("canon_record_entity", json!({"name": "Mara"}))["id"]
        .as_str()
        .unwrap()
        .to_string();
    byron.ok(
        "canon_record_alias",
        json!({"entity": mara, "name": "Mara", "known_from": "1.1.1"}),
    );
    let rank = byron.ok(
        "canon_record_fact",
        json!({"subject": mara, "predicate": "rank", "object": "cadet", "true_from": "1.1.1"}),
    )["fact"]["id"]
        .as_str()
        .unwrap()
        .to_string();
    byron.ok(
        "canon_record_fact",
        json!({
            "subject": mara, "predicate": "parent", "object": "the Duke",
            "true_from": "1.1.1", "revealed_at": "1.3.1", "note": "PRIVATE-SOURCE"
        }),
    );
    let canon_before = byron.ok("canon_at", json!({}));

    // ---- X-01 Hand my translator a kit ---------------------------------
    let (kit_1, kit_2) = (at("kit-1"), at("kit-2"));
    let dry = byron.ok(
        "kit_export",
        json!({"through_chapter": 2, "out": text(&kit_1), "dry_run": true}),
    );
    assert_eq!(dry["dry_run"], json!(true));
    assert!(!kit_1.exists(), "a dry run wrote the kit");
    let exported = byron.ok(
        "kit_export",
        json!({"through_chapter": 2, "out": text(&kit_1)}),
    );
    assert_eq!(
        (
            exported["exported"]["chunks"].clone(),
            exported["exported"]["facts"].clone()
        ),
        (json!(2), json!(1)),
        "two chapters of prose and the one fact a reader knows: {exported}"
    );

    let project = housecat.ok(
        "project_create",
        json!({
            "name": "The Book", "source_lang": "en", "target_lang": "ja",
            "path": text(&at("housecat-project"))
        }),
    )["id"]
        .as_str()
        .unwrap()
        .to_string();
    let seen_before_import = housecat.transcript.len();
    let dry = housecat.ok(
        "kit_import",
        json!({"project_id": project, "path": text(&kit_1), "dry_run": true}),
    );
    assert_eq!(dry["dry_run"], json!(true));
    assert_eq!(
        housecat.ok("kit_list", json!({"project_id": project}))["count"],
        json!(0),
        "a dry run imported the kit"
    );
    let imported = housecat.ok(
        "kit_import",
        json!({"project_id": project, "path": text(&kit_1)}),
    );
    assert_eq!(imported["changed"], json!(true));
    let kit_id = imported["kit_id"].as_str().unwrap().to_string();
    assert_eq!(
        (
            imported["segments"].clone(),
            imported["facts"].clone(),
            imported["glossary_entries"].clone()
        ),
        (json!(2), json!(1), json!(1)),
        "the translator has both chapters, the fact and the name: {imported}"
    );
    let again = housecat.ok(
        "kit_import",
        json!({"project_id": project, "path": text(&kit_1)}),
    );
    assert_eq!(
        (again["changed"].clone(), again["kit_id"].clone()),
        (json!(false), json!(kit_id)),
        "importing the same kit twice is importing it once"
    );

    // Everything the translator can read back stays inside the bound.
    let segments = housecat.ok("segment_list", json!({"project_id": project, "limit": 50}));
    let glossary = housecat.ok(
        "glossary_entries",
        json!({"glossary_id": imported["glossary_id"]}),
    );
    assert!(
        glossary.to_string().contains("Mara"),
        "the name is in the translator's glossary: {glossary}"
    );
    let seen = &housecat.transcript[seen_before_import..];
    assert!(seen.contains("The harbour was full."), "{segments}");
    for hidden in HIDDEN {
        assert!(
            !seen.contains(hidden),
            "the translator's side shows {hidden:?}, which a reader does not know at chapter 2"
        );
    }

    // ---- X-02 Ask the author a question --------------------------------
    // The agent finds what to ask about through Housecat's own tools: the
    // kit's segments with their Byron chunk ids, and its fact records.
    let kit_segments = housecat.ok("kit_segment_list", json!({"kit_id": kit_id}));
    let kit_segments = kit_segments["segments"]
        .as_array()
        .unwrap_or_else(|| panic!("kit_segment_list: {kit_segments}"))
        .clone();
    assert_eq!(kit_segments.len(), 2, "{kit_segments:?}");
    let harbour = kit_segments
        .iter()
        .find(|s| s["position"] == json!("1.2.1.1"))
        .unwrap_or_else(|| panic!("no segment at 1.2.1.1 in {kit_segments:?}"))
        .clone();
    let harbour_id = harbour["segment_id"].as_str().unwrap().to_string();
    let harbour_chunk = harbour["chunk_id"].as_str().unwrap().to_string();
    let records = housecat.ok("kit_record_list", json!({"kit_id": kit_id}));
    let fact_ids: Vec<&str> = records["records"]
        .as_array()
        .unwrap_or_else(|| panic!("kit_record_list: {records}"))
        .iter()
        .filter(|r| r["kind"] == json!("fact"))
        .map(|r| r["id"].as_str().unwrap())
        .collect();
    assert_eq!(
        fact_ids,
        [rank.as_str()],
        "the translator's side knows the one fact, by Byron's id"
    );

    let ask = json!({"kit_id": kit_id, "text": "Full of what?", "segment_id": harbour_id});
    let mut dry = ask.clone();
    dry["dry_run"] = json!(true);
    housecat.ok("kit_note_add", dry);
    assert_eq!(
        housecat.ok("kit_note_list", json!({"project_id": project}))["count"],
        json!(0),
        "a dry run added a note"
    );
    housecat.ok("kit_note_add", ask.clone());
    housecat.ok("kit_note_add", ask);
    housecat.ok(
        "kit_note_add",
        json!({"kit_id": kit_id, "text": "Is cadet a rank or a year?", "fact": rank}),
    );
    assert_eq!(
        housecat.ok("kit_note_list", json!({"project_id": project}))["count"],
        json!(2),
        "the same question asked twice is one note"
    );
    let (refused, failed) = housecat.call(
        "returns_export",
        json!({"kit_id": kit_id, "out": text(&book.join("returns.jsonl"))}),
    );
    assert!(
        failed && !book.join("returns.jsonl").exists(),
        "Housecat wrote into the author's project: {refused}"
    );
    let returns = at("returns.jsonl");
    let sent = housecat.ok(
        "returns_export",
        json!({"kit_id": kit_id, "out": text(&returns)}),
    );
    assert_eq!(
        (
            sent["notes"].clone(),
            sent["fact_notes"].clone(),
            sent["chunk_notes"].clone()
        ),
        (json!(2), json!(1), json!(1)),
        "{sent}"
    );
    let returns_path = sent["path"].as_str().unwrap().to_string();

    let dry = byron.ok(
        "returns_import",
        json!({"path": returns_path, "dry_run": true}),
    );
    assert_eq!(dry["imported"], json!(2));
    assert_eq!(
        byron.ok("returns_list", json!({}))["notes"],
        json!([]),
        "a dry run imported the notes"
    );
    let landed = byron.ok("returns_import", json!({"path": returns_path}));
    assert_eq!(
        (landed["imported"].clone(), landed["duplicates"].clone()),
        (json!(2), json!(0))
    );
    // Sent again, and exported again: still two notes, each once.
    housecat.ok(
        "returns_export",
        json!({"kit_id": kit_id, "out": text(&returns)}),
    );
    let repeat = byron.ok("returns_import", json!({"path": returns_path}));
    assert_eq!(
        (
            repeat["changed"].clone(),
            repeat["imported"].clone(),
            repeat["duplicates"].clone()
        ),
        (json!(false), json!(0), json!(2))
    );
    let queue = byron.ok("returns_list", json!({}));
    let notes = queue["notes"].as_array().unwrap();
    assert_eq!(notes.len(), 2, "{queue}");
    for wanted in ["Full of what?", "Is cadet a rank or a year?"] {
        let note = notes
            .iter()
            .find(|n| n["note"] == json!(wanted))
            .unwrap_or_else(|| panic!("{wanted:?} is not in the queue: {queue}"));
        assert_eq!(
            (note["target_status"].clone(), note["decision"].clone()),
            (json!("verified"), Value::Null),
            "{note}"
        );
    }
    assert_eq!(
        byron.ok("canon_at", json!({})),
        canon_before,
        "a translator's notes changed canon"
    );

    // ---- X-03 Update the translator after a retcon ---------------------
    // The translator delivers both segments; the author then answers the
    // question by rewriting the harbour scene, and sends a second kit.
    for (n, segment) in kit_segments.iter().enumerate() {
        let id = segment["segment_id"].as_str().unwrap();
        let current = housecat.ok("segment_get", json!({"id": id}));
        housecat.ok(
            "segment_update",
            json!({
                "id": id,
                "target": format!("訳文 {n}"),
                "status": "translated",
                "expected_revision": current["current"]["revision"],
                "operation_id": format!("00000000-0000-4000-8000-00000000000{n}")
            }),
        );
    }
    let harbour_note = notes
        .iter()
        .find(|n| n["note"] == json!("Full of what?"))
        .unwrap()["id"]
        .clone();
    byron.ok(
        "scene_save",
        json!({"scene": "1.2.1", "text": "The harbour was full of grey ships."}),
    );
    assert_eq!(
        byron.ok(
            "returns_decide",
            json!({"id": harbour_note, "decision": "resolve"})
        )["changed"],
        json!(true)
    );
    byron.ok(
        "kit_export",
        json!({"through_chapter": 2, "out": text(&kit_2)}),
    );

    // Both sides name the same change and the same chunk.
    let authors = byron.ok(
        "kit_diff",
        json!({"old": text(&kit_1), "new": text(&kit_2)}),
    );
    assert_eq!(
        authors["changes"],
        json!([{"change": "~", "table": "prose", "id": "prose/book-01/ch-000002/scene-0001.md"}])
    );
    let gone: Vec<&str> = authors["affected_chunks"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|c| c["in_new_kit"] == json!(false))
        .map(|c| c["chunk"].as_str().unwrap())
        .collect();
    assert_eq!(
        gone,
        [harbour_chunk.as_str()],
        "the chunk Byron reports gone is the one Housecat bound the segment to: {authors}"
    );

    let translators = housecat.ok("kit_diff", json!({"kit_id": kit_id, "new": text(&kit_2)}));
    assert_eq!(
        translators["affected_delivered"],
        json!([harbour_id]),
        "exactly the one delivered segment the rewrite touches: {translators}"
    );
    let affected = translators["affected"].as_array().unwrap();
    assert_eq!(
        affected.len(),
        1,
        "the untouched chapter is not listed: {translators}"
    );
    assert_eq!(
        (
            affected[0]["segment_id"].clone(),
            affected[0]["chunk_id"].clone(),
            affected[0]["position"].clone(),
            affected[0]["delivered"].clone()
        ),
        (
            json!(harbour_id),
            json!(gone[0]),
            json!("1.2.1.1"),
            json!(true)
        ),
        "{translators}"
    );

    // The author's queue now says the passage the note pointed at is gone,
    // and the fact note still matches.
    let queue = byron.ok("returns_list", json!({}));
    let status = |wanted: &str| {
        queue["notes"]
            .as_array()
            .unwrap()
            .iter()
            .find(|n| n["note"] == json!(wanted))
            .unwrap()["target_status"]
            .clone()
    };
    assert_eq!(status("Full of what?"), json!("missing"));
    assert_eq!(status("Is cadet a rank or a year?"), json!("verified"));

    // Nothing hidden crossed over at any point of the trip.
    for hidden in HIDDEN {
        assert!(
            !housecat.transcript[seen_before_import..].contains(hidden),
            "the translator's side shows {hidden:?}"
        );
    }
}
