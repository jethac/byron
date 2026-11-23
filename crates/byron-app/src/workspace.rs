//! The workspace model: the open project's snapshot and the Desk's editor
//! state, as plain Rust a shell binds its widgets to.
//!
//! This is the native replacement for the React app's `projectStore` and
//! `editorStore`. The rules are the same ones those stores enforced:
//!
//! * The draft is authoritative until a save succeeds. A failed save keeps
//!   the text, surfaces the error and can be retried.
//! * Nothing that would drop unsaved prose happens silently: opening
//!   another scene, forking, closing the project and closing the window all
//!   ask [`Workspace::is_dirty`] first, and a blocked scene switch waits in
//!   [`Desk::pending_navigation`] for an explicit decision.
//! * Every edit is journaled to the durable draft journal, so unsaved prose
//!   survives a crash. A confirmed save removes only an entry that holds
//!   exactly the saved text; a failed save removes nothing; an explicit
//!   discard removes exactly the entry the author decided about. A journal
//!   failure is surfaced and never blocks editing.
//!
//! What is different from the React stores, and why it is safe: calls into
//! the backend are direct and synchronous here. There is no save "in
//! flight", so there is no coalescing of overlapping saves, no late
//! completion that could land on another scene or project, and no session
//! epoch to tell old completions from new ones. The store's machinery for
//! those races has no counterpart because the races cannot happen. The
//! journal's compare-and-swap is kept: every write reads the entry's
//! current generation first, so a second Byron process on the same project
//! still cannot be overwritten blindly.

use byron_studio::journal::DraftRecord;
use byron_studio::{ProjectSnapshot, SceneView};

use crate::recovery::{self, DraftJournalState};
use crate::session::{self, PositionWire, StudioState};

/// Whether the editor holds prose the backend has not confirmed.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum SaveState {
    /// The draft equals the last confirmed text.
    #[default]
    Clean,
    /// The draft differs from the last confirmed text.
    Dirty,
    /// The last save failed; the draft is kept and the error is shown.
    Error,
}

/// The Desk: one scene open for writing.
#[derive(Debug, Clone, Default)]
pub struct Desk {
    pub active_scene: Option<String>,
    pub active_title: String,
    /// Text the backend last confirmed.
    pub saved_text: String,
    /// Text currently in the editor.
    pub draft: String,
    pub save_state: SaveState,
    pub save_error: Option<String>,
    /// Set when a scene switch was attempted with unsaved changes.
    pub pending_navigation: Option<String>,
    /// A recovered draft offered for the active scene.
    pub recovery: Option<DraftRecord>,
    /// The last journal failure. Editing continues; recovery is unavailable.
    pub journal_error: Option<String>,
    /// The draft changed since it was last journaled.
    journal_due: bool,
}

/// One open project with its Desk.
pub struct Workspace {
    studio: StudioState,
    journal: DraftJournalState,
    snapshot: Option<ProjectSnapshot>,
    desk: Desk,
    checkpoints: Checkpoints,
    kits: Kits,
}

/// How far a Reader or Translator kit goes, as the author says it.
///
/// A kit's bound is a position, and prose is compared by chunk position
/// (`b.c.s.p`). The position `1.1.1` sorts before `1.1.1.1`, so typing the
/// scene's own number as the bound would export none of that scene. These
/// forms say what is meant and resolve to the bound just after the last
/// chunk that could be in it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum KitBound {
    /// Everything up to and including this scene (by scene id).
    ThroughScene(String),
    /// Everything up to and including this chapter of book 1.
    ThroughChapter(u32),
    /// An exact position, `b.c.s[.p]`, taken literally. Advanced.
    Exact(String),
}

/// What a kit export with a given bound would contain, shown before the
/// export runs.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct KitPreview {
    /// The resolved bound as the exporter receives it.
    pub upto: String,
    /// The bound in words, for example `through scene 1.1.1 (Arrival)`.
    pub description: String,
    /// Scenes with at least one chunk inside the bound, and all scenes.
    pub scenes: usize,
    pub total_scenes: usize,
    /// Prose chunks inside the bound, and all chunks.
    pub chunks: usize,
    pub total_chunks: usize,
    /// Position and title of the last scene with prose inside the bound.
    pub last_scene: Option<String>,
}

