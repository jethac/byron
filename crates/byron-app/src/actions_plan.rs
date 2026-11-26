//! Actions for the plan: nodes with spans, summaries and the threads and
//! facts they carry (B-32), and the nodes that cover a position, which the
//! Desk shows above the editor (B-17). Registered in [`crate::actions`].
//!
//! A node's summary and its links are the author's, written with
//! hindsight; the store blanks them for every other scope, and so do these
//! rows. Only the synopsis is meant to leave the app.

use byron_core::model::{NodeStatus, PlanNode};
use byron_core::Scope;
use byron_studio::{FactId, NodeId, Position, ThreadId};
use serde_json::{json, Map, Value};

use crate::actions::{store_error, text, ActionError, AgentSession};

type ActionResult = Result<Value, ActionError>;

fn status_name(status: NodeStatus) -> &'static str {
    match status {
        NodeStatus::Planned => "planned",
        NodeStatus::Drafted => "drafted",
        NodeStatus::Written => "written",
        NodeStatus::Cut => "cut",
    }
}

fn status_from(name: &str) -> Result<NodeStatus, ActionError> {
    match name {
        "planned" => Ok(NodeStatus::Planned),
        "drafted" => Ok(NodeStatus::Drafted),
        "written" => Ok(NodeStatus::Written),
        "cut" => Ok(NodeStatus::Cut),
        other => Err(ActionError::new(
            format!("`status` is `{other}`."),
            "Use planned, drafted, written or cut.",
        )),
    }
}

fn position(name: &str, value: &str) -> Result<Position, ActionError> {
    Position::parse(value).map_err(|e| {
        ActionError::new(
            format!("`{name}` is not a position: {e}"),
            format!("Give `{name}` as book.chapter.scene, for example 1.3.1."),
        )
    })
}

/// How the author reads a fact: "subject · predicate · value", by the
/// author's names.
fn fact_label(session: &AgentSession, id: &FactId) -> String {
    let store = session.project.store();
    let name = |entity: &byron_studio::EntityId| {
        store
            .entity(entity, &Scope::Author)
            .ok()
            .flatten()
            .map(|e| e.canonical)
            .unwrap_or_else(|| entity.as_str().to_string())
    };
    match store.fact(id, &Scope::Author) {
        Ok(Some(fact)) => {
            let value = match &fact.object {
                byron_studio::FactObject::Literal(text) => text.clone(),
                byron_studio::FactObject::Entity(entity) => name(entity),
            };
            format!("{} · {} · {value}", name(&fact.subject), fact.predicate)
        }
        _ => format!("{} (not in project)", id.as_str()),
    }
}

fn row(session: &AgentSession, node: &PlanNode, author: bool) -> Value {
    let mut row = json!({
        "id": node.id.as_str(),
        "parent": node.parent.as_ref().map(|p| p.as_str()),
        "order": node.order,
        "label": node.label,
        "from": node.span.0.to_string(),
        "until": node.span.1.map(|p| p.to_string()),
        "status": status_name(node.status),
        "synopsis": node.synopsis,
    });
    if author {
        let threads = session
            .project
            .store()
            .threads(&Scope::Author, true)
            .unwrap_or_default();
        let thread = |id: &ThreadId| {
            let title = threads
                .iter()
                .find(|t| &t.id == id)
                .map(|t| t.title.clone())
                .unwrap_or_else(|| format!("{} (not in project)", id.as_str()));
            json!({ "id": id.as_str(), "title": title })
        };
        let fact = |id: &FactId| json!({ "id": id.as_str(), "label": fact_label(session, id) });
        row["summary"] = json!(node.summary);
        row["threads"] = json!(node.threads.iter().map(thread).collect::<Vec<_>>());
        row["facts_to_establish"] =
            json!(node.facts_to_establish.iter().map(fact).collect::<Vec<_>>());
        row["facts_to_plant"] = json!(node.facts_to_plant.iter().map(fact).collect::<Vec<_>>());
    }
    row
}

fn nodes(session: &AgentSession) -> Result<Vec<PlanNode>, ActionError> {
    session
        .project
        .store()
        .nodes(session.scope(), None)
        .map_err(store_error)
}

