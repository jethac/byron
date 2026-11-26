//! Plottr `.pltr` JSON import and export (B-06, #78).
//!
//! Maps Plottr's timeline model onto Byron:
//! - `beats` (ordered chapters/timeline columns) -> top-level chapter [`PlanNode`]s
//! - `lines` (plotlines / arcs) -> [`Thread`]s
//! - `cards` (outline cards placed at `(lineId, beatId)`) -> child [`PlanNode`]s
//!   under their beat's chapter node (linked to their plotline [`Thread`]!) plus
//!   optional positioned [`Scene`]s
//! - `characters` and `places` -> Byron [`Entity`]s + `Confidence::Proposed`
//!   facts (`Provenance::Imported`).
//!
//! Exporting reconstructs a valid `.pltr` JSON document from Byron's plan
//! tree, threads, scenes, and entities for clean round-trip tests.

use anyhow::{bail, Context, Result};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::Path;

use byron_core::chunker;
use byron_core::ids::{EntityId, FactId, NodeId, SceneId, ThreadId};
use byron_core::model::{
    Confidence, Entity, EntityKind, Fact, FactObject, NodeStatus, PlanNode, Provenance, Scene,
    SceneStatus, Thread, ThreadStatus,
};
use byron_core::{Error as CoreError, Position, Scope, Store};

use crate::cards::read_bounded_file;

/// Result of importing a Plottr `.pltr` project file.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PlottrImportReport {
    pub beats: usize,
    pub lines: usize,
    pub cards: usize,
    pub scenes: usize,
    pub entities: usize,
    pub proposed_facts: usize,
}

#[derive(Debug)]
struct PltrBeat {
    id: String,
    title: String,
    position: i64,
}

#[derive(Debug)]
struct PltrLine {
    id: String,
    title: String,
    position: i64,
}

#[derive(Debug)]
struct PltrCard {
    id: String,
    title: String,
    description: String,
    beat_id: String,
    line_id: String,
    position_in_beat: i64,
}

/// Import a Plottr `.pltr` JSON file into `store` atomically.
pub fn import_plottr(store: &Store, path: &Path) -> Result<PlottrImportReport> {
    let bytes = read_bounded_file(path)?;
    let val: Value = serde_json::from_slice(&bytes)
        .with_context(|| format!("parsing Plottr JSON {}", path.display()))?;
    let source = path
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| "project.pltr".to_string());
    import_plottr_value(store, &val, &source)
}

