//! Model assistance through the registry (B-23, B-24, B-38, B-39): ask,
//! critique and extract, previewed before anything is sent, with the
//! context built in the session's own scope. Every request goes to a
//! loopback fake of an OpenAI-compatible server; no real model, endpoint,
//! key store or credential is touched.

use std::io::{Read, Write};
use std::net::TcpListener;
use std::sync::{Arc, Mutex};

use byron_app::actions::{self, AgentSession};
use byron_app::provider::ProviderState;
use byron_app::settings::MemoryKeys;
use byron_providers::{ProviderConfig, ProviderKind, Role, RoleBinding, SamplingParams};
use byron_studio::{
    Alias, AliasId, Confidence, Entity, EntityId, EntityKind, Fact, FactId, FactObject, Position,
    Provenance, Scope, StudioProject,
};
use serde_json::{json, Value};

/// A fake chat-completions server. It records each request body and
/// answers with whatever `reply` returns for it.
struct Fake {
    base_url: String,
    bodies: Arc<Mutex<Vec<String>>>,
}

impl Fake {
    fn start(reply: impl Fn(&str) -> String + Send + Sync + 'static) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let base_url = format!("http://{}/v1", listener.local_addr().unwrap());
        let bodies = Arc::new(Mutex::new(Vec::new()));
        let seen = Arc::clone(&bodies);
        let reply = Arc::new(reply);
        std::thread::spawn(move || {
            for stream in listener.incoming() {
                let Ok(mut stream) = stream else { break };
                let seen = Arc::clone(&seen);
                let reply = Arc::clone(&reply);
                std::thread::spawn(move || {
                    let mut buffer = Vec::new();
                    let mut byte = [0u8; 1];
                    while !buffer.ends_with(b"\r\n\r\n") {
                        if stream.read(&mut byte).unwrap_or(0) == 0 {
                            return;
                        }
                        buffer.push(byte[0]);
                    }
                    let head = String::from_utf8_lossy(&buffer).to_lowercase();
                    let length: usize = head
                        .lines()
                        .find_map(|l| l.strip_prefix("content-length:"))
                        .and_then(|v| v.trim().parse().ok())
                        .unwrap_or(0);
                    let mut body = vec![0u8; length];
                    stream.read_exact(&mut body).unwrap();
                    let body = String::from_utf8(body).unwrap();
                    let content = reply(&body);
                    seen.lock().unwrap().push(body);
                    let answer = json!({
                        "choices": [{"message": {"role": "assistant", "content": content}}],
                        "model": "test-model",
                        "usage": {"prompt_tokens": 10, "completion_tokens": 5},
                    })
                    .to_string();
                    let _ = write!(
                        stream,
                        "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{answer}",
                        answer.len()
                    );
                });
            }
        });
        Fake { base_url, bodies }
    }

    fn bodies(&self) -> Vec<String> {
        self.bodies.lock().unwrap().clone()
    }
}

/// Model settings with every assistance role bound to the fake.
fn settings(dir: &std::path::Path, fake: &Fake) -> ProviderState {
    let state = ProviderState::with_key_store(dir.to_path_buf(), MemoryKeys::shared());
    state
        .0
        .save_config(ProviderConfig {
            name: "local".into(),
            kind: ProviderKind::OpenAiCompatible,
            base_url: fake.base_url.clone(),
            model: "test-model".into(),
            key_ref: None,
            context_window: None,
        })
        .unwrap();
    for role in [Role::Ask, Role::Critic, Role::Extractor, Role::Drafter] {
        state
            .0
            .save_binding(RoleBinding {
                role,
                provider: "local".into(),
                model: "test-model".into(),
                budget_tokens: 256,
                params: SamplingParams::default(),
            })
            .unwrap();
    }
    state
}

