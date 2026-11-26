//! Model assistance as registry actions: ask the canon a question, have a
//! scene critiqued, extract facts from a scene to accept one by one, continue
//! a scene into scratch, and rewrite a selection into scratch.
//! Registered in [`crate::actions`].
//!
//! Rules (TDD §7, PRD "provider assistance"):
//! - **What is sent is seen first.** A dry run returns the itemised context
//!   (each item with an `id` and `removable` flag, supporting per-item
//!   exclusion via `exclude_items` — B-38), the exact messages, the provider,
//!   endpoint, model and budget, and an `approval` token. A send must quote
//!   that token. If anything under the request has moved since the preview
//!   (the scene, the canon, the settings, or `exclude_items`), the token no
//!   longer matches and nothing is sent.
//! - **The context is the session's.** It is built with the session's own
//!   scope, from the same scope-checked queries the leak tests cover. A
//!   reader or translator session's request never holds what that scope
//!   cannot see: no later facts, no unrevealed names, no author's notes or
//!   citations, no continuity findings, no plan summaries, no voice system
//!   prompts.
//! - **Nothing reaches the manuscript.** A response is returned as scratch
//!   only, never written into any scene. The author may keep it in the
//!   notebook (`assist_keep`) or accept an extracted fact (`assist_accept`),
//!   which is recorded as `proposed` with the model as its provenance.
//! - **No call without canon.** An ask with no established facts at the
//!   position answers "not established" without calling a model.

use std::collections::{BTreeSet, HashMap};
use std::sync::Mutex;

use byron_core::Scope;
use byron_providers::Message;
use byron_studio::{Position, StudioProject};
use serde_json::{json, Map, Value};

use crate::actions::{store_error, text, ActionError, AgentSession};
use crate::provider::{
    AcceptSuggestion, CaptureRequest, ExecuteRequest, ProviderOperation, ProviderState,
    RequestOrigin, SuggestionObject, SuggestionPayload, SuggestionPosition,
};
use crate::session::StudioState;

type ActionResult = Result<Value, ActionError>;

/// Longest scene text sent in one request.
pub const MAX_SCENE_CHARS: usize = 24_000;
/// Most facts sent with one question.
pub const MAX_FACTS: usize = 200;
/// Most entities listed for an extraction.
pub const MAX_ENTITIES: usize = 100;

const ASK_SYSTEM: &str = "You answer questions about the author's series using only the canon facts provided. Cite the fact numbers you rely on in square brackets, for example [2]. If the facts do not answer the question, say exactly that; never answer from your own knowledge.";
const CRITIQUE_SYSTEM: &str = "You are a candid fiction critique assistant. Comment only on the material provided; do not invent scenes or canon.";
const EXTRACT_SYSTEM: &str =
    "You extract structured canon facts from fiction prose. Respond with the requested JSON and nothing else.";
const CONTINUE_SYSTEM: &str = "You are a fiction drafting assistant. Continue the scene seamlessly in the same voice and point of view using only the canon, plan, and voice details provided. Do not invent facts that contradict the canon or reveal anything not in the provided context. Return only the proposed continuation prose.";
const REWRITE_SYSTEM: &str = "You are a fiction revision assistant. Rewrite only the selected passage according to the author's instruction, staying strictly faithful to the provided canon, names in effect, and surrounding scene context. Return only the proposed rewritten passage.";

/// One item of what a request carries, for the itemised preview (B-38).
struct Item {
    id: String,
    kind: &'static str,
    label: String,
    text: String,
    removable: bool,
}

/// Parse `exclude_items` (comma-separated item ids) and apply exclusions.
/// Refuses excluding an item marked `removable: false` so required anchor
/// inputs (e.g. the question or the selected passage) cannot be silently dropped.
fn apply_exclusions(
    args: &Map<String, Value>,
    items: Vec<Item>,
) -> Result<(Vec<Item>, Vec<String>), ActionError> {
    let excluded_set: BTreeSet<String> = text(args, "exclude_items")
        .map(|s| {
            s.split(',')
                .map(str::trim)
                .filter(|id| !id.is_empty())
                .map(str::to_string)
                .collect()
        })
        .unwrap_or_default();
    if excluded_set.is_empty() {
        return Ok((items, Vec::new()));
    }
    for item in &items {
        if excluded_set.contains(&item.id) && !item.removable {
            return Err(ActionError::new(
                format!("Preview item `{}` cannot be removed.", item.id),
                "Only context items marked `removable: true` can be excluded via `exclude_items`.",
            ));
        }
    }
    let mut kept = Vec::with_capacity(items.len());
    let mut actually_excluded = Vec::new();
    for item in items {
        if excluded_set.contains(&item.id) {
            actually_excluded.push(item.id);
        } else {
            kept.push(item);
        }
    }
    Ok((kept, actually_excluded))
}

/// A request built and ready to send, or to show.
struct Prepared {
    operation: ProviderOperation,
    origin: RequestOrigin,
    items: Vec<Item>,
    excluded: Vec<String>,
    messages: Vec<Message>,
    provider: String,
    endpoint: String,
    model: String,
    budget: u32,
    temperature: Option<f32>,
    revision: u64,
}