/// Import a Plottr JSON `Value` into `store` atomically.
pub fn import_plottr_value(store: &Store, val: &Value, source: &str) -> Result<PlottrImportReport> {
    let Some(obj) = val.as_object() else {
        bail!("Plottr .pltr file must be a JSON object");
    };
    // Namespace imported IDs by a canonical payload fingerprint independent of
    // filename so distinct `outline.pltr` files never collide or overwrite threads.
    let project_fp = derived_id("fp", &canonical_json(val));

    // Parse beats (either top-level array `beats` or nested `beats.1` / `beats.{bookId}` map).
    let mut beats = parse_beats(obj.get("beats"));
    beats.sort_by(|a, b| (a.position, &a.id).cmp(&(b.position, &b.id)));

    let mut lines = parse_lines(obj.get("lines"));
    lines.sort_by(|a, b| (a.position, &a.id).cmp(&(b.position, &b.id)));

    let mut cards = parse_cards(obj.get("cards"));
    cards.sort_by(|a, b| (a.position_in_beat, &a.id).cmp(&(b.position_in_beat, &b.id)));

    let mut entities: Vec<Entity> = Vec::new();
    let mut facts: Vec<Fact> = Vec::new();
    let at_start = Position::new(1, 1, 1);

    let mut parse_cast = |key: &str, kind: EntityKind| {
        if let Some(arr) = obj.get(key).and_then(Value::as_array) {
            for item in arr {
                let Some(m) = item.as_object() else { continue };
                let name = m
                    .get("name")
                    .and_then(Value::as_str)
                    .map(str::trim)
                    .unwrap_or("");
                if name.is_empty() {
                    continue;
                }
                let raw_id = val_id(m.get("id"));
                let desc = extract_plottr_text(m.get("description"));
                let notes = extract_plottr_text(m.get("notes"));
                let eid = EntityId::from_string(derived_id(
                    "ent",
                    &format!("pltr\u{1f}{project_fp}\u{1f}{key}\u{1f}{raw_id}\u{1f}{name}"),
                ));
                entities.push(Entity {
                    id: eid.clone(),
                    kind,
                    canonical: name.to_string(),
                    notes,
                });
                if !desc.trim().is_empty() {
                    facts.push(Fact {
                        id: FactId::from_string(derived_id(
                            "fact",
                            &format!("pltr_desc\u{1f}{project_fp}\u{1f}{eid}"),
                        )),
                        subject: eid,
                        predicate: "description".to_string(),
                        object: FactObject::Literal(desc.trim().to_string()),
                        true_from: at_start,
                        true_until: None,
                        revealed_at: at_start,
                        known_by: Vec::new(),
                        provenance: Provenance::Imported {
                            source: source.to_string(),
                        },
                        confidence: Confidence::Proposed,
                        note: format!("Plottr {key} id={raw_id}"),
                        when: None,
                    });
                }
            }
        }
    };
    parse_cast("characters", EntityKind::Character);
    parse_cast("places", EntityKind::Place);

    if beats.is_empty() && cards.is_empty() && lines.is_empty() && entities.is_empty() {
        bail!("Plottr file has no beats, lines, cards, or cast");
    }

    // Determine next chapter number so Plottr beats never collide with existing chapters.
    let mut base_chapter: u32 = 0;
    let mut occupied_scenes: HashSet<Position> = HashSet::new();
    for s in store.scenes(&Scope::Author)? {
        if s.position.book == 1 {
            base_chapter = base_chapter.max(s.position.chapter);
        }
        occupied_scenes.insert(s.position);
    }

    // Map each beat to a chapter ordinal and PlanNode.
    let mut beat_to_chapter: HashMap<String, (u32, NodeId)> = HashMap::new();
    let mut plan_nodes: Vec<PlanNode> = Vec::new();
    let mut chapter_cursor = base_chapter;
    for (idx, beat) in beats.iter().enumerate() {
        chapter_cursor += 1;
        let ch = chapter_cursor;
        let nid = NodeId::from_string(derived_id(
            "node",
            &format!("pltr_beat\u{1f}{project_fp}\u{1f}{}\u{1f}{idx}", beat.id),
        ));
        beat_to_chapter.insert(beat.id.clone(), (ch, nid.clone()));
        plan_nodes.push(PlanNode {
            id: nid,
            parent: None,
            order: idx as u32,
            label: if beat.title.is_empty() {
                format!("Chapter {ch}")
            } else {
                beat.title.clone()
            },
            span: (Position::new(1, ch, 1), Some(Position::new(1, ch + 1, 1))),
            summary: String::new(),
            synopsis: None,
            synopsis_provenance: None,
            threads: Vec::new(),
            facts_to_establish: Vec::new(),
            facts_to_plant: Vec::new(),
            status: NodeStatus::Planned,
        });
    }

    // Map each Plottr plotline to a Byron Thread (opened at the earliest card's chapter, or chapter 1).
    let mut line_to_thread: HashMap<String, ThreadId> = HashMap::new();
    let mut threads: Vec<Thread> = Vec::new();
    for line in &lines {
        let tid = ThreadId::from_string(derived_id(
            "thr",
            &format!("pltr_line\u{1f}{project_fp}\u{1f}{}", line.id),
        ));
        line_to_thread.insert(line.id.clone(), tid.clone());
        let earliest_ch = cards
            .iter()
            .filter(|c| c.line_id == line.id)
            .filter_map(|c| beat_to_chapter.get(&c.beat_id).map(|(ch, _)| *ch))
            .min();
        let opened = earliest_ch
            .map(|ch| Position::new(1, ch, 1))
            .or_else(|| (!beats.is_empty()).then(|| Position::new(1, base_chapter + 1, 1)));
        threads.push(Thread {
            id: tid,
            title: if line.title.is_empty() {
                format!("Plotline {}", line.id)
            } else {
                line.title.clone()
            },
            status: if opened.is_some() {
                ThreadStatus::Open
            } else {
                ThreadStatus::Bunny
            },
            opened_at: opened,
            paid_at: None,
            max_gap: None,
            load_bearing: false,
            entities: Vec::new(),
            notes: format!("Imported from Plottr ({source})"),
        });
    }

    // Map outline cards into child PlanNodes under their beat + positioned Scenes.
    let mut per_beat_count: HashMap<u32, u16> = HashMap::new();
    let mut scenes: Vec<Scene> = Vec::new();
    for (idx, card) in cards.iter().enumerate() {
        let (ch, parent_id) = match beat_to_chapter.get(&card.beat_id) {
            Some((ch, pid)) => (*ch, Some(pid.clone())),
            None => {
                // Card references a beat not listed in `beats`: allocate a fallback chapter.
                let entry = beat_to_chapter
                    .entry(card.beat_id.clone())
                    .or_insert_with(|| {
                        chapter_cursor += 1;
                        let nid = NodeId::from_string(derived_id(
                            "node",
                            &format!("pltr_beat_fallback\u{1f}{project_fp}\u{1f}{}", card.beat_id),
                        ));
                        plan_nodes.push(PlanNode {
                            id: nid.clone(),
                            parent: None,
                            order: plan_nodes.len() as u32,
                            label: format!("Chapter {chapter_cursor}"),
                            span: (
                                Position::new(1, chapter_cursor, 1),
                                Some(Position::new(1, chapter_cursor + 1, 1)),
                            ),
                            summary: String::new(),
                            synopsis: None,
                            synopsis_provenance: None,
                            threads: Vec::new(),
                            facts_to_establish: Vec::new(),
                            facts_to_plant: Vec::new(),
                            status: NodeStatus::Planned,
                        });
                        (chapter_cursor, nid)
                    });
                (entry.0, Some(entry.1.clone()))
            }
        };

        let sc_no = per_beat_count.entry(ch).or_insert(0);
        *sc_no = sc_no
            .checked_add(1)
            .ok_or_else(|| anyhow::anyhow!("scene limit exceeded in chapter {ch}"))?;
        let pos = Position::new(1, ch, *sc_no);
        if occupied_scenes.contains(&pos) {
            bail!("scene position {pos} is already occupied");
        }
        let card_threads: Vec<ThreadId> = line_to_thread
            .get(&card.line_id)
            .cloned()
            .into_iter()
            .collect();
        let card_node_id = NodeId::from_string(derived_id(
            "node",
            &format!("pltr_card\u{1f}{project_fp}\u{1f}{}\u{1f}{idx}", card.id),
        ));
        plan_nodes.push(PlanNode {
            id: card_node_id,
            parent: parent_id,
            order: (*sc_no as u32).saturating_sub(1),
            label: card.title.clone(),
            span: (pos, Some(Position::new(1, ch, *sc_no + 1))),
            summary: card.description.clone(),
            synopsis: None,
            synopsis_provenance: None,
            threads: card_threads,
            facts_to_establish: Vec::new(),
            facts_to_plant: Vec::new(),
            status: NodeStatus::Planned,
        });
        scenes.push(Scene {
            id: SceneId::from_string(derived_id(
                "sc",
                &format!("pltr_scene\u{1f}{project_fp}\u{1f}{}\u{1f}{idx}", card.id),
            )),
            position: pos,
            title: card.title.clone(),
            text: card.description.clone(),
            status: SceneStatus::Planned,
        });
    }

    let report = PlottrImportReport {
        beats: beats.len(),
        lines: threads.len(),
        cards: cards.len(),
        scenes: scenes.len(),
        entities: entities.len(),
        proposed_facts: facts.len(),
    };

    store
        .atomic(|s| {
            let existing_threads: HashSet<String> = s
                .threads(&Scope::Author, true)?
                .into_iter()
                .map(|t| t.id.0)
                .collect();
            let existing_nodes: HashSet<String> = s
                .nodes(&Scope::Author, None)?
                .into_iter()
                .map(|n| n.id.0)
                .collect();
            for ent in &entities {
                if s.entity(&ent.id, &Scope::Author)?.is_none() {
                    s.upsert_entity(ent)?;
                }
            }
            for fact in &facts {
                if s.fact(&fact.id, &Scope::Author)?.is_none() {
                    s.insert_fact(fact)?;
                }
            }
            for thr in &threads {
                if !existing_threads.contains(&thr.id.0) {
                    s.upsert_thread(thr)?;
                }
            }
            for node in &plan_nodes {
                if !existing_nodes.contains(&node.id.0) {
                    s.insert_node(node)?;
                }
            }
            for sc in &scenes {
                s.upsert_scene(sc)?;
                chunker::rechunk_scene(s, sc)?;
            }
            Ok(())
        })
        .map_err(|e| match e {
            CoreError::Other(m) => anyhow::anyhow!("{m}"),
            other => anyhow::anyhow!("Plottr import failed: {other}"),
        })?;

    Ok(report)
}

