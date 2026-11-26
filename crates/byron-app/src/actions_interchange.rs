//! Actions for interchange formats and story-method templates:
//! - B-07 Character cards (SillyTavern V2/V3 JSON & PNG) and lorebooks (`#74`, `#82`)
//! - B-08 Story-method plan templates (`#81`)
//!
//! Registered in [`crate::actions`]. Every write action requires an Author
//! session, honours `dry_run`, reports `changed`, is idempotent, and returns
//! actionable `{error, next}` messages.

use std::path::{Path, PathBuf};

use byron_core::ids::{EntityId, NodeId, PhaseId};
use byron_core::{Position, Scope};
use byron_formats::{
    apply_story_template, export_card_json_bytes, export_card_png_bytes, export_obsidian,
    export_phase_card, import_card_file, import_docx, import_fountain, import_lorebook_file,
    import_manuskript, import_obsidian, import_plottr, import_scrivener, import_ywriter,
    list_story_templates, render_fountain, render_obsidian_vault, render_plottr_json,
    render_ywriter_xml, CardImportOptions, CardVersion, LorebookImportOptions,
    ObsidianImportOptions, TemplateApplyOptions,
};
use serde_json::{json, Map, Value};

use crate::actions::{path_text, store_error, text, ActionError, AgentSession};
use crate::actions_checks::resolve_entity;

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

fn parse_position(name: &str, value: &str) -> Result<Position, ActionError> {
    Position::parse(value).map_err(|e| {
        ActionError::new(
            format!("`{name}` is not a position: {e}"),
            format!("Give `{name}` as book.chapter.scene, for example 1.1.1."),
        )
    })
}

fn failed(what: &str, error: impl std::fmt::Display) -> ActionError {
    ActionError::new(
        format!("{what}: {error:#}"),
        "Nothing was changed. Fix what the message names and call again.",
    )
}

