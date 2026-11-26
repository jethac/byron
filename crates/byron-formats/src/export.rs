//! Export a scoped view of the store into a `.byron` interchange folder
//! (TDD §5). JSONL rows are sorted by id for stable structural diffs; prose
//! is Markdown with single-line JSON front matter; voice phases are
//! SillyTavern V2 card envelopes. Non-Author scopes additionally gate
//! entity canonical names (a canonical can itself be a spoiler, TDD §3.2)
//! and author-only fact notes. Derived kit artifacts (glossary, register,
//! lorebook) are generated from scoped records only. Author archives carry
//! the private notebook and review lanes; no non-Author export does.

use anyhow::{bail, Context, Result};
use serde_json::json;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::fs;
use std::path::Path;

use byron_core::chunker;
use byron_core::ids::EntityId;
use byron_core::model::{Chunk, Entity, FactObject, Scene};
use byron_core::scope::kind_str;
use byron_core::{Scope, Store};

use crate::manifest::{CanonManifest, CANON_FORMAT, FORMAT_VERSION};
use crate::wire::{
    pos_to_string, scope_tag, WireAlias, WireFact, WireMarker, WireNode, WireNotebook, WirePhase,
    WireScene, WireThread,
};

pub(crate) const GENERATOR: &str = concat!("byron-formats ", env!("CARGO_PKG_VERSION"));

fn write_jsonl(path: &std::path::PathBuf, rows: &[String]) -> Result<()> {
    let mut out = String::new();
    for r in rows {
        out.push_str(r);
        out.push('\n');
    }
    fs::write(path, out).with_context(|| format!("writing {}", path.display()))
}

fn scene_path(scene_pos: &byron_core::Position) -> std::path::PathBuf {
    std::path::PathBuf::from(format!(
        "prose/book-{:02}/ch-{:06}/scene-{:04}.md",
        scene_pos.book, scene_pos.chapter, scene_pos.scene
    ))
}

/// Minimal XML text escaping for the TBX glossary.
fn xml_escape(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&apos;"),
            _ => out.push(c),
        }
    }
    out
}

/// Replace every card string equal to the raw canonical name with the
/// scope-appropriate display name (all nesting levels, #14 follow-up 3).
fn gate_card(
    card: &serde_json::Map<String, serde_json::Value>,
    canonical: &str,
    display: &str,
) -> serde_json::Map<String, serde_json::Value> {
    fn walk(v: &serde_json::Value, canonical: &str, display: &str) -> serde_json::Value {
        match v {
            serde_json::Value::String(s) if s == canonical => {
                serde_json::Value::String(display.to_string())
            }
            serde_json::Value::Array(a) => {
                serde_json::Value::Array(a.iter().map(|x| walk(x, canonical, display)).collect())
            }
            serde_json::Value::Object(o) => serde_json::Value::Object(
                o.iter()
                    .map(|(k, x)| (k.clone(), walk(x, canonical, display)))
                    .collect(),
            ),
            other => other.clone(),
        }
    }
    match walk(&serde_json::Value::Object(card.clone()), canonical, display) {
        serde_json::Value::Object(o) => o,
        _ => unreachable!("walking an object yields an object"),
    }
}

/// The text a non-Author kit may carry for `scene`: the raw scene-text
/// prefix that covers exactly the visible chunks. Taking the prefix of the
/// ORIGINAL text (not a join of chunk bodies) keeps hard-split paragraphs
/// intact, so re-chunking the clipped prose reproduces the same chunk ids
/// and marker references stay valid (#14 follow-up 4).
fn clip_scene_text(scene: &Scene, visible: &[Chunk]) -> Result<String> {
    let bodies = chunker::split_text(&scene.text);
    if visible.len() > bodies.len() {
        bail!(
            "scene {} has {} visible chunks but the deterministic chunker yields only {} bodies",
            scene.id,
            visible.len(),
            bodies.len()
        );
    }
    for (c, b) in visible.iter().zip(&bodies) {
        if c.text != *b {
            bail!(
                "scene {}: stored chunk text diverges from the deterministic chunker",
                scene.id
            );
        }
    }
    if visible.len() == bodies.len() {
        // Everything is visible: keep the byte-exact author text.
        return Ok(scene.text.clone());
    }
    let cut = clip_raw_offset(&scene.text, &bodies, visible.len())?;
    let prefix = &scene.text[..cut];
    // Belt and braces: the prefix must re-chunk to exactly the visible
    // bodies — anything else is refused rather than exported wrong.
    if chunker::split_text(prefix) != bodies[..visible.len()] {
        bail!(
            "scene {}: clipping to the visible chunks did not reproduce them",
            scene.id
        );
    }
    Ok(prefix.to_string())
}