/// The Kits panel: what the last export, publish, import and diff did.
/// Cleared when the project changes.
#[derive(Debug, Clone, Default)]
pub struct Kits {
    pub exported: Option<session::ExportReport>,
    pub published: Option<String>,
    pub imported: Option<session::ImportReportWire>,
    /// By-id differences between two kit folders; `Some(vec![])` when they
    /// are identical. `None` until a diff is run.
    pub diff: Option<Vec<session::KitDiffWire>>,
    pub error: Option<String>,
}

/// The Checkpoints panel: the project's history and what the last action
/// did. It belongs to the open project and is cleared whenever the project
/// changes, so one project's report, diff or error is never shown on
/// another.
#[derive(Debug, Clone, Default)]
pub struct Checkpoints {
    /// Newest first. Empty before the first checkpoint.
    pub history: Vec<byron_git::Checkpoint>,
    /// False until the project has its first checkpoint. That is an
    /// ordinary empty state, not an error.
    pub has_history: bool,
    /// The checkpoint recorded most recently in this session.
    pub last: Option<session::CheckpointReport>,
    /// Saved changes since the last checkpoint, as a patch; `Some("")` when
    /// there are none. `None` until asked for.
    pub pending: Option<String>,
    pub error: Option<String>,
}

impl Workspace {
    pub fn new(journal: DraftJournalState) -> Self {
        Self {
            studio: StudioState::new(),
            journal,
            snapshot: None,
            desk: Desk::default(),
            checkpoints: Checkpoints::default(),
            kits: Kits::default(),
        }
    }

    pub fn studio(&self) -> &StudioState {
        &self.studio
    }

    pub fn journal(&self) -> &DraftJournalState {
        &self.journal
    }

    /// The authoritative snapshot of the open project, if one is open.
    pub fn snapshot(&self) -> Option<&ProjectSnapshot> {
        self.snapshot.as_ref()
    }

    pub fn desk(&self) -> &Desk {
        &self.desk
    }

    /// Canonical path of the open project.
    pub fn project_path(&self) -> Option<&str> {
        self.snapshot.as_ref().map(|s| s.project.path.as_str())
    }

    /// Scenes in reading order.
    pub fn scenes(&self) -> Vec<&SceneView> {
        let mut scenes: Vec<&SceneView> = self
            .snapshot
            .as_ref()
            .map(|s| s.scenes.iter().collect())
            .unwrap_or_default();
        scenes.sort_by_key(|s| s.position);
        scenes
    }

    /// True while the editor holds prose the backend has not confirmed: an
    /// unsaved draft or a failed save. Every transition that could drop
    /// prose consults this.
    pub fn is_dirty(&self) -> bool {
        self.desk.save_state != SaveState::Clean
    }

    // ------------------------------------------------------------ project

    fn refuse_if_dirty(&self, action: &str) -> Result<(), String> {
        if self.is_dirty() {
            return Err(format!(
                "Save or discard the unsaved scene before you {action}"
            ));
        }
        Ok(())
    }

    fn adopt_project(&mut self, snapshot: ProjectSnapshot) {
        self.snapshot = Some(snapshot);
        self.desk = Desk::default();
        self.checkpoints = Checkpoints::default();
        self.kits = Kits::default();
        self.refresh_checkpoints();
    }

    /// Create a project and open it. Refused while the Desk is dirty.
    pub fn create_project(&mut self, path: &str, title: &str, kind: &str) -> Result<(), String> {
        self.refuse_if_dirty("create another project")?;
        let snapshot =
            session::create_series(path.into(), title.into(), kind.into(), &self.studio)?;
        self.adopt_project(snapshot);
        Ok(())
    }

    /// Open a project. Refused while the Desk is dirty.
    pub fn open_project(&mut self, path: &str) -> Result<(), String> {
        self.refuse_if_dirty("open another project")?;
        let snapshot = session::open_series(path.into(), &self.studio)?;
        self.adopt_project(snapshot);
        Ok(())
    }

    /// Fork the open project into `path` and switch to the fork. Refused
    /// while the Desk is dirty: the fork copies saved state, so unsaved
    /// prose would be left behind without the author deciding that.
    pub fn fork_project(&mut self, path: &str, title: &str) -> Result<(), String> {
        self.refuse_if_dirty("fork the project")?;
        let snapshot = session::fork_series(path.into(), title.into(), &self.studio)?;
        self.adopt_project(snapshot);
        Ok(())
    }

