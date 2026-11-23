//! Actions for the journeys an author walks: start a project, write scenes,
//! bring work in, checkpoint, publish, compare kits, and review what a
//! translator sent back. Registered in [`crate::actions`].
//!
//! Each write here reports `changed`, honours `dry_run`, and can be run
//! twice with the effect of once. Where an operation cannot be previewed
//! without doing it (an import), the dry run does it inside a transaction
//! and rolls it back.

use std::path::{Path, PathBuf};

use byron_studio::translator_returns::{self as returns, TranslatorNoteDecision};
use byron_studio::{ProjectSnapshot, StudioProject};
use serde_json::{json, Map, Value};

use crate::actions::{store_error, text, ActionError, AgentSession};

type ActionResult = Result<Value, ActionError>;

fn need<'a>(
    args: &'a Map<String, Value>,
    name: &str,
    example: &str,
) -> Result<&'a str, ActionError> {
    text(args, name).ok_or_else(|| {
        ActionError::new(
            format!("`{name}` is required."),
            format!("Call again with `{name}`, for example {example}."),
        )
    })
}

fn snapshot(session: &AgentSession) -> Result<ProjectSnapshot, ActionError> {
    session.project.snapshot().map_err(store_error)
}

fn failed(what: &str, error: impl std::fmt::Display) -> ActionError {
    ActionError::new(
        format!("{what}: {error:#}"),
        "Nothing was changed. Fix what the message names and call again.",
    )
}

/// Every file under `dir`, by relative path, for "is this the same output".
fn tree(dir: &Path) -> std::io::Result<std::collections::BTreeMap<String, Vec<u8>>> {
    fn walk(
        root: &Path,
        dir: &Path,
        out: &mut std::collections::BTreeMap<String, Vec<u8>>,
    ) -> std::io::Result<()> {
        for entry in std::fs::read_dir(dir)? {
            let path = entry?.path();
            if path.is_dir() {
                walk(root, &path, out)?;
            } else {
                let rel = path
                    .strip_prefix(root)
                    .unwrap_or(&path)
                    .to_string_lossy()
                    .replace('\\', "/");
                out.insert(rel, std::fs::read(&path)?);
            }
        }
        Ok(())
    }
    let mut out = std::collections::BTreeMap::new();
    walk(dir, dir, &mut out)?;
    Ok(out)
}

/// Write an output folder with `produce`, idempotently: a destination that
/// already holds exactly what would be written is left alone
/// (`changed: false`); one that holds anything else is never overwritten.
fn write_fresh_folder(
    out: &Path,
    what: &str,
    produce: impl Fn(&Path) -> anyhow::Result<()>,
) -> Result<bool, ActionError> {
    if !out.exists() {
        produce(out).map_err(|e| failed(&format!("{what} was not written"), e))?;
        return Ok(true);
    }
    let check = sibling(out, "byron-output-check");
    let _ = std::fs::remove_dir_all(&check);
    let result = produce(&check).map_err(|e| failed(&format!("{what} was not written"), e));
    let same = result.is_ok() && matches!((tree(out), tree(&check)), (Ok(a), Ok(b)) if a == b);
    let _ = std::fs::remove_dir_all(&check);
    result?;
    if same {
        return Ok(false);
    }
    Err(ActionError::new(
        format!("{} already holds something else.", out.display()),
        "Choose a folder that does not exist yet. Byron never overwrites its own output.",
    ))
}

fn sibling(path: &Path, suffix: &str) -> PathBuf {
    let name = path
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    path.with_file_name(format!(".{name}.{suffix}"))
}

// ------------------------------------------------------------- B-01 start

