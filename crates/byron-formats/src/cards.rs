//! SillyTavern V2/V3 character cards (JSON and PNG `chara`/`ccv3` `tEXt`
//! chunks) and SillyTavern/Agnai lorebook import & export (B-07, #74, #82).
//!
//! Contracts:
//! - Lossless V2 (`chara_card_v2`) and V3 (`chara_card_v3`) character card
//!   round-trip: unknown fields inside `data`, `extensions`, and top-level
//!   envelope fields survive import → export verbatim.
//! - PNG cards embed base64-encoded UTF-8 JSON inside a `tEXt` chunk (`ccv3`
//!   for V3, `chara` for V2; uncompressed `iTXt` is also accepted on read).
//!   When both `ccv3` and `chara` are present, `ccv3` takes precedence per
//!   the Character Card V3 specification.
//! - Lorebook / world-info entries (`character_book` or standalone JSON)
//!   ALWAYS import as `Confidence::Proposed` facts at the series start
//!   (`1.1.1`) with `Provenance::Imported { source }` and keyword triggers
//!   preserved in `note`. They are NEVER auto-asserted, so they stay
//!   invisible to the reveal gate and every non-Author scope until the
//!   author explicitly asserts them.
//! - Exporting a card under a non-Author scope strictly gates the entity's
//!   canonical name (using the scope's known alias or generic name) and
//!   strips author-only direction (`system_prompt`, `post_history_instructions`,
//!   and any embedded `character_book`).

use anyhow::{bail, Context, Result};
use serde::{Deserialize, Serialize};
use serde_json::{json, Map, Value};
use std::fs;
use std::path::Path;

use byron_core::chunker;
use byron_core::ids::{EntityId, FactId, PhaseId, SceneId};
use byron_core::model::{
    CharacterCardData, Confidence, Entity, EntityKind, Fact, FactObject, Provenance, VoicePhase,
};
use byron_core::{Position, Scope, Store};

use crate::import::MAX_FILE_BYTES;
use crate::zip::crc32;

const PNG_SIG: [u8; 8] = [137, 80, 78, 71, 13, 10, 26, 10];
const ENVELOPE_EXT_KEY: &str = "byron_card_envelope";

/// Target card specification version on export.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum CardVersion {
    /// Preserve the card's original spec (defaulting to V2 if created in Byron).
    #[default]
    Auto,
    /// Force SillyTavern V2 (`chara_card_v2` / `2.0`, PNG chunk `chara`).
    V2,
    /// Force SillyTavern V3 (`chara_card_v3` / `3.0`, PNG chunk `ccv3`).
    V3,
}

/// Parsed SillyTavern character card envelope (V1/V2/V3) preserving every
/// unknown field at both top level and inside `data`.
#[derive(Debug, Clone, PartialEq)]
pub struct CharacterCard {
    pub spec: String,
    pub spec_version: String,
    pub data: CharacterCardData,
    /// Unknown top-level envelope fields (outside `spec`, `spec_version`, `data`).
    pub extra: Map<String, Value>,
}

impl CharacterCard {
    /// Character name from `data.name`, trimmed (empty if missing).
    pub fn name(&self) -> &str {
        self.data
            .get("name")
            .and_then(Value::as_str)
            .map(str::trim)
            .unwrap_or("")
    }

    /// True if this card uses the Character Card V3 spec.
    pub fn is_v3(&self) -> bool {
        self.spec == "chara_card_v3" || self.spec_version.starts_with('3')
    }

    /// Serialize to a JSON `Value`, optionally forcing V2 or V3 spec headers.
    pub fn to_json_value(&self, version: CardVersion) -> Value {
        let mut root = self.extra.clone();
        let (spec, spec_version) = match version {
            CardVersion::Auto => (self.spec.as_str(), self.spec_version.as_str()),
            CardVersion::V2 => ("chara_card_v2", "2.0"),
            CardVersion::V3 => ("chara_card_v3", "3.0"),
        };
        root.insert("spec".to_string(), json!(spec));
        root.insert("spec_version".to_string(), json!(spec_version));
        root.insert("data".to_string(), Value::Object(self.data.clone()));
        Value::Object(root)
    }

    /// Encode this card into `VoicePhase.card`, preserving non-default
    /// envelope metadata (`spec`, `spec_version`, top-level `extra`) inside
    /// `extensions.byron_card_envelope` (tagged with `__byron_internal: true`
    /// and preserving any pre-existing user value under that key) so
    /// round-tripping is lossless without overwriting user keys.
    pub fn into_phase_card(mut self) -> CharacterCardData {
        let needs_envelope =
            self.spec != "chara_card_v2" || self.spec_version != "2.0" || !self.extra.is_empty();
        if needs_envelope {
            let had_extensions = self.data.contains_key("extensions");
            let ext_entry = self
                .data
                .entry("extensions".to_string())
                .or_insert_with(|| Value::Object(Map::new()));
            if let Some(ext_map) = ext_entry.as_object_mut() {
                let prev_user = ext_map.remove(ENVELOPE_EXT_KEY);
                let mut wrapper = Map::new();
                wrapper.insert("__byron_internal".to_string(), json!(true));
                wrapper.insert("spec".to_string(), json!(self.spec));
                wrapper.insert("spec_version".to_string(), json!(self.spec_version));
                wrapper.insert("extra".to_string(), Value::Object(self.extra));
                wrapper.insert("had_extensions".to_string(), json!(had_extensions));
                if let Some(prev) = prev_user {
                    wrapper.insert("prev_user_value".to_string(), prev);
                }
                ext_map.insert(ENVELOPE_EXT_KEY.to_string(), Value::Object(wrapper));
            }
        }
        self.data
    }

