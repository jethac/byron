//! UX-flow "Later" journeys: series overview (B-09), new chapter in one action
//! (B-11), finish a chapter (B-19), unified triage queue (B-36), backfill
//! canon from import (B-25 / #70), and planner expand/collapse/synopsise (#71).
//! Registered in [`crate::actions`].

use std::collections::{BTreeMap, BTreeSet};

use byron_core::model::{EvidenceRef, NodeStatus, PlanNode, Provenance, ThreadStatus};
use byron_core::repo::queue::ProposalStatus;
use byron_core::Scope;
use byron_studio::{NodeId, Position};
use serde_json::{json, Map, Value};

use crate::actions::{store_error, text, ActionError, AgentSession};

type ActionResult = Result<Value, ActionError>;

const BACKFILL_DONE_META: &str = "backfill_completed_chapters";

// ------------------------------------------------ B-09: Series overview

pub(crate) fn series_overview(
    session: &AgentSession,
    _: &Map<String, Value>,
    _: bool,
) -> ActionResult {
    let scope = session.scope().clone();
    let author = scope.is_author();
    let store = session.project.store();
    let snap = session.project.snapshot().map_err(store_error)?;

    let scenes = store.scenes(&scope).map_err(store_error)?;
    let chunks = store.chunks(&scope, None).map_err(store_error)?;
    let entities = store.entities(&scope, None).map_err(store_error)?;
    let facts = store.facts(&scope, None, None).map_err(store_error)?;
    let threads = store.threads(&scope, true).map_err(store_error)?;

    let words: usize = chunks
        .iter()
        .map(|c| c.text.split_whitespace().count())
        .sum();
    let books: BTreeSet<u16> = scenes.iter().map(|s| s.position.book).collect();
    let chapters: BTreeSet<(u16, u32)> = scenes
        .iter()
        .map(|s| (s.position.book, s.position.chapter))
        .collect();
    let writing_position = scenes.last().map(|s| {
        json!({
            "scene_id": s.id.as_str(),
            "title": s.title,
            "position": s.position.to_string(),
            "book": s.position.book,
            "chapter": s.position.chapter,
            "scene": s.position.scene,
        })
    });

    let open_threads = threads
        .iter()
        .filter(|t| t.status == ThreadStatus::Open)
        .count();

    let mut out = json!({
        "title": snap.project.title,
        "kind": snap.project.kind,
        "writing_position": writing_position,
        "counts": {
            "books": books.len(),
            "chapters": chapters.len(),
            "scenes": scenes.len(),
            "words": words,
            "entities": entities.len(),
            "facts": facts.len(),
            "threads_open": open_threads,
        },
    });

    if author {
        let findings = byron_core::checker::check(store, &Scope::Author).map_err(store_error)?;
        let mut overdue_ids: BTreeSet<String> = BTreeSet::new();
        for f in &findings {
            if matches!(
                f.rule.as_str(),
                byron_core::checker::RULE_DROPPED_THREAD | byron_core::checker::RULE_OVERDUE_PAYOFF
            ) {
                for e in &f.evidence {
                    if let EvidenceRef::Thread(tid) = e {
                        overdue_ids.insert(tid.as_str().to_string());
                    }
                }
            }
        }
        let overdue_threads: Vec<Value> = threads
            .iter()
            .filter(|t| overdue_ids.contains(t.id.as_str()))
            .map(|t| {
                json!({
                    "id": t.id.as_str(),
                    "title": t.title,
                    "load_bearing": t.load_bearing,
                    "opened_at": t.opened_at.map(|p| p.to_string()),
                })
            })
            .collect();
        let waiting_markers = snap
            .proposals
            .iter()
            .filter(|p| p.kind == "marker_reanchor")
            .count();
        let pending_returns = byron_studio::translator_returns::list_translator_notes(store)
            .map_err(store_error)?
            .into_iter()
            .filter(|n| n.decision.is_none())
            .count();
        let pending_stale = byron_core::stale::list_stale_flags(store, &Scope::Author)
            .map_err(store_error)?
            .len();
        let proposed_facts = facts
            .iter()
            .filter(|f| f.confidence == byron_core::model::Confidence::Proposed)
            .count();
        let last_checkpoint = if session.project.path().join(".git").exists() {
            crate::session::checkpoint_log_of(&session.project, 1)
                .ok()
                .and_then(|log| log.into_iter().next())
                .map(|c| json!({ "id": c.id, "message": c.message, "timestamp": c.timestamp }))
        } else {
            None
        };
        let recovered_drafts = session
            .journal()
            .ok()
            .and_then(|j| j.list(session.project.path()).ok())
            .map(|l| l.len())
            .unwrap_or(0);

        out["counts"]["threads_overdue"] = json!(overdue_threads.len());
        out["counts"]["waiting_markers"] = json!(waiting_markers);
        out["counts"]["pending_returns"] = json!(pending_returns);
        out["counts"]["pending_stale"] = json!(pending_stale);
        out["counts"]["proposed_facts"] = json!(proposed_facts);
        out["counts"]["continuity_findings"] = json!(findings.len());
        out["counts"]["recovered_drafts"] = json!(recovered_drafts);
        out["counts"]["queue_total"] = json!(
            waiting_markers + pending_returns + pending_stale + proposed_facts + findings.len()
        );
        out["overdue_threads"] = json!(overdue_threads);
        out["last_checkpoint"] = json!(last_checkpoint);
    }

    Ok(out)
}

