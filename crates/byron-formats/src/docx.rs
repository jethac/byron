//! DOCX manuscript import (#75, B-06) with lossless round-trip support for
//! [`crate::publish_docx`].
//!
//! Reads an OOXML `.docx` ZIP archive (both stored method 0 and DEFLATE
//! method 8), parses `word/document.xml`, and maps heading-styled paragraphs
//! to positioned chapters and scenes:
//! - Headings formatted like Byron's own `publish_docx` output
//!   (`"{position} — {title}"` or `"{position}"`) preserve exact positions
//!   and titles (and the leading `"Manuscript"` Heading1 title is skipped).
//! - General Word documents use `Heading1` as chapter boundaries and
//!   `Heading2`..`Heading6` as scene boundaries, continuing after the highest
//!   existing book-1 chapter.
//! - Paragraphs preserve `<w:br/>`/`<w:cr/>` as `\n`, `<w:tab/>` as `\t`,
//!   and blank paragraphs so `publish_docx` → `import_docx` round-trips
//!   scene text, positions, and titles faithfully.

use anyhow::{bail, Context, Result};
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use std::path::Path;

use byron_core::chunker;
use byron_core::ids::SceneId;
use byron_core::model::{Scene, SceneStatus};
use byron_core::{Error as CoreError, Position, Scope, Store};

use crate::cards::read_bounded_file;
use crate::import::MAX_FILE_BYTES;
use crate::xml_util::{parse_xml, XmlChild, XmlElement};
use crate::zip::read_zip_entries;

/// Result of importing a `.docx` file.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DocxImportReport {
    pub scenes: usize,
    pub chapters: usize,
}

#[derive(Debug)]
struct DocxPara {
    heading_level: Option<u8>,
    text: String,
}

/// Import a `.docx` manuscript file into `store` atomically.
pub fn import_docx(store: &Store, path: &Path) -> Result<DocxImportReport> {
    let bytes = read_bounded_file(path)?;
    import_docx_bytes(store, &bytes)
}

/// Import a `.docx` archive from raw bytes into `store` atomically.
pub fn import_docx_bytes(store: &Store, bytes: &[u8]) -> Result<DocxImportReport> {
    let entries =
        read_zip_entries(bytes, MAX_FILE_BYTES as usize).context("reading DOCX ZIP container")?;
    let doc_bytes = entries
        .get("word/document.xml")
        .ok_or_else(|| anyhow::anyhow!("DOCX archive is missing `word/document.xml`"))?;
    let doc_xml = std::str::from_utf8(doc_bytes).context("word/document.xml is not valid UTF-8")?;
    let root = parse_xml(doc_xml).context("parsing word/document.xml")?;
    let body = root
        .find_child("body")
        .ok_or_else(|| anyhow::anyhow!("word/document.xml has no <w:body> element"))?;

    let mut paras = Vec::new();
    collect_body_paragraphs(body, &mut paras);

    if paras.is_empty() {
        bail!("DOCX document contains no paragraphs");
    }

    // Check existing scenes so appended chapters continue cleanly and occupied
    // positions are never silently overwritten.
    let mut occupied: HashMap<Position, String> = HashMap::new();
    let mut base_chapter: u32 = 0;
    for s in store.scenes(&Scope::Author)? {
        if s.position.book == 1 {
            base_chapter = base_chapter.max(s.position.chapter);
        }
        occupied.insert(s.position, s.id.0.clone());
    }

    let staged = build_scenes_from_paragraphs(&paras, base_chapter, &occupied)?;
    if staged.is_empty() {
        bail!("DOCX document produced no scenes");
    }

    let chapters: HashSet<(u16, u32)> = staged
        .iter()
        .map(|s| (s.position.book, s.position.chapter))
        .collect();
    let scene_count = staged.len();
    let chapter_count = chapters.len();

    store
        .atomic(|s| {
            for scene in &staged {
                s.upsert_scene(scene)?;
                chunker::rechunk_scene(s, scene)?;
            }
            Ok(())
        })
        .map_err(|e| match e {
            CoreError::Other(m) => anyhow::anyhow!("{m}"),
            other => anyhow::anyhow!("DOCX import failed: {other}"),
        })?;

    Ok(DocxImportReport {
        scenes: scene_count,
        chapters: chapter_count,
    })
}

