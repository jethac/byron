//! The open project and everything a shell does to it: create, open, fork
//! and close; scenes, canon, plan and marker edits; kit export, import and
//! diff; publishing; checkpoints. Each function takes the shell's
//! [`StudioState`] and returns the full project snapshot (or a report) or a
//! user-facing string error. Domain rules live in `byron-studio` below.

use std::fs;
use std::sync::Mutex;

use byron_studio::{ProjectSnapshot, StudioProject};
use serde::Deserialize;

/// The open project. The backend owns exactly one at a time; opening or
/// forking replaces it.
pub struct StudioState(pub Mutex<Option<StudioProject>>);

impl StudioState {
    pub fn new() -> Self {
        Self(Mutex::new(None))
    }

    fn with_project<R>(
        &self,
        op: impl FnOnce(&StudioProject) -> anyhow::Result<R>,
    ) -> Result<R, String> {
        let guard = self
            .0
            .lock()
            .map_err(|_| "studio state poisoned".to_string())?;
        match guard.as_ref() {
            Some(project) => op(project).map_err(|error| error.to_string()),
            None => Err("No project open".to_string()),
        }
    }

    fn replace<R>(
        &self,
        make: impl FnOnce() -> anyhow::Result<(StudioProject, R)>,
    ) -> Result<R, String> {
        let (project, result) = make().map_err(|error| error.to_string())?;
        let mut guard = self
            .0
            .lock()
            .map_err(|_| "studio state poisoned".to_string())?;
        *guard = Some(project);
        Ok(result)
    }

    /// Run a registry action on the open project, as the author. The
    /// project is lent to an Author [`AgentSession`] for the call and taken
    /// back afterwards; the lock is held throughout, so nothing else sees
    /// the project missing.
    pub fn author_action(
        &self,
        name: &str,
        args: &serde_json::Value,
    ) -> Result<serde_json::Value, crate::actions::ActionError> {
        self.author_action_with(name, args, None)
    }

    /// [`Self::author_action`], with the machine's model settings for the
    /// assistance actions.
    pub fn author_action_with(
        &self,
        name: &str,
        args: &serde_json::Value,
        provider: Option<&crate::provider::ProviderState>,
    ) -> Result<serde_json::Value, crate::actions::ActionError> {
        use crate::actions::{self, ActionError, AgentSession};
        let mut guard = self.0.lock().map_err(|_| {
            ActionError::new(
                "Byron's project state is damaged.",
                "Restart Byron and open the project again.",
            )
        })?;
        let Some(project) = guard.take() else {
            return Err(ActionError::new(
                "No project is open.",
                "Open or create a project first.",
            ));
        };
        let mut session = AgentSession::author(project);
        if let Some(provider) = provider {
            session = session.with_provider(provider);
        }
        let result = actions::call(&session, name, args);
        *guard = Some(session.into_project());
        result
    }

    /// Clears the live project state, as `close_series` does. Idempotent:
    /// closing with nothing open succeeds because the goal state "no project
    /// open" is already reached. Afterwards `get_snapshot` (and every other
    /// project command) rejects with "No project open" until a project is
    /// opened again.
    pub fn close(&self) -> Result<(), String> {
        let mut guard = self
            .0
            .lock()
            .map_err(|_| "studio state poisoned".to_string())?;
        *guard = None;
        Ok(())
    }
}

impl Default for StudioState {
    fn default() -> Self {
        Self::new()
    }
}

/// Position as sent by the frontend: the `{book, chapter, scene, para?}`
/// object used across the snapshot serde. The studio facade takes positions
/// as `b.c.s[.p]` strings, so this converts at the IPC boundary.
#[derive(Debug, Clone, Copy, Deserialize)]
pub struct PositionWire {
    pub book: u16,
    pub chapter: u32,
    pub scene: u16,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub para: Option<u32>,
}