// -------------------------------------- B-11: New chapter in one action

fn derived_plan_id(key: &str) -> NodeId {
    let hash = byron_core::chunker::chunk_id_for(
        &byron_studio::SceneId::from_string("chapter_new"),
        0,
        key,
    );
    NodeId::from_string(format!("node_{}", hash.as_str().trim_start_matches("ch_")))
}

pub(crate) fn chapter_new(
    session: &AgentSession,
    args: &Map<String, Value>,
    dry_run: bool,
) -> ActionResult {
    session.require_author("Starting a new chapter")?;
    let book = match args.get("book").and_then(Value::as_u64) {
        None => 1u16,
        Some(0) => {
            return Err(ActionError::new(
                "`book` must be 1 or more.",
                "Pass `book` >= 1, or omit it for book 1.",
            ))
        }
        Some(b) => b.min(u16::MAX as u64) as u16,
    };
    let snap = session.project.snapshot().map_err(store_error)?;
    let next_chapter = match args.get("chapter").and_then(Value::as_u64) {
        Some(0) => {
            return Err(ActionError::new(
                "`chapter` must be 1 or more.",
                "Pass `chapter` >= 1, or omit it to pick the next chapter automatically.",
            ))
        }
        Some(c) => c.min(u32::MAX as u64) as u32,
        None => {
            let max_scene_ch = snap
                .scenes
                .iter()
                .filter(|s| s.position.book == book)
                .map(|s| s.position.chapter)
                .max()
                .unwrap_or(0);
            let max_plan_ch = snap
                .plans
                .iter()
                .filter(|n| n.span.0.book == book)
                .map(|n| n.span.0.chapter)
                .max()
                .unwrap_or(0);
            max_scene_ch.max(max_plan_ch) + 1
        }
    };
    let chapter_pos = Position::new(book, next_chapter, 1);
    let next_pos = Position::new(book, next_chapter + 1, 1);
    let title = text(args, "title")
        .map(str::to_string)
        .unwrap_or_else(|| format!("Chapter {next_chapter}"));
    let scene_title = text(args, "scene_title")
        .map(str::to_string)
        .unwrap_or_else(|| format!("{title} — Scene 1"));
    let summary = text(args, "summary").unwrap_or_default().to_string();
    let parent = match text(args, "parent") {
        Some(pid) => {
            if !snap.plans.iter().any(|n| n.id.as_str() == pid) {
                return Err(ActionError::new(
                    format!("There is no plan node `{pid}` to be the parent."),
                    "Call plan_list for existing parent ids, or omit `parent`.",
                ));
            }
            Some(NodeId::from_string(pid))
        }
        None => None,
    };

    let node_id = match text(args, "request_key") {
        Some(k) => derived_plan_id(k),
        None => derived_plan_id(&format!("{book}.{next_chapter}")),
    };
    let existing_scene = snap.scenes.iter().find(|s| s.position == chapter_pos);
    let existing_node = snap.plans.iter().find(|n| n.id == node_id);
    if existing_scene.is_some() && existing_node.is_some() {
        return Ok(json!({
            "dry_run": dry_run,
            "changed": false,
            "book": book,
            "chapter": next_chapter,
            "position": chapter_pos.to_string(),
            "plan_node": node_id.as_str(),
            "scene": existing_scene.map(|s| s.id.as_str()),
        }));
    }

    let order = snap
        .plans
        .iter()
        .filter(|n| n.parent == parent)
        .map(|n| n.order + 1)
        .max()
        .unwrap_or(0);
    let plan = PlanNode {
        id: node_id.clone(),
        parent,
        order,
        label: title.clone(),
        span: (chapter_pos, Some(next_pos)),
        summary,
        synopsis: None,
        synopsis_provenance: None,
        threads: Vec::new(),
        facts_to_establish: Vec::new(),
        facts_to_plant: Vec::new(),
        status: NodeStatus::Planned,
    };

    if dry_run {
        return Ok(json!({
            "dry_run": true,
            "changed": true,
            "book": book,
            "chapter": next_chapter,
            "position": chapter_pos.to_string(),
            "plan_node": {
                "id": plan.id.as_str(),
                "label": plan.label,
                "from": chapter_pos.to_string(),
                "until": next_pos.to_string(),
            },
            "scene": {
                "title": scene_title,
                "position": chapter_pos.to_string(),
            },
        }));
    }

    let store = session.project.store();
    let created_scene_id = store
        .atomic(|s| {
            if existing_node.is_none() {
                s.insert_node(&plan)?;
            }
            if let Some(sc) = existing_scene {
                Ok(sc.id.clone())
            } else {
                let id = byron_studio::SceneId::new();
                s.upsert_scene(&byron_core::model::Scene {
                    id: id.clone(),
                    position: chapter_pos,
                    title: scene_title.clone(),
                    text: String::new(),
                    status: byron_core::model::SceneStatus::Drafting,
                })?;
                Ok(id.0)
            }
        })
        .map_err(|e| {
            ActionError::new(
                format!("The new chapter was not created: {e}"),
                "Nothing was changed. Check that the parent span covers this chapter, then try again.",
            )
        })?;

    Ok(json!({
        "dry_run": false,
        "changed": true,
        "book": book,
        "chapter": next_chapter,
        "position": chapter_pos.to_string(),
        "plan_node": node_id.as_str(),
        "scene": created_scene_id,
        "scene_title": scene_title,
    }))
}