    /// Reconstruct a [`CharacterCard`] from a stored `VoicePhase.card`,
    /// restoring any preserved envelope metadata cleanly while leaving any
    /// user-owned `extensions.byron_card_envelope` untouched.
    pub fn from_phase_card(card: &CharacterCardData) -> Self {
        let mut data = card.clone();
        let mut spec = "chara_card_v2".to_string();
        let mut spec_version = "2.0".to_string();
        let mut extra = Map::new();
        let mut remove_extensions_if_empty = false;

        if let Some(ext) = data.get_mut("extensions").and_then(Value::as_object_mut) {
            let is_internal = ext
                .get(ENVELOPE_EXT_KEY)
                .and_then(|v| v.get("__byron_internal"))
                .and_then(Value::as_bool)
                == Some(true);
            if is_internal {
                if let Some(mut env) = ext.remove(ENVELOPE_EXT_KEY) {
                    if let Some(s) = env.get("spec").and_then(Value::as_str) {
                        spec = s.to_string();
                    }
                    if let Some(sv) = env.get("spec_version").and_then(Value::as_str) {
                        spec_version = sv.to_string();
                    }
                    if let Some(ex) = env.get("extra").and_then(Value::as_object) {
                        extra = ex.clone();
                    }
                    let had_extensions = env
                        .get("had_extensions")
                        .and_then(Value::as_bool)
                        .unwrap_or(true);
                    if let Some(prev) = env
                        .as_object_mut()
                        .and_then(|m| m.remove("prev_user_value"))
                    {
                        ext.insert(ENVELOPE_EXT_KEY.to_string(), prev);
                    } else if !had_extensions && ext.is_empty() {
                        remove_extensions_if_empty = true;
                    }
                }
            }
        }
        if remove_extensions_if_empty {
            data.remove("extensions");
        }
        Self {
            spec,
            spec_version,
            data,
            extra,
        }
    }
}

/// Options controlling character card import.
#[derive(Debug, Clone, Default)]
pub struct CardImportOptions {
    /// Attach the card's voice phase to an existing entity instead of creating
    /// a new Character entity.
    pub entity: Option<EntityId>,
    /// Label for the imported voice phase (defaults to `"Imported card"`).
    pub label: Option<String>,
    /// Start position for the voice phase (defaults to series start `1.1.1`).
    pub from: Option<Position>,
    /// Optional exclusive end position for the voice phase.
    pub until: Option<Position>,
    /// Provenance source label (defaults to the file name).
    pub source: Option<String>,
    /// Whether to also import an embedded `character_book` as Proposed facts
    /// (defaults to `true`).
    pub import_lorebook: Option<bool>,
    /// Optional stable key for deterministic id derivation on retries.
    pub request_key: Option<String>,
}

/// Result of importing a character card.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CardImportReport {
    pub entity_id: String,
    pub entity_name: String,
    pub entity_created: bool,
    pub phase_id: String,
    pub phase_created: bool,
    pub spec: String,
    pub spec_version: String,
    pub lorebook_facts: usize,
}

/// Options controlling lorebook / world-info import.
#[derive(Debug, Clone, Default)]
pub struct LorebookImportOptions {
    /// Attach imported facts to this entity instead of creating/reusing a
    /// `Concept` entity for the lorebook.
    pub subject: Option<EntityId>,
    /// Provenance source label (defaults to lorebook name or file name).
    pub source: Option<String>,
    /// Start/reveal position for imported facts (defaults to `1.1.1`).
    pub at: Option<Position>,
    /// Optional stable key for deterministic id derivation on retries.
    pub request_key: Option<String>,
}

/// Result of importing a lorebook / world-info file.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LorebookImportReport {
    pub subject_id: String,
    pub subject_name: String,
    pub subject_created: bool,
    pub source: String,
    pub facts_imported: usize,
    pub fact_ids: Vec<String>,
}

/// Normalized representation of one lorebook / world-info entry.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct LorebookEntry {
    pub uid: String,
    pub name: String,
    pub keys: Vec<String>,
    pub secondary_keys: Vec<String>,
    pub content: String,
    pub enabled: bool,
    pub constant: bool,
    pub insertion_order: Option<i64>,
    pub raw: Value,
}

// ---------------------------------------------------------------- Parsing --

/// Parse a SillyTavern V1, V2, or V3 character card from JSON bytes.
pub fn parse_card_json(bytes: &[u8]) -> Result<CharacterCard> {
    let value: Value = serde_json::from_slice(bytes).context("parsing character card JSON")?;
    parse_card_value(value)
}

/// Parse a SillyTavern V1, V2, or V3 character card from a JSON `Value`.
pub fn parse_card_value(value: Value) -> Result<CharacterCard> {
    let mut obj = match value {
        Value::Object(m) => m,
        _ => bail!("character card JSON must be an object"),
    };

    // V2 / V3 envelope: `{ "spec": "chara_card_v2"|"chara_card_v3", "spec_version": "...", "data": { ... } }`
    if let Some(data_val) = obj.remove("data") {
        let data = match data_val {
            Value::Object(m) => m,
            _ => bail!("character card `data` must be a JSON object"),
        };
        let spec = obj
            .remove("spec")
            .and_then(|v| v.as_str().map(str::to_string))
            .unwrap_or_else(|| "chara_card_v2".to_string());
        let spec_version = obj
            .remove("spec_version")
            .and_then(|v| v.as_str().map(str::to_string))
            .unwrap_or_else(|| {
                if spec == "chara_card_v3" {
                    "3.0".to_string()
                } else {
                    "2.0".to_string()
                }
            });
        return Ok(CharacterCard {
            spec,
            spec_version,
            data,
            extra: obj,
        });
    }

    // Bare V1 card: top-level object with at least `name`.
    if obj.get("name").and_then(Value::as_str).is_some() {
        return Ok(CharacterCard {
            spec: "chara_card_v2".to_string(),
            spec_version: "2.0".to_string(),
            data: obj,
            extra: Map::new(),
        });
    }

    bail!("JSON object is neither a SillyTavern V2/V3 envelope (`data`) nor a V1 card (`name`)")
}

/// Parse a SillyTavern V2 (`chara`) or V3 (`ccv3`) character card embedded
/// in a PNG file's `tEXt` (or uncompressed `iTXt`) chunk.
pub fn parse_card_png(bytes: &[u8]) -> Result<CharacterCard> {
    let (keyword, b64_payload) = extract_png_card_chunk(bytes)?;
    let decoded = base64_decode(&b64_payload)
        .with_context(|| format!("decoding base64 payload in PNG `{keyword}` chunk"))?;
    let mut card = parse_card_json(&decoded)
        .with_context(|| format!("parsing JSON inside PNG `{keyword}` chunk"))?;
    if keyword.eq_ignore_ascii_case("ccv3") && card.spec == "chara_card_v2" {
        card.spec = "chara_card_v3".to_string();
        card.spec_version = "3.0".to_string();
    }
    Ok(card)
}