/// Run an import closure inside a store transaction, detecting whether the
/// project snapshot changed and rolling back on `dry_run` or no-op.
pub(crate) fn run_import_atomic(
    session: &AgentSession,
    dry_run: bool,
    what: &str,
    run: impl FnOnce(&byron_core::Store) -> anyhow::Result<Value>,
) -> ActionResult {
    let store = session.project.store();
    let before = serde_json::to_value(session.project.snapshot().map_err(store_error)?)
        .unwrap_or(Value::Null);
    let mut outcome: Option<(Value, bool)> = None;
    let mut error: Option<String> = None;
    let result = store.atomic(|s| match run(s) {
        Ok(report) => {
            let after = session
                .project
                .snapshot()
                .map(|snap| serde_json::to_value(snap).unwrap_or(Value::Null))
                .map_err(|e| byron_core::Error::Other(format!("{e:#}")))?;
            let changed = after != before;
            outcome = Some((report, changed));
            if dry_run || !changed {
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
        return Err(failed(&format!("{what} failed"), message));
    }
    match outcome {
        Some((report, changed)) => {
            if !dry_run && changed {
                result.map_err(store_error)?;
            }
            Ok(json!({
                "dry_run": dry_run,
                "changed": changed,
                "imported": report,
            }))
        }
        None => Err(failed(what, "no result")),
    }
}

/// Write a single output file idempotently with atomic no-clobber creation:
/// never overwrites an existing file (even under concurrent invocations), and
/// reports `changed: false` when the destination already holds identical bytes.
pub(crate) fn write_fresh_file(out: &Path, what: &str, bytes: &[u8]) -> Result<bool, ActionError> {
    use std::io::Write;
    if out.is_dir() {
        return Err(ActionError::new(
            format!("{} is a directory, not a file.", out.display()),
            "Choose a file path that does not exist yet.",
        ));
    }
    if let Some(parent) = out.parent().filter(|p| !p.as_os_str().is_empty()) {
        std::fs::create_dir_all(parent)
            .map_err(|e| failed(&format!("Could not create {}", parent.display()), e))?;
    }
    // Write to a unique temporary file in the same directory, then publish with
    // `hard_link` (atomic no-clobber on POSIX & Windows) so concurrent writers
    // can never replace an already-published destination.
    let file_name = out
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| "export".to_string());
    static TMP_SEQ: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let seq = TMP_SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let tmp = out.with_file_name(format!(".{file_name}.tmp-{}-{seq}", std::process::id()));
    let mut f = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&tmp)
        .map_err(|e| failed(&format!("{what} temp file was not created"), e))?;
    if let Err(e) = f.write_all(bytes).and_then(|()| f.sync_all()) {
        drop(f);
        let _ = std::fs::remove_file(&tmp);
        return Err(failed(&format!("{what} was not written"), e));
    }
    drop(f);

    match std::fs::hard_link(&tmp, out) {
        Ok(()) => {
            let _ = std::fs::remove_file(&tmp);
            Ok(true)
        }
        Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {
            let _ = std::fs::remove_file(&tmp);
            if out.is_dir() {
                return Err(ActionError::new(
                    format!("{} is a directory, not a file.", out.display()),
                    "Choose a file path that does not exist yet.",
                ));
            }
            if let Ok(existing) = std::fs::read(out) {
                if existing == bytes {
                    return Ok(false);
                }
            }
            Err(ActionError::new(
                format!("{} already exists with different content.", out.display()),
                "Choose a file path that does not exist yet. Byron never overwrites existing exports.",
            ))
        }
        Err(e) => {
            // Fallback for filesystems that disallow hard links: atomic `create_new` directly.
            let _ = std::fs::remove_file(&tmp);
            match std::fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(out)
            {
                Ok(mut dest) => {
                    if let Err(we) = dest.write_all(bytes).and_then(|()| dest.sync_all()) {
                        drop(dest);
                        let _ = std::fs::remove_file(out);
                        return Err(failed(&format!("{what} was not written"), we));
                    }
                    Ok(true)
                }
                Err(ce) if ce.kind() == std::io::ErrorKind::AlreadyExists => {
                    if let Ok(existing) = std::fs::read(out) {
                        if existing == bytes {
                            return Ok(false);
                        }
                    }
                    Err(ActionError::new(
                        format!("{} already exists with different content.", out.display()),
                        "Choose a file path that does not exist yet. Byron never overwrites existing exports.",
                    ))
                }
                Err(_) => Err(failed(&format!("{what} was not published"), e)),
            }
        }
    }
}

// ------------------------------------------------ B-07 Character Cards -----

pub(crate) fn card_import(
    session: &AgentSession,
    args: &Map<String, Value>,
    dry_run: bool,
) -> ActionResult {
    session.require_author("Importing a character card")?;
    let path = PathBuf::from(need_path(
        args,
        "path",
        "path to a SillyTavern V2/V3 .json or .png character card",
    )?);
    let entity: Option<EntityId> = match text(args, "entity") {
        Some(wanted) => Some(resolve_entity(session, &Scope::Author, wanted)?),
        None => None,
    };
    let from = text(args, "from")
        .map(|s| parse_position("from", s))
        .transpose()?;
    let until = text(args, "until")
        .map(|s| parse_position("until", s))
        .transpose()?;
    let opts = CardImportOptions {
        entity,
        label: text(args, "label").map(str::to_string),
        from,
        until,
        source: text(args, "source").map(str::to_string),
        import_lorebook: args.get("import_lorebook").and_then(Value::as_bool),
        request_key: text(args, "request_key").map(str::to_string),
    };
    run_import_atomic(session, dry_run, "The character card import", |store| {
        let r = import_card_file(store, &path, &opts)?;
        Ok(serde_json::to_value(r)?)
    })
}

pub(crate) fn card_export(
    session: &AgentSession,
    args: &Map<String, Value>,
    dry_run: bool,
) -> ActionResult {
    session.require_author("Exporting a character card")?;
    let store = session.project.store();
    let format = text(args, "format").unwrap_or("json");
    if !matches!(format, "json" | "png") {
        return Err(ActionError::new(
            format!("`format` is `{format}`."),
            "Use `json` or `png`.",
        ));
    }
    let version = match text(args, "version").unwrap_or("auto") {
        "auto" => CardVersion::Auto,
        "v2" | "2" | "2.0" => CardVersion::V2,
        "v3" | "3" | "3.0" => CardVersion::V3,
        other => {
            return Err(ActionError::new(
                format!("`version` is `{other}`."),
                "Use `auto`, `v2`, or `v3`.",
            ))
        }
    };

    let scope = resolve_export_scope(args)?;

    // Resolve phase either directly by `phase` id or via `entity` (when the entity has a phase).
    let phase_id = resolve_phase_id(session, args, &scope)?;

    let (card, card_json) = export_phase_card(store, &scope, &phase_id, version).map_err(|e| {
        ActionError::new(
            format!("The character card could not be exported: {e:#}"),
            "Call voice_phase_list to check which phases are visible at this scope.",
        )
    })?;

    if dry_run {
        return Ok(json!({
            "dry_run": true,
            "changed": true,
            "format": format,
            "spec": card_json["spec"],
            "spec_version": card_json["spec_version"],
            "phase": phase_id.as_str(),
            "card": card_json,
        }));
    }

    let out = PathBuf::from(need_path(
        args,
        "out",
        "destination .json or .png file path that does not exist yet",
    )?);
    let bytes = if format == "png" {
        let base_png = match path_text(args, "base_png") {
            Some(p) => Some(std::fs::read(p).map_err(|e| {
                ActionError::new(
                    format!("Could not read base_png `{p}`: {e}"),
                    "Pass an existing valid PNG file for `base_png`, or leave it out.",
                )
            })?),
            None => None,
        };
        export_card_png_bytes(store, &scope, &phase_id, version, base_png.as_deref())
            .map_err(|e| failed("The PNG character card could not be encoded", e))?
    } else {
        export_card_json_bytes(store, &scope, &phase_id, version)
            .map_err(|e| failed("The JSON character card could not be encoded", e))?
    };

    let changed = write_fresh_file(&out, "The character card", &bytes)?;
    Ok(json!({
        "dry_run": false,
        "changed": changed,
        "format": format,
        "spec": card.spec,
        "spec_version": card.spec_version,
        "phase": phase_id.as_str(),
        "path": out.display().to_string(),
        "bytes": bytes.len(),
    }))
}

fn resolve_export_scope(args: &Map<String, Value>) -> Result<Scope, ActionError> {
    let scope_name = text(args, "scope").unwrap_or("author");
    match scope_name {
        "author" => {
            if text(args, "upto").is_some() {
                return Err(ActionError::new(
                    "`upto` is only used with `reader` or `translator` scope.",
                    "Set `scope` to `reader` or `translator`, or omit `upto`.",
                ));
            }
            Ok(Scope::Author)
        }
        "reader" => {
            let upto = parse_position("upto", need(args, "upto", "\"1.5.1\"")?)?;
            Ok(Scope::Reader { upto })
        }
        "translator" => {
            let upto = parse_position("upto", need(args, "upto", "\"1.5.1\"")?)?;
            Ok(Scope::Translator {
                upto,
                redact: Default::default(),
            })
        }
        other => Err(ActionError::new(
            format!("`scope` is `{other}`."),
            "Use `author`, `reader`, or `translator`.",
        )),
    }
}

fn resolve_phase_id(
    session: &AgentSession,
    args: &Map<String, Value>,
    scope: &Scope,
) -> Result<PhaseId, ActionError> {
    if let Some(pid) = text(args, "phase") {
        return Ok(PhaseId::from_string(pid));
    }
    if let Some(ent) = text(args, "entity") {
        let eid = resolve_entity(session, &Scope::Author, ent)?;
        let phases = session
            .project
            .store()
            .phases(scope, Some(&eid))
            .map_err(store_error)?;
        match phases.as_slice() {
            [one] => return Ok(one.id.clone()),
            [] => {
                return Err(ActionError::new(
                    format!("Entity `{ent}` has no voice phase visible in this scope."),
                    "Add or import a voice phase first, or widen the export scope.",
                ))
            }
            many => {
                let ids: Vec<&str> = many.iter().map(|p| p.id.as_str()).collect();
                return Err(ActionError::new(
                    format!(
                        "Entity `{ent}` has {} voice phases; specify which one with `phase`.",
                        many.len()
                    ),
                    format!("Pass `phase` set to one of: {}.", ids.join(", ")),
                ));
            }
        }
    }
    Err(ActionError::new(
        "Either `phase` or `entity` is required.",
        "Call voice_phase_list and pass `phase` (or `entity` if the character has one phase).",
    ))
}

// ------------------------------------------------ B-07 Lorebook Import -----

pub(crate) fn lorebook_import(
    session: &AgentSession,
    args: &Map<String, Value>,
    dry_run: bool,
) -> ActionResult {
    session.require_author("Importing a lorebook")?;
    let path = PathBuf::from(need_path(
        args,
        "path",
        "path to a SillyTavern or Agnai lorebook .json (or PNG card with character_book)",
    )?);
    let subject: Option<EntityId> = match text(args, "subject") {
        Some(wanted) => Some(resolve_entity(session, &Scope::Author, wanted)?),
        None => None,
    };
    let at = text(args, "at")
        .map(|s| parse_position("at", s))
        .transpose()?;
    let opts = LorebookImportOptions {
        subject,
        source: text(args, "source").map(str::to_string),
        at,
        request_key: text(args, "request_key").map(str::to_string),
    };
    run_import_atomic(session, dry_run, "The lorebook import", |store| {
        let r = import_lorebook_file(store, &path, &opts)?;
        Ok(serde_json::to_value(r)?)
    })
}

// ------------------------------------------------ B-08 Story Templates -----

pub(crate) fn plan_templates(
    _session: &AgentSession,
    _args: &Map<String, Value>,
    _dry_run: bool,
) -> ActionResult {
    let templates = list_story_templates();
    Ok(json!({ "templates": templates }))
}

pub(crate) fn plan_apply_template(
    session: &AgentSession,
    args: &Map<String, Value>,
    dry_run: bool,
) -> ActionResult {
    session.require_author("Applying a story-method template")?;
    let template = need(
        args,
        "template",
        "\"three_act\", \"save_the_cat\", \"heros_journey\", \"kishotenketsu\", \"seven_point\", or \"snowflake\"",
    )?;

    let positive_u64 = |name: &str| -> Result<Option<u64>, ActionError> {
        match args.get(name) {
            None => Ok(None),
            Some(Value::Number(n)) => match n.as_u64() {
                Some(v) if v >= 1 => Ok(Some(v)),
                _ => Err(ActionError::new(
                    format!("`{name}` must be a whole number, 1 or more."),
                    format!("Pass `{name}` as a positive integer, or omit it."),
                )),
            },
            _ => Err(ActionError::new(
                format!("`{name}` must be an integer."),
                format!("Pass `{name}` as a positive integer, or omit it."),
            )),
        }
    };

    let book = match positive_u64("book")? {
        Some(v) => u16::try_from(v).map_err(|_| {
            ActionError::new(
                "`book` is too large.",
                "Use a book number between 1 and 65535.",
            )
        })?,
        None => 1,
    };
    let start_chapter = match positive_u64("start_chapter")? {
        Some(v) => u32::try_from(v).map_err(|_| {
            ActionError::new(
                "`start_chapter` is too large.",
                "Use a valid chapter number from 1.",
            )
        })?,
        None => 1,
    };
    let chapters = match positive_u64("chapters")? {
        Some(v) => Some(u32::try_from(v).map_err(|_| {
            ActionError::new(
                "`chapters` is too large.",
                "Use a valid chapter count from 1.",
            )
        })?),
        None => None,
    };
    let parent = text(args, "parent").map(NodeId::from_string);
    let opts = TemplateApplyOptions {
        book,
        start_chapter,
        chapters,
        parent,
        request_key: text(args, "request_key").map(str::to_string),
    };

    let report =
        apply_story_template(session.project.store(), template, &opts, dry_run).map_err(|e| {
            ActionError::new(
                format!("The template could not be applied: {e:#}"),
                "Call plan_templates to see valid template ids, and check `parent`/`chapters`.",
            )
        })?;

    let nodes: Vec<Value> = report
        .nodes
        .iter()
        .map(|n| {
            json!({
                "id": n.id.as_str(),
                "parent": n.parent.as_ref().map(|p| p.as_str()),
                "order": n.order,
                "label": n.label,
                "from": n.span.0.to_string(),
                "until": n.span.1.map(|p| p.to_string()),
                "summary": n.summary,
            })
        })
        .collect();

    Ok(json!({
        "dry_run": dry_run,
        "changed": report.changed,
        "created": report.created,
        "template": report.template_id,
        "name": report.template_name,
        "nodes": nodes,
    }))
}

// ----------------------------------------- B-05 & B-06 Format Importers ----

/// Compute a deterministic 128-bit content fingerprint of a file or directory
/// tree (sorted relative paths + file bytes, ignoring symlinks) so retrying the
/// exact same import is idempotent without blocking distinct imports that happen
/// to share scene prose.
fn fingerprint_source(path: &Path) -> Option<String> {
    const MAX_HASH_BYTES: u64 = 64 * 1024 * 1024;
    let mut h1: u64 = 0xcbf2_9ce4_8422_2325;
    let mut h2: u64 = 0x9e37_79b9_7f4a_7c15;
    let mut hashed_bytes: u64 = 0;

    fn mix(h1: &mut u64, h2: &mut u64, bytes: &[u8]) {
        for &b in bytes {
            *h1 = (*h1 ^ b as u64).wrapping_mul(0x1000_0000_01b3);
            *h2 = (*h2 ^ b as u64).wrapping_mul(0x0000_0100_0000_01b3);
        }
    }

    fn walk(
        base: &Path,
        cur: &Path,
        h1: &mut u64,
        h2: &mut u64,
        hashed_bytes: &mut u64,
    ) -> std::io::Result<()> {
        let meta = std::fs::symlink_metadata(cur)?;
        if meta.file_type().is_symlink() {
            return Err(std::io::Error::new(
                std::io::ErrorKind::InvalidInput,
                "symlink",
            ));
        }
        if meta.is_file() {
            let rel = cur
                .strip_prefix(base)
                .unwrap_or(cur)
                .to_string_lossy()
                .replace('\\', "/");
            mix(h1, h2, b"F\0");
            mix(h1, h2, rel.as_bytes());
            mix(h1, h2, b"\0");
            let data = std::fs::read(cur)?;
            *hashed_bytes = hashed_bytes.saturating_add(data.len() as u64);
            if *hashed_bytes > MAX_HASH_BYTES {
                return Err(std::io::Error::new(
                    std::io::ErrorKind::InvalidData,
                    "source exceeds hash limit",
                ));
            }
            mix(h1, h2, &(data.len() as u64).to_le_bytes());
            mix(h1, h2, &data);
            return Ok(());
        }
        if meta.is_dir() {
            let mut entries: Vec<PathBuf> = std::fs::read_dir(cur)?
                .filter_map(|e| e.ok().map(|e| e.path()))
                .collect();
            entries.sort();
            for entry in entries {
                walk(base, &entry, h1, h2, hashed_bytes)?;
            }
        }
        Ok(())
    }

    let meta = std::fs::symlink_metadata(path).ok()?;
    if meta.file_type().is_symlink() {
        return None;
    }
    if meta.is_file() {
        let data = std::fs::read(path).ok()?;
        if data.len() as u64 > MAX_HASH_BYTES {
            return None;
        }
        mix(&mut h1, &mut h2, b"SINGLE\0");
        mix(&mut h1, &mut h2, &(data.len() as u64).to_le_bytes());
        mix(&mut h1, &mut h2, &data);
    } else if meta.is_dir() {
        walk(path, path, &mut h1, &mut h2, &mut hashed_bytes).ok()?;
    } else {
        return None;
    }
    Some(format!("{h1:016x}{h2:016x}"))
}

fn import_meta_key(tag: &str, args: &Map<String, Value>, path: &Path) -> Option<String> {
    if let Some(rk) = text(args, "request_key") {
        let mut h1: u64 = 0xcbf2_9ce4_8422_2325;
        let mut h2: u64 = 0x9e37_79b9_7f4a_7c15;
        for &b in rk.as_bytes() {
            h1 = (h1 ^ b as u64).wrapping_mul(0x1000_0000_01b3);
            h2 = (h2 ^ b as u64).wrapping_mul(0x0000_0100_0000_01b3);
        }
        return Some(format!("interchange.import.{tag}.req.{h1:016x}{h2:016x}"));
    }
    fingerprint_source(path).map(|fp| format!("interchange.import.{tag}.src.{fp}"))
}

/// Run an appending manuscript/project importer with idempotency tracked via
/// `Store::meta` (keyed by explicit `request_key` or the full normalized source
/// content fingerprint). Dry runs never persist the completion key.
fn run_append_import(
    session: &AgentSession,
    args: &Map<String, Value>,
    dry_run: bool,
    tag: &str,
    path: &Path,
    what: &str,
    run: impl FnOnce(&byron_core::Store) -> anyhow::Result<Value>,
) -> ActionResult {
    let meta_key = import_meta_key(tag, args, path);
    if let Some(ref key) = meta_key {
        if let Some(prev) = session.project.store().get_meta(key).map_err(store_error)? {
            let prev_report = serde_json::from_str::<Value>(&prev).unwrap_or_else(|_| json!({}));
            return Ok(json!({
                "dry_run": dry_run,
                "changed": false,
                "already_imported": true,
                "imported": prev_report,
            }));
        }
    }

    run_import_atomic(session, dry_run, what, |store| {
        let report = run(store)?;
        if let Some(ref key) = meta_key {
            let encoded = serde_json::to_string(&report)?;
            store.set_meta(key, &encoded)?;
        }
        Ok(report)
    })
}

pub(crate) fn scrivener_import(
    session: &AgentSession,
    args: &Map<String, Value>,
    dry_run: bool,
) -> ActionResult {
    session.require_author("Importing a Scrivener project")?;
    let path = PathBuf::from(need_path(args, "path", "path to a .scriv project folder")?);
    run_append_import(
        session,
        args,
        dry_run,
        "scrivener",
        &path,
        "The Scrivener import",
        |store| {
            let r = import_scrivener(store, &path)?;
            Ok(serde_json::to_value(r)?)
        },
    )
}

pub(crate) fn docx_import(
    session: &AgentSession,
    args: &Map<String, Value>,
    dry_run: bool,
) -> ActionResult {
    session.require_author("Importing a DOCX manuscript")?;
    let path = PathBuf::from(need_path(args, "path", "path to a .docx manuscript file")?);
    run_append_import(
        session,
        args,
        dry_run,
        "docx",
        &path,
        "The DOCX import",
        |store| {
            let r = import_docx(store, &path)?;
            Ok(serde_json::to_value(r)?)
        },
    )
}

pub(crate) fn fountain_import(
    session: &AgentSession,
    args: &Map<String, Value>,
    dry_run: bool,
) -> ActionResult {
    session.require_author("Importing a Fountain screenplay")?;
    let path = PathBuf::from(need_path(args, "path", "path to a .fountain file")?);
    run_append_import(
        session,
        args,
        dry_run,
        "fountain",
        &path,
        "The Fountain import",
        |store| {
            let r = import_fountain(store, &path)?;
            Ok(serde_json::to_value(r)?)
        },
    )
}

pub(crate) fn fountain_export(
    session: &AgentSession,
    args: &Map<String, Value>,
    dry_run: bool,
) -> ActionResult {
    session.require_author("Exporting a Fountain screenplay")?;
    let snap = session.project.snapshot().map_err(store_error)?;
    let title = text(args, "title").unwrap_or(&snap.project.title);
    let rendered = render_fountain(session.project.store(), Some(title))
        .map_err(|e| failed("The Fountain export could not be rendered", e))?;
    if dry_run {
        return Ok(json!({
            "dry_run": true,
            "changed": true,
            "scenes": snap.scenes.len(),
            "bytes": rendered.len(),
        }));
    }
    let out = PathBuf::from(need_path(
        args,
        "out",
        "destination .fountain file path that does not exist yet",
    )?);
    let changed = write_fresh_file(&out, "The Fountain screenplay", rendered.as_bytes())?;
    Ok(json!({
        "dry_run": false,
        "changed": changed,
        "scenes": snap.scenes.len(),
        "bytes": rendered.len(),
        "path": out.display().to_string(),
    }))
}

pub(crate) fn ywriter_import(
    session: &AgentSession,
    args: &Map<String, Value>,
    dry_run: bool,
) -> ActionResult {
    session.require_author("Importing a yWriter project")?;
    let path = PathBuf::from(need_path(args, "path", "path to a .yw7 file")?);
    run_append_import(
        session,
        args,
        dry_run,
        "ywriter",
        &path,
        "The yWriter import",
        |store| {
            let r = import_ywriter(store, &path)?;
            Ok(serde_json::to_value(r)?)
        },
    )
}

pub(crate) fn ywriter_export(
    session: &AgentSession,
    args: &Map<String, Value>,
    dry_run: bool,
) -> ActionResult {
    session.require_author("Exporting a yWriter project")?;
    let snap = session.project.snapshot().map_err(store_error)?;
    let title = text(args, "title").unwrap_or(&snap.project.title);
    let rendered = render_ywriter_xml(session.project.store(), title)
        .map_err(|e| failed("The yWriter export could not be rendered", e))?;
    if dry_run {
        return Ok(json!({
            "dry_run": true,
            "changed": true,
            "scenes": snap.scenes.len(),
            "bytes": rendered.len(),
        }));
    }
    let out = PathBuf::from(need_path(
        args,
        "out",
        "destination .yw7 file path that does not exist yet",
    )?);
    let changed = write_fresh_file(&out, "The yWriter project", rendered.as_bytes())?;
    Ok(json!({
        "dry_run": false,
        "changed": changed,
        "scenes": snap.scenes.len(),
        "bytes": rendered.len(),
        "path": out.display().to_string(),
    }))
}

pub(crate) fn plottr_import(
    session: &AgentSession,
    args: &Map<String, Value>,
    dry_run: bool,
) -> ActionResult {
    session.require_author("Importing a Plottr project")?;
    let path = PathBuf::from(need_path(args, "path", "path to a .pltr file")?);
    run_append_import(
        session,
        args,
        dry_run,
        "plottr",
        &path,
        "The Plottr import",
        |store| {
            let r = import_plottr(store, &path)?;
            Ok(serde_json::to_value(r)?)
        },
    )
}

pub(crate) fn plottr_export(
    session: &AgentSession,
    args: &Map<String, Value>,
    dry_run: bool,
) -> ActionResult {
    session.require_author("Exporting a Plottr project")?;
    let snap = session.project.snapshot().map_err(store_error)?;
    let title = text(args, "title").unwrap_or(&snap.project.title);
    let rendered = render_plottr_json(session.project.store(), title)
        .map_err(|e| failed("The Plottr export could not be rendered", e))?;
    let bytes = serde_json::to_vec_pretty(&rendered)
        .map_err(|e| failed("The Plottr JSON could not be serialized", e))?;
    if dry_run {
        return Ok(json!({
            "dry_run": true,
            "changed": true,
            "beats": rendered["beats"].as_array().map(|a| a.len()).unwrap_or(0),
            "cards": rendered["cards"].as_array().map(|a| a.len()).unwrap_or(0),
            "bytes": bytes.len(),
        }));
    }
    let out = PathBuf::from(need_path(
        args,
        "out",
        "destination .pltr file path that does not exist yet",
    )?);
    let changed = write_fresh_file(&out, "The Plottr project", &bytes)?;
    Ok(json!({
        "dry_run": false,
        "changed": changed,
        "beats": rendered["beats"].as_array().map(|a| a.len()).unwrap_or(0),
        "cards": rendered["cards"].as_array().map(|a| a.len()).unwrap_or(0),
        "bytes": bytes.len(),
        "path": out.display().to_string(),
    }))
}

pub(crate) fn manuskript_import(
    session: &AgentSession,
    args: &Map<String, Value>,
    dry_run: bool,
) -> ActionResult {
    session.require_author("Importing a Manuskript project")?;
    let path = PathBuf::from(need_path(
        args,
        "path",
        "path to a Manuskript project folder",
    )?);
    run_append_import(
        session,
        args,
        dry_run,
        "manuskript",
        &path,
        "The Manuskript import",
        |store| {
            let r = import_manuskript(store, &path)?;
            Ok(serde_json::to_value(r)?)
        },
    )
}

// --------------------------------------------------- Obsidian Interop ------

fn resolve_obsidian_scope(
    session: &AgentSession,
    args: &Map<String, Value>,
) -> Result<Scope, ActionError> {
    if !session.scope().is_author() {
        return Ok(session.scope().clone());
    }
    let scope_name = text(args, "scope").unwrap_or("author");
    let chapter = args.get("through_chapter").and_then(Value::as_u64);
    let upto_arg = text(args, "upto");

    match scope_name {
        "author" => {
            if chapter.is_some() || upto_arg.is_some() {
                return Err(ActionError::new(
                    "`through_chapter` and `upto` are only used with `reader` or `translator` scope.",
                    "Set `scope` to `reader` or `translator`, or omit the bound for an Author vault.",
                ));
            }
            Ok(Scope::Author)
        }
        "reader" | "translator" => {
            let upto = match (chapter, upto_arg) {
                (Some(0), _) => {
                    return Err(ActionError::new(
                        "Chapter numbers start at 1.",
                        "Pass `through_chapter` >= 1, or `upto` as book.chapter.scene.",
                    ))
                }
                (Some(ch), None) => Position::end_of_chapter(1, ch as u32),
                (None, Some(u)) => parse_position("upto", u)?,
                (Some(_), Some(_)) => {
                    return Err(ActionError::new(
                        "Give `through_chapter` or `upto`, not both.",
                        "Pass either `through_chapter` or `upto`.",
                    ))
                }
                (None, None) => {
                    return Err(ActionError::new(
                        "A reader or translator Obsidian vault needs a bound.",
                        "Pass `through_chapter` (e.g. 5) or `upto` (e.g. 1.5.1).",
                    ))
                }
            };
            if scope_name == "reader" {
                Ok(Scope::Reader { upto })
            } else {
                Ok(Scope::Translator {
                    upto,
                    redact: Default::default(),
                })
            }
        }
        other => Err(ActionError::new(
            format!("`scope` is `{other}`."),
            "Use `author`, `reader`, or `translator`.",
        )),
    }
}

fn dir_bytes_tree(dir: &Path) -> std::io::Result<std::collections::BTreeMap<String, Vec<u8>>> {
    fn walk(
        root: &Path,
        dir: &Path,
        out: &mut std::collections::BTreeMap<String, Vec<u8>>,
    ) -> std::io::Result<()> {
        for entry in std::fs::read_dir(dir)? {
            let entry = entry?;
            let ft = entry.file_type()?;
            if ft.is_symlink() {
                return Err(std::io::Error::new(
                    std::io::ErrorKind::InvalidInput,
                    "symlink in vault",
                ));
            }
            let p = entry.path();
            if ft.is_dir() {
                walk(root, &p, out)?;
            } else if ft.is_file() {
                let rel = p
                    .strip_prefix(root)
                    .unwrap_or(&p)
                    .to_string_lossy()
                    .replace('\\', "/");
                out.insert(rel, std::fs::read(&p)?);
            }
        }
        Ok(())
    }
    let mut out = std::collections::BTreeMap::new();
    walk(dir, dir, &mut out)?;
    Ok(out)
}

pub(crate) fn obsidian_export(
    session: &AgentSession,
    args: &Map<String, Value>,
    dry_run: bool,
) -> ActionResult {
    session.require_author("Exporting an Obsidian vault")?;
    let scope = resolve_obsidian_scope(session, args)?;
    let snap = session.project.snapshot().map_err(store_error)?;
    let title = text(args, "title").unwrap_or(&snap.project.title);
    let store = session.project.store();

    let (rendered, report) = render_obsidian_vault(store, &scope, title)
        .map_err(|e| failed("The Obsidian vault could not be rendered", e))?;
    if dry_run {
        return Ok(json!({
            "dry_run": true,
            "changed": true,
            "would_export": report,
        }));
    }

    let out = PathBuf::from(need_path(
        args,
        "out",
        "destination folder for the Obsidian vault (must not exist yet)",
    )?);
    if out.exists() {
        let expected: std::collections::BTreeMap<String, Vec<u8>> = rendered
            .into_iter()
            .map(|(k, v)| (k, v.into_bytes()))
            .collect();
        if out.is_dir() && dir_bytes_tree(&out).ok().is_some_and(|cur| cur == expected) {
            return Ok(json!({
                "dry_run": false,
                "changed": false,
                "exported": report,
                "path": out.display().to_string(),
            }));
        }
        return Err(ActionError::new(
            format!("{} already holds something else.", out.display()),
            "Choose a folder that does not exist yet. Byron never overwrites an exported vault.",
        ));
    }

    let report = export_obsidian(store, &scope, &out, title)
        .map_err(|e| failed("The Obsidian vault was not written", e))?;
    Ok(json!({
        "dry_run": false,
        "changed": true,
        "exported": report,
        "path": out.display().to_string(),
    }))
}

pub(crate) fn obsidian_import(
    session: &AgentSession,
    args: &Map<String, Value>,
    dry_run: bool,
) -> ActionResult {
    session.require_author("Importing an Obsidian vault")?;
    let path = PathBuf::from(need_path(args, "path", "path to an Obsidian vault folder")?);
    let opts = ObsidianImportOptions {
        source: text(args, "source").map(str::to_string),
        request_key: text(args, "request_key").map(str::to_string),
    };
    run_import_atomic(session, dry_run, "The Obsidian vault import", |store| {
        let r = import_obsidian(store, &path, &opts)?;
        Ok(serde_json::to_value(r)?)
    })
}
