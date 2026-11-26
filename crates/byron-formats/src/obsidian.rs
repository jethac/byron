//! Byron ↔ Obsidian vault export and import.
//!
//! Exports a clean Obsidian vault of Markdown notes with YAML frontmatter
//! (stable IDs, positions, aliases, clocks, tags) and `[[wikilinks]]`
//! connecting entities, facts, scenes, threads, and plan nodes.
//!
//! **CRITICAL SCOPE INVARIANT:**
//! - `Scope::Author` exports full canon, scenes, plan nodes, threads (including
//!   bunnies), and the author's notebook.
//! - Any non-Author scope (`Reader(N)`, `Translator(N)`, `Drafter(N)`) exports
//!   ONLY what that scope can see at bound `N`:
//!   - Zero future facts, zero `Confidence::Proposed` facts, zero fact notes/citations.
//!   - Zero unrevealed entity canonical names (filenames, headings, frontmatter,
//!     and wikilinks use the scope's known alias or generic name).
//!   - Zero future aliases, zero entity `notes`, zero thread `notes`, zero
//!     bunnies, zero future payoffs (`paid_at > N`).
//!   - Zero plan `summary` / author links (only reader-safe `synopsis`).
//!   - Zero notebook files.
//!   - Partially visible scenes are clipped to exact visible chunks.
//!
//! Importing an Obsidian vault maps `.md` notes with YAML frontmatter,
//! `[[wikilinks]]`, `aliases`, and `#tags` into Byron scenes, entities,
//! aliases, **`Confidence::Proposed`** facts (never auto-asserted, with
//! `Provenance::Imported` and insert-if-absent preservation of reviewed facts),
//! threads, plan nodes, and notebook captures.

use anyhow::{bail, Context, Result};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};

use byron_core::chunker;
use byron_core::ids::{AliasId, EntityId, FactId, NodeId, SceneId, ThreadId};
use byron_core::model::{
    Alias, Chunk, Confidence, Entity, EntityKind, Fact, FactObject, NodeStatus, PlanNode,
    Provenance, Scene, SceneStatus, Thread, ThreadStatus,
};
use byron_core::position::StoryTime;
use byron_core::scope::{kind_from_str, kind_str};
use byron_core::{Error as CoreError, Position, Scope, Store};

use crate::cards::read_bounded_file;
use crate::markdown::ensure_unique_positions;
use crate::wire::scope_tag;

const LINKS_FOOTER_MARKER: &str = "\n\n<!-- byron:links -->\n";

/// Summary of an Obsidian vault export.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ObsidianExportReport {
    pub scope: String,
    pub entities: usize,
    pub facts: usize,
    pub scenes: usize,
    pub threads: usize,
    pub plan_nodes: usize,
    pub notebook: usize,
    pub files: usize,
}

/// Options for Obsidian vault import.
#[derive(Debug, Clone, Default)]
pub struct ObsidianImportOptions {
    /// Provenance source label (defaults to vault folder name).
    pub source: Option<String>,
    /// Optional stable key for deterministic id derivation on retries.
    pub request_key: Option<String>,
}

/// Summary of an Obsidian vault import.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ObsidianImportReport {
    pub entities: usize,
    pub aliases: usize,
    pub proposed_facts: usize,
    pub scenes: usize,
    pub threads: usize,
    pub plan_nodes: usize,
    pub notebook: usize,
}

/// Export `store` as seen through `scope` into an Obsidian vault directory at
/// `out`. Refuses an existing non-empty directory before writing anything.
pub fn export_obsidian(
    store: &Store,
    scope: &Scope,
    out: &Path,
    title: &str,
) -> Result<ObsidianExportReport> {
    if out.exists() {
        if !out.is_dir() {
            bail!("{} is not a directory", out.display());
        }
        let non_empty = fs::read_dir(out)
            .with_context(|| format!("reading {}", out.display()))?
            .next()
            .is_some();
        if non_empty {
            bail!(
                "refusing to export Obsidian vault into non-empty directory {}",
                out.display()
            );
        }
    }

    let (files, report) = render_obsidian_vault(store, scope, title)?;

    fs::create_dir_all(out).with_context(|| format!("creating {}", out.display()))?;
    for (rel, content) in &files {
        let full = out.join(rel);
        if let Some(parent) = full.parent() {
            fs::create_dir_all(parent)?;
        }
        fs::write(&full, content).with_context(|| format!("writing {}", full.display()))?;
    }
    Ok(report)
}

