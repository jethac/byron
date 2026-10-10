//! Author-visible comparison between a fix-it project and its recorded
//! reference source, plus durable recorded divergence decisions (issue #95).
//!
//! Comparison is strictly read-only on both sides: the source is consumed
//! through `Store::open_read_only` and a manifest read, the working store is
//! only queried. Decisions are explicit author records (a required reason
//! bound to the exact compared source/working fact versions) riding the
//! typed Author-only review lane — kind-tagged proposal rows. Nothing infers
//! intent from ordinary fact notes, nothing automatically changes canon or
//! undoes a decision, and decision records never leave Author scope.

use anyhow::{bail, Context, Result};
use byron_core::repo::queue::{ProposalRecord, ProposalStatus};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::BTreeMap;
use std::path::PathBuf;

use crate::{Fact, FactId, FactObject, ProposalId, Scope, Store, StudioProject};

/// Review-lane kind tag for recorded divergence decisions.
pub const DIVERGENCE_DECISION_KIND: &str = "divergence_decision";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DivergenceKind {
    Unchanged,
    Added,
    Removed,
    Changed,
}

/// One compared fact. `source` is the reference side, `working` the fix-it
/// side; the absent side is `None`. Version tokens are the complete
/// serialized fact of each side, so a decision can be checked verbatim
/// against later state without any hashing dependency.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DivergenceRow {
    pub fact_id: String,
    pub kind: DivergenceKind,
    pub source: Option<Fact>,
    pub working: Option<Fact>,
    /// Display names from each compared side, never fact identity tokens.
    #[serde(default)]
    pub source_labels: Option<DivergenceFactLabels>,
    #[serde(default)]
    pub working_labels: Option<DivergenceFactLabels>,
    pub source_version: Option<Value>,
    pub working_version: Option<Value>,
    pub decision: Option<DivergenceDecisionState>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DivergenceFactLabels {
    pub subject: String,
    pub object_entity: Option<String>,
}

fn fact_labels(fact: &Fact, names: &BTreeMap<String, String>) -> DivergenceFactLabels {
    let name = |id: &str| names.get(id).cloned().unwrap_or_else(|| id.to_string());
    DivergenceFactLabels {
        subject: name(&fact.subject.0),
        object_entity: match &fact.object {
            FactObject::Entity(id) => Some(name(&id.0)),
            FactObject::Literal(_) => None,
        },
    }
}

/// A recorded decision attached to a comparison row. `stale` is computed
/// against the current comparison: a decision whose compared versions no
/// longer match, or whose recorded source identity differs from the
/// reference now being compared, is displayed as stale — never silently
/// rewritten. `source_path`/`working_path` retain the exact identities the
/// decision was recorded against; the originating working path is history
/// only and never gates staleness.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DivergenceDecisionState {
    pub id: String,
    pub status: String,
    pub stale: bool,
    pub reason: String,
    pub recorded_at: String,
    pub source_path: String,
    pub working_path: String,
    pub source_version: Option<Value>,
    pub working_version: Option<Value>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DivergenceReport {
    /// Canonical working (fix-it) project path the report belongs to.
    pub working_path: String,
    /// Canonical reference source path that was compared.
    pub source_path: String,
    pub source_title: String,
    pub compared_at: String,
    /// Rows sorted by fact id.
    pub rows: Vec<DivergenceRow>,
}

/// An explicit author decision for one divergence row. The version tokens
/// and the compared source identity come verbatim from the comparison the
/// decision was taken from; the backend re-verifies all of them against the
/// current state before writing.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DivergenceDecisionInput {
    pub fact_id: String,
    /// `accepted` (intentional) or `rejected` (not intentional). Nothing is
    /// auto-applied either way.
    pub status: String,
    pub reason: String,
    pub source_version: Option<Value>,
    pub working_version: Option<Value>,
    /// Canonical reference path the comparison was taken against. The
    /// backend verifies this still equals the project's currently resolved
    /// source before binding it into the decision.
    pub source_path: String,
    /// Canonical working project path the comparison was taken against. The
    /// backend re-verifies this against the actually open project.
    pub working_path: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct DivergenceDecisionPayload {
    fact_id: String,
    reason: String,
    source_path: String,
    working_path: String,
    source_version: Option<Value>,
    working_version: Option<Value>,
}

