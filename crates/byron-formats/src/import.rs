//! Staged, validated import of a `.byron` interchange folder into a store.
//!
//! The whole folder is parsed and validated (manifest version, strict
//! file-name patterns, referential integrity against staged∪store rows)
//! BEFORE any store write; only then are rows applied in dependency order,
//! inside `Store::atomic` so an apply-time failure rolls the whole import
//! back instead of leaving partial rows (#14 correction 2).
//!
//! Author archives additionally carry `notebook/captures.jsonl` and
//! `review/proposals.jsonl`; archived payloads (e.g. marker_reanchor with a
//! removed chunk) are applied verbatim as archive data and are NOT validated
//! like live markers (#14 correction 4). Derived kit artifacts
//! (glossary.tbx, register.yaml, lorebook.json) are recognised and ignored:
//! they are regenerated from canon on the next export.

use anyhow::{bail, Context, Result};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::fs;
use std::path::Path;

use byron_core::chunker;
use byron_core::ids::EntityId;
use byron_core::model::{
    Alias, CharacterCardData, Entity, Fact, FactObject, Marker, PlanNode, Scene, Thread, VoicePhase,
};
use byron_core::repo::queue::ProposalRecord;
use byron_core::{Error as CoreError, Position, Scope, Store};

use crate::manifest::read_canon_manifest;
use crate::wire::{
    is_safe_id, WireAlias, WireFact, WireMarker, WireNode, WireNotebook, WirePhase, WireScene,
    WireThread,
};

/// Any single interchange file larger than this is rejected.
pub const MAX_FILE_BYTES: u64 = 64 * 1024 * 1024;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct ImportReport {
    pub entities: usize,
    pub aliases: usize,
    pub facts: usize,
    pub threads: usize,
    pub markers: usize,
    pub scenes: usize,
    pub nodes: usize,
    pub phases: usize,
    pub notebook: usize,
    pub proposals: usize,
}

#[derive(Default)]
struct EntityVoice {
    phases: Vec<WirePhase>,
    cards: BTreeMap<String, CharacterCardData>,
}

struct Staged {
    entities: Vec<Entity>,
    aliases: Vec<Alias>,
    facts: Vec<Fact>,
    threads: Vec<Thread>,
    markers: Vec<Marker>,
    nodes: Vec<PlanNode>,
    phases: Vec<VoicePhase>,
    scenes: Vec<Scene>,
    generics: BTreeMap<String, String>,
    notebook: Vec<WireNotebook>,
    proposals: Vec<ProposalRecord>,
}