/// Render an Obsidian vault in memory as `(relative_path, markdown_text)` pairs
/// (used by both [`export_obsidian`] and dry-run previews).
pub fn render_obsidian_vault(
    store: &Store,
    scope: &Scope,
    title: &str,
) -> Result<(BTreeMap<String, String>, ObsidianExportReport)> {
    let author = scope.is_author();
    let entities = store.entities(scope, None)?;
    let aliases = store.aliases(scope, None)?;
    let facts = store.facts(scope, None, None)?;
    let mut threads = store.threads(scope, author)?;
    let nodes = store.nodes(scope, None)?;
    let mut scenes = store.scenes(scope)?;
    scenes.sort_by_key(|s| (s.position, s.id.0.clone()));
    ensure_unique_positions(&scenes)?;

    // Scope-gate entity display names (identical reveal rules to kit export).
    let mut display_names: HashMap<String, String> = HashMap::new();
    for e in &entities {
        let disp = if author {
            e.canonical.clone()
        } else {
            let known_canon = aliases
                .iter()
                .any(|a| a.entity == e.id && a.name == e.canonical);
            if known_canon {
                e.canonical.clone()
            } else if let Some(al) = store.alias_at(&e.id, scope)? {
                al.name
            } else if let Some(gen) = store.generic_for(&e.id)? {
                gen
            } else {
                format!("[unrevealed {}]", kind_str(e.kind))
            }
        };
        display_names.insert(e.id.as_str().to_string(), disp);
    }

    // Build stable Obsidian note target names (without `.md`) for wikilinks.
    let mut entity_note_names: HashMap<String, String> = HashMap::new();
    for e in &entities {
        let disp = display_names
            .get(e.id.as_str())
            .cloned()
            .unwrap_or_else(|| e.id.as_str().to_string());
        entity_note_names.insert(e.id.as_str().to_string(), note_stem(&disp, e.id.as_str()));
    }

    let hide_thread_titles = matches!(
        scope,
        Scope::Translator { redact, .. } if redact.hide_thread_titles
    );
    let mut thread_note_names: HashMap<String, (String, String)> = HashMap::new();
    for t in &mut threads {
        if let Some(upto) = scope.upto() {
            if t.paid_at.is_some_and(|p| p > *upto) {
                t.paid_at = None;
                if t.status == ThreadStatus::Paid {
                    t.status = ThreadStatus::Open;
                }
            }
        }
        let label = if hide_thread_titles || !author || t.title.trim().is_empty() {
            t.id.as_str().to_string()
        } else {
            t.title.clone()
        };
        let stem = note_stem(&label, t.id.as_str());
        thread_note_names.insert(t.id.as_str().to_string(), (label, stem));
    }

    let mut plan_note_names: HashMap<String, String> = HashMap::new();
    for n in &nodes {
        plan_note_names.insert(
            n.id.as_str().to_string(),
            note_stem(&n.label, n.id.as_str()),
        );
    }

    // Clip scenes to visible chunks under non-Author scopes.
    let mut visible_scenes: Vec<(&Scene, String, Vec<String>)> = Vec::new();
    let ever_chunked: HashSet<String> = store
        .chunks(&Scope::Author, None)?
        .into_iter()
        .map(|c| c.scene.as_str().to_string())
        .collect();
    let mut chunks_by_scene: HashMap<String, Vec<Chunk>> = HashMap::new();
    for c in store.chunks(scope, None)? {
        chunks_by_scene
            .entry(c.scene.as_str().to_string())
            .or_default()
            .push(c);
    }
    for s in &scenes {
        let mut sc_chunks = chunks_by_scene.remove(s.id.as_str()).unwrap_or_default();
        sc_chunks.sort_by_key(|c| c.position);
        let text = if author || !ever_chunked.contains(s.id.as_str()) {
            s.text.clone()
        } else if sc_chunks.is_empty() {
            continue;
        } else {
            clip_visible_prose(&s.text, &sc_chunks)?
        };
        let mut mentioned: Vec<String> = sc_chunks
            .iter()
            .flat_map(|c| c.entities.iter().map(|e| e.as_str().to_string()))
            .filter(|eid| entity_note_names.contains_key(eid))
            .collect();
        mentioned.sort();
        mentioned.dedup();
        visible_scenes.push((s, text, mentioned));
    }

    let mut files: BTreeMap<String, String> = BTreeMap::new();

    // 1. Entities/
    let mut entity_links_index = Vec::new();
    let mut sorted_entities: Vec<&Entity> = entities.iter().collect();
    sorted_entities.sort_by(|a, b| a.id.as_str().cmp(b.id.as_str()));
    for e in &sorted_entities {
        let disp = &display_names[e.id.as_str()];
        let stem = &entity_note_names[e.id.as_str()];
        entity_links_index.push(format!("- [[{stem}|{disp}]] ({})", kind_str(e.kind)));

        let ent_aliases: Vec<&Alias> = aliases.iter().filter(|a| a.entity == e.id).collect();
        let alias_names: Vec<String> = ent_aliases.iter().map(|a| a.name.clone()).collect();
        let byron_aliases: Vec<Value> = ent_aliases
            .iter()
            .map(|a| {
                json!({
                    "id": a.id.as_str(),
                    "name": a.name,
                    "known_from": a.known_from.to_string(),
                    "known_until": a.known_until.map(|p| p.to_string()),
                    "register": a.register,
                })
            })
            .collect();
        let ent_facts: Vec<&Fact> = facts.iter().filter(|f| f.subject == e.id).collect();
        let byron_facts: Vec<Value> = ent_facts
            .iter()
            .map(|f| {
                let (obj_type, obj_val) = match &f.object {
                    FactObject::Literal(l) => ("literal", l.clone()),
                    FactObject::Entity(target) => {
                        if display_names.contains_key(target.as_str()) {
                            ("entity", target.as_str().to_string())
                        } else {
                            ("literal", target.as_str().to_string())
                        }
                    }
                };
                let mut fobj = serde_json::Map::new();
                fobj.insert("id".into(), json!(f.id.as_str()));
                fobj.insert("predicate".into(), json!(f.predicate));
                fobj.insert("object_type".into(), json!(obj_type));
                fobj.insert("object".into(), json!(obj_val));
                fobj.insert("true_from".into(), json!(f.true_from.to_string()));
                if let Some(u) = f.true_until {
                    fobj.insert("true_until".into(), json!(u.to_string()));
                }
                fobj.insert("revealed_at".into(), json!(f.revealed_at.to_string()));
                if let Some(w) = &f.when {
                    fobj.insert("when".into(), json!(w.0));
                }
                if author && !f.note.trim().is_empty() {
                    fobj.insert("note".into(), json!(f.note));
                }
                Value::Object(fobj)
            })
            .collect();

        let mut fm_map = serde_json::Map::new();
        fm_map.insert("byron_type".into(), json!("entity"));
        fm_map.insert("byron_id".into(), json!(e.id.as_str()));
        fm_map.insert("kind".into(), json!(kind_str(e.kind)));
        fm_map.insert("name".into(), json!(disp));
        fm_map.insert("aliases".into(), json!(alias_names));
        if !byron_aliases.is_empty() {
            fm_map.insert("byron_aliases".into(), Value::Array(byron_aliases));
        }
        if !byron_facts.is_empty() {
            fm_map.insert("byron_facts".into(), Value::Array(byron_facts));
        }
        fm_map.insert("tags".into(), json!(["byron", "entity", kind_str(e.kind)]));
        let fm = serde_yaml::to_string(&Value::Object(fm_map))?;

        let mut body = format!("---\n{fm}---\n\n# {disp}\n\n");
        if !ent_aliases.is_empty() {
            body.push_str("## Aliases\n\n");
            for a in &ent_aliases {
                let mut meta = format!("known_from: {}", a.known_from);
                if let Some(u) = a.known_until {
                    meta.push_str(&format!(", known_until: {u}"));
                }
                if let Some(r) = &a.register {
                    meta.push_str(&format!(", register: {r}"));
                }
                body.push_str(&format!("- {} ({meta})\n", a.name));
            }
            body.push('\n');
        }

        if !ent_facts.is_empty() {
            body.push_str("## Canon Facts\n\n");
            for f in &ent_facts {
                let obj_str = match &f.object {
                    FactObject::Literal(l) => l.clone(),
                    FactObject::Entity(target) => {
                        if let (Some(tstem), Some(tdisp)) = (
                            entity_note_names.get(target.as_str()),
                            display_names.get(target.as_str()),
                        ) {
                            format!("[[{tstem}|{tdisp}]]")
                        } else {
                            target.as_str().to_string()
                        }
                    }
                };
                let mut clock = format!(
                    "id: {}, true_from: {}, revealed_at: {}",
                    f.id.as_str(),
                    f.true_from,
                    f.revealed_at
                );
                if let Some(u) = f.true_until {
                    clock.push_str(&format!(", true_until: {u}"));
                }
                if let Some(w) = &f.when {
                    clock.push_str(&format!(", when: {}", w.0));
                }
                if author {
                    let conf = match f.confidence {
                        Confidence::Asserted => "asserted",
                        Confidence::Proposed => "proposed",
                        Confidence::Disputed => "disputed",
                    };
                    clock.push_str(&format!(", confidence: {conf}"));
                }
                body.push_str(&format!(
                    "- **{}**: {obj_str} <!-- {clock} -->\n",
                    f.predicate
                ));
                if author && !f.note.trim().is_empty() {
                    body.push_str(&format!("  - note: {}\n", f.note.replace('\n', " / ")));
                }
            }
            body.push('\n');
        }

        let rel_threads: Vec<&Thread> = threads
            .iter()
            .filter(|t| t.entities.contains(&e.id))
            .collect();
        if !rel_threads.is_empty() {
            body.push_str("## Threads\n\n");
            for t in rel_threads {
                if let Some((tlabel, tstem)) = thread_note_names.get(t.id.as_str()) {
                    body.push_str(&format!("- [[{tstem}|{tlabel}]]\n"));
                }
            }
            body.push('\n');
        }

        if author && !e.notes.trim().is_empty() {
            body.push_str("## Author Notes\n\n");
            body.push_str(&e.notes);
            body.push('\n');
        }

        files.insert(format!("Entities/{stem}.md"), body);
    }

    // 2. Scenes/
    let mut scene_links_index = Vec::new();
    for (s, prose, mentioned) in &visible_scenes {
        let slug = slugify(if s.title.is_empty() {
            "scene"
        } else {
            &s.title
        });
        let stem = format!(
            "{:02}-{:06}-{:04}-{slug}",
            s.position.book, s.position.chapter, s.position.scene
        );
        let label = if s.title.is_empty() {
            s.position.to_string()
        } else {
            format!("{} — {}", s.position, s.title)
        };
        scene_links_index.push(format!("- [[{stem}|{label}]]"));

        let mut fm_map = serde_json::Map::new();
        fm_map.insert("byron_type".into(), json!("scene"));
        fm_map.insert("byron_id".into(), json!(s.id.as_str()));
        fm_map.insert("position".into(), json!(s.position.to_string()));
        fm_map.insert("title".into(), json!(s.title));
        fm_map.insert(
            "status".into(),
            json!(match s.status {
                SceneStatus::Planned => "planned",
                SceneStatus::Drafting => "drafting",
                SceneStatus::Written => "written",
            }),
        );
        if !author {
            fm_map.insert("export_scope".into(), json!(scope_tag(scope)));
        }
        fm_map.insert("tags".into(), json!(["byron", "scene"]));
        let fm = serde_yaml::to_string(&Value::Object(fm_map))?;

        let mut body = format!("---\n{fm}---\n\n{prose}");
        let mut footer_lines = Vec::new();
        if !mentioned.is_empty() {
            let links: Vec<String> = mentioned
                .iter()
                .filter_map(|eid| {
                    let estem = entity_note_names.get(eid)?;
                    let edisp = display_names.get(eid)?;
                    Some(format!("[[{estem}|{edisp}]]"))
                })
                .collect();
            if !links.is_empty() {
                footer_lines.push(format!("Entities: {}", links.join(", ")));
            }
        }
        let covering: Vec<String> = nodes
            .iter()
            .filter(|n| n.span.0 <= s.position && n.span.1.is_none_or(|u| s.position < u))
            .filter_map(|n| {
                let pstem = plan_note_names.get(n.id.as_str())?;
                Some(format!("[[{pstem}|{}]]", n.label))
            })
            .collect();
        if !covering.is_empty() {
            footer_lines.push(format!("Plan: {}", covering.join(", ")));
        }
        if !footer_lines.is_empty() {
            body.push_str(LINKS_FOOTER_MARKER);
            body.push_str(&footer_lines.join("\n"));
            body.push('\n');
        }
        files.insert(format!("Scenes/{stem}.md"), body);
    }

    // 3. Threads/
    let mut thread_links_index = Vec::new();
    for t in &threads {
        let (tlabel, tstem) = &thread_note_names[t.id.as_str()];
        let status_s = match t.status {
            ThreadStatus::Bunny => "bunny",
            ThreadStatus::Open => "open",
            ThreadStatus::Paid => "paid",
            ThreadStatus::Dropped => "dropped",
        };
        thread_links_index.push(format!("- [[{tstem}|{tlabel}]] ({status_s})"));

        let visible_thread_entities: Vec<&str> = t
            .entities
            .iter()
            .map(|eid| eid.as_str())
            .filter(|eid| display_names.contains_key(*eid))
            .collect();
        let fm = serde_yaml::to_string(&json!({
            "byron_type": "thread",
            "byron_id": t.id.as_str(),
            "title": tlabel,
            "status": status_s,
            "opened_at": t.opened_at.map(|p| p.to_string()),
            "paid_at": t.paid_at.map(|p| p.to_string()),
            "max_gap": t.max_gap,
            "load_bearing": t.load_bearing,
            "entities": visible_thread_entities,
            "tags": ["byron", "thread", status_s],
        }))?;
        let mut body = format!("---\n{fm}---\n\n# {tlabel}\n\n");
        let ent_links: Vec<String> = t
            .entities
            .iter()
            .filter_map(|eid| {
                let estem = entity_note_names.get(eid.as_str())?;
                let edisp = display_names.get(eid.as_str())?;
                Some(format!("- [[{estem}|{edisp}]]"))
            })
            .collect();
        if !ent_links.is_empty() {
            body.push_str("## Entities\n\n");
            body.push_str(&ent_links.join("\n"));
            body.push_str("\n\n");
        }
        if author && !t.notes.trim().is_empty() {
            body.push_str("## Author Notes\n\n");
            body.push_str(&t.notes);
            body.push('\n');
        }
        files.insert(format!("Threads/{tstem}.md"), body);
    }

    // 4. Plan/
    let mut plan_links_index = Vec::new();
    for n in &nodes {
        let pstem = &plan_note_names[n.id.as_str()];
        let status_s = match n.status {
            NodeStatus::Planned => "planned",
            NodeStatus::Drafted => "drafted",
            NodeStatus::Written => "written",
            NodeStatus::Cut => "cut",
        };
        plan_links_index.push(format!("- [[{pstem}|{}]] ({})", n.label, n.span.0));

        let mut plan_fm = serde_json::Map::new();
        plan_fm.insert("byron_type".into(), json!("plan"));
        plan_fm.insert("byron_id".into(), json!(n.id.as_str()));
        plan_fm.insert(
            "parent".into(),
            json!(n.parent.as_ref().map(|p| p.as_str())),
        );
        plan_fm.insert("order".into(), json!(n.order));
        plan_fm.insert("label".into(), json!(n.label));
        plan_fm.insert("from".into(), json!(n.span.0.to_string()));
        plan_fm.insert("until".into(), json!(n.span.1.map(|u| u.to_string())));
        plan_fm.insert("status".into(), json!(status_s));
        if author && !n.threads.is_empty() {
            let tids: Vec<&str> = n
                .threads
                .iter()
                .map(|t| t.as_str())
                .filter(|t| thread_note_names.contains_key(*t))
                .collect();
            if !tids.is_empty() {
                plan_fm.insert("threads".into(), json!(tids));
            }
        }
        plan_fm.insert("tags".into(), json!(["byron", "plan"]));
        let fm = serde_yaml::to_string(&Value::Object(plan_fm))?;
        let mut body = format!("---\n{fm}---\n\n# {}\n\n", n.label);
        if let Some(pid) = &n.parent {
            if let Some(parent_stem) = plan_note_names.get(pid.as_str()) {
                body.push_str(&format!("Parent: [[{parent_stem}]]\n\n"));
            }
        }
        if let Some(syn) = &n.synopsis {
            if !syn.trim().is_empty() {
                body.push_str("## Synopsis\n\n");
                body.push_str(syn);
                body.push_str("\n\n");
            }
        }
        if author {
            if !n.summary.trim().is_empty() {
                body.push_str("## Summary\n\n");
                body.push_str(&n.summary);
                body.push_str("\n\n");
            }
            if !n.threads.is_empty() {
                let tlinks: Vec<String> = n
                    .threads
                    .iter()
                    .filter_map(|tid| {
                        let (tl, ts) = thread_note_names.get(tid.as_str())?;
                        Some(format!("- [[{ts}|{tl}]]"))
                    })
                    .collect();
                if !tlinks.is_empty() {
                    body.push_str("## Threads\n\n");
                    body.push_str(&tlinks.join("\n"));
                    body.push('\n');
                }
            }
        }
        files.insert(format!("Plan/{pstem}.md"), body);
    }

    // 5. Notebook/ (Author ONLY — never emitted in non-Author scopes!)
    let mut notebook_count = 0usize;
    if author {
        for (nid, text, created) in store.notebook(&Scope::Author)? {
            let fm = serde_yaml::to_string(&json!({
                "byron_type": "note",
                "byron_id": nid,
                "created_at": created,
                "tags": ["byron", "notebook"],
            }))?;
            files.insert(
                format!("Notebook/{nid}.md"),
                format!("---\n{fm}---\n\n{text}\n"),
            );
            notebook_count += 1;
        }
    }

    // 6. Index.md
    let index_fm = serde_yaml::to_string(&json!({
        "byron_vault": 1,
        "title": title,
        "scope": scope_tag(scope),
        "upto": scope.upto().map(|p| p.to_string()),
        "generator": crate::export::GENERATOR,
    }))?;
    let mut index_body = format!("---\n{index_fm}---\n\n# {title}\n\n");
    if !scene_links_index.is_empty() {
        index_body.push_str("## Scenes\n\n");
        index_body.push_str(&scene_links_index.join("\n"));
        index_body.push_str("\n\n");
    }
    if !entity_links_index.is_empty() {
        index_body.push_str("## Entities\n\n");
        index_body.push_str(&entity_links_index.join("\n"));
        index_body.push_str("\n\n");
    }
    if !thread_links_index.is_empty() {
        index_body.push_str("## Threads\n\n");
        index_body.push_str(&thread_links_index.join("\n"));
        index_body.push_str("\n\n");
    }
    if !plan_links_index.is_empty() {
        index_body.push_str("## Plan\n\n");
        index_body.push_str(&plan_links_index.join("\n"));
        index_body.push('\n');
    }
    files.insert("Index.md".to_string(), index_body);

    let report = ObsidianExportReport {
        scope: scope_tag(scope),
        entities: entities.len(),
        facts: facts.len(),
        scenes: visible_scenes.len(),
        threads: threads.len(),
        plan_nodes: nodes.len(),
        notebook: notebook_count,
        files: files.len(),
    };
    Ok((files, report))
}