impl From<PositionWire> for byron_studio::Position {
    fn from(wire: PositionWire) -> Self {
        match wire.para {
            Some(para) => Self::para_pos(wire.book, wire.chapter, wire.scene, para),
            None => Self::new(wire.book, wire.chapter, wire.scene),
        }
    }
}

fn string_arg(value: &str, name: &str) -> Result<String, String> {
    let trimmed = value.trim();
    if trimmed.is_empty() {
        return Err(format!("{name} must not be empty"));
    }
    Ok(trimmed.to_string())
}

pub fn create_series(
    path: String,
    title: String,
    kind: String,
    state: &StudioState,
) -> Result<ProjectSnapshot, String> {
    let path = string_arg(&path, "path")?;
    let title = string_arg(&title, "title")?;
    let kind = string_arg(&kind, "kind")?;
    state.replace(|| {
        let project = StudioProject::create(std::path::Path::new(&path), &title, &kind)?;
        let snapshot = project.snapshot()?;
        Ok((project, snapshot))
    })
}

pub fn open_series(path: String, state: &StudioState) -> Result<ProjectSnapshot, String> {
    let path = string_arg(&path, "path")?;
    state.replace(|| {
        let project = StudioProject::open(std::path::Path::new(&path))?;
        let snapshot = project.snapshot()?;
        Ok((project, snapshot))
    })
}

pub fn get_snapshot(state: &StudioState) -> Result<ProjectSnapshot, String> {
    state.with_project(|project| project.snapshot())
}

/// Closes the open project, clearing the live studio state. Idempotent and
/// returns no snapshot — there is no project left to describe. The next
/// `get_snapshot` rejects until a project is opened again, so the launcher
/// cannot silently re-open what the author just closed.
pub fn close_series(state: &StudioState) -> Result<(), String> {
    state.close()
}

pub fn create_scene(
    title: String,
    position: PositionWire,
    state: &StudioState,
) -> Result<ProjectSnapshot, String> {
    let title = string_arg(&title, "title")?;
    let position: byron_studio::Position = position.into();
    state.with_project(|project| project.create_scene(&title, &position.to_string()))
}

pub fn save_scene(
    id: String,
    text: String,
    state: &StudioState,
) -> Result<ProjectSnapshot, String> {
    state.with_project(|project| project.save_scene(&id, &text))
}

pub fn upsert_entity(
    entity: byron_studio::Entity,
    state: &StudioState,
) -> Result<ProjectSnapshot, String> {
    state.with_project(|project| project.upsert_entity(entity))
}

pub fn upsert_alias(
    alias: byron_studio::Alias,
    state: &StudioState,
) -> Result<ProjectSnapshot, String> {
    state.with_project(|project| project.upsert_alias(alias))
}

pub fn upsert_fact(
    fact: byron_studio::Fact,
    state: &StudioState,
) -> Result<ProjectSnapshot, String> {
    state.with_project(|project| project.upsert_fact(fact))
}

pub fn upsert_thread(
    thread: byron_studio::Thread,
    state: &StudioState,
) -> Result<ProjectSnapshot, String> {
    state.with_project(|project| project.upsert_thread(thread))
}

pub fn capture_note(body: String, state: &StudioState) -> Result<ProjectSnapshot, String> {
    let body = string_arg(&body, "body")?;
    state.with_project(|project| project.capture_note(&body))
}

pub fn fork_series(
    path: String,
    title: String,
    state: &StudioState,
) -> Result<ProjectSnapshot, String> {
    let path = string_arg(&path, "path")?;
    let title = string_arg(&title, "title")?;
    state.replace(|| {
        let guard = state
            .0
            .lock()
            .map_err(|_| anyhow::anyhow!("studio state poisoned"))?;
        let current = guard
            .as_ref()
            .ok_or_else(|| anyhow::anyhow!("No project open"))?;
        // fork_to retains stable canon IDs and source provenance, per #92.
        let forked = current.fork_to(std::path::Path::new(&path), &title)?;
        let snapshot = forked.snapshot()?;
        drop(guard);
        Ok((forked, snapshot))
    })
}