/// Read a character card from disk, auto-detecting PNG vs JSON by signature
/// (or extension). Enforces [`MAX_FILE_BYTES`] before allocating.
pub fn read_card_file(path: &Path) -> Result<CharacterCard> {
    let bytes = read_bounded_file(path)?;
    if bytes.starts_with(&PNG_SIG) {
        parse_card_png(&bytes)
    } else {
        parse_card_json(&bytes)
    }
}

// ---------------------------------------------------------------- Import ---

/// Import a SillyTavern V2/V3 character card (JSON or PNG) from `path` into
/// `store` atomically. Creates a Character entity (unless `opts.entity` is
/// set) with one [`VoicePhase`] at `opts.from` (default `1.1.1`) storing the
/// card verbatim, and converts any embedded `character_book` into
/// `Confidence::Proposed` facts at `1.1.1` with `Provenance::Imported`.
pub fn import_card_file(
    store: &Store,
    path: &Path,
    opts: &CardImportOptions,
) -> Result<CardImportReport> {
    let card = read_card_file(path)?;
    let default_source = path
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| "character_card".to_string());
    let mut resolved_opts = opts.clone();
    if resolved_opts.source.is_none() {
        resolved_opts.source = Some(default_source);
    }
    import_card(store, card, &resolved_opts)
}

/// Import an already-parsed [`CharacterCard`] into `store` atomically.
pub fn import_card(
    store: &Store,
    card: CharacterCard,
    opts: &CardImportOptions,
) -> Result<CardImportReport> {
    let card_name = card.name().to_string();
    let entity_name = if card_name.is_empty() {
        opts.source
            .clone()
            .unwrap_or_else(|| "Unnamed Character".to_string())
    } else {
        card_name
    };
    let spec = card.spec.clone();
    let spec_version = card.spec_version.clone();
    let from = opts.from.unwrap_or_else(|| Position::new(1, 1, 1));
    if let Some(until) = opts.until {
        if until <= from {
            bail!("voice phase `until` ({until}) must be after `from` ({from})");
        }
    }
    let label = opts
        .label
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
        .unwrap_or_else(|| "Imported card".to_string());
    let source = opts
        .source
        .clone()
        .unwrap_or_else(|| format!("card:{entity_name}"));

    // Extract optional embedded character_book BEFORE moving card into phase.
    let embedded_book = if opts.import_lorebook.unwrap_or(true) {
        card.data.get("character_book").cloned()
    } else {
        None
    };
    let book_entries = match embedded_book {
        Some(Value::Null) | None => Vec::new(),
        Some(book_val) => {
            parse_lorebook_value(&book_val)
                .context("parsing embedded `character_book`")?
                .1
        }
    };

    // Canonical payload fingerprint so two distinct cards that happen to share
    // a display name never overwrite each other when request_key is omitted,
    // while retrying the exact same card remains strictly idempotent.
    let card_fingerprint = canonical_json_fingerprint(&card.to_json_value(CardVersion::Auto));
    let phase_card = card.into_phase_card();

    let report = store
        .atomic(|s| {
            let (entity_id, resolved_name, entity_created) = match &opts.entity {
                Some(existing_id) => {
                    let ent = s.entity(existing_id, &Scope::Author)?.ok_or_else(|| {
                        byron_core::Error::NotFound(format!("entity {existing_id}"))
                    })?;
                    (ent.id, ent.canonical, false)
                }
                None => {
                    let key = opts
                        .request_key
                        .as_deref()
                        .unwrap_or(card_fingerprint.as_str());
                    let id = derived_entity_id(&format!("card\u{1f}{key}"));
                    let existing = s.entity(&id, &Scope::Author)?;
                    let created = existing.is_none();
                    let notes = existing.map(|e| e.notes).unwrap_or_default();
                    s.upsert_entity(&Entity {
                        id: id.clone(),
                        kind: EntityKind::Character,
                        canonical: entity_name.clone(),
                        notes,
                    })?;
                    (id, entity_name.clone(), created)
                }
            };

            let phase_key = match &opts.request_key {
                Some(k) => format!("card_phase\u{1f}{}\u{1f}{k}", entity_id.as_str()),
                None => format!(
                    "card_phase\u{1f}{}\u{1f}{label}\u{1f}{from}",
                    entity_id.as_str()
                ),
            };
            let phase_id = derived_phase_id(&phase_key);
            let existing_phases = s.phases(&Scope::Author, Some(&entity_id))?;
            let phase_created = !existing_phases.iter().any(|p| p.id == phase_id);
            let phase = VoicePhase {
                id: phase_id.clone(),
                entity: entity_id.clone(),
                label: label.clone(),
                from,
                until: opts.until,
                card: phase_card,
                examples_from_prose: false,
            };
            s.upsert_phase(&phase)?;

            let mut lorebook_facts = 0usize;
            let identity_key = opts
                .request_key
                .as_deref()
                .unwrap_or(card_fingerprint.as_str());
            for (idx, entry) in book_entries.iter().enumerate() {
                if entry.content.trim().is_empty() && entry.keys.is_empty() {
                    continue;
                }
                let fact = lorebook_entry_to_fact(
                    &entity_id,
                    entry,
                    idx,
                    &source,
                    Position::new(1, 1, 1),
                    identity_key,
                );
                // Insert-if-absent: never revert or overwrite an author's reviewed/asserted fact.
                if s.fact(&fact.id, &Scope::Author)?.is_none() {
                    s.insert_fact(&fact)?;
                    lorebook_facts += 1;
                }
            }

            Ok(CardImportReport {
                entity_id: entity_id.as_str().to_string(),
                entity_name: resolved_name,
                entity_created,
                phase_id: phase_id.as_str().to_string(),
                phase_created,
                spec,
                spec_version,
                lorebook_facts,
            })
        })
        .map_err(|e| anyhow::anyhow!("character card import failed: {e}"))?;

    Ok(report)
}