// --------------------------------------------------------------- Import ----

/// Import an Obsidian vault folder (`.md` notes with YAML frontmatter,
/// `[[wikilinks]]`, `aliases`, `#tags`) into `store` atomically.
///
/// All imported facts are strictly `Confidence::Proposed` with
/// `Provenance::Imported` (never auto-asserted; existing reviewed facts are
/// never overwritten). Scoped vault scenes (`export_scope != author`) cannot
/// replace existing Author scenes.
pub fn import_obsidian(
    store: &Store,
    dir: &Path,
    opts: &ObsidianImportOptions,
) -> Result<ObsidianImportReport> {
    if !dir.is_dir() {
        bail!("Obsidian vault directory {} does not exist", dir.display());
    }
    let md_files = collect_vault_md(dir)?;
    if md_files.is_empty() {
        bail!("no Markdown (.md) notes found under {}", dir.display());
    }

    let source = opts.source.clone().unwrap_or_else(|| {
        dir.file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_else(|| "obsidian_vault".to_string())
    });

    // Read every Markdown note once, compute a deterministic vault content
    // fingerprint (independent of directory basename), and check whether any
    // generated `Index.md` marks this vault as non-Author scoped.
    let mut loaded_notes: Vec<(String, PathBuf, String)> = Vec::with_capacity(md_files.len());
    let mut fp_seed = String::new();
    let mut vault_is_scoped = false;
    for full in &md_files {
        let rel = full
            .strip_prefix(dir)
            .unwrap_or(full)
            .to_string_lossy()
            .replace('\\', "/");
        let bytes = read_bounded_file(full)?;
        let raw = String::from_utf8(bytes)
            .with_context(|| format!("{} is not valid UTF-8", full.display()))?
            .replace("\r\n", "\n");
        fp_seed.push_str(&rel);
        fp_seed.push('\u{1f}');
        fp_seed.push_str(&raw);
        fp_seed.push('\u{1e}');
        let (fm_peek, _) = split_yaml_frontmatter(&raw)
            .with_context(|| format!("parsing frontmatter in {rel}"))?;
        if fm_peek.get("byron_vault").is_some() {
            if let Some(sc) = fm_peek.get("scope").and_then(Value::as_str) {
                if !sc.eq_ignore_ascii_case("author") {
                    vault_is_scoped = true;
                }
            }
        }
        loaded_notes.push((rel, full.clone(), raw));
    }
    let vault_fp = derived_id("vfp", &fp_seed);
    let id_scope = opts.request_key.as_deref().unwrap_or(&vault_fp);

    let mut existing_scene_ids: HashSet<String> = HashSet::new();
    let mut existing_scene_pos: HashMap<String, Position> = HashMap::new();
    let mut occupied_positions: HashMap<Position, String> = HashMap::new();
    let mut base_chapter: u32 = 0;
    for s in store.scenes(&Scope::Author)? {
        if s.position.book == 1 {
            base_chapter = base_chapter.max(s.position.chapter);
        }
        existing_scene_ids.insert(s.id.0.clone());
        existing_scene_pos.insert(s.id.0.clone(), s.position);
        occupied_positions.insert(s.position, s.id.0.clone());
    }
    let existing_notes: HashSet<String> = store
        .notebook(&Scope::Author)?
        .into_iter()
        .map(|(_, body, _)| body)
        .collect();

    let mut staged_entities: Vec<Entity> = Vec::new();
    let mut staged_aliases: Vec<Alias> = Vec::new();
    let mut staged_facts: Vec<Fact> = Vec::new();
    let mut staged_scenes: Vec<Scene> = Vec::new();
    let mut staged_threads: Vec<Thread> = Vec::new();
    let mut staged_plans: Vec<PlanNode> = Vec::new();
    let mut staged_notes: Vec<String> = Vec::new();
    let mut next_scene_no: u16 = 0;
    let mut used_pos: HashSet<Position> = HashSet::new();
    let mut used_scene_ids: HashMap<String, String> = HashMap::new();
    let mut raw_entity_links: Vec<(EntityId, String, Vec<String>, Vec<String>)> = Vec::new();
    let mut deferred_bullet_facts: Vec<(EntityId, String, String, String, String, usize)> =
        Vec::new();
    let mut deferred_thread_links: Vec<(usize, Vec<String>)> = Vec::new();
    let mut deferred_plan_links: Vec<(usize, Vec<String>)> = Vec::new();
    let mut name_to_entity_id: HashMap<String, EntityId> = HashMap::new();
    let mut name_to_thread_id: HashMap<String, ThreadId> = HashMap::new();

    for e in store.entities(&Scope::Author, None)? {
        name_to_entity_id.insert(e.canonical.to_lowercase(), e.id);
    }
    for t in store.threads(&Scope::Author, true)? {
        if !t.title.is_empty() {
            name_to_thread_id.insert(t.title.to_lowercase(), t.id);
        }
    }

    let at_start = Position::new(1, 1, 1);

    for (rel, full, raw) in &loaded_notes {
        let (fm, body) =
            split_yaml_frontmatter(raw).with_context(|| format!("parsing frontmatter in {rel}"))?;

        // Skip generated vault index notes.
        if fm.get("byron_vault").is_some() {
            continue;
        }

        let fm_type = fm
            .get("byron_type")
            .and_then(Value::as_str)
            .map(str::to_ascii_lowercase);
        let inline_tags = extract_inline_tags(&body);
        let mut all_tags = extract_fm_string_list(fm.get("tags").or_else(|| fm.get("tag")));
        for t in inline_tags {
            if !all_tags.contains(&t) {
                all_tags.push(t);
            }
        }
        let wikilinks = extract_wikilinks(&body);
        let fm_aliases = extract_fm_string_list(fm.get("aliases").or_else(|| fm.get("alias")));
        let top_folder = rel.split('/').next().unwrap_or("").to_ascii_lowercase();
        let file_stem = full
            .file_stem()
            .map(|s| s.to_string_lossy().into_owned())
            .unwrap_or_else(|| "Untitled".to_string());

        let detected = classify_note(fm_type.as_deref(), &fm, &top_folder, &all_tags);

        match detected {
            NoteRole::Scene => {
                // Scoped-import guard: refuse to overwrite an Author scene with clipped kit prose.
                let note_is_scoped = vault_is_scoped
                    || fm
                        .get("export_scope")
                        .and_then(Value::as_str)
                        .is_some_and(|s| !s.eq_ignore_ascii_case("author"));
                // Resolve scene ID before position so retries of positionless scenes
                // reuse their stored position instead of migrating to a new chapter.
                let sid = match fm.get("byron_id").and_then(Value::as_str) {
                    Some(id) if !id.trim().is_empty() => SceneId::from_string(id.trim()),
                    _ => SceneId::from_string(derived_id(
                        "sc",
                        &format!("obs_scene\u{1f}{id_scope}\u{1f}{rel}"),
                    )),
                };
                if let Some(first_rel) = used_scene_ids.insert(sid.0.clone(), rel.clone()) {
                    bail!(
                        "duplicate scene id `{}` in `{first_rel}` and `{rel}`",
                        sid.as_str()
                    );
                }
                if note_is_scoped && existing_scene_ids.contains(sid.as_str()) {
                    bail!(
                        "Cannot replace existing author scene `{}` with scoped Obsidian scene ({rel}).",
                        sid.as_str()
                    );
                }
                let pos = match fm.get("position").and_then(Value::as_str) {
                    Some(p) => Position::parse(p)
                        .with_context(|| format!("bad position `{p}` in {rel}"))?,
                    None => match existing_scene_pos.get(sid.as_str()).copied() {
                        Some(existing_pos) => existing_pos,
                        None => {
                            next_scene_no += 1;
                            Position::new(1, base_chapter + 1, next_scene_no)
                        }
                    },
                };
                if note_is_scoped && occupied_positions.contains_key(&pos) {
                    bail!(
                        "Cannot replace existing author scene at position {pos} with scoped Obsidian scene ({rel})."
                    );
                }
                if !used_pos.insert(pos) {
                    bail!("duplicate scene position {pos} in Obsidian vault ({rel})");
                }
                if let Some(owner) = occupied_positions.get(&pos) {
                    if owner != sid.as_str() {
                        bail!("scene position {pos} is already occupied by scene {owner}");
                    }
                }
                let title = fm
                    .get("title")
                    .and_then(Value::as_str)
                    .map(str::to_string)
                    .unwrap_or_else(|| file_stem.clone());
                let status = match fm.get("status").and_then(Value::as_str) {
                    Some("planned") => SceneStatus::Planned,
                    Some("drafting") => SceneStatus::Drafting,
                    _ => SceneStatus::Written,
                };
                let clean_prose = body
                    .split_once(LINKS_FOOTER_MARKER)
                    .map(|(p, _)| p.to_string())
                    .unwrap_or_else(|| body.trim_end_matches('\n').to_string());
                staged_scenes.push(Scene {
                    id: sid,
                    position: pos,
                    title,
                    text: clean_prose,
                    status,
                });
            }
            NoteRole::Entity(kind) => {
                let name = fm
                    .get("name")
                    .or_else(|| fm.get("title"))
                    .and_then(Value::as_str)
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(str::to_string)
                    .or_else(|| first_h1(&body))
                    .unwrap_or_else(|| file_stem.clone());
                let eid = match fm.get("byron_id").and_then(Value::as_str) {
                    Some(id) if !id.trim().is_empty() => EntityId::from_string(id.trim()),
                    _ => EntityId::from_string(derived_id(
                        "ent",
                        &format!("obs_ent\u{1f}{id_scope}\u{1f}{rel}\u{1f}{name}"),
                    )),
                };
                name_to_entity_id.insert(name.to_lowercase(), eid.clone());
                name_to_entity_id.insert(file_stem.to_lowercase(), eid.clone());

                let author_notes = extract_section(&body, "Author Notes").unwrap_or_else(|| {
                    if fm_type.is_none() {
                        extract_human_prose(&body)
                    } else {
                        String::new()
                    }
                });
                staged_entities.push(Entity {
                    id: eid.clone(),
                    kind,
                    canonical: name.clone(),
                    notes: author_notes,
                });

                // Prefer structured `byron_aliases` (preserves id/dates/register);
                // fall back to plain `aliases` list for human-authored notes.
                let mut covered_alias_names: HashSet<String> = HashSet::new();
                if let Some(arr) = fm.get("byron_aliases").and_then(Value::as_array) {
                    for item in arr {
                        let Some(obj) = item.as_object() else {
                            continue;
                        };
                        let Some(al_name) = obj
                            .get("name")
                            .and_then(Value::as_str)
                            .map(str::trim)
                            .filter(|s| !s.is_empty())
                        else {
                            continue;
                        };
                        let aid = obj
                            .get("id")
                            .and_then(Value::as_str)
                            .map(str::trim)
                            .filter(|s| !s.is_empty())
                            .map(AliasId::from_string)
                            .unwrap_or_else(|| {
                                AliasId::from_string(derived_id(
                                    "al",
                                    &format!("obs_al\u{1f}{}\u{1f}{al_name}", eid.as_str()),
                                ))
                            });
                        let known_from = obj
                            .get("known_from")
                            .and_then(Value::as_str)
                            .and_then(|s| Position::parse(s).ok())
                            .unwrap_or(at_start);
                        let known_until = obj
                            .get("known_until")
                            .and_then(Value::as_str)
                            .and_then(|s| Position::parse(s).ok());
                        let register = obj
                            .get("register")
                            .and_then(Value::as_str)
                            .map(str::to_string);
                        covered_alias_names.insert(al_name.to_string());
                        staged_aliases.push(Alias {
                            id: aid,
                            entity: eid.clone(),
                            name: al_name.to_string(),
                            known_from,
                            known_until,
                            register,
                        });
                    }
                }
                let default_from = fm
                    .get("known_from")
                    .and_then(Value::as_str)
                    .and_then(|s| Position::parse(s).ok())
                    .unwrap_or(at_start);
                for al_name in &fm_aliases {
                    if al_name.is_empty() || covered_alias_names.contains(al_name) {
                        continue;
                    }
                    let aid = AliasId::from_string(derived_id(
                        "al",
                        &format!("obs_al\u{1f}{}\u{1f}{al_name}", eid.as_str()),
                    ));
                    staged_aliases.push(Alias {
                        id: aid,
                        entity: eid.clone(),
                        name: al_name.clone(),
                        known_from: default_from,
                        known_until: None,
                        register: None,
                    });
                }

                // Prefer structured lossless `byron_facts` (handles entity targets and
                // multiline strings + exact clocks); fall back to Markdown bullet parser
                // for human-authored notes. Always Confidence::Proposed!
                if let Some(arr) = fm.get("byron_facts").and_then(Value::as_array) {
                    for (fidx, item) in arr.iter().enumerate() {
                        let Some(obj) = item.as_object() else {
                            continue;
                        };
                        let Some(pred) = obj
                            .get("predicate")
                            .and_then(Value::as_str)
                            .map(str::trim)
                            .filter(|s| !s.is_empty())
                        else {
                            continue;
                        };
                        let Some(raw_obj) = obj.get("object").and_then(Value::as_str) else {
                            continue;
                        };
                        let object = match obj.get("object_type").and_then(Value::as_str) {
                            Some("entity") => FactObject::Entity(EntityId::from_string(raw_obj)),
                            _ => FactObject::Literal(raw_obj.to_string()),
                        };
                        let fid = obj
                            .get("id")
                            .and_then(Value::as_str)
                            .map(str::trim)
                            .filter(|s| !s.is_empty())
                            .map(FactId::from_string)
                            .unwrap_or_else(|| {
                                FactId::from_string(derived_id(
                                    "fact",
                                    &format!(
                                        "obs_fact\u{1f}{id_scope}\u{1f}{}\u{1f}{pred}\u{1f}{raw_obj}\u{1f}{fidx}",
                                        eid.as_str()
                                    ),
                                ))
                            });
                        let true_from = obj
                            .get("true_from")
                            .and_then(Value::as_str)
                            .and_then(|s| Position::parse(s).ok())
                            .unwrap_or(at_start);
                        let true_until = obj
                            .get("true_until")
                            .and_then(Value::as_str)
                            .and_then(|s| Position::parse(s).ok());
                        let revealed_at = obj
                            .get("revealed_at")
                            .and_then(Value::as_str)
                            .and_then(|s| Position::parse(s).ok())
                            .unwrap_or(at_start);
                        let when = obj
                            .get("when")
                            .and_then(Value::as_str)
                            .filter(|s| !s.is_empty())
                            .map(|s| StoryTime(s.to_string()));
                        let note = obj
                            .get("note")
                            .and_then(Value::as_str)
                            .map(str::to_string)
                            .unwrap_or_else(|| format!("Imported from Obsidian note `{rel}`"));
                        staged_facts.push(Fact {
                            id: fid,
                            subject: eid.clone(),
                            predicate: pred.to_string(),
                            object,
                            true_from,
                            true_until,
                            revealed_at,
                            known_by: Vec::new(),
                            provenance: Provenance::Imported {
                                source: format!("{source}:{rel}"),
                            },
                            // CRITICAL: never auto-assert imported facts!
                            confidence: Confidence::Proposed,
                            note,
                            when,
                        });
                    }
                } else {
                    for (fidx, (pred, val, clock_comment)) in
                        parse_bullet_facts(&body).into_iter().enumerate()
                    {
                        deferred_bullet_facts.push((
                            eid.clone(),
                            rel.clone(),
                            pred,
                            val,
                            clock_comment,
                            fidx,
                        ));
                    }
                }

                // For human-authored notes (not Byron-generated entity exports), turn
                // wikilinks & custom `#tags` into Proposed facts once all entities are indexed.
                let links_for_facts = if fm_type.as_deref() == Some("entity") {
                    Vec::new()
                } else {
                    wikilinks
                };
                raw_entity_links.push((eid, rel.clone(), links_for_facts, all_tags));
            }
            NoteRole::Thread => {
                let title = fm
                    .get("title")
                    .and_then(Value::as_str)
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(str::to_string)
                    .or_else(|| first_h1(&body))
                    .unwrap_or_else(|| file_stem.clone());
                let tid = match fm.get("byron_id").and_then(Value::as_str) {
                    Some(id) if !id.trim().is_empty() => ThreadId::from_string(id.trim()),
                    _ => ThreadId::from_string(derived_id(
                        "thr",
                        &format!("obs_thr\u{1f}{id_scope}\u{1f}{rel}\u{1f}{title}"),
                    )),
                };
                name_to_thread_id.insert(title.to_lowercase(), tid.clone());
                name_to_thread_id.insert(file_stem.to_lowercase(), tid.clone());

                let opened_at = fm
                    .get("opened_at")
                    .and_then(Value::as_str)
                    .and_then(|s| Position::parse(s).ok());
                let paid_at = fm
                    .get("paid_at")
                    .and_then(Value::as_str)
                    .and_then(|s| Position::parse(s).ok());
                let status = match fm.get("status").and_then(Value::as_str) {
                    Some("open") if opened_at.is_some() => ThreadStatus::Open,
                    Some("paid") if opened_at.is_some() => ThreadStatus::Paid,
                    Some("dropped") if opened_at.is_some() => ThreadStatus::Dropped,
                    _ if opened_at.is_some() => ThreadStatus::Open,
                    _ => ThreadStatus::Bunny,
                };
                let fm_entities: Vec<EntityId> = fm
                    .get("entities")
                    .and_then(Value::as_array)
                    .map(|arr| {
                        arr.iter()
                            .filter_map(Value::as_str)
                            .map(str::trim)
                            .filter(|s| !s.is_empty())
                            .map(EntityId::from_string)
                            .collect()
                    })
                    .unwrap_or_default();
                let notes = extract_section(&body, "Author Notes").unwrap_or_else(|| {
                    if fm_type.is_none() {
                        extract_human_prose(&body)
                    } else {
                        String::new()
                    }
                });
                let t_idx = staged_threads.len();
                if fm_entities.is_empty() && !wikilinks.is_empty() {
                    deferred_thread_links.push((t_idx, wikilinks));
                }
                staged_threads.push(Thread {
                    id: tid,
                    title,
                    status,
                    opened_at,
                    paid_at,
                    max_gap: fm.get("max_gap").and_then(Value::as_u64).map(|n| n as u32),
                    load_bearing: fm
                        .get("load_bearing")
                        .and_then(Value::as_bool)
                        .unwrap_or(false),
                    entities: fm_entities,
                    notes,
                });
            }
            NoteRole::Plan => {
                let label = fm
                    .get("label")
                    .and_then(Value::as_str)
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(str::to_string)
                    .or_else(|| first_h1(&body))
                    .unwrap_or_else(|| file_stem.clone());
                let nid = match fm.get("byron_id").and_then(Value::as_str) {
                    Some(id) if !id.trim().is_empty() => NodeId::from_string(id.trim()),
                    _ => NodeId::from_string(derived_id(
                        "node",
                        &format!("obs_plan\u{1f}{id_scope}\u{1f}{rel}\u{1f}{label}"),
                    )),
                };
                let from = fm
                    .get("from")
                    .and_then(Value::as_str)
                    .and_then(|s| Position::parse(s).ok())
                    .unwrap_or(at_start);
                let until = fm
                    .get("until")
                    .and_then(Value::as_str)
                    .and_then(|s| Position::parse(s).ok());
                let parent = fm
                    .get("parent")
                    .and_then(Value::as_str)
                    .filter(|s| !s.trim().is_empty())
                    .map(NodeId::from_string);
                let order = fm.get("order").and_then(Value::as_u64).unwrap_or(0) as u32;
                let status = match fm.get("status").and_then(Value::as_str) {
                    Some("drafted") => NodeStatus::Drafted,
                    Some("written") => NodeStatus::Written,
                    Some("cut") => NodeStatus::Cut,
                    _ => NodeStatus::Planned,
                };
                let synopsis = extract_section(&body, "Synopsis").filter(|s| !s.is_empty());
                let summary = extract_section(&body, "Summary").unwrap_or_else(|| {
                    if fm_type.is_none() && synopsis.is_none() {
                        extract_human_prose(&body)
                    } else {
                        String::new()
                    }
                });
                let fm_threads: Vec<ThreadId> = fm
                    .get("threads")
                    .and_then(Value::as_array)
                    .map(|arr| {
                        arr.iter()
                            .filter_map(Value::as_str)
                            .map(str::trim)
                            .filter(|s| !s.is_empty())
                            .map(ThreadId::from_string)
                            .collect()
                    })
                    .unwrap_or_default();
                let p_idx = staged_plans.len();
                if fm_threads.is_empty() && !wikilinks.is_empty() {
                    deferred_plan_links.push((p_idx, wikilinks));
                }
                staged_plans.push(PlanNode {
                    id: nid,
                    parent,
                    order,
                    label,
                    span: (from, until),
                    summary,
                    synopsis_provenance: synopsis.as_ref().map(|_| Provenance::Imported {
                        source: format!("{source}:{rel}"),
                    }),
                    synopsis,
                    threads: fm_threads,
                    facts_to_establish: Vec::new(),
                    facts_to_plant: Vec::new(),
                    status,
                });
            }
            NoteRole::Notebook => {
                let text = body.trim().to_string();
                if !text.is_empty() && !existing_notes.contains(&text) {
                    staged_notes.push(text);
                }
            }
        }
    }

    // Resolve human-authored Markdown bullet facts (resolving pure `[[Entity]]` targets).
    for (eid, rel, pred, val, clock_comment, fidx) in deferred_bullet_facts {
        let (true_from, true_until, revealed_at, when, fid_hint) =
            parse_fact_clock_hint(&clock_comment, at_start);
        let fid = fid_hint.unwrap_or_else(|| {
            FactId::from_string(derived_id(
                "fact",
                &format!(
                    "obs_fact\u{1f}{id_scope}\u{1f}{}\u{1f}{pred}\u{1f}{val}\u{1f}{fidx}",
                    eid.as_str()
                ),
            ))
        });
        let object = resolve_single_wikilink(&val, &name_to_entity_id)
            .map(FactObject::Entity)
            .unwrap_or(FactObject::Literal(val));
        staged_facts.push(Fact {
            id: fid,
            subject: eid,
            predicate: pred,
            object,
            true_from,
            true_until,
            revealed_at,
            known_by: Vec::new(),
            provenance: Provenance::Imported {
                source: format!("{source}:{rel}"),
            },
            // CRITICAL: never auto-assert imported facts!
            confidence: Confidence::Proposed,
            note: format!("Imported from Obsidian note `{rel}`"),
            when,
        });
    }

    // Resolve wikilink-based thread participants & plan-to-thread links.
    for (t_idx, links) in deferred_thread_links {
        let ent_list = &mut staged_threads[t_idx].entities;
        for link in links {
            if let Some(eid) = name_to_entity_id.get(&link.to_lowercase()) {
                if !ent_list.contains(eid) {
                    ent_list.push(eid.clone());
                }
            }
        }
    }
    for (p_idx, links) in deferred_plan_links {
        let thr_list = &mut staged_plans[p_idx].threads;
        for link in links {
            if let Some(tid) = name_to_thread_id.get(&link.to_lowercase()) {
                if !thr_list.contains(tid) {
                    thr_list.push(tid.clone());
                }
            }
        }
    }

    // Turn entity wikilinks & custom `#tags` into Proposed facts (skipping built-in `byron`/`entity` tags).
    for (eid, rel, links, tags) in raw_entity_links {
        for link_target in links {
            let clean = link_target.trim();
            if clean.is_empty() {
                continue;
            }
            let obj = match name_to_entity_id.get(&clean.to_lowercase()) {
                Some(target_id) if target_id != &eid => FactObject::Entity(target_id.clone()),
                _ => FactObject::Literal(clean.to_string()),
            };
            let fid = FactId::from_string(derived_id(
                "fact",
                &format!(
                    "obs_link\u{1f}{id_scope}\u{1f}{}\u{1f}{clean}",
                    eid.as_str()
                ),
            ));
            staged_facts.push(Fact {
                id: fid,
                subject: eid.clone(),
                predicate: "links_to".to_string(),
                object: obj,
                true_from: at_start,
                true_until: None,
                revealed_at: at_start,
                known_by: Vec::new(),
                provenance: Provenance::Imported {
                    source: format!("{source}:{rel}"),
                },
                confidence: Confidence::Proposed,
                note: format!("Wikilink [[{clean}]] from Obsidian note `{rel}`"),
                when: None,
            });
        }
        for tag in tags {
            let low = tag.to_ascii_lowercase();
            if matches!(
                low.as_str(),
                "byron"
                    | "entity"
                    | "character"
                    | "place"
                    | "object"
                    | "faction"
                    | "concept"
                    | "rule"
            ) {
                continue;
            }
            let fid = FactId::from_string(derived_id(
                "fact",
                &format!("obs_tag\u{1f}{id_scope}\u{1f}{}\u{1f}{tag}", eid.as_str()),
            ));
            staged_facts.push(Fact {
                id: fid,
                subject: eid.clone(),
                predicate: "tag".to_string(),
                object: FactObject::Literal(tag.clone()),
                true_from: at_start,
                true_until: None,
                revealed_at: at_start,
                known_by: Vec::new(),
                provenance: Provenance::Imported {
                    source: format!("{source}:{rel}"),
                },
                confidence: Confidence::Proposed,
                note: format!("Tag #{tag} from Obsidian note `{rel}`"),
                when: None,
            });
        }
    }

    // Topological order for PlanNodes (arbitrary depth) so parents always precede children.
    let staged_plans = topo_sort_plans(staged_plans);

    let mut inserted_facts = 0usize;
    store
        .atomic(|s| {
            let existing_aliases: HashSet<String> = s
                .aliases(&Scope::Author, None)?
                .into_iter()
                .map(|a| a.id.0)
                .collect();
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
            for e in &staged_entities {
                if s.entity(&e.id, &Scope::Author)?.is_none() {
                    s.upsert_entity(e)?;
                }
            }
            for a in &staged_aliases {
                if !existing_aliases.contains(&a.id.0) {
                    s.upsert_alias(a)?;
                }
            }
            for f in &staged_facts {
                // Insert-if-absent: never revert an author's asserted/reviewed fact.
                if s.fact(&f.id, &Scope::Author)?.is_none() {
                    s.insert_fact(f)?;
                    inserted_facts += 1;
                }
            }
            for t in &staged_threads {
                if !existing_threads.contains(&t.id.0) {
                    s.upsert_thread(t)?;
                }
            }
            for sc in &staged_scenes {
                s.upsert_scene(sc)?;
                chunker::rechunk_scene(s, sc)?;
            }
            for n in &staged_plans {
                if !existing_nodes.contains(&n.id.0) {
                    s.insert_node(n)?;
                }
            }
            for note in &staged_notes {
                s.capture_note(note)?;
            }
            Ok(())
        })
        .map_err(|e| match e {
            CoreError::Other(m) => anyhow::anyhow!("{m}"),
            other => anyhow::anyhow!("Obsidian import failed: {other}"),
        })?;

    Ok(ObsidianImportReport {
        entities: staged_entities.len(),
        aliases: staged_aliases.len(),
        proposed_facts: inserted_facts,
        scenes: staged_scenes.len(),
        threads: staged_threads.len(),
        plan_nodes: staged_plans.len(),
        notebook: staged_notes.len(),
    })
}

