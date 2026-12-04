//! B-50 / #88: multi-writer studio canon bundles.
//!
//! One `.byron` database per writer; these actions export, inspect and
//! merge the deterministic `byron-studio-bundle-v1` shared-canon file.
//! They are registered in [`crate::actions`], require an Author session,
//! honour `dry_run`, and are idempotent. Notebook captures and Author-only
//! notes never enter a bundle.

use std::path::PathBuf;

use byron_formats::studio::{
    export_studio_bundle, import_studio_bundle, inspect_studio_bundle, ConflictPolicy,
};
use serde_json::{json, Map, Value};

use crate::actions::{path_text, store_error, text, ActionError, AgentSession};

type ActionResult = Result<Value, ActionError>;

fn need_bundle_path<'a>(
    args: &'a Map<String, Value>,
    example: &str,
) -> Result<&'a str, ActionError> {
    path_text(args, "path")
        .or_else(|| path_text(args, "bundle"))
        .ok_or_else(|| {
            ActionError::new(
                "`path` is required.",
                format!("Call again with `path` set to {example}."),
            )
        })
}

fn failed(what: &str, error: impl std::fmt::Display) -> ActionError {
    ActionError::new(
        format!("{what}: {error:#}"),
        "Nothing was changed. Fix what the message names and call again.",
    )
}

pub(crate) fn studio_bundle_export(
    session: &AgentSession,
    args: &Map<String, Value>,
    dry_run: bool,
) -> ActionResult {
    session.require_author("Exporting a studio bundle")?;
    let writer_id = text(args, "writer_id")
        .or_else(|| text(args, "writer"))
        .unwrap_or("author");
    let out = path_text(args, "out")
        .or_else(|| path_text(args, "path"))
        .ok_or_else(|| {
            ActionError::new(
                "`out` is required to export a studio bundle.",
                "Call again with `out` set to a new .json bundle path, or use `dry_run` first.",
            )
        })?;
    let report = export_studio_bundle(
        session.project.store(),
        &PathBuf::from(out),
        writer_id,
        dry_run,
    )
    .map_err(|error| failed("The studio bundle was not exported", error))?;
    let mut value = serde_json::to_value(report).map_err(store_error)?;
    if let Some(object) = value.as_object_mut() {
        object.insert("dry_run".into(), json!(dry_run));
    }
    Ok(value)
}

pub(crate) fn studio_bundle_inspect(
    session: &AgentSession,
    args: &Map<String, Value>,
    dry_run: bool,
) -> ActionResult {
    session.require_author("Inspecting a studio bundle")?;
    let path = need_bundle_path(args, "the studio bundle .json file")?;
    let report = inspect_studio_bundle(&PathBuf::from(path))
        .map_err(|error| failed("The studio bundle was not accepted", error))?;
    let mut value = serde_json::to_value(report).map_err(store_error)?;
    if let Some(object) = value.as_object_mut() {
        object.insert("valid".into(), json!(true));
        object.insert("dry_run".into(), json!(dry_run));
        object.insert("changed".into(), json!(false));
    }
    Ok(value)
}

pub(crate) fn studio_bundle_import(
    session: &AgentSession,
    args: &Map<String, Value>,
    dry_run: bool,
) -> ActionResult {
    session.require_author("Merging a studio bundle")?;
    let path = need_bundle_path(args, "the studio bundle .json file")?;
    let policy = match text(args, "conflict_policy").or_else(|| text(args, "policy")) {
        None => ConflictPolicy::FlagReview,
        Some(value) => ConflictPolicy::parse(value).ok_or_else(|| {
            ActionError::new(
                format!("`conflict_policy` is `{value}`."),
                "Use `flag_review`, `keep_local`, or `take_incoming`.",
            )
        })?,
    };
    let report = import_studio_bundle(
        session.project.store(),
        &PathBuf::from(path),
        policy,
        dry_run,
    )
    .map_err(|error| failed("The studio bundle was not merged", error))?;
    let mut value = serde_json::to_value(report).map_err(store_error)?;
    let conflict_count = value
        .get("conflicts")
        .and_then(Value::as_array)
        .map(Vec::len)
        .unwrap_or(0);
    if let Some(object) = value.as_object_mut() {
        object.insert("dry_run".into(), json!(dry_run));
        object.insert("conflict_count".into(), json!(conflict_count));
    }
    Ok(value)
}