// ----------------------------------------- B-19: Finish a chapter

pub(crate) fn chapter_finish(
    session: &AgentSession,
    args: &Map<String, Value>,
    _: bool,
) -> ActionResult {
    session.require_author("Finishing a chapter")?;
    let book = args.get("book").and_then(Value::as_u64).unwrap_or(1) as u16;
    let chapter = args.get("chapter").and_then(Value::as_u64).ok_or_else(|| {
        ActionError::new(
            "`chapter` is required.",
            "Pass `chapter` (a positive chapter number), for example 3.",
        )
    })? as u32;
    if chapter == 0 {
        return Err(ActionError::new(
            "`chapter` must be 1 or more.",
            "Pass a positive chapter number.",
        ));
    }
    let from = Position::new(book, chapter, 1);
    let until = Position::end_of_chapter(book, chapter);
    let snap = session.project.snapshot().map_err(store_error)?;
    let chapter_scenes: Vec<&byron_studio::SceneView> = snap
        .scenes
        .iter()
        .filter(|s| s.position.book == book && s.position.chapter == chapter)
        .collect();
    if chapter_scenes.is_empty() {
        return Err(ActionError::new(
            format!("There are no scenes in book {book} chapter {chapter}."),
            "Call chapter_new or scene_add first, or pass a chapter that has scenes.",
        ));
    }

    // 1. Continuity check restricted to this chapter.
    let check_res = crate::actions::call(
        session,
        "continuity_check",
        &json!({ "from": from.to_string(), "until": until.to_string() }),
    )?;

    // 2. Waiting markers & stale flags touching this chapter's scenes.
    let scene_ids: BTreeSet<&str> = chapter_scenes.iter().map(|s| s.id.as_str()).collect();
    let waiting_markers: Vec<Value> = snap
        .proposals
        .iter()
        .filter(|p| {
            p.kind == "marker_reanchor"
                && p.payload["scene_id"]
                    .as_str()
                    .is_some_and(|sid| scene_ids.contains(sid))
        })
        .map(|p| json!({ "proposal": p.id, "scene": p.payload["scene_id"], "was_on": p.payload["selected_text"] }))
        .collect();

    // 3. Per-scene extraction readiness & unlinked alias candidates.
    let include_preview = args
        .get("include_extract_preview")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let mut extraction_scenes = Vec::new();
    for sc in &chapter_scenes {
        let has_text = !sc.text.trim().is_empty();
        let mut entry = json!({
            "scene_id": sc.id,
            "title": sc.title,
            "position": sc.position.to_string(),
            "words": sc.text.split_whitespace().count(),
            "ready_for_extract": has_text,
        });
        if include_preview && has_text {
            match crate::actions::call(
                session,
                "assist_extract",
                &json!({ "scene": sc.id, "dry_run": true }),
            ) {
                Ok(prev) => entry["extract_preview"] = prev["preview"].clone(),
                Err(e) => entry["extract_unavailable"] = json!(e.message),
            }
        }
        extraction_scenes.push(entry);
    }

    // 4. Checkpoint prompt summary.
    let pending = crate::actions::call(session, "checkpoint_pending", &json!({}))?;
    let patch = pending["patch"].as_str().unwrap_or("");
    let has_checkpoint = pending["has_checkpoint"].as_bool().unwrap_or(false);
    let needs_checkpoint = !has_checkpoint || !patch.is_empty();

    Ok(json!({
        "book": book,
        "chapter": chapter,
        "scenes": extraction_scenes,
        "continuity": {
            "count": check_res["count"],
            "findings": check_res["findings"],
        },
        "waiting_markers": waiting_markers,
        "checkpoint_prompt": {
            "recommended": needs_checkpoint,
            "pending_lines": patch.lines().count(),
            "suggested_message": format!("Finished chapter {chapter}"),
        },
        "ready_to_checkpoint": check_res["count"] == json!(0) && waiting_markers.is_empty(),
    }))
}

// ----------------------------------------- B-36: Unified triage queue