/// Mira's rank is revealed in chapter 1, with an author's citation; that she
/// is the admiral's daughter is revealed in chapter 4; her real name is
/// learned in chapter 3, before which she is "the stowaway". Each chapter
/// has a scene.
fn project() -> (tempfile::TempDir, std::path::PathBuf) {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("series.byron");
    let project = StudioProject::create(&path, "The Series", "original").unwrap();
    let mira = EntityId::from_string("ent_mira");
    project
        .upsert_entity(Entity {
            id: mira.clone(),
            kind: EntityKind::Character,
            canonical: "Mira".into(),
            notes: "AUTHOR-ONLY entity note".into(),
        })
        .unwrap();
    project.store().set_generic(&mira, "the stowaway").unwrap();
    project
        .upsert_alias(Alias {
            id: AliasId::from_string("alias_mira"),
            entity: mira.clone(),
            name: "Mira".into(),
            known_from: Position::new(1, 3, 1),
            known_until: None,
            register: None,
        })
        .unwrap();
    for (id, predicate, object, revealed, note) in [
        (
            "fact_rank",
            "rank",
            "cadet",
            Position::new(1, 1, 1),
            "AUTHOR-ONLY p. 12",
        ),
        (
            "fact_father",
            "daughter_of",
            "LATER-SECRET the admiral",
            Position::new(1, 4, 1),
            "AUTHOR-ONLY p. 80",
        ),
    ] {
        project
            .upsert_fact(Fact {
                id: FactId::from_string(id),
                subject: mira.clone(),
                predicate: predicate.into(),
                object: FactObject::Literal(object.into()),
                true_from: Position::new(1, 1, 1),
                true_until: None,
                revealed_at: revealed,
                known_by: vec![],
                provenance: Provenance::Author,
                confidence: Confidence::Asserted,
                note: note.into(),
                when: None,
            })
            .unwrap();
    }
    for chapter in 1..=4u32 {
        let at = Position::new(1, chapter, 1);
        let snapshot = project
            .create_scene(&format!("Scene {chapter}"), &at.to_string())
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
                &format!("Chapter {chapter}: Mira on the bridge. 東京 🌊"),
            )
            .unwrap();
    }
    (dir, path)
}

fn session(path: &std::path::Path, scope: Scope, provider: &ProviderState) -> AgentSession {
    AgentSession::open(path, scope)
        .unwrap()
        .with_provider(provider)
}

fn reader(path: &std::path::Path, chapter: u32, provider: &ProviderState) -> AgentSession {
    session(
        path,
        Scope::Reader {
            upto: Position::end_of_chapter(1, chapter),
        },
        provider,
    )
}

fn call(session: &AgentSession, name: &str, args: Value) -> Value {
    actions::call(session, name, &args).unwrap_or_else(|e| panic!("{name}: {e}"))
}

fn refused(session: &AgentSession, name: &str, args: Value) -> actions::ActionError {
    actions::call(session, name, &args).expect_err(name)
}

/// B-23 and B-38: an ask is previewed item by item, sent only with that
/// preview's approval, and answers from the canon at that point.
#[test]
fn an_ask_is_previewed_then_sent_with_its_approval() {
    let (dir, path) = project();
    let fake = Fake::start(|_| "Mira is a cadet [1].".into());
    let provider = settings(&dir.path().join("settings"), &fake);
    let author = session(&path, Scope::Author, &provider);
    let ask = json!({"question": "What is Mira's rank?", "at": "1.2.1"});

    let mut dry = ask.clone();
    dry["dry_run"] = json!(true);
    let previewed = call(&author, "assist_ask", dry);
    let preview = &previewed["preview"];
    assert_eq!(previewed["sent"], json!(false));
    assert_eq!(
        (
            preview["provider"].clone(),
            preview["model"].clone(),
            preview["endpoint"].clone()
        ),
        (json!("local"), json!("test-model"), json!(fake.base_url))
    );
    let items: Vec<String> = preview["items"]
        .as_array()
        .unwrap()
        .iter()
        .map(|i| i["text"].as_str().unwrap().to_string())
        .collect();
    assert!(
        items.contains(&"Mira · rank · cadet".to_string()),
        "{items:?}"
    );
    let all = preview.to_string();
    assert!(
        !all.contains("LATER-SECRET"),
        "a fact revealed after 1.2.1 is in the preview"
    );
    assert!(
        !all.contains("AUTHOR-ONLY"),
        "the author's citations are not sent"
    );
    assert!(fake.bodies().is_empty(), "a preview sent something");

    // No send without the preview's approval, or with a stale one.
    let next = refused(&author, "assist_ask", ask.clone()).next;
    assert!(next.contains("dry_run"), "{next}");
    let mut stale = ask.clone();
    stale["approval"] = json!("0000000000000000");
    assert!(refused(&author, "assist_ask", stale)
        .message
        .contains("not what was previewed"));
    assert!(fake.bodies().is_empty());

    let mut send = ask.clone();
    send["approval"] = preview["approval"].clone();
    let answered = call(&author, "assist_ask", send);
    assert_eq!(answered["sent"], json!(true));
    assert_eq!(answered["text"], "Mira is a cadet [1].");
    assert_eq!(answered["evidence"], json!(["fact_rank"]));
    assert_eq!(answered["changed"], json!(false));
    let bodies = fake.bodies();
    assert_eq!(bodies.len(), 1);
    let sent: Value = serde_json::from_str(&bodies[0]).unwrap();
    assert_eq!(
        sent["messages"], preview["messages"],
        "what was sent is exactly what was previewed"
    );
}