    /// Close the project. Refused while the Desk is dirty. Journal entries
    /// are durable and are not touched: a later open offers them again.
    pub fn close_project(&mut self) -> Result<(), String> {
        self.refuse_if_dirty("close the project")?;
        session::close_series(&self.studio)?;
        self.snapshot = None;
        self.desk = Desk::default();
        self.checkpoints = Checkpoints::default();
        self.kits = Kits::default();
        Ok(())
    }

    /// Install a snapshot a backend call returned. Every mutation returns
    /// the whole snapshot; panels read from here.
    pub fn hydrate(&mut self, snapshot: ProjectSnapshot) {
        self.snapshot = Some(snapshot);
    }

    /// Create a scene. `chapter` and `scene` are 1-based; zero is refused,
    /// because position zero is reserved for chapter starts.
    pub fn create_scene(&mut self, title: &str, chapter: u32, scene: u16) -> Result<(), String> {
        if chapter == 0 || scene == 0 {
            return Err("Chapter and scene numbers start at 1".to_string());
        }
        let position = PositionWire {
            book: 1,
            chapter,
            scene,
            para: None,
        };
        let snapshot = session::create_scene(title.into(), position, &self.studio)?;
        self.hydrate(snapshot);
        Ok(())
    }

    // --------------------------------------------------------------- desk

    fn scene(&self, id: &str) -> Option<&SceneView> {
        self.snapshot.as_ref()?.scenes.iter().find(|s| s.id == id)
    }

    fn load_scene(&mut self, scene: SceneView) {
        self.desk = Desk {
            active_scene: Some(scene.id.clone()),
            active_title: scene.title,
            saved_text: scene.text.clone(),
            draft: scene.text,
            ..Desk::default()
        };
        self.offer_recovery();
    }

    /// Read the journal entry for the active scene and offer it when it
    /// holds text that differs from the saved scene.
    fn offer_recovery(&mut self) {
        let (Some(path), Some(scene)) = (
            self.project_path().map(str::to_string),
            self.desk.active_scene.clone(),
        ) else {
            return;
        };
        match recovery::journal_read(path, scene, &self.journal) {
            Ok(record) => {
                self.desk.recovery = record.filter(|r| r.draft != self.desk.saved_text);
                self.desk.journal_error = None;
            }
            Err(error) => {
                self.desk.recovery = None;
                self.desk.journal_error = Some(error);
            }
        }
    }

    /// Open a scene on the Desk. Refuses to clobber unsaved work: the
    /// request is parked in `pending_navigation` and `false` is returned.
    pub fn open_scene(&mut self, id: &str) -> bool {
        if self.is_dirty() {
            self.desk.pending_navigation = Some(id.to_string());
            return false;
        }
        let Some(scene) = self.scene(id).cloned() else {
            return false;
        };
        self.load_scene(scene);
        true
    }

    /// The editor's text changed.
    pub fn edit(&mut self, text: &str) {
        if self.desk.active_scene.is_none() || text == self.desk.draft {
            return;
        }
        self.desk.draft = text.to_string();
        // Dirty even when the text is typed back to the saved text: the
        // author leaves that state by saving or by an explicit discard.
        self.desk.save_state = SaveState::Dirty;
        self.desk.journal_due = true;
    }

    /// Explicit save. On success the snapshot is replaced by the backend's
    /// and the editor adopts the saved text; on failure the draft is kept,
    /// the error is surfaced and the draft is journaled at once.
    pub fn save(&mut self) -> bool {
        let Some(scene_id) = self.desk.active_scene.clone() else {
            return false;
        };
        if self.snapshot.is_none() {
            return false;
        }
        match session::save_scene(scene_id.clone(), self.desk.draft.clone(), &self.studio) {
            Ok(snapshot) => {
                let saved = snapshot
                    .scenes
                    .iter()
                    .find(|s| s.id == scene_id)
                    .map(|s| s.text.clone())
                    .unwrap_or_else(|| self.desk.draft.clone());
                self.snapshot = Some(snapshot);
                self.desk.saved_text = saved;
                self.desk.save_error = None;
                self.desk.save_state = if self.desk.draft == self.desk.saved_text {
                    SaveState::Clean
                } else {
                    SaveState::Dirty
                };
                self.desk.journal_due = false;
                if self.desk.save_state == SaveState::Clean {
                    self.journal_cleanup();
                } else {
                    self.journal_write();
                }
                true
            }
            Err(error) => {
                self.desk.save_state = SaveState::Error;
                self.desk.save_error = Some(error);
                // A failed save on an unchanged editor has nothing to
                // protect, and must not write a draft-equals-base entry
                // over an undecided recovery offer.
                if self.desk.draft != self.desk.saved_text {
                    self.journal_write();
                }
                false
            }
        }
    }