pub fn check_series(state: &StudioState) -> Result<ProjectSnapshot, String> {
    state.with_project(|project| project.check())
}

pub fn upsert_plan(
    plan: byron_studio::PlanNode,
    state: &StudioState,
) -> Result<ProjectSnapshot, String> {
    state.with_project(|project| project.upsert_plan(plan))
}

pub fn upsert_phase(
    phase: byron_studio::VoicePhase,
    state: &StudioState,
) -> Result<ProjectSnapshot, String> {
    state.with_project(|project| project.upsert_phase(phase))
}

/// Editor selection annotation. `start`/`end` are DOM UTF-16 offsets; the
/// studio facade converts them to chunk byte spans. Reattachment carries a
/// pending `marker_reanchor` proposal id; nothing is guessed here.
pub fn mark_selection(
    selection: byron_studio::MarkerSelection,
    state: &StudioState,
) -> Result<ProjectSnapshot, String> {
    state.with_project(|project| project.mark_selection(selection))
}

pub fn reject_proposal(id: String, state: &StudioState) -> Result<ProjectSnapshot, String> {
    let id = string_arg(&id, "id")?;
    state.with_project(|project| project.reject_proposal(&id))
}

// ---------------------------------------------------------------------------
// Kits: durable interchange export/import, Markdown publish, kit diff and
// local git checkpoints. All thin wrappers over byron-formats / byron-git;
// the open-project guard and verbatim string errors match every other
// command. Interface agreed in coordination issue #21.
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, serde::Serialize)]
pub struct ExportReport {
    pub path: String,
    pub scope: String,
}

#[derive(Debug, Clone, Default, serde::Serialize)]
pub struct ImportReportWire {
    pub entities: usize,
    pub aliases: usize,
    pub facts: usize,
    pub threads: usize,
    pub markers: usize,
    pub scenes: usize,
    pub nodes: usize,
    pub phases: usize,
    pub notebook: usize,
    pub proposals: usize,
}

impl From<byron_formats::ImportReport> for ImportReportWire {
    fn from(r: byron_formats::ImportReport) -> Self {
        Self {
            entities: r.entities,
            aliases: r.aliases,
            facts: r.facts,
            threads: r.threads,
            markers: r.markers,
            scenes: r.scenes,
            nodes: r.nodes,
            phases: r.phases,
            notebook: r.notebook,
            proposals: r.proposals,
        }
    }
}

#[derive(Debug, Clone, serde::Serialize)]
pub struct ImportResult {
    pub report: ImportReportWire,
    pub snapshot: ProjectSnapshot,
}

#[derive(Debug, Clone, serde::Serialize)]
pub struct PublishReport {
    pub path: String,
}

#[derive(Debug, Clone, serde::Serialize)]
pub struct KitDiffWire {
    pub table: String,
    pub id: String,
    /// `+` added, `-` removed, `~` changed — the same symbols `format_diff`.
    pub change: String,
}

#[derive(Debug, Clone, serde::Serialize)]
pub struct CheckpointReport {
    pub id: String,
    pub archive_path: String,
    pub manuscript_path: String,
}

/// Kits scopes accepted by the desktop, mirroring `byron kit export`.
/// Reader/translator require a bound; translator uses the default redaction
/// (decision #59), exactly like the CLI default.
fn parse_kit_scope(scope: &str, upto: Option<&str>) -> Result<byron_studio::Scope, String> {
    match scope {
        "author" => Ok(byron_studio::Scope::Author),
        "reader" => {
            let upto = upto
                .ok_or_else(|| "reader export requires a upto position (b.c.s[.p])".to_string())?;
            let upto = byron_studio::Position::parse(upto).map_err(|e| e.to_string())?;
            Ok(byron_studio::Scope::Reader { upto })
        }
        "translator" => {
            let upto = upto.ok_or_else(|| {
                "translator export requires a upto position (b.c.s[.p])".to_string()
            })?;
            let upto = byron_studio::Position::parse(upto).map_err(|e| e.to_string())?;
            Ok(byron_studio::Scope::Translator {
                upto,
                redact: Default::default(),
            })
        }
        other => Err(format!(
            "unknown kit scope {other:?} (author|reader|translator)"
        )),
    }
}