// --------------------------------------------------------------- Helpers ---

#[derive(Debug, Clone, Copy)]
enum NoteRole {
    Scene,
    Entity(EntityKind),
    Thread,
    Plan,
    Notebook,
}

fn classify_note(
    fm_type: Option<&str>,
    fm: &serde_json::Map<String, Value>,
    top_folder: &str,
    tags: &[String],
) -> NoteRole {
    match fm_type {
        Some("scene") => return NoteRole::Scene,
        Some("entity") => {
            let kind = fm
                .get("kind")
                .and_then(Value::as_str)
                .and_then(kind_from_str)
                .unwrap_or(EntityKind::Concept);
            return NoteRole::Entity(kind);
        }
        Some("thread") => return NoteRole::Thread,
        Some("plan") => return NoteRole::Plan,
        Some("note") | Some("notebook") => return NoteRole::Notebook,
        _ => {}
    }
    if fm.get("position").and_then(Value::as_str).is_some()
        || top_folder == "scenes"
        || tags.iter().any(|t| t.eq_ignore_ascii_case("scene"))
    {
        return NoteRole::Scene;
    }
    if let Some(kind) = fm
        .get("kind")
        .and_then(Value::as_str)
        .and_then(kind_from_str)
    {
        return NoteRole::Entity(kind);
    }
    for t in tags {
        if let Some(kind) = kind_from_str(&t.to_ascii_lowercase()) {
            return NoteRole::Entity(kind);
        }
    }
    match top_folder {
        "characters" => NoteRole::Entity(EntityKind::Character),
        "places" | "locations" => NoteRole::Entity(EntityKind::Place),
        "items" | "objects" => NoteRole::Entity(EntityKind::Object),
        "factions" => NoteRole::Entity(EntityKind::Faction),
        "entities" | "world" | "lore" => NoteRole::Entity(EntityKind::Concept),
        "threads" => NoteRole::Thread,
        "plan" | "outline" => NoteRole::Plan,
        _ => NoteRole::Notebook,
    }
}

