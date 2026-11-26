//! Scrivener `.scriv` project import (B-05, #80).
//!
//! Supports both Scrivener 3 (`Files/Data/{UUID}/content.rtf`, `synopsis.txt`,
//! `notes.rtf`/`.txt`) and Scrivener 2 (`Files/Docs/{ID}.rtf`,
//! `{ID}_synopsis.txt`, `{ID}_notes.rtf`) bundle layouts.
//!
//! Parses the `.scrivx` binder XML, maps `DraftFolder` chapters/scenes into
//! positioned Byron [`Scene`]s, preserves synopses and metadata into
//! [`PlanNode`]s, and captures document notes (and research notes) into the
//! author's notebook without losing content. All files are staged and
//! validated before any store write.

use anyhow::{bail, Context, Result};
use serde::{Deserialize, Serialize};
use std::collections::HashSet;
use std::fs;
use std::path::{Path, PathBuf};

use byron_core::chunker;
use byron_core::ids::{NodeId, SceneId};
use byron_core::model::{NodeStatus, PlanNode, Scene, SceneStatus};
use byron_core::{Error as CoreError, Position, Scope, Store};

use crate::cards::read_bounded_file;
use crate::xml_util::{parse_xml, XmlElement};

/// Result of importing a Scrivener `.scriv` project folder.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ScrivenerImportReport {
    pub scenes: usize,
    pub chapters: usize,
    pub plan_nodes: usize,
    pub notes: usize,
}

#[derive(Debug)]
struct StagedScrivScene {
    chapter: u32,
    scene: u16,
    title: String,
    text: String,
    synopsis: Option<String>,
    notes: Option<String>,
    metadata_summary: String,
}

#[derive(Debug)]
struct StagedScrivChapter {
    chapter: u32,
    title: String,
    synopsis: Option<String>,
    notes: Option<String>,
    scene_count: u16,
}