// ---------------------------------------------------------------- Export ---

/// Export a character's [`VoicePhase`] as a SillyTavern V2 or V3 JSON
/// [`CharacterCard`], strictly respecting `scope`.
///
/// Under any non-Author scope:
/// - Only phases visible at `scope` may be exported.
/// - The entity's raw canonical name (and any unrevealed aliases) are replaced
///   throughout the card (both exact values and embedded occurrences) with the
///   scope's known alias or generic name, and custom top-level `extra` fields
///   are gated too.
/// - `system_prompt`, `post_history_instructions`, and `character_book` are
///   stripped so author direction and private notes never leave the scope.
pub fn export_phase_card(
    store: &Store,
    scope: &Scope,
    phase_id: &PhaseId,
    version: CardVersion,
) -> Result<(CharacterCard, Value)> {
    let phases = store.phases(scope, None)?;
    let phase = phases
        .into_iter()
        .find(|p| &p.id == phase_id)
        .ok_or_else(|| anyhow::anyhow!("voice phase `{phase_id}` is not visible in this scope"))?;

    let mut card = CharacterCard::from_phase_card(&phase.card);

    if !scope.is_author() {
        let entity = store.entity(&phase.entity, scope)?;
        let display = scoped_entity_display_name(store, scope, &phase.entity, entity.as_ref())?;
        let known_aliases: std::collections::HashSet<String> = store
            .aliases(scope, Some(&phase.entity))?
            .into_iter()
            .map(|a| a.name)
            .collect();
        let mut hidden_names: Vec<String> = Vec::new();
        if let Some(ent) = &entity {
            if !ent.canonical.is_empty()
                && ent.canonical != display
                && !known_aliases.contains(&ent.canonical)
            {
                hidden_names.push(ent.canonical.clone());
            }
        }
        for al in store.aliases(&Scope::Author, Some(&phase.entity))? {
            if !al.name.is_empty()
                && al.name != display
                && !known_aliases.contains(&al.name)
                && !hidden_names.contains(&al.name)
            {
                hidden_names.push(al.name);
            }
        }
        hidden_names.sort_by_key(|n| std::cmp::Reverse(n.len()));

        if !hidden_names.is_empty() {
            card.data = gate_card_map(&card.data, &hidden_names, &display);
            card.extra = gate_card_map(&card.extra, &hidden_names, &display);
        }
        card.data.insert("name".to_string(), json!(display));
        card.data.remove("system_prompt");
        card.data.remove("post_history_instructions");
        card.data.remove("character_book");
    }

    let json_val = card.to_json_value(version);
    Ok((card, json_val))
}

/// Export a character's voice phase as pretty-printed V2/V3 JSON bytes.
pub fn export_card_json_bytes(
    store: &Store,
    scope: &Scope,
    phase_id: &PhaseId,
    version: CardVersion,
) -> Result<Vec<u8>> {
    let (_card, val) = export_phase_card(store, scope, phase_id, version)?;
    serde_json::to_vec_pretty(&val).context("serializing character card JSON")
}

/// Export a character's voice phase as a PNG image with a `chara` (V2) or
/// `ccv3` (V3) `tEXt` chunk. If `base_png` is `Some`, its image pixels and
/// non-card chunks are preserved verbatim (stripping any pre-existing `chara`
/// and `ccv3` card chunks so a stale V3 chunk can never shadow a V2 export);
/// otherwise a valid minimal 1×1 RGBA PNG is generated deterministically.
pub fn export_card_png_bytes(
    store: &Store,
    scope: &Scope,
    phase_id: &PhaseId,
    version: CardVersion,
    base_png: Option<&[u8]>,
) -> Result<Vec<u8>> {
    let (card, val) = export_phase_card(store, scope, phase_id, version)?;
    let keyword = match version {
        CardVersion::V2 => "chara",
        CardVersion::V3 => "ccv3",
        CardVersion::Auto => {
            if card.is_v3() {
                "ccv3"
            } else {
                "chara"
            }
        }
    };
    let json_bytes = serde_json::to_vec(&val).context("serializing character card JSON")?;
    embed_card_in_png_inner(base_png, keyword, &json_bytes, true)
}

/// Embed raw JSON bytes into a PNG `tEXt` chunk (`chara` or `ccv3`).
/// Replaces any existing chunk with the same keyword while leaving other
/// keywords intact (allowing callers to construct dual-chunk PNGs if needed).
pub fn embed_card_in_png(
    base_png: Option<&[u8]>,
    keyword: &str,
    json_bytes: &[u8],
) -> Result<Vec<u8>> {
    embed_card_in_png_inner(base_png, keyword, json_bytes, false)
}

fn embed_card_in_png_inner(
    base_png: Option<&[u8]>,
    keyword: &str,
    json_bytes: &[u8],
    strip_all_card_chunks: bool,
) -> Result<Vec<u8>> {
    if keyword.is_empty() || keyword.len() > 79 || !keyword.is_ascii() {
        bail!("invalid PNG tEXt keyword `{keyword}`");
    }
    let encoded = base64_encode(json_bytes);
    let mut text_payload = Vec::with_capacity(keyword.len() + 1 + encoded.len());
    text_payload.extend_from_slice(keyword.as_bytes());
    text_payload.push(0);
    text_payload.extend_from_slice(encoded.as_bytes());

    let chunks = match base_png {
        Some(bytes) => parse_png_chunks(bytes)?,
        None => minimal_png_chunks(),
    };

    let mut out = Vec::with_capacity(text_payload.len() + 128);
    out.extend_from_slice(&PNG_SIG);
    let mut inserted = false;
    for chunk in chunks {
        if (chunk.kind == *b"tEXt" || chunk.kind == *b"iTXt")
            && chunk_text_keyword(&chunk.data).is_some_and(|k| {
                k.eq_ignore_ascii_case(keyword)
                    || (strip_all_card_chunks
                        && (k.eq_ignore_ascii_case("chara") || k.eq_ignore_ascii_case("ccv3")))
            })
        {
            continue;
        }
        if chunk.kind == *b"IEND" && !inserted {
            write_png_chunk(&mut out, *b"tEXt", &text_payload)?;
            inserted = true;
        }
        write_png_chunk(&mut out, chunk.kind, &chunk.data)?;
    }
    if !inserted {
        bail!("base PNG is missing an IEND chunk");
    }
    Ok(out)
}