impl Prepared {
    /// A token over everything the author approves: what is sent, to whom,
    /// with which settings, from which project and scene, and which items
    /// were excluded.
    fn approval(&self) -> String {
        let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
        let mut feed = |bytes: &[u8]| {
            for byte in bytes.iter().chain(&[0x1f]) {
                hash ^= u64::from(*byte);
                hash = hash.wrapping_mul(0x0100_0000_01b3);
            }
        };
        feed(format!("{:?}", self.operation).as_bytes());
        for part in [
            &self.provider,
            &self.endpoint,
            &self.model,
            &self.origin.project_path,
        ] {
            feed(part.as_bytes());
        }
        feed(&self.budget.to_le_bytes());
        feed(format!("{:?}", self.temperature).as_bytes());
        feed(&self.revision.to_le_bytes());
        feed(self.origin.scene_id.as_deref().unwrap_or("").as_bytes());
        feed(self.origin.scene_text.as_deref().unwrap_or("").as_bytes());
        for ex in &self.excluded {
            feed(ex.as_bytes());
        }
        for message in &self.messages {
            feed(message.role.as_bytes());
            feed(message.content.as_bytes());
        }
        format!("{hash:016x}")
    }

    fn preview(&self) -> Value {
        let characters: usize = self
            .messages
            .iter()
            .map(|m| m.content.chars().count())
            .sum();
        json!({
            "operation": operation_word(self.operation),
            "provider": self.provider,
            "endpoint": self.endpoint,
            "model": self.model,
            "budget_tokens": self.budget,
            "temperature": self.temperature,
            "excluded_items": self.excluded,
            "items": self.items.iter().map(|item| json!({
                "id": item.id,
                "kind": item.kind,
                "label": item.label,
                "removable": item.removable,
                "characters": item.text.chars().count(),
                "text": item.text,
            })).collect::<Vec<_>>(),
            "messages": self.messages.iter().map(|m| json!({"role": m.role, "content": m.content})).collect::<Vec<_>>(),
            "characters": characters,
            // A rough guide only: about four characters to a token.
            "estimated_tokens": characters.div_ceil(4),
            "approval": self.approval(),
        })
    }
}

fn operation_word(operation: ProviderOperation) -> &'static str {
    match operation {
        ProviderOperation::Ask => "ask",
        ProviderOperation::Critique => "critique",
        ProviderOperation::Extract => "extract",
        ProviderOperation::Continue => "continue",
        ProviderOperation::Rewrite => "rewrite",
    }
}

fn role_word(operation: ProviderOperation) -> &'static str {
    match operation {
        ProviderOperation::Ask => "ask",
        ProviderOperation::Critique => "critic",
        ProviderOperation::Extract => "extractor",
        ProviderOperation::Continue | ProviderOperation::Rewrite => "drafter",
    }
}

fn provider(session: &AgentSession) -> Result<&ProviderState, ActionError> {
    session.provider().ok_or_else(|| {
        ActionError::new(
            "This session has no model settings.",
            "Model assistance runs from the desktop app, or from `byron` and its MCP server, which read the machine's model settings. Set a provider and bind its role in Settings first.",
        )
    })
}

/// Fill in who the request goes to, from the live settings. Refuses when
/// the operation's role is not bound.
fn prepare(
    session: &AgentSession,
    operation: ProviderOperation,
    origin: RequestOrigin,
    items: Vec<Item>,
    excluded: Vec<String>,
    system: &str,
    user: String,
) -> Result<Prepared, ActionError> {
    let state = provider(session)?;
    let view = state.0.settings_view();
    let role = match operation {
        ProviderOperation::Ask => byron_providers::Role::Ask,
        ProviderOperation::Critique => byron_providers::Role::Critic,
        ProviderOperation::Extract => byron_providers::Role::Extractor,
        ProviderOperation::Continue | ProviderOperation::Rewrite => byron_providers::Role::Drafter,
    };
    let binding = view.settings.bindings.get(&role).ok_or_else(|| {
        ActionError::new(
            format!("No model is bound to the {} role.", role_word(operation)),
            format!(
                "Choose a provider for the {} role in Settings (Ctrl+,), then try again. Assistance stays off until then.",
                role_word(operation)
            ),
        )
    })?;
    let config = view
        .settings
        .providers
        .get(&binding.provider)
        .ok_or_else(|| {
            ActionError::new(
                format!(
                    "The {} role points at provider `{}`, which no longer exists.",
                    role_word(operation),
                    binding.provider
                ),
                "Bind the role to a provider that exists, in Settings.",
            )
        })?;
    Ok(Prepared {
        operation,
        origin,
        items,
        excluded,
        messages: vec![
            Message {
                role: "system".into(),
                content: system.into(),
            },
            Message {
                role: "user".into(),
                content: user,
            },
        ],
        provider: config.name.clone(),
        endpoint: config.base_url.clone(),
        model: binding.model.clone(),
        budget: binding.budget_tokens,
        temperature: binding.params.temperature,
        revision: view.revision,
    })
}

/// A request id: the caller's `request_key` when given, so a retried send
/// is refused by the service instead of reaching the model twice.
fn request_id(args: &Map<String, Value>) -> String {
    static COUNTER: Mutex<u64> = Mutex::new(0);
    if let Some(key) = text(args, "request_key") {
        return format!("assist-key-{key}");
    }
    let mut counter = COUNTER.lock().expect("request counter");
    *counter += 1;
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or_default();
    format!("assist-{}-{nanos}-{}", std::process::id(), *counter)
}

