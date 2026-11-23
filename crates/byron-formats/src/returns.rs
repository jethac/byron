//! Translator returns, format v1 (`docs/translator-returns.md`): the row
//! types, limits, validator, canonical fact fingerprint and a writer.
//!
//! This is the single definition both sides of the boundary use. Byron's
//! author-side import (`byron_studio::translator_returns`) reads through
//! [`parse_translator_notes`]; a translator-side producer (Housecat) builds
//! [`TranslatorNoteRow`]s and writes them with [`write_translator_notes`],
//! which runs the same validation the importer will run. Nothing here needs
//! a store: a producer works from kit files alone.

use anyhow::{bail, Context, Result};
use byron_core::{Confidence, FactObject, Provenance};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::path::Path;

use crate::wire::WireFact;

/// The only return-file version this build reads and writes.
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

impl TranslatorNoteRow {
    /// A v1 note on a chunk. A chunk id is its own content identity, so no
    /// evidence is attached.
    pub fn for_chunk(
        id: impl Into<String>,
        chunk_id: impl Into<String>,
        note: impl Into<String>,
    ) -> Self {
        Self {
            v: TRANSLATOR_NOTE_FORMAT_VERSION,
            id: id.into(),
            target: TranslatorTarget {
                kind: TranslatorTargetKind::Chunk,
                id: chunk_id.into(),
            },
            note: note.into(),
            source: None,
            expect: None,
        }
    }

    /// A v1 note on a fact, carrying the fingerprint of the kit row the
    /// translator saw so an author-side edit under the same id is detected.
    pub fn for_fact(id: impl Into<String>, fact: &WireFact, note: impl Into<String>) -> Self {
        Self {
            v: TRANSLATOR_NOTE_FORMAT_VERSION,
            id: id.into(),
            target: TranslatorTarget {
                kind: TranslatorTargetKind::Fact,
                id: fact.id.clone(),
            },
            note: note.into(),
            source: None,
            expect: Some(TranslatorExpect {
                fact_fingerprint: Some(fact_fingerprint_from_wire(fact)),
            }),
        }
    }

    /// Attach free-form source metadata (must be a JSON object; Byron
    /// preserves it verbatim and never interprets it).
    pub fn with_source(mut self, source: serde_json::Value) -> Self {
        self.source = Some(source);
        self
    }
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

/// Producer-side fingerprint straight from a kit's `facts.jsonl` row. Byte
/// identical to the author-side `byron_studio::translator_returns::
/// fact_fingerprint` of the same fact, because both go through
/// [`canonical_fact_fingerprint`] with the kit's position strings.
pub fn fact_fingerprint_from_wire(fact: &WireFact) -> String {
    canonical_fact_fingerprint(&PublicFactFields {
        subject: &fact.subject,
        predicate: &fact.predicate,
        object: &fact.object,
        true_from: &fact.true_from,
        true_until: fact.true_until.as_deref(),
        revealed_at: &fact.revealed_at,
        known_by: fact.known_by.clone(),
        provenance: &fact.provenance,
        confidence: fact.confidence,
        when: fact.when.as_deref(),
    })
}

/// Parse and validate a whole return file before anything touches a store.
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

/// Validate one row against the v1 rules (version, id and note limits,
/// object-shaped `source`, fingerprints only on fact targets).
pub fn validate_row(row: &TranslatorNoteRow) -> Result<()> {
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

/// Serialize rows as a v1 return file: UTF-8, no BOM, one compact JSON
/// object per line, `\n` line endings. Every row is validated, note ids must
/// be unique (the importer refuses a file that reuses an id with different
/// content, so a producer never emits one), and the result must fit the
/// importer's file limit and re-parse to exactly the input.
pub fn render_translator_notes(rows: &[TranslatorNoteRow]) -> Result<String> {
    let mut seen: HashMap<&str, usize> = HashMap::new();
    let mut out = String::new();
    for (index, row) in rows.iter().enumerate() {
        validate_row(row).with_context(|| format!("row {}", index + 1))?;
        if let Some(first) = seen.insert(row.id.as_str(), index) {
            bail!(
                "note id {} is used by rows {} and {}; ids must be unique within a file",
                row.id,
                first + 1,
                index + 1
            );
        }
        out.push_str(&serde_json::to_string(row)?);
        out.push('\n');
    }
    if out.len() as u64 > MAX_NOTES_FILE_BYTES {
        bail!(
            "translator returns would be {} bytes, over the {MAX_NOTES_FILE_BYTES}-byte limit",
            out.len()
        );
    }
    if parse_translator_notes(out.as_bytes())? != rows {
        bail!("translator returns did not survive a write/parse round trip");
    }
    Ok(out)
}

/// Write a v1 return file (see [`render_translator_notes`]). The file is
/// written to a sibling temporary name and renamed into place, so a reader
/// never sees a half-written file.
pub fn write_translator_notes(path: &Path, rows: &[TranslatorNoteRow]) -> Result<()> {
    let text = render_translator_notes(rows)?;
    let file_name = path
        .file_name()
        .with_context(|| format!("{} has no file name", path.display()))?
        .to_string_lossy()
        .into_owned();
    let tmp = path.with_file_name(format!(".{file_name}.tmp"));
    std::fs::write(&tmp, text.as_bytes()).with_context(|| format!("writing {}", tmp.display()))?;
    std::fs::rename(&tmp, path).with_context(|| {
        let _ = std::fs::remove_file(&tmp);
        format!("moving {} into place", path.display())
    })
}