fn fact_version(fact: &Fact) -> Value {
    serde_json::to_value(fact).expect("fact serialization cannot fail")
}

/// UTC timestamp in the same `YYYY-MM-DD HH:MM:SS` shape the store's SQL
/// defaults use, without adding a time dependency.
fn utc_now_string() -> String {
    let secs = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    let (h, m, s) = (secs / 3600 % 24, secs / 60 % 60, secs % 60);
    let z = (secs / 86_400) as i64 + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = yoe + era * 400 + i64::from(month <= 2);
    format!("{year:04}-{month:02}-{day:02} {h:02}:{m:02}:{s:02}")
}

fn status_string(status: ProposalStatus) -> String {
    match status {
        ProposalStatus::Pending => "pending".into(),
        ProposalStatus::Accepted => "accepted".into(),
        ProposalStatus::Edited => "edited".into(),
        ProposalStatus::Rejected => "rejected".into(),
        ProposalStatus::Stale => "stale".into(),
    }
}

impl StudioProject {
    /// The recorded reference source directory of this fix-it fork.
    fn divergence_source_dir(&self) -> Result<PathBuf> {
        match &self.metadata.source_path {
            Some(path) => Ok(PathBuf::from(path)),
            None => bail!(
                "This project has no recorded reference source; only fix-it forks track \
                 the project they diverge from"
            ),
        }
    }

    /// Validate and open the reference source strictly read-only. The
    /// returned path is the canonical source directory; the source project
    /// is never opened through the writable path.
    fn open_source_for_divergence(&self) -> Result<(Store, String, PathBuf)> {
        let recorded = self.divergence_source_dir()?;
        if !recorded.is_dir() {
            bail!(
                "Reference source {} is missing or moved. Restore the source project at \
                 this path before comparing; the working project and its prose are untouched",
                recorded.display()
            );
        }
        let canonical = recorded.canonicalize().with_context(|| {
            format!("Reference source {} cannot be resolved", recorded.display())
        })?;
        if canonical == self.path {
            bail!(
                "Recorded source path resolves to the working project itself; a project \
                 cannot be compared against its own canon"
            );
        }
        let manifest = byron_formats::read_project_manifest(&canonical)
            .with_context(|| format!("Reading reference source manifest {}", recorded.display()))?;
        let db = canonical.join("canon.db");
        if !db.is_file() {
            bail!(
                "Reference source {} has no canon.db; not a Byron project database",
                canonical.display()
            );
        }
        let store = Store::open_read_only(&db).context("Opening reference source read-only")?;
        Ok((store, manifest.title, canonical))
    }

