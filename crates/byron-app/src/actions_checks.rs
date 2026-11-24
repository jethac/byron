//! Actions that ask questions of the canon rather than change it: what is
//! true at a point of the story, the continuity check, and the kit leak
//! test. Registered in [`crate::actions`].

use byron_core::Scope;
use byron_studio::{EntityId, Position};
use serde_json::{json, Map, Value};

use crate::actions::{store_error, text, ActionError, AgentSession};

type ActionResult = Result<Value, ActionError>;

/// Find an entity by its id, by a name the scope knows it by, or (for the
/// author) by the author's own name for it. A scope that has not been told
/// a name cannot use it to find the entity.
pub(crate) fn resolve_entity(
    session: &AgentSession,
    scope: &Scope,
    wanted: &str,
) -> Result<EntityId, ActionError> {
    let store = session.project.store();
    let entities = store.entities(scope, None).map_err(store_error)?;
    if let Some(e) = entities.iter().find(|e| e.id.as_str() == wanted) {
        return Ok(e.id.clone());
    }
    if scope.is_author() {
        let named: Vec<_> = entities.iter().filter(|e| e.canonical == wanted).collect();
        match named.as_slice() {
            [one] => return Ok(one.id.clone()),
            [] => {}
            several => {
                return Err(ActionError::new(
                    format!("{} entities are named `{wanted}`.", several.len()),
                    format!(
                        "Use the id of the one you mean: {}.",
                        several
                            .iter()
                            .map(|e| format!(
                                "`{}` ({})",
                                e.id.as_str(),
                                byron_core::scope::kind_str(e.kind)
                            ))
                            .collect::<Vec<_>>()
                            .join(" or ")
                    ),
                ))
            }
        }
    }
    let known = store.names_known_at(scope).map_err(store_error)?;
    if let Some((id, _)) = known.iter().find(|(_, name)| name == wanted) {
        return Ok(id.clone());
    }
    Err(ActionError::new(
        format!("No entity `{wanted}` is visible in this scope."),
        "Call canon_at to list the entities this scope can see, and use an id or a name from it.",
    ))
}

/// A chapter number (`3`) or a full position (`1.3.2`). A bare chapter is
/// its first scene as a start and its end as a finish.
fn range_side(name: &str, value: &str, start: bool) -> Result<Position, ActionError> {
    let bad = |e: String| {
        ActionError::new(
            format!("`{name}` is not a chapter or a position: {e}"),
            format!("Give `{name}` as a chapter number such as 3, or as book.chapter.scene such as 1.3.1."),
        )
    };
    if !value.contains('.') {
        let chapter: u32 = value.parse().map_err(|_| bad(format!("{value:?}")))?;
        return Ok(if start {
            Position::new(1, chapter, 1)
        } else {
            Position::end_of_chapter(1, chapter)
        });
    }
    Position::parse(value).map_err(|e| bad(e.to_string()))
}

pub(crate) fn canon_true_at(
    session: &AgentSession,
    args: &Map<String, Value>,
    _: bool,
) -> ActionResult {
    let scope = session.scope().clone();
    let wanted = text(args, "entity").ok_or_else(|| {
        ActionError::new(
            "`entity` is required.",
            "Call again with `entity`: an id or a name from canon_at.",
        )
    })?;
    let at_text = text(args, "at").ok_or_else(|| {
        ActionError::new(
            "`at` is required.",
            "Call again with `at`: a story position such as 1.3.1.",
        )
    })?;
    let at = Position::parse(at_text).map_err(|e| {
        ActionError::new(
            format!("`at` is not a position: {e}"),
            "Give `at` as book.chapter.scene, for example 1.3.1.",
        )
    })?;
    let entity = resolve_entity(session, &scope, wanted)?;
    let facts = session
        .project
        .store()
        .facts_true_at(&scope, &entity, &at)
        .map_err(store_error)?;
    let author = scope.is_author();
    let facts: Vec<Value> = facts
        .iter()
        .map(|f| {
            let mut wire = byron_formats::wire::WireFact::from_model(f);
            if !author {
                // The author's source citation never leaves an Author scope.
                wire.note = String::new();
            }
            serde_json::to_value(wire).unwrap_or(Value::Null)
        })
        .collect();
    Ok(json!({ "entity": entity.as_str(), "at": at.to_string(), "facts": facts }))
}

pub(crate) fn continuity_check(
    session: &AgentSession,
    args: &Map<String, Value>,
    _: bool,
) -> ActionResult {
    // A finding names what the prose gives away too early, so the list
    // itself is something only the author may read.
    session.require_author("The continuity check")?;
    let store = session.project.store();
    let range = match (text(args, "from"), text(args, "until")) {
        (None, None) => None,
        (Some(from), Some(until)) => Some((
            range_side("from", from, true)?,
            range_side("until", until, false)?,
        )),
        _ => {
            return Err(ActionError::new(
                "`from` and `until` go together.",
                "Give both to check a range, or neither to check the whole story.",
            ))
        }
    };
    let findings = match &range {
        None => byron_core::checker::check(store, &Scope::Author),
        Some((from, until)) => byron_core::checker::check_range(store, &Scope::Author, from, until),
    }
    .map_err(store_error)?;
    let rows: Vec<Value> = findings
        .iter()
        .map(|f| serde_json::to_value(f).unwrap_or(Value::Null))
        .collect();
    Ok(json!({
        "checked": match &range {
            None => json!("the whole story"),
            Some((from, until)) => json!({ "from": from.to_string(), "until": until.to_string() }),
        },
        "count": rows.len(),
        "findings": rows,
    }))
}

/// The last (book, chapter) that has prose, from a zero-padded sort key.
fn last_chapter(key: &str) -> Option<(u16, u32)> {
    let mut parts = key.split('.');
    Some((parts.next()?.parse().ok()?, parts.next()?.parse().ok()?))
}

pub(crate) fn kit_leak_test(
    session: &AgentSession,
    _: &Map<String, Value>,
    _: bool,
) -> ActionResult {
    session.require_author("The kit leak test")?;
    let store = session.project.store();
    let last = store
        .max_position_sort()
        .map_err(store_error)?
        .and_then(|key| last_chapter(&key));
    let Some((book, chapter)) = last else {
        return Ok(
            json!({ "passed": true, "checks": [], "note": "The project has no prose to leak." }),
        );
    };
    let upto = Position::end_of_chapter(book, chapter);
    let scopes = [
        Scope::Reader { upto },
        Scope::Translator {
            upto,
            redact: Default::default(),
        },
    ];
    // The kits are written outside the project, and removed when clean.
    static RUN: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
    let work = std::env::temp_dir().join(format!(
        "byron-leaktest-{}-{}",
        std::process::id(),
        RUN.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
    ));
    let report = byron_formats::run_leaktest(store, &scopes, &work).map_err(|e| {
        ActionError::new(
            format!("The leak test could not run: {e:#}"),
            "Check that the system temporary folder is writable, then try again.",
        )
    })?;
    let checks: Vec<Value> = report
        .results
        .iter()
        .map(|c| json!({ "name": c.name, "passed": c.passed, "detail": c.detail }))
        .collect();
    if report.is_clean() {
        let _ = std::fs::remove_dir_all(&work);
        return Ok(json!({ "passed": true, "checks": checks }));
    }
    Ok(json!({
        "passed": false,
        "checks": checks,
        "kits_kept_at": work.to_string_lossy(),
        "next": "Do not send a kit until this passes. The failing checks name the file and the text that leaked.",
    }))
}
