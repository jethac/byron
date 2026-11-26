//! Manuskript plain-file project folder import (B-06, #79).
//!
//! Imports Manuskript's directory-based plain-file layout:
//! - `outline/`: numbered chapter folders (`0-Chapter_One/folder.txt`,
//!   `0-Opening_Scene.md` / `.txt`) with `Key: Value` headers (`title:`,
//!   `summarySentence:`, `summaryFull:`, `notes:`) separated from scene prose
//!   by a blank line.
//! - `characters/`: plain-text character cards (`name:`, `motivation:`,
//!   `goal:`, `conflict:`, `epiphany:`, `summarySentence:`, `summaryFull:`,
//!   `notes:`) mapped to `EntityKind::Character` + `Confidence::Proposed`
//!   facts (`Provenance::Imported`).
//! - `world/`: world-building entries mapped to `EntityKind::Place`/`Concept`
//!   + `Confidence::Proposed` facts.
//! - `plots/`: plot files mapped to Byron `Thread`s.

use anyhow::{bail, Context, Result};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};

use byron_core::chunker;
use byron_core::ids::{EntityId, FactId, NodeId, SceneId, ThreadId};
use byron_core::model::{
    Confidence, Entity, EntityKind, Fact, FactObject, NodeStatus, PlanNode, Provenance, Scene,
    SceneStatus, Thread, ThreadStatus,
};
use byron_core::{Error as CoreError, Position, Scope, Store};

use crate::cards::read_bounded_file;

/// Result of importing a Manuskript project folder.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ManuskriptImportReport {
    pub chapters: usize,
    pub scenes: usize,
    pub characters: usize,
    pub world_entries: usize,
    pub plots: usize,
    pub proposed_facts: usize,
    pub plan_nodes: usize,
}