/// Import a Scrivener `.scriv` project directory into `store` atomically.
pub fn import_scrivener(store: &Store, scriv_dir: &Path) -> Result<ScrivenerImportReport> {
    if !scriv_dir.is_dir() {
        bail!(
            "Scrivener project directory {} does not exist",
            scriv_dir.display()
        );
    }
    let canon_root = fs::canonicalize(scriv_dir)
        .with_context(|| format!("resolving Scrivener directory {}", scriv_dir.display()))?;
    let scrivx_path = find_scrivx(scriv_dir)?;
    let xml_bytes = read_bounded_file(&scrivx_path)?;
    let xml_str = std::str::from_utf8(&xml_bytes)
        .with_context(|| format!("{} is not valid UTF-8", scrivx_path.display()))?;
    let root = parse_xml(xml_str).with_context(|| format!("parsing {}", scrivx_path.display()))?;

    let binder = root
        .find_child("Binder")
        .ok_or_else(|| anyhow::anyhow!("{} is missing <Binder>", scrivx_path.display()))?;

    let draft_folder = binder
        .find_children("BinderItem")
        .find(|item| item.attr("Type") == Some("DraftFolder"))
        .ok_or_else(|| {
            anyhow::anyhow!("{} has no DraftFolder in <Binder>", scrivx_path.display())
        })?;

    let mut base_chapter: u32 = 0;
    let mut occupied: HashSet<Position> = HashSet::new();
    for s in store.scenes(&Scope::Author)? {
        if s.position.book == 1 {
            base_chapter = base_chapter.max(s.position.chapter);
        }
        occupied.insert(s.position);
    }

    let mut chapters: Vec<StagedScrivChapter> = Vec::new();
    let mut scenes: Vec<StagedScrivScene> = Vec::new();
    let mut extra_notes: Vec<String> = Vec::new();
    let mut current_chapter = base_chapter;

    if let Some(children) = draft_folder.find_child("Children") {
        let mut loose_chapter: Option<u32> = None;
        let mut loose_scene_no: u16 = 0;
        for item in children.find_children("BinderItem") {
            let kind = item.attr("Type").unwrap_or("Text");
            if kind == "Folder" {
                current_chapter = current_chapter
                    .checked_add(1)
                    .ok_or_else(|| anyhow::anyhow!("chapter limit exceeded"))?;
                let ch_num = current_chapter;
                let ch_title = item
                    .child_text("Title")
                    .map(|t| t.trim().to_string())
                    .unwrap_or_else(|| format!("Chapter {ch_num}"));
                let (ch_text, ch_syn, ch_notes) = read_item_files(scriv_dir, &canon_root, item)?;
                let mut scene_no: u16 = 0;
                // If the folder itself carries prose text, preserve it as scene 1!
                if !ch_text.trim().is_empty() {
                    scene_no += 1;
                    scenes.push(StagedScrivScene {
                        chapter: ch_num,
                        scene: scene_no,
                        title: ch_title.clone(),
                        text: ch_text,
                        synopsis: ch_syn.clone(),
                        notes: ch_notes.clone(),
                        metadata_summary: extract_metadata_summary(item),
                    });
                }
                collect_folder_scenes(
                    scriv_dir,
                    &canon_root,
                    item,
                    ch_num,
                    &mut scene_no,
                    &mut scenes,
                )?;
                chapters.push(StagedScrivChapter {
                    chapter: ch_num,
                    title: ch_title,
                    synopsis: ch_syn,
                    notes: ch_notes,
                    scene_count: scene_no,
                });
            } else if kind == "Text" {
                let ch_num = match loose_chapter {
                    Some(c) => c,
                    None => {
                        current_chapter = current_chapter
                            .checked_add(1)
                            .ok_or_else(|| anyhow::anyhow!("chapter limit exceeded"))?;
                        loose_chapter = Some(current_chapter);
                        chapters.push(StagedScrivChapter {
                            chapter: current_chapter,
                            title: draft_folder
                                .child_text("Title")
                                .map(|t| t.trim().to_string())
                                .filter(|t| !t.is_empty())
                                .unwrap_or_else(|| format!("Chapter {current_chapter}")),
                            synopsis: None,
                            notes: None,
                            scene_count: 0,
                        });
                        current_chapter
                    }
                };
                collect_text_item(
                    scriv_dir,
                    &canon_root,
                    item,
                    ch_num,
                    &mut loose_scene_no,
                    &mut scenes,
                )?;
                if let Some(last_ch) = chapters.iter_mut().find(|c| c.chapter == ch_num) {
                    last_ch.scene_count = loose_scene_no;
                }
            }
        }
    }

    // Also preserve Research / Notes folder text documents in the author's notebook
    // so nothing in the Scrivener project is silently dropped.
    for top in binder.find_children("BinderItem") {
        let kind = top.attr("Type").unwrap_or("");
        if kind == "ResearchFolder" {
            collect_research_notes(scriv_dir, &canon_root, top, &mut extra_notes)?;
        }
    }

    if scenes.is_empty() {
        bail!(
            "Scrivener project {} contains no Draft scenes",
            scriv_dir.display()
        );
    }

    // Build scenes, plan nodes, and notebook entries before writing.
    let mut scene_rows = Vec::with_capacity(scenes.len());
    let mut plan_rows = Vec::new();
    let mut note_rows = Vec::new();

    for ch in &chapters {
        if ch.scene_count == 0 {
            continue;
        }
        let from = Position::new(1, ch.chapter, 1);
        let until = Position::new(1, ch.chapter + 1, 1);
        let ch_node_id = NodeId::new();
        let mut summary_parts = Vec::new();
        if let Some(n) = &ch.notes {
            if !n.trim().is_empty() {
                summary_parts.push(n.trim().to_string());
                note_rows.push(format!("[Scrivener {} — {}]\n{}", from, ch.title, n.trim()));
            }
        }
        plan_rows.push((
            ch.chapter,
            PlanNode {
                id: ch_node_id,
                parent: None,
                order: ch.chapter,
                label: ch.title.clone(),
                span: (from, Some(until)),
                summary: summary_parts.join("\n\n"),
                synopsis: ch.synopsis.clone().filter(|s| !s.trim().is_empty()),
                synopsis_provenance: ch.synopsis.as_ref().and_then(|s| {
                    (!s.trim().is_empty()).then(|| byron_core::model::Provenance::Imported {
                        source: scrivx_path
                            .file_name()
                            .map(|n| n.to_string_lossy().into_owned())
                            .unwrap_or_else(|| "scrivener".to_string()),
                    })
                }),
                threads: Vec::new(),
                facts_to_establish: Vec::new(),
                facts_to_plant: Vec::new(),
                status: NodeStatus::Written,
            },
        ));
    }

    for sc in &scenes {
        let pos = Position::new(1, sc.chapter, sc.scene);
        if occupied.contains(&pos) {
            bail!("scene position {pos} is already occupied in the store");
        }
        scene_rows.push(Scene {
            id: SceneId::new(),
            position: pos,
            title: sc.title.clone(),
            text: sc.text.clone(),
            status: if sc.text.trim().is_empty() {
                SceneStatus::Planned
            } else {
                SceneStatus::Written
            },
        });

        let parent_id = plan_rows
            .iter()
            .find(|(ch, _)| *ch == sc.chapter)
            .map(|(_, n)| n.id.clone());
        let mut summary_parts = Vec::new();
        if !sc.metadata_summary.is_empty() {
            summary_parts.push(sc.metadata_summary.clone());
        }
        if let Some(n) = &sc.notes {
            if !n.trim().is_empty() {
                summary_parts.push(n.trim().to_string());
                note_rows.push(format!("[Scrivener {} — {}]\n{}", pos, sc.title, n.trim()));
            }
        }
        if sc.synopsis.as_ref().is_some_and(|s| !s.trim().is_empty()) || !summary_parts.is_empty() {
            let until = Position::new(1, sc.chapter, sc.scene.saturating_add(1));
            plan_rows.push((
                0,
                PlanNode {
                    id: NodeId::new(),
                    parent: parent_id,
                    order: sc.scene as u32,
                    label: sc.title.clone(),
                    span: (pos, Some(until)),
                    summary: summary_parts.join("\n\n"),
                    synopsis: sc.synopsis.clone().filter(|s| !s.trim().is_empty()),
                    synopsis_provenance: sc.synopsis.as_ref().and_then(|s| {
                        (!s.trim().is_empty()).then(|| byron_core::model::Provenance::Imported {
                            source: scrivx_path
                                .file_name()
                                .map(|n| n.to_string_lossy().into_owned())
                                .unwrap_or_else(|| "scrivener".to_string()),
                        })
                    }),
                    threads: Vec::new(),
                    facts_to_establish: Vec::new(),
                    facts_to_plant: Vec::new(),
                    status: if sc.text.trim().is_empty() {
                        NodeStatus::Planned
                    } else {
                        NodeStatus::Written
                    },
                },
            ));
        }
    }
    note_rows.extend(extra_notes);

    let report = ScrivenerImportReport {
        scenes: scene_rows.len(),
        chapters: chapters.iter().filter(|c| c.scene_count > 0).count(),
        plan_nodes: plan_rows.len(),
        notes: note_rows.len(),
    };

    store
        .atomic(|s| {
            for scene in &scene_rows {
                s.upsert_scene(scene)?;
                chunker::rechunk_scene(s, scene)?;
            }
            for (_, node) in &plan_rows {
                s.insert_node(node)?;
            }
            for note in &note_rows {
                s.capture_note(note)?;
            }
            Ok(())
        })
        .map_err(|e| match e {
            CoreError::Other(m) => anyhow::anyhow!("{m}"),
            other => anyhow::anyhow!("Scrivener import failed: {other}"),
        })?;

    Ok(report)
}

