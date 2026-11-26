//! yWriter `.yw7` XML project import and export (B-06, #77).
//!
//! Imports `<YWRITER7>` XML:
//! - `<CHARACTERS>`, `<LOCATIONS>`, `<ITEMS>` -> Byron `Entity`s plus
//!   `Confidence::Proposed` facts (`Provenance::Imported`) for descriptions/bios.
//! - `<CHAPTERS>` + `<SCENES>` -> positioned Byron [`Scene`]s and matching
//!   [`PlanNode`]s preserving scene descriptions, goals, conflicts, outcomes,
//!   and notes.
//!
//! Exports Author-scope scenes and entities back to a valid `<YWRITER7>` XML
//! document that round-trips cleanly.

use anyhow::{bail, Context, Result};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::Path;

use byron_core::chunker;
use byron_core::ids::{EntityId, FactId, NodeId, SceneId};
use byron_core::model::{
    Confidence, Entity, EntityKind, Fact, FactObject, NodeStatus, PlanNode, Provenance, Scene,
    SceneStatus,
};
use byron_core::{Error as CoreError, Position, Scope, Store};

use crate::cards::read_bounded_file;
use crate::markdown::ensure_unique_positions;
use crate::xml_util::{escape_xml, parse_xml, XmlElement};

/// Result of importing a yWriter `.yw7` XML file.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct YWriterImportReport {
    pub chapters: usize,
    pub scenes: usize,
    pub entities: usize,
    pub proposed_facts: usize,
    pub plan_nodes: usize,
}

#[derive(Debug)]
struct YwScene {
    title: String,
    desc: String,
    content: String,
    notes: String,
    goal: String,
    conflict: String,
    outcome: String,
    status: SceneStatus,
}

/// Import a yWriter `.yw7` file into `store` atomically.
pub fn import_ywriter(store: &Store, path: &Path) -> Result<YWriterImportReport> {
    let bytes = read_bounded_file(path)?;
    let xml = String::from_utf8(bytes)
        .with_context(|| format!("{} is not valid UTF-8", path.display()))?;
    let source = path
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| "project.yw7".to_string());
    import_ywriter_xml(store, &xml, &source)
}