    /// Author-only comparison of working canon facts against the recorded
    /// reference source. Both sides are read exactly once per query, so
    /// each side of the report is one coherent snapshot. Existing decision
    /// records are attached with their current staleness; comparing never
    /// writes anything.
    pub fn compare_source_divergences(&self) -> Result<DivergenceReport> {
        let (source_store, source_title, canonical_source) = self.open_source_for_divergence()?;
        let canonical_source_string = canonical_source.to_string_lossy().into_owned();
        let source_facts = source_store.facts(&Scope::Author, None, None)?;
        let working_facts = self.store.facts(&Scope::Author, None, None)?;
        let source_names: BTreeMap<String, String> = source_store
            .entities(&Scope::Author, None)?
            .into_iter()
            .map(|entity| (entity.id.0, entity.canonical))
            .collect();
        let working_names: BTreeMap<String, String> = self
            .store
            .entities(&Scope::Author, None)?
            .into_iter()
            .map(|entity| (entity.id.0, entity.canonical))
            .collect();
        let decisions = self.divergence_decisions()?;

        let mut source_by_id: BTreeMap<String, Fact> = BTreeMap::new();
        for f in source_facts {
            source_by_id.insert(f.id.0.clone(), f);
        }
        let mut working_by_id: BTreeMap<String, Fact> = BTreeMap::new();
        for f in working_facts {
            working_by_id.insert(f.id.0.clone(), f);
        }

        let mut ids: Vec<String> = source_by_id
            .keys()
            .chain(working_by_id.keys())
            .cloned()
            .collect();
        ids.sort();
        ids.dedup();

        let mut rows = Vec::new();
        for id in ids {
            let source = source_by_id.get(&id);
            let working = working_by_id.get(&id);
            let kind = match (source, working) {
                (Some(_), None) => DivergenceKind::Removed,
                (None, Some(_)) => DivergenceKind::Added,
                (Some(s), Some(w)) => {
                    if fact_version(s) == fact_version(w) {
                        DivergenceKind::Unchanged
                    } else {
                        DivergenceKind::Changed
                    }
                }
                (None, None) => continue,
            };
            let source_version = source.map(fact_version);
            let working_version = working.map(fact_version);
            let decision = decisions
                .iter()
                .find(|d| d.id == format!("divergence:{id}"))
                .map(|d| {
                    // Currency includes the compared source identity: a
                    // decision copied into a fork (whose immediate source is
                    // now the parent fix-it) stays history but is stale for
                    // the new reference even when fact tokens coincide. The
                    // originating working path is retained history only and
                    // never gates staleness.
                    let stale = d.source_path != canonical_source_string
                        || d.source_version != source_version
                        || d.working_version != working_version;
                    DivergenceDecisionState {
                        id: d.id.clone(),
                        status: d.status.clone(),
                        reason: d.reason.clone(),
                        recorded_at: d.recorded_at.clone(),
                        source_path: d.source_path.clone(),
                        working_path: d.working_path.clone(),
                        stale,
                        source_version: d.source_version.clone(),
                        working_version: d.working_version.clone(),
                    }
                });
            rows.push(DivergenceRow {
                fact_id: id,
                kind,
                source: source.cloned(),
                working: working.cloned(),
                source_labels: source.map(|fact| fact_labels(fact, &source_names)),
                working_labels: working.map(|fact| fact_labels(fact, &working_names)),
                source_version,
                working_version,
                decision,
            });
        }

        Ok(DivergenceReport {
            working_path: self.path.to_string_lossy().into(),
            source_path: canonical_source.to_string_lossy().into(),
            source_title,
            compared_at: utc_now_string(),
            rows,
        })
    }

    /// Recorded divergence decisions for this project (Author-only lane).
    /// Staleness is not evaluated here; it is computed against a concrete
    /// comparison in `compare_source_divergences`.
    pub fn divergence_decisions(&self) -> Result<Vec<DivergenceDecisionState>> {
        let mut out = Vec::new();
        for record in self.store.proposal_records(&Scope::Author)? {
            if record.kind != DIVERGENCE_DECISION_KIND {
                continue;
            }
            let payload: DivergenceDecisionPayload = serde_json::from_value(record.payload)
                .with_context(|| format!("Invalid divergence decision record {}", record.id))?;
            out.push(DivergenceDecisionState {
                id: record.id.0,
                status: status_string(record.status),
                stale: false,
                reason: payload.reason,
                recorded_at: record.created_at,
                source_path: payload.source_path,
                working_path: payload.working_path,
                source_version: payload.source_version,
                working_version: payload.working_version,
            });
        }
        Ok(out)
    }