    /// May the Desk move to `id` now? When prose is unconfirmed the request
    /// is parked and `false` is returned.
    pub fn try_navigate(&mut self, id: &str) -> bool {
        if self.is_dirty() {
            self.desk.pending_navigation = Some(id.to_string());
            return false;
        }
        true
    }

    /// The author chose to discard and switch. Abandons only the origin
    /// scene's unsaved draft, then loads the target's saved text and title
    /// from the snapshot. A target that is no longer in the snapshot
    /// refuses safely: nothing is discarded and `false` is returned.
    pub fn confirm_navigation(&mut self) -> bool {
        let Some(target_id) = self.desk.pending_navigation.take() else {
            return true;
        };
        let Some(target) = self.scene(&target_id).cloned() else {
            return false;
        };
        self.journal_discard_active();
        self.load_scene(target);
        true
    }

    pub fn cancel_navigation(&mut self) {
        self.desk.pending_navigation = None;
    }

    /// Dismiss a save error; the draft stays dirty.
    pub fn clear_error(&mut self) {
        if self.desk.save_state == SaveState::Error {
            self.desk.save_error = None;
            self.desk.save_state = if self.desk.draft == self.desk.saved_text {
                SaveState::Clean
            } else {
                SaveState::Dirty
            };
        }
    }

    /// The author chose to abandon the active scene's unsaved draft and go
    /// back to the saved text (for example "discard and continue" before a
    /// fork). Removes the scene's journal entry.
    pub fn discard_draft(&mut self) {
        if self.desk.active_scene.is_none() {
            return;
        }
        self.journal_discard_active();
        self.desk.draft = self.desk.saved_text.clone();
        self.desk.save_state = SaveState::Clean;
        self.desk.save_error = None;
        self.desk.recovery = None;
        self.desk.journal_due = false;
    }

    // ------------------------------------------------------------ journal

    fn journal_scope(&self) -> Option<(String, String)> {
        Some((
            self.project_path()?.to_string(),
            self.desk.active_scene.clone()?,
        ))
    }

    /// Journal the draft if it changed since the last write. The shell
    /// calls this from a short timer after typing stops, and before the
    /// window closes.
    pub fn flush_journal(&mut self) {
        if !self.desk.journal_due {
            return;
        }
        self.desk.journal_due = false;
        // An editor back at its confirmed base has no unsaved text. Writing
        // a draft-equals-base entry could replace an undecided recovery
        // offer without the author deciding anything.
        if self.desk.draft == self.desk.saved_text {
            return;
        }
        self.journal_write();
    }

    /// True when a journal write is waiting for [`Self::flush_journal`].
    pub fn journal_due(&self) -> bool {
        self.desk.journal_due
    }

    fn journal_write(&mut self) {
        let Some((path, scene)) = self.journal_scope() else {
            return;
        };
        let result = recovery::journal_read(path.clone(), scene.clone(), &self.journal).and_then(
            |current| {
                recovery::journal_record(
                    path,
                    scene,
                    self.desk.draft.clone(),
                    self.desk.saved_text.clone(),
                    current.map(|r| r.generation).unwrap_or(0),
                    &self.journal,
                )
            },
        );
        self.desk.journal_error = result.err();
    }

