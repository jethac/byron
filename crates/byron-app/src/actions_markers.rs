//! Actions for markers: a stretch of prose the author has marked as a
//! foreshadowing, a payoff, wordplay and so on, with a note and a link to
//! a thread or a fact. Registered in [`crate::actions`].
//!
//! A marker is attached to the words it marks. When those words are
//! rewritten the marker is not moved by guesswork: it waits, with its note
//! and links, until the author attaches it to a new selection or rejects
//! it.

use byron_core::model::MarkerKind;
use byron_studio::MarkerSelection;
use serde_json::{json, Map, Value};

use crate::actions::{store_error, text, ActionError, AgentSession};

type ActionResult = Result<Value, ActionError>;

const KINDS: &str = "foreshadow, payoff, motif, wordplay, meaningful_name, load_bearing or note";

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

fn kind_of(name: &str) -> Result<MarkerKind, ActionError> {
    serde_json::from_value(Value::String(name.to_string()))
        .map_err(|_| ActionError::new(format!("`kind` is `{name}`."), format!("Use {KINDS}.")))
}

fn kind_name(kind: MarkerKind) -> String {
    serde_json::to_value(kind)
        .ok()
        .and_then(|v| v.as_str().map(str::to_string))
        .unwrap_or_default()
}

fn utf16_len(s: &str) -> u32 {
    s.encode_utf16().count() as u32
}

/// Where the selection is, as the editor counts it (UTF-16 units). The
/// caller gives either the quoted words, which must occur exactly once in
/// the scene unless `occurrence` picks one, or `start` and `end`.
fn selection(
    args: &Map<String, Value>,
    scene_text: &str,
) -> Result<(u32, u32, String), ActionError> {
    let offsets = (
        args.get("start").and_then(Value::as_u64),
        args.get("end").and_then(Value::as_u64),
    );
    match (text(args, "text"), offsets) {
        (Some(_), (Some(_), _)) | (Some(_), (_, Some(_))) => Err(ActionError::new(
            "`text` was given together with `start` or `end`.",
            "Give the words to mark as `text`, or the selection as `start` and `end`, not both.",
        )),
        (None, (Some(start), Some(end))) => {
            let units: Vec<u16> = scene_text.encode_utf16().collect();
            if start >= end || end as usize > units.len() {
                return Err(ActionError::new(
                    format!("`start` {start} and `end` {end} are not a selection in this scene."),
                    format!(
                        "Give `start` before `end`, both at most {} (the scene's length in UTF-16 units), or give the words as `text`.",
                        units.len()
                    ),
                ));
            }
            let marked = String::from_utf16_lossy(&units[start as usize..end as usize]);
            Ok((start as u32, end as u32, marked))
        }
        (Some(wanted), _) => {
            let found: Vec<usize> = scene_text.match_indices(wanted).map(|(at, _)| at).collect();
            let pick = args.get("occurrence").and_then(Value::as_u64);
            let at = match (found.len(), pick) {
                (0, _) => {
                    return Err(ActionError::new(
                        format!("The scene does not contain `{wanted}`."),
                        "Call prose_read and give `text` exactly as it stands in the scene, or give `start` and `end`.",
                    ))
                }
                (1, None) | (1, Some(1)) => found[0],
                (n, None) => {
                    return Err(ActionError::new(
                        format!("`{wanted}` occurs {n} times in the scene."),
                        format!("Add `occurrence` from 1 to {n} to say which, or give a longer `text` that occurs once."),
                    ))
                }
                (n, Some(k)) if k >= 1 && k as usize <= n => found[k as usize - 1],
                (n, Some(k)) => {
                    return Err(ActionError::new(
                        format!("`occurrence` is {k}, but `{wanted}` occurs {n} times."),
                        format!("Give `occurrence` from 1 to {n}."),
                    ))
                }
            };
            let start = utf16_len(&scene_text[..at]);
            Ok((start, start + utf16_len(wanted), wanted.to_string()))
        }
        _ => Err(ActionError::new(
            "Nothing says which words to mark.",
            "Give the words as `text`, exactly as they stand in the scene, or the selection as `start` and `end`.",
        )),
    }
}

fn refused(what: &str, error: impl std::fmt::Display) -> ActionError {
    ActionError::new(
        format!("{what}: {error:#}"),
        "Nothing was changed. Fix what the message names and call again.",
    )
}

/// The marked words of each marker, by marker id, read through `scope`.
fn marked_text(
    session: &AgentSession,
    scope: &byron_core::Scope,
    marker: &byron_core::model::Marker,
) -> Option<(String, String)> {
    let chunk = session
        .project
        .store()
        .chunks(scope, None)
        .ok()?
        .into_iter()
        .find(|c| c.id == marker.span.chunk)?;
    let words = chunk
        .text
        .get(marker.span.byte_start..marker.span.byte_end)?
        .to_string();
    Some((chunk.scene.as_str().to_string(), words))
}