pub(crate) fn plan_list(session: &AgentSession, _: &Map<String, Value>, _: bool) -> ActionResult {
    let author = session.scope().is_author();
    let mut nodes = nodes(session)?;
    // Parents before children, then by the author's order among siblings.
    nodes.sort_by(|a, b| {
        (a.span.0, a.order, a.id.as_str()).cmp(&(b.span.0, b.order, b.id.as_str()))
    });
    let rows: Vec<Value> = nodes.iter().map(|n| row(session, n, author)).collect();
    Ok(json!({ "nodes": rows }))
}

/// True when `at` is inside `[from, until)`.
fn covers(node: &PlanNode, at: Position) -> bool {
    node.span.0 <= at && node.span.1.is_none_or(|until| at < until)
}

/// The nodes covering a position, innermost first: the latest start, then
/// the earliest end, then the greatest id, which is the order the
/// checker's beat rule uses to choose the node it reports.
pub(crate) fn plan_context(
    session: &AgentSession,
    args: &Map<String, Value>,
    _: bool,
) -> ActionResult {
    let at_text = text(args, "at").ok_or_else(|| {
        ActionError::new(
            "`at` is required.",
            "Call again with `at`, the scene's position, for example 1.3.1.",
        )
    })?;
    let at = position("at", at_text)?;
    session.require_within_bound(at, "at")?;
    let mut covering: Vec<PlanNode> = nodes(session)?
        .into_iter()
        .filter(|n| covers(n, at))
        .collect();
    covering.sort_by(|a, b| {
        b.span
            .0
            .cmp(&a.span.0)
            .then_with(|| match (a.span.1, b.span.1) {
                (None, None) => std::cmp::Ordering::Equal,
                (None, Some(_)) => std::cmp::Ordering::Greater,
                (Some(_), None) => std::cmp::Ordering::Less,
                (Some(x), Some(y)) => x.cmp(&y),
            })
            .then_with(|| b.id.as_str().cmp(a.id.as_str()))
    });
    let author = session.scope().is_author();
    let rows: Vec<Value> = covering.iter().map(|n| row(session, n, author)).collect();
    Ok(json!({ "at": at.to_string(), "nodes": rows }))
}

/// A list argument: ids separated by commas. `None` when not given; an
/// empty string is an empty list.
fn list<'a>(args: &'a Map<String, Value>, name: &str) -> Option<Vec<&'a str>> {
    args.get(name).and_then(Value::as_str).map(|s| {
        s.split(',')
            .map(str::trim)
            .filter(|w| !w.is_empty())
            .collect()
    })
}

fn derived_node_id(key: &str) -> NodeId {
    let hash =
        byron_core::chunker::chunk_id_for(&byron_studio::SceneId::from_string("plan_save"), 0, key);
    NodeId::from_string(format!("node_{}", hash.as_str().trim_start_matches("ch_")))
}