    /// After a clean save: drop the entry only when it holds exactly the
    /// saved text, through its own generation.
    fn journal_cleanup(&mut self) {
        let Some((path, scene)) = self.journal_scope() else {
            return;
        };
        let saved = self.desk.saved_text.clone();
        let result = recovery::journal_read(path.clone(), scene.clone(), &self.journal).and_then(
            |current| match current {
                Some(record) if record.draft == saved => {
                    recovery::journal_discard(path, scene, record.generation, &self.journal)
                        .map(|_| ())
                }
                _ => Ok(()),
            },
        );
        self.desk.journal_error = result.err();
        if self.desk.journal_error.is_none() {
            // A clean save also settles any offer for this scene whose text
            // is now the saved text.
            if self
                .desk
                .recovery
                .as_ref()
                .is_some_and(|r| r.draft == saved)
            {
                self.desk.recovery = None;
            }
        }
    }

    fn journal_discard_active(&mut self) {
        let Some((path, scene)) = self.journal_scope() else {
            return;
        };
        let result = recovery::journal_read(path.clone(), scene.clone(), &self.journal).and_then(
            |current| match current {
                Some(record) => {
                    recovery::journal_discard(path, scene, record.generation, &self.journal)
                        .map(|_| ())
                }
                None => Ok(()),
            },
        );
        self.desk.journal_error = result.err();
    }

    /// Apply the offered recovered draft. The editor stays dirty until the
    /// author saves; the journal keeps the entry.
    pub fn restore_recovery(&mut self) {
        let Some(record) = self.desk.recovery.take() else {
            return;
        };
        // A record for another scene is never restorable into this editor.
        if self.desk.active_scene.as_deref() != Some(record.scene_id.as_str()) {
            self.desk.recovery = Some(record);
            return;
        }
        self.desk.draft = record.draft;
        self.desk.save_state = SaveState::Dirty;
        self.desk.save_error = None;
        self.desk.journal_due = false;
    }

    /// Explicitly discard the offered recovered draft: removes exactly that
    /// entry. If the entry was replaced meanwhile, the newer one is offered.
    pub fn discard_recovery(&mut self) {
        let (Some(record), Some((path, scene))) =
            (self.desk.recovery.clone(), self.journal_scope())
        else {
            return;
        };
        match recovery::journal_discard(
            path.clone(),
            scene.clone(),
            record.generation,
            &self.journal,
        ) {
            Ok(true) => {
                self.desk.recovery = None;
                self.desk.journal_error = None;
            }
            Ok(false) => self.offer_recovery(),
            Err(error) => self.desk.journal_error = Some(error),
        }
    }

    // -------------------------------------------------------- checkpoints

    pub fn checkpoints(&self) -> &Checkpoints {
        &self.checkpoints
    }

    fn has_repository(&self) -> bool {
        self.project_path()
            .is_some_and(|path| std::path::Path::new(path).join(".git").exists())
    }

    /// Reload the history. A project with no checkpoint yet has no
    /// repository; that shows as an empty history, not as an error.
    pub fn refresh_checkpoints(&mut self) {
        if self.snapshot.is_none() {
            self.checkpoints = Checkpoints::default();
            return;
        }
        if !self.has_repository() {
            self.checkpoints.history.clear();
            self.checkpoints.has_history = false;
            self.checkpoints.error = None;
            return;
        }
        match session::checkpoint_log(None, &self.studio) {
            Ok(history) => {
                self.checkpoints.has_history = !history.is_empty();
                self.checkpoints.history = history;
                self.checkpoints.error = None;
            }
            Err(error) => self.checkpoints.error = Some(error),
        }
    }

    /// Operations that read or write project files (checkpoints, kits,
    /// publishing, imports) work from saved state. Unsaved prose is saved
    /// first, with one save. If that save fails the operation does not run,
    /// the draft is kept, and the save error is the reason given.
    fn ensure_saved(&mut self) -> Result<(), String> {
        if self.is_dirty() && !self.save() {
            return Err(self
                .desk
                .save_error
                .clone()
                .unwrap_or_else(|| "Save failed; retry the operation.".to_string()));
        }
        Ok(())
    }

    /// Record the saved state of the project as a checkpoint. Unsaved prose
    /// is saved first, so the checkpoint holds what the author sees.
    pub fn checkpoint(&mut self, message: &str) -> Result<(), String> {
        if message.trim().is_empty() {
            return Err("Write a message for the checkpoint".to_string());
        }
        self.ensure_saved()?;
        match session::checkpoint_project(message.to_string(), &self.studio) {
            Ok(report) => {
                self.checkpoints.last = Some(report);
                self.checkpoints.pending = None;
                self.refresh_checkpoints();
                Ok(())
            }
            Err(error) => {
                self.checkpoints.error = Some(error.clone());
                Err(error)
            }
        }
    }