/// Import yWriter `.yw7` XML string into `store` atomically.
pub fn import_ywriter_xml(store: &Store, xml: &str, source: &str) -> Result<YWriterImportReport> {
    let root = parse_xml(xml).context("parsing yWriter .yw7 XML")?;
    if !root.tag.eq_ignore_ascii_case("YWRITER7") {
        bail!("expected <YWRITER7> root element, found <{}>", root.tag);
    }

    let mut base_chapter: u32 = 0;
    let mut occupied: HashSet<Position> = HashSet::new();
    for s in store.scenes(&Scope::Author)? {
        if s.position.book == 1 {
            base_chapter = base_chapter.max(s.position.chapter);
        }
        occupied.insert(s.position);
    }

    // Parse entities (Characters, Locations, Items).
    let mut entities: Vec<Entity> = Vec::new();
    let mut facts: Vec<Fact> = Vec::new();
    let at_start = Position::new(1, 1, 1);

    let mut parse_entity_section = |section_tag: &str, item_tag: &str, kind: EntityKind| {
        if let Some(sec) = find_child_ci(&root, section_tag) {
            for item in find_children_ci(sec, item_tag) {
                let raw_id = child_text_ci(item, "ID").unwrap_or_default();
                let title = child_text_ci(item, "Title")
                    .or_else(|| child_text_ci(item, "FullName"))
                    .unwrap_or_default();
                let name = title.trim().to_string();
                if name.is_empty() {
                    continue;
                }
                let desc = child_text_ci(item, "Desc").unwrap_or_default();
                let bio = child_text_ci(item, "Bio").unwrap_or_default();
                let notes = child_text_ci(item, "Notes").unwrap_or_default();
                let ent_id = derived_id(
                    "ent",
                    &format!("yw7\u{1f}{source}\u{1f}{section_tag}\u{1f}{raw_id}\u{1f}{name}"),
                );
                let entity_id = EntityId::from_string(ent_id);
                entities.push(Entity {
                    id: entity_id.clone(),
                    kind,
                    canonical: name.clone(),
                    notes: notes.trim().to_string(),
                });
                if !desc.trim().is_empty() {
                    facts.push(Fact {
                        id: FactId::from_string(derived_id(
                            "fact",
                            &format!("yw7_desc\u{1f}{source}\u{1f}{entity_id}"),
                        )),
                        subject: entity_id.clone(),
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
                        note: format!("yWriter {section_tag} ID={raw_id}"),
                        when: None,
                    });
                }
                if !bio.trim().is_empty() {
                    facts.push(Fact {
                        id: FactId::from_string(derived_id(
                            "fact",
                            &format!("yw7_bio\u{1f}{source}\u{1f}{entity_id}"),
                        )),
                        subject: entity_id,
                        predicate: "bio".to_string(),
                        object: FactObject::Literal(bio.trim().to_string()),
                        true_from: at_start,
                        true_until: None,
                        revealed_at: at_start,
                        known_by: Vec::new(),
                        provenance: Provenance::Imported {
                            source: source.to_string(),
                        },
                        confidence: Confidence::Proposed,
                        note: format!("yWriter {section_tag} ID={raw_id}"),
                        when: None,
                    });
                }
            }
        }
    };

    parse_entity_section("CHARACTERS", "CHARACTER", EntityKind::Character);
    parse_entity_section("LOCATIONS", "LOCATION", EntityKind::Place);
    parse_entity_section("ITEMS", "ITEM", EntityKind::Object);

    // Parse all <SCENES>/<SCENE> indexed by ID.
    let mut scene_map: HashMap<String, YwScene> = HashMap::new();
    let mut scene_order: Vec<String> = Vec::new();
    if let Some(sec) = find_child_ci(&root, "SCENES") {
        for sc in find_children_ci(sec, "SCENE") {
            let id = child_text_ci(sc, "ID")
                .unwrap_or_default()
                .trim()
                .to_string();
            if id.is_empty() {
                continue;
            }
            let status_code = child_text_ci(sc, "Status")
                .and_then(|s| s.trim().parse::<u32>().ok())
                .unwrap_or(2);
            let status = match status_code {
                1 => SceneStatus::Planned,
                2 => SceneStatus::Drafting,
                _ => SceneStatus::Written,
            };
            let content = child_text_ci(sc, "SceneContent")
                .unwrap_or_default()
                .replace("\r\n", "\n");
            scene_order.push(id.clone());
            scene_map.insert(
                id,
                YwScene {
                    title: child_text_ci(sc, "Title")
                        .unwrap_or_default()
                        .trim()
                        .to_string(),
                    desc: child_text_ci(sc, "Desc")
                        .unwrap_or_default()
                        .trim()
                        .to_string(),
                    content,
                    notes: child_text_ci(sc, "Notes")
                        .unwrap_or_default()
                        .trim()
                        .to_string(),
                    goal: child_text_ci(sc, "Goal")
                        .unwrap_or_default()
                        .trim()
                        .to_string(),
                    conflict: child_text_ci(sc, "Conflict")
                        .unwrap_or_default()
                        .trim()
                        .to_string(),
                    outcome: child_text_ci(sc, "Outcome")
                        .unwrap_or_default()
                        .trim()
                        .to_string(),
                    status,
                },
            );
        }
    }

    // Walk <CHAPTERS>/<CHAPTER> in document order.
    let mut staged_scenes: Vec<Scene> = Vec::new();
    let mut plan_nodes: Vec<PlanNode> = Vec::new();
    let mut ch_num = base_chapter;
    let mut used_scene_ids: HashSet<String> = HashSet::new();

    if let Some(ch_sec) = find_child_ci(&root, "CHAPTERS") {
        for ch in find_children_ci(ch_sec, "CHAPTER") {
            let mut sc_ids: Vec<String> = Vec::new();
            if let Some(sc_list) = find_child_ci(ch, "Scenes") {
                for sc_ref in find_children_ci(sc_list, "ScID") {
                    let sid = sc_ref.text_content().trim().to_string();
                    if !sid.is_empty() {
                        sc_ids.push(sid);
                    }
                }
            }
            if sc_ids.is_empty() {
                continue;
            }
            ch_num = ch_num
                .checked_add(1)
                .ok_or_else(|| anyhow::anyhow!("chapter limit exceeded"))?;
            let ch_title = child_text_ci(ch, "Title")
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty())
                .unwrap_or_else(|| format!("Chapter {ch_num}"));
            let ch_desc = child_text_ci(ch, "Desc")
                .unwrap_or_default()
                .trim()
                .to_string();
            let ch_node_id = NodeId::new();
            plan_nodes.push(PlanNode {
                id: ch_node_id.clone(),
                parent: None,
                order: ch_num,
                label: ch_title,
                span: (
                    Position::new(1, ch_num, 1),
                    Some(Position::new(1, ch_num + 1, 1)),
                ),
                summary: String::new(),
                synopsis: (!ch_desc.is_empty()).then_some(ch_desc),
                synopsis_provenance: Some(Provenance::Imported {
                    source: source.to_string(),
                }),
                threads: Vec::new(),
                facts_to_establish: Vec::new(),
                facts_to_plant: Vec::new(),
                status: NodeStatus::Written,
            });

            let mut sc_no: u16 = 0;
            for sid in sc_ids {
                let Some(yw) = scene_map.get(&sid) else {
                    continue;
                };
                used_scene_ids.insert(sid.clone());
                sc_no = sc_no
                    .checked_add(1)
                    .ok_or_else(|| anyhow::anyhow!("scene ordinal limit exceeded"))?;
                let pos = Position::new(1, ch_num, sc_no);
                if occupied.contains(&pos) {
                    bail!("scene position {pos} is already occupied");
                }
                staged_scenes.push(Scene {
                    id: SceneId::new(),
                    position: pos,
                    title: yw.title.clone(),
                    text: yw.content.clone(),
                    status: yw.status,
                });
                let mut summary_bits = Vec::new();
                if !yw.goal.is_empty() {
                    summary_bits.push(format!("Goal: {}", yw.goal));
                }
                if !yw.conflict.is_empty() {
                    summary_bits.push(format!("Conflict: {}", yw.conflict));
                }
                if !yw.outcome.is_empty() {
                    summary_bits.push(format!("Outcome: {}", yw.outcome));
                }
                if !yw.notes.is_empty() {
                    summary_bits.push(format!("Notes: {}", yw.notes));
                }
                if !yw.desc.is_empty() || !summary_bits.is_empty() {
                    plan_nodes.push(PlanNode {
                        id: NodeId::new(),
                        parent: Some(ch_node_id.clone()),
                        order: sc_no as u32,
                        label: yw.title.clone(),
                        span: (pos, Some(Position::new(1, ch_num, sc_no + 1))),
                        summary: summary_bits.join("\n"),
                        synopsis: (!yw.desc.is_empty()).then(|| yw.desc.clone()),
                        synopsis_provenance: (!yw.desc.is_empty()).then(|| Provenance::Imported {
                            source: source.to_string(),
                        }),
                        threads: Vec::new(),
                        facts_to_establish: Vec::new(),
                        facts_to_plant: Vec::new(),
                        status: NodeStatus::Written,
                    });
                }
            }
        }
    }

    // Fallback: if scenes existed without chapter links, import them in order.
    let unlinked: Vec<&String> = scene_order
        .iter()
        .filter(|id| !used_scene_ids.contains(*id))
        .collect();
    if !unlinked.is_empty() {
        ch_num += 1;
        let mut sc_no: u16 = 0;
        for sid in unlinked {
            if let Some(yw) = scene_map.get(sid) {
                sc_no += 1;
                let pos = Position::new(1, ch_num, sc_no);
                if occupied.contains(&pos) {
                    bail!("scene position {pos} is already occupied");
                }
                staged_scenes.push(Scene {
                    id: SceneId::new(),
                    position: pos,
                    title: yw.title.clone(),
                    text: yw.content.clone(),
                    status: yw.status,
                });
            }
        }
    }

    if staged_scenes.is_empty() && entities.is_empty() {
        bail!("yWriter file contains no scenes or entities");
    }

    let chapters_imported = staged_scenes
        .iter()
        .map(|s| s.position.chapter)
        .collect::<HashSet<_>>()
        .len();
    let report = YWriterImportReport {
        chapters: chapters_imported,
        scenes: staged_scenes.len(),
        entities: entities.len(),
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
            for sc in &staged_scenes {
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
            other => anyhow::anyhow!("yWriter import failed: {other}"),
        })?;

    Ok(report)
}

