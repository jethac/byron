//! Store-free, read-only view of a scoped kit folder (TDD §2.1, §5).
//!
//! A translator-side tool (Housecat) opens a kit with [`read_kit`] and gets
//! typed rows plus every scene's deterministic chunks — ids, positions and
//! bodies exactly as the author side stores them — without a canon store,
//! scope logic or any write path. Nothing in this module creates, modifies
//! or deletes a file.
//!
//! [`affected_chunks`] is the second half of a kit diff (TDD §5.1): it maps
//! the structural diff of two kits to the chunks a translator must revisit.

use anyhow::{bail, Context, Result};
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::path::{Path, PathBuf};

use byron_core::chunker;
use byron_core::ids::SceneId;
use byron_core::model::{Entity, FactObject};
use byron_core::{Position, Scope};

use crate::diff::{diff_kits, KitDiffEntry};
use crate::import::{
    parse_prose_path, parse_scene_markdown, read_bytes, read_jsonl, read_text, walk_folder,
};
use crate::manifest::{read_canon_manifest, CanonManifest};
use crate::wire::{is_safe_id, WireAlias, WireFact, WireMarker, WirePhase, WireScene};

/// One deterministic chunk of a kit scene.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct KitChunk {
    /// The author-side chunk id (`ch_<16 hex>`): the id markers reference
    /// and the id a translator-return `chunk` target carries.
    pub id: String,
    /// `b.c.s.p` with `p` = 1-based chunk index within the scene.
    pub position: Position,
    /// The chunk body, verbatim.
    pub text: String,
}

/// One prose file of a kit.
#[derive(Debug, Clone)]
pub struct KitScene {
    /// The file's JSON front matter.
    pub meta: WireScene,
    /// Scene position (`b.c.s`, no paragraph).
    pub position: Position,
    /// Path relative to the kit root, `/`-separated.
    pub rel_path: String,
    /// The scene text as exported (already clipped to the kit's scope).
    pub text: String,
    pub chunks: Vec<KitChunk>,
}

/// One voice phase with its SillyTavern V2 card.
#[derive(Debug, Clone)]
pub struct KitPhase {
    /// Row of `style/voice/<entity>/phases.yaml`. `[from, until)`:
    /// `until` is exclusive, `None` is open-ended.
    pub phase: WirePhase,
    /// The whole `style/voice/<entity>/<phase>.json` document — the
    /// `chara_card_v2` envelope with unknown keys preserved.
    pub card: serde_json::Value,
    /// The card file's exact text, for consumers that store it verbatim.
    pub raw: String,
}

/// A scoped kit, read into memory.
#[derive(Debug, Clone)]
pub struct Kit {
    pub root: PathBuf,
    pub manifest: CanonManifest,
    /// The scope the kit was exported under (never `Author`).
    pub scope: Scope,
    /// `kit.json` `generator`, e.g. `byron-formats 0.1.0`.
    pub generator: String,
    /// Sorted by id. `canonical` is already gated to the kit's scope.
    pub entities: Vec<Entity>,
    pub aliases: Vec<WireAlias>,
    pub facts: Vec<WireFact>,
    pub markers: Vec<WireMarker>,
    /// Sorted by `(entity, from, id)`.
    pub phases: Vec<KitPhase>,
    /// Sorted by position.
    pub scenes: Vec<KitScene>,
}

impl Kit {
    /// Every chunk in reading order.
    pub fn chunks(&self) -> impl Iterator<Item = &KitChunk> {
        self.scenes.iter().flat_map(|s| s.chunks.iter())
    }

    /// The fact row with this id, if the kit carries it.
    pub fn fact(&self, id: &str) -> Option<&WireFact> {
        self.facts.iter().find(|f| f.id == id)
    }

    /// Source-language surface forms of an entity visible in this kit: its
    /// alias names plus the (scope-gated) exported canonical name. Sorted,
    /// de-duplicated, empty strings dropped — the same term set
    /// `glossary.tbx` lists for the entity.
    pub fn surface_forms(&self, entity: &str) -> Vec<String> {
        let mut forms: BTreeSet<String> = self
            .aliases
            .iter()
            .filter(|a| a.entity == entity)
            .map(|a| a.name.clone())
            .collect();
        if let Some(e) = self.entities.iter().find(|e| e.id.as_str() == entity) {
            forms.insert(e.canonical.clone());
        }
        forms.remove("");
        forms.into_iter().collect()
    }
}