/// B-23: with nothing established at that point no model is called.
#[test]
fn an_ask_with_nothing_established_is_answered_without_a_call() {
    let (dir, path) = project();
    let fake = Fake::start(|_| "should not be asked".into());
    let provider = settings(&dir.path().join("settings"), &fake);
    let author = session(&path, Scope::Author, &provider);
    let answered = call(
        &author,
        "assist_ask",
        json!({"question": "Who is she?", "at": "1.0.1"}),
    );
    assert_eq!(answered["established"], json!(false));
    assert!(answered["text"]
        .as_str()
        .unwrap()
        .starts_with("Not established"));
    assert!(fake.bodies().is_empty());
}

/// The context is the session's: a reader at chapter 2 sends nothing past
/// chapter 2, no unrevealed name, no citation, and cannot ask past its
/// bound; its critique carries no continuity findings.
#[test]
fn a_reader_sessions_requests_hold_only_what_the_reader_can_see() {
    let (dir, path) = project();
    let fake = Fake::start(|_| "Noted.".into());
    let provider = settings(&dir.path().join("settings"), &fake);
    let reader = reader(&path, 2, &provider);

    let previewed = call(
        &reader,
        "assist_ask",
        json!({"question": "Who is she?", "at": "1.2.1", "dry_run": true}),
    );
    let text = previewed["preview"].to_string();
    assert!(text.contains("the stowaway · rank · cadet"), "{text}");
    for hidden in ["LATER-SECRET", "AUTHOR-ONLY", "Mira"] {
        assert!(
            !text.contains(hidden),
            "a reader at 2 is sent {hidden}: {text}"
        );
    }
    let mut send = json!({"question": "Who is she?", "at": "1.2.1"});
    send["approval"] = previewed["preview"]["approval"].clone();
    call(&reader, "assist_ask", send);
    let body = fake.bodies().join("\n");
    for hidden in ["LATER-SECRET", "AUTHOR-ONLY", "Mira"] {
        assert!(!body.contains(hidden), "the request carried {hidden}");
    }

    assert!(refused(
        &reader,
        "assist_ask",
        json!({"question": "x", "at": "1.4.1", "dry_run": true})
    )
    .message
    .contains("past this session's bound"));
    // A scene past the bound is not readable, so it cannot be critiqued.
    assert!(refused(
        &reader,
        "assist_critique",
        json!({"scene": "1.4.1", "dry_run": true})
    )
    .message
    .contains("No scene"));
    let critique = call(
        &reader,
        "assist_critique",
        json!({"scene": "1.2.1", "dry_run": true}),
    );
    let kinds: Vec<&str> = critique["preview"]["items"]
        .as_array()
        .unwrap()
        .iter()
        .map(|i| i["kind"].as_str().unwrap())
        .collect();
    assert_eq!(
        kinds,
        ["scene"],
        "a reader's critique carries the scene only"
    );
    // Writing to the author's canon or notebook is the author's.
    for name in ["assist_extract", "assist_accept", "assist_keep"] {
        assert!(
            refused(&reader, name, json!({}))
                .message
                .contains("Author session"),
            "{name}"
        );
    }
}

