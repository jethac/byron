//! Actions for the Ledger: ideas caught before they have a place in the
//! story, the threads they become, and whether each promise is open,
//! overdue, paid or dropped. Registered in [`crate::actions`].
//!
//! An idea is a thread with no position. No scope but the author's can see
//! one, because every scope predicate needs a position to admit a row.

use byron_core::model::{EvidenceRef, Thread, ThreadStatus};
use byron_core::Scope;
use byron_studio::Position;
use serde_json::{json, Map, Value};

use crate::actions::{store_error, text, ActionError, AgentSession};
use crate::actions_checks::resolve_entity;
use std::collections::HashMap;

type ActionResult = Result<Value, ActionError>;

fn status_name(status: ThreadStatus) -> &'static str {
    match status {
        ThreadStatus::Bunny => "idea",
        ThreadStatus::Open => "open",
        ThreadStatus::Paid => "paid",
        ThreadStatus::Dropped => "dropped",
    }
}

/// The author's name for each entity, by id.
fn entity_names(session: &AgentSession) -> Result<HashMap<String, String>, ActionError> {
    Ok(session
        .project
        .store()
        .entities(&Scope::Author, None)
        .map_err(store_error)?
        .into_iter()
        .map(|e| (e.id.as_str().to_string(), e.canonical))
        .collect())
}

fn row(
    thread: &Thread,
    author: bool,
    attention: &[String],
    names: &HashMap<String, String>,
) -> Value {
    let mut row = json!({
        "id": thread.id.as_str(),
        "title": thread.title,
        "status": status_name(thread.status),
        "opened_at": thread.opened_at.map(|p| p.to_string()),
        "paid_at": thread.paid_at.map(|p| p.to_string()),
        "max_gap": thread.max_gap,
        "load_bearing": thread.load_bearing,
    });
    if author {
        // Notes are the author's notebook; the check's warnings name what
        // the story has not paid yet. Neither leaves an Author scope.
        row["notes"] = json!(thread.notes);
        row["overdue"] = json!(!attention.is_empty());
        row["attention"] = json!(attention);
        // Who the thread concerns, by the author's names for them.
        row["entities"] = json!(thread
            .entities
            .iter()
            .map(|id| json!({
                "id": id.as_str(),
                "name": names.get(id.as_str()).cloned().unwrap_or_default(),
            }))
            .collect::<Vec<_>>());
    }
    row
}

fn position(name: &str, value: &str) -> Result<Position, ActionError> {
    Position::parse(value).map_err(|e| {
        ActionError::new(
            format!("`{name}` is not a position: {e}"),
            format!("Give `{name}` as book.chapter.scene, for example 1.3.1."),
        )
    })
}

fn need<'a>(
    args: &'a Map<String, Value>,
    name: &str,
    example: &str,
) -> Result<&'a str, ActionError> {
    text(args, name).ok_or_else(|| {
        ActionError::new(
            format!("`{name}` is required."),
            format!("Call again with `{name}`, for example {example}."),
        )
    })
}

/// The author's threads, ideas included.
fn all_threads(session: &AgentSession) -> Result<Vec<Thread>, ActionError> {
    session
        .project
        .store()
        .threads(&Scope::Author, true)
        .map_err(store_error)
}

/// A thread by id, or by its exact title when one thread has it.
fn find(threads: &[Thread], wanted: &str) -> Result<Thread, ActionError> {
    if let Some(thread) = threads.iter().find(|t| t.id.as_str() == wanted) {
        return Ok(thread.clone());
    }
    let named: Vec<&Thread> = threads.iter().filter(|t| t.title == wanted).collect();
    match named.as_slice() {
        [one] => Ok((*one).clone()),
        [] => Err(ActionError::new(
            format!("There is no thread or idea `{wanted}`."),
            "Call thread_list and use an id or an exact title from it.",
        )),
        _ => Err(ActionError::new(
            format!("More than one thread is titled `{wanted}`."),
            "Call thread_list and use the id of the one you mean.",
        )),
    }
}

fn save(session: &AgentSession, thread: Thread) -> Result<(), ActionError> {
    session
        .project
        .upsert_thread(thread)
        .map(|_| ())
        .map_err(|e| {
            ActionError::new(
                format!("The thread was not saved: {e:#}"),
                "Nothing was changed. Fix what the message names and call again.",
            )
        })
}

fn outcome(
    session: &AgentSession,
    dry_run: bool,
    changed: bool,
    thread: &Thread,
) -> Result<Value, ActionError> {
    let names = entity_names(session)?;
    Ok(json!({ "dry_run": dry_run, "changed": changed, "thread": row(thread, true, &[], &names) }))
}