fn collect_vault_md(dir: &Path) -> Result<Vec<PathBuf>> {
    let mut out = Vec::new();
    fn walk(dir: &Path, out: &mut Vec<PathBuf>) -> Result<()> {
        let mut entries: Vec<_> = fs::read_dir(dir)
            .with_context(|| format!("reading {}", dir.display()))?
            .collect::<std::result::Result<Vec<_>, _>>()?;
        entries.sort_by_key(|e| e.file_name());
        for e in entries {
            let name = e.file_name().to_string_lossy().into_owned();
            // Skip Obsidian's own hidden config/trash folders.
            if name.starts_with('.') {
                continue;
            }
            let ft = e.file_type()?;
            let path = e.path();
            if ft.is_symlink() {
                bail!(
                    "{} is a symlink; Obsidian vault import refuses symlinks",
                    path.display()
                );
            }
            if ft.is_dir() {
                walk(&path, out)?;
            } else if ft.is_file()
                && path
                    .extension()
                    .is_some_and(|x| x.eq_ignore_ascii_case("md"))
            {
                out.push(path);
            }
        }
        Ok(())
    }
    walk(dir, &mut out)?;
    Ok(out)
}

fn split_yaml_frontmatter(input: &str) -> Result<(serde_json::Map<String, Value>, String)> {
    let Some(rest) = input.strip_prefix("---\n") else {
        return Ok((serde_json::Map::new(), input.to_string()));
    };
    let Some(end) = rest.find("\n---\n").or_else(|| {
        rest.ends_with("\n---")
            .then(|| rest.len().saturating_sub(4))
    }) else {
        return Ok((serde_json::Map::new(), input.to_string()));
    };
    let yaml_str = &rest[..end];
    let after = if end + 5 <= rest.len() {
        &rest[end + 5..]
    } else {
        ""
    };
    let body = after.strip_prefix('\n').unwrap_or(after).to_string();
    let parsed: Value =
        serde_yaml::from_str(yaml_str).context("malformed YAML frontmatter in Obsidian note")?;
    let map = match parsed {
        Value::Object(m) => m,
        Value::Null => serde_json::Map::new(),
        _ => bail!("Obsidian YAML frontmatter must be a mapping"),
    };
    Ok((map, body))
}

