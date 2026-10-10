//! Markdown manuscript import and publish.
//!
//! Import: every sorted `*.md` file under `dir` becomes one chapter (book 1);
//! `#`-heading lines start a new scene whose title is the heading text. A
//! file that begins with `---` front matter is treated as a single-scene
//! file (positions/ids taken from the front matter, so published scenes and
//! exported interchange prose can be re-imported exactly). Non-`.md` files
//! are ignored.
//!
//! Append semantics (#14 follow-up 2): heading-style chapters continue
//! AFTER the highest existing book-1 chapter, so importing a second
//! manuscript never restarts at 1.1.1 and never overwrites prose files.
//! Front-matter scenes keep their explicit positions; a position already
//! occupied by a different scene id is rejected, while the same id is an
//! intentional update.
//!
//! Safety: the whole folder is read and validated (symlinks and non-regular
//! entries rejected via `DirEntry::file_type`, file size checked from
//! metadata BEFORE reading, duplicate ids/positions and occupied positions
//! detected) BEFORE any store write; the writes then run inside
//! `Store::atomic`, so a malformed later file leaves the store exactly as it
//! was (#14 follow-up 1).
//!
//! Publish (lossless): one front-matter scene file per scene, laid out like
//! interchange prose (`prose/book-NN/ch-NNNNNN/scene-NNNN.md`). Scene text
//! is written byte-exactly — arbitrary Markdown (`#` headings), Unicode and
//! leading/trailing whitespace are all preserved — and the front matter
//! carries the scene id/position/title/status, so publish → re-import is an
//! exact roundtrip. Published output is also a valid interchange prose tree.

use anyhow::{bail, Context, Result};
use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::Path;

use byron_core::chunker;
use byron_core::model::{Scene, SceneStatus};
use byron_core::{Error as CoreError, Position, Scope, Store};

use crate::wire::WireScene;