/// A second handle on the session's project, for the service's checks that
/// the request still belongs to this project and this saved scene.
fn studio_for(session: &AgentSession) -> Result<StudioState, ActionError> {
    let project = StudioProject::open(session.project.path()).map_err(store_error)?;
    Ok(StudioState(Mutex::new(Some(project))))
}

/// Preview, or send when the caller quotes the preview's approval.
fn preview_or_send(
    session: &AgentSession,
    args: &Map<String, Value>,
    dry_run: bool,
    prepared: Prepared,
) -> ActionResult {
    if dry_run {
        let mut out = json!({ "dry_run": true, "changed": false, "sent": false });
        out["preview"] = prepared.preview();
        return Ok(out);
    }
    let approval = prepared.approval();
    match text(args, "approval") {
        None => {
            return Err(ActionError::new(
                "Nothing is sent to a model before it has been previewed.",
                "Call again with `dry_run` to see exactly what would be sent and to whom, then send with the `approval` that preview returns.",
            ));
        }
        Some(given) if given != approval => {
            return Err(ActionError::new(
                "What would be sent is not what was previewed: the scene, the canon, the excluded items or the model settings changed since.",
                "Preview again with `dry_run`, check it, and send with the new `approval`.",
            ));
        }
        Some(_) => {}
    }
    let state = provider(session)?;
    let studio = studio_for(session)?;
    let id = request_id(args);
    let request = ExecuteRequest {
        request_id: id.clone(),
        operation: prepared.operation,
        provider: prepared.provider.clone(),
        model: prepared.model.clone(),
        max_output_tokens: prepared.budget,
        messages: prepared.messages.clone(),
        revision: prepared.revision,
        origin: prepared.origin.clone(),
    };
    let result = crate::runtime::block_on(crate::provider::provider_execute(
        request, state, &studio,
    ))
    .map_err(|error| {
        ActionError::new(
            format!("The model was not reached: {error}"),
            "Nothing was written. Check the provider in Settings, or preview again if something changed.",
        )
    })?;
    Ok(json!({
        "dry_run": false,
        "changed": false,
        "sent": true,
        "request_id": result.request_id,
        "provider": result.provider,
        "model": result.model,
        "text": result.text,
        "input_tokens": result.input_tokens,
        "output_tokens": result.output_tokens,
    }))
}

fn position(name: &str, value: &str) -> Result<Position, ActionError> {
    Position::parse(value).map_err(|e| {
        ActionError::new(
            format!("`{name}` is not a position: {e}"),
            format!("Give `{name}` as book.chapter.scene, for example 1.3.1."),
        )
    })
}

/// `name · predicate · object`, with entities by the names this scope knows.
fn fact_line(fact: &Value, names: &HashMap<String, String>) -> String {
    let name = |id: &str| names.get(id).cloned().unwrap_or_else(|| id.to_string());
    let subject = name(fact["subject"].as_str().unwrap_or_default());
    let object = match &fact["object"] {
        Value::Object(map) if map.contains_key("entity") => {
            name(map["entity"].as_str().unwrap_or_default())
        }
        Value::Object(map) if map.contains_key("literal") => {
            map["literal"].as_str().unwrap_or_default().to_string()
        }
        other => other.to_string(),
    };
    format!(
        "{subject} · {} · {object}",
        fact["predicate"].as_str().unwrap_or_default()
    )
}

// ------------------------------------------------------------------- ask