pub(crate) fn thread_list(session: &AgentSession, _: &Map<String, Value>, _: bool) -> ActionResult {
    let scope = session.scope().clone();
    let author = scope.is_author();
    let store = session.project.store();
    let threads = store.threads(&scope, true).map_err(store_error)?;
    // The continuity check decides what is overdue, so the Ledger and the
    // check never disagree. Its warnings are the author's.
    let findings = if author {
        byron_core::checker::check(store, &Scope::Author).map_err(store_error)?
    } else {
        Vec::new()
    };
    let names = if author {
        entity_names(session)?
    } else {
        HashMap::new()
    };
    let mut counts = [0usize; 5];
    let rows: Vec<Value> = threads
        .iter()
        .map(|thread| {
            let attention: Vec<String> = findings
                .iter()
                .filter(|f| {
                    matches!(
                        f.rule.as_str(),
                        byron_core::checker::RULE_DROPPED_THREAD
                            | byron_core::checker::RULE_OVERDUE_PAYOFF
                    ) && f
                        .evidence
                        .iter()
                        .any(|e| matches!(e, EvidenceRef::Thread(id) if id == &thread.id))
                })
                .map(|f| f.message.clone())
                .collect();
            let slot = match thread.status {
                ThreadStatus::Bunny => 0,
                ThreadStatus::Open if !attention.is_empty() => 2,
                ThreadStatus::Open => 1,
                ThreadStatus::Paid => 3,
                ThreadStatus::Dropped => 4,
            };
            counts[slot] += 1;
            row(thread, author, &attention, &names)
        })
        .collect();
    let mut result = json!({
        "threads": rows,
        "counts": { "open": counts[1] + counts[2], "paid": counts[3], "dropped": counts[4] },
    });
    if author {
        result["counts"]["ideas"] = json!(counts[0]);
        result["counts"]["overdue"] = json!(counts[2]);
    }
    Ok(result)
}

pub(crate) fn thread_idea_add(
    session: &AgentSession,
    args: &Map<String, Value>,
    dry_run: bool,
) -> ActionResult {
    session.require_author("Catching an idea")?;
    let title = need(args, "title", "\"The lighthouse keeper knows\"")?;
    let notes = text(args, "notes");
    let threads = all_threads(session)?;
    // The same title is the same idea, whatever it has become since.
    if let Some(existing) = threads.iter().find(|t| t.title == title) {
        let mut thread = existing.clone();
        let changed = notes.is_some_and(|n| n != thread.notes);
        if let Some(notes) = notes {
            thread.notes = notes.to_string();
        }
        if changed && !dry_run {
            save(session, thread.clone())?;
        }
        return outcome(session, dry_run, changed, &thread);
    }
    let thread = Thread::new_bunny(title, notes.unwrap_or_default());
    if !dry_run {
        save(session, thread.clone())?;
    }
    outcome(session, dry_run, true, &thread)
}

pub(crate) fn thread_promote(
    session: &AgentSession,
    args: &Map<String, Value>,
    dry_run: bool,
) -> ActionResult {
    session.require_author("Promoting an idea")?;
    let wanted = need(args, "thread", "an id or title from thread_list")?;
    let opened_at = position("opened_at", need(args, "opened_at", "\"1.3.1\"")?)?;
    let mut thread = find(&all_threads(session)?, wanted)?;
    let before = serde_json::to_value(&thread).ok();
    match thread.status {
        ThreadStatus::Bunny | ThreadStatus::Open => {}
        other => {
            return Err(ActionError::new(
                format!("`{}` is {}.", thread.title, status_name(other)),
                "Call thread_reopen first if the story takes it up again.",
            ))
        }
    }
    thread.promote(opened_at);
    if let Some(gap) = args.get("max_gap").and_then(Value::as_u64) {
        thread.max_gap = Some(gap.min(u32::MAX as u64) as u32);
    }
    if let Some(load_bearing) = args.get("load_bearing").and_then(Value::as_bool) {
        thread.load_bearing = load_bearing;
    }
    let changed = serde_json::to_value(&thread).ok() != before;
    if changed && !dry_run {
        save(session, thread.clone())?;
    }
    outcome(session, dry_run, changed, &thread)
}

pub(crate) fn thread_pay(
    session: &AgentSession,
    args: &Map<String, Value>,
    dry_run: bool,
) -> ActionResult {
    session.require_author("Paying off a thread")?;
    let wanted = need(args, "thread", "an id or title from thread_list")?;
    let paid_at = position("paid_at", need(args, "paid_at", "\"1.9.2\"")?)?;
    let mut thread = find(&all_threads(session)?, wanted)?;
    match thread.status {
        ThreadStatus::Open | ThreadStatus::Paid => {}
        ThreadStatus::Bunny => {
            return Err(ActionError::new(
                format!("`{}` is still an idea.", thread.title),
                "Give it a place in the story first with thread_promote.",
            ))
        }
        ThreadStatus::Dropped => {
            return Err(ActionError::new(
                format!("`{}` is dropped.", thread.title),
                "Call thread_reopen first if the story pays it after all.",
            ))
        }
    }
    if thread.opened_at.is_some_and(|opened| paid_at < opened) {
        return Err(ActionError::new(
            format!(
                "`paid_at` {paid_at} is before the thread opens at {}.",
                thread.opened_at.map(|p| p.to_string()).unwrap_or_default()
            ),
            "Give the position where the promise is kept, at or after where it was made.",
        ));
    }
    let changed = thread.status != ThreadStatus::Paid || thread.paid_at != Some(paid_at);
    thread.status = ThreadStatus::Paid;
    thread.paid_at = Some(paid_at);
    if changed && !dry_run {
        save(session, thread.clone())?;
    }
    outcome(session, dry_run, changed, &thread)
}

