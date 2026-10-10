//! Markdown manuscript import and publish.
//!
//! Import: every sorted `*.md` file under `dir` becomes one chapter (book 1,
//! chapters numbered in filename order over heading-style files only);
//! `#`-heading lines start a new scene whose title is the heading text.
//! A file that begins with `---` front matter is treated as a single-scene
//! file (positions/ids taken from the front matter, so exported interchange
//! prose can be re-imported). Non-`.md` files are ignored.
//!
//! Publish: the inverse at Author scope — one `ch-NNNNNN.md` per chapter
//! with `## <title>` per scene. Text is written verbatim; re-import is
//! exact when scene text has no `#`-leading lines and no leading/trailing
//! blank lines (import normalises those away in heading-style files).

use anyhow::{bail, Context, Result};
use std::collections::HashSet;
use std::fs;
use std::path::Path;

use byron_core::chunker;
use byron_core::model::{Scene, SceneStatus};
use byron_core::{Scope, Store};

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

    let mut chapter: u32 = 0;
    let mut scenes: usize = 0;
    let mut used_ids: HashSet<String> = HashSet::new();
    let mut used_pos: HashSet<byron_core::Position> = HashSet::new();
    for file in &files {
        let bytes = fs::read(file).with_context(|| format!("reading {}", file.display()))?;
        if bytes.len() as u64 > crate::import::MAX_FILE_BYTES {
            bail!("{} exceeds the interchange size limit", file.display());
        }
        let text = String::from_utf8(bytes)
            .with_context(|| format!("{} is not valid UTF-8", file.display()))?;

        if text.starts_with("---\n") {
            let (fm, body) = parse_front_matter_scene(&text)
                .with_context(|| format!("in {}", file.display()))?;
            let pos = byron_core::Position::parse(&fm.position)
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
            let scene = Scene {
                id: byron_core::SceneId::from_string(fm.scene_id.clone()),
                position: pos,
                title: fm.title.clone(),
                text: body,
                status: fm.status,
            };
            store.upsert_scene(&scene)?;
            chunker::rechunk_scene(store, &scene)?;
            scenes += 1;
            continue;
        }

        chapter += 1;
        let mut scene_no: u16 = 0;
        let mut title = String::new();
        let mut lines: Vec<String> = Vec::new();
        let mut flush =
            |title: &mut String, lines: &mut Vec<String>, scene_no: &mut u16| -> Result<()> {
                if *scene_no == u16::MAX {
                    bail!("chapter {chapter} exceeds the scene ordinal limit");
                }
                *scene_no += 1;
                let text = normalize_body(lines);
                let scene = Scene {
                    id: byron_core::SceneId::new(),
                    position: byron_core::Position::new(1, chapter, *scene_no),
                    title: std::mem::take(title),
                    text,
                    status: SceneStatus::Written,
                };
                if !used_pos.insert(scene.position) {
                    bail!("duplicate scene position {}", scene.position);
                }
                store.upsert_scene(&scene)?;
                chunker::rechunk_scene(store, &scene)?;
                *lines = Vec::new();
                Ok(())
            };
        for line in text.lines() {
            if let Some(h) = heading_text(line) {
                if !title.is_empty() || !lines.is_empty() {
                    flush(&mut title, &mut lines, &mut scene_no)?;
                    scenes += 1;
                }
                title = h;
            } else {
                lines.push(line.to_string());
            }
        }
        if !title.is_empty() || !lines.is_empty() {
            flush(&mut title, &mut lines, &mut scene_no)?;
            scenes += 1;
        }
    }
    Ok(scenes)
}

fn collect_md(dir: &Path) -> Result<Vec<std::path::PathBuf>> {
    let mut out = Vec::new();
    fn walk(dir: &Path, out: &mut Vec<std::path::PathBuf>) -> Result<()> {
        let mut entries: Vec<_> = fs::read_dir(dir)
            .with_context(|| format!("reading {}", dir.display()))?
            .collect::<std::result::Result<Vec<_>, _>>()?;
        entries.sort_by_key(|e| e.file_name());
        for e in entries {
            let p = e.path();
            if p.is_dir() {
                walk(&p, out)?;
            } else if p.extension().map(|x| x == "md").unwrap_or(false) {
                out.push(p);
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

/// Publish the Author-scope manuscript. Validates every scene first; a
/// `#`-leading line in scene text would corrupt re-import, so publishing
/// refuses (with the offending position) before writing anything.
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

    for s in &scenes {
        for line in s.text.lines() {
            if heading_text(line).is_some() {
                bail!(
                    "scene at {} has a `#`-leading line, which cannot round-trip \
                     through published Markdown; edit the scene text first",
                    s.position
                );
            }
        }
    }
    let multi_book = scenes.iter().any(|s| s.position.book != 1);

    let mut by_chapter: std::collections::BTreeMap<(u16, u32), Vec<&Scene>> = Default::default();
    for s in &scenes {
        by_chapter
            .entry((s.position.book, s.position.chapter))
            .or_default()
            .push(s);
    }
    fs::create_dir_all(out)?;
    for ((book, chapter), scenes) in by_chapter {
        let rel = if multi_book {
            format!("book-{book:02}/ch-{chapter:06}.md")
        } else {
            format!("ch-{chapter:06}.md")
        };
        let p = out.join(rel);
        if let Some(parent) = p.parent() {
            fs::create_dir_all(parent)?;
        }
        let mut doc = String::new();
        for s in scenes {
            if !doc.is_empty() {
                doc.push_str("\n\n");
            }
            doc.push_str("## ");
            doc.push_str(&s.title);
            doc.push_str("\n\n");
            doc.push_str(&s.text);
        }
        doc.push('\n');
        fs::write(&p, doc).with_context(|| format!("writing {}", p.display()))?;
    }
    Ok(())
}