fn extract_fm_string_list(val: Option<&Value>) -> Vec<String> {
    match val {
        Some(Value::Array(arr)) => arr
            .iter()
            .filter_map(|v| {
                v.as_str()
                    .map(|s| s.trim().trim_start_matches('#').to_string())
            })
            .filter(|s| !s.is_empty())
            .collect(),
        Some(Value::String(s)) => s
            .split(',')
            .map(|p| p.trim().trim_start_matches('#').to_string())
            .filter(|s| !s.is_empty())
            .collect(),
        _ => Vec::new(),
    }
}

/// Extract `[[target]]` and `[[target|display]]` wikilink targets from Markdown.
fn extract_wikilinks(body: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut rest = body;
    while let Some(start) = rest.find("[[") {
        let after = &rest[start + 2..];
        let Some(end) = after.find("]]") else { break };
        let inner = &after[..end];
        let target = inner
            .split('|')
            .next()
            .unwrap_or(inner)
            .split('#')
            .next()
            .unwrap_or(inner)
            .trim();
        // When `[[slug-id|Display Name]]` is exported by Byron, prefer the display name
        // if present and clean, otherwise the target stem.
        let resolved = inner
            .split_once('|')
            .map(|(_, disp)| disp.trim())
            .filter(|d| !d.is_empty())
            .unwrap_or(target);
        if !resolved.is_empty() && !out.iter().any(|x| x == resolved) {
            out.push(resolved.to_string());
        }
        rest = &after[end + 2..];
    }
    out
}

