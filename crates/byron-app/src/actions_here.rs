//! What the Desk shows beside the text: the canon true and known where the
//! author is writing (B-14), and the names used there before the reader
//! learns them (B-15). Registered in [`crate::actions`]. Both read the
//! author's canon, so both need an Author session.

use byron_core::checker::{early_names, name_spans};
use byron_core::Scope;
use byron_studio::{FactObject, Position};
use serde_json::{json, Map, Value};

use crate::actions::{store_error, text, ActionError, AgentSession};

type ActionResult = Result<Value, ActionError>;

fn at(args: &Map<String, Value>) -> Result<Position, ActionError> {
    let value = text(args, "at").ok_or_else(|| {
        ActionError::new(
            "`at` is required.",
            "Call again with `at`, the scene's position, for example 1.3.1.",
        )
    })?;
    Position::parse(value).map_err(|e| {
        ActionError::new(
            format!("`at` is not a position: {e}"),
            "Give `at` as book.chapter.scene, for example 1.3.1.",
        )
    })
}

/// The prose to look at: `text` when given (a draft not saved yet), else
/// the saved text of the scene at `at`.
fn prose(
    session: &AgentSession,
    args: &Map<String, Value>,
    at: Position,
) -> Result<String, ActionError> {
    if let Some(text) = args.get("text").and_then(Value::as_str) {
        return Ok(text.to_string());
    }
    let snapshot = session.project.snapshot().map_err(store_error)?;
    Ok(snapshot
        .scenes
        .iter()
        .find(|s| s.position == at)
        .map(|s| s.text.clone())
        .unwrap_or_default())
}

pub(crate) fn canon_here(
    session: &AgentSession,
    args: &Map<String, Value>,
    _: bool,
) -> ActionResult {
    session.require_author("Canon at the cursor")?;
    let at = at(args)?;
    let text = prose(session, args, at)?;
    let store = session.project.store();
    let reader = Scope::Reader { upto: at };
    let entities = store.entities(&Scope::Author, None).map_err(store_error)?;
    let aliases = store.aliases(&Scope::Author, None).map_err(store_error)?;
    let known = store.names_known_at(&reader).map_err(store_error)?;
    let snapshot = session.project.snapshot().map_err(store_error)?;
    let name_of = |id: &byron_studio::EntityId| {
        known
            .iter()
            .find(|(k, _)| k == id)
            .map(|(_, n)| n.clone())
            .or_else(|| {
                entities
                    .iter()
                    .find(|e| &e.id == id)
                    .map(|e| e.canonical.clone())
            })
            .unwrap_or_else(|| id.as_str().to_string())
    };
    let statement = |f: &byron_studio::Fact| {
        let value = match &f.object {
            FactObject::Literal(t) => t.clone(),
            FactObject::Entity(e) => name_of(e),
        };
        format!("{} {value}", f.predicate)
    };
    let mut rows = Vec::new();
    for entity in &entities {
        // Mentioned here: by its author's name or by any of its names.
        let names: Vec<&str> = std::iter::once(entity.canonical.as_str())
            .chain(
                aliases
                    .iter()
                    .filter(|a| a.entity == entity.id)
                    .map(|a| a.name.as_str()),
            )
            .collect();
        if !names.iter().any(|n| !name_spans(&text, n).is_empty()) {
            continue;
        }
        let met = known.iter().any(|(id, _)| id == &entity.id);
        // The names the reader knows here, the one learned last first.
        let mut current: Vec<&byron_studio::Alias> = aliases
            .iter()
            .filter(|a| {
                a.entity == entity.id
                    && a.known_from <= at
                    && a.known_until.is_none_or(|until| at < until)
            })
            .collect();
        current.sort_by_key(|a| std::cmp::Reverse(a.known_from));
        let known_as: Vec<String> = current.iter().map(|a| a.name.clone()).collect();
        let past: Vec<String> = aliases
            .iter()
            .filter(|a| a.entity == entity.id && a.known_until.is_some_and(|until| until <= at))
            .map(|a| a.name.clone())
            .collect();
        let true_here: Vec<String> = store
            .facts_true_at(&reader, &entity.id, &at)
            .map_err(store_error)?
            .iter()
            .map(statement)
            .collect();
        let later: Vec<Value> = snapshot
            .facts
            .iter()
            .filter(|f| f.subject == entity.id && f.revealed_at > at)
            .map(|f| json!({ "statement": statement(f), "revealed_at": f.revealed_at.to_string() }))
            .collect();
        let voice = store
            .phases(&Scope::Author, Some(&entity.id))
            .map_err(store_error)?
            .into_iter()
            .find(|p| p.from <= at && p.until.is_none_or(|until| at < until))
            .map(|p| p.label);
        rows.push(json!({
            "id": entity.id.as_str(),
            "name": entity.canonical,
            "met": met,
            "known_as": known_as,
            "no_longer_known_as": past,
            "true_here": true_here,
            "voice": voice,
            "later": later,
        }));
    }
    Ok(json!({ "at": at.to_string(), "entities": rows }))
}

pub(crate) fn prose_early_names(
    session: &AgentSession,
    args: &Map<String, Value>,
    _: bool,
) -> ActionResult {
    session.require_author("Checking names in a draft")?;
    let at = at(args)?;
    let text = prose(session, args, at)?;
    let store = session.project.store();
    let entities = store.entities(&Scope::Author, None).map_err(store_error)?;
    let aliases = store.aliases(&Scope::Author, None).map_err(store_error)?;
    let found: Vec<Value> = early_names(&text, &at, &aliases, &entities)
        .iter()
        .map(|n| {
            let reason = match n.known_from {
                Some(from) => format!(
                    "The reader does not learn \u{201c}{}\u{201d} until {from}.",
                    n.name
                ),
                None => format!(
                    "\u{201c}{}\u{201d} is your name for them; no name the reader knows at {at} covers it.",
                    n.name
                ),
            };
            json!({
                "byte_start": n.start,
                "byte_end": n.end,
                "name": n.name,
                "entity": n.entity.as_str(),
                "known_from": n.known_from.map(|p| p.to_string()),
                "reason": reason,
            })
        })
        .collect();
    Ok(json!({ "at": at.to_string(), "count": found.len(), "names": found }))
}
