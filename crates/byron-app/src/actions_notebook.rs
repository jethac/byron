//! Actions for the notebook: lines the author jots down for themselves.
//! Registered in [`crate::actions`].
//!
//! A note has no position and no scope but the author's. No kit carries
//! it, and nothing here sends it anywhere.

use serde_json::{json, Map, Value};

use crate::actions::{store_error, text, ActionError, AgentSession};

type ActionResult = Result<Value, ActionError>;

fn rows(session: &AgentSession) -> Result<Vec<Value>, ActionError> {
    Ok(session
        .project
        .store()
        .notebook(session.scope())
        .map_err(store_error)?
        .into_iter()
        .map(|(id, body, created)| json!({ "id": id, "body": body, "created_at": created }))
        .collect())
}

pub(crate) fn note_list(session: &AgentSession, _: &Map<String, Value>, _: bool) -> ActionResult {
    // The store gives the notebook to an Author scope and nothing to any
    // other, so a reader's or translator's session gets an empty list.
    Ok(json!({ "notes": rows(session)? }))
}

pub(crate) fn note_add(
    session: &AgentSession,
    args: &Map<String, Value>,
    dry_run: bool,
) -> ActionResult {
    session.require_author("Writing in the notebook")?;
    let body = text(args, "body").ok_or_else(|| {
        ActionError::new(
            "`body` is required.",
            "Call again with `body`: the note, in your own words.",
        )
    })?;
    // The same words are the same note: jotting it twice keeps one.
    if let Some(existing) = rows(session)?
        .into_iter()
        .find(|n| n["body"] == json!(body))
    {
        return Ok(json!({ "dry_run": dry_run, "changed": false, "note": existing }));
    }
    if dry_run {
        return Ok(json!({ "dry_run": true, "changed": true, "note": { "body": body } }));
    }
    session.project.capture_note(body).map_err(|e| {
        ActionError::new(
            format!("The note was not kept: {e:#}"),
            "Nothing was changed. Fix what the message names and call again.",
        )
    })?;
    let note = rows(session)?
        .into_iter()
        .rev()
        .find(|n| n["body"] == json!(body))
        .unwrap_or_else(|| json!({ "body": body }));
    Ok(json!({ "dry_run": false, "changed": true, "note": note }))
}

pub(crate) fn note_edit(
    session: &AgentSession,
    args: &Map<String, Value>,
    dry_run: bool,
) -> ActionResult {
    session.require_author("Editing a note")?;
    let id = text(args, "id").ok_or_else(|| {
        ActionError::new(
            "`id` is required.",
            "Call note_list and pass the `id` of the note to edit.",
        )
    })?;
    let body = text(args, "body").ok_or_else(|| {
        ActionError::new(
            "`body` is required.",
            "Call again with `body`: the updated note text.",
        )
    })?;
    let all = rows(session)?;
    let existing = all.iter().find(|n| n["id"] == json!(id)).ok_or_else(|| {
        ActionError::new(
            format!("There is no note `{id}`."),
            "Call note_list to see the notes and use an `id` from it.",
        )
    })?;
    let changed = existing["body"] != json!(body);
    if changed && !dry_run {
        session.project.update_note(id, body).map_err(|e| {
            ActionError::new(
                format!("The note was not updated: {e:#}"),
                "Nothing was changed. Fix what the message names and call again.",
            )
        })?;
    }
    let mut updated = existing.clone();
    updated["body"] = json!(body);
    Ok(json!({ "dry_run": dry_run, "changed": changed, "note": updated }))
}

pub(crate) fn note_delete(
    session: &AgentSession,
    args: &Map<String, Value>,
    dry_run: bool,
) -> ActionResult {
    session.require_author("Deleting a note")?;
    let id = text(args, "id").ok_or_else(|| {
        ActionError::new(
            "`id` is required.",
            "Call note_list and pass the `id` of the note to delete.",
        )
    })?;
    let exists = rows(session)?.iter().any(|n| n["id"] == json!(id));
    if !exists {
        return Ok(json!({ "dry_run": dry_run, "changed": false, "id": id }));
    }
    if !dry_run {
        session.project.delete_note(id).map_err(|e| {
            ActionError::new(
                format!("The note was not deleted: {e:#}"),
                "Nothing was changed. Fix what the message names and call again.",
            )
        })?;
    }
    Ok(json!({ "dry_run": dry_run, "changed": true, "id": id }))
}
