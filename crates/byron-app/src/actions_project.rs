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

use crate::actions::{path_text, store_error, text, ActionError, AgentSession};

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

/// [`need`] for a path, which keeps its exact bytes.
fn need_path<'a>(
    args: &'a Map<String, Value>,
    name: &str,
    example: &str,
) -> Result<&'a str, ActionError> {
    path_text(args, name).ok_or_else(|| {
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
    let path = Path::new(need_path(args, "path", "a folder that does not exist yet")?);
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
    // A single book is book 1; a series names the book.
    let book = match args.get("book") {
        None => 1,
        Some(_) => number("book")?,
    };
    let position = format!("{book}.{chapter}.{scene}");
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
    let mut flagged_stale: Vec<String> = Vec::new();
    if !dry_run && changed {
        let had_text = !scene.text.trim().is_empty();
        let prev_chunks = session
            .project
            .store()
            .chunk_ids_for_scene(&byron_studio::SceneId::from_string(&scene.id))
            .unwrap_or_default();
        session
            .project
            .save_scene(&scene.id, body)
            .map_err(|e| failed("The scene was not saved", e))?;
        if had_text {
            if let Ok(flagged) = byron_core::stale::flag_stale_for_scene_edit(
                session.project.store(),
                &byron_studio::SceneId::from_string(&scene.id),
                &scene.position,
                &prev_chunks,
            ) {
                flagged_stale = flagged.into_iter().map(|f| f.0).collect();
            }
        }
    }
    Ok(json!({
        "dry_run": dry_run,
        "changed": changed,
        "scene": scene.id,
        "position": scene.position.to_string(),
        "bytes": body.len(),
        "previous_bytes": scene.text.len(),
        "flagged_stale_facts": flagged_stale,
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
    let path = PathBuf::from(need_path(args, "path", "a folder of .md chapter files")?);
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
    let path = PathBuf::from(need_path(
        args,
        "path",
        "a folder exported as an Author archive",
    )?);
    import_with(session, dry_run, "The archive import", |store| {
        let r = byron_formats::import_series(store, &path)?;
        Ok(json!({
            "entities": r.entities, "aliases": r.aliases, "facts": r.facts, "threads": r.threads,
            "markers": r.markers, "scenes": r.scenes, "plan_nodes": r.nodes, "phases": r.phases,
            "notebook": r.notebook, "proposals": r.proposals,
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
    Ok(json!({
        "dry_run": false, "changed": before.as_deref() != Some(report.id.as_str()), "id": report.id, "message": message,
        "archive_path": report.archive_path, "manuscript_path": report.manuscript_path,
    }))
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
    let out = PathBuf::from(need_path(args, "out", "a folder that does not exist yet")?);
    let changed = write_fresh_folder(&out, "The manuscript", |to| produce(store, to))?;
    Ok(
        json!({ "dry_run": false, "changed": changed, "format": format, "scenes": scenes, "path": out.display().to_string() }),
    )
}

// ---------------------------------------------------------- B-43 kit diff

pub(crate) fn kit_diff(_: &AgentSession, args: &Map<String, Value>, _: bool) -> ActionResult {
    kit_diff_folders(args)
}

/// The comparison itself, which needs only the two folders.
pub(crate) fn kit_diff_folders(args: &Map<String, Value>) -> ActionResult {
    let old = PathBuf::from(need_path(args, "old", "the folder of the earlier kit")?);
    let new = PathBuf::from(need_path(args, "new", "the folder of the later kit")?);
    let entries = byron_formats::diff_kits(&old, &new).map_err(|e| {
        ActionError::new(
            format!("The two folders could not be compared: {e:#}"),
            "Pass two folders written by kit_export or archive_export.",
        )
    })?;
    // Which chunks to revisit is a question about kits; an Author archive
    // has no scope to read it under, so the mapping is left out for one.
    let affected = match (byron_formats::read_kit(&old), byron_formats::read_kit(&new)) {
        (Ok(a), Ok(b)) => byron_formats::affected_chunks(&a, &b)
            .map_err(|e| failed("The affected chunks could not be worked out", e))?,
        _ => Vec::new(),
    };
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
                "note_id": n.record.note_id,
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
    let path = PathBuf::from(need_path(
        args,
        "path",
        "the .jsonl file the translator sent",
    )?);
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

// ------------------------------------------------ B-41 restore a checkpoint

fn canon_and_prose(snapshot: &ProjectSnapshot) -> Value {
    json!({
        "scenes": snapshot.scenes,
        "entities": snapshot.entities,
        "aliases": snapshot.aliases,
        "facts": snapshot.facts,
    })
}

/// Restore checkpoint `id` of the session's project into `dest`, through
/// the same service the app uses, and return the copy's snapshot.
fn restore_into(
    session: &AgentSession,
    id: &str,
    dest: &Path,
) -> Result<ProjectSnapshot, ActionError> {
    let state = crate::session::StudioState::new();
    let source = session.project.path().to_string_lossy().into_owned();
    crate::session::open_series(source.clone(), &state)
        .map_err(|e| failed("The project could not be reopened for the restore", e))?;
    crate::recovery::restore_checkpoint(source, id.to_string(), dest.to_string_lossy().into_owned(), &state).map_err(|e| {
        ActionError::new(
            format!("The checkpoint was not restored: {e}"),
            "Nothing was changed in this project. Use an id from checkpoint_list and a folder that does not exist yet.",
        )
    })
}

pub(crate) fn checkpoint_restore(
    session: &AgentSession,
    args: &Map<String, Value>,
    dry_run: bool,
) -> ActionResult {
    session.require_author("Restoring a checkpoint")?;
    let id = need(args, "id", "a checkpoint id from checkpoint_list")?;
    let known = has_history(session)
        && crate::session::checkpoint_log_of(&session.project, 1000)
            .map(|log| log.iter().any(|c| c.id == id))
            .unwrap_or(false);
    if !known {
        return Err(ActionError::new(
            format!("There is no checkpoint `{id}`."),
            "Call checkpoint_list and use one of its ids.",
        ));
    }
    if dry_run {
        return Ok(
            json!({ "dry_run": true, "changed": true, "id": id, "note": "The restore makes a copy in `out`; this project is never changed." }),
        );
    }
    let out = PathBuf::from(need_path(args, "out", "a folder that does not exist yet")?);
    if out.exists() {
        // Restoring the same checkpoint to the same place again is not an
        // error: restore beside it and compare what the two copies hold.
        let check = sibling(&out, "byron-restore-check");
        let _ = std::fs::remove_dir_all(&check);
        let fresh = restore_into(session, id, &check);
        let existing = StudioProject::open(&out)
            .ok()
            .and_then(|p| p.snapshot().ok());
        let _ = std::fs::remove_dir_all(&check);
        return match (existing, fresh) {
            (Some(existing), Ok(fresh))
                if canon_and_prose(&existing) == canon_and_prose(&fresh) =>
            {
                Ok(json!({
                    "dry_run": false, "changed": false, "id": id, "path": existing.project.path,
                }))
            }
            _ => Err(ActionError::new(
                format!("{} already holds something else.", out.display()),
                "Choose a folder that does not exist yet. A restore never overwrites.",
            )),
        };
    }
    let copy = restore_into(session, id, &out)?;
    Ok(
        json!({ "dry_run": false, "changed": true, "id": id, "path": copy.project.path, "scenes": copy.scenes.len() }),
    )
}

// ------------------------------------------- B-27, B-28 fix-it and its source

pub(crate) fn project_fork(
    session: &AgentSession,
    args: &Map<String, Value>,
    dry_run: bool,
) -> ActionResult {
    session.require_author("Forking the project")?;
    let title = need(args, "title", "\"My fix-it\"")?;
    let source = snapshot(session)?.project;
    if dry_run {
        return Ok(
            json!({ "dry_run": true, "changed": true, "title": title, "source": source.path, "kind": "fix_it" }),
        );
    }
    let out = PathBuf::from(need_path(args, "out", "a folder that does not exist yet")?);
    if out.join("byron.json").is_file() {
        let existing = StudioProject::open(&out)
            .ok()
            .and_then(|p| p.snapshot().ok())
            .map(|s| s.project);
        return match existing {
            Some(info)
                if info.kind == "fix_it"
                    && info.title == title
                    && info.source_path.as_deref() == Some(source.path.as_str()) =>
            {
                Ok(
                    json!({ "dry_run": false, "changed": false, "path": info.path, "title": info.title, "source": source.path }),
                )
            }
            _ => Err(ActionError::new(
                format!("{} already holds another project.", out.display()),
                "Choose a folder that does not exist yet for the fork.",
            )),
        };
    }
    let fork = session
        .project
        .fork_to(&out, title)
        .map_err(|e| failed("The project was not forked", e))?;
    let info = fork.snapshot().map_err(store_error)?.project;
    Ok(
        json!({ "dry_run": false, "changed": true, "path": info.path, "title": info.title, "kind": info.kind, "source": source.path }),
    )
}

/// One side of a compared fact in words: "subject · predicate · value",
/// with names for entities, never ids where a name is known.
fn divergence_side(
    fact: &Option<byron_studio::Fact>,
    labels: &Option<byron_studio::DivergenceFactLabels>,
) -> String {
    let Some(fact) = fact else {
        return "(absent)".to_string();
    };
    let object = match &fact.object {
        byron_studio::FactObject::Literal(text) => text.clone(),
        byron_studio::FactObject::Entity(id) => labels
            .as_ref()
            .and_then(|l| l.object_entity.clone())
            .unwrap_or_else(|| id.as_str().to_string()),
    };
    let subject = labels
        .as_ref()
        .map(|l| l.subject.clone())
        .unwrap_or_else(|| fact.subject.as_str().to_string());
    format!("{subject} · {} · {object}", fact.predicate)
}

fn divergence_rows(report: &byron_studio::DivergenceReport) -> Vec<Value> {
    report
        .rows
        .iter()
        .map(|row| {
            let side = |fact: &Option<byron_studio::Fact>| fact.as_ref().map(|f| json!({ "predicate": f.predicate, "object": f.object, "note": f.note }));
            json!({
                "fact": row.fact_id,
                "kind": row.kind,
                "subject": row.source_labels.as_ref().or(row.working_labels.as_ref()).map(|l| l.subject.clone()),
                "reference": side(&row.source),
                "fix_it": side(&row.working),
                "reference_text": divergence_side(&row.source, &row.source_labels),
                "fix_it_text": divergence_side(&row.working, &row.working_labels),
                "reference_note": row.source.as_ref().map(|f| f.note.clone()).unwrap_or_default(),
                "decision": row.decision.as_ref().map(|d| json!({
                    "intentional": d.status == "accepted", "reason": d.reason, "stale": d.stale,
                })),
            })
        })
        .collect()
}

fn compare(session: &AgentSession) -> Result<byron_studio::DivergenceReport, ActionError> {
    session.project.compare_source_divergences().map_err(|e| {
        ActionError::new(
            format!("This project could not be compared with a reference: {e:#}"),
            "Only a fix-it fork has a reference. Create one with project_fork from the reference project, and keep the reference where it was.",
        )
    })
}

pub(crate) fn divergence_compare(
    session: &AgentSession,
    _: &Map<String, Value>,
    _: bool,
) -> ActionResult {
    session.require_author("Comparing with the reference")?;
    let report = compare(session)?;
    Ok(
        json!({ "reference": report.source_title, "reference_path": report.source_path, "rows": divergence_rows(&report) }),
    )
}

pub(crate) fn divergence_decide(
    session: &AgentSession,
    args: &Map<String, Value>,
    dry_run: bool,
) -> ActionResult {
    session.require_author("Recording a divergence decision")?;
    let fact = need(args, "fact", "a fact id from divergence_compare")?;
    let intentional = args
        .get("intentional")
        .and_then(Value::as_bool)
        .ok_or_else(|| {
            ActionError::new(
                "`intentional` is required.",
                "Call again with `intentional` set to true (meant) or false (a mistake to fix).",
            )
        })?;
    let reason = need(args, "reason", "one sentence on why")?;
    let report = compare(session)?;
    let row = report
        .rows
        .iter()
        .find(|r| r.fact_id == fact)
        .ok_or_else(|| {
            ActionError::new(
                format!("Fact `{fact}` is not in the comparison."),
                "Call divergence_compare and use one of its fact ids.",
            )
        })?;
    let status = if intentional { "accepted" } else { "rejected" };
    if let Some(existing) = &row.decision {
        if !existing.stale && existing.status == status && existing.reason == reason {
            return Ok(
                json!({ "dry_run": dry_run, "changed": false, "fact": fact, "intentional": intentional }),
            );
        }
    }
    if !dry_run {
        let decision = byron_studio::DivergenceDecisionInput {
            fact_id: row.fact_id.clone(),
            status: status.to_string(),
            reason: reason.to_string(),
            source_version: row.source_version.clone(),
            working_version: row.working_version.clone(),
            source_path: report.source_path.clone(),
            working_path: report.working_path.clone(),
        };
        session
            .project
            .record_divergence_decision(&decision)
            .map_err(|e| failed("The decision was not recorded", e))?;
    }
    Ok(
        json!({ "dry_run": dry_run, "changed": true, "fact": fact, "intentional": intentional, "reason": reason }),
    )
}

// --------------------------------------------- B-20, B-21 entities and names

pub(crate) fn canon_record_entity(
    session: &AgentSession,
    args: &Map<String, Value>,
    dry_run: bool,
) -> ActionResult {
    session.require_author("Recording an entity")?;
    let name = need(args, "name", "\"Mira\"")?;
    let kind_name = text(args, "kind").unwrap_or("character");
    let kind = byron_core::scope::kind_from_str(kind_name).ok_or_else(|| {
        ActionError::new(
            format!("`kind` is `{kind_name}`."),
            "Use character, place, object, faction, concept or rule.",
        )
    })?;
    let before = snapshot(session)?;
    // Which entity this call is about. An `id` names an existing one. A
    // `request_key` names the entity this request creates, so sending the
    // request again finds it. A name alone never identifies an entity:
    // stories have namesakes.
    let keyed = text(args, "request_key").map(|key| {
        // The explicit SipHash the chunk ids use, so the same key is the
        // same id on every machine and in every build.
        let hash = byron_core::chunker::chunk_id_for(
            &byron_studio::SceneId::from_string("canon_record_entity"),
            0,
            key,
        );
        format!("ent_{}", hash.as_str().trim_start_matches("ch_"))
    });
    let existing = match (text(args, "id"), &keyed) {
        (Some(id), _) => Some(
            before
                .entities
                .iter()
                .find(|e| e.id.as_str() == id)
                .ok_or_else(|| {
                    ActionError::new(
                        format!("There is no entity `{id}` to rename."),
                        "Call canon_at for the ids there are, or leave `id` out to add a new entity.",
                    )
                })?,
        ),
        (None, Some(id)) => before.entities.iter().find(|e| e.id.as_str() == id),
        (None, None) => None,
    };
    let allow_same_name = args.get("allow_same_name").and_then(Value::as_bool) == Some(true);
    if existing.is_none() && !allow_same_name {
        if let Some(namesake) = before
            .entities
            .iter()
            .find(|e| e.canonical == name && e.kind == kind)
        {
            return Err(ActionError::new(
                format!("An entity named {name} ({kind_name}) already exists."),
                format!(
                    "Pass allow_same_name: true to create a second one, or use its id `{}`.",
                    namesake.id.as_str()
                ),
            ));
        }
    }
    let notes = args.get("notes").and_then(Value::as_str);
    if let Some(e) = existing {
        if e.canonical == name && e.kind == kind && notes.is_none_or(|n| n == e.notes) {
            return Ok(
                json!({ "dry_run": dry_run, "changed": false, "created": false, "id": e.id.as_str(), "name": name, "kind": kind_name }),
            );
        }
    }
    let entity = byron_studio::Entity {
        id: existing
            .map(|e| e.id.clone())
            .or_else(|| keyed.map(byron_studio::EntityId::from_string))
            .unwrap_or_default(),
        kind,
        canonical: name.to_string(),
        notes: notes
            .map(str::to_string)
            .or_else(|| existing.map(|e| e.notes.clone()))
            .unwrap_or_default(),
    };
    let id = entity.id.as_str().to_string();
    if !dry_run {
        session
            .project
            .upsert_entity(entity)
            .map_err(|e| failed("The entity was not saved", e))?;
    }
    Ok(
        json!({ "dry_run": dry_run, "changed": true, "created": existing.is_none(), "id": if dry_run && existing.is_none() { Value::Null } else { json!(id) }, "name": name, "kind": kind_name }),
    )
}

pub(crate) fn canon_record_alias(
    session: &AgentSession,
    args: &Map<String, Value>,
    dry_run: bool,
) -> ActionResult {
    session.require_author("Recording a name")?;
    let entity = need(args, "entity", "an entity id from canon_at")?;
    let name = need(args, "name", "\"Captain Vane\"")?;
    let known_from = need(args, "known_from", "\"1.3.1\"")?;
    let position = |name: &str, value: &str| {
        byron_studio::Position::parse(value).map_err(|e| {
            ActionError::new(
                format!("`{name}` is not a position: {e}"),
                format!("Give `{name}` as book.chapter.scene, for example 1.3.1."),
            )
        })
    };
    let before = snapshot(session)?;
    let entity_id =
        crate::actions_checks::resolve_entity(session, &byron_core::Scope::Author, entity)
            .map_err(|_| {
                ActionError::new(
                    format!("There is no entity `{entity}`."),
                    "Call canon_at to list entities, or canon_record_entity to add one.",
                )
            })?;
    let entity = entity_id.as_str();
    // The same name for the same entity is the same alias.
    let existing = before
        .aliases
        .iter()
        .find(|a| a.entity.as_str() == entity && a.name == name);
    let alias = byron_studio::Alias {
        id: existing.map(|a| a.id.clone()).unwrap_or_default(),
        entity: byron_studio::EntityId::from_string(entity.to_string()),
        name: name.to_string(),
        known_from: position("known_from", known_from)?,
        known_until: text(args, "known_until")
            .map(|v| position("known_until", v))
            .transpose()?,
        register: text(args, "register")
            .map(str::to_string)
            .or_else(|| existing.and_then(|a| a.register.clone())),
    };
    let changed =
        existing.is_none_or(|a| serde_json::to_value(a).ok() != serde_json::to_value(&alias).ok());
    if !dry_run && changed {
        session
            .project
            .upsert_alias(alias)
            .map_err(|e| failed("The name was not saved", e))?;
    }
    Ok(
        json!({ "dry_run": dry_run, "changed": changed, "created": existing.is_none(), "entity": entity, "name": name, "known_from": known_from }),
    )
}

pub(crate) fn canon_delete_fact(
    session: &AgentSession,
    args: &Map<String, Value>,
    dry_run: bool,
) -> ActionResult {
    session.require_author("Deleting a fact")?;
    let id = need(args, "id", "a fact id from canon_at")?;
    let fact_id = byron_studio::FactId::from_string(id);
    let exists = session
        .project
        .store()
        .fact(&fact_id, &byron_core::Scope::Author)
        .map_err(store_error)?
        .is_some();
    if !exists {
        return Ok(json!({ "dry_run": dry_run, "changed": false, "id": id }));
    }
    if !dry_run {
        session
            .project
            .delete_fact(&fact_id)
            .map_err(|e| failed("The fact was not deleted", e))?;
    }
    Ok(json!({ "dry_run": dry_run, "changed": true, "id": id }))
}

pub(crate) fn canon_set_provenance(
    session: &AgentSession,
    args: &Map<String, Value>,
    dry_run: bool,
) -> ActionResult {
    session.require_author("Setting a fact's provenance")?;
    let id = need(args, "fact", "a fact id from canon_at")?;
    let fact_id = byron_studio::FactId::from_string(id);
    let mut fact = session
        .project
        .store()
        .fact(&fact_id, &byron_core::Scope::Author)
        .map_err(store_error)?
        .ok_or_else(|| {
            ActionError::new(
                format!("There is no fact `{id}`."),
                "Call canon_at to list facts and use an `id` from it.",
            )
        })?;
    let prov_kind = text(args, "provenance").unwrap_or("author");
    let new_prov = match prov_kind {
        "author" => byron_studio::Provenance::Author,
        "imported" => {
            let source = need(args, "source", "\"lorebook.json\"")?;
            byron_studio::Provenance::Imported {
                source: source.to_string(),
            }
        }
        other => {
            return Err(ActionError::new(
                format!("`provenance` is `{other}`."),
                "Use `author` (to mark the fact as authored) or `imported` (with `source`).",
            ))
        }
    };
    let new_confidence = match text(args, "confidence") {
        None => fact.confidence,
        Some("asserted") => byron_studio::Confidence::Asserted,
        Some("proposed") => byron_studio::Confidence::Proposed,
        Some("disputed") => byron_studio::Confidence::Disputed,
        Some(other) => {
            return Err(ActionError::new(
                format!("`confidence` is `{other}`."),
                "Use `asserted`, `proposed` or `disputed`.",
            ))
        }
    };
    let changed = fact.provenance != new_prov || fact.confidence != new_confidence;
    fact.provenance = new_prov;
    fact.confidence = new_confidence;
    let wire = serde_json::to_value(byron_formats::wire::WireFact::from_model(&fact))
        .unwrap_or(Value::Null);
    let mut stale_report = byron_core::stale::StaleReport::default();
    if changed && !dry_run {
        let edited = fact.clone();
        session
            .project
            .upsert_fact(fact)
            .map_err(|e| failed("The fact provenance was not updated", e))?;
        if let Ok(rep) = byron_core::stale::flag_stale_for_fact_edit(
            session.project.store(),
            &edited,
            "Provenance edited",
        ) {
            stale_report = rep;
        }
    }
    Ok(json!({
        "dry_run": dry_run,
        "changed": changed,
        "fact": wire,
        "flagged_stale": {
            "facts": stale_report.flagged_facts.iter().map(|f| f.as_str()).collect::<Vec<_>>(),
            "chunks": stale_report.flagged_chunks.iter().map(|c| c.as_str()).collect::<Vec<_>>(),
        },
    }))
}

pub(crate) fn alias_delete(
    session: &AgentSession,
    args: &Map<String, Value>,
    dry_run: bool,
) -> ActionResult {
    session.require_author("Deleting an alias")?;
    let before = snapshot(session)?;
    let target = match (text(args, "id"), text(args, "entity"), text(args, "name")) {
        (Some(id), _, _) => before.aliases.iter().find(|a| a.id.as_str() == id).cloned(),
        (None, Some(entity), Some(name)) => {
            let entity_id =
                crate::actions_checks::resolve_entity(session, &byron_core::Scope::Author, entity)?;
            before
                .aliases
                .iter()
                .find(|a| a.entity == entity_id && a.name == name)
                .cloned()
        }
        _ => return Err(ActionError::new(
            "Give either `id` or both `entity` and `name`.",
            "Call canon_at to inspect aliases, then pass `id`, or `entity` together with `name`.",
        )),
    };
    let Some(alias) = target else {
        return Ok(json!({
            "dry_run": dry_run,
            "changed": false,
            "id": text(args, "id"),
        }));
    };
    if !dry_run {
        session
            .project
            .delete_alias(&alias.id)
            .map_err(|e| failed("The alias was not deleted", e))?;
    }
    Ok(json!({
        "dry_run": dry_run,
        "changed": true,
        "id": alias.id.as_str(),
        "entity": alias.entity.as_str(),
        "name": alias.name,
    }))
}

pub(crate) fn draft_list(session: &AgentSession, _: &Map<String, Value>, _: bool) -> ActionResult {
    session.require_author("Listing recovered drafts")?;
    let journal = session.journal()?;
    let project_path = session.project.path();
    let summaries = journal
        .list(project_path)
        .map_err(|e| failed("Drafts could not be listed", e))?;
    let snap = snapshot(session)?;
    let mut drafts = Vec::new();
    for s in summaries {
        let record = journal
            .read(project_path, &s.scene_id)
            .map_err(|e| failed("Draft could not be read", e))?;
        let scene = snap.scenes.iter().find(|sc| sc.id == s.scene_id);
        let saved_bytes = scene.map(|sc| sc.text.len()).unwrap_or(0);
        let differs_from_saved = match (&record, scene) {
            (Some(r), Some(sc)) => r.draft != sc.text,
            (Some(_), None) => true,
            _ => false,
        };
        drafts.push(json!({
            "scene_id": s.scene_id,
            "scene_title": scene.map(|sc| sc.title.as_str()).unwrap_or(""),
            "position": scene.map(|sc| sc.position.to_string()),
            "updated_at": s.updated_at,
            "draft_bytes": s.draft_bytes,
            "saved_bytes": saved_bytes,
            "generation": record.as_ref().map(|r| r.generation).unwrap_or(0),
            "differs_from_saved": differs_from_saved,
        }));
    }
    Ok(json!({ "count": drafts.len(), "drafts": drafts }))
}

pub(crate) fn draft_discard(
    session: &AgentSession,
    args: &Map<String, Value>,
    dry_run: bool,
) -> ActionResult {
    session.require_author("Discarding a recovered draft")?;
    let which = need(args, "scene", "a scene id or its position such as 1.3.1")?;
    let snap = snapshot(session)?;
    let scene_id = snap
        .scenes
        .iter()
        .find(|s| s.id == which || s.position.to_string() == which)
        .map(|s| s.id.clone())
        .unwrap_or_else(|| which.to_string());
    let journal = session.journal()?;
    let project_path = session.project.path();
    let record = journal
        .read(project_path, &scene_id)
        .map_err(|e| failed("Draft could not be read", e))?;
    let Some(record) = record else {
        return Ok(json!({
            "dry_run": dry_run,
            "changed": false,
            "scene_id": scene_id,
        }));
    };
    if !dry_run {
        journal
            .discard(project_path, &scene_id, record.generation)
            .map_err(|e| failed("The draft was not discarded", e))?;
    }
    Ok(json!({
        "dry_run": dry_run,
        "changed": true,
        "scene_id": scene_id,
        "generation": record.generation,
        "draft_bytes": record.draft.len(),
    }))
}

// ----------------------------------------------------- B-46 the other half

pub(crate) fn archive_export(
    session: &AgentSession,
    args: &Map<String, Value>,
    dry_run: bool,
) -> ActionResult {
    session.require_author("Exporting an archive")?;
    let store = session.project.store();
    let scenes = snapshot(session)?.scenes.len();
    if dry_run {
        return Ok(json!({ "dry_run": true, "changed": true, "scenes": scenes }));
    }
    let out = PathBuf::from(need_path(args, "out", "a folder that does not exist yet")?);
    let changed = write_fresh_folder(&out, "The archive", |to| {
        byron_formats::export_series(store, &byron_studio::Scope::Author, to)
    })?;
    Ok(
        json!({ "dry_run": false, "changed": changed, "scenes": scenes, "path": out.display().to_string() }),
    )
}