// -------------------------------------------------------------- Lorebook ---

/// Parse a SillyTavern / Agnai / Character Card `character_book` lorebook
/// from JSON bytes. Returns `(optional_book_name, entries)`.
pub fn parse_lorebook_json(bytes: &[u8]) -> Result<(Option<String>, Vec<LorebookEntry>)> {
    let val: Value = serde_json::from_slice(bytes).context("parsing lorebook JSON")?;
    parse_lorebook_value(&val)
}

/// Parse a lorebook from a JSON `Value`. Supports:
/// - `{ "name": "...", "entries": [ ... ] }` (V2/V3 `character_book`, Agnai)
/// - `{ "entries": { "0": { ... }, "1": { ... } } }` (SillyTavern World Info, Byron export)
/// - `{ "data": { "character_book": { ... } } }` (full character card passed directly)
/// - `[ { ... }, ... ]` (bare array of entries)
pub fn parse_lorebook_value(value: &Value) -> Result<(Option<String>, Vec<LorebookEntry>)> {
    // Allow passing a full SillyTavern V2/V3 card directly to lorebook import.
    if let Some(book) = value
        .get("data")
        .and_then(|d| d.get("character_book"))
        .filter(|b| b.is_object())
    {
        return parse_lorebook_value(book);
    }

    let book_name = value
        .get("name")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string);

    let raw_entries: Vec<(String, &Value)> = match value {
        Value::Array(arr) => arr
            .iter()
            .enumerate()
            .map(|(i, v)| (i.to_string(), v))
            .collect(),
        Value::Object(obj) => match obj.get("entries") {
            Some(Value::Array(arr)) => arr
                .iter()
                .enumerate()
                .map(|(i, v)| (i.to_string(), v))
                .collect(),
            Some(Value::Object(map)) => {
                let mut pairs: Vec<(String, &Value)> =
                    map.iter().map(|(k, v)| (k.clone(), v)).collect();
                // Stable ordering: numeric keys first in numeric order, then lexicographic.
                pairs.sort_by(
                    |(ka, _), (kb, _)| match (ka.parse::<u64>(), kb.parse::<u64>()) {
                        (Ok(na), Ok(nb)) => na.cmp(&nb),
                        (Ok(_), Err(_)) => std::cmp::Ordering::Less,
                        (Err(_), Ok(_)) => std::cmp::Ordering::Greater,
                        (Err(_), Err(_)) => ka.cmp(kb),
                    },
                );
                pairs
            }
            Some(_) => bail!("lorebook `entries` must be an array or an object"),
            None => bail!("lorebook JSON has no `entries` field"),
        },
        _ => bail!("lorebook JSON must be an object or array"),
    };

    let mut out = Vec::with_capacity(raw_entries.len());
    for (fallback_uid, entry_val) in raw_entries {
        let Some(obj) = entry_val.as_object() else {
            bail!("lorebook entry `{fallback_uid}` must be a JSON object");
        };
        let uid = obj
            .get("uid")
            .or_else(|| obj.get("id"))
            .map(|v| match v {
                Value::String(s) => s.clone(),
                Value::Number(n) => n.to_string(),
                _ => fallback_uid.clone(),
            })
            .unwrap_or(fallback_uid);

        let keys = string_list(obj.get("keys").or_else(|| obj.get("key")));
        let secondary_keys = string_list(
            obj.get("secondary_keys")
                .or_else(|| obj.get("keysecondary")),
        );
        let name = obj
            .get("name")
            .and_then(Value::as_str)
            .filter(|s| !s.trim().is_empty())
            .or_else(|| {
                obj.get("comment")
                    .and_then(Value::as_str)
                    .filter(|s| !s.trim().is_empty())
            })
            .map(|s| s.trim().to_string())
            .unwrap_or_default();
        let content = obj
            .get("content")
            .or_else(|| obj.get("entry"))
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();
        let enabled = if let Some(b) = obj.get("enabled").and_then(Value::as_bool) {
            b
        } else if let Some(d) = obj.get("disable").and_then(Value::as_bool) {
            !d
        } else {
            true
        };
        let constant = obj
            .get("constant")
            .and_then(Value::as_bool)
            .unwrap_or(false);
        let insertion_order = obj
            .get("insertion_order")
            .or_else(|| obj.get("order"))
            .and_then(Value::as_i64);

        out.push(LorebookEntry {
            uid,
            name,
            keys,
            secondary_keys,
            content,
            enabled,
            constant,
            insertion_order,
            raw: entry_val.clone(),
        });
    }

    Ok((book_name, out))
}

/// Import a standalone SillyTavern / Agnai lorebook (or a character card's
/// embedded `character_book`) from `path` into `store` atomically.
///
/// Every entry becomes a **`Confidence::Proposed`** fact at `opts.at`
/// (default `1.1.1`) with `Provenance::Imported { source }` and keyword
/// triggers preserved in `note`. Never auto-asserted.
pub fn import_lorebook_file(
    store: &Store,
    path: &Path,
    opts: &LorebookImportOptions,
) -> Result<LorebookImportReport> {
    let bytes = read_bounded_file(path)?;
    // Also accept a PNG character card whose embedded JSON contains `character_book`.
    let (book_name, entries) = if bytes.starts_with(&PNG_SIG) {
        let card = parse_card_png(&bytes)?;
        let book = card
            .data
            .get("character_book")
            .ok_or_else(|| anyhow::anyhow!("PNG character card has no `character_book`"))?;
        parse_lorebook_value(book)?
    } else {
        parse_lorebook_json(&bytes)?
    };
    let file_stem = path
        .file_stem()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_else(|| "lorebook".to_string());
    let file_name = path
        .file_name()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_else(|| file_stem.clone());

    let mut resolved_opts = opts.clone();
    if resolved_opts.source.is_none() {
        resolved_opts.source = Some(file_name);
    }
    import_lorebook_entries(
        store,
        book_name.as_deref().unwrap_or(&file_stem),
        &entries,
        &resolved_opts,
    )
}