fn find_scrivx(dir: &Path) -> Result<PathBuf> {
    let mut candidates = Vec::new();
    for entry in fs::read_dir(dir).with_context(|| format!("reading {}", dir.display()))? {
        let entry = entry?;
        let ft = entry.file_type()?;
        if ft.is_symlink() {
            bail!(
                "{} is a symlink; Scrivener bundles must not contain symlinks",
                entry.path().display()
            );
        }
        let path = entry.path();
        if ft.is_file() && path.extension().is_some_and(|e| e == "scrivx") {
            candidates.push(path);
        }
    }
    candidates.sort();
    candidates
        .into_iter()
        .next()
        .ok_or_else(|| anyhow::anyhow!("no .scrivx binder file found in {}", dir.display()))
}

fn collect_folder_scenes(
    scriv_dir: &Path,
    canon_root: &Path,
    folder: &XmlElement,
    chapter: u32,
    scene_no: &mut u16,
    scenes: &mut Vec<StagedScrivScene>,
) -> Result<()> {
    let Some(children) = folder.find_child("Children") else {
        return Ok(());
    };
    for item in children.find_children("BinderItem") {
        let kind = item.attr("Type").unwrap_or("Text");
        if kind == "Folder" {
            // Preserve the nested folder's own prose, synopsis, and notes before
            // recursing into its descendants so nothing in Scrivener is lost.
            let (text, synopsis, notes) = read_item_files(scriv_dir, canon_root, item)?;
            let metadata_summary = extract_metadata_summary(item);
            if !text.trim().is_empty() || synopsis.is_some() || notes.is_some() {
                *scene_no = scene_no
                    .checked_add(1)
                    .ok_or_else(|| anyhow::anyhow!("scene ordinal limit exceeded"))?;
                let title = item
                    .child_text("Title")
                    .map(|t| t.trim().to_string())
                    .unwrap_or_default();
                scenes.push(StagedScrivScene {
                    chapter,
                    scene: *scene_no,
                    title,
                    text,
                    synopsis,
                    notes,
                    metadata_summary,
                });
            }
            collect_folder_scenes(scriv_dir, canon_root, item, chapter, scene_no, scenes)?;
        } else if kind == "Text" {
            collect_text_item(scriv_dir, canon_root, item, chapter, scene_no, scenes)?;
        }
    }
    Ok(())
}