pub(crate) fn marker_list(
    session: &AgentSession,
    args: &Map<String, Value>,
    _: bool,
) -> ActionResult {
    let scope = session.scope().clone();
    let author = scope.is_author();
    let store = session.project.store();
    let wanted_scene = text(args, "scene");
    let markers = store.markers(&scope, None).map_err(store_error)?;
    let mut rows = Vec::new();
    for marker in &markers {
        // A marker whose prose this scope cannot read is not listed.
        let Some((scene, words)) = marked_text(session, &scope, marker) else {
            continue;
        };
        let position = marker.position.to_string();
        let scene_position = format!(
            "{}.{}.{}",
            marker.position.book, marker.position.chapter, marker.position.scene
        );
        if wanted_scene.is_some_and(|w| w != scene && w != scene_position) {
            continue;
        }
        // Where it lies in the scene, as the editor counts (UTF-16 units),
        // so a marker can be drawn over its words.
        let range = if author {
            let scene_id = byron_studio::SceneId::from_string(&scene);
            let text = store.scene(&scene_id).ok().flatten().map(|s| s.text);
            let chunks = store.chunks(&scope, Some(&scene_id)).ok();
            text.zip(chunks).and_then(|(text, chunks)| {
                byron_studio::selection::scene_range(&text, &chunks, &marker.span)
                    .map(|(from, until)| (utf16_len(&text[..from]), utf16_len(&text[..until])))
            })
        } else {
            None
        };
        rows.push(json!({
            "start": range.map(|r| r.0),
            "end": range.map(|r| r.1),
            "id": marker.id.as_str(),
            "kind": kind_name(marker.kind),
            "scene": scene,
            "position": position,
            "text": words,
            "note": marker.note,
            "note_visibility": byron_core::scope::visibility_str(marker.note_visibility),
            "thread": marker.thread.as_ref().map(|t| t.as_str().to_string()),
            "fact": marker.fact.as_ref().map(|f| f.as_str().to_string()),
        }));
    }
    let mut result = json!({ "markers": rows });
    if author {
        // Markers whose words were rewritten. Only the author decides
        // where they go, so only the author is told about them.
        let snapshot = session.project.snapshot().map_err(store_error)?;
        let waiting: Vec<Value> = snapshot
            .proposals
            .iter()
            .filter(|p| p.kind == "marker_reanchor")
            .filter(|p| wanted_scene.is_none_or(|w| p.payload["scene_id"].as_str() == Some(w)))
            .map(|p| {
                json!({
                    "proposal": p.id,
                    "scene": p.payload["scene_id"],
                    "kind": p.payload["marker"]["kind"],
                    "was_on": p.payload["selected_text"],
                    "note": p.payload["marker"]["note"],
                    "thread": p.payload["marker"]["thread"],
                    "fact": p.payload["marker"]["fact"],
                })
            })
            .collect();
        result["needs_reattaching"] = json!(waiting);
    }
    Ok(result)
}

/// The scene a caller names by id or by position.
fn scene_named(
    session: &AgentSession,
    which: &str,
) -> Result<byron_studio::SceneView, ActionError> {
    session
        .project
        .snapshot()
        .map_err(store_error)?
        .scenes
        .into_iter()
        .find(|s| s.id == which || s.position.to_string() == which)
        .ok_or_else(|| {
            ActionError::new(
                format!("There is no scene `{which}`."),
                "Call prose_read to see the scenes and use an id or a position such as 1.3.1.",
            )
        })
}