pub(crate) fn assist_ask(
    session: &AgentSession,
    args: &Map<String, Value>,
    dry_run: bool,
) -> ActionResult {
    let question = text(args, "question").ok_or_else(|| {
        ActionError::new(
            "`question` is required.",
            "Call again with `question`, for example \"Who flies the fighter?\".",
        )
    })?;
    let at_text = text(args, "at").ok_or_else(|| {
        ActionError::new(
            "`at` is required: the point in the story the question is asked from.",
            "Call again with `at` as book.chapter.scene, for example 1.3.1. Only what is revealed by then is used.",
        )
    })?;
    let at = position("at", at_text)?;
    session.require_within_bound(at, "at")?;
    let canon = crate::actions::call(session, "canon_at", &json!({ "upto": at.to_string() }))?;
    let names: HashMap<String, String> = if session.scope().is_author() {
        author_names(session)?
    } else {
        canon["entities"]
            .as_array()
            .into_iter()
            .flatten()
            .map(|e| {
                (
                    e["id"].as_str().unwrap_or_default().to_string(),
                    e["name"].as_str().unwrap_or_default().to_string(),
                )
            })
            .collect()
    };
    let facts: Vec<&Value> = canon["facts"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|f| f["confidence"] != "proposed")
        .take(MAX_FACTS)
        .collect();
    if facts.is_empty() {
        return Ok(json!({
            "dry_run": dry_run,
            "changed": false,
            "sent": false,
            "established": false,
            "text": format!("Not established: no canon fact is revealed by {at}."),
            "evidence": [],
        }));
    }
    let mut raw_items: Vec<Item> = facts
        .iter()
        .enumerate()
        .map(|(index, fact)| {
            let fid = fact["id"].as_str().unwrap_or_default();
            Item {
                id: format!("fact:{fid}"),
                kind: "fact",
                label: format!("Fact {} ({fid})", index + 1),
                text: fact_line(fact, &names),
                removable: true,
            }
        })
        .collect();
    let in_effect: Vec<String> = canon["aliases"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|a| {
            let entity = a["entity"].as_str().unwrap_or_default();
            format!(
                "{} is known as \u{201c}{}\u{201d}",
                names
                    .get(entity)
                    .cloned()
                    .unwrap_or_else(|| entity.to_string()),
                a["name"].as_str().unwrap_or_default()
            )
        })
        .collect();
    if !in_effect.is_empty() {
        raw_items.push(Item {
            id: "names".into(),
            kind: "names",
            label: "Names in effect".into(),
            text: in_effect.join("; "),
            removable: true,
        });
    }
    raw_items.push(Item {
        id: "question".into(),
        kind: "question",
        label: "Question".into(),
        text: question.to_string(),
        removable: false,
    });
    let (items, excluded) = apply_exclusions(args, raw_items)?;
    let fact_items: Vec<&Item> = items.iter().filter(|i| i.kind == "fact").collect();
    if fact_items.is_empty() {
        return Ok(json!({
            "dry_run": dry_run,
            "changed": false,
            "sent": false,
            "established": false,
            "text": format!("Not established: no canon fact remained in context at {at}."),
            "evidence": [],
        }));
    }
    let fact_lines: Vec<String> = fact_items
        .iter()
        .enumerate()
        .map(|(index, item)| format!("{}. {}", index + 1, item.text))
        .collect();
    let mut user = format!(
        "Established canon facts at position {at}:\n{}",
        fact_lines.join("\n")
    );
    if let Some(names_item) = items.iter().find(|i| i.kind == "names") {
        user.push_str(&format!(
            "\n\nNames in effect at this position: {}.",
            names_item.text
        ));
    }
    user.push_str(&format!("\n\nQuestion: {question}"));
    let origin = RequestOrigin {
        project_path: session.project.path().to_string_lossy().into_owned(),
        scene_id: None,
        scene_text: None,
    };
    let evidence: Vec<Value> = fact_items
        .iter()
        .map(|i| json!(i.id.trim_start_matches("fact:")))
        .collect();
    let prepared = prepare(
        session,
        ProviderOperation::Ask,
        origin,
        items,
        excluded,
        ASK_SYSTEM,
        user,
    )?;
    let mut out = preview_or_send(session, args, dry_run, prepared)?;
    out["established"] = json!(true);
    out["evidence"] = json!(evidence);
    Ok(out)
}

// ---------------------------------------------------- scenes, for critique

/// A scene this session may read, by id or by its position.
fn scene_in_scope(
    session: &AgentSession,
    args: &Map<String, Value>,
) -> Result<byron_studio::SceneView, ActionError> {
    let wanted = text(args, "scene").ok_or_else(|| {
        ActionError::new(
            "`scene` is required.",
            "Call again with `scene`: a scene id, or its position as book.chapter.scene.",
        )
    })?;
    let scope = session.scope().clone();
    let readable = session
        .project
        .store()
        .scenes(&scope)
        .map_err(store_error)?;
    let snapshot = session.project.snapshot().map_err(store_error)?;
    let found = snapshot.scenes.into_iter().find(|s| {
        (s.id.as_str() == wanted || s.position.to_string() == wanted)
            && readable.iter().any(|r| r.id.as_str() == s.id)
    });
    found.ok_or_else(|| {
        ActionError::new(
            format!("No scene `{wanted}` is readable in this session."),
            "Call prose_read or project_status to see the scenes this session can read, and give an id or a position from them.",
        )
    })
}

fn truncated(text: &str) -> (String, bool) {
    if text.chars().count() <= MAX_SCENE_CHARS {
        return (text.to_string(), false);
    }
    let cut: String = text.chars().take(MAX_SCENE_CHARS).collect();
    (format!("{cut}\u{2026}[truncated for the request]"), true)
}