pub(crate) fn queue_list(
    session: &AgentSession,
    args: &Map<String, Value>,
    _: bool,
) -> ActionResult {
    if !session.scope().is_author() {
        return Ok(json!({
            "counts": {
                "extraction": 0,
                "continuity": 0,
                "marker_reanchor": 0,
                "translator_return": 0,
                "stale_review": 0,
                "studio_conflict": 0,
                "total": 0,
            },
            "items": [],
        }));
    }
    let filter_kind = text(args, "kind").unwrap_or("all");
    let store = session.project.store();
    let snap = session.project.snapshot().map_err(store_error)?;
    let mut items: Vec<Value> = Vec::new();
    let mut counts: BTreeMap<&str, usize> = BTreeMap::from([
        ("extraction", 0),
        ("continuity", 0),
        ("marker_reanchor", 0),
        ("translator_return", 0),
        ("stale_review", 0),
        ("studio_conflict", 0),
    ]);

    // 1. Extraction lane: proposed facts awaiting assertion + pending extraction proposals.
    for fact in &snap.facts {
        if fact.confidence == byron_core::model::Confidence::Proposed {
            *counts.get_mut("extraction").unwrap() += 1;
            if filter_kind == "all" || filter_kind == "extraction" {
                let entity_name = snap
                    .entities
                    .iter()
                    .find(|e| e.id == fact.subject)
                    .map(|e| e.canonical.as_str())
                    .unwrap_or(fact.subject.as_str());
                items.push(json!({
                    "kind": "extraction",
                    "id": fact.id.as_str(),
                    "title": format!("{entity_name} · {}", fact.predicate),
                    "position": fact.revealed_at.to_string(),
                    "actions": ["assert", "reject"],
                    "detail": byron_formats::wire::WireFact::from_model(fact),
                }));
            }
        }
    }

    // 2. Continuity findings.
    let findings = byron_core::checker::check(store, &Scope::Author).map_err(store_error)?;
    for f in findings {
        *counts.get_mut("continuity").unwrap() += 1;
        if filter_kind == "all" || filter_kind == "continuity" {
            items.push(json!({
                "kind": "continuity",
                "id": f.id.as_str(),
                "rule": f.rule,
                "severity": f.severity,
                "title": f.message,
                "position": f.position.map(|p| p.to_string()),
                "fix": f.fix,
                "actions": if f.fix.is_some() || matches!(f.rule.as_str(), byron_core::checker::RULE_EARLY_REVEAL | byron_core::checker::RULE_CONTRADICTION | byron_core::checker::RULE_GLOSSARY_DRIFT) {
                    json!(["apply_fix"])
                } else {
                    json!([])
                },
            }));
        }
    }

    // 3. Waiting markers across all scenes.
    for p in snap
        .proposals
        .iter()
        .filter(|p| p.kind == "marker_reanchor")
    {
        *counts.get_mut("marker_reanchor").unwrap() += 1;
        if filter_kind == "all" || filter_kind == "marker_reanchor" {
            items.push(json!({
                "kind": "marker_reanchor",
                "id": p.id,
                "title": format!("Marker waiting: {}", p.payload["selected_text"].as_str().unwrap_or("")),
                "scene": p.payload["scene_id"],
                "actions": ["reject"],
                "detail": p.payload,
            }));
        }
    }

    // 4. Pending translator returns.
    let returns =
        byron_studio::translator_returns::list_translator_notes(store).map_err(store_error)?;
    for n in returns.into_iter().filter(|n| n.decision.is_none()) {
        *counts.get_mut("translator_return").unwrap() += 1;
        if filter_kind == "all" || filter_kind == "translator_return" {
            items.push(json!({
                "kind": "translator_return",
                "id": n.proposal_id,
                "title": n.record.note,
                "target": { "kind": n.record.target_kind, "id": n.record.target_id },
                "target_status": n.target_status,
                "actions": ["resolve", "reject"],
            }));
        }
    }

    // 5. Stale-fact review flags (#47).
    let stale = byron_core::stale::list_stale_flags(store, &Scope::Author).map_err(store_error)?;
    for s in stale {
        *counts.get_mut("stale_review").unwrap() += 1;
        if filter_kind == "all" || filter_kind == "stale_review" {
            items.push(json!({
                "kind": "stale_review",
                "id": s.proposal_id,
                "title": s.reason,
                "target": { "kind": s.target_kind, "id": s.target_id },
                "triggered_by": s.triggered_by,
                "actions": ["dismiss"],
            }));
        }
    }

    // 6. Studio-bundle conflicts kept for review (B-50). Fact conflicts
    // can be accepted into canon; every conflict can be dismissed.
    for p in snap
        .proposals
        .iter()
        .filter(|p| p.kind == byron_formats::STUDIO_CONFLICT_KIND)
    {
        *counts.get_mut("studio_conflict").unwrap() += 1;
        if filter_kind == "all" || filter_kind == "studio_conflict" {
            let record_kind = p.payload["kind"].as_str().unwrap_or("record");
            let record_id = p.payload["id"].as_str().unwrap_or("");
            items.push(json!({
                "kind": "studio_conflict",
                "id": p.id,
                "title": format!("Studio conflict: {record_kind} {record_id}"),
                "actions": if record_kind == "fact" {
                    json!(["accept", "dismiss"])
                } else {
                    json!(["dismiss"])
                },
                "detail": p.payload,
            }));
        }
    }

    let total: usize = counts.values().sum();
    Ok(json!({
        "counts": {
            "extraction": counts["extraction"],
            "continuity": counts["continuity"],
            "marker_reanchor": counts["marker_reanchor"],
            "translator_return": counts["translator_return"],
            "stale_review": counts["stale_review"],
            "studio_conflict": counts["studio_conflict"],
            "total": total,
        },
        "items": items,
    }))
}