/// Create a project folder. Runs with or without a session.
pub fn create_project(args: &Map<String, Value>, dry_run: bool) -> ActionResult {
    let path = Path::new(need(args, "path", "a folder that does not exist yet")?);
    let kind = text(args, "kind").unwrap_or("original");
    if !["original", "reference", "fix_it"].contains(&kind) {
        return Err(ActionError::new(
            format!("`kind` is `{kind}`."),
            "Use `original` (your own work), `reference` (source canon) or `fix_it` (your version of someone's canon).",
        ));
    }
    if path.join("byron.json").is_file() {
        // Already a project: the same request again changes nothing.
        let existing = StudioProject::open(path)
            .map_err(|e| failed("That folder holds a project that could not be opened", e))?;
        let info = existing.snapshot().map_err(store_error)?.project;
        let title = text(args, "title").unwrap_or(&info.title);
        if info.title == title && info.kind == kind {
            return Ok(
                json!({ "dry_run": dry_run, "changed": false, "path": info.path, "title": info.title, "kind": info.kind }),
            );
        }
        return Err(ActionError::new(
            format!(
                "{} is already a project: “{}” ({}).",
                path.display(),
                info.title,
                info.kind
            ),
            "Choose another folder for the new project, or open this one.",
        ));
    }
    let title = need(args, "title", "\"My series\"")?;
    if dry_run {
        return Ok(
            json!({ "dry_run": true, "changed": true, "path": path.display().to_string(), "title": title, "kind": kind }),
        );
    }
    let project = StudioProject::create(path, title, kind)
        .map_err(|e| failed("The project was not created", e))?;
    let info = project.snapshot().map_err(store_error)?.project;
    Ok(
        json!({ "dry_run": false, "changed": true, "path": info.path, "title": info.title, "kind": info.kind }),
    )
}

pub(crate) fn project_create(
    session: &AgentSession,
    args: &Map<String, Value>,
    dry_run: bool,
) -> ActionResult {
    session.require_author("Creating a project")?;
    create_project(args, dry_run)
}

// ------------------------------------------------------------ B-10 scenes

pub(crate) fn scene_add(
    session: &AgentSession,
    args: &Map<String, Value>,
    dry_run: bool,
) -> ActionResult {
    session.require_author("Adding a scene")?;
    let title = need(args, "title", "\"Arrival\"")?;
    let number = |name: &str| -> Result<u64, ActionError> {
        match args.get(name).and_then(Value::as_u64) {
            Some(0) | None => Err(ActionError::new(
                format!("`{name}` must be a whole number, 1 or more."),
                format!("Call again with `{name}` set, for example 1. Chapter and scene numbers start at 1."),
            )),
            Some(n) => Ok(n),
        }
    };
    let (chapter, scene) = (number("chapter")?, number("scene")?);
    let position = format!("1.{chapter}.{scene}");
    let before = snapshot(session)?;
    if let Some(existing) = before
        .scenes
        .iter()
        .find(|s| s.position.to_string() == position)
    {
        if existing.title == title {
            return Ok(
                json!({ "dry_run": dry_run, "changed": false, "scene": existing.id, "position": position, "title": title }),
            );
        }
        return Err(ActionError::new(
            format!("Position {position} already holds the scene “{}”.", existing.title),
            "Use the next free scene number in that chapter, or save text into the existing scene with scene_save.",
        ));
    }
    if dry_run {
        return Ok(
            json!({ "dry_run": true, "changed": true, "position": position, "title": title }),
        );
    }
    let after = session
        .project
        .create_scene(title, &position)
        .map_err(|e| failed("The scene was not added", e))?;
    let id = after
        .scenes
        .iter()
        .find(|s| s.position.to_string() == position)
        .map(|s| s.id.clone());
    Ok(
        json!({ "dry_run": false, "changed": true, "scene": id, "position": position, "title": title }),
    )
}

pub(crate) fn scene_save(
    session: &AgentSession,
    args: &Map<String, Value>,
    dry_run: bool,
) -> ActionResult {
    session.require_author("Saving a scene")?;
    let which = need(args, "scene", "a scene id, or its position such as 1.3.1")?;
    // The text is taken exactly as given: no trimming.
    let body = args.get("text").and_then(Value::as_str).ok_or_else(|| {
        ActionError::new(
            "`text` is required.",
            "Call again with `text` set to the whole text of the scene.",
        )
    })?;
    let before = snapshot(session)?;
    let scene = before
        .scenes
        .iter()
        .find(|s| s.id == which || s.position.to_string() == which)
        .ok_or_else(|| {
            ActionError::new(
                format!("There is no scene `{which}`."),
                "Call prose_read to see the scenes, or scene_add to create one first.",
            )
        })?;
    let changed = scene.text != body;
    if !dry_run && changed {
        session
            .project
            .save_scene(&scene.id, body)
            .map_err(|e| failed("The scene was not saved", e))?;
    }
    Ok(json!({
        "dry_run": dry_run,
        "changed": changed,
        "scene": scene.id,
        "position": scene.position.to_string(),
        "bytes": body.len(),
        "previous_bytes": scene.text.len(),
    }))
}

// ------------------------------------------------- B-04, B-46 bringing in