/// Export the Author-scope project as a yWriter 7 (`.yw7`) XML string.
pub fn render_ywriter_xml(store: &Store, title: &str) -> Result<String> {
    let mut scenes = store.scenes(&Scope::Author)?;
    scenes.sort_by_key(|s| (s.position, s.id.0.clone()));
    ensure_unique_positions(&scenes)?;
    let entities = store.entities(&Scope::Author, None)?;
    let facts = store.facts(&Scope::Author, None, None)?;
    let nodes = store.nodes(&Scope::Author, None)?;

    let mut out = String::new();
    out.push_str("<?xml version=\"1.0\" encoding=\"utf-8\"?>\n<YWRITER7>\n");
    out.push_str(&format!(
        "  <PROJECT>\n    <Ver>7</Ver>\n    <Title>{}</Title>\n  </PROJECT>\n",
        escape_xml(title)
    ));

    // Locations (Place entities)
    out.push_str("  <LOCATIONS>\n");
    for (idx, ent) in entities
        .iter()
        .filter(|e| e.kind == EntityKind::Place)
        .enumerate()
    {
        let desc = first_fact_literal(&facts, &ent.id, "description");
        out.push_str(&format!(
            "    <LOCATION>\n      <ID>{}</ID>\n      <Title>{}</Title>\n      <Desc>{}</Desc>\n      <Notes>{}</Notes>\n    </LOCATION>\n",
            idx + 1,
            escape_xml(&ent.canonical),
            escape_xml(&desc),
            escape_xml(&ent.notes),
        ));
    }
    out.push_str("  </LOCATIONS>\n");

    // Items (Object entities)
    out.push_str("  <ITEMS>\n");
    for (idx, ent) in entities
        .iter()
        .filter(|e| e.kind == EntityKind::Object)
        .enumerate()
    {
        let desc = first_fact_literal(&facts, &ent.id, "description");
        out.push_str(&format!(
            "    <ITEM>\n      <ID>{}</ID>\n      <Title>{}</Title>\n      <Desc>{}</Desc>\n      <Notes>{}</Notes>\n    </ITEM>\n",
            idx + 1,
            escape_xml(&ent.canonical),
            escape_xml(&desc),
            escape_xml(&ent.notes),
        ));
    }
    out.push_str("  </ITEMS>\n");

    // Characters
    out.push_str("  <CHARACTERS>\n");
    for (idx, ent) in entities
        .iter()
        .filter(|e| e.kind == EntityKind::Character)
        .enumerate()
    {
        let desc = first_fact_literal(&facts, &ent.id, "description");
        let bio = first_fact_literal(&facts, &ent.id, "bio");
        out.push_str(&format!(
            "    <CHARACTER>\n      <ID>{}</ID>\n      <Title>{}</Title>\n      <FullName>{}</FullName>\n      <Desc>{}</Desc>\n      <Bio>{}</Bio>\n      <Notes>{}</Notes>\n    </CHARACTER>\n",
            idx + 1,
            escape_xml(&ent.canonical),
            escape_xml(&ent.canonical),
            escape_xml(&desc),
            escape_xml(&bio),
            escape_xml(&ent.notes),
        ));
    }
    out.push_str("  </CHARACTERS>\n");

    // Scenes + Chapter groupings
    let mut by_chapter: BTreeMap<(u16, u32), Vec<(usize, &Scene)>> = BTreeMap::new();
    out.push_str("  <SCENES>\n");
    for (idx, sc) in scenes.iter().enumerate() {
        let sc_id = idx + 1;
        by_chapter
            .entry((sc.position.book, sc.position.chapter))
            .or_default()
            .push((sc_id, sc));
        let status_num = match sc.status {
            SceneStatus::Planned => 1,
            SceneStatus::Drafting => 2,
            SceneStatus::Written => 4,
        };
        let matching_node = nodes
            .iter()
            .find(|n| n.span.0 == sc.position && n.label == sc.title);
        let desc = matching_node
            .and_then(|n| n.synopsis.as_deref())
            .unwrap_or("");
        let notes = matching_node.map(|n| n.summary.as_str()).unwrap_or("");
        out.push_str(&format!(
            "    <SCENE>\n      <ID>{sc_id}</ID>\n      <Title>{}</Title>\n      <Desc>{}</Desc>\n      <Notes>{}</Notes>\n      <Status>{status_num}</Status>\n      <SceneContent>{}</SceneContent>\n    </SCENE>\n",
            escape_xml(&sc.title),
            escape_xml(desc),
            escape_xml(notes),
            escape_xml(&sc.text),
        ));
    }
    out.push_str("  </SCENES>\n");

    out.push_str("  <CHAPTERS>\n");
    for (ch_idx, ((book, chapter), ch_scenes)) in by_chapter.into_iter().enumerate() {
        let ch_pos = Position::new(book, chapter, 1);
        let ch_node = nodes
            .iter()
            .find(|n| n.parent.is_none() && n.span.0 == ch_pos);
        let ch_title = ch_node
            .map(|n| n.label.clone())
            .unwrap_or_else(|| format!("Chapter {chapter}"));
        let ch_desc = ch_node.and_then(|n| n.synopsis.as_deref()).unwrap_or("");
        out.push_str(&format!(
            "    <CHAPTER>\n      <ID>{}</ID>\n      <Title>{}</Title>\n      <Desc>{}</Desc>\n      <Type>0</Type>\n      <Scenes>\n",
            ch_idx + 1,
            escape_xml(&ch_title),
            escape_xml(ch_desc),
        ));
        for (sc_id, _) in ch_scenes {
            out.push_str(&format!("        <ScID>{sc_id}</ScID>\n"));
        }
        out.push_str("      </Scenes>\n    </CHAPTER>\n");
    }
    out.push_str("  </CHAPTERS>\n");
    out.push_str("</YWRITER7>\n");
    Ok(out)
}

