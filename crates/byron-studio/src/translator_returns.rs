//! Translator-return notes (#98): import kit-returned translator notes into
//! the Author-only review queue. A validated UTF-8 JSONL file (one note per
//! line) becomes typed pending proposals on the existing proposals table —
//! no schema change, no canon or manuscript writes. Imports are atomic and
//! idempotent: exact replay is a no-op, a conflicting id or a collision with
//! another proposal kind rejects the whole file, and a resolved note is
//! never silently reopened.
//!
//! Target status is DERIVED on every read, never stored: a chunk id is the
//! exact-content identity (deterministic chunker), while a fact can be
//! edited under its id, so the format carries an optional canonical fact
//! fingerprint over public (non-redacted) semantic fields. With supplied
//! evidence an edited same-ID fact surfaces as edited; without it the note
//! is marked unverified rather than trusted. Missing targets stay preserved
//! with their original identity.

use anyhow::{bail, Context, Result};
use byron_core::repo::queue::{ProposalRecord, ProposalStatus};
use byron_core::{
    ChunkId, Confidence, Fact, FactId, FactObject, ProposalId, Provenance, Scope, Store,
};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::path::Path;

/// Queue proposal kind for imported translator notes.
pub const TRANSLATOR_NOTE_KIND: &str = "translator_note";
/// The only return-file version this build reads.
pub const TRANSLATOR_NOTE_FORMAT_VERSION: u32 = 1;
/// Return files are small author-facing artifacts, like manifests.
pub const MAX_NOTES_FILE_BYTES: u64 = 4 * 1024 * 1024;
/// Exact note text is preserved verbatim up to this size.
pub const MAX_NOTE_BYTES: usize = 16384;
/// Stable note ids stay URL/queue friendly.
pub const MAX_NOTE_ID_BYTES: usize = 128;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TranslatorTargetKind {
    Fact,
    Chunk,
}

impl TranslatorTargetKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Fact => "fact",
            Self::Chunk => "chunk",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TranslatorTarget {
    pub kind: TranslatorTargetKind,
    pub id: String,
}

/// Optional expected target evidence carried with the note. A chunk id
/// already identifies exact content, so only facts need a version token:
/// the canonical fingerprint over public semantic fields.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TranslatorExpect {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fact_fingerprint: Option<String>,
}

/// One row of the return file, exactly as documented in
/// `docs/translator-returns.md`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TranslatorNoteRow {
    pub v: u32,
    pub id: String,
    pub target: TranslatorTarget,
    pub note: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source: Option<serde_json::Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expect: Option<TranslatorExpect>,
}

/// The immutable typed proposal payload — exactly what the return file
/// carried, preserved for history. Nothing about the target's CURRENT state
/// is stored here; that is derived on read.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TranslatorNoteRecord {
    pub note_id: String,
    pub target_kind: String,
    pub target_id: String,
    pub note: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source: Option<serde_json::Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expect: Option<TranslatorExpect>,
    pub format_version: u32,
}

/// The public semantic fields of one fact, in the exact encoding a scoped
/// kit's `facts.jsonl` row exposes (`WireFact`): positions as `b.c.s[.p]`
/// strings, `FactObject`/`Provenance`/`Confidence` in their core serde
/// shapes, `when` as a bare string or null. A translator-side producer
/// computes evidence from these — never from the author-private `note` or
/// the redundant `id`, both of which are excluded.
#[derive(Debug, Clone, PartialEq)]
pub struct PublicFactFields<'a> {
    pub subject: &'a str,
    pub predicate: &'a str,
    pub object: &'a FactObject,
    pub true_from: &'a str,
    pub true_until: Option<&'a str>,
    pub revealed_at: &'a str,
    pub known_by: Vec<String>,
    pub provenance: &'a Provenance,
    pub confidence: Confidence,
    pub when: Option<&'a str>,
}