fn collect_text_item(
    scriv_dir: &Path,
    canon_root: &Path,
    item: &XmlElement,
    chapter: u32,
    scene_no: &mut u16,
    scenes: &mut Vec<StagedScrivScene>,
) -> Result<()> {
    *scene_no = scene_no
        .checked_add(1)
        .ok_or_else(|| anyhow::anyhow!("scene ordinal limit exceeded"))?;
    let title = item
        .child_text("Title")
        .map(|t| t.trim().to_string())
        .unwrap_or_default();
    let (text, synopsis, notes) = read_item_files(scriv_dir, canon_root, item)?;
    let metadata_summary = extract_metadata_summary(item);
    scenes.push(StagedScrivScene {
        chapter,
        scene: *scene_no,
        title,
        text,
        synopsis,
        notes,
        metadata_summary,
    });
    // Scrivener allows Text items to have sub-documents (children).
    if item.find_child("Children").is_some() {
        collect_folder_scenes(scriv_dir, canon_root, item, chapter, scene_no, scenes)?;
    }
    Ok(())
}

fn collect_research_notes(
    scriv_dir: &Path,
    canon_root: &Path,
    folder: &XmlElement,
    out: &mut Vec<String>,
) -> Result<()> {
    let Some(children) = folder.find_child("Children") else {
        return Ok(());
    };
    for item in children.find_children("BinderItem") {
        let title = item
            .child_text("Title")
            .map(|t| t.trim().to_string())
            .unwrap_or_else(|| "Research".to_string());
        let (text, syn, notes) = read_item_files(scriv_dir, canon_root, item)?;
        let mut parts = Vec::new();
        if let Some(s) = syn.filter(|s| !s.trim().is_empty()) {
            parts.push(format!("Synopsis: {}", s.trim()));
        }
        if !text.trim().is_empty() {
            parts.push(text.trim().to_string());
        }
        if let Some(n) = notes.filter(|s| !s.trim().is_empty()) {
            parts.push(format!("Notes: {}", n.trim()));
        }
        if !parts.is_empty() {
            out.push(format!(
                "[Scrivener Research — {title}]\n{}",
                parts.join("\n\n")
            ));
        }
        if item.find_child("Children").is_some() {
            collect_research_notes(scriv_dir, canon_root, item, out)?;
        }
    }
    Ok(())
}

