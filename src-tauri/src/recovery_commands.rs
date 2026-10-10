//! Recovery commands (#94): the durable unsaved-draft journal and safe
//! checkpoint restore into a NEW project copy. Thin IPC layer over
//! `byron_studio::journal`, `byron_studio::restore` and the read-only
//! `byron_git` extraction; no domain logic lives here.

use std::path::{Path, PathBuf};

use byron_studio::journal::{DraftJournal, DraftRecord, DraftSummary};
use byron_studio::{restore_checkpoint_files, ProjectSnapshot, RestoreInput, RestoredFile};
use tauri::State;

use crate::commands::StudioState;

/// Managed draft journal. A failed construction keeps the whole app
/// running with editing unaffected: journal commands surface the explicit
/// error and never fall back to temporary storage.
pub struct DraftJournalState(pub Result<DraftJournal, String>);

impl DraftJournalState {
    /// Production wiring: the OS app-private data dir. Never a temporary
    /// fallback; unavailability surfaces as an explicit error.
    pub fn open_default() -> Self {
        match byron_studio::journal::default_root() {
            Ok(root) => Self(Ok(DraftJournal::open(root))),
            Err(error) => Self(Err(error.to_string())),
        }
    }

    /// Explicit root (tests, portable setups).
    pub fn open(root: PathBuf) -> Self {
        Self(Ok(DraftJournal::open(root)))
    }

    fn journal(&self) -> Result<&DraftJournal, String> {
        self.0.as_ref().map_err(Clone::clone)
    }
}

fn non_empty(value: &str, name: &str) -> Result<String, String> {
    let trimmed = value.trim();
    if trimmed.is_empty() {
        return Err(format!("{name} must not be empty"));
    }
    Ok(trimmed.to_string())
}

fn journal_cmd<T>(
    journal: State<'_, DraftJournalState>,
    op: impl FnOnce(&DraftJournal) -> anyhow::Result<T>,
) -> Result<T, String> {
    op(journal.journal()?).map_err(|error| error.to_string())
}

/// Journals the newest unsaved draft for one project + scene as a
/// compare-and-swap write: `expected_generation` (0 = no entry known) must
/// match the stored generation or the write is refused, so a stale or
/// out-of-order write can never overwrite a newer unsaved draft. Empty,
/// Unicode and whitespace drafts are preserved exactly. Returns the stored
/// record with its new generation (0 when nothing is journaled).
#[tauri::command(rename_all = "snake_case")]
pub fn journal_record(
    project_path: String,
    scene_id: String,
    draft: String,
    base_text: String,
    expected_generation: u64,
    journal: State<'_, DraftJournalState>,
) -> Result<DraftRecord, String> {
    let project_path = non_empty(&project_path, "project_path")?;
    let scene_id = non_empty(&scene_id, "scene_id")?;
    journal_cmd(journal, |journal| {
        journal.record(
            Path::new(&project_path),
            &scene_id,
            &draft,
            &base_text,
            expected_generation,
        )
    })
}

/// The journaled draft for this project + scene, if any.
#[tauri::command(rename_all = "snake_case")]
pub fn journal_read(
    project_path: String,
    scene_id: String,
    journal: State<'_, DraftJournalState>,
) -> Result<Option<DraftRecord>, String> {
    let project_path = non_empty(&project_path, "project_path")?;
    let scene_id = non_empty(&scene_id, "scene_id")?;
    journal_cmd(journal, |journal| {
        journal.read(Path::new(&project_path), &scene_id)
    })
}

/// Pending drafts for one project, isolated from every other project.
#[tauri::command(rename_all = "snake_case")]
pub fn journal_list(
    project_path: String,
    journal: State<'_, DraftJournalState>,
) -> Result<Vec<DraftSummary>, String> {
    let project_path = non_empty(&project_path, "project_path")?;
    journal_cmd(journal, |journal| journal.list(Path::new(&project_path)))
}

/// Clears the entry only when BOTH the exact generation and the exact
/// confirmed saved text match the caller's knowledge; a delayed
/// confirmation against a replaced entry is refused. Returns whether an
/// entry was cleared.
#[tauri::command(rename_all = "snake_case")]
pub fn journal_confirm(
    project_path: String,
    scene_id: String,
    saved_text: String,
    expected_generation: u64,
    journal: State<'_, DraftJournalState>,
) -> Result<bool, String> {
    let project_path = non_empty(&project_path, "project_path")?;
    let scene_id = non_empty(&scene_id, "scene_id")?;
    journal_cmd(journal, |journal| {
        journal.confirm(
            Path::new(&project_path),
            &scene_id,
            &saved_text,
            expected_generation,
        )
    })
}