/// Import an interchange folder into `store` (upsert semantics; existing
/// rows with the same ids are updated, others untouched).
pub fn import_series(store: &Store, path: &Path) -> Result<ImportReport> {
    let manifest = read_canon_manifest(path)?;
    let manifest_scope: Option<Scope> = manifest
        .extensions
        .get("export_scope")
        .map(|value| {
            serde_json::from_value(value.clone()).context("invalid export_scope in byron.json")
        })
        .transpose()?;
    let mut kit_scope: Option<Scope> = None;

    // ---- walk & read everything (no store writes yet) ----
    let mut jsonl: HashMap<&'static str, Vec<serde_json::Value>> = HashMap::new();
    let mut prose: Vec<(String, (WireScene, String))> = Vec::new();
    let mut voice: BTreeMap<String, EntityVoice> = BTreeMap::new();
    walk_folder(path, &mut |rel, full| {
        let comps: Vec<&str> = rel.split('/').collect();
        match comps.as_slice() {
            ["byron.json"] => Ok(()),
            ["kit.json"] => {
                let value: serde_json::Value =
                    serde_json::from_slice(&read_bytes(full, rel)?).context("invalid kit.json")?;
                let scope = value.get("scope").context("kit.json is missing scope")?;
                kit_scope =
                    Some(serde_json::from_value(scope.clone()).context("invalid kit.json scope")?);
                Ok(())
            }
            // Derived artifacts: regenerated from canon on the next export.
            ["glossary.tbx"] | ["register.yaml"] | ["lorebook.json"] => Ok(()),
            ["notebook", "captures.jsonl"] => {
                let rows = read_jsonl(full).context("notebook/captures.jsonl")?;
                jsonl.insert("notebook", rows);
                Ok(())
            }
            ["review", "proposals.jsonl"] => {
                let rows = read_jsonl(full).context("review/proposals.jsonl")?;
                jsonl.insert("proposals", rows);
                Ok(())
            }
            [name] if is_table(name) => {
                let table: &'static str = match *name {
                    "entities.jsonl" => "entities",
                    "aliases.jsonl" => "aliases",
                    "facts.jsonl" => "facts",
                    "threads.jsonl" => "threads",
                    _ => "markers",
                };
                let rows = read_jsonl(full).with_context(|| format!("table {}", name))?;
                jsonl.insert(table, rows);
                Ok(())
            }
            ["plans", "tree.jsonl"] => {
                let rows = read_jsonl(full).context("plans")?;
                jsonl.insert("plans", rows);
                Ok(())
            }
            ["prose", book, ch, scene] => {
                let nums = parse_prose_path(book, ch, scene)
                    .with_context(|| format!("prose path {rel}"))?;
                let content = read_text(full, rel)?;
                let (fm, text) =
                    parse_scene_markdown(&content).with_context(|| format!("prose file {rel}"))?;
                let pos = Position::parse(&fm.position)
                    .with_context(|| format!("prose file {rel}: bad position"))?;
                if pos.book != nums.0 || pos.chapter != nums.1 || pos.scene != nums.2 {
                    bail!(
                        "prose file {rel}: front-matter position {} does not match path",
                        fm.position
                    );
                }
                prose.push((rel.to_string(), (fm, text)));
                Ok(())
            }
            ["style", "voice", eid, file] => {
                if !is_safe_id(eid) {
                    bail!("style/voice/{eid}: unsafe id in path");
                }
                let entry = voice.entry(eid.to_string()).or_default();
                if *file == "phases.yaml" {
                    let text = read_text(full, rel)?;
                    entry.phases = serde_yaml::from_str(&text)
                        .with_context(|| format!("{rel}: invalid phases yaml"))?;
                } else if let Some(pid) = file.strip_suffix(".json") {
                    if !is_safe_id(pid) {
                        bail!("{rel}: unsafe phase id");
                    }
                    let bytes = read_bytes(full, rel)?;
                    let v: serde_json::Value = serde_json::from_slice(&bytes)
                        .with_context(|| format!("{rel}: invalid card json"))?;
                    // Accept the chara_card_v2 envelope or a bare card map.
                    let data = match v.get("data") {
                        Some(d) if v.get("spec").is_some() => d.clone(),
                        _ => v,
                    };
                    let card: CharacterCardData = serde_json::from_value(data)
                        .with_context(|| format!("{rel}: card must be a JSON object"))?;
                    entry.cards.insert(pid.to_string(), card);
                } else {
                    bail!("unexpected file in interchange folder: {rel}");
                }
                Ok(())
            }
            _ => bail!("unexpected entry in interchange folder: {rel}"),
        }
    })?;

    if let (Some(manifest_scope), Some(kit_scope)) = (&manifest_scope, &kit_scope) {
        if manifest_scope != kit_scope {
            bail!("kit.json scope conflicts with byron.json export_scope; import refused");
        }
    }
    let imported_scope = manifest_scope.or(kit_scope).unwrap_or(Scope::Author);

    // A scoped kit is refused for an existing author project before anything
    // else about it is judged, so the author is told the real reason and not
    // whichever row happened to collide first. The same check runs again
    // inside the transaction below.
    if !imported_scope.is_author() && has_author_data(store).map_err(|e| anyhow::anyhow!("{e}"))? {
        bail!("Cannot merge a scoped kit into an existing author project: it may contain clipped prose and redacted canon. Import an Author archive, use a separate empty project, or return translator notes through review.");
    }

    // ---- typed rows ----
    let entities: Vec<Entity> = jsonl
        .remove("entities")
        .unwrap_or_default()
        .into_iter()
        .map(|v| serde_json::from_value(v).context("entities.jsonl row"))
        .collect::<Result<_>>()?;
    let aliases = wire_models::<WireAlias, Alias>(jsonl.remove("aliases"), "aliases.jsonl")?;
    let facts = wire_models::<WireFact, Fact>(jsonl.remove("facts"), "facts.jsonl")?;
    let threads = wire_models::<WireThread, Thread>(jsonl.remove("threads"), "threads.jsonl")?;
    let markers = wire_models::<WireMarker, Marker>(jsonl.remove("markers"), "markers.jsonl")?;
    let nodes = wire_models::<WireNode, PlanNode>(jsonl.remove("plans"), "plans/tree.jsonl")?;

    // voice phases with their cards
    let mut phases: Vec<VoicePhase> = Vec::new();
    for (eid, ev) in &voice {
        let mut rows: Vec<&WirePhase> = ev.phases.iter().collect();
        rows.sort_by(|a, b| (&a.from, &a.id).cmp(&(&b.from, &b.id)));
        for r in &rows {
            if r.entity.as_str() != eid.as_str() {
                bail!(
                    "phases.yaml for entity {eid} carries a row for entity {}",
                    r.entity
                );
            }
            let card = match ev.cards.get(r.id.as_str()) {
                Some(c) => c.clone(),
                None => bail!(
                    "phase {} has no card file style/voice/{eid}/{}.json",
                    r.id,
                    r.id
                ),
            };
            phases.push(r.to_model(card)?);
        }
        for pid in ev.cards.keys() {
            if !ev.phases.iter().any(|r| r.id.as_str() == pid) {
                bail!("card {pid}.json in style/voice/{eid} has no phases.yaml row");
            }
        }
    }

    // genericisation lexicon from the manifest extensions
    let mut generics: BTreeMap<String, String> = BTreeMap::new();
    if let Some(v) = manifest.extensions.get("generic_names") {
        generics = serde_json::from_value(v.clone())
            .context("manifest extensions.generic_names must map entity id -> term")?;
    }

    // scenes
    let mut seen_pos: HashSet<Position> = HashSet::new();
    let mut seen_scene: HashSet<String> = HashSet::new();
    let mut scenes: Vec<Scene> = Vec::new();
    for (rel, (fm, text)) in &prose {
        let pos = Position::parse(&fm.position).with_context(|| format!("{rel}: bad position"))?;
        if !seen_pos.insert(pos) {
            bail!("duplicate scene position {} ({rel})", fm.position);
        }
        if !seen_scene.insert(fm.scene_id.clone()) {
            bail!("duplicate scene id {} ({rel})", fm.scene_id);
        }
        scenes.push(Scene {
            id: byron_core::SceneId::from_string(fm.scene_id.clone()),
            position: pos,
            title: fm.title.clone(),
            text: text.clone(),
            status: fm.status,
        });
    }
    scenes.sort_by_key(|s| (s.position, s.id.0.clone()));

    // Position ownership against the live store (#14 follow-up 2): prose
    // files are position-derived, so a staged scene may claim a position
    // only when the same scene id already owns it (intentional update). A
    // different id at an occupied position would silently overwrite
    // existing prose and is rejected before any write.
    let occupied: HashMap<Position, String> = store
        .scenes(&Scope::Author)?
        .into_iter()
        .map(|s| (s.position, s.id.0.clone()))
        .collect();
    for s in &scenes {
        if let Some(owner) = occupied.get(&s.position) {
            if owner != &s.id.0 {
                bail!(
                    "scene position {} is already occupied by scene {owner}; \
                     refusing to overwrite it with scene {}",
                    s.position,
                    s.id
                );
            }
        }
    }

    // duplicate ids within the folder
    let dup = |ids: Vec<&str>, what: &str| -> Result<()> {
        let mut seen = HashSet::new();
        for id in ids {
            if !seen.insert(id.to_string()) {
                bail!("duplicate {what} id {id}");
            }
        }
        Ok(())
    };
    dup(entities.iter().map(|e| e.id.as_str()).collect(), "entity")?;
    dup(aliases.iter().map(|a| a.id.as_str()).collect(), "alias")?;
    dup(facts.iter().map(|f| f.id.as_str()).collect(), "fact")?;
    dup(threads.iter().map(|t| t.id.as_str()).collect(), "thread")?;
    dup(markers.iter().map(|m| m.id.as_str()).collect(), "marker")?;
    dup(nodes.iter().map(|n| n.id.as_str()).collect(), "plan node")?;
    dup(phases.iter().map(|p| p.id.as_str()).collect(), "phase")?;

    // ---- referential integrity against staged ∪ store ----
    let store_entities: HashSet<String> = store
        .entities(&Scope::Author, None)?
        .into_iter()
        .map(|e| e.id.as_str().to_string())
        .collect();
    let store_threads: HashSet<String> = store
        .threads(&Scope::Author, true)?
        .into_iter()
        .map(|t| t.id.as_str().to_string())
        .collect();
    let store_facts: HashSet<String> = store
        .facts(&Scope::Author, None, None)?
        .into_iter()
        .map(|f| f.id.as_str().to_string())
        .collect();
    let store_nodes: HashSet<String> = store
        .nodes(&Scope::Author, None)?
        .into_iter()
        .map(|n| n.id.as_str().to_string())
        .collect();

    let entity_ids: HashSet<String> = store_entities
        .iter()
        .cloned()
        .chain(entities.iter().map(|e| e.id.0.clone()))
        .collect();
    let thread_ids: HashSet<String> = store_threads
        .iter()
        .cloned()
        .chain(threads.iter().map(|t| t.id.0.clone()))
        .collect();
    let fact_ids: HashSet<String> = store_facts
        .iter()
        .cloned()
        .chain(facts.iter().map(|f| f.id.0.clone()))
        .collect();
    let node_ids: HashSet<String> = store_nodes
        .iter()
        .cloned()
        .chain(nodes.iter().map(|n| n.id.0.clone()))
        .collect();

    for a in &aliases {
        ensure_ref(
            &entity_ids,
            "alias",
            a.id.as_str(),
            "entity",
            a.entity.as_str(),
        )?;
    }
    for f in &facts {
        ensure_ref(
            &entity_ids,
            "fact",
            f.id.as_str(),
            "subject",
            f.subject.as_str(),
        )?;
        if let FactObject::Entity(e) = &f.object {
            ensure_ref(
                &entity_ids,
                "fact",
                f.id.as_str(),
                "object entity",
                e.as_str(),
            )?;
        }
        for k in &f.known_by {
            ensure_ref(
                &entity_ids,
                "fact",
                f.id.as_str(),
                "known_by entity",
                k.as_str(),
            )?;
        }
    }
    for t in &threads {
        for e in &t.entities {
            ensure_ref(&entity_ids, "thread", t.id.as_str(), "entity", e.as_str())?;
        }
    }
    for m in &markers {
        if let Some(t) = &m.thread {
            ensure_ref(&thread_ids, "marker", m.id.as_str(), "thread", t.as_str())?;
        }
        if let Some(f) = &m.fact {
            ensure_ref(&fact_ids, "marker", m.id.as_str(), "fact", f.as_str())?;
        }
    }
    for n in &nodes {
        if let Some(p) = &n.parent {
            ensure_ref(&node_ids, "plan node", n.id.as_str(), "parent", p.as_str())?;
        }
        for t in &n.threads {
            ensure_ref(
                &thread_ids,
                "plan node",
                n.id.as_str(),
                "thread",
                t.as_str(),
            )?;
        }
        for f in n.facts_to_establish.iter().chain(&n.facts_to_plant) {
            ensure_ref(&fact_ids, "plan node", n.id.as_str(), "fact", f.as_str())?;
        }
    }
    for p in &phases {
        ensure_ref(
            &entity_ids,
            "phase",
            p.id.as_str(),
            "entity",
            p.entity.as_str(),
        )?;
    }
    for (eid, term) in &generics {
        if term.trim().is_empty() {
            bail!("generic_names[{eid}] must not be empty");
        }
        ensure_ref(&entity_ids, "generic_names", eid, "entity", eid)?;
    }

    // private archive lanes (Author backups only)
    let notebook: Vec<WireNotebook> = jsonl
        .remove("notebook")
        .unwrap_or_default()
        .into_iter()
        .map(|v| {
            let w: WireNotebook =
                serde_json::from_value(v).context("notebook/captures.jsonl row")?;
            if w.id.is_empty() || w.created_at.trim().is_empty() {
                bail!("notebook rows need an id and a capture date");
            }
            Ok(w)
        })
        .collect::<Result<_>>()?;
    let proposals: Vec<ProposalRecord> = jsonl
        .remove("proposals")
        .unwrap_or_default()
        .into_iter()
        .map(|v| {
            let r: ProposalRecord =
                serde_json::from_value(v).context("review/proposals.jsonl row")?;
            if r.id.as_str().is_empty()
                || r.kind.trim().is_empty()
                || !r.rank.is_finite()
                || r.created_at.trim().is_empty()
            {
                bail!("proposal records need id, kind, finite rank and a creation date");
            }
            Ok(r)
        })
        .collect::<Result<_>>()?;
    // Duplicate private ids within the folder.
    dup(
        notebook.iter().map(|n| n.id.as_str()).collect(),
        "notebook entry",
    )?;
    dup(
        proposals
            .iter()
            .map(|r| r.id.as_str())
            .collect::<Vec<&str>>(),
        "proposal",
    )?;

    let staged = Staged {
        entities,
        aliases,
        facts,
        threads,
        markers,
        nodes,
        phases,
        scenes,
        generics,
        notebook,
        proposals,
    };

    // ---- apply atomically: any failure rolls the whole import back ----
    let report = store
        .atomic(|s| {
            if !imported_scope.is_author() && has_author_data(s)? {
                return Err(CoreError::Other(
                    "Cannot merge a scoped kit into an existing author project: it may contain clipped prose and redacted canon. Import an Author archive, use a separate empty project, or return translator notes through review.".into()
                ));
            }
            apply_staged(s, &staged)
                .map_err(|e| CoreError::Other(format!("import apply failed: {e:#}")))
        })
        .map_err(|e| anyhow::anyhow!("{e}"))?;
    Ok(report)
}