pub(crate) fn queue_act(
    session: &AgentSession,
    args: &Map<String, Value>,
    dry_run: bool,
) -> ActionResult {
    session.require_author("Acting on the triage queue")?;
    let kind = text(args, "kind").ok_or_else(|| {
        ActionError::new(
            "`kind` is required.",
            "Pass `kind` from queue_list: extraction, continuity, marker_reanchor, translator_return, stale_review, or studio_conflict.",
        )
    })?;
    let id = text(args, "id").ok_or_else(|| {
        ActionError::new("`id` is required.", "Pass the item's `id` from queue_list.")
    })?;
    let action = text(args, "action").ok_or_else(|| {
        ActionError::new(
            "`action` is required.",
            "Pass one of the item's `actions` (e.g. assert, reject, resolve, dismiss, apply_fix).",
        )
    })?;

    let mut sub = Map::new();
    if dry_run {
        sub.insert("dry_run".into(), json!(true));
    }
    match (kind, action) {
        ("extraction", "assert" | "accept") => {
            sub.insert("fact".into(), json!(id));
            sub.insert("provenance".into(), json!("author"));
            sub.insert("confidence".into(), json!("asserted"));
            crate::actions::call(session, "canon_set_provenance", &Value::Object(sub))
        }
        ("extraction", "reject" | "delete") => {
            sub.insert("id".into(), json!(id));
            crate::actions::call(session, "canon_delete_fact", &Value::Object(sub))
        }
        ("continuity", "apply_fix") => {
            sub.insert("finding".into(), json!(id));
            crate::actions::call(session, "checker_apply_fix", &Value::Object(sub))
        }
        ("marker_reanchor", "reject" | "dismiss") => {
            sub.insert("proposal".into(), json!(id));
            crate::actions::call(session, "marker_reject", &Value::Object(sub))
        }
        ("translator_return", "resolve" | "accept") => {
            sub.insert("id".into(), json!(id));
            sub.insert("decision".into(), json!("resolve"));
            crate::actions::call(session, "returns_decide", &Value::Object(sub))
        }
        ("translator_return", "reject") => {
            sub.insert("id".into(), json!(id));
            sub.insert("decision".into(), json!("reject"));
            crate::actions::call(session, "returns_decide", &Value::Object(sub))
        }
        ("stale_review", "dismiss" | "resolve" | "accept") => {
            let store = session.project.store();
            let pending = store
                .proposals(
                    Some(ProposalStatus::Pending),
                    Some(byron_core::stale::STALE_PROPOSAL_KIND),
                )
                .map_err(store_error)?
                .into_iter()
                .any(|(pid, _, _, _)| pid.as_str() == id);
            if !pending {
                return Ok(json!({ "dry_run": dry_run, "changed": false, "kind": kind, "id": id }));
            }
            if !dry_run {
                byron_core::stale::dismiss_stale_flag(store, id).map_err(store_error)?;
            }
            Ok(
                json!({ "dry_run": dry_run, "changed": true, "kind": kind, "id": id, "action": "dismissed" }),
            )
        }
        ("studio_conflict", "accept" | "assert") => {
            let store = session.project.store();
            let proposal = byron_studio::ProposalId::from_string(id);
            let pending = store
                .proposals(
                    Some(ProposalStatus::Pending),
                    Some(byron_formats::STUDIO_CONFLICT_KIND),
                )
                .map_err(store_error)?
                .into_iter()
                .find(|(pid, _, _, _)| pid == &proposal);
            let Some((_, _, payload, _)) = pending else {
                return Ok(json!({ "dry_run": dry_run, "changed": false, "kind": kind, "id": id }));
            };
            if payload["kind"].as_str() != Some("fact") {
                return Err(ActionError::new(
                    "Only a studio fact conflict can be accepted into canon.",
                    "Dismiss this conflict, or accept it from the fact conflict's queue item.",
                ));
            }
            let fact_id = payload["fact_id"]
                .as_str()
                .or_else(|| payload["id"].as_str())
                .unwrap_or_default()
                .to_string();
            let incoming: byron_formats::wire::WireFact =
                serde_json::from_value(payload["incoming"].clone()).map_err(|error| {
                    ActionError::new(
                        format!("The staged incoming fact is unreadable: {error}"),
                        "Dismiss this conflict and import the bundle again.",
                    )
                })?;
            let mut accepted = incoming.to_model().map_err(store_error)?;
            accepted.id = byron_studio::FactId::from_string(fact_id.clone());
            let local = store
                .fact(&accepted.id, &Scope::Author)
                .map_err(store_error)?
                .ok_or_else(|| {
                    ActionError::new(
                        format!("The local fact `{fact_id}` no longer exists."),
                        "Dismiss this conflict; there is no local fact left to update.",
                    )
                })?;
            accepted.note = local.note;
            if !dry_run {
                store
                    .atomic(|tx| {
                        tx.insert_fact(&accepted)?;
                        tx.decide_proposal(&proposal, ProposalStatus::Accepted)?;
                        Ok(())
                    })
                    .map_err(store_error)?;
            }
            Ok(
                json!({ "dry_run": dry_run, "changed": true, "kind": kind, "id": id, "fact": fact_id, "action": "accepted" }),
            )
        }
        ("studio_conflict", "dismiss" | "reject" | "resolve") => {
            let store = session.project.store();
            let proposal = byron_studio::ProposalId::from_string(id);
            let pending = store
                .proposals(
                    Some(ProposalStatus::Pending),
                    Some(byron_formats::STUDIO_CONFLICT_KIND),
                )
                .map_err(store_error)?
                .into_iter()
                .any(|(pid, _, _, _)| pid == proposal);
            if !pending {
                return Ok(json!({ "dry_run": dry_run, "changed": false, "kind": kind, "id": id }));
            }
            if !dry_run {
                store
                    .decide_proposal(&proposal, ProposalStatus::Rejected)
                    .map_err(store_error)?;
            }
            Ok(
                json!({ "dry_run": dry_run, "changed": true, "kind": kind, "id": id, "action": "dismissed" }),
            )
        }
        _ => Err(ActionError::new(
            format!("Action `{action}` is not valid for queue kind `{kind}`."),
            "Call queue_list to see valid `actions` for each item kind.",
        )),
    }
}

// ----------------------------------------- B-25 / #70: Backfill canon