fn build_scenes_from_paragraphs(
    paras: &[DocxPara],
    base_chapter: u32,
    occupied: &HashMap<Position, String>,
) -> Result<Vec<Scene>> {
    // Detect Byron `publish_docx` structure conservatively:
    // - at least one Heading2 matching canonical `{book}.{chapter}.{scene}` (with optional ` — {title}`)
    // - every non-empty Heading2 matches that canonical format
    // - no non-empty prose paragraph appears before the first Heading2 (only an optional leading
    //   Heading1 `"Manuscript"`).
    // This ensures ordinary Word manuscripts with numbered subheadings like `1` never trigger
    // Byron-published mode and never discard opening prose.
    let first_h2_idx = paras.iter().position(|p| p.heading_level == Some(2));
    let has_only_byron_h2 = first_h2_idx.is_some()
        && paras
            .iter()
            .filter(|p| p.heading_level == Some(2) && !p.text.trim().is_empty())
            .all(|p| parse_byron_scene_heading(&p.text).is_some());
    let clean_preamble = first_h2_idx.is_some_and(|idx| {
        paras[..idx].iter().all(|p| {
            p.text.trim().is_empty()
                || (p.heading_level == Some(1) && p.text.trim() == "Manuscript")
        })
    });
    let is_byron_published = has_only_byron_h2 && clean_preamble;

    let mut staged: Vec<Scene> = Vec::new();
    let mut used_pos: HashSet<Position> = HashSet::new();

    if is_byron_published {
        let mut current: Option<(Position, String, Vec<String>)> = None;
        let flush = |cur: &mut Option<(Position, String, Vec<String>)>,
                     staged: &mut Vec<Scene>,
                     used_pos: &mut HashSet<Position>|
         -> Result<()> {
            if let Some((pos, title, body_paras)) = cur.take() {
                if !used_pos.insert(pos) {
                    bail!("duplicate scene position {pos} in DOCX");
                }
                if let Some(owner) = occupied.get(&pos) {
                    bail!("scene position {pos} is already occupied by scene {owner}");
                }
                staged.push(Scene {
                    id: SceneId::new(),
                    position: pos,
                    title,
                    text: body_paras.join("\n\n"),
                    status: SceneStatus::Written,
                });
            }
            Ok(())
        };

        for p in paras {
            if p.heading_level == Some(1) && current.is_none() && p.text.trim() == "Manuscript" {
                continue;
            }
            if p.heading_level == Some(2) {
                if let Some((pos, title)) = parse_byron_scene_heading(&p.text) {
                    flush(&mut current, &mut staged, &mut used_pos)?;
                    current = Some((pos, title, Vec::new()));
                    continue;
                }
            }
            if let Some((_, _, ref mut body)) = current {
                body.push(p.text.clone());
            }
        }
        flush(&mut current, &mut staged, &mut used_pos)?;
        return Ok(staged);
    }

    // General heading-styled DOCX: Heading1 starts a chapter, Heading2+ starts a scene.
    let mut chapter = base_chapter;
    let mut scene_no: u16 = 0;
    let mut current_title: Option<String> = None;
    let mut current_paras: Vec<String> = Vec::new();

    let flush_general = |chapter: &mut u32,
                         scene_no: &mut u16,
                         current_title: &mut Option<String>,
                         current_paras: &mut Vec<String>,
                         staged: &mut Vec<Scene>,
                         used_pos: &mut HashSet<Position>|
     -> Result<()> {
        if current_title.is_none() && current_paras.iter().all(|p| p.trim().is_empty()) {
            current_paras.clear();
            return Ok(());
        }
        if *chapter == base_chapter {
            *chapter = chapter
                .checked_add(1)
                .ok_or_else(|| anyhow::anyhow!("chapter limit exceeded"))?;
        }
        *scene_no = scene_no
            .checked_add(1)
            .ok_or_else(|| anyhow::anyhow!("scene limit exceeded"))?;
        let pos = Position::new(1, *chapter, *scene_no);
        if !used_pos.insert(pos) {
            bail!("duplicate scene position {pos}");
        }
        if let Some(owner) = occupied.get(&pos) {
            bail!("scene position {pos} is already occupied by scene {owner}");
        }
        let title = current_title.take().unwrap_or_default();
        let text = trim_empty_edge_paras(current_paras).join("\n\n");
        current_paras.clear();
        staged.push(Scene {
            id: SceneId::new(),
            position: pos,
            title,
            text,
            status: SceneStatus::Written,
        });
        Ok(())
    };

    for p in paras {
        match p.heading_level {
            Some(1) => {
                flush_general(
                    &mut chapter,
                    &mut scene_no,
                    &mut current_title,
                    &mut current_paras,
                    &mut staged,
                    &mut used_pos,
                )?;
                chapter = chapter
                    .checked_add(1)
                    .ok_or_else(|| anyhow::anyhow!("chapter limit exceeded"))?;
                scene_no = 0;
                current_title = Some(p.text.trim().to_string());
            }
            Some(2..=6) => {
                // If we just saw a Heading1 with no body yet, treat the first Heading2 as
                // the first scene under that chapter (without emitting an empty Heading1 scene).
                if !current_paras.is_empty() || scene_no > 0 {
                    flush_general(
                        &mut chapter,
                        &mut scene_no,
                        &mut current_title,
                        &mut current_paras,
                        &mut staged,
                        &mut used_pos,
                    )?;
                }
                if chapter == base_chapter {
                    chapter = chapter
                        .checked_add(1)
                        .ok_or_else(|| anyhow::anyhow!("chapter limit exceeded"))?;
                }
                current_title = Some(p.text.trim().to_string());
            }
            _ => {
                current_paras.push(p.text.clone());
            }
        }
    }
    flush_general(
        &mut chapter,
        &mut scene_no,
        &mut current_title,
        &mut current_paras,
        &mut staged,
        &mut used_pos,
    )?;

    Ok(staged)
}