fn read_item_files(
    scriv_dir: &Path,
    canon_root: &Path,
    item: &XmlElement,
) -> Result<(String, Option<String>, Option<String>)> {
    let uuid = item.attr("UUID");
    let id = item.attr("ID");

    // Validate IDs against path traversal.
    let safe_key = |k: &str| -> Result<()> {
        if k.is_empty() || k.contains('/') || k.contains('\\') || k.contains("..") {
            bail!("unsafe Scrivener item identifier {k:?}");
        }
        Ok(())
    };

    // Body text: Scrivener 3 `Files/Data/{UUID}/content.{rtf,txt}` or Scrivener 2 `Files/Docs/{ID}.{rtf,txt}`.
    let mut body_candidates = Vec::new();
    let mut syn_candidates = Vec::new();
    let mut notes_candidates = Vec::new();

    if let Some(u) = uuid {
        safe_key(u)?;
        let base = scriv_dir.join("Files").join("Data").join(u);
        body_candidates.push(base.join("content.rtf"));
        body_candidates.push(base.join("content.txt"));
        syn_candidates.push(base.join("synopsis.txt"));
        notes_candidates.push(base.join("notes.rtf"));
        notes_candidates.push(base.join("notes.txt"));
    }
    if let Some(i) = id {
        safe_key(i)?;
        let base = scriv_dir.join("Files").join("Docs");
        body_candidates.push(base.join(format!("{i}.rtf")));
        body_candidates.push(base.join(format!("{i}.txt")));
        syn_candidates.push(base.join(format!("{i}_synopsis.txt")));
        notes_candidates.push(base.join(format!("{i}_notes.rtf")));
        notes_candidates.push(base.join(format!("{i}_notes.txt")));
    }

    let text = read_first_doc(scriv_dir, canon_root, &body_candidates)?.unwrap_or_default();
    let synopsis = match read_first_doc(scriv_dir, canon_root, &syn_candidates)? {
        Some(s) if !s.trim().is_empty() => Some(s.trim().to_string()),
        _ => item
            .child_text("Synopsis")
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty()),
    };
    let notes =
        read_first_doc(scriv_dir, canon_root, &notes_candidates)?.filter(|s| !s.trim().is_empty());

    Ok((text, synopsis, notes))
}

fn verify_within_bundle(scriv_dir: &Path, canon_root: &Path, candidate: &Path) -> Result<bool> {
    // Reject symlinks on any existing intermediate path component inside the bundle.
    let mut cur = candidate;
    while cur != scriv_dir {
        match fs::symlink_metadata(cur) {
            Ok(meta) if meta.file_type().is_symlink() => {
                bail!(
                    "{} is a symlink; Scrivener bundles must not contain symlinks",
                    cur.display()
                );
            }
            Ok(_) => {}
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => return Err(e).with_context(|| format!("inspecting {}", cur.display())),
        }
        match cur.parent() {
            Some(parent) => cur = parent,
            None => break,
        }
    }
    if !candidate.exists() {
        return Ok(false);
    }
    let canon = fs::canonicalize(candidate)
        .with_context(|| format!("resolving {}", candidate.display()))?;
    if !canon.starts_with(canon_root) {
        bail!(
            "{} resolves outside the Scrivener bundle directory",
            candidate.display()
        );
    }
    Ok(true)
}