/// Run an import inside a transaction. A dry run, and an import that turned
/// out to change nothing, are rolled back.
fn import_with(
    session: &AgentSession,
    dry_run: bool,
    what: &str,
    run: impl FnOnce(&byron_core::Store) -> anyhow::Result<Value>,
) -> ActionResult {
    let store = session.project.store();
    let before = serde_json::to_value(snapshot(session)?).unwrap_or(Value::Null);
    let mut outcome: Option<(Value, bool)> = None;
    let mut error: Option<String> = None;
    let result = store.atomic(|s| {
        match run(s) {
            Ok(report) => {
                let after = session
                    .project
                    .snapshot()
                    .map(|snap| serde_json::to_value(snap).unwrap_or(Value::Null))
                    .map_err(|e| byron_core::Error::Other(format!("{e:#}")))?;
                let changed = after != before;
                outcome = Some((report, changed));
                if dry_run || !changed {
                    // Leave the store exactly as it was.
                    return Err(byron_core::Error::Other("rolled back".into()));
                }
                Ok(())
            }
            Err(e) => {
                error = Some(format!("{e:#}"));
                Err(byron_core::Error::Other("failed".into()))
            }
        }
    });
    if let Some(message) = error {
        return Err(failed(&format!("{what} failed"), message));
    }
    match outcome {
        Some((report, changed)) => {
            if !dry_run && changed {
                result.map_err(store_error)?;
            }
            Ok(json!({ "dry_run": dry_run, "changed": changed, "imported": report }))
        }
        None => Err(failed(what, "no result")),
    }
}

pub(crate) fn manuscript_import(
    session: &AgentSession,
    args: &Map<String, Value>,
    dry_run: bool,
) -> ActionResult {
    session.require_author("Importing a manuscript")?;
    let path = PathBuf::from(need(args, "path", "a folder of .md chapter files")?);
    let existing: Vec<(String, String)> = snapshot(session)?
        .scenes
        .into_iter()
        .map(|s| (s.title, s.text))
        .collect();
    let project = &session.project;
    let mut duplicate = false;
    let result = import_with(session, dry_run, "The manuscript import", |store| {
        let scenes = byron_formats::import_markdown(store, &path)?;
        // Heading-style chapters are appended, so importing the same folder
        // twice would double the manuscript. If every scene that just
        // arrived repeats a scene that was already here, treat it as done.
        let after = project.snapshot()?;
        let fresh = &after.scenes[after.scenes.len().saturating_sub(scenes)..];
        duplicate = scenes > 0
            && after.scenes.len() == existing.len() + scenes
            && fresh.iter().all(|s| {
                existing
                    .iter()
                    .any(|(title, text)| title == &s.title && text == &s.text)
            });
        if duplicate && !existing.is_empty() {
            anyhow::bail!("ALREADY_IMPORTED");
        }
        Ok(json!({ "scenes": scenes }))
    });
    match result {
        Err(error) if duplicate && error.message.contains("ALREADY_IMPORTED") => Ok(
            json!({ "dry_run": dry_run, "changed": false, "imported": { "scenes": 0 }, "already_imported": true }),
        ),
        other => other,
    }
}

pub(crate) fn archive_import(
    session: &AgentSession,
    args: &Map<String, Value>,
    dry_run: bool,
) -> ActionResult {
    session.require_author("Importing an archive")?;
    let path = PathBuf::from(need(
        args,
        "path",
        "a folder exported as an Author archive",
    )?);
    import_with(session, dry_run, "The archive import", |store| {
        let r = byron_formats::import_series(store, &path)?;
        Ok(json!({
            "entities": r.entities, "aliases": r.aliases, "facts": r.facts, "threads": r.threads,
            "markers": r.markers, "scenes": r.scenes, "plan_nodes": r.nodes, "phases": r.phases,
        }))
    })
}

// ------------------------------------------------- B-40, B-41 checkpoints

fn has_history(session: &AgentSession) -> bool {
    session.project.path().join(".git").exists()
}

pub(crate) fn checkpoint_list(
    session: &AgentSession,
    _: &Map<String, Value>,
    _: bool,
) -> ActionResult {
    session.require_author("Reading the checkpoint history")?;
    if !has_history(session) {
        return Ok(json!({ "checkpoints": [] }));
    }
    let log = crate::session::checkpoint_log_of(&session.project, 200)
        .map_err(|e| failed("The history could not be read", e))?;
    let list: Vec<Value> = log
        .iter()
        .map(|c| json!({ "id": c.id, "message": c.message, "timestamp": c.timestamp }))
        .collect();
    Ok(json!({ "checkpoints": list }))
}