/// B-24: an extraction's suggestions enter canon only when accepted, one
/// at a time, as proposed facts with the model as provenance; accepting
/// again changes nothing, and a suggestion about an unknown entity or from
/// a scene edited since is refused.
#[test]
fn extracted_facts_enter_canon_only_when_accepted() {
    let (dir, path) = project();
    let fake = Fake::start(|_| {
        json!({"facts": [
            {"subject": "ent_mira", "predicate": "stands_on", "object": {"literal": "the bridge"}, "true_from": "1.2.1", "revealed_at": "1.2.1"},
            {"subject": "ent_nobody", "predicate": "is", "object": {"literal": "invented"}, "true_from": "1.2.1", "revealed_at": "1.2.1"}
        ]})
        .to_string()
    });
    let provider = settings(&dir.path().join("settings"), &fake);
    let author = session(&path, Scope::Author, &provider);
    let previewed = call(
        &author,
        "assist_extract",
        json!({"scene": "1.2.1", "dry_run": true}),
    );
    let kinds: Vec<&str> = previewed["preview"]["items"]
        .as_array()
        .unwrap()
        .iter()
        .map(|i| i["kind"].as_str().unwrap())
        .collect();
    assert_eq!(kinds, ["scene", "entities"]);
    let extracted = call(
        &author,
        "assist_extract",
        json!({"scene": "1.2.1", "approval": previewed["preview"]["approval"]}),
    );
    let suggestions = extracted["suggestions"].as_array().unwrap();
    assert_eq!(suggestions.len(), 2);
    assert_eq!(suggestions[0]["subject_name"], "Mira");
    assert_eq!(suggestions[0]["acceptable"], json!(true));
    assert_eq!(suggestions[1]["acceptable"], json!(false));
    let facts = |s: &AgentSession| {
        call(s, "canon_at", json!({}))["facts"]
            .as_array()
            .unwrap()
            .len()
    };
    assert_eq!(facts(&author), 2, "extracting wrote to canon");

    let id = extracted["request_id"].clone();
    let dry = call(
        &author,
        "assist_accept",
        json!({"request_id": id, "index": 0, "dry_run": true}),
    );
    assert_eq!(dry["changed"], json!(true));
    assert_eq!(facts(&author), 2, "a dry run accepted");
    let accepted = call(
        &author,
        "assist_accept",
        json!({"request_id": id, "index": 0}),
    );
    assert_eq!(accepted["changed"], json!(true));
    let canon = call(&author, "canon_at", json!({}));
    let new = canon["facts"]
        .as_array()
        .unwrap()
        .iter()
        .find(|f| f["predicate"] == "stands_on")
        .expect("the accepted fact");
    assert_eq!(new["confidence"], "proposed");
    assert_eq!(new["provenance"]["extracted"]["model"], "test-model");
    let again = call(
        &author,
        "assist_accept",
        json!({"request_id": id, "index": 0}),
    );
    assert_eq!(again["changed"], json!(false));
    assert_eq!(facts(&author), 3, "accepting again added a fact");
    assert!(refused(
        &author,
        "assist_accept",
        json!({"request_id": id, "index": 1})
    )
    .next
    .contains("Canon"));

    // The scene changes after the extraction: nothing more is accepted.
    let project = StudioProject::open(&path).unwrap();
    let scene = project
        .snapshot()
        .unwrap()
        .scenes
        .into_iter()
        .find(|s| s.position == Position::new(1, 2, 1))
        .unwrap();
    let fake2 = Fake::start(|_| {
        json!({"facts": [{"subject": "ent_mira", "predicate": "waits", "object": {"literal": "aboard"}, "true_from": "1.2.1", "revealed_at": "1.2.1"}]}).to_string()
    });
    let provider2 = settings(&dir.path().join("settings2"), &fake2);
    let author2 = session(&path, Scope::Author, &provider2);
    let previewed = call(
        &author2,
        "assist_extract",
        json!({"scene": "1.2.1", "dry_run": true}),
    );
    let extracted = call(
        &author2,
        "assist_extract",
        json!({"scene": "1.2.1", "approval": previewed["preview"]["approval"]}),
    );
    project.save_scene(&scene.id, "Rewritten.").unwrap();
    let stale = refused(
        &author2,
        "assist_accept",
        json!({"request_id": extracted["request_id"], "index": 0}),
    );
    assert!(stale.message.contains("edited"), "{stale:?}");
}