pub(crate) fn plan_save(
    session: &AgentSession,
    args: &Map<String, Value>,
    dry_run: bool,
) -> ActionResult {
    session.require_author("Planning")?;
    let store = session.project.store();
    let all = store.nodes(&Scope::Author, None).map_err(store_error)?;
    let given = |name: &str| args.get(name).and_then(Value::as_str).map(str::trim);

    // Which node: an `id` names an existing one; a `request_key` names the
    // node this request creates, so a retry finds it. Without either, the
    // same label at the same start under the same parent is the same node.
    let existing = match text(args, "id") {
        Some(id) => Some(all.iter().find(|n| n.id.as_str() == id).ok_or_else(|| {
            ActionError::new(
                format!("There is no plan node `{id}`."),
                "Call plan_list for the ids there are, or leave `id` out to add a node.",
            )
        })?),
        None => None,
    };
    let label = match (text(args, "label"), existing) {
        (Some(label), _) => label.to_string(),
        (None, Some(node)) => node.label.clone(),
        (None, None) => {
            return Err(ActionError::new(
                "`label` is required for a new plan node.",
                "Call again with `label`, for example \"Act one\" or \"chapter\".",
            ))
        }
    };
    let from = match (text(args, "from"), existing) {
        (Some(from), _) => position("from", from)?,
        (None, Some(node)) => node.span.0,
        (None, None) => {
            return Err(ActionError::new(
                "`from` is required for a new plan node.",
                "Call again with `from`, where its span starts, for example 1.1.1.",
            ))
        }
    };
    let parent = match given("parent") {
        Some("") => None,
        Some(id) => {
            if !all.iter().any(|n| n.id.as_str() == id) {
                return Err(ActionError::new(
                    format!("There is no plan node `{id}` to be the parent."),
                    "Call plan_list for the ids there are, or leave `parent` out for a top-level node.",
                ));
            }
            Some(NodeId::from_string(id))
        }
        None => existing.and_then(|n| n.parent.clone()),
    };
    let id = match (existing, text(args, "request_key")) {
        (Some(node), _) => node.id.clone(),
        (None, Some(key)) => derived_node_id(key),
        (None, None) => derived_node_id(&format!(
            "{}\u{1f}{label}\u{1f}{from}",
            parent.as_ref().map(|p| p.as_str()).unwrap_or_default()
        )),
    };
    let existing = existing.or_else(|| all.iter().find(|n| n.id == id));

    let until = match given("until") {
        Some("") => None,
        Some(until) => Some(position("until", until)?),
        None => existing.and_then(|n| n.span.1),
    };
    let order = match args.get("order") {
        Some(Value::Number(n)) => n.as_u64().and_then(|n| u32::try_from(n).ok()),
        Some(Value::String(s)) if !s.trim().is_empty() => s.trim().parse().ok(),
        _ => None,
    };
    let order = match (order, args.get("order")) {
        (Some(order), _) => order,
        (None, Some(Value::String(s))) if !s.trim().is_empty() => {
            return Err(ActionError::new(
                format!("`order` is `{s}`."),
                "Give a whole number, or leave it out.",
            ))
        }
        _ => existing.map(|n| n.order).unwrap_or_else(|| {
            all.iter()
                .filter(|n| n.parent == parent)
                .map(|n| n.order + 1)
                .max()
                .unwrap_or(0)
        }),
    };
    let status = match text(args, "status") {
        Some(name) => status_from(name)?,
        None => existing.map(|n| n.status).unwrap_or(NodeStatus::Planned),
    };

    let threads_known = store.threads(&Scope::Author, true).map_err(store_error)?;
    let threads = match list(args, "threads") {
        None => existing.map(|n| n.threads.clone()).unwrap_or_default(),
        Some(wanted) => {
            let mut ids: Vec<ThreadId> = Vec::new();
            for w in wanted {
                let found: Vec<_> = threads_known
                    .iter()
                    .filter(|t| t.id.as_str() == w || t.title == w)
                    .collect();
                let thread = match found.as_slice() {
                    [one] => one,
                    [] => {
                        return Err(ActionError::new(
                            format!("`threads`: there is no thread `{w}`."),
                            "Call thread_list and use an id or an exact title from it.",
                        ))
                    }
                    _ => {
                        return Err(ActionError::new(
                            format!("`threads`: more than one thread is called `{w}`."),
                            "Call thread_list and use the id of the one you mean.",
                        ))
                    }
                };
                if !ids.contains(&thread.id) {
                    ids.push(thread.id.clone());
                }
            }
            ids
        }
    };
    let facts = |name: &str, kept: Option<&Vec<FactId>>| -> Result<Vec<FactId>, ActionError> {
        match list(args, name) {
            None => Ok(kept.cloned().unwrap_or_default()),
            Some(wanted) => {
                let mut ids: Vec<FactId> = Vec::new();
                for w in wanted {
                    let id = FactId::from_string(w);
                    if store
                        .fact(&id, &Scope::Author)
                        .map_err(store_error)?
                        .is_none()
                    {
                        return Err(ActionError::new(
                            format!("`{name}`: there is no fact `{w}`."),
                            "Call canon_at for the ids of the facts there are.",
                        ));
                    }
                    if !ids.contains(&id) {
                        ids.push(id);
                    }
                }
                Ok(ids)
            }
        }
    };
    let facts_to_establish = facts(
        "facts_to_establish",
        existing.map(|n| &n.facts_to_establish),
    )?;
    let facts_to_plant = facts("facts_to_plant", existing.map(|n| &n.facts_to_plant))?;
    let synopsis = match given("synopsis") {
        Some("") => None,
        Some(s) => Some(s.to_string()),
        None => existing.and_then(|n| n.synopsis.clone()),
    };
    let node = PlanNode {
        id,
        parent,
        order,
        label,
        span: (from, until),
        summary: given("summary")
            .map(str::to_string)
            .or_else(|| existing.map(|n| n.summary.clone()))
            .unwrap_or_default(),
        synopsis_provenance: existing.and_then(|n| n.synopsis_provenance.clone()),
        synopsis,
        threads,
        facts_to_establish,
        facts_to_plant,
        status,
    };
    let same =
        existing.is_some_and(|n| serde_json::to_value(n).ok() == serde_json::to_value(&node).ok());
    if !same && !dry_run {
        session.project.upsert_plan(node.clone()).map_err(|e| {
            ActionError::new(
                format!("The plan node was not saved: {e:#}"),
                "Nothing was changed. Fix what the message names and call again.",
            )
        })?;
    }
    Ok(json!({
        "dry_run": dry_run,
        "changed": !same,
        "created": existing.is_none(),
        "node": row(session, &node, true),
    }))
}