/// Byte offset in `text` at which the first `k` chunk bodies end. Walks the
/// normalized paragraph stream (trimmed paragraphs joined by `\n\n`) with a
/// raw-offset side table: group boundaries consume the `\n\n` joiner, while
/// hard-split pieces continue mid-paragraph with no separator.
fn clip_raw_offset(text: &str, bodies: &[String], k: usize) -> Result<usize> {
    // Build the normalized stream plus, for every normalized character, the
    // raw offset just after the source character that produced it.
    let mut norm = String::new();
    let mut raw_end: Vec<usize> = Vec::new();
    let mut pos = 0usize;
    let mut first = true;
    while pos < text.len() {
        let para_end = text[pos..]
            .find("\n\n")
            .map(|i| pos + i)
            .unwrap_or(text.len());
        let raw_para = &text[pos..para_end];
        let t = raw_para.trim();
        if !t.is_empty() {
            if !first {
                norm.push_str("\n\n");
                let prev = raw_end.last().copied().unwrap_or(0);
                raw_end.push(prev);
                raw_end.push(prev);
            }
            let lead = raw_para.len() - raw_para.trim_start().len();
            for (ci, ch) in t.char_indices() {
                norm.push(ch);
                raw_end.push(pos + lead + ci + ch.len_utf8());
            }
            first = false;
        }
        pos = if para_end >= text.len() {
            text.len()
        } else {
            para_end + 2
        };
    }

    let mut cursor = 0usize;
    for (j, body) in bodies.iter().enumerate() {
        let end = cursor + body.len();
        if end > norm.len() || &norm[cursor..end] != body.as_str() {
            bail!("scene text does not match its chunk bodies");
        }
        cursor = end;
        if j + 1 == k {
            break;
        }
        if norm[cursor..].starts_with("\n\n") {
            cursor += 2;
        }
    }
    raw_end
        .get(
            cursor
                .checked_sub(1)
                .ok_or_else(|| anyhow::anyhow!("empty clip"))?,
        )
        .copied()
        .ok_or_else(|| anyhow::anyhow!("scene clip offset unavailable"))
}