/// Import parsed [`LorebookEntry`] items into `store` as `Confidence::Proposed`
/// facts at `opts.at` (default `1.1.1`) with `Provenance::Imported`.
pub fn import_lorebook_entries(
    store: &Store,
    book_title: &str,
    entries: &[LorebookEntry],
    opts: &LorebookImportOptions,
) -> Result<LorebookImportReport> {
    let at = opts.at.unwrap_or_else(|| Position::new(1, 1, 1));
    let source = opts
        .source
        .clone()
        .unwrap_or_else(|| format!("lorebook:{book_title}"));
    let subject_default_name = if book_title.trim().is_empty() {
        "Imported Lorebook".to_string()
    } else {
        book_title.trim().to_string()
    };

    let book_fingerprint = canonical_json_fingerprint(&json!({
        "title": subject_default_name,
        "entries": entries.iter().map(|e| (&e.uid, &e.name, &e.keys, &e.content)).collect::<Vec<_>>(),
    }));
    let identity_key = opts
        .request_key
        .as_deref()
        .unwrap_or(book_fingerprint.as_str());

    let report = store
        .atomic(|s| {
            let (subject_id, subject_name, subject_created) = match &opts.subject {
                Some(id) => {
                    let ent = s
                        .entity(id, &Scope::Author)?
                        .ok_or_else(|| byron_core::Error::NotFound(format!("entity {id}")))?;
                    (ent.id, ent.canonical, false)
                }
                None => {
                    let id = derived_entity_id(&format!("lorebook\u{1f}{identity_key}"));
                    let existing = s.entity(&id, &Scope::Author)?;
                    let created = existing.is_none();
                    let notes = existing
                        .map(|e| e.notes)
                        .unwrap_or_else(|| format!("Imported lorebook container from {source}"));
                    s.upsert_entity(&Entity {
                        id: id.clone(),
                        kind: EntityKind::Concept,
                        canonical: subject_default_name.clone(),
                        notes,
                    })?;
                    (id, subject_default_name.clone(), created)
                }
            };

            let mut fact_ids = Vec::new();
            for (idx, entry) in entries.iter().enumerate() {
                if entry.content.trim().is_empty() && entry.keys.is_empty() {
                    continue;
                }
                let fact =
                    lorebook_entry_to_fact(&subject_id, entry, idx, &source, at, identity_key);
                // Insert-if-absent: never revert or overwrite an author's reviewed/asserted fact.
                if s.fact(&fact.id, &Scope::Author)?.is_none() {
                    fact_ids.push(fact.id.as_str().to_string());
                    s.insert_fact(&fact)?;
                }
            }

            Ok(LorebookImportReport {
                subject_id: subject_id.as_str().to_string(),
                subject_name,
                subject_created,
                source: source.clone(),
                facts_imported: fact_ids.len(),
                fact_ids,
            })
        })
        .map_err(|e| anyhow::anyhow!("lorebook import failed: {e}"))?;

    Ok(report)
}

fn lorebook_entry_to_fact(
    subject: &EntityId,
    entry: &LorebookEntry,
    idx: usize,
    source: &str,
    at: Position,
    identity_key: &str,
) -> Fact {
    let predicate = if !entry.name.is_empty() {
        entry.name.clone()
    } else if let Some(first_key) = entry.keys.first() {
        format!("lorebook:{first_key}")
    } else {
        format!("lorebook_entry_{idx}")
    };

    let mut note_lines = Vec::new();
    if !entry.keys.is_empty() {
        note_lines.push(format!("keys: {}", entry.keys.join(", ")));
    }
    if !entry.secondary_keys.is_empty() {
        note_lines.push(format!(
            "secondary_keys: {}",
            entry.secondary_keys.join(", ")
        ));
    }
    if !entry.enabled {
        note_lines.push("enabled: false".to_string());
    }
    if entry.constant {
        note_lines.push("constant: true".to_string());
    }
    if let Some(order) = entry.insertion_order {
        note_lines.push(format!("insertion_order: {order}"));
    }
    note_lines.push(format!("uid: {}", entry.uid));

    let id_seed = format!(
        "lorebook_fact\u{1f}{identity_key}\u{1f}{}\u{1f}{}\u{1f}{predicate}\u{1f}{idx}",
        subject.as_str(),
        entry.uid,
    );

    Fact {
        id: derived_fact_id(&id_seed),
        subject: subject.clone(),
        predicate,
        object: FactObject::Literal(entry.content.clone()),
        true_from: at,
        true_until: None,
        revealed_at: at,
        known_by: Vec::new(),
        provenance: Provenance::Imported {
            source: source.to_string(),
        },
        // CRITICAL INVARIANT (#74): imported lorebook entries are NEVER auto-asserted.
        confidence: Confidence::Proposed,
        note: note_lines.join("\n"),
        when: None,
    }
}

// ------------------------------------------------------------- Scope helpers

fn scoped_entity_display_name(
    store: &Store,
    scope: &Scope,
    entity_id: &EntityId,
    entity: Option<&Entity>,
) -> Result<String> {
    if scope.is_author() {
        return Ok(entity
            .map(|e| e.canonical.clone())
            .unwrap_or_else(|| entity_id.as_str().to_string()));
    }
    if let Some(alias) = store.alias_at(entity_id, scope)? {
        return Ok(alias.name);
    }
    if let Some(generic) = store.generic_for(entity_id)? {
        return Ok(generic);
    }
    let kind = entity
        .map(|e| byron_core::scope::kind_str(e.kind))
        .unwrap_or("entity");
    Ok(format!("[unrevealed {kind}]"))
}

fn gate_card_map(
    card: &Map<String, Value>,
    hidden_names: &[String],
    display: &str,
) -> Map<String, Value> {
    fn redact_str(s: &str, hidden: &[String], display: &str) -> String {
        let mut out = s.to_string();
        for name in hidden {
            if !name.is_empty() && out.contains(name.as_str()) {
                out = out.replace(name.as_str(), display);
            }
        }
        out
    }
    fn walk(v: &Value, hidden: &[String], display: &str) -> Value {
        match v {
            Value::String(s) => Value::String(redact_str(s, hidden, display)),
            Value::Array(a) => Value::Array(a.iter().map(|x| walk(x, hidden, display)).collect()),
            Value::Object(o) => Value::Object(
                o.iter()
                    .map(|(k, x)| (k.clone(), walk(x, hidden, display)))
                    .collect(),
            ),
            other => other.clone(),
        }
    }
    match walk(&Value::Object(card.clone()), hidden_names, display) {
        Value::Object(m) => m,
        _ => unreachable!(),
    }
}