pub(crate) fn assist_critique(
    session: &AgentSession,
    args: &Map<String, Value>,
    dry_run: bool,
) -> ActionResult {
    let scene = scene_in_scope(session, args)?;
    if scene.text.trim().is_empty() {
        return Err(ActionError::new(
            format!("`{}` has no saved text to critique yet.", scene.title),
            "Write and save the scene first. Only saved text is ever sent.",
        ));
    }
    let (body, cut) = truncated(&scene.text);
    let mut raw_items = vec![Item {
        id: format!("scene:{}", scene.id),
        kind: "scene",
        label: format!(
            "Saved text of \u{201c}{}\u{201d} at {}{}",
            scene.title,
            scene.position,
            if cut { ", truncated" } else { "" }
        ),
        text: body.clone(),
        removable: false,
    }];
    // Continuity findings are the author's working notes.
    let mut findings = Vec::new();
    if session.scope().is_author() {
        let all = byron_core::checker::check(session.project.store(), &Scope::Author)
            .map_err(store_error)?;
        for finding in all {
            if finding.position.as_ref().is_some_and(|p| {
                p.book == scene.position.book
                    && p.chapter == scene.position.chapter
                    && p.scene == scene.position.scene
            }) {
                findings.push(format!("- [{:?}] {}", finding.severity, finding.message));
            }
        }
        findings.truncate(20);
        if !findings.is_empty() {
            raw_items.push(Item {
                id: "findings".into(),
                kind: "findings",
                label: format!("{} continuity finding(s) for this scene", findings.len()),
                text: findings.join("\n"),
                removable: true,
            });
        }
    }
    let (items, excluded) = apply_exclusions(args, raw_items)?;
    let findings_text = items
        .iter()
        .find(|i| i.kind == "findings")
        .map(|i| {
            format!(
                "\nExisting continuity findings for this scene:\n{}\n",
                i.text
            )
        })
        .unwrap_or_else(|| "\nNo existing findings for this scene.\n".to_string());
    let user = format!(
        "Scene \u{201c}{}\u{201d} at position {} (the saved text):\n{body}\n{findings_text}\nCritique this scene: continuity with the established canon, pacing, clarity, and anything a reader would trip over. Be specific and concise.",
        scene.title, scene.position,
    );
    let origin = RequestOrigin {
        project_path: session.project.path().to_string_lossy().into_owned(),
        scene_id: Some(scene.id.as_str().to_string()),
        scene_text: Some(scene.text.clone()),
    };
    let prepared = prepare(
        session,
        ProviderOperation::Critique,
        origin,
        items,
        excluded,
        CRITIQUE_SYSTEM,
        user,
    )?;
    let mut out = preview_or_send(session, args, dry_run, prepared)?;
    out["scene"] = json!({"id": scene.id.as_str(), "title": scene.title, "position": scene.position.to_string()});
    Ok(out)
}

// ------------------------------------------------ continue & rewrite (B-39)

/// Assemble strictly scoped context items for drafting (continue / rewrite)
/// at `at`: covering plan nodes, revealed canon facts, active aliases, and
/// active voice phases. Never includes anything past the session's scope.
fn scoped_drafter_context(
    session: &AgentSession,
    at: Position,
    scene_text: &str,
) -> Result<Vec<Item>, ActionError> {
    let mut items = Vec::new();
    let author = session.scope().is_author();

    // 1. Covering plan nodes (scoped via plan_context).
    let plan = crate::actions::call(session, "plan_context", &json!({ "at": at.to_string() }))?;
    if let Some(nodes) = plan["nodes"].as_array() {
        for n in nodes {
            let nid = n["id"].as_str().unwrap_or_default();
            let label = n["label"].as_str().unwrap_or_default();
            let text_body = if author {
                let summary = n["summary"].as_str().unwrap_or_default();
                let syn = n["synopsis"].as_str().unwrap_or_default();
                if !summary.is_empty() {
                    summary.to_string()
                } else {
                    syn.to_string()
                }
            } else {
                n["synopsis"].as_str().unwrap_or_default().to_string()
            };
            if !text_body.is_empty() {
                items.push(Item {
                    id: format!("plan:{nid}"),
                    kind: "plan",
                    label: format!("Plan: {label}"),
                    text: text_body,
                    removable: true,
                });
            }
        }
    }

    // 2. Scoped canon facts & active aliases at `at`.
    let canon = crate::actions::call(session, "canon_at", &json!({ "upto": at.to_string() }))?;
    let names: HashMap<String, String> = if author {
        author_names(session)?
    } else {
        canon["entities"]
            .as_array()
            .into_iter()
            .flatten()
            .map(|e| {
                (
                    e["id"].as_str().unwrap_or_default().to_string(),
                    e["name"].as_str().unwrap_or_default().to_string(),
                )
            })
            .collect()
    };
    let facts: Vec<&Value> = canon["facts"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|f| f["confidence"] != "proposed")
        .take(50)
        .collect();
    for fact in facts {
        let fid = fact["id"].as_str().unwrap_or_default();
        items.push(Item {
            id: format!("fact:{fid}"),
            kind: "fact",
            label: format!("Canon fact ({fid})"),
            text: fact_line(fact, &names),
            removable: true,
        });
    }
    let in_effect: Vec<String> = canon["aliases"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|a| {
            let entity = a["entity"].as_str().unwrap_or_default();
            format!(
                "{} is known as \u{201c}{}\u{201d}",
                names
                    .get(entity)
                    .cloned()
                    .unwrap_or_else(|| entity.to_string()),
                a["name"].as_str().unwrap_or_default()
            )
        })
        .collect();
    if !in_effect.is_empty() {
        items.push(Item {
            id: "names".into(),
            kind: "names",
            label: "Names in effect".into(),
            text: in_effect.join("; "),
            removable: true,
        });
    }

    // 3. Active voice phases for entities visible at `at` and mentioned in the scene.
    let phases = crate::actions::call(session, "voice_phase_list", &json!({}))?;
    if let Some(list) = phases["phases"].as_array() {
        for p in list {
            let from_ok = p["from"]
                .as_str()
                .and_then(|s| Position::parse(s).ok())
                .is_some_and(|from| from <= at);
            let until_ok = p["until"]
                .as_str()
                .and_then(|s| Position::parse(s).ok())
                .is_none_or(|until| at < until);
            if !from_ok || !until_ok {
                continue;
            }
            let ename = p["entity_name"].as_str().unwrap_or_default();
            if !ename.is_empty() && !scene_text.contains(ename) {
                continue;
            }
            let pid = p["id"].as_str().unwrap_or_default();
            let label = p["label"].as_str().unwrap_or_default();
            let mut parts = Vec::new();
            for field in ["description", "personality", "scenario", "mes_example"] {
                if let Some(v) = p["card"][field].as_str().filter(|s| !s.trim().is_empty()) {
                    parts.push(format!("{field}: {v}"));
                }
            }
            if author {
                if let Some(v) = p["card"]["system_prompt"]
                    .as_str()
                    .filter(|s| !s.trim().is_empty())
                {
                    parts.push(format!("direction: {v}"));
                }
            }
            if !parts.is_empty() {
                items.push(Item {
                    id: format!("voice:{pid}"),
                    kind: "voice",
                    label: format!("Voice: {} ({label})", ename),
                    text: parts.join("\n"),
                    removable: true,
                });
            }
        }
    }

    Ok(items)
}