    /// Record an explicit author decision for one divergence row. Verified
    /// in order, under the caller's project lock: the decision names this
    /// open project by canonical path; the source still exists and is not
    /// the working project; the compared source identity still equals the
    /// project's currently resolved reference (a decision compared against
    /// a different reference — e.g. one copied down a fork chain — is
    /// refused); the compared source/working versions are still current (a
    /// stale input is rejected and must be re-compared); and an actual
    /// divergence exists at those versions. A deterministic record id
    /// already occupied by another review kind is never overwritten.
    /// Recording never changes canon facts.
    pub fn record_divergence_decision(
        &self,
        decision: &DivergenceDecisionInput,
    ) -> Result<DivergenceReport> {
        let claimed = PathBuf::from(decision.working_path.trim());
        if claimed.as_os_str().is_empty() {
            bail!("A working project path is required to record a divergence decision");
        }
        let canonical_claim = claimed.canonicalize().with_context(|| {
            format!("Working project path {} does not exist", claimed.display())
        })?;
        if canonical_claim != self.path {
            bail!(
                "Decision refers to project {} but the open project is {}; reload the \
                 comparison against the open project before recording",
                claimed.display(),
                self.path.display()
            );
        }

        let fact_id = decision.fact_id.trim();
        if fact_id.is_empty() {
            bail!("A fact id is required to record a divergence decision");
        }
        let status = match decision.status.trim() {
            "accepted" => ProposalStatus::Accepted,
            "rejected" => ProposalStatus::Rejected,
            other => bail!("Decision status must be accepted or rejected, got {other:?}"),
        };
        let reason = decision.reason.trim();
        if reason.is_empty() {
            bail!(
                "A written reason is required to record a divergence decision; ordinary \
                 notes are never interpreted as intent"
            );
        }

        let (source_store, _title, canonical_source) = self.open_source_for_divergence()?;
        // Bind the compared source identity: the input must name the same
        // reference the project currently resolves to, so an old decision's
        // identity is never reinterpreted against a different reference.
        let claimed_source = PathBuf::from(decision.source_path.trim());
        if claimed_source.as_os_str().is_empty() {
            bail!("A compared source path is required to record a divergence decision");
        }
        let canonical_claimed_source = claimed_source.canonicalize().with_context(|| {
            format!(
                "The compared source path {} does not exist",
                claimed_source.display()
            )
        })?;
        if canonical_claimed_source != canonical_source {
            bail!(
                "The decision was compared against reference {} but this project's \
                 recorded reference is {}; compare against the current reference and \
                 record from its rows",
                claimed_source.display(),
                canonical_source.display()
            );
        }
        let source_fact = source_store.fact(&FactId::from_string(fact_id), &Scope::Author)?;
        let working_fact = self
            .store
            .fact(&FactId::from_string(fact_id), &Scope::Author)?;
        let current_source_version = source_fact.as_ref().map(fact_version);
        let current_working_version = working_fact.as_ref().map(fact_version);

        if current_source_version != decision.source_version
            || current_working_version != decision.working_version
        {
            bail!(
                "The compared source or working fact {fact_id} changed since the \
                 comparison was taken; compare again and record the decision from its \
                 current rows"
            );
        }
        if current_source_version == current_working_version {
            bail!(
                "Fact {fact_id} has no divergence between source and working canon at \
                 these versions; nothing to record"
            );
        }

        let payload = DivergenceDecisionPayload {
            fact_id: fact_id.to_string(),
            reason: reason.to_string(),
            source_path: canonical_source.to_string_lossy().into(),
            working_path: self.path.to_string_lossy().into(),
            source_version: current_source_version.clone(),
            working_version: current_working_version.clone(),
        };
        let record_id = format!("divergence:{fact_id}");
        // The deterministic id must never overwrite unrelated author review
        // data: an existing record of a different kind is a hard refusal.
        for existing in self.store.proposal_records(&Scope::Author)? {
            if existing.id.as_str() == record_id && existing.kind != DIVERGENCE_DECISION_KIND {
                bail!(
                    "Review record {record_id} already exists as kind {}; refusing to \
                     overwrite unrelated review data",
                    existing.kind
                );
            }
        }
        let record = ProposalRecord {
            id: ProposalId::from_string(record_id),
            kind: DIVERGENCE_DECISION_KIND.to_string(),
            payload: serde_json::to_value(&payload)?,
            status,
            rank: 0.0,
            created_at: utc_now_string(),
        };
        self.store
            .atomic(|store| store.upsert_proposal_record(&record))?;
        self.compare_source_divergences()
    }
}