/// Canonical fact fingerprint over the PUBLIC semantic fields (see
/// [`PublicFactFields`]): compact JSON with the keys sorted
/// lexicographically (the serde_json default map order) and `known_by`
/// order-normalized. The exact producer recipe — executable straight from a
/// kit row — is pinned in `docs/translator-returns.md` and by the
/// `fingerprint_is_reproducible_from_an_exported_kit_wire_row` regression,
/// so an external producer cannot silently diverge from the reader-side
/// interpretation (the same function derives status on every read).
pub fn canonical_fact_fingerprint(fields: &PublicFactFields<'_>) -> String {
    let mut known_by = fields.known_by.clone();
    known_by.sort();
    let object = match &fields.object {
        FactObject::Literal(literal) => serde_json::json!({ "literal": literal }),
        FactObject::Entity(entity) => serde_json::json!({ "entity": entity.as_str() }),
    };
    let provenance = serde_json::to_value(fields.provenance).unwrap_or_default();
    serde_json::json!({
        "confidence": fields.confidence,
        "known_by": known_by,
        "object": object,
        "predicate": fields.predicate,
        "provenance": provenance,
        "revealed_at": fields.revealed_at,
        "subject": fields.subject,
        "true_from": fields.true_from,
        "true_until": fields.true_until,
        "when": fields.when,
    })
    .to_string()
}

/// Author-side fingerprint of a stored fact: the same canonical encoding as
/// [`canonical_fact_fingerprint`], with the core `Position` fields converted
/// to the kit's `b.c.s[.p]` string form so both sides of the evidence
/// boundary produce byte-identical output.
pub fn fact_fingerprint(fact: &Fact) -> String {
    let true_from = fact.true_from.to_string();
    let true_until = fact.true_until.as_ref().map(|p| p.to_string());
    let revealed_at = fact.revealed_at.to_string();
    let when = fact.when.as_ref().map(|w| w.0.clone());
    let known_by: Vec<String> = fact
        .known_by
        .iter()
        .map(|e| e.as_str().to_string())
        .collect();
    canonical_fact_fingerprint(&PublicFactFields {
        subject: fact.subject.as_str(),
        predicate: fact.predicate.as_str(),
        object: &fact.object,
        true_from: &true_from,
        true_until: true_until.as_deref(),
        revealed_at: &revealed_at,
        known_by,
        provenance: &fact.provenance,
        confidence: fact.confidence,
        when: when.as_deref(),
    })
}

/// Derived (never stored) status of a note's target, computed fresh on
/// every list so the queue can never claim "anchored" from stale state.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TranslatorTargetStatus {
    /// Chunk target exists (content identity) or fact target exists and its
    /// fingerprint matches the supplied evidence.
    Verified,
    /// Fact target exists but no fingerprint evidence was supplied: the
    /// note is anchored by id only, visibly unverified.
    Unverified,
    /// Fact target exists but differs from the supplied evidence: edited
    /// under its id.
    Edited,
    /// The target id no longer resolves; the note stays with its original
    /// target identity.
    Missing,
}