/// Import a Manuskript project folder into `store` atomically.
pub fn import_manuskript(store: &Store, dir: &Path) -> Result<ManuskriptImportReport> {
    if !dir.is_dir() {
        bail!(
            "Manuskript project directory {} does not exist",
            dir.display()
        );
    }
    let canon_root = fs::canonicalize(dir)
        .with_context(|| format!("resolving Manuskript directory {}", dir.display()))?;
    let source = dir
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| "manuskript".to_string());

    let mut base_chapter: u32 = 0;
    let mut occupied: HashSet<Position> = HashSet::new();
    for s in store.scenes(&Scope::Author)? {
        if s.position.book == 1 {
            base_chapter = base_chapter.max(s.position.chapter);
        }
        occupied.insert(s.position);
    }

    let mut scenes: Vec<Scene> = Vec::new();
    let mut plan_nodes: Vec<PlanNode> = Vec::new();
    let mut entities: Vec<Entity> = Vec::new();
    let mut facts: Vec<Fact> = Vec::new();
    let mut threads: Vec<Thread> = Vec::new();
    let mut ch_cursor = base_chapter;
    let mut chapters_count = 0usize;
    let mut characters_count = 0usize;
    let mut world_count = 0usize;
    let at_start = Position::new(1, 1, 1);

    // 1. Outline -> Chapters & Scenes
    let outline_dir = dir.join("outline");
    if safe_subdir(&canon_root, &outline_dir)? {
        let top_entries = sorted_dir_entries(&outline_dir)?;
        let mut loose_chapter: Option<(u32, u16)> = None;

        for (path, is_dir) in top_entries {
            if is_dir {
                ch_cursor += 1;
                let ch = ch_cursor;
                let folder_meta = path.join("folder.txt");
                let (ch_title, ch_syn, ch_notes) = if folder_meta.is_file() {
                    let text = read_utf8(&folder_meta)?;
                    let (headers, body) = parse_kv_document(&text);
                    let title = headers
                        .get("title")
                        .cloned()
                        .filter(|s| !s.is_empty())
                        .unwrap_or_else(|| clean_numbered_stem(&path));
                    let syn = headers
                        .get("summarysentence")
                        .or_else(|| headers.get("summaryfull"))
                        .cloned()
                        .filter(|s| !s.is_empty());
                    let notes = headers
                        .get("notes")
                        .cloned()
                        .filter(|s| !s.is_empty())
                        .or_else(|| (!body.trim().is_empty()).then(|| body.trim().to_string()));
                    (title, syn, notes)
                } else {
                    (clean_numbered_stem(&path), None, None)
                };

                let ch_node_id = NodeId::new();
                let mut sc_no: u16 = 0;
                collect_outline_scenes(
                    &path,
                    ch,
                    &ch_node_id,
                    &source,
                    &occupied,
                    &mut sc_no,
                    &mut scenes,
                    &mut plan_nodes,
                )?;
                if sc_no > 0 {
                    chapters_count += 1;
                    plan_nodes.push(PlanNode {
                        id: ch_node_id,
                        parent: None,
                        order: ch,
                        label: ch_title,
                        span: (Position::new(1, ch, 1), Some(Position::new(1, ch + 1, 1))),
                        summary: ch_notes.unwrap_or_default(),
                        synopsis: ch_syn,
                        synopsis_provenance: Some(Provenance::Imported {
                            source: source.clone(),
                        }),
                        threads: Vec::new(),
                        facts_to_establish: Vec::new(),
                        facts_to_plant: Vec::new(),
                        status: NodeStatus::Written,
                    });
                }
            } else if is_scene_file(&path) {
                let (ch, sc_no) = match &mut loose_chapter {
                    Some(pair) => pair,
                    None => {
                        ch_cursor += 1;
                        chapters_count += 1;
                        loose_chapter.insert((ch_cursor, 0))
                    }
                };
                *sc_no += 1;
                let pos = Position::new(1, *ch, *sc_no);
                if occupied.contains(&pos) {
                    bail!("scene position {pos} is already occupied");
                }
                let (scene, node) = read_manuskript_scene(&path, pos, None, &source)?;
                scenes.push(scene);
                if let Some(n) = node {
                    plan_nodes.push(n);
                }
            }
        }
    }

    // 2. Characters -> EntityKind::Character + Proposed facts
    let chars_dir = dir.join("characters");
    if safe_subdir(&canon_root, &chars_dir)? {
        for (path, is_dir) in sorted_dir_entries(&chars_dir)? {
            if is_dir || !is_text_like(&path) {
                continue;
            }
            let text = read_utf8(&path)?;
            let (headers, body) = parse_kv_document(&text);
            let name = headers
                .get("name")
                .or_else(|| headers.get("title"))
                .cloned()
                .filter(|s| !s.is_empty())
                .unwrap_or_else(|| clean_numbered_stem(&path));
            let eid = EntityId::from_string(derived_id(
                "ent",
                &format!("msk_char\u{1f}{source}\u{1f}{name}"),
            ));
            let notes = headers
                .get("notes")
                .cloned()
                .filter(|s| !s.is_empty())
                .unwrap_or_else(|| body.trim().to_string());
            entities.push(Entity {
                id: eid.clone(),
                kind: EntityKind::Character,
                canonical: name.clone(),
                notes,
            });
            characters_count += 1;

            for (key, pred) in [
                ("motivation", "motivation"),
                ("goal", "goal"),
                ("conflict", "conflict"),
                ("epiphany", "epiphany"),
                ("summarysentence", "summary"),
                ("summaryfull", "background"),
            ] {
                if let Some(val) = headers.get(key).filter(|v| !v.trim().is_empty()) {
                    facts.push(Fact {
                        id: FactId::from_string(derived_id(
                            "fact",
                            &format!("msk_char_fact\u{1f}{source}\u{1f}{eid}\u{1f}{pred}"),
                        )),
                        subject: eid.clone(),
                        predicate: pred.to_string(),
                        object: FactObject::Literal(val.trim().to_string()),
                        true_from: at_start,
                        true_until: None,
                        revealed_at: at_start,
                        known_by: Vec::new(),
                        provenance: Provenance::Imported {
                            source: source.clone(),
                        },
                        confidence: Confidence::Proposed,
                        note: format!("Manuskript character field `{key}`"),
                        when: None,
                    });
                }
            }
        }
    }

    // 3. World -> EntityKind::Place / Concept + Proposed facts
    let world_dir = dir.join("world");
    if safe_subdir(&canon_root, &world_dir)? {
        for (path, is_dir) in sorted_dir_entries(&world_dir)? {
            if is_dir || !is_text_like(&path) {
                continue;
            }
            let text = read_utf8(&path)?;
            let (headers, body) = parse_kv_document(&text);
            let name = headers
                .get("name")
                .or_else(|| headers.get("title"))
                .cloned()
                .filter(|s| !s.is_empty())
                .unwrap_or_else(|| clean_numbered_stem(&path));
            let eid = EntityId::from_string(derived_id(
                "ent",
                &format!("msk_world\u{1f}{source}\u{1f}{name}"),
            ));
            let desc = headers
                .get("description")
                .cloned()
                .filter(|s| !s.is_empty())
                .unwrap_or_else(|| body.trim().to_string());
            entities.push(Entity {
                id: eid.clone(),
                kind: EntityKind::Place,
                canonical: name,
                notes: headers.get("notes").cloned().unwrap_or_default(),
            });
            world_count += 1;
            if !desc.trim().is_empty() {
                facts.push(Fact {
                    id: FactId::from_string(derived_id(
                        "fact",
                        &format!("msk_world_fact\u{1f}{source}\u{1f}{eid}"),
                    )),
                    subject: eid,
                    predicate: "description".to_string(),
                    object: FactObject::Literal(desc.trim().to_string()),
                    true_from: at_start,
                    true_until: None,
                    revealed_at: at_start,
                    known_by: Vec::new(),
                    provenance: Provenance::Imported {
                        source: source.clone(),
                    },
                    confidence: Confidence::Proposed,
                    note: "Manuskript world entry".to_string(),
                    when: None,
                });
            }
        }
    }

    // 4. Plots -> Threads
    let plots_dir = dir.join("plots");
    if safe_subdir(&canon_root, &plots_dir)? {
        for (path, is_dir) in sorted_dir_entries(&plots_dir)? {
            if is_dir || !is_text_like(&path) {
                continue;
            }
            let text = read_utf8(&path)?;
            let (headers, body) = parse_kv_document(&text);
            let title = headers
                .get("name")
                .or_else(|| headers.get("title"))
                .cloned()
                .filter(|s| !s.is_empty())
                .unwrap_or_else(|| clean_numbered_stem(&path));
            let desc = headers
                .get("description")
                .cloned()
                .filter(|s| !s.is_empty())
                .unwrap_or_else(|| body.trim().to_string());
            threads.push(Thread {
                id: ThreadId::from_string(derived_id(
                    "thr",
                    &format!("msk_plot\u{1f}{source}\u{1f}{title}"),
                )),
                title,
                status: ThreadStatus::Bunny,
                opened_at: None,
                paid_at: None,
                max_gap: None,
                load_bearing: false,
                entities: Vec::new(),
                notes: desc,
            });
        }
    }

    if scenes.is_empty() && entities.is_empty() && threads.is_empty() {
        bail!(
            "Manuskript directory {} contains no outline scenes, characters, world entries, or plots",
            dir.display()
        );
    }

    // Ensure parent PlanNodes are inserted BEFORE children.
    plan_nodes.sort_by_key(|n| usize::from(n.parent.is_some()));

    let report = ManuskriptImportReport {
        chapters: chapters_count,
        scenes: scenes.len(),
        characters: characters_count,
        world_entries: world_count,
        plots: threads.len(),
        proposed_facts: facts.len(),
        plan_nodes: plan_nodes.len(),
    };

    store
        .atomic(|s| {
            for ent in &entities {
                s.upsert_entity(ent)?;
            }
            for fact in &facts {
                if s.fact(&fact.id, &Scope::Author)?.is_none() {
                    s.insert_fact(fact)?;
                }
            }
            for thr in &threads {
                s.upsert_thread(thr)?;
            }
            for sc in &scenes {
                s.upsert_scene(sc)?;
                chunker::rechunk_scene(s, sc)?;
            }
            for node in &plan_nodes {
                s.insert_node(node)?;
            }
            Ok(())
        })
        .map_err(|e| match e {
            CoreError::Other(m) => anyhow::anyhow!("{m}"),
            other => anyhow::anyhow!("Manuskript import failed: {other}"),
        })?;

    Ok(report)
}