// Run inside the same import transaction so refusal cannot race with apply.
fn has_author_data(store: &Store) -> std::result::Result<bool, CoreError> {
    let scope = &Scope::Author;
    Ok(!store.scenes(scope)?.is_empty()
        || !store.chunks(scope, None)?.is_empty()
        || !store.entities(scope, None)?.is_empty()
        || !store.aliases(scope, None)?.is_empty()
        || !store.facts(scope, None, None)?.is_empty()
        || !store.threads(scope, true)?.is_empty()
        || !store.nodes(scope, None)?.is_empty()
        || !store.phases(scope, None)?.is_empty()
        || !store.markers(scope, None)?.is_empty()
        || !store.notebook(scope)?.is_empty()
        || !store.proposal_records(scope)?.is_empty())
}

/// Apply every staged row inside the caller's transaction. All errors are
/// core errors so `Store::atomic` can roll back cleanly.
fn apply_staged(store: &Store, staged: &Staged) -> std::result::Result<ImportReport, CoreError> {
    let other = |msg: String| CoreError::Other(msg);
    for e in &staged.entities {
        store.upsert_entity(e)?;
    }
    for a in &staged.aliases {
        store.upsert_alias(a)?;
    }
    for t in &staged.threads {
        store.upsert_thread(t)?;
    }
    for f in &staged.facts {
        store.insert_fact(f)?;
    }
    for s in &staged.scenes {
        store.upsert_scene(s)?;
        chunker::rechunk_scene(store, s)?;
    }
    for m in &staged.markers {
        let chunk = store.chunk(&m.span.chunk)?.ok_or_else(|| {
            other(format!(
                "marker {} references chunk {} which does not exist after re-chunking",
                m.id, m.span.chunk
            ))
        })?;
        if m.span.byte_start > m.span.byte_end || m.span.byte_end > chunk.text.len() {
            return Err(other(format!(
                "marker {} span {}..{} out of bounds for chunk text ({} bytes)",
                m.id,
                m.span.byte_start,
                m.span.byte_end,
                chunk.text.len()
            )));
        }
        store.insert_marker(m)?;
    }
    let node_ids: HashSet<String> = store
        .nodes(&Scope::Author, None)?
        .into_iter()
        .map(|n| n.id.0)
        .chain(staged.nodes.iter().map(|n| n.id.0.clone()))
        .collect();
    for n in toposort_nodes(&staged.nodes, &node_ids).map_err(|e| other(e.to_string()))? {
        store.insert_node(&n)?;
    }
    for p in &staged.phases {
        store.upsert_phase(p)?;
    }
    for (eid, term) in &staged.generics {
        let eid = EntityId::from_string(eid.clone());
        if store.generic_for(&eid)?.is_none() {
            store.set_generic(&eid, term)?;
        }
    }
    // Private lanes land inside the same transaction (Author archives only;
    // kit folders simply do not carry these files).
    for n in &staged.notebook {
        store.upsert_notebook_entry(&n.id, &n.body, &n.created_at)?;
    }
    for r in &staged.proposals {
        // Archived payloads are applied verbatim: a marker_reanchor record
        // may reference a chunk that no longer exists, and that is not a
        // live-marker validation failure (#14 correction 4).
        store.upsert_proposal_record(r)?;
    }

    Ok(ImportReport {
        entities: staged.entities.len(),
        aliases: staged.aliases.len(),
        facts: staged.facts.len(),
        threads: staged.threads.len(),
        markers: staged.markers.len(),
        scenes: staged.scenes.len(),
        nodes: staged.nodes.len(),
        phases: staged.phases.len(),
        notebook: staged.notebook.len(),
        proposals: staged.proposals.len(),
    })
}