/// Export the Author-scope project as a Plottr `.pltr` JSON value.
pub fn render_plottr_json(store: &Store, title: &str) -> Result<Value> {
    let nodes = store.nodes(&Scope::Author, None)?;
    let threads = store.threads(&Scope::Author, true)?;
    let entities = store.entities(&Scope::Author, None)?;
    let facts = store.facts(&Scope::Author, None, None)?;
    let mut scenes = store.scenes(&Scope::Author)?;
    scenes.sort_by_key(|s| (s.position, s.id.0.clone()));

    // Lines from threads (ensure at least one Main Plot line if none exist).
    let mut line_id_map: HashMap<String, usize> = HashMap::new();
    let mut lines_json = Vec::new();
    if threads.is_empty() {
        lines_json.push(json!({
            "id": 1,
            "title": "Main Plot",
            "color": "#4c9aff",
            "position": 0,
            "bookId": 1,
        }));
    } else {
        for (i, t) in threads.iter().enumerate() {
            let lid = i + 1;
            line_id_map.insert(t.id.as_str().to_string(), lid);
            lines_json.push(json!({
                "id": lid,
                "title": t.title,
                "color": "#4c9aff",
                "position": i,
                "bookId": 1,
            }));
        }
    }

    // Beats from top-level PlanNodes (or distinct chapters from scenes).
    let mut top_nodes: Vec<&PlanNode> = nodes.iter().filter(|n| n.parent.is_none()).collect();
    top_nodes.sort_by(|a, b| {
        (a.span.0, a.order, a.id.as_str()).cmp(&(b.span.0, b.order, b.id.as_str()))
    });

    let mut beat_id_by_node: HashMap<String, usize> = HashMap::new();
    let mut beat_id_by_chapter: BTreeMap<u32, usize> = BTreeMap::new();
    let mut beats_json = Vec::new();
    if !top_nodes.is_empty() {
        for (i, n) in top_nodes.iter().enumerate() {
            let bid = i + 1;
            beat_id_by_node.insert(n.id.as_str().to_string(), bid);
            beat_id_by_chapter.entry(n.span.0.chapter).or_insert(bid);
            beats_json.push(json!({
                "id": bid,
                "title": n.label,
                "position": i,
                "bookId": n.span.0.book,
            }));
        }
    }
    // Ensure every manuscript chapter also has a beat so standalone scenes are never dropped.
    for sc in &scenes {
        if let std::collections::btree_map::Entry::Vacant(e) =
            beat_id_by_chapter.entry(sc.position.chapter)
        {
            let bid = beats_json.len() + 1;
            e.insert(bid);
            beats_json.push(json!({
                "id": bid,
                "title": format!("Chapter {}", sc.position.chapter),
                "position": bid - 1,
                "bookId": sc.position.book,
            }));
        }
    }

    // Cards from child PlanNodes merged with matching manuscript scenes, PLUS
    // every remaining standalone manuscript scene so no prose is ever dropped.
    let mut child_nodes: Vec<&PlanNode> = nodes.iter().filter(|n| n.parent.is_some()).collect();
    child_nodes.sort_by(|a, b| {
        (a.span.0, a.order, a.id.as_str()).cmp(&(b.span.0, b.order, b.id.as_str()))
    });

    let scene_by_pos: HashMap<Position, &Scene> =
        scenes.iter().map(|sc| (sc.position, sc)).collect();
    let mut emitted_scenes: HashSet<String> = HashSet::new();
    let mut cards_json = Vec::new();
    let mut next_card_id = 1usize;

    for n in &child_nodes {
        let beat_id = n
            .parent
            .as_ref()
            .and_then(|p| beat_id_by_node.get(p.as_str()).copied())
            .or_else(|| beat_id_by_chapter.get(&n.span.0.chapter).copied())
            .unwrap_or(1);
        let line_id = n
            .threads
            .first()
            .and_then(|t| line_id_map.get(t.as_str()).copied())
            .unwrap_or(1);
        let matched_scene = scene_by_pos
            .get(&n.span.0)
            .copied()
            .filter(|sc| emitted_scenes.insert(sc.id.0.clone()));
        let desc = match matched_scene {
            Some(sc) if !sc.text.trim().is_empty() => sc.text.clone(),
            _ => {
                if !n.summary.is_empty() {
                    n.summary.clone()
                } else {
                    n.synopsis.clone().unwrap_or_default()
                }
            }
        };
        let title = if !n.label.is_empty() {
            n.label.clone()
        } else {
            matched_scene.map(|sc| sc.title.clone()).unwrap_or_default()
        };
        cards_json.push(json!({
            "id": next_card_id,
            "title": title,
            "description": desc,
            "beatId": beat_id,
            "lineId": line_id,
            "positionInBeat": n.order,
        }));
        next_card_id += 1;
    }

    for sc in &scenes {
        if emitted_scenes.contains(&sc.id.0) {
            continue;
        }
        let beat_id = beat_id_by_chapter
            .get(&sc.position.chapter)
            .copied()
            .unwrap_or(1);
        cards_json.push(json!({
            "id": next_card_id,
            "title": sc.title,
            "description": sc.text,
            "beatId": beat_id,
            "lineId": 1,
            "positionInBeat": sc.position.scene.saturating_sub(1),
        }));
        next_card_id += 1;
    }

    let first_desc = |eid: &EntityId| -> String {
        facts
            .iter()
            .find(|f| &f.subject == eid && f.predicate == "description")
            .and_then(|f| match &f.object {
                FactObject::Literal(s) => Some(s.clone()),
                FactObject::Entity(_) => None,
            })
            .unwrap_or_default()
    };

    let characters_json: Vec<Value> = entities
        .iter()
        .filter(|e| e.kind == EntityKind::Character)
        .enumerate()
        .map(|(i, e)| {
            json!({
                "id": i + 1,
                "name": e.canonical,
                "description": first_desc(&e.id),
                "notes": e.notes,
            })
        })
        .collect();

    let places_json: Vec<Value> = entities
        .iter()
        .filter(|e| e.kind == EntityKind::Place)
        .enumerate()
        .map(|(i, e)| {
            json!({
                "id": i + 1,
                "name": e.canonical,
                "description": first_desc(&e.id),
                "notes": e.notes,
            })
        })
        .collect();

    Ok(json!({
        "file": {
            "version": "2024.1",
            "generator": crate::export::GENERATOR,
        },
        "series": {
            "name": title,
        },
        "books": {
            "1": { "id": 1, "title": title }
        },
        "beats": beats_json,
        "lines": lines_json,
        "cards": cards_json,
        "characters": characters_json,
        "places": places_json,
    }))
}