pub(crate) fn assist_continue(
    session: &AgentSession,
    args: &Map<String, Value>,
    dry_run: bool,
) -> ActionResult {
    let scene = scene_in_scope(session, args)?;
    let (body, cut) = truncated(&scene.text);
    let mut raw_items = vec![Item {
        id: format!("scene:{}", scene.id),
        kind: "scene",
        label: format!(
            "Saved text of \u{201c}{}\u{201d} at {}{}",
            scene.title,
            scene.position,
            if cut { ", truncated" } else { "" }
        ),
        text: body.clone(),
        removable: false,
    }];
    raw_items.extend(scoped_drafter_context(
        session,
        scene.position,
        &scene.text,
    )?);
    if let Some(instruction) = text(args, "instruction") {
        raw_items.push(Item {
            id: "instruction".into(),
            kind: "instruction",
            label: "Author instruction".into(),
            text: instruction.to_string(),
            removable: true,
        });
    }
    let (items, excluded) = apply_exclusions(args, raw_items)?;
    let mut user = format!(
        "Scene \u{201c}{}\u{201d} at position {} (the saved text so far):\n{}\n",
        scene.title, scene.position, body
    );
    for item in items.iter().filter(|i| i.kind != "scene") {
        user.push_str(&format!(
            "\n[{} — {}]\n{}\n",
            item.kind, item.label, item.text
        ));
    }
    user.push_str("\nContinue this scene into a scratch draft. Do not repeat the text above.");
    let origin = RequestOrigin {
        project_path: session.project.path().to_string_lossy().into_owned(),
        scene_id: Some(scene.id.as_str().to_string()),
        scene_text: Some(scene.text.clone()),
    };
    let prepared = prepare(
        session,
        ProviderOperation::Continue,
        origin,
        items,
        excluded,
        CONTINUE_SYSTEM,
        user,
    )?;
    let mut out = preview_or_send(session, args, dry_run, prepared)?;
    out["scene"] = json!({"id": scene.id.as_str(), "title": scene.title, "position": scene.position.to_string()});
    out["scratch_only"] = json!(true);
    Ok(out)
}

pub(crate) fn assist_rewrite(
    session: &AgentSession,
    args: &Map<String, Value>,
    dry_run: bool,
) -> ActionResult {
    let scene = scene_in_scope(session, args)?;
    let selection = text(args, "selection").ok_or_else(|| {
        ActionError::new(
            "`selection` is required.",
            "Give the exact passage from the scene's saved text to rewrite.",
        )
    })?;
    if !scene.text.contains(selection) {
        return Err(ActionError::new(
            format!("The saved text of `{}` does not contain that selection.", scene.title),
            "Save the scene first or pass an exact passage from its saved text. Only saved text is ever sent.",
        ));
    }
    let instruction = text(args, "instruction").ok_or_else(|| {
        ActionError::new(
            "`instruction` is required.",
            "Say how to rewrite the selection, for example \"tighten the dialogue and raise the tension\".",
        )
    })?;
    let (body, cut) = truncated(&scene.text);
    let mut raw_items = vec![
        Item {
            id: "selection".into(),
            kind: "selection",
            label: "Selected passage to rewrite".into(),
            text: selection.to_string(),
            removable: false,
        },
        Item {
            id: "instruction".into(),
            kind: "instruction",
            label: "Rewrite instruction".into(),
            text: instruction.to_string(),
            removable: false,
        },
        Item {
            id: format!("scene:{}", scene.id),
            kind: "scene",
            label: format!(
                "Surrounding scene \u{201c}{}\u{201d} at {}{}",
                scene.title,
                scene.position,
                if cut { ", truncated" } else { "" }
            ),
            text: body,
            removable: true,
        },
    ];
    raw_items.extend(scoped_drafter_context(
        session,
        scene.position,
        &scene.text,
    )?);
    let (items, excluded) = apply_exclusions(args, raw_items)?;
    let mut user =
        format!("Selected passage to rewrite:\n{selection}\n\nInstruction: {instruction}\n");
    for item in items
        .iter()
        .filter(|i| i.kind != "selection" && i.kind != "instruction")
    {
        user.push_str(&format!(
            "\n[{} — {}]\n{}\n",
            item.kind, item.label, item.text
        ));
    }
    user.push_str("\nReturn only the rewritten passage as scratch text.");
    let origin = RequestOrigin {
        project_path: session.project.path().to_string_lossy().into_owned(),
        scene_id: Some(scene.id.as_str().to_string()),
        scene_text: Some(scene.text.clone()),
    };
    let prepared = prepare(
        session,
        ProviderOperation::Rewrite,
        origin,
        items,
        excluded,
        REWRITE_SYSTEM,
        user,
    )?;
    let mut out = preview_or_send(session, args, dry_run, prepared)?;
    out["scene"] = json!({"id": scene.id.as_str(), "title": scene.title, "position": scene.position.to_string()});
    out["original"] = json!(selection);
    out["scratch_only"] = json!(true);
    Ok(out)
}