/// Extract inline Obsidian `#tag` tokens (outside headings and code fences).
fn extract_inline_tags(body: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut in_fence = false;
    for line in body.lines() {
        let trimmed = line.trim_start();
        if trimmed.starts_with("```") {
            in_fence = !in_fence;
            continue;
        }
        if in_fence
            || (trimmed.starts_with('#') && trimmed.trim_start_matches('#').starts_with(' '))
        {
            continue;
        }
        let bytes = line.as_bytes();
        let mut i = 0;
        while i < bytes.len() {
            if bytes[i] == b'#'
                && (i == 0 || bytes[i - 1].is_ascii_whitespace() || bytes[i - 1] == b'(')
            {
                let start = i + 1;
                let mut end = start;
                while end < bytes.len()
                    && (bytes[end].is_ascii_alphanumeric()
                        || matches!(bytes[end], b'_' | b'-' | b'/'))
                {
                    end += 1;
                }
                if end > start {
                    let tag = &line[start..end];
                    if tag.chars().any(|c| c.is_ascii_alphabetic()) && !out.iter().any(|t| t == tag)
                    {
                        out.push(tag.to_string());
                    }
                    i = end;
                    continue;
                }
            }
            i += 1;
        }
    }
    out
}

fn parse_bullet_facts(body: &str) -> Vec<(String, String, String)> {
    let mut out = Vec::new();
    for line in body.lines() {
        let trimmed = line.trim();
        let Some(rest) = trimmed.strip_prefix("- **") else {
            continue;
        };
        let Some((pred, after)) = rest.split_once("**:") else {
            continue;
        };
        let (val_part, comment_part) = match after.split_once("<!--") {
            Some((v, c)) => (v.trim(), c.trim_end_matches("-->").trim().to_string()),
            None => (after.trim(), String::new()),
        };
        if !pred.trim().is_empty() && !val_part.is_empty() {
            out.push((pred.trim().to_string(), val_part.to_string(), comment_part));
        }
    }
    out
}