pub fn export_kit(
    scope: String,
    upto: Option<String>,
    out: String,
    state: &StudioState,
) -> Result<ExportReport, String> {
    let out = string_arg(&out, "out")?;
    let kit_scope = parse_kit_scope(&scope, upto.as_deref())?;
    state.with_project(|project| {
        let out_path = std::path::Path::new(&out);
        byron_formats::export_series(project.store(), &kit_scope, out_path)?;
        Ok(ExportReport {
            path: out.to_string(),
            scope,
        })
    })
}

/// Import an interchange kit folder into the open project. Apply is atomic
/// inside byron-formats (`Store::atomic`); the fresh snapshot reflects the
/// merged rows so the UI can hydrate from the authoritative state.
pub fn import_kit(path: String, state: &StudioState) -> Result<ImportResult, String> {
    let path = string_arg(&path, "path")?;
    state.with_project(|project| {
        let report = byron_formats::import_series(project.store(), std::path::Path::new(&path))?;
        let snapshot = project.snapshot()?;
        Ok(ImportResult {
            report: report.into(),
            snapshot,
        })
    })
}

/// Import a Markdown manuscript folder (front-matter or plain). Apply is
/// atomic inside byron-formats; occupied positions are rejected with the
/// store left verbatim.
pub fn import_manuscript(path: String, state: &StudioState) -> Result<ImportResult, String> {
    let path = string_arg(&path, "path")?;
    state.with_project(|project| {
        let scenes = byron_formats::import_markdown(project.store(), std::path::Path::new(&path))?;
        let snapshot = project.snapshot()?;
        Ok(ImportResult {
            report: ImportReportWire {
                scenes,
                ..Default::default()
            },
            snapshot,
        })
    })
}

/// Publish the Author-scope manuscript losslessly as Markdown. Destinations
/// must be fresh: byron-formats refuses non-empty directories, so an export
/// is never silently overwritten.
pub fn publish_markdown(out: String, state: &StudioState) -> Result<PublishReport, String> {
    let out = string_arg(&out, "out")?;
    state.with_project(|project| {
        let out_path = std::path::Path::new(&out);
        byron_formats::publish_markdown(project.store(), out_path)?;
        Ok(PublishReport {
            path: out.to_string(),
        })
    })
}

/// Publish the Author-scope manuscript as one self-contained HTML file
/// (`manuscript.html`). Same fresh-destination rule as `publish_markdown`.
pub fn publish_html(out: String, state: &StudioState) -> Result<PublishReport, String> {
    let out = string_arg(&out, "out")?;
    state.with_project(|project| {
        let out_path = std::path::Path::new(&out);
        byron_formats::publish_html(project.store(), out_path)?;
        Ok(PublishReport {
            path: out.to_string(),
        })
    })
}

/// Publish the Author-scope manuscript as a real OOXML DOCX
/// (`manuscript.docx`). Same fresh-destination rule as `publish_markdown`.
pub fn publish_docx(out: String, state: &StudioState) -> Result<PublishReport, String> {
    let out = string_arg(&out, "out")?;
    state.with_project(|project| {
        let out_path = std::path::Path::new(&out);
        byron_formats::publish_docx(project.store(), out_path)?;
        Ok(PublishReport {
            path: out.to_string(),
        })
    })
}