#[allow(clippy::too_many_arguments)]
fn collect_outline_scenes(
    dir: &Path,
    chapter: u32,
    parent_node: &NodeId,
    source: &str,
    occupied: &HashSet<Position>,
    sc_no: &mut u16,
    scenes: &mut Vec<Scene>,
    plan_nodes: &mut Vec<PlanNode>,
) -> Result<()> {
    for (path, is_dir) in sorted_dir_entries(dir)? {
        if is_dir {
            collect_outline_scenes(
                &path,
                chapter,
                parent_node,
                source,
                occupied,
                sc_no,
                scenes,
                plan_nodes,
            )?;
        } else if is_scene_file(&path) {
            *sc_no = sc_no
                .checked_add(1)
                .ok_or_else(|| anyhow::anyhow!("scene limit exceeded"))?;
            let pos = Position::new(1, chapter, *sc_no);
            if occupied.contains(&pos) {
                bail!("scene position {pos} is already occupied");
            }
            let (scene, node) =
                read_manuskript_scene(&path, pos, Some(parent_node.clone()), source)?;
            scenes.push(scene);
            if let Some(n) = node {
                plan_nodes.push(n);
            }
        }
    }
    Ok(())
}

fn read_manuskript_scene(
    path: &Path,
    pos: Position,
    parent: Option<NodeId>,
    source: &str,
) -> Result<(Scene, Option<PlanNode>)> {
    let raw = read_utf8(path)?;
    let (headers, body) = parse_kv_document(&raw);
    let title = headers
        .get("title")
        .cloned()
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| clean_numbered_stem(path));
    let synopsis = headers
        .get("summarysentence")
        .or_else(|| headers.get("summaryfull"))
        .cloned()
        .filter(|s| !s.is_empty());
    let notes = headers
        .get("notes")
        .cloned()
        .filter(|s| !s.is_empty())
        .unwrap_or_default();

    let scene = Scene {
        id: SceneId::new(),
        position: pos,
        title: title.clone(),
        text: body,
        status: SceneStatus::Written,
    };
    let node = if synopsis.is_some() || !notes.is_empty() {
        Some(PlanNode {
            id: NodeId::new(),
            parent,
            order: pos.scene as u32,
            label: title,
            span: (
                pos,
                Some(Position::new(pos.book, pos.chapter, pos.scene + 1)),
            ),
            summary: notes,
            synopsis,
            synopsis_provenance: Some(Provenance::Imported {
                source: source.to_string(),
            }),
            threads: Vec::new(),
            facts_to_establish: Vec::new(),
            facts_to_plant: Vec::new(),
            status: NodeStatus::Written,
        })
    } else {
        None
    };
    Ok((scene, node))
}

