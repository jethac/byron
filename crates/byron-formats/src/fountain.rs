//! Fountain screenplay import and export (B-06, #76).
//!
//! Parses Fountain plain-text screenplays:
//! - Optional title page (`Key: Value` pairs before the first blank line)
//! - `#` / `##` section headers mapped to chapter boundaries
//! - `=` synopsis lines mapped onto scene/section [`PlanNode`] synopses
//! - Scene headings (`INT.`, `EXT.`, `EST.`, `INT./EXT.`, `INT/EXT`, `I/E`, or
//!   forced `.HEADING`) mapped to positioned Byron [`Scene`]s
//! - Scene bodies (action, character cues, dialogue, parentheticals,
//!   transitions, notes `[[...]]`, boneyards `/*...*/`) preserved verbatim.
//!
//! Exporting renders Author-scope scenes in stable position order into valid
//! Fountain text that round-trips cleanly on re-import.

use anyhow::{bail, Context, Result};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashSet};
use std::path::Path;

use byron_core::chunker;
use byron_core::ids::{NodeId, SceneId};
use byron_core::model::{NodeStatus, PlanNode, Provenance, Scene, SceneStatus};
use byron_core::{Error as CoreError, Position, Scope, Store};

use crate::cards::read_bounded_file;
use crate::markdown::ensure_unique_positions;

/// Result of importing a Fountain screenplay.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FountainImportReport {
    pub scenes: usize,
    pub chapters: usize,
    pub title_page: BTreeMap<String, String>,
    pub synopses: usize,
}

#[derive(Debug)]
struct StagedFountainScene {
    chapter: u32,
    scene: u16,
    heading: String,
    lines: Vec<String>,
    synopsis: Option<String>,
}

/// Import a Fountain `.fountain` file into `store` atomically.
pub fn import_fountain(store: &Store, path: &Path) -> Result<FountainImportReport> {
    let bytes = read_bounded_file(path)?;
    let text = String::from_utf8(bytes)
        .with_context(|| format!("{} is not valid UTF-8", path.display()))?;
    let source = path
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| "screenplay.fountain".to_string());
    import_fountain_str(store, &text, &source)
}