/// Export `store` as seen through `scope` into the folder `path`.
/// Refuses to write into an existing non-empty directory.
pub fn export_series(store: &Store, scope: &Scope, path: &Path) -> Result<()> {
    if path.exists() {
        let non_empty = fs::read_dir(path)
            .with_context(|| format!("reading {}", path.display()))?
            .next()
            .is_some();
        if non_empty {
            bail!(
                "refusing to export into non-empty directory {}",
                path.display()
            );
        }
    }
    // Nothing is created until every store row has been validated
    // (duplicate positions, chunk divergence, ...): the target directory
    // only appears below, after all read-only preflight passes.

    // ---- gather through the scope (the store applies every predicate) ----
    let entities = store.entities(scope, None)?;
    let mut aliases = store.aliases(scope, None)?;
    let mut facts = store.facts(scope, None, None)?;
    let mut threads = store.threads(scope, true)?;
    let mut markers = store.markers(scope, None)?;
    let nodes = store.nodes(scope, None)?;
    let mut phases = store.phases(scope, None)?;
    let mut scenes = store.scenes(scope)?;
    scenes.sort_by_key(|s| (s.position, s.id.0.clone()));
    // Prose file names are position-derived: refuse duplicates before
    // creating anything (#14 follow-up 2).
    crate::markdown::ensure_unique_positions(&scenes)?;

    // Non-Author scopes must never see a full scene payload at an
    // intra-scene bound: the exported prose is the raw scene-text prefix
    // covering exactly the visible chunks (#14 follow-up 4). A scene that
    // was never chunked has no para structure to clip against — the store's
    // scene-level predicate already gates it as a unit, so its text is
    // exported as-is. A scene whose chunks exist but are all hidden by the
    // bound is not exported at all.
    let group = |all: Vec<Chunk>| -> HashMap<String, Vec<Chunk>> {
        let mut m: HashMap<String, Vec<Chunk>> = HashMap::new();
        for c in all {
            m.entry(c.scene.as_str().to_string()).or_default().push(c);
        }
        m
    };
    let ever_chunked: HashSet<String> = group(store.chunks(&Scope::Author, None)?)
        .into_keys()
        .collect();
    let scoped_chunks: Option<HashMap<String, Vec<Chunk>>> = if scope.is_author() {
        None
    } else {
        Some(group(store.chunks(scope, None)?))
    };
    let mut prose_scenes: Vec<(&Scene, String)> = Vec::new();
    let mut visible_chunk_ids: HashSet<String> = HashSet::new();
    for s in &scenes {
        let text = match &scoped_chunks {
            None => s.text.clone(),
            Some(map) => match map.get(s.id.as_str()) {
                Some(cs) if !cs.is_empty() => clip_scene_text(s, cs)?,
                _ if !ever_chunked.contains(s.id.as_str()) => s.text.clone(),
                _ => continue, // chunks exist but none visible: body hidden
            },
        };
        if let Some(map) = &scoped_chunks {
            if let Some(cs) = map.get(s.id.as_str()) {
                for c in cs {
                    visible_chunk_ids.insert(c.id.as_str().to_string());
                }
            }
        }
        prose_scenes.push((s, text));
    }
    // Markers must reference chunks that survive the clip; a marker on a
    // chunk hidden by the bound would fail import validation, so it is
    // never exported either (#14 follow-up 4).
    if !scope.is_author() {
        markers.retain(|m| visible_chunk_ids.contains(m.span.chunk.as_str()));
    }

    // Fact notes are author-only; the scoped row set may still carry them
    // for past-revealed facts, so the column is gated here at the kit edge.
    if !scope.is_author() {
        for f in &mut facts {
            f.note.clear();
        }
    }

    // Referential closure for entity redaction (#100 corrective audit): a
    // row must not reference an entity the kit does not ship, or importing
    // the kit into an empty store fails validation. Drop fact/thread/alias/
    // phase rows that reference omitted (or otherwise hidden) entities, and
    // re-close marker links against what actually ships. Author archives
    // ship every entity, so nothing is filtered there.
    let exported_entities: HashSet<String> =
        entities.iter().map(|e| e.id.as_str().to_string()).collect();
    if !scope.is_author() {
        let shipped = |id: &EntityId| exported_entities.contains(id.as_str());
        aliases.retain(|a| shipped(&a.entity));
        facts.retain(|f| {
            shipped(&f.subject)
                && f.known_by.iter().all(&shipped)
                && match &f.object {
                    FactObject::Entity(o) => shipped(o),
                    FactObject::Literal(_) => true,
                }
        });
        threads.retain(|t| t.entities.iter().all(&shipped));
        phases.retain(|p| shipped(&p.entity));
        let shipped_facts: HashSet<String> =
            facts.iter().map(|f| f.id.as_str().to_string()).collect();
        let shipped_threads: HashSet<String> =
            threads.iter().map(|t| t.id.as_str().to_string()).collect();
        for m in &mut markers {
            if m.fact
                .as_ref()
                .is_some_and(|f| !shipped_facts.contains(f.as_str()))
            {
                m.fact = None;
            }
            if m.thread
                .as_ref()
                .is_some_and(|t| !shipped_threads.contains(t.as_str()))
            {
                m.thread = None;
            }
        }
    }

    // Canonical names may themselves be spoilers: outside Author scope a
    // canonical is kept only when an alias with that exact name is known at
    // N; otherwise the genericisation term (or a kind placeholder) is used.
    let mut generic_names: BTreeMap<String, String> = BTreeMap::new();
    let mut canonical_out: BTreeMap<String, String> = BTreeMap::new();
    for e in &entities {
        if scope.is_author() {
            canonical_out.insert(e.id.as_str().to_string(), e.canonical.clone());
            if let Some(g) = store.generic_for(&e.id)? {
                generic_names.insert(e.id.as_str().to_string(), g);
            }
        } else {
            let known: Vec<&str> = aliases
                .iter()
                .filter(|a| a.entity == e.id)
                .map(|a| a.name.as_str())
                .collect();
            if known.contains(&e.canonical.as_str()) {
                canonical_out.insert(e.id.as_str().to_string(), e.canonical.clone());
            } else {
                let term = store
                    .generic_for(&e.id)?
                    .unwrap_or_else(|| format!("[unrevealed {}]", kind_str(e.kind)));
                canonical_out.insert(e.id.as_str().to_string(), term.clone());
                generic_names.insert(e.id.as_str().to_string(), term);
            }
        }
    }

    // Voice-card names follow the same privacy rule as canonical names: at
    // a non-Author scope the card must not carry a name the reader cannot
    // know yet. The preferred display is the alias known at N (the
    // canonical itself when that exact name is known), else the generic
    // term (#14 follow-up 3). Author archives stay verbatim.
    let mut card_display: BTreeMap<String, String> = BTreeMap::new();
    if !scope.is_author() {
        for e in &entities {
            let known_canonical = aliases
                .iter()
                .any(|a| a.entity == e.id && a.name == e.canonical);
            let name = if known_canonical {
                e.canonical.clone()
            } else {
                store
                    .alias_at(&e.id, scope)?
                    .map(|a| a.name.clone())
                    .unwrap_or_else(|| {
                        canonical_out
                            .get(e.id.as_str())
                            .cloned()
                            .unwrap_or_else(|| format!("[unrevealed {}]", kind_str(e.kind)))
                    })
            };
            card_display.insert(e.id.as_str().to_string(), name);
        }
    }

    // All preflight reads passed: from here on the folder is created.
    fs::create_dir_all(path).with_context(|| format!("creating {}", path.display()))?;

    // ---- entities.jsonl ----
    let mut rows: Vec<String> = entities
        .iter()
        .map(|e: &Entity| {
            let mut v = serde_json::to_value(e)?;
            v["canonical"] = json!(canonical_out
                .get(e.id.as_str())
                .cloned()
                .unwrap_or_default());
            serde_json::to_string(&v)
        })
        .collect::<serde_json::Result<_>>()?;
    rows.sort();
    write_jsonl(&path.join("entities.jsonl"), &rows)?;

    // ---- aliases.jsonl ----
    let mut rows: Vec<(String, String)> = aliases
        .iter()
        .map(|a| {
            serde_json::to_string(&WireAlias::from_model(a)).map(|s| (a.id.as_str().to_string(), s))
        })
        .collect::<serde_json::Result<_>>()?;
    rows.sort();
    let rows: Vec<String> = rows.into_iter().map(|(_, s)| s).collect();
    write_jsonl(&path.join("aliases.jsonl"), &rows)?;

    // ---- facts.jsonl ----
    let mut rows: Vec<(String, String)> = facts
        .iter()
        .map(|f| {
            serde_json::to_string(&WireFact::from_model(f)).map(|s| (f.id.as_str().to_string(), s))
        })
        .collect::<serde_json::Result<_>>()?;
    rows.sort();
    let rows: Vec<String> = rows.into_iter().map(|(_, s)| s).collect();
    write_jsonl(&path.join("facts.jsonl"), &rows)?;

    // ---- threads.jsonl ----
    let mut rows: Vec<(String, String)> = threads
        .iter()
        .map(|t| {
            serde_json::to_string(&WireThread::from_model(t))
                .map(|s| (t.id.as_str().to_string(), s))
        })
        .collect::<serde_json::Result<_>>()?;
    rows.sort();
    let rows: Vec<String> = rows.into_iter().map(|(_, s)| s).collect();
    write_jsonl(&path.join("threads.jsonl"), &rows)?;

    // ---- markers.jsonl ----
    let mut rows: Vec<(String, String)> = markers
        .iter()
        .map(|m| {
            serde_json::to_string(&WireMarker::from_model(m))
                .map(|s| (m.id.as_str().to_string(), s))
        })
        .collect::<serde_json::Result<_>>()?;
    rows.sort();
    let rows: Vec<String> = rows.into_iter().map(|(_, s)| s).collect();
    write_jsonl(&path.join("markers.jsonl"), &rows)?;

    // ---- plans/tree.jsonl ----
    fs::create_dir_all(path.join("plans"))?;
    let mut rows: Vec<(String, String)> = nodes
        .iter()
        .map(|n| {
            serde_json::to_string(&WireNode::from_model(n)).map(|s| (n.id.as_str().to_string(), s))
        })
        .collect::<serde_json::Result<_>>()?;
    rows.sort();
    let rows: Vec<String> = rows.into_iter().map(|(_, s)| s).collect();
    write_jsonl(&path.join("plans/tree.jsonl"), &rows)?;

    // ---- prose (scoped exports carry only genuinely visible chunks) ----
    for (s, text) in &prose_scenes {
        let mut scene_metadata = WireScene::from_model(s);
        if !scope.is_author() {
            scene_metadata.export_scope = Some(scope.clone());
        }
        let fm = serde_json::to_string(&scene_metadata)?;
        let body = format!("---\n{fm}\n---\n\n{text}");
        let p = path.join(scene_path(&s.position));
        if let Some(parent) = p.parent() {
            fs::create_dir_all(parent)?;
        }
        fs::write(&p, body).with_context(|| format!("writing {}", p.display()))?;
    }

    // ---- voice phases ----
    let mut by_entity: BTreeMap<&str, Vec<&byron_core::model::VoicePhase>> = BTreeMap::new();
    for p in &phases {
        by_entity.entry(p.entity.as_str()).or_default().push(p);
    }
    for (eid, plist) in by_entity {
        if !crate::wire::is_safe_id(eid) {
            bail!("entity id {eid:?} is not a safe file name");
        }
        let dir = path.join("style/voice").join(eid);
        fs::create_dir_all(&dir)?;
        let mut rows: Vec<WirePhase> = plist.iter().map(|p| WirePhase::from_model(p)).collect();
        rows.sort_by(|a, b| (&a.from, &a.id).cmp(&(&b.from, &b.id)));
        let yaml = serde_yaml::to_string(&rows)?;
        fs::write(dir.join("phases.yaml"), yaml)?;
        for p in plist {
            let pid = p.id.as_str();
            if !crate::wire::is_safe_id(pid) {
                bail!("phase id {pid:?} is not a safe file name");
            }
            // Gate every card string at non-Author scopes: any value equal
            // to the entity's raw canonical becomes the known-alias /
            // generic display name (Author archives stay verbatim).
            let card = if scope.is_author() {
                p.card.clone()
            } else {
                match card_display.get(p.entity.as_str()) {
                    Some(display) => gate_card(
                        &p.card,
                        entities
                            .iter()
                            .find(|e| e.id.as_str() == p.entity.as_str())
                            .map(|e| e.canonical.as_str())
                            .unwrap_or_default(),
                        display,
                    ),
                    None => p.card.clone(),
                }
            };
            let envelope = json!({
                "spec": "chara_card_v2",
                "spec_version": "2.0",
                "data": card,
                "extensions": {
                    "byron": {
                        "entity": p.entity.as_str(),
                        "phase": pid,
                        "from": pos_to_string(&p.from),
                        "until": p.until.as_ref().map(pos_to_string),
                        "exported_at_scope": scope_tag(scope),
                    }
                }
            });
            fs::write(
                dir.join(format!("{pid}.json")),
                serde_json::to_vec_pretty(&envelope)?,
            )?;
        }
    }

    // ---- derived kit artifacts (scoped records only) ----
    write_glossary(path, &entities, &aliases, &canonical_out)?;
    write_register(path, store, scope, &aliases)?;
    write_lorebook(path, &entities, &aliases, &facts, &canonical_out)?;

    // ---- byron.json (manifest; genericisation lexicon rides along) ----
    let mut extensions = serde_json::Map::new();
    extensions.insert("export_scope".to_string(), serde_json::to_value(scope)?);
    if !generic_names.is_empty() {
        extensions.insert(
            "generic_names".to_string(),
            serde_json::to_value(&generic_names)?,
        );
    }
    let manifest = CanonManifest {
        format: CANON_FORMAT.to_string(),
        version: FORMAT_VERSION.to_string(),
        series: json!({}),
        extensions,
    };
    crate::manifest::write_canon_manifest(path, &manifest)?;

    // ---- private author lanes (never in a kit) ----
    if scope.is_author() {
        write_private_lanes(store, path)?;
    } else {
        let kit = json!({
            "scope": scope,
            "generator": GENERATOR,
        });
        fs::write(path.join("kit.json"), serde_json::to_vec_pretty(&kit)?)?;
    }

    store.record_kit(scope, None, Some(&path.to_string_lossy()))?;
    Ok(())
}