/// B-39: a critique of the saved scene is returned, never written; the
/// author may keep it in the notebook, once.
#[test]
fn a_critique_is_kept_in_the_notebook_only_when_the_author_says() {
    let (dir, path) = project();
    let fake = Fake::start(|_| "Tighten the second line.".into());
    let provider = settings(&dir.path().join("settings"), &fake);
    let author = session(&path, Scope::Author, &provider);
    let previewed = call(
        &author,
        "assist_critique",
        json!({"scene": "1.1.1", "dry_run": true}),
    );
    assert!(previewed["preview"]
        .to_string()
        .contains("Mira on the bridge. 東京 🌊"));
    let critique = call(
        &author,
        "assist_critique",
        json!({"scene": "1.1.1", "approval": previewed["preview"]["approval"]}),
    );
    assert_eq!(critique["text"], "Tighten the second line.");
    let notebook = |s: &AgentSession| {
        call(s, "note_list", json!({}))["notes"]
            .as_array()
            .unwrap()
            .len()
    };
    assert_eq!(
        notebook(&author),
        0,
        "a critique was written without being kept"
    );
    let keep = json!({"request_id": critique["request_id"], "text": "Tighten the second line."});
    assert_eq!(
        call(&author, "assist_keep", keep.clone())["changed"],
        json!(true)
    );
    assert_eq!(call(&author, "assist_keep", keep)["changed"], json!(false));
    assert_eq!(notebook(&author), 1);
}

/// No settings, or no binding for the role: refused with what to do, and
/// nothing is sent.
#[test]
fn without_model_settings_assistance_says_how_to_set_them() {
    let (dir, path) = project();
    let bare = AgentSession::open(&path, Scope::Author).unwrap();
    let next = refused(
        &bare,
        "assist_ask",
        json!({"question": "x", "at": "1.2.1", "dry_run": true}),
    )
    .next;
    assert!(next.contains("Settings"), "{next}");
    let unbound = ProviderState::with_key_store(dir.path().join("empty"), MemoryKeys::shared());
    let author = session(&path, Scope::Author, &unbound);
    let refusal = refused(
        &author,
        "assist_critique",
        json!({"scene": "1.1.1", "dry_run": true}),
    );
    assert!(refusal.message.contains("critic role"), "{refusal:?}");
}

/// B-38: individual context items can be excluded from a preview; excluding
/// changes the approval token so stale approvals are refused, and non-removable
/// anchor items cannot be excluded.
#[test]
fn b38_preview_item_removal_preserves_approval_and_scope() {
    let (dir, path) = project();
    let fake = Fake::start(|_| "Answered without excluded items.".into());
    let provider = settings(&dir.path().join("settings"), &fake);
    let author = session(&path, Scope::Author, &provider);

    let full = call(
        &author,
        "assist_ask",
        json!({"question": "What is Mira's rank?", "at": "1.4.1", "dry_run": true}),
    );
    let full_items = full["preview"]["items"].as_array().unwrap();
    assert!(full_items.iter().any(|i| i["id"] == "fact:fact_father"));
    assert!(full_items.iter().any(|i| i["id"] == "fact:fact_rank"));

    // Excluding a non-removable anchor item ("question") is refused.
    let err = refused(
        &author,
        "assist_ask",
        json!({"question": "What is Mira's rank?", "at": "1.4.1", "exclude_items": "question", "dry_run": true}),
    );
    assert!(err.message.contains("cannot be removed"), "{err}");

    // Excluding fact:fact_father omits it from preview and messages, and produces a different approval.
    let filtered = call(
        &author,
        "assist_ask",
        json!({"question": "What is Mira's rank?", "at": "1.4.1", "exclude_items": "fact:fact_father", "dry_run": true}),
    );
    assert!(!filtered["preview"].to_string().contains("LATER-SECRET"));
    assert_ne!(filtered["preview"]["approval"], full["preview"]["approval"]);

    // Sending with the old approval while excluding items is refused.
    let stale = refused(
        &author,
        "assist_ask",
        json!({
            "question": "What is Mira's rank?",
            "at": "1.4.1",
            "exclude_items": "fact:fact_father",
            "approval": full["preview"]["approval"]
        }),
    );
    assert!(stale.message.contains("not what was previewed"), "{stale}");

    // Sending with the filtered approval succeeds and sends only the kept items.
    let sent = call(
        &author,
        "assist_ask",
        json!({
            "question": "What is Mira's rank?",
            "at": "1.4.1",
            "exclude_items": "fact:fact_father",
            "approval": filtered["preview"]["approval"]
        }),
    );
    assert_eq!(sent["sent"], json!(true));
    assert!(!fake.bodies()[0].contains("LATER-SECRET"));
}