fn read_first_doc(
    scriv_dir: &Path,
    canon_root: &Path,
    paths: &[PathBuf],
) -> Result<Option<String>> {
    for p in paths {
        if verify_within_bundle(scriv_dir, canon_root, p)? {
            let bytes = read_bounded_file(p)?;
            let is_rtf = p.extension().is_some_and(|e| e.eq_ignore_ascii_case("rtf"))
                || bytes.starts_with(b"{\\rtf");
            if is_rtf {
                // Decode raw RTF bytes directly so literal Windows-1252 bytes are
                // never mangled by UTF-8 replacement before RTF parsing.
                return Ok(Some(rtf_bytes_to_text(&bytes)));
            } else {
                let text = String::from_utf8(bytes)
                    .with_context(|| format!("{} is not valid UTF-8", p.display()))?;
                return Ok(Some(text.replace("\r\n", "\n")));
            }
        }
    }
    Ok(None)
}

fn extract_metadata_summary(item: &XmlElement) -> String {
    let mut bits = Vec::new();
    if let Some(meta) = item.find_child("MetaData") {
        if let Some(inc) = meta.child_text("IncludeInCompile") {
            let v = inc.trim();
            if !v.is_empty() && !v.eq_ignore_ascii_case("yes") {
                bits.push(format!("include_in_compile: {v}"));
            }
        }
        if let Some(lbl) = meta.child_text("LabelID") {
            if !lbl.trim().is_empty() {
                bits.push(format!("label_id: {}", lbl.trim()));
            }
        }
        if let Some(st) = meta.child_text("StatusID") {
            if !st.trim().is_empty() {
                bits.push(format!("status_id: {}", st.trim()));
            }
        }
        if let Some(custom) = meta.find_child("CustomMetaData") {
            for item in custom.find_children("MetaDataItem") {
                let field = item
                    .child_text("FieldID")
                    .unwrap_or_default()
                    .trim()
                    .to_string();
                let val = item
                    .child_text("Value")
                    .unwrap_or_default()
                    .trim()
                    .to_string();
                if !field.is_empty() && !val.is_empty() {
                    bits.push(format!("{field}: {val}"));
                }
            }
        }
    }
    bits.join("\n")
}

// ------------------------------------------------------------- RTF parser --

/// Convert RTF content into clean UTF-8 plain text, handling `\par`, `\line`,
/// `\tab`, `\'hh` (Windows-1252), `\uN` Unicode escapes (including UTF-16
/// surrogate pairs), punctuation control words, and skipping header/metadata
/// destinations (`\fonttbl`, `\colortbl`, `\stylesheet`, `\info`, `\*`, ...).
pub fn rtf_to_text(input: &str) -> String {
    rtf_bytes_to_text(input.as_bytes())
}