// ---------- derived artifacts ----------

fn write_glossary(
    path: &Path,
    entities: &[Entity],
    aliases: &[byron_core::model::Alias],
    canonical_out: &BTreeMap<String, String>,
) -> Result<()> {
    let mut body = String::new();
    let mut sorted: Vec<&Entity> = entities.iter().collect();
    sorted.sort_by(|a, b| a.id.as_str().cmp(b.id.as_str()));
    for e in sorted {
        let mut terms: Vec<String> = aliases
            .iter()
            .filter(|a| a.entity == e.id)
            .map(|a| a.name.clone())
            .collect();
        if let Some(c) = canonical_out.get(e.id.as_str()) {
            terms.push(c.clone());
        }
        terms.sort();
        terms.dedup();
        if terms.is_empty() {
            continue;
        }
        body.push_str(&format!(
            "    <termEntry id=\"{}\">\n      <descrip type=\"definition\">{}</descrip>\n      \
             <langSet xml:lang=\"en\">\n",
            xml_escape(e.id.as_str()),
            xml_escape(kind_str(e.kind))
        ));
        for t in &terms {
            body.push_str(&format!(
                "        <tig><term>{}</term></tig>\n",
                xml_escape(t)
            ));
        }
        body.push_str("      </langSet>\n    </termEntry>\n");
    }
    let doc = format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n\
         <martif type=\"TBX\" xml:lang=\"en\">\n\
         <martifHeader>\n  <fileDesc>\n    <titleStmt><title>Byron glossary</title></titleStmt>\n\
         \x20   <sourceDesc><p>{GENERATOR}</p></sourceDesc>\n  </fileDesc>\n</martifHeader>\n\
         <text><body>\n{body}</body></text>\n</martif>\n"
    );
    fs::write(path.join("glossary.tbx"), doc)
        .with_context(|| format!("writing {}", path.join("glossary.tbx").display()))
}