/// Structural kit diff by id; a pure file operation like `byron kit diff`.
pub fn diff_kits(a: String, b: String) -> Result<Vec<KitDiffWire>, String> {
    let a = string_arg(&a, "a")?;
    let b = string_arg(&b, "b")?;
    let entries = byron_formats::diff_kits(std::path::Path::new(&a), std::path::Path::new(&b))
        .map_err(|e| e.to_string())?;
    Ok(entries
        .into_iter()
        .map(|e| KitDiffWire {
            table: e.table,
            id: e.id,
            change: e.change.to_string(),
        })
        .collect())
}

/// A unique, collision-free suffix for the derived-directory swap below.
fn swap_suffix() -> String {
    use std::time::{SystemTime, UNIX_EPOCH};
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or_default();
    format!("{}-{nanos}", std::process::id())
}

/// Atomically refresh a derived directory (`archive`, `manuscript`) with a
/// freshly produced copy: stage → rename old aside → rename in → remove old.
/// Only the derived directory is touched; project metadata and the database
/// never move. Staging/trash directories left by an interrupted run are
/// cleaned first so they can never enter a checkpoint tree, and a failed
/// swap restores the previous directory before surfacing the error.
fn refresh_derived_dir(
    project: &std::path::Path,
    name: &str,
    produce: impl FnOnce(&std::path::Path) -> anyhow::Result<()>,
) -> anyhow::Result<std::path::PathBuf> {
    for entry in fs::read_dir(project)? {
        let entry = entry?;
        let file_name = entry.file_name();
        let lossy = file_name.to_string_lossy().into_owned();
        let stale = lossy.starts_with(&format!(".{name}.staging-"))
            || lossy.starts_with(&format!(".{name}.trash-"));
        if stale {
            let path = entry.path();
            if path.is_dir() {
                fs::remove_dir_all(&path)?;
            } else {
                fs::remove_file(&path)?;
            }
        }
    }
    let staging = project.join(format!(".{name}.staging-{}", swap_suffix()));
    if let Err(error) = produce(&staging) {
        let _ = fs::remove_dir_all(&staging);
        return Err(error);
    }
    let target = project.join(name);
    let trash = project.join(format!(".{name}.trash-{}", swap_suffix()));
    if target.exists() {
        fs::rename(&target, &trash)?;
    }
    match fs::rename(&staging, &target) {
        Ok(()) => {
            if trash.exists() {
                fs::remove_dir_all(&trash)?;
            }
        }
        Err(error) => {
            // Restore the previous directory; the author loses nothing.
            if trash.exists() {
                let _ = fs::rename(&trash, &target);
            }
            let _ = fs::remove_dir_all(&staging);
            return Err(error.into());
        }
    }
    Ok(target)
}

/// Record a local checkpoint of the project's human-readable state: a fresh
/// Author archive (including the intentional private notebook/review lanes)
/// and the current Markdown manuscript, then one embedded-git commit via
/// byron-git. Databases and credentials are excluded from history by
/// byron-git's name rules; nothing is pushed, reset or restored.
pub fn checkpoint_project(
    message: String,
    state: &StudioState,
) -> Result<CheckpointReport, String> {
    let message = string_arg(&message, "message")?;
    state.with_project(|project| checkpoint_of(project, &message))
}

/// Refresh the human-readable exports and record them as a checkpoint.
pub(crate) fn checkpoint_of(
    project: &StudioProject,
    message: &str,
) -> anyhow::Result<CheckpointReport> {
    let archive = refresh_derived_dir(project.path(), "archive", |out| {
        byron_formats::export_series(project.store(), &byron_studio::Scope::Author, out)
    })?;
    let manuscript = refresh_derived_dir(project.path(), "manuscript", |out| {
        byron_formats::publish_markdown(project.store(), out)
    })?;
    let id = byron_git::checkpoint(project.path(), message)?;
    Ok(CheckpointReport {
        id,
        archive_path: archive.to_string_lossy().into(),
        manuscript_path: manuscript.to_string_lossy().into(),
    })
}