fn safe_subdir(canon_root: &Path, sub: &Path) -> Result<bool> {
    let meta = match fs::symlink_metadata(sub) {
        Ok(m) => m,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(false),
        Err(e) => return Err(e).with_context(|| format!("inspecting {}", sub.display())),
    };
    if meta.file_type().is_symlink() {
        bail!(
            "{} is a symlink; Manuskript projects must not contain symlinks",
            sub.display()
        );
    }
    if !meta.is_dir() {
        return Ok(false);
    }
    let canon = fs::canonicalize(sub).with_context(|| format!("resolving {}", sub.display()))?;
    if !canon.starts_with(canon_root) {
        bail!(
            "{} resolves outside the Manuskript project directory",
            sub.display()
        );
    }
    Ok(true)
}

fn sorted_dir_entries(dir: &Path) -> Result<Vec<(PathBuf, bool)>> {
    let mut items = Vec::new();
    for entry in fs::read_dir(dir).with_context(|| format!("reading {}", dir.display()))? {
        let entry = entry?;
        let ft = entry.file_type()?;
        if ft.is_symlink() {
            bail!(
                "{} is a symlink; Manuskript projects must not contain symlinks",
                entry.path().display()
            );
        }
        items.push((entry.path(), ft.is_dir()));
    }
    // Sort by numeric Manuskript prefix (`0-...`, `1-...`, `10-...`), then name.
    items.sort_by(|(a, _), (b, _)| {
        let key = |p: &Path| -> (u64, String) {
            let name = p
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_default();
            let prefix = name
                .split_once('-')
                .and_then(|(n, _)| n.parse::<u64>().ok())
                .unwrap_or(u64::MAX);
            (prefix, name)
        };
        key(a).cmp(&key(b))
    });
    Ok(items)
}