pub(crate) fn marker_add(
    session: &AgentSession,
    args: &Map<String, Value>,
    dry_run: bool,
) -> ActionResult {
    session.require_author("Marking prose")?;
    let scene = scene_named(session, need(args, "scene", "\"1.3.1\"")?)?;
    let kind = kind_of(need(args, "kind", "\"foreshadow\"")?)?;
    let (start, end, words) = selection(args, &scene.text)?;
    let note = text(args, "note").unwrap_or_default().to_string();
    let thread = text(args, "thread").map(str::to_string);
    let fact = text(args, "fact").map(str::to_string);
    let note_visibility = match text(args, "note_visibility") {
        Some(value) => byron_core::scope::visibility_from_str(value).ok_or_else(|| {
            ActionError::new(
                format!("`note_visibility` is `{value}`."),
                "Use `author`, `translator` or `reader`.",
            )
        })?,
        None => byron_core::model::NoteVisibility::Author,
    };

    // The same words marked the same way are the same marker.
    let store = session.project.store();
    let chunks = store
        .chunks(
            &byron_core::Scope::Author,
            Some(&byron_studio::SceneId::from_string(&scene.id)),
        )
        .map_err(store_error)?;
    let (span, _) = byron_studio::selection::locate(&scene.text, &chunks, start, end)
        .map_err(|e| refused("That selection cannot be marked", e))?;
    let same = store
        .markers(&byron_core::Scope::Author, Some(&span.chunk))
        .map_err(store_error)?
        .into_iter()
        .any(|m| {
            m.span == span
                && m.kind == kind
                && m.note == note
                && m.thread.as_ref().map(|t| t.as_str().to_string()) == thread
                && m.fact.as_ref().map(|f| f.as_str().to_string()) == fact
        });
    let preview = json!({
        "kind": kind_name(kind), "scene": scene.id, "text": words,
        "note": note, "note_visibility": byron_core::scope::visibility_str(note_visibility),
        "thread": thread, "fact": fact,
    });
    if same || dry_run {
        return Ok(json!({ "dry_run": dry_run, "changed": !same, "marker": preview }));
    }
    let marker_note = note.clone();
    let marker_thread = thread.clone();
    let marker_fact = fact.clone();
    let snapshot = session
        .project
        .mark_selection(MarkerSelection {
            scene_id: scene.id.clone(),
            start,
            end,
            kind,
            note,
            thread,
            fact,
            proposal_id: None,
            clear_thread: false,
            clear_fact: false,
        })
        .map_err(|e| refused("The marker was not saved", e))?;
    if note_visibility != byron_core::model::NoteVisibility::Author {
        let created = snapshot
            .markers
            .iter()
            .find(|marker| {
                marker.span == span
                    && marker.kind == kind
                    && marker.note == marker_note
                    && marker.thread.as_ref().map(|t| t.as_str().to_string()) == marker_thread
                    && marker.fact.as_ref().map(|f| f.as_str().to_string()) == marker_fact
            })
            .cloned()
            .ok_or_else(|| refused("The marker was not saved", "new marker is missing"))?;
        let mut updated = created;
        updated.note_visibility = note_visibility;
        session
            .project
            .store()
            .insert_marker(&updated)
            .map_err(|e| refused("The marker visibility was not saved", e))?;
    }
    Ok(json!({ "dry_run": false, "changed": true, "marker": preview }))
}

fn pending<'a>(
    snapshot: &'a byron_studio::ProjectSnapshot,
    id: &str,
) -> Option<&'a byron_studio::ReviewProposal> {
    snapshot
        .proposals
        .iter()
        .find(|p| p.kind == "marker_reanchor" && p.id == id)
}

pub(crate) fn marker_reattach(
    session: &AgentSession,
    args: &Map<String, Value>,
    dry_run: bool,
) -> ActionResult {
    session.require_author("Reattaching a marker")?;
    let id = need(args, "proposal", "a `proposal` id from marker_list")?;
    let snapshot = session.project.snapshot().map_err(store_error)?;
    let Some(waiting) = pending(&snapshot, id) else {
        return Err(ActionError::new(
            format!("No marker is waiting under `{id}`."),
            "Call marker_list: `needs_reattaching` lists the markers that wait, each with its `proposal` id. One that was already reattached or rejected is no longer there.",
        ));
    };
    let scene_id = match text(args, "scene") {
        Some(which) => scene_named(session, which)?.id,
        None => waiting.payload["scene_id"]
            .as_str()
            .unwrap_or_default()
            .to_string(),
    };
    let scene = scene_named(session, &scene_id)?;
    let (start, end, words) = selection(args, &scene.text)?;
    let kind = match text(args, "kind") {
        Some(name) => kind_of(name)?,
        None => serde_json::from_value(waiting.payload["marker"]["kind"].clone())
            .unwrap_or(MarkerKind::Note),
    };
    let result = json!({
        "dry_run": dry_run, "changed": true, "proposal": id,
        "marker": { "scene": scene.id, "text": words, "note": waiting.payload["marker"]["note"] },
    });
    if dry_run {
        return Ok(result);
    }
    session
        .project
        .mark_selection(MarkerSelection {
            scene_id: scene.id.clone(),
            start,
            end,
            kind,
            note: String::new(),
            thread: None,
            fact: None,
            proposal_id: Some(id.to_string()),
            clear_thread: false,
            clear_fact: false,
        })
        .map_err(|e| refused("The marker was not reattached", e))?;
    Ok(result)
}

pub(crate) fn marker_reject(
    session: &AgentSession,
    args: &Map<String, Value>,
    dry_run: bool,
) -> ActionResult {
    session.require_author("Rejecting a marker")?;
    let id = need(args, "proposal", "a `proposal` id from marker_list")?;
    let snapshot = session.project.snapshot().map_err(store_error)?;
    if pending(&snapshot, id).is_none() {
        // Already decided, or never there: nothing waits under this id.
        return Ok(json!({ "dry_run": dry_run, "changed": false, "proposal": id }));
    }
    if !dry_run {
        session
            .project
            .reject_proposal(id)
            .map_err(|e| refused("The marker was not rejected", e))?;
    }
    Ok(json!({ "dry_run": dry_run, "changed": true, "proposal": id }))
}