/// Explicit author discard of exactly this project + scene entry at the
/// exact generation the decision was made against; a delayed discard of a
/// replaced entry is refused and the replacement survives. Returns whether
/// an entry was removed.
#[tauri::command(rename_all = "snake_case")]
pub fn journal_discard(
    project_path: String,
    scene_id: String,
    expected_generation: u64,
    journal: State<'_, DraftJournalState>,
) -> Result<bool, String> {
    let project_path = non_empty(&project_path, "project_path")?;
    let scene_id = non_empty(&scene_id, "scene_id")?;
    journal_cmd(journal, |journal| {
        journal.discard(Path::new(&project_path), &scene_id, expected_generation)
    })
}

/// Restores one checkpoint of the OPEN project into the NEW directory
/// `destination`. The source project, its database, prose and history are
/// never modified; the running project is never reset or checked out.
///
/// The invocation's original canonical project path is re-verified under
/// the SAME StudioState mutex immediately before the context is replaced,
/// so a stale or racing invocation cannot attach the restored copy to a
/// project the author switched to meanwhile. On refusal the current
/// project and its draft stay untouched; a completed new copy is left on
/// disk for explicit opening.
#[tauri::command(rename_all = "snake_case")]
pub fn restore_checkpoint(
    project_path: String,
    commit_id: String,
    destination: String,
    state: State<'_, StudioState>,
) -> Result<ProjectSnapshot, String> {
    let project_path = non_empty(&project_path, "project_path")?;
    let commit_id = non_empty(&commit_id, "commit_id")?;
    let destination = non_empty(&destination, "destination")?;

    // Capture the invocation's original project under the lock.
    let original: PathBuf = {
        let guard = state
            .0
            .lock()
            .map_err(|_| "studio state poisoned".to_string())?;
        let current = guard
            .as_ref()
            .ok_or_else(|| "No project open".to_string())?;
        current.path().to_path_buf()
    };
    let requested = Path::new(&project_path).to_path_buf();
    let requested = requested.canonicalize().unwrap_or(requested);
    if requested != original {
        return Err("The open project changed; review the desk and retry the restore.".to_string());
    }

    // Read-only extraction of the checkpoint trees. Nothing in the source
    // project is staged, checked out or modified.
    let files = byron_git::extract_commit_tree(&original, &commit_id, "")
        .map_err(|error| error.to_string())?;
    let mut manifest_json: Option<Vec<u8>> = None;
    let mut archive: Vec<RestoredFile> = Vec::new();
    let mut manuscript: Vec<RestoredFile> = Vec::new();
    for file in files {
        if file.path == "byron.json" {
            manifest_json = Some(file.bytes);
        } else if let Some(rest) = file.path.strip_prefix("archive/") {
            archive.push(RestoredFile {
                path: rest.to_string(),
                bytes: file.bytes,
            });
        } else if let Some(rest) = file.path.strip_prefix("manuscript/") {
            manuscript.push(RestoredFile {
                path: rest.to_string(),
                bytes: file.bytes,
            });
        }
        // Other committed files stay in the source project only.
    }
    let manifest_json = manifest_json
        .ok_or_else(|| "Checkpoint has no root byron.json project manifest".to_string())?;
    if archive.is_empty() {
        return Err("Checkpoint has no archive/ Author interchange".to_string());
    }

    // Stage, validate, import and atomically expose the new copy.
    let restored = restore_checkpoint_files(
        Path::new(&destination),
        RestoreInput {
            manifest_json,
            archive,
            manuscript,
        },
    )
    .map_err(|error| error.to_string())?;
    let snapshot = restored.snapshot().map_err(|error| error.to_string())?;

    // Re-verify the invocation's original project under the same mutex
    // before replacing the context; a frontend check alone would race.
    let mut guard = state
        .0
        .lock()
        .map_err(|_| "studio state poisoned".to_string())?;
    let current = guard
        .as_ref()
        .ok_or_else(|| "No project open".to_string())?;
    if current.path() != original {
        return Err(
            "The open project changed during the restore; the new copy was left on disk to open \
             explicitly."
                .to_string(),
        );
    }
    *guard = Some(restored);
    Ok(snapshot)
}
