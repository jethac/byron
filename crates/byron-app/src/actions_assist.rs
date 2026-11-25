//! Model assistance as registry actions: ask the canon a question, have a
//! scene critiqued, and extract facts from a scene to accept one by one.
//! Registered in [`crate::actions`].
//!
//! Rules (TDD §7, PRD "provider assistance"):
//! - **What is sent is seen first.** A dry run returns the itemised context,
//!   the exact messages, the provider, endpoint, model and budget, and an
//!   `approval` token. A send must quote that token. If anything under the
//!   request has moved since the preview (the scene, the canon, the
//!   settings), the token no longer matches and nothing is sent.
//! - **The context is the session's.** It is built with the session's own
//!   scope, from the same scope-checked queries the leak tests cover. A
//!   reader or translator session's request never holds what that scope
//!   cannot see: no later facts, no unrevealed names, no author's notes or
//!   citations, no continuity findings.
//! - **Nothing reaches the manuscript.** A response is returned, not
//!   written. The author may keep it in the notebook (`assist_keep`) or
//!   accept an extracted fact (`assist_accept`), which is recorded as
//!   `proposed` with the model as its provenance.
//! - **No call without canon.** An ask with no established facts at the
//!   position answers "not established" without calling a model.

use std::collections::HashMap;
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

/// One item of what a request carries, for the itemised preview.
struct Item {
    kind: &'static str,
    label: String,
    text: String,
}

/// A request built and ready to send, or to show.
struct Prepared {
    operation: ProviderOperation,
    origin: RequestOrigin,
    items: Vec<Item>,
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
    /// with which settings, from which project and scene.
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
            "items": self.items.iter().map(|item| json!({
                "kind": item.kind,
                "label": item.label,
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
    }
}

fn role_word(operation: ProviderOperation) -> &'static str {
    match operation {
        ProviderOperation::Ask => "ask",
        ProviderOperation::Critique => "critic",
        ProviderOperation::Extract => "extractor",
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
    system: &str,
    user: String,
) -> Result<Prepared, ActionError> {
    let state = provider(session)?;
    let view = state.0.settings_view();
    let role = match operation {
        ProviderOperation::Ask => byron_providers::Role::Ask,
        ProviderOperation::Critique => byron_providers::Role::Critic,
        ProviderOperation::Extract => byron_providers::Role::Extractor,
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
                "What would be sent is not what was previewed: the scene, the canon or the model settings changed since.",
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
    // The same view canon_at gives this session at that point: scoped,
    // leak-tested, and without the author's citations for other scopes.
    let canon = crate::actions::call(session, "canon_at", &json!({ "upto": at.to_string() }))?;
    // canon_at narrowed to a point names entities as a reader there knows
    // them. The author knows who everyone is; facts stay limited to what is
    // revealed by then either way.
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
        // Nothing established: a model could only answer from its own
        // knowledge, so it is not asked.
        return Ok(json!({
            "dry_run": dry_run,
            "changed": false,
            "sent": false,
            "established": false,
            "text": format!("Not established: no canon fact is revealed by {at}."),
            "evidence": [],
        }));
    }
    let mut items: Vec<Item> = facts
        .iter()
        .enumerate()
        .map(|(index, fact)| Item {
            kind: "fact",
            label: format!(
                "Fact {} ({})",
                index + 1,
                fact["id"].as_str().unwrap_or_default()
            ),
            text: fact_line(fact, &names),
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
        items.push(Item {
            kind: "names",
            label: "Names in effect".into(),
            text: in_effect.join("; "),
        });
    }
    items.push(Item {
        kind: "question",
        label: "Question".into(),
        text: question.to_string(),
    });
    let fact_lines: Vec<String> = items
        .iter()
        .filter(|i| i.kind == "fact")
        .enumerate()
        .map(|(index, item)| format!("{}. {}", index + 1, item.text))
        .collect();
    let mut user = format!(
        "Established canon facts at position {at}:\n{}",
        fact_lines.join("\n")
    );
    if !in_effect.is_empty() {
        user.push_str(&format!(
            "\n\nNames in effect at this position: {}.",
            in_effect.join("; ")
        ));
    }
    user.push_str(&format!("\n\nQuestion: {question}"));
    let origin = RequestOrigin {
        project_path: session.project.path().to_string_lossy().into_owned(),
        scene_id: None,
        scene_text: None,
    };
    let evidence: Vec<Value> = facts.iter().map(|f| f["id"].clone()).collect();
    let prepared = prepare(
        session,
        ProviderOperation::Ask,
        origin,
        items,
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
    let mut items = vec![Item {
        kind: "scene",
        label: format!(
            "Saved text of \u{201c}{}\u{201d} at {}{}",
            scene.title,
            scene.position,
            if cut { ", truncated" } else { "" }
        ),
        text: body.clone(),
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
            items.push(Item {
                kind: "findings",
                label: format!("{} continuity finding(s) for this scene", findings.len()),
                text: findings.join("\n"),
            });
        }
    }
    let user = format!(
        "Scene \u{201c}{}\u{201d} at position {} (the saved text):\n{body}\n{}\nCritique this scene: continuity with the established canon, pacing, clarity, and anything a reader would trip over. Be specific and concise.",
        scene.title,
        scene.position,
        if findings.is_empty() {
            "\nNo existing findings for this scene.\n".to_string()
        } else {
            format!("\nExisting continuity findings for this scene:\n{}\n", findings.join("\n"))
        }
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
        CRITIQUE_SYSTEM,
        user,
    )?;
    let mut out = preview_or_send(session, args, dry_run, prepared)?;
    out["scene"] = json!({"id": scene.id.as_str(), "title": scene.title, "position": scene.position.to_string()});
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
    let items = vec![
        Item {
            kind: "scene",
            label: format!(
                "Saved text of \u{201c}{}\u{201d} at {}{}",
                scene.title,
                scene.position,
                if cut { ", truncated" } else { "" }
            ),
            text: body.clone(),
        },
        Item {
            kind: "entities",
            label: format!("{} known entities", entity_lines.len()),
            text: entity_lines.join("\n"),
        },
    ];
    let user = format!(
        "Scene \u{201c}{}\u{201d} at position {} (the saved text):\n{body}\n\nKnown entities:\n{}\n\nExtract canon facts asserted by this scene. Respond with JSON only:\n{{\"facts\": [{{\"subject\": \"<entity id>\", \"predicate\": \"<present-tense verb phrase>\", \"object\": {{\"literal\": \"<text>\"}} | {{\"entity\": \"<entity id>\"}}, \"true_from\": \"<book.chapter.scene>\", \"revealed_at\": \"<book.chapter.scene>\"}}]}}\nUse only entity ids from the list for subjects and entity objects. Omit facts that are not clearly asserted by the scene.",
        scene.title,
        scene.position,
        if entity_lines.is_empty() {
            "(none registered yet)".to_string()
        } else {
            entity_lines.join("\n")
        }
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
            "Use assist_keep to keep an answer or a critique in the notebook.",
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