// ---------- helpers ----------

fn ensure_ref(
    ids: &HashSet<String>,
    kind: &str,
    id: &str,
    field: &str,
    target: &str,
) -> Result<()> {
    if ids.contains(target) {
        Ok(())
    } else {
        bail!("{kind} {id} references unknown {field} {target}")
    }
}

fn wire_models<W, M>(rows: Option<Vec<serde_json::Value>>, file: &str) -> Result<Vec<M>>
where
    W: serde::de::DeserializeOwned,
    M: FromWire<W>,
{
    rows.unwrap_or_default()
        .into_iter()
        .map(|v| {
            let w: W = serde_json::from_value(v).with_context(|| format!("{file} row"))?;
            M::from_wire(w)
        })
        .collect()
}

trait FromWire<W> {
    fn from_wire(w: W) -> Result<Self>
    where
        Self: Sized;
}

macro_rules! from_wire {
    ($w:ty => $m:ty) => {
        impl FromWire<$w> for $m {
            fn from_wire(w: $w) -> Result<$m> {
                w.to_model()
            }
        }
    };
}

from_wire!(WireAlias => Alias);
from_wire!(WireFact => Fact);
from_wire!(WireThread => Thread);
from_wire!(WireMarker => Marker);
from_wire!(WireNode => PlanNode);