fn write_register(
    path: &Path,
    store: &Store,
    scope: &Scope,
    aliases: &[byron_core::model::Alias],
) -> Result<()> {
    let mut by_entity: BTreeMap<&str, Vec<&byron_core::model::Alias>> = BTreeMap::new();
    for a in aliases {
        by_entity.entry(a.entity.as_str()).or_default().push(a);
    }
    let derived = byron_core::register::derive_register_rules(store, scope)?;
    let mut rel_by_entity: BTreeMap<&str, Vec<&byron_core::register::RegisterRule>> =
        BTreeMap::new();
    for rule in &derived {
        if rule.source_fact.is_some() {
            rel_by_entity
                .entry(rule.entity.as_str())
                .or_default()
                .push(rule);
        }
    }
    let all_entities: std::collections::BTreeSet<&str> = by_entity
        .keys()
        .copied()
        .chain(rel_by_entity.keys().copied())
        .collect();
    let mut out: Vec<serde_json::Value> = Vec::new();
    for eid in all_entities {
        let mut terms: Vec<serde_json::Value> = by_entity
            .get(eid)
            .into_iter()
            .flat_map(|list| list.iter())
            .map(|a| {
                json!({
                    "name": a.name,
                    "register": a.register,
                    "known_from": pos_to_string(&a.known_from),
                })
            })
            .collect();
        terms.sort_by(|a, b| a["name"].as_str().cmp(&b["name"].as_str()));
        let relationship_rules: Vec<serde_json::Value> = rel_by_entity
            .get(eid)
            .into_iter()
            .flat_map(|list| list.iter())
            .map(|r| {
                json!({
                    "register": r.register,
                    "addressee": r.addressee.as_ref().map(|e| e.as_str()),
                    "from": pos_to_string(&r.from),
                    "until": r.until.as_ref().map(pos_to_string),
                    "source_fact": r.source_fact.as_ref().map(|f| f.as_str()),
                })
            })
            .collect();
        let mut entry = json!({"entity": eid, "terms": terms});
        if !relationship_rules.is_empty() {
            entry["relationship_rules"] = json!(relationship_rules);
        }
        out.push(entry);
    }
    let yaml = serde_yaml::to_string(&out)?;
    fs::write(path.join("register.yaml"), yaml)
        .with_context(|| format!("writing {}", path.join("register.yaml").display()))
}