pub(crate) fn plan_delete(
    session: &AgentSession,
    args: &Map<String, Value>,
    dry_run: bool,
) -> ActionResult {
    session.require_author("Deleting a plan node")?;
    let id = text(args, "id").ok_or_else(|| {
        ActionError::new(
            "`id` is required.",
            "Call plan_list and pass the `id` of the node to delete.",
        )
    })?;
    let cascade = args.get("cascade").and_then(Value::as_bool) == Some(true);
    let node_id = NodeId::from_string(id);
    let store = session.project.store();
    if store.node(&node_id).map_err(store_error)?.is_none() {
        return Ok(json!({ "dry_run": dry_run, "changed": false, "id": id }));
    }
    let children = store
        .nodes(&Scope::Author, Some(&node_id))
        .map_err(store_error)?;
    if !children.is_empty() && !cascade {
        return Err(ActionError::new(
            format!(
                "Plan node `{id}` still has {} child node(s).",
                children.len()
            ),
            "Delete or reparent its children first, or pass `cascade: true` to delete the whole branch.",
        ));
    }
    if !dry_run {
        session
            .project
            .delete_plan(&node_id, cascade)
            .map_err(|e| {
                ActionError::new(
                    format!("The plan node was not deleted: {e:#}"),
                    "Nothing was changed. Fix what the message names and call again.",
                )
            })?;
    }
    Ok(json!({
        "dry_run": dry_run,
        "changed": true,
        "id": id,
        "cascade": cascade,
        "children_removed": if cascade { children.len() } else { 0 },
    }))
}

pub(crate) fn plan_reorder(
    session: &AgentSession,
    args: &Map<String, Value>,
    dry_run: bool,
) -> ActionResult {
    session.require_author("Reordering plan nodes")?;
    let raw_ids = text(args, "ids").ok_or_else(|| {
        ActionError::new(
            "`ids` is required.",
            "Give the sibling plan node ids in their desired order, separated by commas.",
        )
    })?;
    let ordered: Vec<NodeId> = raw_ids
        .split(',')
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(NodeId::from_string)
        .collect();
    if ordered.is_empty() {
        return Err(ActionError::new(
            "`ids` is empty.",
            "Give at least one plan node id from plan_list.",
        ));
    }
    let parent = match args.get("parent").and_then(Value::as_str).map(str::trim) {
        Some("") | None => None,
        Some(p) => Some(NodeId::from_string(p)),
    };
    let store = session.project.store();
    let mut changed = false;
    for (idx, id) in ordered.iter().enumerate() {
        let node = store.node(id).map_err(store_error)?.ok_or_else(|| {
            ActionError::new(
                format!("There is no plan node `{id}`."),
                "Call plan_list and use ids from it.",
            )
        })?;
        if node.parent != parent {
            return Err(ActionError::new(
                format!("Plan node `{id}` does not have the requested parent."),
                "Only siblings with the same parent can be reordered together; pass `parent` matching theirs.",
            ));
        }
        if node.order != idx as u32 {
            changed = true;
        }
    }
    if changed && !dry_run {
        session
            .project
            .reorder_plan(parent.as_ref(), &ordered)
            .map_err(|e| {
                ActionError::new(
                    format!("The plan nodes were not reordered: {e:#}"),
                    "Nothing was changed. Fix what the message names and call again.",
                )
            })?;
    }
    Ok(json!({
        "dry_run": dry_run,
        "changed": changed,
        "parent": parent.as_ref().map(|p| p.as_str()),
        "ids": ordered.iter().map(|id| id.as_str()).collect::<Vec<_>>(),
    }))
}