/// Order plan nodes parent-first (parents may live in the store already);
/// cycles and unknown parents are rejected.
fn toposort_nodes(nodes: &[PlanNode], ok_ids: &HashSet<String>) -> Result<Vec<PlanNode>> {
    let by_id: HashMap<&str, &PlanNode> = nodes.iter().map(|n| (n.id.as_str(), n)).collect();
    // 0 = unvisited, 1 = visiting, 2 = done
    let mut state: HashMap<&str, u8> = HashMap::new();
    let mut out = Vec::with_capacity(nodes.len());
    for n in nodes {
        let mut stack: Vec<&PlanNode> = vec![n];
        while let Some(cur) = stack.last().copied() {
            let id = cur.id.as_str();
            match state.get(id).copied().unwrap_or(0) {
                2 => {
                    stack.pop();
                }
                1 => {
                    state.insert(id, 2);
                    out.push(cur.clone());
                    stack.pop();
                }
                _ => {
                    state.insert(id, 1);
                    if let Some(p) = &cur.parent {
                        let pid = p.as_str();
                        if !ok_ids.contains(pid) {
                            bail!("plan node {id} references unknown parent {pid}");
                        }
                        if state.get(pid).copied().unwrap_or(0) == 1 {
                            bail!("plan node parent cycle at {pid}");
                        }
                        if state.get(pid).copied().unwrap_or(0) == 0 {
                            if let Some(parent) = by_id.get(pid) {
                                stack.push(parent);
                            }
                        }
                    }
                }
            }
        }
    }
    Ok(out)
}