fn parse_beats(val: Option<&Value>) -> Vec<PltrBeat> {
    let mut out = Vec::new();
    let collect_arr = |arr: &[Value], out: &mut Vec<PltrBeat>| {
        for (i, item) in arr.iter().enumerate() {
            let Some(m) = item.as_object() else { continue };
            out.push(PltrBeat {
                id: val_id(m.get("id")),
                title: m
                    .get("title")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .trim()
                    .to_string(),
                position: m
                    .get("position")
                    .and_then(Value::as_i64)
                    .unwrap_or(i as i64),
            });
        }
    };
    match val {
        Some(Value::Array(arr)) => collect_arr(arr, &mut out),
        Some(Value::Object(map)) => {
            // Plottr v2 nests beats by bookId: `{ "1": { "index": [...], "1": { ... } } }` or `{ "1": [...] }`
            for v in map.values() {
                match v {
                    Value::Array(arr) => collect_arr(arr, &mut out),
                    Value::Object(inner) => {
                        for item in inner.values() {
                            if let Some(m) = item.as_object() {
                                if m.contains_key("title") && m.contains_key("id") {
                                    out.push(PltrBeat {
                                        id: val_id(m.get("id")),
                                        title: m
                                            .get("title")
                                            .and_then(Value::as_str)
                                            .unwrap_or("")
                                            .trim()
                                            .to_string(),
                                        position: m
                                            .get("position")
                                            .and_then(Value::as_i64)
                                            .unwrap_or(out.len() as i64),
                                    });
                                }
                            }
                        }
                    }
                    _ => {}
                }
            }
        }
        _ => {}
    }
    out
}