fn parse_fact_clock_hint(
    comment: &str,
    default_at: Position,
) -> (
    Position,
    Option<Position>,
    Position,
    Option<StoryTime>,
    Option<FactId>,
) {
    let mut true_from = default_at;
    let mut true_until = None;
    let mut revealed_at = default_at;
    let mut when = None;
    let mut fid = None;
    for part in comment.split(',') {
        if let Some((k, v)) = part.split_once(':') {
            let k = k.trim();
            let v = v.trim();
            match k {
                "id" if !v.is_empty() => fid = Some(FactId::from_string(v)),
                "true_from" => {
                    if let Ok(p) = Position::parse(v) {
                        true_from = p;
                    }
                }
                "true_until" => {
                    if let Ok(p) = Position::parse(v) {
                        true_until = Some(p);
                    }
                }
                "revealed_at" => {
                    if let Ok(p) = Position::parse(v) {
                        revealed_at = p;
                    }
                }
                "when" if !v.is_empty() => when = Some(StoryTime(v.to_string())),
                _ => {}
            }
        }
    }
    (true_from, true_until, revealed_at, when, fid)
}

fn extract_human_prose(body: &str) -> String {
    let mut skipped_h1 = false;
    let mut kept = Vec::new();
    for line in body.lines() {
        let trimmed = line.trim();
        if !skipped_h1 && trimmed.starts_with("# ") {
            skipped_h1 = true;
            continue;
        }
        if trimmed.starts_with("- **") && trimmed.contains("**:") {
            continue;
        }
        kept.push(line);
    }
    kept.join("\n").trim().to_string()
}

fn resolve_single_wikilink(
    val: &str,
    name_to_entity_id: &HashMap<String, EntityId>,
) -> Option<EntityId> {
    let trimmed = val.trim();
    let inner = trimmed.strip_prefix("[[")?.strip_suffix("]]")?;
    if inner.contains("]]") || inner.contains("[[") {
        return None;
    }
    let display = inner
        .split_once('|')
        .map(|(_, d)| d.trim())
        .filter(|d| !d.is_empty());
    let target = inner
        .split('|')
        .next()
        .unwrap_or(inner)
        .split('#')
        .next()
        .unwrap_or(inner)
        .trim();
    display
        .and_then(|d| name_to_entity_id.get(&d.to_lowercase()))
        .or_else(|| name_to_entity_id.get(&target.to_lowercase()))
        .cloned()
}

fn first_h1(body: &str) -> Option<String> {
    body.lines()
        .find_map(|l| l.trim().strip_prefix("# ").map(|t| t.trim().to_string()))
        .filter(|s| !s.is_empty())
}

fn extract_section(body: &str, heading: &str) -> Option<String> {
    let target = format!("## {heading}");
    let mut lines = body.lines();
    let mut found = false;
    let mut acc = Vec::new();
    for line in &mut lines {
        if !found {
            if line.trim().eq_ignore_ascii_case(&target) {
                found = true;
            }
            continue;
        }
        if line.trim_start().starts_with("## ") {
            break;
        }
        acc.push(line);
    }
    if !found {
        return None;
    }
    let text = acc.join("\n").trim().to_string();
    Some(text)
}

fn clip_visible_prose(text: &str, visible: &[Chunk]) -> Result<String> {
    let bodies = chunker::split_text(text);
    if visible.len() == bodies.len() {
        return Ok(text.to_string());
    }
    Ok(visible
        .iter()
        .map(|c| c.text.as_str())
        .collect::<Vec<_>>()
        .join("\n\n"))
}

fn topo_sort_plans(plans: Vec<PlanNode>) -> Vec<PlanNode> {
    let ids: HashSet<String> = plans.iter().map(|n| n.id.0.clone()).collect();
    let mut placed: HashSet<String> = HashSet::new();
    let mut remaining = plans;
    let mut ordered = Vec::with_capacity(remaining.len());
    while !remaining.is_empty() {
        let mut next_rem = Vec::new();
        let mut progressed = false;
        for n in remaining {
            let ready = match &n.parent {
                None => true,
                Some(pid) => !ids.contains(&pid.0) || placed.contains(&pid.0),
            };
            if ready {
                placed.insert(n.id.0.clone());
                ordered.push(n);
                progressed = true;
            } else {
                next_rem.push(n);
            }
        }
        if !progressed {
            // Cycle fallback: append remaining nodes deterministically so the DB check surfaces the error.
            ordered.extend(next_rem);
            break;
        }
        remaining = next_rem;
    }
    ordered
}

fn note_stem(label: &str, id: &str) -> String {
    let slug = slugify(label);
    let suffix_chars: Vec<char> = id
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || *c == '_' || *c == '-')
        .collect();
    let start = suffix_chars.len().saturating_sub(8);
    let short_id: String = suffix_chars[start..].iter().collect();
    if slug.is_empty() {
        short_id
    } else if short_id.is_empty() {
        slug
    } else {
        format!("{slug}-{short_id}")
    }
}

fn slugify(s: &str) -> String {
    let mut out = String::new();
    let mut prev_dash = false;
    for c in s.chars() {
        if c.is_alphanumeric() {
            out.push(c);
            prev_dash = false;
        } else if !prev_dash && !out.is_empty() {
            out.push('-');
            prev_dash = true;
        }
    }
    while out.ends_with('-') {
        out.pop();
    }
    if out.len() > 48 {
        let mut cut = 48;
        while !out.is_char_boundary(cut) {
            cut -= 1;
        }
        out.truncate(cut);
        while out.ends_with('-') {
            out.pop();
        }
    }
    out
}

fn derived_id(prefix: &str, seed: &str) -> String {
    let h = chunker::chunk_id_for(&SceneId::from_string("byron_formats_obsidian"), 0, seed);
    format!("{prefix}_{}", h.as_str().trim_start_matches("ch_"))
}