/// Import Fountain text directly into `store` atomically.
pub fn import_fountain_str(
    store: &Store,
    input: &str,
    source: &str,
) -> Result<FountainImportReport> {
    let normalized = strip_boneyard(&input.replace("\r\n", "\n"));
    let all_lines: Vec<&str> = normalized.lines().collect();

    let (title_page, body_start) = parse_title_page(&all_lines);

    let mut base_chapter: u32 = 0;
    let mut occupied: HashSet<Position> = HashSet::new();
    for s in store.scenes(&Scope::Author)? {
        if s.position.book == 1 {
            base_chapter = base_chapter.max(s.position.chapter);
        }
        occupied.insert(s.position);
    }

    let mut chapter = base_chapter;
    let mut scene_no: u16 = 0;
    let mut staged: Vec<StagedFountainScene> = Vec::new();
    let mut current: Option<StagedFountainScene> = None;
    let mut pending_synopsis: Option<String> = None;

    for (idx, &line) in all_lines[body_start..].iter().enumerate() {
        let trimmed = line.trim();
        let prev_blank = idx == 0 || all_lines[body_start + idx - 1].trim().is_empty();
        let next_blank = body_start + idx + 1 >= all_lines.len()
            || all_lines[body_start + idx + 1].trim().is_empty();

        // Section heading (`# Act I`, `## Sequence A`) advances chapter when
        // we already have content in the current chapter.
        if let Some(_section) = parse_section_heading(trimmed) {
            if let Some(sc) = current.take() {
                staged.push(sc);
            }
            chapter = chapter
                .checked_add(1)
                .ok_or_else(|| anyhow::anyhow!("chapter limit exceeded"))?;
            scene_no = 0;
            continue;
        }

        // Synopsis line (`= Something happens here`).
        if let Some(syn) = trimmed.strip_prefix('=') {
            if !trimmed.starts_with("===") {
                let syn_text = syn.trim().to_string();
                if !syn_text.is_empty() {
                    if let Some(ref mut cur) = current {
                        if cur.lines.iter().all(|l| l.trim().is_empty()) && cur.synopsis.is_none() {
                            cur.synopsis = Some(syn_text);
                            continue;
                        }
                    } else {
                        pending_synopsis = Some(syn_text);
                        continue;
                    }
                }
            }
        }

        // Scene heading (standard prefix or forced `.HEADING`).
        if prev_blank && next_blank {
            if let Some(heading) = parse_scene_heading(trimmed) {
                if let Some(sc) = current.take() {
                    staged.push(sc);
                }
                if chapter == base_chapter {
                    chapter = chapter
                        .checked_add(1)
                        .ok_or_else(|| anyhow::anyhow!("chapter limit exceeded"))?;
                }
                scene_no = scene_no
                    .checked_add(1)
                    .ok_or_else(|| anyhow::anyhow!("scene limit exceeded"))?;
                current = Some(StagedFountainScene {
                    chapter,
                    scene: scene_no,
                    heading,
                    lines: Vec::new(),
                    synopsis: pending_synopsis.take(),
                });
                continue;
            }
        }

        if let Some(ref mut cur) = current {
            cur.lines.push(line.to_string());
        } else if !trimmed.is_empty() {
            // Prose before the first explicit scene heading goes into an opening scene.
            if chapter == base_chapter {
                chapter = chapter
                    .checked_add(1)
                    .ok_or_else(|| anyhow::anyhow!("chapter limit exceeded"))?;
            }
            scene_no = scene_no
                .checked_add(1)
                .ok_or_else(|| anyhow::anyhow!("scene limit exceeded"))?;
            current = Some(StagedFountainScene {
                chapter,
                scene: scene_no,
                heading: "OPENING".to_string(),
                lines: vec![line.to_string()],
                synopsis: pending_synopsis.take(),
            });
        }
    }
    if let Some(sc) = current.take() {
        staged.push(sc);
    }

    if staged.is_empty() {
        bail!("Fountain file contains no scenes");
    }

    let mut scene_rows = Vec::with_capacity(staged.len());
    let mut plan_rows = Vec::new();
    let mut chapters_seen = HashSet::new();

    for sc in &staged {
        let pos = Position::new(1, sc.chapter, sc.scene);
        if occupied.contains(&pos) {
            bail!("scene position {pos} is already occupied");
        }
        chapters_seen.insert(sc.chapter);
        let text = trim_edge_blanks(&sc.lines);
        scene_rows.push(Scene {
            id: SceneId::new(),
            position: pos,
            title: sc.heading.clone(),
            text,
            status: SceneStatus::Written,
        });
        if let Some(syn) = &sc.synopsis {
            plan_rows.push(PlanNode {
                id: NodeId::new(),
                parent: None,
                order: sc.scene as u32,
                label: sc.heading.clone(),
                span: (pos, Some(Position::new(1, sc.chapter, sc.scene + 1))),
                summary: String::new(),
                synopsis: Some(syn.clone()),
                synopsis_provenance: Some(Provenance::Imported {
                    source: source.to_string(),
                }),
                threads: Vec::new(),
                facts_to_establish: Vec::new(),
                facts_to_plant: Vec::new(),
                status: NodeStatus::Written,
            });
        }
    }

    let report = FountainImportReport {
        scenes: scene_rows.len(),
        chapters: chapters_seen.len(),
        title_page,
        synopses: plan_rows.len(),
    };

    store
        .atomic(|s| {
            for scene in &scene_rows {
                s.upsert_scene(scene)?;
                chunker::rechunk_scene(s, scene)?;
            }
            for node in &plan_rows {
                s.insert_node(node)?;
            }
            Ok(())
        })
        .map_err(|e| match e {
            CoreError::Other(m) => anyhow::anyhow!("{m}"),
            other => anyhow::anyhow!("Fountain import failed: {other}"),
        })?;

    Ok(report)
}