fn parse_lines(val: Option<&Value>) -> Vec<PltrLine> {
    let mut out = Vec::new();
    let collect_arr = |arr: &[Value], out: &mut Vec<PltrLine>| {
        for (i, item) in arr.iter().enumerate() {
            let Some(m) = item.as_object() else { continue };
            out.push(PltrLine {
                id: val_id(m.get("id")),
                title: m
                    .get("title")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .trim()
                    .to_string(),
                position: m
                    .get("position")
                    .and_then(Value::as_i64)
                    .unwrap_or(i as i64),
            });
        }
    };
    match val {
        Some(Value::Array(arr)) => collect_arr(arr, &mut out),
        Some(Value::Object(map)) => {
            for v in map.values() {
                if let Value::Array(arr) = v {
                    collect_arr(arr, &mut out);
                }
            }
        }
        _ => {}
    }
    out
}

fn parse_cards(val: Option<&Value>) -> Vec<PltrCard> {
    let mut out = Vec::new();
    if let Some(Value::Array(arr)) = val {
        for (i, item) in arr.iter().enumerate() {
            let Some(m) = item.as_object() else { continue };
            out.push(PltrCard {
                id: val_id(m.get("id")),
                title: m
                    .get("title")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .trim()
                    .to_string(),
                description: extract_plottr_text(m.get("description")),
                beat_id: val_id(m.get("beatId").or_else(|| m.get("chapterId"))),
                line_id: val_id(m.get("lineId")),
                position_in_beat: m
                    .get("positionInBeat")
                    .or_else(|| m.get("positionWithinLine"))
                    .and_then(Value::as_i64)
                    .unwrap_or(i as i64),
            });
        }
    }
    out
}