// --------------------------------------------------------------- extract

fn position_text(p: &SuggestionPosition) -> String {
    format!("{}.{}.{}", p.book, p.chapter, p.scene)
}

fn suggestion_row(
    index: usize,
    suggestion: &SuggestionPayload,
    names: &HashMap<String, String>,
) -> Value {
    let name = |id: &str| names.get(id).cloned();
    let (object, object_name) = match &suggestion.object {
        SuggestionObject::Entity { entity } => (json!({"entity": entity}), name(entity)),
        SuggestionObject::Literal { literal } => {
            (json!({"literal": literal}), Some(literal.clone()))
        }
    };
    json!({
        "index": index,
        "subject": suggestion.subject,
        "subject_name": name(&suggestion.subject),
        "predicate": suggestion.predicate,
        "object": object,
        "object_name": object_name,
        "true_from": position_text(&suggestion.true_from),
        "revealed_at": position_text(&suggestion.revealed_at),
        // Only an entity the project has can be the subject or an entity
        // value of an accepted fact.
        "acceptable": name(&suggestion.subject).is_some()
            && match &suggestion.object {
                SuggestionObject::Entity { entity } => name(entity).is_some(),
                SuggestionObject::Literal { .. } => true,
            },
    })
}

fn author_names(session: &AgentSession) -> Result<HashMap<String, String>, ActionError> {
    Ok(session
        .project
        .store()
        .entities(&Scope::Author, None)
        .map_err(store_error)?
        .into_iter()
        .map(|e| (e.id.as_str().to_string(), e.canonical))
        .collect())
}

pub(crate) fn assist_extract(
    session: &AgentSession,
    args: &Map<String, Value>,
    dry_run: bool,
) -> ActionResult {
    // Suggestions become the author's canon, so only the author extracts.
    session.require_author("Extracting facts with a model")?;
    let scene = scene_in_scope(session, args)?;
    if scene.text.trim().is_empty() {
        return Err(ActionError::new(
            format!("`{}` has no saved text to extract from yet.", scene.title),
            "Write and save the scene first. Only saved text is ever sent.",
        ));
    }
    let (body, cut) = truncated(&scene.text);
    let entities = session
        .project
        .store()
        .entities(&Scope::Author, None)
        .map_err(store_error)?;
    let entity_lines: Vec<String> = entities
        .iter()
        .take(MAX_ENTITIES)
        .map(|e| {
            format!(
                "- id: {} \u{b7} kind: {} \u{b7} name: {}",
                e.id.as_str(),
                byron_core::scope::kind_str(e.kind),
                e.canonical
            )
        })
        .collect();
    let raw_items = vec![
        Item {
            id: format!("scene:{}", scene.id),
            kind: "scene",
            label: format!(
                "Saved text of \u{201c}{}\u{201d} at {}{}",
                scene.title,
                scene.position,
                if cut { ", truncated" } else { "" }
            ),
            text: body.clone(),
            removable: false,
        },
        Item {
            id: "entities".into(),
            kind: "entities",
            label: format!("{} known entities", entity_lines.len()),
            text: entity_lines.join("\n"),
            removable: true,
        },
    ];
    let (items, excluded) = apply_exclusions(args, raw_items)?;
    let entities_text = items
        .iter()
        .find(|i| i.kind == "entities")
        .map(|i| {
            if i.text.is_empty() {
                "(none registered yet)".to_string()
            } else {
                i.text.clone()
            }
        })
        .unwrap_or_else(|| "(omitted by author)".to_string());
    let user = format!(
        "Scene \u{201c}{}\u{201d} at position {} (the saved text):\n{body}\n\nKnown entities:\n{entities_text}\n\nExtract canon facts asserted by this scene. Respond with JSON only:\n{{\"facts\": [{{\"subject\": \"<entity id>\", \"predicate\": \"<present-tense verb phrase>\", \"object\": {{\"literal\": \"<text>\"}} | {{\"entity\": \"<entity id>\"}}, \"true_from\": \"<book.chapter.scene>\", \"revealed_at\": \"<book.chapter.scene>\"}}]}}\nUse only entity ids from the list for subjects and entity objects. Omit facts that are not clearly asserted by the scene.",
        scene.title, scene.position,
    );
    let origin = RequestOrigin {
        project_path: session.project.path().to_string_lossy().into_owned(),
        scene_id: Some(scene.id.as_str().to_string()),
        scene_text: Some(scene.text.clone()),
    };
    let prepared = prepare(
        session,
        ProviderOperation::Extract,
        origin,
        items,
        excluded,
        EXTRACT_SYSTEM,
        user,
    )?;
    let mut out = preview_or_send(session, args, dry_run, prepared)?;
    out["scene"] = json!({"id": scene.id.as_str(), "title": scene.title, "position": scene.position.to_string()});
    if let Some(id) = out["request_id"].as_str() {
        let names = author_names(session)?;
        let candidates = provider(session)?
            .0
            .executed_identity(id)
            .map(|(_, _, candidates)| candidates)
            .unwrap_or_default();
        out["suggestions"] = json!(candidates
            .iter()
            .enumerate()
            .map(|(index, s)| suggestion_row(index, s, &names))
            .collect::<Vec<_>>());
    }
    Ok(out)
}