    /// Compute the saved changes since the last checkpoint. Before the
    /// first checkpoint there is nothing to compare with; that is an empty
    /// result, not an error.
    pub fn load_pending_changes(&mut self) {
        if self.snapshot.is_none() {
            return;
        }
        if let Err(error) = self.ensure_saved() {
            self.checkpoints.error = Some(error);
            return;
        }
        if !self.has_repository() {
            self.checkpoints.pending = Some(String::new());
            self.checkpoints.error = None;
            return;
        }
        match session::checkpoint_diff(&self.studio) {
            Ok(patch) => {
                self.checkpoints.pending = Some(patch);
                self.checkpoints.error = None;
            }
            Err(error) => self.checkpoints.error = Some(error),
        }
    }

    /// Restore a checkpoint into `destination` as a new project and switch
    /// to that copy. The open project is never modified. Refused without a
    /// destination. Unsaved prose is saved first, and if that fails nothing
    /// is restored. On failure the current project stays open and the error
    /// is recorded.
    pub fn restore_checkpoint(&mut self, commit_id: &str, destination: &str) -> Result<(), String> {
        if destination.trim().is_empty() {
            return Err("Choose an empty folder to restore the checkpoint into".to_string());
        }
        self.ensure_saved()?;
        let Some(path) = self.project_path().map(str::to_string) else {
            return Err("No project open".to_string());
        };
        match recovery::restore_checkpoint(
            path,
            commit_id.to_string(),
            destination.trim().to_string(),
            &self.studio,
        ) {
            Ok(snapshot) => {
                // The restored copy is the open project now, with its own
                // history.
                self.adopt_project(snapshot);
                Ok(())
            }
            Err(error) => {
                self.checkpoints.error = Some(error.clone());
                Err(error)
            }
        }
    }

    // --------------------------------------------------------------- kits

    pub fn kits(&self) -> &Kits {
        &self.kits
    }

    fn kit_result<T>(&mut self, result: Result<T, String>) -> Result<T, String> {
        self.kits.error = result.as_ref().err().cloned();
        result
    }

    /// Export a kit. `scope` is `author`, `reader` or `translator`; the
    /// last two need `upto` (`b.c.s[.p]`), and the author archive sends no
    /// bound. Unsaved prose is saved first.
    ///
    /// The bound is compared with chunk positions, which carry a paragraph
    /// number, and `1.1.1` sorts before `1.1.1.1`. So a bound of `1.1.1`
    /// includes none of that scene's prose; "through scene 1.1.1" is a bound
    /// in the next scene, or a high paragraph such as `1.1.1.9999`.
    pub fn export_kit(&mut self, scope: &str, upto: &str, out: &str) -> Result<(), String> {
        let saved = self.ensure_saved();
        self.kit_result(saved)?;
        let upto = (scope != "author" && !upto.trim().is_empty()).then(|| upto.trim().to_string());
        let result = session::export_kit(scope.to_string(), upto, out.to_string(), &self.studio);
        self.kits.exported = Some(self.kit_result(result)?);
        Ok(())
    }

    /// Publish the manuscript into `out`, a fresh folder. `format` is
    /// `markdown` (one file per scene), `html` (`manuscript.html`) or `docx`
    /// (`manuscript.docx`). Unsaved prose is saved first.
    pub fn publish(&mut self, format: &str, out: &str) -> Result<(), String> {
        let saved = self.ensure_saved();
        self.kit_result(saved)?;
        let result = match format {
            "markdown" => session::publish_markdown(out.to_string(), &self.studio),
            "html" => session::publish_html(out.to_string(), &self.studio),
            "docx" => session::publish_docx(out.to_string(), &self.studio),
            other => Err(format!(
                "unknown publish format {other:?} (markdown|html|docx)"
            )),
        };
        self.kits.published = Some(self.kit_result(result)?.path);
        Ok(())
    }

