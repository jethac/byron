//! Stale-fact flagging on retcons and provenance edits (issue #47, B-26).
//!
//! When an author edits prose in a chapter or retcons a fact's value,
//! provenance, or clocks, facts sourced from that chapter or depending on the
//! retconned fact are flagged as pending `stale_review` proposals. These
//! proposals are Author-only (never exported in Reader/Translator kits) and
//! surface in the unified triage queue (`queue_list`) and retcon summaries.

use crate::error::Result;
use crate::ids::{ChunkId, FactId, ProposalId, SceneId};
use crate::model::{Fact, FactObject, Provenance};
use crate::position::Position;
use crate::repo::queue::ProposalStatus;
use crate::scope::Scope;
use crate::store::Store;
use serde::{Deserialize, Serialize};
use serde_json::json;

pub const STALE_PROPOSAL_KIND: &str = "stale_review";

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct StaleFlag {
    pub proposal_id: String,
    pub target_kind: String,
    pub target_id: String,
    pub reason: String,
    pub triggered_by: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct StaleReport {
    pub flagged_facts: Vec<FactId>,
    pub flagged_chunks: Vec<ChunkId>,
}

fn windows_overlap(
    f1: &Position,
    u1: &Option<Position>,
    f2: &Position,
    u2: &Option<Position>,
) -> bool {
    let before = |p: &Position, u: &Option<Position>| u.as_ref().is_none_or(|e| p < e);
    before(f1, u2) && before(f2, u1)
}

fn insert_stale_once(
    store: &Store,
    target_kind: &str,
    target_id: &str,
    reason: &str,
    triggered_by: &str,
) -> Result<bool> {
    let existing = store.proposals(Some(ProposalStatus::Pending), Some(STALE_PROPOSAL_KIND))?;
    if existing.iter().any(|(_, _, payload, _)| {
        payload["target_kind"].as_str() == Some(target_kind)
            && payload["target_id"].as_str() == Some(target_id)
            && payload["triggered_by"].as_str() == Some(triggered_by)
    }) {
        return Ok(false);
    }
    let payload = json!({
        "target_kind": target_kind,
        "target_id": target_id,
        "reason": reason,
        "triggered_by": triggered_by,
    });
    store.insert_proposal(STALE_PROPOSAL_KIND, &payload, 1.0)?;
    Ok(true)
}

/// Flag facts sourced from `scene_id` / `position` when that scene is edited
/// (issue #47: "Editing chapter 8 in the synthetic series flags exactly the
/// facts sourced there").
///
/// Matches facts whose `Provenance::Extracted { chunk: Some(cid), .. }` points
/// to a chunk of `scene_id` (or `previous_chunks`), OR facts whose `true_from`
/// or `revealed_at` sits at `(position.book, position.chapter)` with an
/// explicit chapter citation in `note` or chunk provenance in that chapter.
pub fn flag_stale_for_scene_edit(
    store: &Store,
    scene_id: &SceneId,
    position: &Position,
    previous_chunks: &[ChunkId],
) -> Result<Vec<FactId>> {
    let current_chunks = store.chunk_ids_for_scene(scene_id)?;
    let mut chapter_chunks: std::collections::BTreeSet<String> = current_chunks
        .iter()
        .chain(previous_chunks.iter())
        .map(|c| c.as_str().to_string())
        .collect();
    for ch in store.chunks(&Scope::Author, None)? {
        if ch.position.book == position.book && ch.position.chapter == position.chapter {
            chapter_chunks.insert(ch.id.as_str().to_string());
        }
    }
    let facts = store.facts(&Scope::Author, None, None)?;
    let mut flagged = Vec::new();
    let trigger = format!("scene:{}:{}", scene_id.as_str(), position);
    for fact in facts {
        let chunk_sourced = match &fact.provenance {
            Provenance::Extracted {
                chunk: Some(cid), ..
            } => chapter_chunks.contains(cid.as_str()),
            _ => false,
        };
        let revealed_here = fact.revealed_at.book == position.book
            && fact.revealed_at.chapter == position.chapter
            && fact.revealed_at.scene == position.scene;
        let sourced_in_chapter = chunk_sourced || revealed_here;
        if sourced_in_chapter {
            let reason = format!(
                "Prose at {} (scene {}) was edited; review fact {} ({})",
                position,
                scene_id.as_str(),
                fact.id.as_str(),
                fact.predicate
            );
            insert_stale_once(store, "fact", fact.id.as_str(), &reason, &trigger)?;
            flagged.push(fact.id);
        }
    }
    Ok(flagged)
}

/// Flag dependent facts and prose chunks when an existing fact is retconned
/// (value, provenance, or clock changed — B-26 / #47).
pub fn flag_stale_for_fact_edit(
    store: &Store,
    edited: &Fact,
    reason_prefix: &str,
) -> Result<StaleReport> {
    let mut report = StaleReport::default();
    let trigger = format!("fact:{}", edited.id.as_str());

    // 1. Dependent facts: other facts about the same subject (or referencing
    //    subject/object) with overlapping truth windows.
    for other in store.facts(&Scope::Author, None, None)? {
        if other.id == edited.id {
            continue;
        }
        let related_entity = other.subject == edited.subject
            || matches!(&other.object, FactObject::Entity(e) if *e == edited.subject)
            || matches!(&edited.object, FactObject::Entity(e) if other.subject == *e);
        if !related_entity {
            continue;
        }
        if !windows_overlap(
            &edited.true_from,
            &edited.true_until,
            &other.true_from,
            &other.true_until,
        ) {
            continue;
        }
        let reason = format!(
            "{reason_prefix}: dependent fact {} ({}) may need review after editing {}",
            other.id.as_str(),
            other.predicate,
            edited.id.as_str()
        );
        insert_stale_once(store, "fact", other.id.as_str(), &reason, &trigger)?;
        report.flagged_facts.push(other.id);
    }

    // 2. Dependent prose chunks mentioning the subject at/after true_from.
    let entity = store.entity(&edited.subject, &Scope::Author)?;
    let aliases = store.aliases(&Scope::Author, Some(&edited.subject))?;
    let mut needles: Vec<String> = Vec::new();
    if let Some(e) = &entity {
        needles.push(e.canonical.clone());
    }
    for a in &aliases {
        needles.push(a.name.clone());
    }
    for chunk in store.chunks(&Scope::Author, None)? {
        if chunk.position < edited.true_from {
            continue;
        }
        let mentioned = chunk.entities.contains(&edited.subject)
            || needles
                .iter()
                .any(|n| !n.is_empty() && chunk.text.contains(n.as_str()));
        if mentioned {
            let reason = format!(
                "{reason_prefix}: chunk {} at {} mentions edited subject of {}",
                chunk.id.as_str(),
                chunk.position,
                edited.id.as_str()
            );
            insert_stale_once(store, "chunk", chunk.id.as_str(), &reason, &trigger)?;
            report.flagged_chunks.push(chunk.id);
        }
    }

    Ok(report)
}

/// List all pending stale-review flags. Strictly Author-only; returns empty
/// for Reader/Translator/Drafter scopes.
pub fn list_stale_flags(store: &Store, scope: &Scope) -> Result<Vec<StaleFlag>> {
    if !scope.is_author() {
        return Ok(Vec::new());
    }
    let rows = store.proposals(Some(ProposalStatus::Pending), Some(STALE_PROPOSAL_KIND))?;
    Ok(rows
        .into_iter()
        .map(|(id, _, payload, _)| StaleFlag {
            proposal_id: id.0,
            target_kind: payload["target_kind"]
                .as_str()
                .unwrap_or_default()
                .to_string(),
            target_id: payload["target_id"]
                .as_str()
                .unwrap_or_default()
                .to_string(),
            reason: payload["reason"].as_str().unwrap_or_default().to_string(),
            triggered_by: payload["triggered_by"]
                .as_str()
                .unwrap_or_default()
                .to_string(),
        })
        .collect())
}

/// Dismiss/resolve a pending stale-review flag by proposal id.
pub fn dismiss_stale_flag(store: &Store, proposal_id: &str) -> Result<bool> {
    store.decide_proposal(
        &ProposalId::from_string(proposal_id),
        ProposalStatus::Accepted,
    )
}