fn load_backfill_done(session: &AgentSession) -> Result<BTreeSet<(u16, u32)>, ActionError> {
    let raw = session
        .project
        .store()
        .get_meta(BACKFILL_DONE_META)
        .map_err(store_error)?;
    let list: Vec<(u16, u32)> = raw
        .as_deref()
        .and_then(|s| serde_json::from_str(s).ok())
        .unwrap_or_default();
    Ok(list.into_iter().collect())
}

fn save_backfill_done(
    session: &AgentSession,
    done: &BTreeSet<(u16, u32)>,
) -> Result<(), ActionError> {
    let list: Vec<(u16, u32)> = done.iter().copied().collect();
    let encoded = serde_json::to_string(&list).map_err(store_error)?;
    session
        .project
        .store()
        .set_meta(BACKFILL_DONE_META, &encoded)
        .map_err(store_error)
}

pub(crate) fn backfill_plan(
    session: &AgentSession,
    args: &Map<String, Value>,
    _: bool,
) -> ActionResult {
    session.require_author("Planning canon backfill")?;
    let budget_tokens = args
        .get("budget_tokens")
        .and_then(Value::as_u64)
        .unwrap_or(4000)
        .max(200) as usize;
    let snap = session.project.snapshot().map_err(store_error)?;
    let done = load_backfill_done(session)?;

    let mut by_chapter: BTreeMap<(u16, u32), Vec<&byron_studio::SceneView>> = BTreeMap::new();
    for s in &snap.scenes {
        by_chapter
            .entry((s.position.book, s.position.chapter))
            .or_default()
            .push(s);
    }

    let mut chapters_out = Vec::new();
    let mut batches: Vec<Vec<String>> = Vec::new();
    let mut cur_batch: Vec<String> = Vec::new();
    let mut cur_tokens: usize = 0;
    let mut next_chapter: Option<String> = None;

    for ((book, ch), scenes) in &by_chapter {
        let chars: usize = scenes.iter().map(|s| s.text.chars().count()).sum();
        let est_tokens = chars.div_ceil(4);
        let facts_here = snap
            .facts
            .iter()
            .filter(|f| f.revealed_at.book == *book && f.revealed_at.chapter == *ch)
            .count();
        let completed = done.contains(&(*book, *ch));
        let key = format!("{book}.{ch}");
        if !completed {
            if next_chapter.is_none() {
                next_chapter = Some(key.clone());
            }
            if !cur_batch.is_empty() && cur_tokens + est_tokens > budget_tokens {
                batches.push(std::mem::take(&mut cur_batch));
                cur_tokens = 0;
            }
            cur_batch.push(key.clone());
            cur_tokens += est_tokens;
        }
        chapters_out.push(json!({
            "book": book,
            "chapter": ch,
            "key": key,
            "scenes": scenes.len(),
            "estimated_tokens": est_tokens,
            "facts_revealed": facts_here,
            "completed": completed,
        }));
    }
    if !cur_batch.is_empty() {
        batches.push(cur_batch);
    }

    Ok(json!({
        "budget_tokens": budget_tokens,
        "chapters_total": chapters_out.len(),
        "chapters_done": done.len(),
        "next_chapter": next_chapter,
        "batches": batches,
        "chapters": chapters_out,
    }))
}

pub(crate) fn backfill_step(
    session: &AgentSession,
    args: &Map<String, Value>,
    dry_run: bool,
) -> ActionResult {
    session.require_author("Running a canon backfill step")?;
    let book = args.get("book").and_then(Value::as_u64).unwrap_or(1) as u16;
    let max_chapters = args
        .get("max_chapters")
        .and_then(Value::as_u64)
        .unwrap_or(1)
        .max(1) as usize;
    let use_model = args
        .get("use_model")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let snap = session.project.snapshot().map_err(store_error)?;
    let mut done = load_backfill_done(session)?;

    let mut chapter_nums: Vec<u32> = snap
        .scenes
        .iter()
        .filter(|s| s.position.book == book)
        .map(|s| s.position.chapter)
        .collect();
    chapter_nums.sort_unstable();
    chapter_nums.dedup();

    let start_ch = args
        .get("start_chapter")
        .and_then(Value::as_u64)
        .map(|n| n as u32);
    let target_chapters: Vec<u32> = chapter_nums
        .into_iter()
        .filter(|c| match start_ch {
            Some(s) => *c >= s,
            None => !done.contains(&(book, *c)),
        })
        .take(max_chapters)
        .collect();

    if target_chapters.is_empty() {
        return Ok(json!({
            "dry_run": dry_run,
            "changed": false,
            "completed": true,
            "processed": [],
        }));
    }

    let mut processed = Vec::new();
    for ch in &target_chapters {
        let scenes: Vec<&byron_studio::SceneView> = snap
            .scenes
            .iter()
            .filter(|s| s.position.book == book && s.position.chapter == *ch)
            .collect();
        let mut candidates = Vec::new();
        let mut extract_previews = Vec::new();
        for sc in &scenes {
            let here = crate::actions::call(
                session,
                "canon_here",
                &json!({ "at": sc.position.to_string() }),
            )?;
            if let Some(arr) = here["alias_candidates"].as_array() {
                for cand in arr {
                    candidates.push(json!({
                        "scene": sc.id,
                        "position": sc.position.to_string(),
                        "text": cand["text"],
                    }));
                }
            }
            if use_model && !sc.text.trim().is_empty() {
                let prev = crate::actions::call(
                    session,
                    "assist_extract",
                    &json!({ "scene": sc.id, "dry_run": true }),
                )?;
                extract_previews.push(json!({
                    "scene": sc.id,
                    "position": sc.position.to_string(),
                    "preview": prev["preview"],
                }));
            }
        }
        processed.push(json!({
            "book": book,
            "chapter": ch,
            "scenes": scenes.len(),
            "alias_candidates": candidates,
            "extract_previews": extract_previews,
        }));
        done.insert((book, *ch));
    }

    if !dry_run {
        save_backfill_done(session, &done)?;
    }
    Ok(json!({
        "dry_run": dry_run,
        "changed": true,
        "processed": processed,
        "chapters_done": done.len(),
    }))
}