fn canonical_json_fingerprint(val: &Value) -> String {
    let serialized = serde_json::to_string(val).unwrap_or_default();
    let h = chunker::chunk_id_for(
        &SceneId::from_string("byron_formats_fingerprint"),
        0,
        &serialized,
    );
    h.as_str().to_string()
}

// ------------------------------------------------------------- PNG codec ---

struct PngChunk {
    kind: [u8; 4],
    data: Vec<u8>,
}

fn parse_png_chunks(bytes: &[u8]) -> Result<Vec<PngChunk>> {
    if bytes.len() < PNG_SIG.len() || bytes[..8] != PNG_SIG {
        bail!("file is not a valid PNG (bad signature)");
    }
    let mut pos = 8usize;
    let mut chunks = Vec::new();
    while pos < bytes.len() {
        if pos + 12 > bytes.len() {
            bail!("truncated PNG chunk header at byte {pos}");
        }
        let len = u32::from_be_bytes([bytes[pos], bytes[pos + 1], bytes[pos + 2], bytes[pos + 3]])
            as usize;
        let kind = [
            bytes[pos + 4],
            bytes[pos + 5],
            bytes[pos + 6],
            bytes[pos + 7],
        ];
        let data_start = pos + 8;
        let data_end = data_start
            .checked_add(len)
            .ok_or_else(|| anyhow::anyhow!("PNG chunk length overflow"))?;
        let crc_end = data_end
            .checked_add(4)
            .ok_or_else(|| anyhow::anyhow!("PNG chunk CRC overflow"))?;
        if crc_end > bytes.len() {
            bail!("truncated PNG chunk body at byte {pos}");
        }
        let expected_crc = u32::from_be_bytes([
            bytes[data_end],
            bytes[data_end + 1],
            bytes[data_end + 2],
            bytes[data_end + 3],
        ]);
        let actual_crc = crc32(&bytes[pos + 4..data_end]);
        if actual_crc != expected_crc {
            bail!(
                "PNG chunk {:?} CRC mismatch (expected {expected_crc:#010x}, got {actual_crc:#010x})",
                String::from_utf8_lossy(&kind)
            );
        }
        chunks.push(PngChunk {
            kind,
            data: bytes[data_start..data_end].to_vec(),
        });
        pos = crc_end;
        if kind == *b"IEND" {
            break;
        }
    }
    if chunks.last().is_none_or(|c| c.kind != *b"IEND") {
        bail!("PNG stream ended without an IEND chunk");
    }
    Ok(chunks)
}

fn write_png_chunk(out: &mut Vec<u8>, kind: [u8; 4], data: &[u8]) -> Result<()> {
    let len =
        u32::try_from(data.len()).map_err(|_| anyhow::anyhow!("PNG chunk exceeds 4 GiB limit"))?;
    out.extend_from_slice(&len.to_be_bytes());
    let crc_start = out.len();
    out.extend_from_slice(&kind);
    out.extend_from_slice(data);
    let crc = crc32(&out[crc_start..]);
    out.extend_from_slice(&crc.to_be_bytes());
    Ok(())
}

fn chunk_text_keyword(data: &[u8]) -> Option<&str> {
    let nul = data.iter().position(|&b| b == 0)?;
    std::str::from_utf8(&data[..nul]).ok()
}

fn extract_png_card_chunk(bytes: &[u8]) -> Result<(String, String)> {
    let chunks = parse_png_chunks(bytes)?;
    let mut v2_found: Option<(String, String)> = None;
    let mut v3_found: Option<(String, String)> = None;

    for chunk in chunks {
        if chunk.kind == *b"tEXt" {
            if let Some(nul) = chunk.data.iter().position(|&b| b == 0) {
                let keyword = String::from_utf8_lossy(&chunk.data[..nul]).into_owned();
                let payload = String::from_utf8_lossy(&chunk.data[nul + 1..]).into_owned();
                if keyword.eq_ignore_ascii_case("ccv3") {
                    v3_found = Some((keyword, payload));
                } else if keyword.eq_ignore_ascii_case("chara") {
                    v2_found = Some((keyword, payload));
                }
            }
        } else if chunk.kind == *b"iTXt" {
            // iTXt: keyword \0 comp_flag (1) comp_method (1) lang \0 translated \0 text
            if let Some(nul1) = chunk.data.iter().position(|&b| b == 0) {
                let keyword = String::from_utf8_lossy(&chunk.data[..nul1]).into_owned();
                if chunk.data.len() > nul1 + 2 && chunk.data[nul1 + 1] == 0 {
                    let rest = &chunk.data[nul1 + 3..];
                    if let Some(nul2) = rest.iter().position(|&b| b == 0) {
                        let rest2 = &rest[nul2 + 1..];
                        if let Some(nul3) = rest2.iter().position(|&b| b == 0) {
                            let payload = String::from_utf8_lossy(&rest2[nul3 + 1..]).into_owned();
                            if keyword.eq_ignore_ascii_case("ccv3") {
                                v3_found = Some((keyword, payload));
                            } else if keyword.eq_ignore_ascii_case("chara") {
                                v2_found = Some((keyword, payload));
                            }
                        }
                    }
                }
            }
        }
    }

    v3_found
        .or(v2_found)
        .ok_or_else(|| anyhow::anyhow!("PNG contains no `ccv3` or `chara` character card chunk"))
}