pub(crate) fn checkpoint_log_of(
    project: &StudioProject,
    limit: usize,
) -> anyhow::Result<Vec<byron_git::Checkpoint>> {
    byron_git::log(project.path(), limit)
}

/// Up to `limit` checkpoints, newest first.
pub fn checkpoint_log(
    limit: Option<u32>,
    state: &StudioState,
) -> Result<Vec<byron_git::Checkpoint>, String> {
    state.with_project(|project| byron_git::log(project.path(), limit.unwrap_or(50) as usize))
}

/// The pending human-readable changes as a unified patch, if a repository
/// exists. The derived human-readable exports are refreshed from the
/// CURRENT saved store state first (same safe staging swap as
/// `checkpoint_project`, never a commit), so a saved scene or canon edit
/// after the last checkpoint is visible even though SQLite itself is
/// excluded from history. With no repository yet, the byron-git "no
/// repository" error is surfaced without creating derived directories as a
/// side effect of a failing diff. Excluded paths (databases, secrets) never
/// appear.
pub fn checkpoint_diff(state: &StudioState) -> Result<String, String> {
    state.with_project(checkpoint_diff_of)
}

pub(crate) fn checkpoint_diff_of(project: &StudioProject) -> anyhow::Result<String> {
    // byron-git roots the repository exactly at the project path
    // (`path/.git`); matching that contract keeps a diff-without-
    // checkpoint from leaving anything behind.
    anyhow::ensure!(
        project.path().join(".git").exists(),
        "no repository at {}; run init or checkpoint first",
        project.path().display()
    );
    refresh_derived_dir(project.path(), "archive", |out| {
        byron_formats::export_series(project.store(), &byron_studio::Scope::Author, out)
    })?;
    refresh_derived_dir(project.path(), "manuscript", |out| {
        byron_formats::publish_markdown(project.store(), out)
    })?;
    byron_git::diff(project.path())
}

#[cfg(test)]
mod tests {
    use super::StudioState;
    use byron_studio::{ProjectSnapshot, StudioProject};

    /// Unique scratch project directory for one test run.
    fn scratch_dir(name: &str) -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "byron-close-series-{name}-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .expect("clock")
                .as_nanos()
        ));
        std::fs::create_dir_all(&dir).expect("scratch dir");
        dir
    }

    #[test]
    fn close_clears_state_and_get_snapshot_rejects_until_reopened() {
        let state = StudioState::new();
        let dir = scratch_dir("clears");
        let project_path = dir.join("close-test.byron");
        let project =
            StudioProject::create(&project_path, "Close Test", "original").expect("create");
        *state.0.lock().expect("fresh state") = Some(project);

        // While open, the snapshot read succeeds (the get_snapshot path).
        let snapshot: ProjectSnapshot = state
            .with_project(|p| p.snapshot())
            .expect("snapshot while open");
        assert_eq!(snapshot.project.title, "Close Test");

        // close_series clears the live state.
        state.close().expect("close");

        // get_snapshot now rejects exactly like the IPC command would.
        let error = state
            .with_project(|p: &StudioProject| -> anyhow::Result<ProjectSnapshot> { p.snapshot() })
            .expect_err("no project open after close");
        assert_eq!(error, "No project open");

        // Closing again is idempotent.
        state.close().expect("close twice");

        // Opening again makes reads work once more.
        let reopened = StudioProject::open(&project_path).expect("reopen");
        *state.0.lock().expect("state") = Some(reopened);
        state
            .with_project(|p| p.snapshot())
            .expect("snapshot after reopen");

        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn close_with_nothing_open_succeeds_without_touching_state() {
        let state = StudioState::new();
        state.close().expect("idempotent close");
        let error = state
            .with_project(|p: &StudioProject| -> anyhow::Result<ProjectSnapshot> { p.snapshot() })
            .expect_err("still no project");
        assert_eq!(error, "No project open");
    }
}