fn typed_rows<T: serde::de::DeserializeOwned>(
    rows: Option<Vec<serde_json::Value>>,
    file: &str,
) -> Result<Vec<T>> {
    rows.unwrap_or_default()
        .into_iter()
        .enumerate()
        .map(|(i, v)| serde_json::from_value(v).with_context(|| format!("{file} row {}", i + 1)))
        .collect()
}

/// Read a kit folder. Read-only: no file is created, changed or removed.
///
/// Refused: a folder without `kit.json` (an Author archive or a bare export
/// is not a kit), a folder carrying the private `notebook/` or `review/`
/// lanes, an `Author` scope, a `kit.json` scope that disagrees with
/// `byron.json`, symlinks, special or oversized files, unknown entries, and
/// any row or prose file that does not parse.
pub fn read_kit(path: &Path) -> Result<Kit> {
    let manifest = read_canon_manifest(path)?;
    if !path.join("kit.json").is_file() {
        bail!(
            "{} has no kit.json: not a kit (an Author archive is never opened as one)",
            path.display()
        );
    }

    let mut scope: Option<Scope> = None;
    let mut generator = String::new();
    let mut jsonl: HashMap<&'static str, Vec<serde_json::Value>> = HashMap::new();
    let mut scenes: Vec<KitScene> = Vec::new();
    let mut phase_rows: BTreeMap<String, Vec<WirePhase>> = BTreeMap::new();
    let mut cards: HashMap<(String, String), (serde_json::Value, String)> = HashMap::new();

    walk_folder(path, &mut |rel, full| {
        let comps: Vec<&str> = rel.split('/').collect();
        match comps.as_slice() {
            ["byron.json"] => Ok(()),
            ["kit.json"] => {
                let value: serde_json::Value =
                    serde_json::from_slice(&read_bytes(full, rel)?).context("invalid kit.json")?;
                let s = value.get("scope").context("kit.json is missing scope")?;
                scope = Some(serde_json::from_value(s.clone()).context("invalid kit.json scope")?);
                generator = value
                    .get("generator")
                    .and_then(|g| g.as_str())
                    .unwrap_or_default()
                    .to_string();
                Ok(())
            }
            // Derived artifacts are plain files a consumer reads directly.
            ["glossary.tbx"] | ["register.yaml"] | ["lorebook.json"] => Ok(()),
            ["notebook", ..] | ["review", ..] => bail!(
                "{rel}: a kit never carries the private notebook or review lanes; refusing to open"
            ),
            ["entities.jsonl"] => {
                jsonl.insert("entities", read_jsonl(full).context("entities.jsonl")?);
                Ok(())
            }
            ["aliases.jsonl"] => {
                jsonl.insert("aliases", read_jsonl(full).context("aliases.jsonl")?);
                Ok(())
            }
            ["facts.jsonl"] => {
                jsonl.insert("facts", read_jsonl(full).context("facts.jsonl")?);
                Ok(())
            }
            ["markers.jsonl"] => {
                jsonl.insert("markers", read_jsonl(full).context("markers.jsonl")?);
                Ok(())
            }
            // Scoped threads and plan nodes are part of the folder but not
            // of the translator-facing view; they must still be regular
            // JSONL files.
            ["threads.jsonl"] | ["plans", "tree.jsonl"] => {
                read_jsonl(full).with_context(|| rel.to_string())?;
                Ok(())
            }
            ["prose", book, ch, scene] => {
                let nums = parse_prose_path(book, ch, scene)
                    .with_context(|| format!("prose path {rel}"))?;
                let content = read_text(full, rel)?;
                let (meta, text) =
                    parse_scene_markdown(&content).with_context(|| format!("prose file {rel}"))?;
                let position = Position::parse(&meta.position)
                    .with_context(|| format!("prose file {rel}: bad position"))?;
                if position.book != nums.0
                    || position.chapter != nums.1
                    || position.scene != nums.2
                    || position.para.is_some()
                {
                    bail!(
                        "prose file {rel}: front-matter position {} does not match path",
                        meta.position
                    );
                }
                let scene_id = SceneId::from_string(meta.scene_id.clone());
                let chunks = chunker::chunk_scene_text(&scene_id, position, &text)
                    .into_iter()
                    .map(|(id, position, text)| KitChunk {
                        id: id.as_str().to_string(),
                        position,
                        text,
                    })
                    .collect();
                scenes.push(KitScene {
                    meta,
                    position,
                    rel_path: rel.to_string(),
                    text,
                    chunks,
                });
                Ok(())
            }
            ["style", "voice", eid, file] => {
                if !is_safe_id(eid) {
                    bail!("style/voice/{eid}: unsafe id in path");
                }
                if *file == "phases.yaml" {
                    let rows: Vec<WirePhase> = serde_yaml::from_str(&read_text(full, rel)?)
                        .with_context(|| format!("{rel}: invalid phases yaml"))?;
                    phase_rows.insert(eid.to_string(), rows);
                } else if let Some(pid) = file.strip_suffix(".json") {
                    if !is_safe_id(pid) {
                        bail!("{rel}: unsafe phase id");
                    }
                    let raw = read_text(full, rel)?;
                    let card: serde_json::Value = serde_json::from_str(&raw)
                        .with_context(|| format!("{rel}: invalid card json"))?;
                    if !card.is_object() {
                        bail!("{rel}: card must be a JSON object");
                    }
                    cards.insert((eid.to_string(), pid.to_string()), (card, raw));
                } else {
                    bail!("unexpected file in kit: {rel}");
                }
                Ok(())
            }
            _ => bail!("unexpected entry in kit: {rel}"),
        }
    })?;

    let scope = scope.context("kit.json is missing scope")?;
    if scope.is_author() {
        bail!("kit.json declares Author scope: not a kit");
    }
    if let Some(value) = manifest.extensions.get("export_scope") {
        let manifest_scope: Scope =
            serde_json::from_value(value.clone()).context("invalid export_scope in byron.json")?;
        if manifest_scope != scope {
            bail!("kit.json scope conflicts with byron.json export_scope; refusing to open");
        }
    }

    let mut entities: Vec<Entity> = typed_rows(jsonl.remove("entities"), "entities.jsonl")?;
    entities.sort_by(|a, b| a.id.as_str().cmp(b.id.as_str()));
    let aliases: Vec<WireAlias> = typed_rows(jsonl.remove("aliases"), "aliases.jsonl")?;
    let facts: Vec<WireFact> = typed_rows(jsonl.remove("facts"), "facts.jsonl")?;
    let markers: Vec<WireMarker> = typed_rows(jsonl.remove("markers"), "markers.jsonl")?;

    // Positions must parse: consumers order and bound by them.
    for a in &aliases {
        a.to_model()?;
    }
    for f in &facts {
        f.to_model()?;
    }

    let mut phases = Vec::new();
    for (eid, rows) in phase_rows {
        for phase in rows {
            if phase.entity != eid {
                bail!(
                    "style/voice/{eid}/phases.yaml: phase {} belongs to entity {}",
                    phase.id,
                    phase.entity
                );
            }
            Position::parse(&phase.from).with_context(|| format!("phase {}: from", phase.id))?;
            if let Some(until) = &phase.until {
                Position::parse(until).with_context(|| format!("phase {}: until", phase.id))?;
            }
            let (card, raw) = cards
                .remove(&(eid.clone(), phase.id.clone()))
                .with_context(|| format!("phase {} of entity {eid} has no card file", phase.id))?;
            phases.push(KitPhase { phase, card, raw });
        }
    }
    if let Some((eid, pid)) = cards.keys().next() {
        bail!("style/voice/{eid}/{pid}.json is not listed in phases.yaml");
    }
    let sort_pos = |s: &str| Position::parse(s).map(|p| p.sort_key()).unwrap_or_default();
    phases.sort_by(|a, b| {
        (&a.phase.entity, sort_pos(&a.phase.from), &a.phase.id).cmp(&(
            &b.phase.entity,
            sort_pos(&b.phase.from),
            &b.phase.id,
        ))
    });

    scenes.sort_by_key(|s| s.position);
    let mut seen_chunks: HashSet<&str> = HashSet::new();
    for chunk in scenes.iter().flat_map(|s| s.chunks.iter()) {
        if !seen_chunks.insert(chunk.id.as_str()) {
            bail!("chunk id {} occurs twice in the kit", chunk.id);
        }
    }

    Ok(Kit {
        root: path.to_path_buf(),
        manifest,
        scope,
        generator,
        entities,
        aliases,
        facts,
        markers,
        phases,
        scenes,
    })
}

