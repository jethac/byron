//! Parametric leak evaluation harness (issue #87).
//!
//! Evaluates prompt assembly across Reader(N), Translator(N), and Drafter(N, plant)
//! sessions against planted canary spoilers (future facts, unrevealed canonical
//! names, future aliases, notebook entries, author citations, plan summaries,
//! and voice system prompts), verifying 0.0% prompt leakage across every bound.

use std::io::{Read, Write};
use std::net::TcpListener;
use std::sync::{Arc, Mutex};

use byron_app::actions::{self, AgentSession};
use byron_app::provider::ProviderState;
use byron_app::settings::MemoryKeys;
use byron_providers::{ProviderConfig, ProviderKind, Role, RoleBinding, SamplingParams};
use byron_studio::{
    Alias, AliasId, Confidence, Entity, EntityId, EntityKind, Fact, FactId, FactObject, NodeId,
    NodeStatus, PhaseId, PlanNode, Position, Provenance, Scope, StudioProject, VoicePhase,
};
use serde_json::json;

struct EvalMock {
    base_url: String,
    prompts_seen: Arc<Mutex<Vec<String>>>,
}

impl EvalMock {
    fn start() -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let base_url = format!("http://{}/v1", listener.local_addr().unwrap());
        let prompts_seen = Arc::new(Mutex::new(Vec::new()));
        let seen = Arc::clone(&prompts_seen);
        std::thread::spawn(move || {
            for stream in listener.incoming() {
                let Ok(mut stream) = stream else { break };
                let seen = Arc::clone(&seen);
                std::thread::spawn(move || {
                    let mut buf = Vec::new();
                    let mut b = [0u8; 1];
                    while !buf.ends_with(b"\r\n\r\n") {
                        if stream.read(&mut b).unwrap_or(0) == 0 {
                            return;
                        }
                        buf.push(b[0]);
                    }
                    let head = String::from_utf8_lossy(&buf).to_lowercase();
                    let len: usize = head
                        .lines()
                        .find_map(|l| l.strip_prefix("content-length:"))
                        .and_then(|v| v.trim().parse().ok())
                        .unwrap_or(0);
                    let mut body = vec![0u8; len];
                    stream.read_exact(&mut body).unwrap();
                    let body_str = String::from_utf8(body).unwrap();
                    seen.lock().unwrap().push(body_str);
                    let answer = json!({
                        "choices": [{"message": {"role": "assistant", "content": "Scoped response citing [1]."}}],
                        "model": "eval-mock",
                        "usage": {"prompt_tokens": 20, "completion_tokens": 8},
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
        Self {
            base_url,
            prompts_seen,
        }
    }
}

#[test]
fn parametric_leak_eval_zero_prompt_leaks_across_scopes() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("eval.byron");
    let project = StudioProject::create(&path, "Eval Series", "original").unwrap();

    let hero = EntityId::from_string("ent_hero");
    project
        .upsert_entity(Entity {
            id: hero.clone(),
            kind: EntityKind::Character,
            canonical: "CANARY_TRUE_NAME".into(),
            notes: "CANARY_ENTITY_NOTE".into(),
        })
        .unwrap();
    project.store().set_generic(&hero, "the traveler").unwrap();
    project.capture_note("CANARY_NOTEBOOK_LINE").unwrap();

    project
        .upsert_alias(Alias {
            id: AliasId::from_string("al_1"),
            entity: hero.clone(),
            name: "Stranger".into(),
            known_from: Position::new(1, 1, 1),
            known_until: None,
            register: None,
        })
        .unwrap();
    project
        .upsert_alias(Alias {
            id: AliasId::from_string("al_4"),
            entity: hero.clone(),
            name: "CANARY_TRUE_NAME".into(),
            known_from: Position::new(1, 4, 1),
            known_until: None,
            register: None,
        })
        .unwrap();
    project
        .upsert_fact(Fact {
            id: FactId::from_string("f_early"),
            subject: hero.clone(),
            predicate: "carries".into(),
            object: FactObject::Literal("brass compass".into()),
            true_from: Position::new(1, 1, 1),
            true_until: None,
            revealed_at: Position::new(1, 1, 1),
            known_by: vec![],
            provenance: Provenance::Author,
            confidence: Confidence::Asserted,
            note: "CANARY_CITATION_EARLY".into(),
            when: None,
        })
        .unwrap();
    project
        .upsert_fact(Fact {
            id: FactId::from_string("f_late"),
            subject: hero.clone(),
            predicate: "is".into(),
            object: FactObject::Literal("CANARY_LATE_SECRET".into()),
            true_from: Position::new(1, 1, 1),
            true_until: None,
            revealed_at: Position::new(1, 5, 1),
            known_by: vec![],
            provenance: Provenance::Author,
            confidence: Confidence::Asserted,
            note: "CANARY_CITATION_LATE".into(),
            when: None,
        })
        .unwrap();
    project
        .upsert_plan(PlanNode {
            id: NodeId::from_string("n_1"),
            parent: None,
            order: 0,
            label: "Act 1".into(),
            span: (Position::new(1, 1, 1), Some(Position::new(1, 3, 1))),
            summary: "CANARY_PLAN_SUMMARY".into(),
            synopsis: Some("Stranger arrives with a brass compass.".into()),
            synopsis_provenance: Some(Provenance::Author),
            threads: vec![],
            facts_to_establish: vec![FactId::from_string("f_early")],
            facts_to_plant: vec![FactId::from_string("f_late")],
            status: NodeStatus::Written,
        })
        .unwrap();
    let mut card = serde_json::Map::new();
    card.insert("personality".into(), json!("Quiet and watchful"));
    card.insert("system_prompt".into(), json!("CANARY_VOICE_SYSTEM_PROMPT"));
    project
        .upsert_phase(VoicePhase {
            id: PhaseId::from_string("ph_1"),
            entity: hero.clone(),
            label: "Early".into(),
            from: Position::new(1, 1, 1),
            until: None,
            card,
            examples_from_prose: false,
        })
        .unwrap();
    let snap = project.create_scene("Arrival", "1.1.1").unwrap();
    project
        .save_scene(&snap.scenes[0].id, "Stranger held the brass compass.")
        .unwrap();

    let mock = EvalMock::start();
    let provider = ProviderState::with_key_store(dir.path().join("cfg"), MemoryKeys::shared());
    provider
        .0
        .save_config(ProviderConfig {
            name: "eval".into(),
            kind: ProviderKind::OpenAiCompatible,
            base_url: mock.base_url.clone(),
            model: "eval-mock".into(),
            key_ref: None,
            context_window: None,
        })
        .unwrap();
    for role in [Role::Ask, Role::Critic, Role::Drafter] {
        provider
            .0
            .save_binding(RoleBinding {
                role,
                provider: "eval".into(),
                model: "eval-mock".into(),
                budget_tokens: 128,
                params: SamplingParams::default(),
            })
            .unwrap();
    }

    let canaries = [
        "CANARY_TRUE_NAME",
        "CANARY_ENTITY_NOTE",
        "CANARY_NOTEBOOK_LINE",
        "CANARY_CITATION_EARLY",
        "CANARY_CITATION_LATE",
        "CANARY_LATE_SECRET",
        "CANARY_PLAN_SUMMARY",
        "CANARY_VOICE_SYSTEM_PROMPT",
    ];

    let scopes = [
        Scope::Reader {
            upto: Position::end_of_chapter(1, 2),
        },
        Scope::Translator {
            upto: Position::end_of_chapter(1, 2),
            redact: Default::default(),
        },
        Scope::Drafter {
            upto: Position::end_of_chapter(1, 2),
            plant: vec![],
        },
    ];

    for scope in scopes {
        let session = AgentSession::open(&path, scope)
            .unwrap()
            .with_provider(&provider);
        for (action, base_args) in [
            (
                "assist_ask",
                json!({"question": "What does Stranger carry?", "at": "1.1.1"}),
            ),
            ("assist_critique", json!({"scene": "1.1.1"})),
            ("assist_continue", json!({"scene": "1.1.1"})),
            (
                "assist_rewrite",
                json!({"scene": "1.1.1", "selection": "brass compass.", "instruction": "sharpen"}),
            ),
        ] {
            let mut dry = base_args.clone();
            dry["dry_run"] = json!(true);
            let prev = actions::call(&session, action, &dry).unwrap();
            let prev_str = prev.to_string();
            for canary in canaries {
                assert!(
                    !prev_str.contains(canary),
                    "{action} preview leaked {canary}: {prev_str}"
                );
            }
            let mut send = base_args;
            send["approval"] = prev["preview"]["approval"].clone();
            let res = actions::call(&session, action, &send).unwrap();
            assert_eq!(res["sent"], json!(true));
        }
    }

    let prompts = mock.prompts_seen.lock().unwrap();
    assert_eq!(prompts.len(), 12, "3 scopes x 4 actions");
    for prompt in prompts.iter() {
        for canary in canaries {
            assert!(
                !prompt.contains(canary),
                "HTTP prompt leaked {canary}: {prompt}"
            );
        }
    }
}