fn write_lorebook(
    path: &Path,
    entities: &[Entity],
    aliases: &[byron_core::model::Alias],
    facts: &[byron_core::model::Fact],
    canonical_out: &BTreeMap<String, String>,
) -> Result<()> {
    let mut entries = serde_json::Map::new();
    let mut sorted: Vec<&Entity> = entities.iter().collect();
    sorted.sort_by(|a, b| a.id.as_str().cmp(b.id.as_str()));
    for (uid, e) in sorted.into_iter().enumerate() {
        let uid = uid as u64;
        let display = canonical_out
            .get(e.id.as_str())
            .cloned()
            .unwrap_or_else(|| e.canonical.clone());
        let mut keys: Vec<String> = aliases
            .iter()
            .filter(|a| a.entity == e.id)
            .map(|a| a.name.clone())
            .collect();
        keys.push(display.clone());
        keys.sort();
        keys.dedup();
        let mut content = format!("{}: {}", kind_str(e.kind), display);
        for f in facts.iter().filter(|f| f.subject == e.id) {
            let object = match &f.object {
                byron_core::model::FactObject::Literal(l) => l.clone(),
                byron_core::model::FactObject::Entity(o) => canonical_out
                    .get(o.as_str())
                    .cloned()
                    .unwrap_or_else(|| o.0.clone()),
            };
            content.push_str(&format!("\n{}: {}", f.predicate, object));
            if !f.note.is_empty() {
                content.push_str(&format!("\nnote: {}", f.note));
            }
        }
        entries.insert(
            uid.to_string(),
            json!({
                "uid": uid,
                "key": keys,
                "keysecondary": [],
                "content": content,
                "comment": display,
                "constant": false,
                "selective": false,
                "enabled": true,
                "byron_entity": e.id.as_str(),
            }),
        );
    }
    let doc = json!({ "entries": entries, "generator": GENERATOR });
    fs::write(path.join("lorebook.json"), serde_json::to_vec_pretty(&doc)?)
        .with_context(|| format!("writing {}", path.join("lorebook.json").display()))
}