fn trim_empty_edge_paras(paras: &[String]) -> &[String] {
    let mut start = 0;
    let mut end = paras.len();
    while start < end && paras[start].is_empty() {
        start += 1;
    }
    while end > start && paras[end - 1].is_empty() {
        end -= 1;
    }
    &paras[start..end]
}

fn collect_body_paragraphs(el: &XmlElement, out: &mut Vec<DocxPara>) {
    for child in el.child_elements() {
        match child.local_name() {
            "p" => {
                out.push(DocxPara {
                    heading_level: paragraph_heading_level(child),
                    text: extract_paragraph_text(child),
                });
            }
            // Skip section/table/run properties, headers/footers metadata; recurse into
            // containers like `<w:tbl>`, `<w:tr>`, `<w:tc>`, `<w:sdt>`, `<w:sdtContent>`, `<w:ins>`.
            "sectPr" | "tblPr" | "tblGrid" | "trPr" | "tcPr" | "sdtPr" | "del" => {}
            _ => collect_body_paragraphs(child, out),
        }
    }
}

fn is_canonical_scene_pos(s: &str) -> bool {
    let mut parts = s.split('.');
    match (parts.next(), parts.next(), parts.next(), parts.next()) {
        (Some(a), Some(b), Some(c), None) => {
            !a.is_empty()
                && !b.is_empty()
                && !c.is_empty()
                && a.bytes().all(|x| x.is_ascii_digit())
                && b.bytes().all(|x| x.is_ascii_digit())
                && c.bytes().all(|x| x.is_ascii_digit())
        }
        _ => false,
    }
}

fn parse_byron_scene_heading(heading: &str) -> Option<(Position, String)> {
    let trimmed = heading.trim();
    if let Some((pos_str, title)) = trimmed.split_once(" — ") {
        let pos_str = pos_str.trim();
        if !is_canonical_scene_pos(pos_str) {
            return None;
        }
        let pos = Position::parse(pos_str).ok()?;
        return Some((pos, title.to_string()));
    }
    if !is_canonical_scene_pos(trimmed) {
        return None;
    }
    let pos = Position::parse(trimmed).ok()?;
    Some((pos, String::new()))
}

fn paragraph_heading_level(p: &XmlElement) -> Option<u8> {
    let ppr = p.find_child("pPr")?;
    if let Some(style) = ppr.find_child("pStyle").and_then(|s| s.attr("val")) {
        let low = style.trim().to_ascii_lowercase();
        let rest = low
            .strip_prefix("heading")
            .or_else(|| low.strip_prefix("heading "));
        if let Some(num) = rest {
            if let Ok(lvl) = num.trim().parse::<u8>() {
                if (1..=6).contains(&lvl) {
                    return Some(lvl);
                }
            }
        }
    }
    if let Some(lvl_str) = ppr.find_child("outlineLvl").and_then(|o| o.attr("val")) {
        if let Ok(lvl) = lvl_str.trim().parse::<u8>() {
            if lvl < 6 {
                return Some(lvl + 1);
            }
        }
    }
    None
}

fn extract_paragraph_text(p: &XmlElement) -> String {
    let mut out = String::new();
    fn walk(el: &XmlElement, out: &mut String) {
        match el.local_name() {
            "t" => {
                for c in &el.children {
                    if let XmlChild::Text(t) = c {
                        out.push_str(t);
                    }
                }
            }
            "br" | "cr" => out.push('\n'),
            "tab" => out.push('\t'),
            "pPr" | "rPr" | "delText" | "instrText" => {}
            _ => {
                for child in el.child_elements() {
                    walk(child, out);
                }
            }
        }
    }
    walk(p, &mut out);
    out
}