// ----------------------------------------- #71: Planner operations

pub(crate) fn plan_expand(
    session: &AgentSession,
    args: &Map<String, Value>,
    dry_run: bool,
) -> ActionResult {
    session.require_author("Expanding a plan node")?;
    let id = text(args, "id").ok_or_else(|| {
        ActionError::new(
            "`id` is required.",
            "Call plan_list and pass the `id` of the plan node to expand.",
        )
    })?;
    let store = session.project.store();
    let parent = store
        .node(&NodeId::from_string(id))
        .map_err(store_error)?
        .ok_or_else(|| {
            ActionError::new(
                format!("There is no plan node `{id}`."),
                "Call plan_list for existing node ids.",
            )
        })?;
    let existing_children = store
        .nodes(&Scope::Author, Some(&parent.id))
        .map_err(store_error)?;
    let labels: Vec<String> = match text(args, "labels") {
        Some(raw) => raw
            .split(',')
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string)
            .collect(),
        None => {
            let parts = args
                .get("parts")
                .and_then(Value::as_u64)
                .unwrap_or(3)
                .clamp(2, 12) as usize;
            (1..=parts)
                .map(|i| format!("{} · Beat {i}", parent.label))
                .collect()
        }
    };
    if labels.is_empty() {
        return Err(ActionError::new(
            "At least one child label is required to expand a plan node.",
            "Pass `parts` (e.g. 3) or comma-separated `labels`.",
        ));
    }

    // Divide parent's span [from, until) cleanly into non-overlapping child spans.
    let start = parent.span.0;
    let total_parts = labels.len() as u32;
    let mut children = Vec::with_capacity(labels.len());
    match parent.span.1 {
        Some(end) if end.book == start.book && end.chapter > start.chapter => {
            let span_ch = end.chapter - start.chapter;
            if span_ch >= total_parts {
                for (i, label) in labels.iter().enumerate() {
                    let c_from = start.chapter + (span_ch * i as u32) / total_parts;
                    let c_until = start.chapter + (span_ch * (i as u32 + 1)) / total_parts;
                    let s_from = if i == 0 {
                        start
                    } else {
                        Position::new(start.book, c_from, 1)
                    };
                    let s_until = if i + 1 == labels.len() {
                        end
                    } else {
                        Position::new(start.book, c_until, 1)
                    };
                    children.push((i as u32, label.clone(), s_from, Some(s_until)));
                }
            } else {
                // Split by scene numbers within the starting chapter.
                let base_scene = start.scene.max(1);
                for (i, label) in labels.iter().enumerate() {
                    let s_from = Position::new(start.book, start.chapter, base_scene + i as u16);
                    let s_until = if i + 1 == labels.len() {
                        end
                    } else {
                        Position::new(start.book, start.chapter, base_scene + i as u16 + 1)
                    };
                    children.push((i as u32, label.clone(), s_from, Some(s_until)));
                }
            }
        }
        other_end => {
            let base_scene = start.scene.max(1);
            for (i, label) in labels.iter().enumerate() {
                let s_from = Position::new(start.book, start.chapter, base_scene + i as u16);
                let s_until = if i + 1 == labels.len() {
                    other_end
                } else {
                    Some(Position::new(
                        start.book,
                        start.chapter,
                        base_scene + i as u16 + 1,
                    ))
                };
                children.push((i as u32, label.clone(), s_from, s_until));
            }
        }
    }

    let mut nodes_to_create = Vec::new();
    let mut created_count = 0usize;
    for (ord, label, from, until) in children {
        let cid = derived_plan_id(&format!("expand:{}:{ord}:{label}", parent.id.as_str()));
        let exists = existing_children.iter().any(|c| c.id == cid);
        if !exists {
            created_count += 1;
        }
        nodes_to_create.push(PlanNode {
            id: cid,
            parent: Some(parent.id.clone()),
            order: ord,
            label,
            span: (from, until),
            summary: String::new(),
            synopsis: None,
            synopsis_provenance: None,
            threads: Vec::new(),
            facts_to_establish: Vec::new(),
            facts_to_plant: Vec::new(),
            status: NodeStatus::Planned,
        });
    }

    let changed = created_count > 0;
    if changed && !dry_run {
        store
            .atomic(|s| {
                for n in &nodes_to_create {
                    s.insert_node(n)?;
                }
                Ok(())
            })
            .map_err(|e| {
                ActionError::new(
                    format!("The plan node was not expanded: {e}"),
                    "Nothing was changed. Ensure the parent span has room for the child parts.",
                )
            })?;
    }

    Ok(json!({
        "dry_run": dry_run,
        "changed": changed,
        "parent": parent.id.as_str(),
        "children": nodes_to_create.iter().map(|n| json!({
            "id": n.id.as_str(),
            "label": n.label,
            "from": n.span.0.to_string(),
            "until": n.span.1.map(|p| p.to_string()),
            "order": n.order,
        })).collect::<Vec<_>>(),
    }))
}