fn first_fact_literal(facts: &[Fact], subject: &EntityId, predicate: &str) -> String {
    facts
        .iter()
        .find(|f| &f.subject == subject && f.predicate == predicate)
        .and_then(|f| match &f.object {
            FactObject::Literal(l) => Some(l.clone()),
            FactObject::Entity(_) => None,
        })
        .unwrap_or_default()
}

fn find_child_ci<'a>(el: &'a XmlElement, name: &str) -> Option<&'a XmlElement> {
    el.child_elements()
        .find(|c| c.tag.eq_ignore_ascii_case(name) || c.local_name().eq_ignore_ascii_case(name))
}

fn find_children_ci<'a>(el: &'a XmlElement, name: &'a str) -> impl Iterator<Item = &'a XmlElement> {
    el.child_elements().filter(move |c| {
        c.tag.eq_ignore_ascii_case(name) || c.local_name().eq_ignore_ascii_case(name)
    })
}

fn child_text_ci(el: &XmlElement, name: &str) -> Option<String> {
    find_child_ci(el, name).map(XmlElement::text_content)
}

fn derived_id(prefix: &str, seed: &str) -> String {
    let h = chunker::chunk_id_for(&SceneId::from_string("byron_formats_yw7"), 0, seed);
    format!("{prefix}_{}", h.as_str().trim_start_matches("ch_"))
}