pub(crate) fn checkpoint_pending(
    session: &AgentSession,
    _: &Map<String, Value>,
    _: bool,
) -> ActionResult {
    session.require_author("Reading pending changes")?;
    if !has_history(session) {
        return Ok(json!({ "has_checkpoint": false, "patch": "" }));
    }
    let patch = crate::session::checkpoint_diff_of(&session.project)
        .map_err(|e| failed("Pending changes could not be computed", e))?;
    Ok(json!({ "has_checkpoint": true, "patch": patch }))
}

pub(crate) fn checkpoint_record(
    session: &AgentSession,
    args: &Map<String, Value>,
    dry_run: bool,
) -> ActionResult {
    session.require_author("Recording a checkpoint")?;
    let message = need(args, "message", "\"Finished chapter 12\"")?;
    let head = || -> Option<String> {
        has_history(session)
            .then(|| crate::session::checkpoint_log_of(&session.project, 1).ok())
            .flatten()
            .and_then(|log| log.first().map(|c| c.id.clone()))
    };
    let before = head();
    if dry_run {
        let pending = if has_history(session) {
            crate::session::checkpoint_diff_of(&session.project)
                .map_err(|e| failed("Pending changes could not be computed", e))?
        } else {
            String::new()
        };
        let changed = before.is_none() || !pending.is_empty();
        return Ok(
            json!({ "dry_run": true, "changed": changed, "message": message, "pending_lines": pending.lines().count() }),
        );
    }
    let report = crate::session::checkpoint_of(&session.project, message)
        .map_err(|e| failed("The checkpoint was not recorded", e))?;
    // With nothing new to record the head is returned unchanged.
    Ok(
        json!({ "dry_run": false, "changed": before.as_deref() != Some(report.id.as_str()), "id": report.id, "message": message }),
    )
}

// ----------------------------------------------------------- B-45 publish

pub(crate) fn publish(
    session: &AgentSession,
    args: &Map<String, Value>,
    dry_run: bool,
) -> ActionResult {
    session.require_author("Publishing")?;
    let format = text(args, "format").unwrap_or("markdown");
    let store = session.project.store();
    let produce: fn(&byron_core::Store, &Path) -> anyhow::Result<()> = match format {
        "markdown" | "md" => byron_formats::publish_markdown,
        "html" => byron_formats::publish_html,
        "docx" => byron_formats::publish_docx,
        other => {
            return Err(ActionError::new(
                format!("`format` is `{other}`."),
                "Use `markdown` (or `md`), `html` or `docx`.",
            ))
        }
    };
    let scenes = snapshot(session)?.scenes.len();
    if dry_run {
        return Ok(json!({ "dry_run": true, "changed": true, "format": format, "scenes": scenes }));
    }
    let out = PathBuf::from(need(args, "out", "a folder that does not exist yet")?);
    let changed = write_fresh_folder(&out, "The manuscript", |to| produce(store, to))?;
    Ok(
        json!({ "dry_run": false, "changed": changed, "format": format, "scenes": scenes, "path": out.display().to_string() }),
    )
}

// ---------------------------------------------------------- B-43 kit diff

pub(crate) fn kit_diff(_: &AgentSession, args: &Map<String, Value>, _: bool) -> ActionResult {
    let old = PathBuf::from(need(args, "old", "the folder of the earlier kit")?);
    let new = PathBuf::from(need(args, "new", "the folder of the later kit")?);
    let read = |path: &Path| {
        byron_formats::read_kit(path).map_err(|e| {
            ActionError::new(
                format!("{} could not be read as a kit: {e:#}", path.display()),
                "Pass a folder written by kit_export. An Author archive is not a kit.",
            )
        })
    };
    let (a, b) = (read(&old)?, read(&new)?);
    let entries = byron_formats::diff_kits(&old, &new)
        .map_err(|e| failed("The kits could not be compared", e))?;
    let affected = byron_formats::affected_chunks(&a, &b)
        .map_err(|e| failed("The affected chunks could not be worked out", e))?;
    let change = |e: &byron_formats::KitDiffEntry| json!({ "change": e.change.to_string(), "table": e.table, "id": e.id });
    Ok(json!({
        "identical": entries.is_empty(),
        "changes": entries.iter().map(change).collect::<Vec<_>>(),
        "affected_chunks": affected.iter().map(|c| json!({
            "chunk": c.chunk_id,
            "position": c.position.to_string(),
            "in_new_kit": c.in_new_kit,
            "because": c.reasons.iter().map(change).collect::<Vec<_>>(),
        })).collect::<Vec<_>>(),
    }))
}