pub(crate) fn thread_drop(
    session: &AgentSession,
    args: &Map<String, Value>,
    dry_run: bool,
) -> ActionResult {
    session.require_author("Dropping a thread")?;
    let wanted = need(args, "thread", "an id or title from thread_list")?;
    let mut thread = find(&all_threads(session)?, wanted)?;
    if thread.status == ThreadStatus::Bunny {
        return Err(ActionError::new(
            format!("`{}` is still an idea.", thread.title),
            "An idea has made no promise to the reader, so there is nothing to drop. Leave it, or promote it first with thread_promote.",
        ));
    }
    let changed = thread.status != ThreadStatus::Dropped;
    // A recorded payoff is kept: dropping settles the thread, it does not
    // rewrite where it was paid. Readers see `paid_at` only while the
    // status is `paid`.
    thread.status = ThreadStatus::Dropped;
    if changed && !dry_run {
        save(session, thread.clone())?;
    }
    outcome(session, dry_run, changed, &thread)
}

pub(crate) fn thread_reopen(
    session: &AgentSession,
    args: &Map<String, Value>,
    dry_run: bool,
) -> ActionResult {
    session.require_author("Reopening a thread")?;
    let wanted = need(args, "thread", "an id or title from thread_list")?;
    let mut thread = find(&all_threads(session)?, wanted)?;
    if thread.status == ThreadStatus::Bunny {
        return Err(ActionError::new(
            format!("`{}` is still an idea.", thread.title),
            "Give it a place in the story with thread_promote.",
        ));
    }
    let changed = thread.status != ThreadStatus::Open;
    thread.status = ThreadStatus::Open;
    thread.paid_at = None;
    if changed && !dry_run {
        save(session, thread.clone())?;
    }
    outcome(session, dry_run, changed, &thread)
}

/// Change what a thread is: its title, notes, where it opens, how long it
/// may go quiet, whether the plot rests on it, and who it concerns. Only
/// what is given changes; its status and payoff stay as they are.
pub(crate) fn thread_edit(
    session: &AgentSession,
    args: &Map<String, Value>,
    dry_run: bool,
) -> ActionResult {
    session.require_author("Editing a thread")?;
    let wanted = need(args, "thread", "an id or title from thread_list")?;
    let threads = all_threads(session)?;
    let mut thread = find(&threads, wanted)?;
    let before = serde_json::to_value(&thread).ok();
    if let Some(title) = args.get("title").and_then(Value::as_str) {
        let title = title.trim();
        if title.is_empty() {
            return Err(ActionError::new(
                "`title` is empty.",
                "Give the thread a title, or leave `title` out to keep the one it has.",
            ));
        }
        if threads
            .iter()
            .any(|t| t.id != thread.id && t.title == title)
        {
            return Err(ActionError::new(
                format!("Another thread is already titled `{title}`."),
                "Choose a title of its own, so the thread can be found by it.",
            ));
        }
        thread.title = title.to_string();
    }
    if let Some(notes) = args.get("notes").and_then(Value::as_str) {
        thread.notes = notes.to_string();
    }
    if let Some(opened) = text(args, "opened_at") {
        if thread.status == ThreadStatus::Bunny {
            return Err(ActionError::new(
                format!(
                    "`{}` is still an idea, with no place in the story.",
                    thread.title
                ),
                "Give it its place with thread_promote.",
            ));
        }
        let opened = position("opened_at", opened)?;
        if thread.paid_at.is_some_and(|paid| paid < opened) {
            return Err(ActionError::new(
                format!(
                    "`opened_at` {opened} is after the thread is paid at {}.",
                    thread.paid_at.map(|p| p.to_string()).unwrap_or_default()
                ),
                "A promise is made before it is kept: give a position at or before the payoff.",
            ));
        }
        thread.opened_at = Some(opened);
    }
    // A string, as `plan_save`'s `until` is: empty clears it.
    if let Some(gap) = args.get("max_gap").and_then(Value::as_str) {
        let gap = gap.trim();
        thread.max_gap = if gap.is_empty() {
            None
        } else {
            Some(gap.parse::<u32>().map_err(|_| {
                ActionError::new(
                    format!("`max_gap` is `{gap}`."),
                    "Give a whole number of chapters, or an empty value for no limit.",
                )
            })?)
        };
    }
    if let Some(load_bearing) = args.get("load_bearing").and_then(Value::as_bool) {
        thread.load_bearing = load_bearing;
    }
    if let Some(list) = args.get("entities").and_then(Value::as_str) {
        let mut ids = Vec::new();
        for wanted in list.split(',').map(str::trim).filter(|w| !w.is_empty()) {
            let id = resolve_entity(session, &Scope::Author, wanted)?;
            if !ids.contains(&id) {
                ids.push(id);
            }
        }
        thread.entities = ids;
    }
    let changed = serde_json::to_value(&thread).ok() != before;
    if changed && !dry_run {
        save(session, thread.clone())?;
    }
    outcome(session, dry_run, changed, &thread)
}