pub(crate) fn read_bytes(full: &Path, rel: &str) -> Result<Vec<u8>> {
    let meta = fs::metadata(full).with_context(|| format!("stat {rel}"))?;
    if !meta.is_file() {
        bail!("{rel} is not a regular file");
    }
    if meta.len() > MAX_FILE_BYTES {
        bail!("{rel} exceeds the {MAX_FILE_BYTES}-byte interchange limit");
    }
    fs::read(full).with_context(|| format!("reading {rel}"))
}

pub(crate) fn read_text(full: &Path, rel: &str) -> Result<String> {
    let bytes = read_bytes(full, rel)?;
    String::from_utf8(bytes).with_context(|| format!("{rel} is not valid UTF-8"))
}

pub(crate) fn read_jsonl(full: &Path) -> Result<Vec<serde_json::Value>> {
    let bytes = read_bytes(full, "jsonl")?;
    let text = String::from_utf8(bytes).context("jsonl is not valid UTF-8")?;
    let file = full.display().to_string();
    let mut out = Vec::new();
    for (i, line) in text.lines().enumerate() {
        let line = line.trim();
        if line.is_empty() {
            continue;
        }
        let v: serde_json::Value =
            serde_json::from_str(line).with_context(|| format!("{} line {}", file, i + 1))?;
        out.push(v);
    }
    Ok(out)
}