/// Import a manuscript directory; returns the number of scenes imported.
pub fn import_markdown(store: &Store, dir: &Path) -> Result<usize> {
    if !dir.is_dir() {
        bail!("manuscript directory {} does not exist", dir.display());
    }
    let mut files: Vec<std::path::PathBuf> = collect_md(dir)?;
    files.sort();
    if files.is_empty() {
        bail!("no markdown files under {}", dir.display());
    }

    // Existing book-1 scenes drive append numbering; every existing scene
    // position is owned by its id (a different id may not claim it).
    let mut occupied: HashMap<Position, String> = HashMap::new();
    let mut base_chapter: u32 = 0;
    let mut existing_ids = HashSet::new();
    for s in store.scenes(&Scope::Author)? {
        if s.position.book == 1 {
            base_chapter = base_chapter.max(s.position.chapter);
        }
        existing_ids.insert(s.id.0.clone());
        occupied.insert(s.position, s.id.0.clone());
    }

    // ---- stage every scene (no store writes yet) ----
    let mut staged: Vec<Scene> = Vec::new();
    let mut chapter = base_chapter;
    let mut used_ids: HashSet<String> = HashSet::new();
    let mut used_pos: HashSet<Position> = HashSet::new();
    for file in &files {
        let bytes = read_bounded(file)?;
        let text = String::from_utf8(bytes)
            .with_context(|| format!("{} is not valid UTF-8", file.display()))?;

        if text.starts_with("---\n") {
            let (fm, body) = parse_front_matter_scene(&text)
                .with_context(|| format!("in {}", file.display()))?;
            if fm
                .export_scope
                .as_ref()
                .is_some_and(|scope| !scope.is_author())
                && existing_ids.contains(&fm.scene_id)
            {
                bail!("Cannot replace an existing author scene with scoped kit prose. Import a full Author archive or a full manuscript; import scoped fragments only as new scenes in a separate project.");
            }
            let pos = Position::parse(&fm.position)
                .with_context(|| format!("in {}: bad position", file.display()))?;
            if !used_ids.insert(fm.scene_id.clone()) {
                bail!("duplicate scene id {} in {}", fm.scene_id, file.display());
            }
            if !used_pos.insert(pos) {
                bail!(
                    "duplicate scene position {} in {}",
                    fm.position,
                    file.display()
                );
            }
            if let Some(owner) = occupied.get(&pos) {
                if owner != &fm.scene_id {
                    bail!(
                        "scene position {} is already occupied by scene {owner}; \
                         refusing to overwrite it with scene {} from {}",
                        pos,
                        fm.scene_id,
                        file.display()
                    );
                }
            }
            staged.push(Scene {
                id: byron_core::SceneId::from_string(fm.scene_id.clone()),
                position: pos,
                title: fm.title.clone(),
                text: body,
                status: fm.status,
            });
            continue;
        }

        chapter = chapter
            .checked_add(1)
            .ok_or_else(|| anyhow::anyhow!("book 1 exceeds the chapter limit"))?;
        let mut scene_no: u16 = 0;
        let mut title = String::new();
        let mut lines: Vec<String> = Vec::new();
        let flush = |staged: &mut Vec<Scene>,
                     title: &mut String,
                     lines: &mut Vec<String>,
                     scene_no: &mut u16,
                     used_pos: &mut HashSet<Position>,
                     occupied: &HashMap<Position, String>|
         -> Result<()> {
            if *scene_no == u16::MAX {
                bail!("chapter {chapter} exceeds the scene ordinal limit");
            }
            *scene_no += 1;
            let pos = Position::new(1, chapter, *scene_no);
            if !used_pos.insert(pos) {
                bail!("duplicate scene position {pos}");
            }
            if let Some(owner) = occupied.get(&pos) {
                bail!("scene position {pos} is already occupied by scene {owner}");
            }
            staged.push(Scene {
                id: byron_core::SceneId::new(),
                position: pos,
                title: std::mem::take(title),
                text: normalize_body(lines),
                status: SceneStatus::Written,
            });
            *lines = Vec::new();
            Ok(())
        };
        for line in text.lines() {
            if let Some(h) = heading_text(line) {
                if !title.is_empty() || !lines.is_empty() {
                    flush(
                        &mut staged,
                        &mut title,
                        &mut lines,
                        &mut scene_no,
                        &mut used_pos,
                        &occupied,
                    )?;
                }
                title = h;
            } else {
                lines.push(line.to_string());
            }
        }
        if !title.is_empty() || !lines.is_empty() {
            flush(
                &mut staged,
                &mut title,
                &mut lines,
                &mut scene_no,
                &mut used_pos,
                &occupied,
            )?;
        }
    }

    // ---- apply atomically: any failure rolls the whole import back ----
    let scenes = staged.len();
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
            other => anyhow::anyhow!("markdown import failed: {other}"),
        })?;
    Ok(scenes)
}

/// Read a manuscript file with the size limit enforced from metadata
/// BEFORE any allocation (#14 follow-up 5). Symlinks are rejected: the
/// walker refuses them, and this double-check does not follow links either.
fn read_bounded(file: &Path) -> Result<Vec<u8>> {
    let meta = fs::symlink_metadata(file).with_context(|| format!("stat {}", file.display()))?;
    if !meta.is_file() {
        bail!(
            "{} is not a regular file; manuscript folders must not contain links or special files",
            file.display()
        );
    }
    if meta.len() > crate::import::MAX_FILE_BYTES {
        bail!(
            "{} exceeds the interchange size limit ({} bytes)",
            file.display(),
            crate::import::MAX_FILE_BYTES
        );
    }
    fs::read(file).with_context(|| format!("reading {}", file.display()))
}

/// Collect `*.md` files without ever following symlinks: `DirEntry::file_type`
/// reports the entry itself, so link cycles cannot recurse and linked files
/// or directories are rejected instead of silently included.
fn collect_md(dir: &Path) -> Result<Vec<std::path::PathBuf>> {
    let mut out = Vec::new();
    fn walk(dir: &Path, out: &mut Vec<std::path::PathBuf>) -> Result<()> {
        let mut entries: Vec<_> = fs::read_dir(dir)
            .with_context(|| format!("reading {}", dir.display()))?
            .collect::<std::result::Result<Vec<_>, _>>()?;
        entries.sort_by_key(|e| e.file_name());
        for e in entries {
            let ft = e
                .file_type()
                .with_context(|| format!("stat entry in {}", dir.display()))?;
            let p = e.path();
            if ft.is_symlink() {
                bail!(
                    "{} is a symlink; manuscript folders must not contain links",
                    p.display()
                );
            }
            if ft.is_dir() {
                walk(&p, out)?;
            } else if ft.is_file() {
                if p.extension().map(|x| x == "md").unwrap_or(false) {
                    out.push(p);
                }
            } else {
                bail!("{} is not a regular file", p.display());
            }
        }
        Ok(())
    }
    walk(dir, &mut out)?;
    Ok(out)
}