/// Byte-level RTF decoder that preserves raw ANSI / Windows-1252 literal bytes
/// without UTF-8 lossy replacement prior to decoding.
pub fn rtf_bytes_to_text(bytes: &[u8]) -> String {
    let mut i = 0usize;
    let mut out = String::new();
    // Stack of (skip_group, uc_fallback_count).
    let mut stack: Vec<(bool, usize)> = vec![(false, 1)];
    let mut pending_surrogate: Option<u16> = None;

    let is_skip = |stack: &[(bool, usize)]| stack.last().map(|s| s.0).unwrap_or(false);
    let uc_count = |stack: &[(bool, usize)]| stack.last().map(|s| s.1).unwrap_or(1);

    let flush_surrogate = |pending: &mut Option<u16>, out: &mut String| {
        if pending.take().is_some() {
            out.push('\u{FFFD}');
        }
    };

    while i < bytes.len() {
        match bytes[i] {
            b'{' => {
                let top = *stack.last().unwrap_or(&(false, 1));
                stack.push(top);
                i += 1;
            }
            b'}' => {
                if stack.len() > 1 {
                    stack.pop();
                }
                i += 1;
            }
            b'\r' | b'\n' => {
                i += 1;
            }
            b'\\' => {
                i += 1;
                if i >= bytes.len() {
                    break;
                }
                match bytes[i] {
                    b'\\' | b'{' | b'}' => {
                        let ch = bytes[i] as char;
                        if !is_skip(&stack) {
                            flush_surrogate(&mut pending_surrogate, &mut out);
                            out.push(ch);
                        }
                        i += 1;
                    }
                    b'*' => {
                        if let Some(top) = stack.last_mut() {
                            top.0 = true;
                        }
                        i += 1;
                    }
                    b'~' => {
                        if !is_skip(&stack) {
                            flush_surrogate(&mut pending_surrogate, &mut out);
                            out.push('\u{00A0}');
                        }
                        i += 1;
                    }
                    b'_' => {
                        if !is_skip(&stack) {
                            flush_surrogate(&mut pending_surrogate, &mut out);
                            out.push('-');
                        }
                        i += 1;
                    }
                    b'-' => {
                        i += 1;
                    }
                    b'\n' | b'\r' => {
                        if !is_skip(&stack) {
                            flush_surrogate(&mut pending_surrogate, &mut out);
                            out.push('\n');
                        }
                        i += 1;
                    }
                    b'\'' => {
                        // Hex escape \'hh (Windows-1252).
                        if i + 2 < bytes.len() {
                            if let Ok(hex_s) = std::str::from_utf8(&bytes[i + 1..i + 3]) {
                                if let Ok(code) = u8::from_str_radix(hex_s, 16) {
                                    if !is_skip(&stack) {
                                        flush_surrogate(&mut pending_surrogate, &mut out);
                                        out.push(win1252_char(code));
                                    }
                                    i += 3;
                                    continue;
                                }
                            }
                        }
                        i += 1;
                    }
                    c if c.is_ascii_alphabetic() => {
                        let start = i;
                        while i < bytes.len() && bytes[i].is_ascii_alphabetic() {
                            i += 1;
                        }
                        let word = std::str::from_utf8(&bytes[start..i]).unwrap_or("");
                        let neg = if i < bytes.len() && bytes[i] == b'-' {
                            i += 1;
                            true
                        } else {
                            false
                        };
                        let num_start = i;
                        while i < bytes.len() && bytes[i].is_ascii_digit() {
                            i += 1;
                        }
                        let param: Option<i32> = if i > num_start {
                            std::str::from_utf8(&bytes[num_start..i])
                                .ok()
                                .and_then(|s| s.parse::<i32>().ok())
                                .map(|n| if neg { -n } else { n })
                        } else {
                            None
                        };
                        // Optional single space delimiter after control word.
                        if i < bytes.len() && bytes[i] == b' ' {
                            i += 1;
                        }

                        if matches!(
                            word,
                            "fonttbl"
                                | "colortbl"
                                | "stylesheet"
                                | "info"
                                | "pict"
                                | "header"
                                | "footer"
                                | "headerl"
                                | "headerr"
                                | "headerf"
                                | "footerl"
                                | "footerr"
                                | "footerf"
                                | "listtable"
                                | "listoverridetable"
                                | "revtbl"
                                | "rsidtbl"
                                | "generator"
                                | "datastore"
                                | "themedata"
                                | "colorschememapping"
                                | "latentstyles"
                        ) {
                            if let Some(top) = stack.last_mut() {
                                top.0 = true;
                            }
                            continue;
                        }

                        if word == "uc" {
                            if let Some(n) = param {
                                if let Some(top) = stack.last_mut() {
                                    top.1 = n.max(0) as usize;
                                }
                            }
                            continue;
                        }

                        if is_skip(&stack) {
                            continue;
                        }

                        match word {
                            "par" | "line" => {
                                flush_surrogate(&mut pending_surrogate, &mut out);
                                out.push('\n');
                            }
                            "tab" => {
                                flush_surrogate(&mut pending_surrogate, &mut out);
                                out.push('\t');
                            }
                            "emdash" => {
                                flush_surrogate(&mut pending_surrogate, &mut out);
                                out.push('—');
                            }
                            "endash" => {
                                flush_surrogate(&mut pending_surrogate, &mut out);
                                out.push('–');
                            }
                            "lquote" => {
                                flush_surrogate(&mut pending_surrogate, &mut out);
                                out.push('\u{2018}');
                            }
                            "rquote" => {
                                flush_surrogate(&mut pending_surrogate, &mut out);
                                out.push('\u{2019}');
                            }
                            "ldblquote" => {
                                flush_surrogate(&mut pending_surrogate, &mut out);
                                out.push('\u{201C}');
                            }
                            "rdblquote" => {
                                flush_surrogate(&mut pending_surrogate, &mut out);
                                out.push('\u{201D}');
                            }
                            "bullet" => {
                                flush_surrogate(&mut pending_surrogate, &mut out);
                                out.push('\u{2022}');
                            }
                            "u" => {
                                if let Some(n) = param {
                                    let unit = if n < 0 { (n + 65536) as u16 } else { n as u16 };
                                    if (0xD800..=0xDBFF).contains(&unit) {
                                        flush_surrogate(&mut pending_surrogate, &mut out);
                                        pending_surrogate = Some(unit);
                                    } else if (0xDC00..=0xDFFF).contains(&unit) {
                                        if let Some(hi) = pending_surrogate.take() {
                                            let cp = 0x10000
                                                + (((hi as u32 - 0xD800) << 10)
                                                    | (unit as u32 - 0xDC00));
                                            if let Some(ch) = char::from_u32(cp) {
                                                out.push(ch);
                                            }
                                        }
                                    } else {
                                        flush_surrogate(&mut pending_surrogate, &mut out);
                                        if let Some(ch) = char::from_u32(unit as u32) {
                                            out.push(ch);
                                        }
                                    }
                                    // Skip `uc` ANSI replacement characters immediately following `\uN`.
                                    let mut skip = uc_count(&stack);
                                    while skip > 0 && i < bytes.len() {
                                        if bytes[i] == b'\\'
                                            && i + 3 < bytes.len()
                                            && bytes[i + 1] == b'\''
                                        {
                                            i += 4;
                                        } else if bytes[i] == b'{' || bytes[i] == b'}' {
                                            break;
                                        } else {
                                            i += 1;
                                        }
                                        skip -= 1;
                                    }
                                }
                            }
                            _ => {}
                        }
                    }
                    _ => {
                        i += 1;
                    }
                }
            }
            b => {
                if !is_skip(&stack) {
                    flush_surrogate(&mut pending_surrogate, &mut out);
                    out.push(win1252_char(b));
                }
                i += 1;
            }
        }
    }
    flush_surrogate(&mut pending_surrogate, &mut out);
    // Strip a single trailing newline emitted by RTF's final \par if present.
    if out.ends_with('\n') {
        out.pop();
    }
    out
}

fn win1252_char(b: u8) -> char {
    match b {
        0x80 => '\u{20AC}',
        0x82 => '\u{201A}',
        0x83 => '\u{0192}',
        0x84 => '\u{201E}',
        0x85 => '\u{2026}',
        0x86 => '\u{2020}',
        0x87 => '\u{2021}',
        0x88 => '\u{02C6}',
        0x89 => '\u{2030}',
        0x8A => '\u{0160}',
        0x8B => '\u{2039}',
        0x8C => '\u{0152}',
        0x8E => '\u{017D}',
        0x91 => '\u{2018}',
        0x92 => '\u{2019}',
        0x93 => '\u{201C}',
        0x94 => '\u{201D}',
        0x95 => '\u{2022}',
        0x96 => '\u{2013}',
        0x97 => '\u{2014}',
        0x98 => '\u{02DC}',
        0x99 => '\u{2122}',
        0x9A => '\u{0161}',
        0x9B => '\u{203A}',
        0x9C => '\u{0153}',
        0x9E => '\u{017E}',
        0x9F => '\u{0178}',
        other => other as char,
    }
}