    /// Import a `.byron` folder or (with `manuscript`) a Markdown
    /// manuscript folder into the open project. Unsaved prose is saved
    /// first; if that fails nothing is imported. Afterwards the clean
    /// editor reloads the active scene, so a later save cannot write
    /// pre-import text back over imported text.
    pub fn import(&mut self, path: &str, manuscript: bool) -> Result<(), String> {
        let saved = self.ensure_saved();
        self.kit_result(saved)?;
        let result = if manuscript {
            session::import_manuscript(path.to_string(), &self.studio)
        } else {
            session::import_kit(path.to_string(), &self.studio)
        };
        let imported = self.kit_result(result)?;
        self.kits.imported = Some(imported.report);
        self.snapshot = Some(imported.snapshot);
        self.resync_clean_editor();
        Ok(())
    }

    /// Reload the active scene's text from the snapshot when the editor is
    /// clean. A dirty editor is never touched.
    fn resync_clean_editor(&mut self) {
        if self.is_dirty() {
            return;
        }
        let Some(id) = self.desk.active_scene.clone() else {
            return;
        };
        match self.scene(&id).cloned() {
            Some(scene) => {
                self.desk.active_title = scene.title;
                self.desk.saved_text = scene.text.clone();
                self.desk.draft = scene.text;
            }
            None => self.desk = Desk::default(),
        }
    }

    /// Compare two kit folders by id.
    pub fn diff_kits(&mut self, a: &str, b: &str) -> Result<(), String> {
        let result = session::diff_kits(a.to_string(), b.to_string());
        self.kits.diff = Some(self.kit_result(result)?);
        Ok(())
    }

    /// Resolve a bound to the position the exporter compares against, and
    /// describe it.
    fn resolve_bound(&self, bound: &KitBound) -> Result<(byron_studio::Position, String), String> {
        use byron_studio::Position;
        match bound {
            KitBound::ThroughScene(id) => {
                let scene = self
                    .scene(id)
                    .ok_or_else(|| "Choose the last scene the kit should include".to_string())?;
                let p = scene.position;
                Ok((
                    Position::para_pos(p.book, p.chapter, p.scene, u32::MAX),
                    format!("through scene {p} ({})", scene.title),
                ))
            }
            KitBound::ThroughChapter(chapter) => {
                if *chapter == 0 {
                    return Err("Chapter numbers start at 1".to_string());
                }
                Ok((
                    Position::end_of_chapter(1, *chapter),
                    format!("through chapter {chapter}"),
                ))
            }
            KitBound::Exact(text) => {
                let text = text.trim();
                if text.is_empty() {
                    return Err("Type a position (b.c.s.p)".to_string());
                }
                let position = Position::parse(text).map_err(|e| e.to_string())?;
                Ok((position, format!("up to exactly {position}")))
            }
        }
    }

    /// What a Reader or Translator kit with this bound would contain. It
    /// counts with the same chunker the store uses, over the text an export
    /// would see: the saved scenes, with the active scene's unsaved draft in
    /// place of its saved text, because an export saves first.
    pub fn preview_kit(&self, bound: &KitBound) -> Result<KitPreview, String> {
        use byron_studio::Position;
        let (upto, description) = self.resolve_bound(bound)?;
        let mut preview = KitPreview {
            upto: upto.to_string(),
            description,
            scenes: 0,
            total_scenes: 0,
            chunks: 0,
            total_chunks: 0,
            last_scene: None,
        };
        for scene in self.scenes() {
            let text = if self.desk.active_scene.as_deref() == Some(scene.id.as_str()) {
                self.desk.draft.as_str()
            } else {
                scene.text.as_str()
            };
            let total = byron_core::chunker::split_text(text).len();
            let p = scene.position;
            let inside = (1..=total as u32)
                .filter(|para| Position::para_pos(p.book, p.chapter, p.scene, *para).within(&upto))
                .count();
            preview.total_scenes += 1;
            preview.total_chunks += total;
            preview.chunks += inside;
            if inside > 0 {
                preview.scenes += 1;
                preview.last_scene = Some(format!("{p} {}", scene.title));
            }
        }
        Ok(preview)
    }

    /// Export a Reader or Translator kit up to a bound given as the author
    /// means it. See [`KitBound`].
    pub fn export_kit_through(
        &mut self,
        scope: &str,
        bound: &KitBound,
        out: &str,
    ) -> Result<(), String> {
        let resolved = self.resolve_bound(bound).map(|(upto, _)| upto.to_string());
        let upto = self.kit_result(resolved)?;
        self.export_kit(scope, &upto, out)
    }
}