// ---------- private author lanes ----------

fn write_private_lanes(store: &Store, path: &Path) -> Result<()> {
    // Notebook captures with their stable ids and capture dates.
    let captures = store.notebook(&Scope::Author)?;
    let mut rows: Vec<(String, String)> = captures
        .iter()
        .map(|(id, body, created)| {
            serde_json::to_string(&WireNotebook {
                id: id.clone(),
                body: body.clone(),
                created_at: created.clone(),
            })
            .map(|s| (format!("{created}{id}"), s))
        })
        .collect::<serde_json::Result<_>>()?;
    rows.sort();
    let rows: Vec<String> = rows.into_iter().map(|(_, s)| s).collect();
    fs::create_dir_all(path.join("notebook"))?;
    write_jsonl(&path.join("notebook/captures.jsonl"), &rows)?;

    // Review proposals of EVERY status (archived ones still carry notes).
    let records = store.proposal_records(&Scope::Author)?;
    let mut rows: Vec<(String, String)> = records
        .iter()
        .map(|r| {
            serde_json::to_string(r).map(|s| (format!("{}{}", r.created_at, r.id.as_str()), s))
        })
        .collect::<serde_json::Result<_>>()?;
    rows.sort();
    let rows: Vec<String> = rows.into_iter().map(|(_, s)| s).collect();
    fs::create_dir_all(path.join("review"))?;
    write_jsonl(&path.join("review/proposals.jsonl"), &rows)?;
    Ok(())
}
