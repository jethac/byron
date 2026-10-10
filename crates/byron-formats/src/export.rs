//! Export a scoped view of the store into a `.byron` interchange folder
//! (TDD §5). JSONL rows are sorted by id for stable structural diffs; prose
//! is Markdown with single-line JSON front matter; voice phases are
//! SillyTavern V2 card envelopes. Non-Author scopes additionally gate
//! entity canonical names (a canonical can itself be a spoiler, TDD §3.2).

use anyhow::{bail, Context, Result};
use serde_json::json;
use std::collections::BTreeMap;
use std::fs;
use std::path::Path;

use byron_core::model::Entity;
use byron_core::scope::kind_str;
use byron_core::{Scope, Store};

use crate::manifest::{CanonManifest, CANON_FORMAT, FORMAT_VERSION};
use crate::wire::{
    pos_to_string, scope_tag, WireAlias, WireFact, WireMarker, WireNode, WirePhase, WireScene,
    WireThread,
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
    fs::create_dir_all(path).with_context(|| format!("creating {}", path.display()))?;

    // ---- gather through the scope (the store applies every predicate) ----
    let entities = store.entities(scope, None)?;
    let aliases = store.aliases(scope, None)?;
    let facts = store.facts(scope, None, None)?;
    let threads = store.threads(scope, true)?;
    let markers = store.markers(scope, None)?;
    let nodes = store.nodes(scope, None)?;
    let phases = store.phases(scope, None)?;
    let mut scenes = store.scenes(scope)?;
    scenes.sort_by_key(|s| (s.position, s.id.0.clone()));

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

    // ---- prose ----
    for s in &scenes {
        let fm = serde_json::to_string(&WireScene::from_model(s))?;
        let body = format!("---\n{fm}\n---\n\n{}", s.text);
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
            let envelope = json!({
                "spec": "chara_card_v2",
                "spec_version": "2.0",
                "data": p.card,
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

    // ---- byron.json (manifest; genericisation lexicon rides along) ----
    let mut extensions = serde_json::Map::new();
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

    // ---- kit.json (kits only; author backups carry no kit manifest) ----
    if !scope.is_author() {
        let kit = json!({
            "scope": scope,
            "generator": GENERATOR,
        });
        fs::write(path.join("kit.json"), serde_json::to_vec_pretty(&kit)?)?;
    }

    store.record_kit(scope, None, Some(&path.to_string_lossy()))?;
    Ok(())
}