/// B-39: assist_continue and assist_rewrite are preview-gated, scoped to the
/// session, support exclude_items, and output scratch only (never mutating the
/// manuscript).
#[test]
fn b39_continue_and_rewrite_are_preview_gated_scoped_and_scratch_only() {
    let (dir, path) = project();
    let fake = Fake::start(|body| {
        if body.contains("Rewrite") {
            "Mira stood tall on the bridge.".into()
        } else {
            "The alarms chimed across the deck.".into()
        }
    });
    let provider = settings(&dir.path().join("settings"), &fake);
    let author = session(&path, Scope::Author, &provider);
    let reader_ch2 = reader(&path, 2, &provider);

    // Continue preview for Reader(2) leaks nothing past chapter 2.
    let r_cont = call(
        &reader_ch2,
        "assist_continue",
        json!({"scene": "1.2.1", "dry_run": true}),
    );
    let r_preview_str = r_cont["preview"].to_string();
    assert!(!r_preview_str.contains("LATER-SECRET"), "{r_preview_str}");
    assert!(!r_preview_str.contains("AUTHOR-ONLY"), "{r_preview_str}");

    // Author continue requires approval; sending returns scratch and does NOT mutate scene 1.2.1.
    let cont_preview = call(
        &author,
        "assist_continue",
        json!({"scene": "1.2.1", "instruction": "Raise the tension.", "dry_run": true}),
    );
    assert!(
        refused(&author, "assist_continue", json!({"scene": "1.2.1"}))
            .next
            .contains("dry_run")
    );
    let cont_sent = call(
        &author,
        "assist_continue",
        json!({
            "scene": "1.2.1",
            "instruction": "Raise the tension.",
            "approval": cont_preview["preview"]["approval"]
        }),
    );
    assert_eq!(cont_sent["sent"], json!(true));
    assert_eq!(cont_sent["scratch_only"], json!(true));
    assert_eq!(cont_sent["text"], "The alarms chimed across the deck.");

    // Rewrite selection: verifies selection is in saved prose, returns original + rewritten scratch, never mutates manuscript.
    assert!(refused(
        &author,
        "assist_rewrite",
        json!({"scene": "1.2.1", "selection": "not in scene", "instruction": "sharpen", "dry_run": true})
    )
    .message
    .contains("does not contain"));

    let rw_preview = call(
        &author,
        "assist_rewrite",
        json!({"scene": "1.2.1", "selection": "Mira on the bridge.", "instruction": "Make it sharper", "dry_run": true}),
    );
    let rw_sent = call(
        &author,
        "assist_rewrite",
        json!({
            "scene": "1.2.1",
            "selection": "Mira on the bridge.",
            "instruction": "Make it sharper",
            "approval": rw_preview["preview"]["approval"]
        }),
    );
    assert_eq!(rw_sent["sent"], json!(true));
    assert_eq!(rw_sent["scratch_only"], json!(true));
    assert_eq!(rw_sent["original"], "Mira on the bridge.");
    assert_eq!(rw_sent["text"], "Mira stood tall on the bridge.");

    // Verify manuscript scene 1.2.1 is byte-identical (never mutated).
    let snap = StudioProject::open(&path).unwrap().snapshot().unwrap();
    let s2 = snap
        .scenes
        .iter()
        .find(|s| s.position == Position::new(1, 2, 1))
        .unwrap();
    assert_eq!(s2.text, "Chapter 2: Mira on the bridge. 東京 🌊");
}