/// Render all Author-scope scenes in `store` into a valid Fountain screenplay
/// string (preserving chapters via `# Chapter N`, scene headings, synopses if
/// present on matching plan nodes, and scene bodies).
pub fn render_fountain(store: &Store, title: Option<&str>) -> Result<String> {
    let mut scenes = store.scenes(&Scope::Author)?;
    scenes.sort_by_key(|s| (s.position, s.id.0.clone()));
    ensure_unique_positions(&scenes)?;
    let nodes = store.nodes(&Scope::Author, None)?;

    let mut out = String::new();
    if let Some(t) = title.map(str::trim).filter(|t| !t.is_empty()) {
        out.push_str(&format!("Title: {t}\n\n"));
    }

    let mut last_chapter: Option<(u16, u32)> = None;
    for (idx, s) in scenes.iter().enumerate() {
        let ch_key = (s.position.book, s.position.chapter);
        if last_chapter != Some(ch_key) {
            if idx > 0 {
                out.push('\n');
            }
            out.push_str(&format!("# Chapter {}\n\n", s.position.chapter));
            last_chapter = Some(ch_key);
        } else if idx > 0 {
            out.push('\n');
        }

        let heading = format_fountain_heading(&s.title, &s.position);
        out.push_str(&heading);
        out.push_str("\n\n");

        // Emit synopsis line if a plan node matches this scene's exact start position.
        if let Some(syn) = nodes
            .iter()
            .find(|n| n.span.0 == s.position && n.label == s.title)
            .and_then(|n| n.synopsis.as_deref())
            .filter(|syn| !syn.trim().is_empty())
        {
            out.push_str(&format!("= {}\n\n", syn.trim()));
        }

        if !s.text.is_empty() {
            out.push_str(&s.text);
            if !s.text.ends_with('\n') {
                out.push('\n');
            }
        }
    }
    Ok(out)
}

fn format_fountain_heading(title: &str, pos: &Position) -> String {
    let t = title.trim();
    if t.is_empty() {
        return format!(".SCENE {pos}");
    }
    if is_standard_scene_heading(t) || (t.starts_with('.') && !t.starts_with("..")) {
        t.to_string()
    } else {
        format!(".{t}")
    }
}

/// Remove Fountain boneyard comments (`/* ... */`), which may span multiple
/// lines and must not be interpreted as active scenes, sections, or prose.
fn strip_boneyard(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let mut rest = input;
    while let Some(start) = rest.find("/*") {
        out.push_str(&rest[..start]);
        let after_open = &rest[start + 2..];
        if let Some(end) = after_open.find("*/") {
            rest = &after_open[end + 2..];
        } else {
            // Unclosed boneyard comments out the remainder of the script.
            rest = "";
            break;
        }
    }
    out.push_str(rest);
    out
}

fn parse_title_page(lines: &[&str]) -> (BTreeMap<String, String>, usize) {
    let mut map = BTreeMap::new();
    let mut idx = 0usize;
    let mut current_key: Option<String> = None;

    while idx < lines.len() {
        let line = lines[idx];
        if line.trim().is_empty() {
            if map.is_empty() {
                return (map, 0);
            }
            return (map, idx + 1);
        }
        if (line.starts_with("   ") || line.starts_with('\t')) && current_key.is_some() {
            if let Some(k) = &current_key {
                let entry = map.entry(k.clone()).or_default();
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
                    .all(|c| c.is_ascii_alphabetic() || c == ' ' || c == '-' || c == '_')
                && !is_standard_scene_heading(line.trim())
            {
                let key_owned = key.to_string();
                map.insert(key_owned.clone(), v.trim().to_string());
                current_key = Some(key_owned);
                idx += 1;
                continue;
            }
        }
        // Not a title page line -> whole file is body.
        return (BTreeMap::new(), 0);
    }
    (map, idx)
}

fn parse_section_heading(trimmed: &str) -> Option<&str> {
    let hashes = trimmed.len() - trimmed.trim_start_matches('#').len();
    if hashes == 0 || hashes > 6 {
        return None;
    }
    let rest = trimmed[hashes..].trim();
    if rest.is_empty() {
        None
    } else {
        Some(rest)
    }
}

fn is_standard_scene_heading(trimmed: &str) -> bool {
    let upper = trimmed.to_ascii_uppercase();
    [
        "INT.",
        "EXT.",
        "EST.",
        "INT./EXT.",
        "INT/EXT.",
        "INT/EXT ",
        "I/E.",
        "I/E ",
        "INT ",
        "EXT ",
    ]
    .iter()
    .any(|p| upper.starts_with(p))
}

fn parse_scene_heading(trimmed: &str) -> Option<String> {
    if trimmed.is_empty() {
        return None;
    }
    if is_standard_scene_heading(trimmed) {
        return Some(trimmed.to_string());
    }
    if let Some(forced) = trimmed.strip_prefix('.') {
        if !forced.starts_with('.') && !forced.trim().is_empty() {
            return Some(forced.trim().to_string());
        }
    }
    None
}

fn trim_edge_blanks(lines: &[String]) -> String {
    let mut start = 0;
    let mut end = lines.len();
    while start < end && lines[start].trim().is_empty() {
        start += 1;
    }
    while end > start && lines[end - 1].trim().is_empty() {
        end -= 1;
    }
    lines[start..end].join("\n")
}