fn is_table(name: &str) -> bool {
    matches!(
        name,
        "entities.jsonl" | "aliases.jsonl" | "facts.jsonl" | "threads.jsonl" | "markers.jsonl"
    )
}

pub(crate) fn parse_prose_path(book: &str, ch: &str, scene: &str) -> Result<(u16, u32, u16)> {
    fn num(s: &str, prefix: &str, max: u64, suffix: &str) -> Result<u64> {
        let body = s
            .strip_prefix(prefix)
            .ok_or_else(|| anyhow::anyhow!("expected {prefix}<digits>, got {s:?}"))?;
        let body = body
            .strip_suffix(suffix)
            .ok_or_else(|| anyhow::anyhow!("expected {prefix}<digits>{suffix}, got {s:?}"))?;
        if body.is_empty() || body.len() > 10 || !body.bytes().all(|b| b.is_ascii_digit()) {
            bail!("expected {prefix}<digits>{suffix}, got {s:?}");
        }
        let n: u64 = body
            .parse()
            .map_err(|_| anyhow::anyhow!("number out of range in {s:?}"))?;
        if n > max {
            bail!("number out of range in {s:?}");
        }
        Ok(n)
    }
    Ok((
        num(book, "book-", u16::MAX as u64, "")? as u16,
        num(ch, "ch-", u32::MAX as u64, "")? as u32,
        num(scene, "scene-", u16::MAX as u64, ".md")? as u16,
    ))
}

/// `---\n{single-line JSON}\n---\n{text}` — the JSON is exactly one line,
/// so the first `\n---\n` after the opening marker is always the closing
/// one, even when the scene text itself contains `---` lines.
pub(crate) fn parse_scene_markdown(content: &str) -> Result<(WireScene, String)> {
    let rest = content
        .strip_prefix("---\n")
        .ok_or_else(|| anyhow::anyhow!("missing front matter (must start with `---` line)"))?;
    let idx = rest
        .find("\n---\n")
        .ok_or_else(|| anyhow::anyhow!("unterminated front matter"))?;
    let fm: WireScene = serde_json::from_str(&rest[..idx])
        .map_err(|e| anyhow::anyhow!("front matter must be a single JSON object line: {e}"))?;
    if fm.scene_id.is_empty() {
        bail!("front matter has an empty scene_id");
    }
    let after = &rest[idx + 5..];
    let text = after.strip_prefix('\n').unwrap_or(after);
    Ok((fm, text.to_string()))
}

pub(crate) fn walk_folder(root: &Path, f: &mut dyn FnMut(&str, &Path) -> Result<()>) -> Result<()> {
    fn walk(dir: &Path, rel: &str, f: &mut dyn FnMut(&str, &Path) -> Result<()>) -> Result<()> {
        let mut entries: Vec<_> = fs::read_dir(dir)
            .with_context(|| format!("reading {}", dir.display()))?
            .collect::<std::result::Result<Vec<_>, _>>()?;
        entries.sort_by_key(|e| e.file_name());
        for e in entries {
            let ft = e.file_type()?;
            let name = e.file_name().to_string_lossy().into_owned();
            let child_rel = if rel.is_empty() {
                name.clone()
            } else {
                format!("{rel}/{name}")
            };
            let child = e.path();
            if ft.is_symlink() {
                bail!("{child_rel} is a symlink; interchange folders must not contain links");
            }
            if ft.is_dir() {
                if rel.is_empty()
                    && !matches!(
                        name.as_str(),
                        "prose" | "plans" | "style" | "notebook" | "review"
                    )
                {
                    bail!("unexpected directory in interchange folder: {child_rel}");
                }
                walk(&child, &child_rel, f)?;
            } else if ft.is_file() {
                f(&child_rel, &child)?;
            } else {
                bail!("{child_rel} is not a regular file");
            }
        }
        Ok(())
    }
    walk(root, "", f)
}