pub(crate) fn plan_collapse(
    session: &AgentSession,
    args: &Map<String, Value>,
    dry_run: bool,
) -> ActionResult {
    session.require_author("Collapsing a plan node")?;
    let id = text(args, "id").ok_or_else(|| {
        ActionError::new(
            "`id` is required.",
            "Call plan_list and pass the `id` of the parent plan node to collapse.",
        )
    })?;
    let store = session.project.store();
    let mut parent = store
        .node(&NodeId::from_string(id))
        .map_err(store_error)?
        .ok_or_else(|| {
            ActionError::new(
                format!("There is no plan node `{id}`."),
                "Call plan_list for existing node ids.",
            )
        })?;
    let mut children = store
        .nodes(&Scope::Author, Some(&parent.id))
        .map_err(store_error)?;
    children.sort_by_key(|c| (c.order, c.span.0));
    if children.is_empty() {
        return Ok(json!({
            "dry_run": dry_run,
            "changed": false,
            "parent": parent.id.as_str(),
            "collapsed_children": 0,
        }));
    }

    // Fold child summaries, threads, and facts into parent without losing data.
    let mut summary_parts = Vec::new();
    if !parent.summary.trim().is_empty() {
        summary_parts.push(parent.summary.trim().to_string());
    }
    for c in &children {
        if !c.summary.trim().is_empty() {
            summary_parts.push(format!("{}: {}", c.label, c.summary.trim()));
        }
        for tid in &c.threads {
            if !parent.threads.contains(tid) {
                parent.threads.push(tid.clone());
            }
        }
        for fid in &c.facts_to_establish {
            if !parent.facts_to_establish.contains(fid) {
                parent.facts_to_establish.push(fid.clone());
            }
        }
        for fid in &c.facts_to_plant {
            if !parent.facts_to_plant.contains(fid) {
                parent.facts_to_plant.push(fid.clone());
            }
        }
    }
    parent.summary = summary_parts.join("\n");

    let collapsed_ids: Vec<String> = children.iter().map(|c| c.id.0.clone()).collect();
    if !dry_run {
        store
            .atomic(|s| {
                s.insert_node(&parent)?;
                for c in &children {
                    s.delete_node(&c.id, true)?;
                }
                Ok(())
            })
            .map_err(|e| {
                ActionError::new(
                    format!("The plan node was not collapsed: {e}"),
                    "Nothing was changed.",
                )
            })?;
    }

    Ok(json!({
        "dry_run": dry_run,
        "changed": true,
        "parent": parent.id.as_str(),
        "collapsed_children": collapsed_ids.len(),
        "removed_ids": collapsed_ids,
        "summary": parent.summary,
    }))
}

pub(crate) fn plan_synopsise(
    session: &AgentSession,
    args: &Map<String, Value>,
    dry_run: bool,
) -> ActionResult {
    session.require_author("Synopsising a plan node")?;
    let id = text(args, "id").ok_or_else(|| {
        ActionError::new(
            "`id` is required.",
            "Call plan_list and pass the `id` of the plan node to synopsise.",
        )
    })?;
    let store = session.project.store();
    let mut node = store
        .node(&NodeId::from_string(id))
        .map_err(store_error)?
        .ok_or_else(|| {
            ActionError::new(
                format!("There is no plan node `{id}`."),
                "Call plan_list for existing node ids.",
            )
        })?;

    // Gate position: where the reader has finished this node (or its start).
    let gate_pos = match text(args, "as_of") {
        Some(p) => Position::parse(p).map_err(|e| {
            ActionError::new(
                format!("`as_of` is not a position: {e}"),
                "Give `as_of` as book.chapter.scene, or omit it.",
            )
        })?,
        None => node.span.0,
    };
    let reader_scope = Scope::Reader { upto: gate_pos };
    let source_text = text(args, "text").map(str::to_string).unwrap_or_else(|| {
        if !node.summary.trim().is_empty() {
            node.summary.clone()
        } else {
            node.label.clone()
        }
    });
    // Pass through the reveal gate so zero unrevealed spoiler names enter synopsis!
    let spoilers =
        byron_core::reveal::gate(store, &reader_scope, &source_text).map_err(store_error)?;
    let gated =
        byron_core::reveal::genericise(store, &reader_scope, &source_text).map_err(store_error)?;
    let changed = node.synopsis.as_deref() != Some(gated.as_str());
    node.synopsis = Some(gated.clone());
    node.synopsis_provenance = Some(Provenance::Author);

    if changed && !dry_run {
        session.project.upsert_plan(node.clone()).map_err(|e| {
            ActionError::new(
                format!("The synopsis was not saved: {e:#}"),
                "Nothing was changed.",
            )
        })?;
    }

    Ok(json!({
        "dry_run": dry_run,
        "changed": changed,
        "id": node.id.as_str(),
        "as_of": gate_pos.to_string(),
        "spoilers_gated": spoilers.iter().map(|s| s.found.as_str()).collect::<Vec<_>>(),
        "synopsis": gated,
    }))
}