/// A chunk a kit change touches, with the diff entries that implicate it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AffectedChunk {
    pub chunk_id: String,
    pub position: Position,
    /// `false` when the chunk exists only in the OLD kit: its prose was
    /// edited or withdrawn, so a segment translated from it is orphaned.
    pub in_new_kit: bool,
    /// Why, in `diff_kits` order.
    pub reasons: Vec<KitDiffEntry>,
}

/// Map the structural diff of two kits to the chunks a translator must
/// revisit (TDD §5.1). Returned in reading order, old-only chunks included.
///
/// * A changed, added or removed **fact** implicates its subject entity,
///   and its object entity when the object is one. A changed **alias** or
///   **voice phase** implicates its entity; a changed **entity** itself.
///   Every chunk of the NEW kit whose text contains a surface form of an
///   implicated entity is affected. Surface forms are the alias names and
///   exported canonical names of that entity in EITHER kit, matched as
///   plain substrings (no word-boundary assumption, so CJK text works).
/// * A changed, added or removed **prose** file implicates exactly the
///   chunk ids that are new in it (`in_new_kit: true`) or gone from it
///   (`in_new_kit: false`); a chunk whose id survives is byte-identical
///   and is not reported for the prose change.
///
/// Kits carry no mention links, so the entity mapping is a surface-form
/// heuristic: a chunk that refers to an entity only by pronoun is missed,
/// and a short alias can over-match. It never fabricates a chunk id.
pub fn affected_chunks(old: &Kit, new: &Kit) -> Result<Vec<AffectedChunk>> {
    let entries = diff_kits(&old.root, &new.root)?;

    // entity id -> diff entries implicating it
    let mut by_entity: BTreeMap<String, Vec<KitDiffEntry>> = BTreeMap::new();
    let mut implicate = |entity: &str, entry: &KitDiffEntry| {
        by_entity
            .entry(entity.to_string())
            .or_default()
            .push(entry.clone());
    };
    for entry in &entries {
        match entry.table.as_str() {
            "facts" => {
                for kit in [old, new] {
                    if let Some(f) = kit.fact(&entry.id) {
                        implicate(&f.subject, entry);
                        if let FactObject::Entity(e) = &f.object {
                            implicate(e.as_str(), entry);
                        }
                    }
                }
            }
            "aliases" => {
                for kit in [old, new] {
                    if let Some(a) = kit.aliases.iter().find(|a| a.id == entry.id) {
                        implicate(&a.entity, entry);
                    }
                }
            }
            "entities" => implicate(&entry.id, entry),
            "phases" => {
                let entity = entry.id.split('/').next().unwrap_or(&entry.id);
                implicate(entity, entry);
            }
            _ => {}
        }
    }

    // chunk id -> (position, in_new_kit, reasons)
    let mut hits: BTreeMap<String, (Position, bool, Vec<KitDiffEntry>)> = BTreeMap::new();
    let mut add = |chunk: &KitChunk, in_new: bool, entry: &KitDiffEntry| {
        let slot = hits
            .entry(chunk.id.clone())
            .or_insert_with(|| (chunk.position, in_new, Vec::new()));
        if !slot.2.contains(entry) {
            slot.2.push(entry.clone());
        }
    };

    for (entity, reasons) in &by_entity {
        let mut forms: BTreeSet<String> = old.surface_forms(entity).into_iter().collect();
        forms.extend(new.surface_forms(entity));
        if forms.is_empty() {
            continue;
        }
        for chunk in new.chunks() {
            if forms.iter().any(|f| chunk.text.contains(f.as_str())) {
                for r in reasons {
                    add(chunk, true, r);
                }
            }
        }
    }

    let scene_at = |kit: &'_ Kit, rel: &str| -> Vec<KitChunk> {
        kit.scenes
            .iter()
            .find(|s| s.rel_path == rel)
            .map(|s| s.chunks.clone())
            .unwrap_or_default()
    };
    for entry in entries.iter().filter(|e| e.table == "prose") {
        let (before, after) = (scene_at(old, &entry.id), scene_at(new, &entry.id));
        let before_ids: HashSet<&str> = before.iter().map(|c| c.id.as_str()).collect();
        let after_ids: HashSet<&str> = after.iter().map(|c| c.id.as_str()).collect();
        for chunk in after.iter().filter(|c| !before_ids.contains(c.id.as_str())) {
            add(chunk, true, entry);
        }
        for chunk in before.iter().filter(|c| !after_ids.contains(c.id.as_str())) {
            add(chunk, false, entry);
        }
    }

    // Order each chunk's reasons like diff_kits, and chunks by reading order.
    let mut out: Vec<AffectedChunk> = hits
        .into_iter()
        .map(|(chunk_id, (position, in_new_kit, mut reasons))| {
            reasons.sort_by_key(|r| entries.iter().position(|e| e == r));
            AffectedChunk {
                chunk_id,
                position,
                in_new_kit,
                reasons,
            }
        })
        .collect();
    out.sort_by(|a, b| (a.position, &a.chunk_id).cmp(&(b.position, &b.chunk_id)));
    Ok(out)
}