pub(crate) fn marker_waiting_all(
    session: &AgentSession,
    _: &Map<String, Value>,
    _: bool,
) -> ActionResult {
    if !session.scope().is_author() {
        // Waiting markers are the author's reattachment queue; non-Author
        // sessions receive an empty list, matching note_list and marker_list.
        return Ok(json!({ "waiting": [], "count": 0 }));
    }
    let snapshot = session.project.snapshot().map_err(store_error)?;
    let waiting: Vec<Value> = snapshot
        .proposals
        .iter()
        .filter(|p| p.kind == "marker_reanchor")
        .map(|p| {
            let scene_id = p.payload["scene_id"].as_str().unwrap_or_default();
            let scene = snapshot.scenes.iter().find(|s| s.id == scene_id);
            json!({
                "proposal": p.id,
                "scene": scene_id,
                "scene_title": scene.map(|s| s.title.as_str()).unwrap_or(""),
                "scene_position": scene.map(|s| s.position.to_string()),
                "kind": p.payload["marker"]["kind"],
                "was_on": p.payload["selected_text"],
                "note": p.payload["marker"]["note"],
                "thread": p.payload["marker"]["thread"],
                "fact": p.payload["marker"]["fact"],
            })
        })
        .collect();
    let count = waiting.len();
    Ok(json!({ "waiting": waiting, "count": count }))
}

pub(crate) fn marker_edit(
    session: &AgentSession,
    args: &Map<String, Value>,
    dry_run: bool,
) -> ActionResult {
    session.require_author("Editing a marker")?;
    let id = need(args, "id", "a marker id from marker_list")?;
    let marker_id = byron_studio::MarkerId::from_string(id);
    let mut marker = session
        .project
        .store()
        .marker(&marker_id)
        .map_err(store_error)?
        .ok_or_else(|| {
            ActionError::new(
                format!("There is no marker `{id}`."),
                "Call marker_list to see the markers and use an `id` from it.",
            )
        })?;
    let before = serde_json::to_value(&marker).ok();
    let given = |name: &str| args.get(name).and_then(Value::as_str).map(str::trim);
    if let Some(kind) = text(args, "kind") {
        marker.kind = kind_of(kind)?;
    }
    if let Some(note) = args.get("note").and_then(Value::as_str) {
        marker.note = note.to_string();
    }
    if let Some(thread) = given("thread") {
        marker.thread = if thread.is_empty() {
            None
        } else {
            Some(byron_studio::ThreadId::from_string(thread))
        };
    }
    if let Some(fact) = given("fact") {
        marker.fact = if fact.is_empty() {
            None
        } else {
            Some(byron_studio::FactId::from_string(fact))
        };
    }
    if let Some(vis) = text(args, "note_visibility") {
        marker.note_visibility = byron_core::scope::visibility_from_str(vis).ok_or_else(|| {
            ActionError::new(
                format!("`note_visibility` is `{vis}`."),
                "Use `author`, `translator` or `reader`.",
            )
        })?;
    }
    let changed = serde_json::to_value(&marker).ok() != before;
    if changed && !dry_run {
        session
            .project
            .upsert_marker(marker.clone())
            .map_err(|e| refused("The marker was not updated", e))?;
    }
    Ok(json!({
        "dry_run": dry_run,
        "changed": changed,
        "marker": {
            "id": marker.id.as_str(),
            "kind": kind_name(marker.kind),
            "position": marker.position.to_string(),
            "note": marker.note,
            "note_visibility": byron_core::scope::visibility_str(marker.note_visibility),
            "thread": marker.thread.as_ref().map(|t| t.as_str()),
            "fact": marker.fact.as_ref().map(|f| f.as_str()),
        }
    }))
}

pub(crate) fn marker_delete(
    session: &AgentSession,
    args: &Map<String, Value>,
    dry_run: bool,
) -> ActionResult {
    session.require_author("Deleting a marker")?;
    let id = need(args, "id", "a marker id from marker_list")?;
    let marker_id = byron_studio::MarkerId::from_string(id);
    let exists = session
        .project
        .store()
        .marker(&marker_id)
        .map_err(store_error)?
        .is_some();
    if !exists {
        return Ok(json!({ "dry_run": dry_run, "changed": false, "id": id }));
    }
    if !dry_run {
        session
            .project
            .delete_marker(&marker_id)
            .map_err(|e| refused("The marker was not deleted", e))?;
    }
    Ok(json!({ "dry_run": dry_run, "changed": true, "id": id }))
}