/// One queued translator note with its CURRENT derived status.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TranslatorNoteView {
    pub proposal_id: String,
    pub record: TranslatorNoteRecord,
    /// `null` while pending; otherwise the recorded decision.
    pub decision: Option<&'static str>,
    pub target_status: TranslatorTargetStatus,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TranslatorNoteDecision {
    /// The author has reviewed the note; it is archived as accepted.
    Resolve,
    /// The author rejects the note; it is archived as rejected.
    Reject,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct TranslatorImportReport {
    /// Unique note identities in the validated file.
    pub total: usize,
    /// Notes newly inserted as pending proposals.
    pub imported: usize,
    /// Exact replays of already-imported notes (no-ops).
    pub duplicates: usize,
}

fn record_from_row(row: &TranslatorNoteRow) -> TranslatorNoteRecord {
    TranslatorNoteRecord {
        note_id: row.id.clone(),
        target_kind: row.target.kind.as_str().to_string(),
        target_id: row.target.id.clone(),
        note: row.note.clone(),
        source: row.source.clone(),
        expect: row.expect.clone(),
        format_version: TRANSLATOR_NOTE_FORMAT_VERSION,
    }
}

/// Parse and validate a whole return file before anything touches the store.
/// Blank lines are skipped (the shared JSONL convention); every other line
/// must be a schema-valid v1 note.
pub fn parse_translator_notes(bytes: &[u8]) -> Result<Vec<TranslatorNoteRow>> {
    let text = std::str::from_utf8(bytes).context("translator returns file is not valid UTF-8")?;
    let mut rows = Vec::new();
    for (index, line) in text.lines().enumerate() {
        let line = line.trim();
        if line.is_empty() {
            continue;
        }
        let value: serde_json::Value = serde_json::from_str(line)
            .with_context(|| format!("line {} is not valid JSON", index + 1))?;
        if !value.is_object() {
            bail!("line {} is not a JSON object", index + 1);
        }
        let row: TranslatorNoteRow = serde_json::from_value(value.clone())
            .with_context(|| format!("line {} is not a v1 translator note", index + 1))?;
        validate_row(&row).with_context(|| format!("line {}", index + 1))?;
        rows.push(row);
    }
    Ok(rows)
}

fn validate_row(row: &TranslatorNoteRow) -> Result<()> {
    if row.v != TRANSLATOR_NOTE_FORMAT_VERSION {
        bail!(
            "unsupported translator-returns version {} (this build reads {})",
            row.v,
            TRANSLATOR_NOTE_FORMAT_VERSION
        );
    }
    if row.id.trim().is_empty() {
        bail!("note id is required");
    }
    if row.id.len() > MAX_NOTE_ID_BYTES {
        bail!("note id exceeds the {MAX_NOTE_ID_BYTES}-byte limit");
    }
    if row.target.id.trim().is_empty() {
        bail!("note {} has an empty target id", row.id);
    }
    if row.note.is_empty() || row.note.trim().is_empty() {
        bail!("note {} has empty text", row.id);
    }
    if row.note.len() > MAX_NOTE_BYTES {
        bail!(
            "note {} exceeds the {MAX_NOTE_BYTES}-byte note limit",
            row.id
        );
    }
    if let Some(source) = &row.source {
        if !source.is_object() {
            bail!("note {} source metadata must be a JSON object", row.id);
        }
    }
    if let Some(expect) = &row.expect {
        if expect.fact_fingerprint.is_some() && row.target.kind != TranslatorTargetKind::Fact {
            bail!(
                "note {} carries a fact fingerprint but targets a {}",
                row.id,
                row.target.kind.as_str()
            );
        }
    }
    Ok(())
}

/// Read a return file with the shared safety rules: regular files only (no
/// symlinks or special files), bounded size, valid UTF-8. The regular-type
/// and size checks are repeated on the OPEN file descriptor (closing the
/// stat→read swap window of the old symlink_metadata-only check), and the
/// read itself is bounded to `MAX_NOTES_FILE_BYTES + 1` so a swapped-in
/// file can never cause an unbounded read.
fn read_notes_file(path: &Path) -> Result<Vec<u8>> {
    use std::io::Read;
    let meta =
        std::fs::symlink_metadata(path).with_context(|| format!("stat {}", path.display()))?;
    if !meta.is_file() {
        bail!(
            "{} is not a regular file; translator returns must not contain links or special files",
            path.display()
        );
    }
    let file = std::fs::File::open(path).with_context(|| format!("opening {}", path.display()))?;
    let open_meta = file
        .metadata()
        .with_context(|| format!("stat {}", path.display()))?;
    if !open_meta.is_file() {
        bail!(
            "{} is not a regular file; translator returns must not contain links or special files",
            path.display()
        );
    }
    if open_meta.len() > MAX_NOTES_FILE_BYTES {
        bail!(
            "{} exceeds the {MAX_NOTES_FILE_BYTES}-byte translator-returns limit",
            path.display()
        );
    }
    let mut bytes = Vec::new();
    file.take(MAX_NOTES_FILE_BYTES + 1)
        .read_to_end(&mut bytes)
        .with_context(|| format!("reading {}", path.display()))?;
    if bytes.len() as u64 > MAX_NOTES_FILE_BYTES {
        bail!(
            "{} exceeds the {MAX_NOTES_FILE_BYTES}-byte translator-returns limit",
            path.display()
        );
    }
    Ok(bytes)
}

/// Import a validated return file into the open project's Author review
/// queue. The whole file is applied in one transaction: any rejection leaves
/// the store verbatim.
pub fn import_translator_notes(store: &Store, path: &Path) -> Result<TranslatorImportReport> {
    let rows = parse_translator_notes(&read_notes_file(path)?)?;
    // Collapse within-file exact duplicates; differing content under one id
    // is a conflict inside the file itself.
    let mut unique: Vec<TranslatorNoteRow> = Vec::new();
    for row in rows {
        if let Some(existing) = unique.iter().find(|r| r.id == row.id) {
            let same = existing.target == row.target
                && existing.note == row.note
                && existing.source == row.source
                && existing.expect == row.expect;
            if !same {
                bail!(
                    "note id {} appears twice in the file with different content",
                    row.id
                );
            }
            continue;
        }
        unique.push(row);
    }

    let mut report = TranslatorImportReport {
        total: unique.len(),
        imported: 0,
        duplicates: 0,
    };
    store
        .atomic(|store| {
            let existing: HashMap<String, (String, serde_json::Value)> = store
                .proposals(None, None)?
                .into_iter()
                .map(|(id, kind, payload, _)| (id.0, (kind, payload)))
                .collect();
            for row in &unique {
                let proposal_id = translator_note_proposal_id(&row.id);
                match existing.get(&proposal_id) {
                    None => {
                        let record = record_from_row(row);
                        // Deterministic queue id; the conflict/collision
                        // checks above ran inside this same transaction, so
                        // the upsert can never overwrite another kind.
                        store.upsert_proposal_record(&ProposalRecord {
                            id: ProposalId::from_string(proposal_id.clone()),
                            kind: TRANSLATOR_NOTE_KIND.into(),
                            payload: serde_json::to_value(&record)?,
                            status: ProposalStatus::Pending,
                            rank: 1.0,
                            created_at: utc_now_string(),
                        })?;
                        report.imported += 1;
                    }
                    Some((kind, payload)) => {
                        if kind != TRANSLATOR_NOTE_KIND {
                            return Err(byron_core::Error::Other(format!(
                                "note id {} collides with existing {kind} proposal {proposal_id}; \
                                 translator returns never overwrite another proposal kind",
                                row.id
                            )));
                        }
                        let stored: TranslatorNoteRecord = serde_json::from_value(payload.clone())
                            .map_err(|e| {
                                byron_core::Error::Other(format!(
                                    "existing proposal {proposal_id} is not a readable translator note: {e}"
                                ))
                            })?;
                        if record_from_row(row) != stored {
                            return Err(byron_core::Error::Other(format!(
                                "note id {} conflicts with the already-imported {proposal_id}; \
                                 imported notes and their evidence are immutable",
                                row.id
                            )));
                        }
                        // Exact replay — including a resolved note, which
                        // stays exactly as the author decided it, and an
                        // edit-after-import, which never refreshes the
                        // original evidence away.
                        report.duplicates += 1;
                    }
                }
            }
            Ok(())
        })
        .map_err(|e| anyhow::anyhow!("{e}"))?;
    Ok(report)
}

/// Deterministic queue proposal id for a note id.
pub fn translator_note_proposal_id(note_id: &str) -> String {
    format!("{TRANSLATOR_NOTE_KIND}:{note_id}")
}

/// List every queued translator note with its CURRENT derived target status
/// and recorded decision, if any. Pure read: no store write, no history
/// mutation, nothing reopened.
pub fn list_translator_notes(store: &Store) -> Result<Vec<TranslatorNoteView>> {
    let mut views = Vec::new();
    for record in store.proposal_records(&Scope::Author)? {
        if record.kind != TRANSLATOR_NOTE_KIND {
            continue;
        }
        let parsed: TranslatorNoteRecord =
            serde_json::from_value(record.payload).with_context(|| {
                format!(
                    "queued translator note {} is not a readable translator note",
                    record.id
                )
            })?;
        let target_status = derive_target_status(store, &parsed)?;
        let decision = match record.status {
            ProposalStatus::Pending => None,
            ProposalStatus::Accepted => Some("accepted"),
            ProposalStatus::Rejected => Some("rejected"),
            ProposalStatus::Edited => Some("edited"),
            ProposalStatus::Stale => Some("stale"),
        };
        views.push(TranslatorNoteView {
            proposal_id: record.id.0,
            record: parsed,
            decision,
            target_status,
        });
    }
    Ok(views)
}

fn derive_target_status(
    store: &Store,
    record: &TranslatorNoteRecord,
) -> Result<TranslatorTargetStatus> {
    match record.target_kind.as_str() {
        "chunk" => {
            let exists = store
                .chunk(&ChunkId::from_string(&record.target_id))?
                .is_some();
            Ok(if exists {
                // The deterministic chunk id IS the content identity.
                TranslatorTargetStatus::Verified
            } else {
                TranslatorTargetStatus::Missing
            })
        }
        "fact" => {
            let fact = store.fact(&FactId::from_string(&record.target_id), &Scope::Author)?;
            let Some(fact) = fact else {
                return Ok(TranslatorTargetStatus::Missing);
            };
            match record
                .expect
                .as_ref()
                .and_then(|expect| expect.fact_fingerprint.as_deref())
            {
                Some(evidence) => {
                    if evidence == fact_fingerprint(&fact) {
                        Ok(TranslatorTargetStatus::Verified)
                    } else {
                        Ok(TranslatorTargetStatus::Edited)
                    }
                }
                None => Ok(TranslatorTargetStatus::Unverified),
            }
        }
        other => bail!(
            "queued translator note {} has an unknown target kind {other:?}",
            record.note_id
        ),
    }
}

/// Resolve or reject a pending translator note. The typed record identity is
/// verified first; only pending rows are decidable, and a decision changes
/// nothing but the proposal status (content/history preserved).
pub fn decide_translator_note(
    store: &Store,
    proposal_id: &str,
    decision: TranslatorNoteDecision,
) -> Result<()> {
    let status = match decision {
        TranslatorNoteDecision::Resolve => ProposalStatus::Accepted,
        TranslatorNoteDecision::Reject => ProposalStatus::Rejected,
    };
    store
        .atomic(|store| {
            let existing = store
                .proposals(None, None)?
                .into_iter()
                .find(|(id, _, _, _)| id.as_str() == proposal_id);
            let Some((id, kind, payload, _)) = existing else {
                return Err(byron_core::Error::NotFound(format!(
                    "translator note {proposal_id} does not exist"
                )));
            };
            if kind != TRANSLATOR_NOTE_KIND {
                return Err(byron_core::Error::Other(format!(
                    "proposal {id} is a {kind} item, not a translator note"
                )));
            }
            let record: TranslatorNoteRecord = serde_json::from_value(payload).map_err(|e| {
                byron_core::Error::Other(format!(
                    "translator note {id} payload is unreadable; \
                     refusing to decide an unverified record: {e}"
                ))
            })?;
            let _ = record;
            let decided = store.decide_proposal(&ProposalId::from_string(proposal_id), status)?;
            if !decided {
                return Err(byron_core::Error::Other(format!(
                    "translator note {proposal_id} is not pending; the author already decided it"
                )));
            }
            Ok(())
        })
        .map_err(|e| anyhow::anyhow!("{e}"))?;
    Ok(())
}

/// UTC wall-clock timestamp in the proposals table's `datetime('now')`
/// shape (`YYYY-MM-DD HH:MM:SS`), computed without extra dependencies.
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