/// Deterministic minimal valid 1×1 transparent RGBA PNG (IHDR + IDAT + IEND).
fn minimal_png_chunks() -> Vec<PngChunk> {
    // IHDR: width=1, height=1, bit_depth=8, color_type=6 (RGBA), compression=0, filter=0, interlace=0
    let ihdr = vec![0, 0, 0, 1, 0, 0, 0, 1, 8, 6, 0, 0, 0];
    // Raw scanline: filter byte 0 + 4 RGBA bytes (0, 0, 0, 0)
    let raw = [0u8, 0, 0, 0, 0];
    // Uncompressed zlib stream: CMF=0x78, FLG=0x01, final stored block (0x01, len=5, nlen=!5), data, adler32
    let mut idat = Vec::with_capacity(2 + 5 + raw.len() + 4);
    idat.extend_from_slice(&[0x78, 0x01]);
    idat.push(0x01); // BFINAL=1, BTYPE=00 (stored)
    let len = raw.len() as u16;
    idat.extend_from_slice(&len.to_le_bytes());
    idat.extend_from_slice(&(!len).to_le_bytes());
    idat.extend_from_slice(&raw);
    idat.extend_from_slice(&adler32(&raw).to_be_bytes());

    vec![
        PngChunk {
            kind: *b"IHDR",
            data: ihdr,
        },
        PngChunk {
            kind: *b"IDAT",
            data: idat,
        },
        PngChunk {
            kind: *b"IEND",
            data: Vec::new(),
        },
    ]
}

fn adler32(data: &[u8]) -> u32 {
    const MOD: u32 = 65521;
    let mut a: u32 = 1;
    let mut b: u32 = 0;
    for &byte in data {
        a = (a + byte as u32) % MOD;
        b = (b + a) % MOD;
    }
    (b << 16) | a
}

// ------------------------------------------------------------- Base64 ------

const B64_ALPHA: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";

fn base64_encode(input: &[u8]) -> String {
    let mut out = String::with_capacity(input.len().div_ceil(3) * 4);
    for chunk in input.chunks(3) {
        let b0 = chunk[0] as u32;
        let b1 = if chunk.len() > 1 { chunk[1] as u32 } else { 0 };
        let b2 = if chunk.len() > 2 { chunk[2] as u32 } else { 0 };
        let triple = (b0 << 16) | (b1 << 8) | b2;
        out.push(B64_ALPHA[((triple >> 18) & 0x3f) as usize] as char);
        out.push(B64_ALPHA[((triple >> 12) & 0x3f) as usize] as char);
        if chunk.len() > 1 {
            out.push(B64_ALPHA[((triple >> 6) & 0x3f) as usize] as char);
        } else {
            out.push('=');
        }
        if chunk.len() > 2 {
            out.push(B64_ALPHA[(triple & 0x3f) as usize] as char);
        } else {
            out.push('=');
        }
    }
    out
}

fn base64_decode(input: &str) -> Result<Vec<u8>> {
    let mut vals: Vec<u8> = Vec::with_capacity(input.len());
    let mut pad = 0usize;
    for b in input.bytes() {
        if b.is_ascii_whitespace() {
            continue;
        }
        if b == b'=' {
            pad += 1;
            continue;
        }
        if pad > 0 {
            bail!("unexpected base64 character after padding");
        }
        let v = match b {
            b'A'..=b'Z' => b - b'A',
            b'a'..=b'z' => b - b'a' + 26,
            b'0'..=b'9' => b - b'0' + 52,
            b'+' | b'-' => 62,
            b'/' | b'_' => 63,
            other => bail!("invalid base64 byte {other:#04x}"),
        };
        vals.push(v);
    }
    let rem = vals.len() % 4;
    if rem == 1 {
        bail!("invalid base64 length");
    }
    let mut out = Vec::with_capacity((vals.len() * 3) / 4);
    let mut i = 0;
    while i + 4 <= vals.len() {
        let n = ((vals[i] as u32) << 18)
            | ((vals[i + 1] as u32) << 12)
            | ((vals[i + 2] as u32) << 6)
            | (vals[i + 3] as u32);
        out.push((n >> 16) as u8);
        out.push((n >> 8) as u8);
        out.push(n as u8);
        i += 4;
    }
    if rem == 2 {
        let n = ((vals[i] as u32) << 18) | ((vals[i + 1] as u32) << 12);
        out.push((n >> 16) as u8);
    } else if rem == 3 {
        let n =
            ((vals[i] as u32) << 18) | ((vals[i + 1] as u32) << 12) | ((vals[i + 2] as u32) << 6);
        out.push((n >> 16) as u8);
        out.push((n >> 8) as u8);
    }
    Ok(out)
}

// ------------------------------------------------------------- Helpers -----

fn string_list(val: Option<&Value>) -> Vec<String> {
    match val {
        Some(Value::Array(arr)) => arr
            .iter()
            .filter_map(|v| v.as_str().map(|s| s.trim().to_string()))
            .filter(|s| !s.is_empty())
            .collect(),
        Some(Value::String(s)) => s
            .split(',')
            .map(|p| p.trim().to_string())
            .filter(|s| !s.is_empty())
            .collect(),
        _ => Vec::new(),
    }
}

pub(crate) fn read_bounded_file(path: &Path) -> Result<Vec<u8>> {
    let meta = fs::symlink_metadata(path).with_context(|| format!("stat {}", path.display()))?;
    if !meta.is_file() {
        bail!("{} is not a regular file", path.display());
    }
    if meta.len() > MAX_FILE_BYTES {
        bail!(
            "{} exceeds the interchange size limit ({} bytes)",
            path.display(),
            MAX_FILE_BYTES
        );
    }
    fs::read(path).with_context(|| format!("reading {}", path.display()))
}

fn derived_entity_id(key: &str) -> EntityId {
    let h = chunker::chunk_id_for(&SceneId::from_string("byron_formats_entity"), 0, key);
    EntityId::from_string(format!("ent_{}", h.as_str().trim_start_matches("ch_")))
}

fn derived_phase_id(key: &str) -> PhaseId {
    let h = chunker::chunk_id_for(&SceneId::from_string("byron_formats_phase"), 0, key);
    PhaseId::from_string(format!("phase_{}", h.as_str().trim_start_matches("ch_")))
}

fn derived_fact_id(key: &str) -> FactId {
    let h = chunker::chunk_id_for(&SceneId::from_string("byron_formats_fact"), 0, key);
    FactId::from_string(format!("fact_{}", h.as_str().trim_start_matches("ch_")))
}
