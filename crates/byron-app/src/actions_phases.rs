//! Actions for voice phases (B-34): how a character sounds over a stretch
//! of the story, as a SillyTavern V2 card's `data`. A phase has a span; a
//! kit carries the phases its scope can see as decided boundaries, and
//! Housecat never infers them from the text. Registered in
//! [`crate::actions`].

use byron_core::model::VoicePhase;
use byron_core::Scope;
use byron_studio::{PhaseId, Position};
use serde_json::{json, Map, Value};

use crate::actions::{store_error, text, ActionError, AgentSession};
use crate::actions_checks::resolve_entity;

type ActionResult = Result<Value, ActionError>;

/// The card fields the form edits, by their SillyTavern names. Any other
/// key a card holds (imported cards carry many) is kept as it is.
pub(crate) const CARD_FIELDS: [&str; 5] = [
    "description",
    "personality",
    "scenario",
    "mes_example",
    "system_prompt",
];

fn position(name: &str, value: &str) -> Result<Position, ActionError> {
    Position::parse(value).map_err(|e| {
        ActionError::new(
            format!("`{name}` is not a position: {e}"),
            format!("Give `{name}` as book.chapter.scene, for example 1.3.1."),
        )
    })
}

fn row(phase: &VoicePhase, entity_name: Option<String>) -> Value {
    json!({
        "id": phase.id.as_str(),
        "entity": phase.entity.as_str(),
        "entity_name": entity_name,
        "label": phase.label,
        "from": phase.from.to_string(),
        "until": phase.until.map(|p| p.to_string()),
        "examples_from_prose": phase.examples_from_prose,
        "card": phase.card,
    })
}

/// The name the session knows an entity by, if any.
fn known_name(session: &AgentSession, entity: &byron_studio::EntityId) -> Option<String> {
    let store = session.project.store();
    if session.scope().is_author() {
        return store
            .entity(entity, &Scope::Author)
            .ok()
            .flatten()
            .map(|e| e.canonical);
    }
    store
        .names_known_at(session.scope())
        .ok()?
        .into_iter()
        .find(|(id, _)| id == entity)
        .map(|(_, name)| name)
}

pub(crate) fn voice_phase_list(
    session: &AgentSession,
    args: &Map<String, Value>,
    _: bool,
) -> ActionResult {
    let scope = session.scope().clone();
    let entity = match text(args, "entity") {
        Some(wanted) => Some(resolve_entity(session, &scope, wanted)?),
        None => None,
    };
    let phases = session
        .project
        .store()
        .phases(&scope, entity.as_ref())
        .map_err(store_error)?;
    let author = scope.is_author();
    let rows: Vec<Value> = phases
        .iter()
        .map(|p| {
            let name = known_name(session, &p.entity);
            let mut p = p.clone();
            if !author {
                // The card's name is the author's; a reader gets the name
                // it has been told, or none.
                match &name {
                    Some(known) => {
                        p.card.insert("name".to_string(), json!(known));
                    }
                    None => {
                        p.card.remove("name");
                    }
                }
            }
            row(&p, name)
        })
        .collect();
    Ok(json!({ "phases": rows }))
}

fn derived_phase_id(key: &str) -> PhaseId {
    let hash = byron_core::chunker::chunk_id_for(
        &byron_studio::SceneId::from_string("voice_phase_save"),
        0,
        key,
    );
    PhaseId::from_string(format!("phase_{}", hash.as_str().trim_start_matches("ch_")))
}

pub(crate) fn voice_phase_save(
    session: &AgentSession,
    args: &Map<String, Value>,
    dry_run: bool,
) -> ActionResult {
    session.require_author("Defining a voice phase")?;
    let store = session.project.store();
    let all = store.phases(&Scope::Author, None).map_err(store_error)?;
    let given = |name: &str| args.get(name).and_then(Value::as_str).map(str::trim);

    let existing = match text(args, "id") {
        Some(id) => Some(all.iter().find(|p| p.id.as_str() == id).ok_or_else(|| {
            ActionError::new(
                format!("There is no voice phase `{id}`."),
                "Call voice_phase_list for the ids there are, or leave `id` out to add a phase.",
            )
        })?),
        None => None,
    };
    let entity = match (text(args, "entity"), existing) {
        (Some(wanted), _) => resolve_entity(session, &Scope::Author, wanted)?,
        (None, Some(p)) => p.entity.clone(),
        (None, None) => {
            return Err(ActionError::new(
                "`entity` is required for a new voice phase.",
                "Call again with `entity`, the id of a character from canon_at.",
            ))
        }
    };
    let label = match (text(args, "label"), existing) {
        (Some(label), _) => label.to_string(),
        (None, Some(p)) => p.label.clone(),
        (None, None) => {
            return Err(ActionError::new(
                "`label` is required for a new voice phase.",
                "Call again with `label`, for example \"before the exile\" or \"as Duke\".",
            ))
        }
    };
    let from = match (text(args, "from"), existing) {
        (Some(from), _) => position("from", from)?,
        (None, Some(p)) => p.from,
        (None, None) => {
            return Err(ActionError::new(
                "`from` is required for a new voice phase.",
                "Call again with `from`, where this voice starts, for example 1.1.1.",
            ))
        }
    };
    // Which phase: an `id`, else a `request_key`, else the same label for
    // the same character is the same phase.
    let id = match (existing, text(args, "request_key")) {
        (Some(p), _) => p.id.clone(),
        (None, Some(key)) => derived_phase_id(key),
        (None, None) => derived_phase_id(&format!("{}\u{1f}{label}", entity.as_str())),
    };
    let existing = existing.or_else(|| all.iter().find(|p| p.id == id));
    let until = match given("until") {
        Some("") => None,
        Some(until) => Some(position("until", until)?),
        None => existing.and_then(|p| p.until),
    };
    let mut card = existing.map(|p| p.card.clone()).unwrap_or_default();
    for field in CARD_FIELDS {
        match given(field) {
            Some("") => {
                card.remove(field);
            }
            Some(value) => {
                card.insert(field.to_string(), json!(value));
            }
            None => {}
        }
    }
    if !card.contains_key("name") {
        if let Some(name) = known_name(session, &entity) {
            card.insert("name".to_string(), json!(name));
        }
    }
    let examples_from_prose = match args.get("examples_from_prose") {
        Some(Value::Bool(b)) => *b,
        _ => existing.is_some_and(|p| p.examples_from_prose),
    };
    let phase = VoicePhase {
        id,
        entity,
        label,
        from,
        until,
        card,
        examples_from_prose,
    };
    let same =
        existing.is_some_and(|p| serde_json::to_value(p).ok() == serde_json::to_value(&phase).ok());
    if !same && !dry_run {
        session.project.upsert_phase(phase.clone()).map_err(|e| {
            ActionError::new(
                format!("The voice phase was not saved: {e:#}"),
                "Nothing was changed. Fix what the message names and call again.",
            )
        })?;
    }
    Ok(json!({
        "dry_run": dry_run,
        "changed": !same,
        "created": existing.is_none(),
        "phase": row(&phase, known_name(session, &phase.entity)),
    }))
}