fn is_scene_file(path: &Path) -> bool {
    let name = path
        .file_name()
        .map(|n| n.to_string_lossy().to_ascii_lowercase())
        .unwrap_or_default();
    if name == "folder.txt" {
        return false;
    }
    is_text_like(path)
}

fn is_text_like(path: &Path) -> bool {
    path.extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| matches!(e.to_ascii_lowercase().as_str(), "md" | "txt"))
}

fn clean_numbered_stem(path: &Path) -> String {
    let stem = path
        .file_stem()
        .or_else(|| path.file_name())
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_default();
    let stripped = match stem.split_once('-') {
        Some((num, rest)) if !num.is_empty() && num.chars().all(|c| c.is_ascii_digit()) => rest,
        _ => &stem,
    };
    stripped.replace('_', " ").trim().to_string()
}

fn read_utf8(path: &Path) -> Result<String> {
    let bytes = read_bounded_file(path)?;
    String::from_utf8(bytes)
        .with_context(|| format!("{} is not valid UTF-8", path.display()))
        .map(|s| s.replace("\r\n", "\n"))
}

/// Parse Manuskript's `Key: Value` header block separated from the body by a
/// blank line. Multi-line values use leading spaces (`    continuation`).
/// If the file does not start with `Key: Value` headers, returns empty headers
/// and the entire text as the body.
fn parse_kv_document(input: &str) -> (BTreeMap<String, String>, String) {
    let lines: Vec<&str> = input.lines().collect();
    let mut headers: BTreeMap<String, String> = BTreeMap::new();
    let mut current_key: Option<String> = None;
    let mut idx = 0usize;

    while idx < lines.len() {
        let line = lines[idx];
        if line.trim().is_empty() {
            if headers.is_empty() {
                return (headers, input.to_string());
            }
            let body = lines[idx + 1..].join("\n");
            return (headers, body);
        }
        if (line.starts_with("    ") || line.starts_with('\t')) && current_key.is_some() {
            if let Some(k) = &current_key {
                let entry = headers.entry(k.clone()).or_default();
                if !entry.is_empty() {
                    entry.push('\n');
                }
                entry.push_str(line.trim());
            }
            idx += 1;
            continue;
        }
        if let Some((k, v)) = line.split_once(':') {
            let key = k.trim();
            if !key.is_empty()
                && key
                    .chars()
                    .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-')
            {
                let low = key.to_ascii_lowercase();
                headers.insert(low.clone(), v.trim().to_string());
                current_key = Some(low);
                idx += 1;
                continue;
            }
        }
        // Not a header block -> entire text is body.
        return (BTreeMap::new(), input.to_string());
    }
    (headers, String::new())
}

fn derived_id(prefix: &str, seed: &str) -> String {
    let h = chunker::chunk_id_for(&SceneId::from_string("byron_formats_msk"), 0, seed);
    format!("{prefix}_{}", h.as_str().trim_start_matches("ch_"))
}