/// `# Title`, `## Title`, ... — a line of only `#`s is a heading too.
fn heading_text(line: &str) -> Option<String> {
    let hashes = line.len() - line.trim_start_matches('#').len();
    if hashes == 0 || hashes > 6 {
        return None;
    }
    let rest = &line[hashes..];
    if rest.is_empty() {
        Some(String::new())
    } else {
        rest.strip_prefix(' ').map(|t| t.trim().to_string())
    }
}

/// Paragraph-internal blank lines are kept; leading/trailing ones are not.
fn normalize_body(lines: &[String]) -> String {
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

/// Shared front-matter parser: `---\n{single-line JSON or YAML}\n---\n{text}`.
fn parse_front_matter_scene(content: &str) -> Result<(WireScene, String)> {
    let rest = content
        .strip_prefix("---\n")
        .ok_or_else(|| anyhow::anyhow!("missing front matter"))?;
    let idx = rest
        .find("\n---\n")
        .ok_or_else(|| anyhow::anyhow!("unterminated front matter"))?;
    let fm_text = &rest[..idx];
    let fm: WireScene = match serde_json::from_str(fm_text) {
        Ok(v) => v,
        Err(json_err) => serde_yaml::from_str(fm_text).map_err(|yaml_err| {
            anyhow::anyhow!("front matter is neither JSON ({json_err}) nor YAML ({yaml_err})")
        })?,
    };
    if fm.scene_id.is_empty() {
        bail!("front matter has an empty scene_id");
    }
    let after = &rest[idx + 5..];
    let text = after.strip_prefix('\n').unwrap_or(after);
    Ok((fm, text.to_string()))
}

/// Publish the Author-scope manuscript losslessly: one front-matter scene
/// file per scene under `prose/book-NN/ch-NNNNNN/scene-NNNN.md`. Prose is
/// written byte-exactly (arbitrary `#` headings, Unicode, whitespace);
/// front matter preserves ids/positions/titles/status for an exact
/// re-import. Refuses to write into an existing non-empty directory and
/// refuses duplicate scene positions before creating anything.
pub fn publish_markdown(store: &Store, out: &Path) -> Result<()> {
    if out.exists() {
        let non_empty = fs::read_dir(out)
            .with_context(|| format!("reading {}", out.display()))?
            .next()
            .is_some();
        if non_empty {
            bail!(
                "refusing to publish into non-empty directory {}",
                out.display()
            );
        }
    }
    let mut scenes = store.scenes(&Scope::Author)?;
    scenes.sort_by_key(|s| (s.position, s.id.0.clone()));
    ensure_unique_positions(&scenes)?;

    fs::create_dir_all(out)?;
    for s in &scenes {
        let fm = serde_json::to_string(&WireScene::from_model(s))?;
        let body = format!("---\n{fm}\n---\n\n{}", s.text);
        let rel = format!(
            "prose/book-{:02}/ch-{:06}/scene-{:04}.md",
            s.position.book, s.position.chapter, s.position.scene
        );
        let p = out.join(rel);
        if let Some(parent) = p.parent() {
            fs::create_dir_all(parent)?;
        }
        fs::write(&p, body).with_context(|| format!("writing {}", p.display()))?;
    }
    Ok(())
}

/// Prose file names are position-derived: two scenes at one position would
/// silently overwrite each other, so duplicate positions are refused before
/// any write (also used by `export_series`, #14 follow-up 2).
pub(crate) fn ensure_unique_positions(scenes: &[Scene]) -> Result<()> {
    let mut seen: HashSet<Position> = HashSet::new();
    for s in scenes {
        if !seen.insert(s.position) {
            bail!(
                "duplicate scene position {} in the store; \
                 refusing to write position-derived prose files that would overwrite each other",
                s.position
            );
        }
    }
    Ok(())
}