// ----------------------------------------------------- accept and keep

fn request_identity(
    session: &AgentSession,
    args: &Map<String, Value>,
) -> Result<
    (
        String,
        RequestOrigin,
        ProviderOperation,
        Vec<SuggestionPayload>,
    ),
    ActionError,
> {
    let id = text(args, "request_id").ok_or_else(|| {
        ActionError::new(
            "`request_id` is required.",
            "Give the `request_id` a send returned.",
        )
    })?;
    let (origin, operation, candidates) = provider(session)?
        .0
        .executed_identity(id)
        .ok_or_else(|| {
            ActionError::new(
                format!("No response `{id}` is held in this session."),
                "Responses are kept only by the session that sent them (the app, or one MCP connection), and only the last 64. Send the request again from here.",
            )
        })?;
    Ok((id.to_string(), origin, operation, candidates))
}

pub(crate) fn assist_accept(
    session: &AgentSession,
    args: &Map<String, Value>,
    dry_run: bool,
) -> ActionResult {
    session.require_author("Accepting an extracted fact")?;
    let (id, origin, operation, candidates) = request_identity(session, args)?;
    if operation != ProviderOperation::Extract {
        return Err(ActionError::new(
            "Only an extraction's suggestions can be accepted into canon.",
            "Use assist_keep to keep an answer, critique, or draft scratch in the notebook.",
        ));
    }
    let index = args.get("index").and_then(Value::as_u64).ok_or_else(|| {
        ActionError::new(
            "`index` is required.",
            "Give the `index` of one suggestion assist_extract returned.",
        )
    })? as usize;
    let suggestion = candidates.get(index).cloned().ok_or_else(|| {
        ActionError::new(
            format!("The response has no suggestion {index}."),
            format!("It has {}; use an index from 0.", candidates.len()),
        )
    })?;
    let names = author_names(session)?;
    let row = suggestion_row(index, &suggestion, &names);
    if row["acceptable"] != json!(true) {
        return Err(ActionError::new(
            "The suggestion names an entity this project does not have.",
            "Record the entity in Canon first, or leave the suggestion. Nothing was written.",
        ));
    }
    if dry_run {
        return Ok(
            json!({"dry_run": true, "changed": true, "would_record": row, "confidence": "proposed"}),
        );
    }
    let studio = studio_for(session)?;
    let accept = AcceptSuggestion {
        request_id: id.clone(),
        suggestion_index: index,
        suggestion,
        project_path: origin.project_path.clone(),
        scene_id: origin.scene_id.clone().unwrap_or_default(),
        scene_text: origin.scene_text.clone().unwrap_or_default(),
    };
    match crate::provider::provider_accept_suggestion(accept, provider(session)?, &studio) {
        Ok(_) => Ok(
            json!({"dry_run": false, "changed": true, "recorded": row, "confidence": "proposed"}),
        ),
        // The same suggestion again: it is in canon already, once.
        Err(error) if error.contains("already been accepted") => Ok(
            json!({"dry_run": false, "changed": false, "recorded": row, "confidence": "proposed"}),
        ),
        Err(error) => Err(ActionError::new(
            format!("The suggestion was not recorded: {error}"),
            "Nothing was written. Extract again from the saved scene if it changed.",
        )),
    }
}

pub(crate) fn assist_keep(
    session: &AgentSession,
    args: &Map<String, Value>,
    dry_run: bool,
) -> ActionResult {
    session.require_author("Keeping a response in the notebook")?;
    let (id, origin, _, _) = request_identity(session, args)?;
    let body = text(args, "text").ok_or_else(|| {
        ActionError::new(
            "`text` is required: what to keep.",
            "Give the response's text, edited as you like.",
        )
    })?;
    let notebook = session.project.snapshot().map_err(store_error)?.notebook;
    if notebook.iter().any(|n| n.body == body) {
        return Ok(json!({"dry_run": dry_run, "changed": false, "kept": body}));
    }
    if dry_run {
        return Ok(json!({"dry_run": true, "changed": true, "kept": body}));
    }
    let studio = studio_for(session)?;
    crate::provider::provider_capture_result(
        CaptureRequest {
            request_id: id,
            body: body.to_string(),
            project_path: origin.project_path,
        },
        provider(session)?,
        &studio,
    )
    .map_err(|error| {
        ActionError::new(
            format!("The response was not kept: {error}"),
            "Nothing was written. If the scene changed since, send the request again.",
        )
    })?;
    Ok(json!({"dry_run": false, "changed": true, "kept": body}))
}