// ------------------------------------------------ B-44 translator returns

fn note_views(session: &AgentSession) -> Result<Vec<Value>, ActionError> {
    let notes = returns::list_translator_notes(session.project.store()).map_err(store_error)?;
    Ok(notes
        .iter()
        .map(|n| {
            json!({
                "id": n.proposal_id,
                "note": n.record.note,
                "target": { "kind": n.record.target_kind, "id": n.record.target_id },
                "target_status": n.target_status,
                "decision": match n.decision { None => Value::Null, Some("accepted") => json!("resolved"), Some(_) => json!("rejected") },
                "source": n.record.source,
            })
        })
        .collect())
}

pub(crate) fn returns_list(
    session: &AgentSession,
    _: &Map<String, Value>,
    _: bool,
) -> ActionResult {
    session.require_author("Reading translator notes")?;
    Ok(json!({ "notes": note_views(session)? }))
}

pub(crate) fn returns_import(
    session: &AgentSession,
    args: &Map<String, Value>,
    dry_run: bool,
) -> ActionResult {
    session.require_author("Importing translator notes")?;
    let path = PathBuf::from(need(args, "path", "the .jsonl file the translator sent")?);
    let store = session.project.store();
    let mut report = None;
    let mut error = None;
    // The import is all or nothing already; a dry run does it and rolls back.
    let result = store.atomic(|s| match returns::import_translator_notes(s, &path) {
        Ok(r) => {
            report = Some(r);
            if dry_run {
                return Err(byron_core::Error::Other("rolled back".into()));
            }
            Ok(())
        }
        Err(e) => {
            error = Some(format!("{e:#}"));
            Err(byron_core::Error::Other("failed".into()))
        }
    });
    if let Some(message) = error {
        return Err(ActionError::new(
            format!("The notes were not imported: {message}"),
            "Nothing was imported. Ask the translator's tool to export the file again, or fix what the message names.",
        ));
    }
    let report = report.ok_or_else(|| failed("The notes were not imported", "no result"))?;
    if !dry_run {
        result.map_err(store_error)?;
    }
    Ok(json!({
        "dry_run": dry_run,
        "changed": report.imported > 0,
        "total": report.total,
        "imported": report.imported,
        "duplicates": report.duplicates,
    }))
}

pub(crate) fn returns_decide(
    session: &AgentSession,
    args: &Map<String, Value>,
    dry_run: bool,
) -> ActionResult {
    session.require_author("Deciding a translator note")?;
    let id = need(args, "id", "a note id from returns_list")?;
    let decision = match need(args, "decision", "\"resolve\" or \"reject\"")? {
        "resolve" => TranslatorNoteDecision::Resolve,
        "reject" => TranslatorNoteDecision::Reject,
        other => {
            return Err(ActionError::new(
                format!("`decision` is `{other}`."),
                "Use `resolve` (the note is dealt with) or `reject` (it does not apply).",
            ))
        }
    };
    let wanted = if decision == TranslatorNoteDecision::Resolve {
        "resolved"
    } else {
        "rejected"
    };
    let notes = note_views(session)?;
    let note = notes.iter().find(|n| n["id"] == id).ok_or_else(|| {
        ActionError::new(
            format!("There is no note `{id}`."),
            "Call returns_list and use one of its ids.",
        )
    })?;
    match note["decision"].as_str() {
        Some(current) if current == wanted => {
            return Ok(
                json!({ "dry_run": dry_run, "changed": false, "id": id, "decision": wanted }),
            );
        }
        Some(current) => {
            return Err(ActionError::new(
                format!("That note is already {current}."),
                "A decided note keeps its decision. Nothing needs doing; leave it as it is.",
            ));
        }
        None => {}
    }
    if !dry_run {
        returns::decide_translator_note(session.project.store(), id, decision)
            .map_err(|e| failed("The decision was not recorded", e))?;
    }
    Ok(json!({ "dry_run": dry_run, "changed": true, "id": id, "decision": wanted }))
}