/// Plottr stores descriptions/notes either as plain strings OR as Slate.js rich-text
/// arrays (`[{ "type": "paragraph", "children": [{ "text": "..." }] }]`).
fn extract_plottr_text(val: Option<&Value>) -> String {
    match val {
        Some(Value::String(s)) => s.clone(),
        Some(Value::Array(nodes)) => {
            let mut paras = Vec::new();
            for node in nodes {
                let mut line = String::new();
                collect_slate_text(node, &mut line);
                paras.push(line);
            }
            paras.join("\n\n")
        }
        _ => String::new(),
    }
}

fn collect_slate_text(v: &Value, out: &mut String) {
    if let Some(t) = v.get("text").and_then(Value::as_str) {
        out.push_str(t);
    }
    if let Some(children) = v.get("children").and_then(Value::as_array) {
        for c in children {
            collect_slate_text(c, out);
        }
    }
}

fn val_id(v: Option<&Value>) -> String {
    match v {
        Some(Value::String(s)) => s.clone(),
        Some(Value::Number(n)) => n.to_string(),
        _ => String::new(),
    }
}

fn canonical_json(v: &Value) -> String {
    fn write_canon(v: &Value, out: &mut String) {
        match v {
            Value::Null => out.push_str("null"),
            Value::Bool(b) => out.push_str(if *b { "true" } else { "false" }),
            Value::Number(n) => out.push_str(&n.to_string()),
            Value::String(s) => out.push_str(&serde_json::to_string(s).unwrap_or_default()),
            Value::Array(arr) => {
                out.push('[');
                for (i, item) in arr.iter().enumerate() {
                    if i > 0 {
                        out.push(',');
                    }
                    write_canon(item, out);
                }
                out.push(']');
            }
            Value::Object(map) => {
                out.push('{');
                let mut keys: Vec<&String> = map.keys().collect();
                keys.sort();
                for (i, k) in keys.iter().enumerate() {
                    if i > 0 {
                        out.push(',');
                    }
                    out.push_str(&serde_json::to_string(k).unwrap_or_default());
                    out.push(':');
                    write_canon(&map[*k], out);
                }
                out.push('}');
            }
        }
    }
    let mut out = String::new();
    write_canon(v, &mut out);
    out
}

fn derived_id(prefix: &str, seed: &str) -> String {
    let h = chunker::chunk_id_for(&SceneId::from_string("byron_formats_pltr"), 0, seed);
    format!("{prefix}_{}", h.as_str().trim_start_matches("ch_"))
}
