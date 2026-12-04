//! The Desk state machine, against the real backend (a project on disk and
//! a real draft journal in a temporary directory).
//!
//! These are the behaviours of the former React app's `editorStore` and Desk panel
//! tests, ported. Each test names the frontend test it carries over. Tests
//! about a save "in flight" have no port: calls are synchronous here, so
//! the interleavings they exercised cannot occur (see the module docs of
//! `byron_app::workspace`).

use byron_app::recovery::{self, DraftJournalState};
use byron_app::session;
use byron_app::workspace::{CloseChoice, CloseTarget, FactInput, KitBound, SaveState, Workspace};

struct Fixture {
    _dir: tempfile::TempDir,
    ws: Workspace,
    s1: String,
    s2: String,
}

/// A project with two saved scenes: S1 at 1.1.1 and S2 at 1.1.2.
fn fixture() -> Fixture {
    let dir = tempfile::tempdir().unwrap();
    let journal = DraftJournalState::open(dir.path().join("journal"));
    let mut ws = Workspace::new(journal);
    ws.create_project(
        dir.path().join("series.byron").to_str().unwrap(),
        "Series",
        "original",
    )
    .unwrap();
    ws.create_scene("Two", 1, 2).unwrap();
    ws.create_scene("One", 1, 1).unwrap();
    let ids: Vec<String> = ws.scenes().iter().map(|s| s.id.clone()).collect();
    let (s1, s2) = (ids[0].clone(), ids[1].clone());
    assert!(ws.open_scene(&s1));
    ws.edit("Saved one.");
    assert!(ws.save());
    assert!(ws.open_scene(&s2));
    ws.edit("  Saved two — 東京 🌊\n\n  second paragraph  ");
    assert!(ws.save());
    assert!(ws.open_scene(&s1));
    Fixture {
        _dir: dir,
        ws,
        s1,
        s2,
    }
}

fn journal_entry(ws: &Workspace, scene: &str) -> Option<String> {
    recovery::journal_read(
        ws.project_path().unwrap().to_string(),
        scene.to_string(),
        ws.journal(),
    )
    .unwrap()
    .map(|r| r.draft)
}

/// Make the next save fail: the backend has no open project any more.
fn break_backend(ws: &Workspace) {
    session::close_series(ws.studio()).unwrap();
}

fn mend_backend(ws: &Workspace) {
    session::open_series(ws.project_path().unwrap().to_string(), ws.studio()).unwrap();
}

// ---- editorStore.test.ts ---------------------------------------------------

/// "lists scenes in reading order and opens one on click" (DeskPanel) and
/// "starts clean after openScene".
#[test]
fn scenes_are_in_reading_order_and_a_scene_opens_clean() {
    let f = fixture();
    let titles: Vec<&str> = f.ws.scenes().iter().map(|s| s.title.as_str()).collect();
    assert_eq!(titles, ["One", "Two"]);
    let desk = f.ws.desk();
    assert_eq!(desk.active_scene.as_deref(), Some(f.s1.as_str()));
    assert_eq!(desk.active_title, "One");
    assert_eq!(desk.draft, "Saved one.");
    assert_eq!(desk.saved_text, "Saved one.");
    assert_eq!(desk.save_state, SaveState::Clean);
    assert!(!f.ws.is_dirty());
}

/// "editing marks the draft dirty".
#[test]
fn editing_marks_the_draft_dirty() {
    let mut f = fixture();
    f.ws.edit("Saved one. More.");
    assert_eq!(f.ws.desk().draft, "Saved one. More.");
    assert_eq!(f.ws.desk().save_state, SaveState::Dirty);
    assert_eq!(f.ws.desk().saved_text, "Saved one.");
}

/// "a failed save keeps the text and surfaces an error" and "a failed save
/// also blocks navigation".
#[test]
fn a_failed_save_keeps_the_text_surfaces_the_error_and_blocks_navigation() {
    let mut f = fixture();
    f.ws.edit("Unsaved prose.");
    break_backend(&f.ws);
    assert!(!f.ws.save());
    let desk = f.ws.desk();
    assert_eq!(desk.draft, "Unsaved prose.");
    assert_eq!(desk.save_state, SaveState::Error);
    assert_eq!(desk.save_error.as_deref(), Some("No project is open."));
    assert!(f.ws.is_dirty());

    let s2 = f.s2.clone();
    assert!(!f.ws.try_navigate(&s2));
    assert_eq!(f.ws.desk().pending_navigation.as_deref(), Some(s2.as_str()));
    assert_eq!(f.ws.desk().draft, "Unsaved prose.");
}

/// "a failed save can be retried and then succeeds" and "a successful save
/// clears the dirty state".
#[test]
fn a_failed_save_can_be_retried_and_then_succeeds() {
    let mut f = fixture();
    f.ws.edit("Second try.");
    break_backend(&f.ws);
    assert!(!f.ws.save());
    mend_backend(&f.ws);
    assert!(f.ws.save());
    let desk = f.ws.desk();
    assert_eq!(desk.save_state, SaveState::Clean);
    assert_eq!(desk.save_error, None);
    assert_eq!(desk.saved_text, "Second try.");
}

/// "installs the returned snapshot into the project store".
#[test]
fn a_save_installs_the_backend_snapshot() {
    let mut f = fixture();
    f.ws.edit("Snapshot text.");
    assert!(f.ws.save());
    let scene =
        f.ws.snapshot()
            .unwrap()
            .scenes
            .iter()
            .find(|s| s.id == f.s1)
            .unwrap();
    assert_eq!(scene.text, "Snapshot text.");
    // And it is really on disk: a fresh open reads the same text.
    let reopened =
        session::open_series(f.ws.project_path().unwrap().to_string(), f.ws.studio()).unwrap();
    assert_eq!(
        reopened.scenes.iter().find(|s| s.id == f.s1).unwrap().text,
        "Snapshot text."
    );
}

/// "blocks navigation while dirty and records the intent", "allows
/// navigation when clean" and "openScene refuses to clobber unsaved work".
#[test]
fn navigation_is_blocked_while_dirty_and_allowed_when_clean() {
    let mut f = fixture();
    let s2 = f.s2.clone();
    assert!(f.ws.try_navigate(&s2));
    assert_eq!(f.ws.desk().pending_navigation, None);

    f.ws.edit("Dirty.");
    assert!(!f.ws.try_navigate(&s2));
    assert_eq!(f.ws.desk().pending_navigation.as_deref(), Some(s2.as_str()));

    f.ws.cancel_navigation();
    assert!(!f.ws.open_scene(&s2));
    assert_eq!(f.ws.desk().active_scene.as_deref(), Some(f.s1.as_str()));
    assert_eq!(f.ws.desk().draft, "Dirty.");
    assert_eq!(f.ws.desk().pending_navigation.as_deref(), Some(s2.as_str()));
}

/// "cancelNavigation keeps the current scene and draft" and "switching
/// scenes with unsaved work asks for confirmation and can keep the draft".
#[test]
fn cancelling_a_blocked_navigation_keeps_the_scene_and_the_draft() {
    let mut f = fixture();
    let s2 = f.s2.clone();
    f.ws.edit("Keep me.");
    assert!(!f.ws.open_scene(&s2));
    f.ws.cancel_navigation();
    let desk = f.ws.desk();
    assert_eq!(desk.pending_navigation, None);
    assert_eq!(desk.active_scene.as_deref(), Some(f.s1.as_str()));
    assert_eq!(desk.draft, "Keep me.");
    assert_eq!(desk.save_state, SaveState::Dirty);
}

/// "confirmNavigation switches to the target scene and loads its saved text
/// as the base", "confirming the navigation discards and switches",
/// DeskPanel.discardSwitch "after Discard-and-switch the target editor
/// shows the exact saved text and title", and editorStore.recovery
/// "confirming an explicit navigation discard removes exactly that scene
/// entry".
#[test]
fn confirming_a_blocked_navigation_loads_the_targets_exact_saved_text() {
    let mut f = fixture();
    let s2 = f.s2.clone();
    f.ws.edit("Abandoned.");
    f.ws.flush_journal();
    assert_eq!(journal_entry(&f.ws, &f.s1).as_deref(), Some("Abandoned."));

    assert!(!f.ws.open_scene(&s2));
    assert!(f.ws.confirm_navigation());
    let desk = f.ws.desk();
    assert_eq!(desk.active_scene.as_deref(), Some(s2.as_str()));
    assert_eq!(desk.active_title, "Two");
    assert_eq!(desk.draft, "  Saved two — 東京 🌊\n\n  second paragraph  ");
    assert_eq!(desk.saved_text, desk.draft);
    assert_eq!(desk.save_state, SaveState::Clean);
    assert_eq!(desk.pending_navigation, None);
    // The abandoned draft is gone from the journal: the author decided.
    assert_eq!(journal_entry(&f.ws, &f.s1), None);
    // The origin scene's saved prose is untouched.
    let s1 =
        f.ws.snapshot()
            .unwrap()
            .scenes
            .iter()
            .find(|s| s.id == f.s1)
            .unwrap();
    assert_eq!(s1.text, "Saved one.");
}

/// DeskPanel.discardSwitch "typing after the discard switch saves the full
/// target prose on the correct base".
#[test]
fn typing_after_a_discard_switch_saves_onto_the_targets_own_text() {
    let mut f = fixture();
    let s2 = f.s2.clone();
    f.ws.edit("Abandoned.");
    assert!(!f.ws.open_scene(&s2));
    assert!(f.ws.confirm_navigation());
    let typed = format!("{}!", f.ws.desk().draft);
    f.ws.edit(&typed);
    assert!(f.ws.save());
    let scenes = &f.ws.snapshot().unwrap().scenes;
    assert_eq!(
        scenes.iter().find(|s| s.id == s2).unwrap().text,
        "  Saved two — 東京 🌊\n\n  second paragraph  !"
    );
    assert_eq!(
        scenes.iter().find(|s| s.id == f.s1).unwrap().text,
        "Saved one."
    );
}

/// "confirmNavigation without the target in the snapshot refuses and keeps
/// the origin draft" and DeskPanel.discardSwitch "a target scene missing
/// from the snapshot refuses the switch and keeps the origin draft".
#[test]
fn a_missing_navigation_target_refuses_and_keeps_the_origin_draft() {
    let mut f = fixture();
    f.ws.edit("Still here.");
    f.ws.flush_journal();
    assert!(!f.ws.try_navigate("no-such-scene"));
    assert!(!f.ws.confirm_navigation());
    let desk = f.ws.desk();
    assert_eq!(desk.active_scene.as_deref(), Some(f.s1.as_str()));
    assert_eq!(desk.draft, "Still here.");
    assert_eq!(desk.save_state, SaveState::Dirty);
    assert_eq!(desk.pending_navigation, None);
    // Nothing was discarded.
    assert_eq!(journal_entry(&f.ws, &f.s1).as_deref(), Some("Still here."));
}

/// App.test "asks before forking while the editor holds unsaved prose" and
/// "asks before closing the project while the editor is dirty", as rules of
/// the model; editorStore.recovery "markSaved (explicit adopt) discards via
/// a synced generation" for the discard-and-continue path.
#[test]
fn project_transitions_are_refused_while_the_desk_is_dirty() {
    let mut f = fixture();
    let path = f.ws.project_path().unwrap().to_string();
    f.ws.edit("Unsaved.");
    f.ws.flush_journal();
    assert!(f.ws.close_project().unwrap_err().contains("unsaved scene"));
    assert!(f
        .ws
        .open_project(&path)
        .unwrap_err()
        .contains("unsaved scene"));
    let fork = f._dir.path().join("fork.byron");
    assert!(f
        .ws
        .fork_project(fork.to_str().unwrap(), "Fork")
        .unwrap_err()
        .contains("unsaved scene"));
    assert!(!fork.exists());
    assert_eq!(f.ws.desk().draft, "Unsaved.");

    // "Discard and continue": an explicit decision, then the fork goes on.
    f.ws.discard_draft();
    assert_eq!(journal_entry(&f.ws, &f.s1), None);
    assert_eq!(f.ws.desk().draft, "Saved one.");
    assert!(!f.ws.is_dirty());
    f.ws.fork_project(fork.to_str().unwrap(), "Fork").unwrap();
    assert_ne!(f.ws.project_path().unwrap(), path);
    assert_eq!(f.ws.desk().active_scene, None);
}

// ---- DeskPanel.test.tsx: scene creation ------------------------------------

/// "refuses non-positive positions for writing scenes" and "creates a scene
/// at explicitly typed positive numbers".
#[test]
fn scene_positions_start_at_one() {
    let mut f = fixture();
    assert_eq!(
        f.ws.create_scene("Zero", 0, 1).unwrap_err(),
        "Book, chapter and scene numbers start at 1"
    );
    assert_eq!(
        f.ws.create_scene("Zero", 1, 0).unwrap_err(),
        "Book, chapter and scene numbers start at 1"
    );
    assert_eq!(f.ws.scenes().len(), 2);
    f.ws.create_scene("Later", 3, 2).unwrap();
    let last = *f.ws.scenes().last().unwrap();
    assert_eq!(
        (last.title.as_str(), last.position.to_string()),
        ("Later", "1.3.2".to_string())
    );
}

// ---- editorStore.recovery.test.ts / DeskPanel.recovery.test.tsx -------------

/// editorStore.recovery "journals the newest draft after the debounce window
/// with a CAS generation" and "coalesces continued typing into one journaled
/// newest draft"; editorStore.saveOrigin "typing and reverting to the saved
/// base within one debounce journals nothing and keeps the crash entry".
#[test]
fn the_newest_draft_is_journaled_and_a_draft_equal_to_its_base_is_not() {
    let mut f = fixture();
    assert!(!f.ws.journal_due());
    f.ws.edit("a");
    f.ws.edit("ab — 東京");
    assert!(f.ws.journal_due());
    f.ws.flush_journal();
    assert!(!f.ws.journal_due());
    assert_eq!(journal_entry(&f.ws, &f.s1).as_deref(), Some("ab — 東京"));

    // Typed back to the saved text: no clear-capable write is made, the
    // earlier entry stays until a save or an explicit discard.
    f.ws.edit("Saved one.");
    f.ws.flush_journal();
    assert_eq!(journal_entry(&f.ws, &f.s1).as_deref(), Some("ab — 東京"));
}

/// editorStore.recovery "a confirmed clean save clears the journal via its
/// exact generation".
#[test]
fn a_clean_save_removes_the_journal_entry_for_the_saved_text() {
    let mut f = fixture();
    f.ws.edit("To be saved.");
    f.ws.flush_journal();
    assert!(journal_entry(&f.ws, &f.s1).is_some());
    assert!(f.ws.save());
    assert_eq!(journal_entry(&f.ws, &f.s1), None);
    assert_eq!(f.ws.desk().journal_error, None);
}

/// editorStore.recovery "a failed save never clears the journal and
/// re-journals the draft"; editorStore.saveOrigin "a same-origin failed save
/// still surfaces the error and journals the newest draft".
#[test]
fn a_failed_save_journals_the_draft_at_once_and_clears_nothing() {
    let mut f = fixture();
    f.ws.edit("Not journaled yet.");
    break_backend(&f.ws);
    assert!(!f.ws.save());
    // No timer has fired, and the draft is already durable.
    assert_eq!(
        journal_entry(&f.ws, &f.s1).as_deref(),
        Some("Not journaled yet.")
    );
}

/// editorStore.recovery "a failed save on a clean editor never issues a
/// clear-capable journal write (I-J)".
#[test]
fn a_failed_save_on_a_clean_editor_leaves_an_offered_draft_alone() {
    let mut f = fixture();
    f.ws.edit("Crash draft.");
    f.ws.flush_journal();
    // Simulate the crash: a new session on the same project and journal.
    let path = f.ws.project_path().unwrap().to_string();
    let mut ws = Workspace::new(DraftJournalState::open(f._dir.path().join("journal")));
    ws.open_project(&path).unwrap();
    assert!(ws.open_scene(&f.s1));
    assert_eq!(ws.desk().recovery.as_ref().unwrap().draft, "Crash draft.");
    assert_eq!(ws.desk().save_state, SaveState::Clean);

    break_backend(&ws);
    assert!(!ws.save());
    assert_eq!(journal_entry(&ws, &f.s1).as_deref(), Some("Crash draft."));
    assert_eq!(ws.desk().recovery.as_ref().unwrap().draft, "Crash draft.");
}

/// DeskPanel.recovery "offers explicit restore and discard for a recovered
/// draft on the active scene"; editorStore.recovery "restoreRecovery applies
/// the recovered draft as dirty and clears the banner" and "openScene clears
/// a previous scene recovery banner".
#[test]
fn a_recovered_draft_is_offered_and_restoring_it_stays_dirty_until_saved() {
    let mut f = fixture();
    f.ws.edit("  Recovered — 東京\n");
    f.ws.flush_journal();
    let path = f.ws.project_path().unwrap().to_string();
    let mut ws = Workspace::new(DraftJournalState::open(f._dir.path().join("journal")));
    ws.open_project(&path).unwrap();

    // Not offered on another scene.
    assert!(ws.open_scene(&f.s2));
    assert!(ws.desk().recovery.is_none());

    assert!(ws.open_scene(&f.s1));
    let offer = ws.desk().recovery.clone().expect("offer");
    assert_eq!(offer.draft, "  Recovered — 東京\n");
    assert_eq!(offer.base_text, "Saved one.");
    assert_eq!(ws.desk().draft, "Saved one.", "nothing is applied silently");

    ws.restore_recovery();
    assert_eq!(ws.desk().draft, "  Recovered — 東京\n");
    assert_eq!(ws.desk().save_state, SaveState::Dirty);
    assert!(ws.desk().recovery.is_none());
    // Still durable until saved.
    assert_eq!(
        journal_entry(&ws, &f.s1).as_deref(),
        Some("  Recovered — 東京\n")
    );
    assert!(ws.save());
    assert_eq!(journal_entry(&ws, &f.s1), None);
}

/// DeskPanel.recovery "discarding from the banner removes exactly that
/// entry".
#[test]
fn discarding_an_offered_draft_removes_exactly_that_entry() {
    let mut f = fixture();
    let s2 = f.s2.clone();
    f.ws.edit("Draft one.");
    f.ws.flush_journal();
    assert!(!f.ws.open_scene(&s2));
    f.ws.cancel_navigation();
    // A second scene's entry, written directly.
    recovery::journal_record(
        f.ws.project_path().unwrap().to_string(),
        s2.clone(),
        "Draft two.".into(),
        "base".into(),
        0,
        f.ws.journal(),
    )
    .unwrap();

    let path = f.ws.project_path().unwrap().to_string();
    let mut ws = Workspace::new(DraftJournalState::open(f._dir.path().join("journal")));
    ws.open_project(&path).unwrap();
    assert!(ws.open_scene(&f.s1));
    assert!(ws.desk().recovery.is_some());
    ws.discard_recovery();
    assert!(ws.desk().recovery.is_none());
    assert_eq!(ws.desk().draft, "Saved one.");
    assert_eq!(journal_entry(&ws, &f.s1), None);
    assert_eq!(journal_entry(&ws, &s2).as_deref(), Some("Draft two."));
}

/// DeskPanel.recovery "shows a persistent warning when the journal is
/// unavailable and keeps editing"; editorStore.recovery "journal failures
/// surface an explicit error and never block editing".
#[test]
fn an_unavailable_journal_is_reported_and_never_blocks_editing_or_saving() {
    let dir = tempfile::tempdir().unwrap();
    // A journal root that cannot be a directory: a regular file.
    let blocked = dir.path().join("journal");
    std::fs::write(&blocked, b"not a directory").unwrap();
    let mut ws = Workspace::new(DraftJournalState::open(blocked));
    ws.create_project(
        dir.path().join("series.byron").to_str().unwrap(),
        "Series",
        "original",
    )
    .unwrap();
    ws.create_scene("One", 1, 1).unwrap();
    let id = ws.scenes()[0].id.clone();
    assert!(ws.open_scene(&id));
    ws.edit("Typed with no journal.");
    ws.flush_journal();
    assert!(ws.desk().journal_error.is_some());
    assert_eq!(ws.desk().draft, "Typed with no journal.");
    assert!(ws.save());
    assert_eq!(ws.desk().save_state, SaveState::Clean);
    assert_eq!(ws.desk().saved_text, "Typed with no journal.");
}

/// editorStore.recovery "cleanup never touches an entry whose content is not
/// the saved text" and "a successful clean save retains a differing crash
/// entry and its token (I-J cleanup variant)".
#[test]
fn a_clean_save_keeps_a_journal_entry_that_holds_other_text() {
    let mut f = fixture();
    f.ws.edit("Crash draft.");
    f.ws.flush_journal();
    let path = f.ws.project_path().unwrap().to_string();
    let mut ws = Workspace::new(DraftJournalState::open(f._dir.path().join("journal")));
    ws.open_project(&path).unwrap();
    assert!(ws.open_scene(&f.s1));
    assert!(ws.desk().recovery.is_some());

    // Ctrl+S on the untouched scene: a clean save of the saved text.
    assert!(ws.save());
    assert_eq!(ws.desk().save_state, SaveState::Clean);
    assert_eq!(journal_entry(&ws, &f.s1).as_deref(), Some("Crash draft."));
    assert_eq!(ws.desk().recovery.as_ref().unwrap().draft, "Crash draft.");
}

/// editorStore.saveOrigin "a save with no open project refuses without
/// flagging".
#[test]
fn a_save_with_no_open_project_refuses_without_flagging() {
    let dir = tempfile::tempdir().unwrap();
    let mut ws = Workspace::new(DraftJournalState::open(dir.path().join("journal")));
    assert!(!ws.save());
    assert_eq!(ws.desk().save_state, SaveState::Clean);
    assert_eq!(ws.desk().save_error, None);
    ws.edit("typed into nothing");
    assert_eq!(ws.desk().draft, "");
    assert!(!ws.is_dirty());
}

// ---- CheckpointHistory.identity.test.tsx / CheckpointHistory.restore.test.tsx

/// CheckpointHistory.identity "presents no-checkpoint-yet (no git
/// repository) as an ordinary empty state"; CheckpointHistory.restore
/// "pending changes on a project without a first checkpoint is an ordinary
/// empty state (M-C)".
#[test]
fn a_project_with_no_checkpoint_yet_is_an_empty_state_not_an_error() {
    let mut f = fixture();
    let cp = f.ws.checkpoints();
    assert!(cp.history.is_empty() && !cp.has_history);
    assert_eq!(cp.error, None);
    f.ws.load_pending_changes();
    assert_eq!(f.ws.checkpoints().pending.as_deref(), Some(""));
    assert_eq!(f.ws.checkpoints().error, None);
    // Asking for a diff created nothing in the project folder.
    let root = std::path::Path::new(f.ws.project_path().unwrap()).to_path_buf();
    assert!(!root.join(".git").exists() && !root.join("archive").exists());
}

/// KitsPanel "records a checkpoint and refreshes the history", "refuses an
/// empty checkpoint message without invoking", "shows pending
/// human-readable changes and the clean state" and "saves unsaved prose
/// before showing pending changes".
#[test]
fn checkpoints_record_saved_state_and_list_newest_first() {
    let mut f = fixture();
    f.ws.checkpoint("first").unwrap();
    assert!(f.ws.checkpoints().has_history);
    assert_eq!(f.ws.checkpoints().history.len(), 1);
    let first = f.ws.checkpoints().last.clone().unwrap();
    assert_eq!(f.ws.checkpoints().history[0].id, first.id);
    f.ws.load_pending_changes();
    assert_eq!(f.ws.checkpoints().pending.as_deref(), Some(""));

    // Unsaved prose is saved before the pending changes are computed.
    f.ws.edit("Saved one, revised.");
    f.ws.load_pending_changes();
    assert_eq!(f.ws.desk().save_state, SaveState::Clean);
    let patch = f.ws.checkpoints().pending.clone().unwrap();
    assert!(patch.contains("+Saved one, revised."), "{patch}");
    assert!(patch.contains("-Saved one."), "{patch}");

    f.ws.checkpoint("second").unwrap();
    let messages: Vec<&str> =
        f.ws.checkpoints()
            .history
            .iter()
            .map(|c| c.message.as_str())
            .collect();
    assert_eq!(messages, ["second", "first"]);
    assert_eq!(
        f.ws.checkpoints().pending,
        None,
        "a new checkpoint clears the shown diff"
    );
    assert_eq!(
        f.ws.checkpoint("  ").unwrap_err(),
        "Write a message for the checkpoint"
    );
    assert_eq!(f.ws.checkpoints().history.len(), 2);
}

/// CheckpointHistory.restore "restores a selected checkpoint into an empty
/// destination and adopts the copy"; CheckpointHistory.identity "reloads the
/// restored copy own history after a successful restore" and "clears the
/// recorded report, diff and error state when the project changes".
#[test]
fn restoring_a_checkpoint_adopts_the_copy_and_leaves_the_original_alone() {
    let mut f = fixture();
    let original = f.ws.project_path().unwrap().to_string();
    f.ws.checkpoint("before the rewrite").unwrap();
    let old = f.ws.checkpoints().history[0].id.clone();
    f.ws.edit("Rewritten.");
    assert!(f.ws.save());
    f.ws.checkpoint("after the rewrite").unwrap();
    f.ws.load_pending_changes();

    let dest = f._dir.path().join("restored.byron");
    f.ws.restore_checkpoint(&old, dest.to_str().unwrap())
        .unwrap();

    assert_ne!(f.ws.project_path().unwrap(), original);
    let texts: Vec<&str> = f.ws.scenes().iter().map(|s| s.text.as_str()).collect();
    assert_eq!(
        texts[0], "Saved one.",
        "the copy holds the checkpointed text"
    );
    assert_eq!(f.ws.desk().active_scene, None);
    // The copy starts with its own state: nothing carried over.
    let cp = f.ws.checkpoints();
    assert!(cp.last.is_none() && cp.pending.is_none() && cp.error.is_none());

    // The original still has the rewrite and both checkpoints.
    f.ws.open_project(&original).unwrap();
    assert_eq!(f.ws.scenes()[0].text, "Rewritten.");
    assert_eq!(f.ws.checkpoints().history.len(), 2);
}

/// CheckpointHistory.restore "refuses to run without a destination and
/// keeps the dialog open", "a failed restore keeps the current project and
/// shows the error" and "an unsaved desk draft blocks the restore with the
/// confirmed-save guard".
#[test]
fn a_restore_that_cannot_run_keeps_the_current_project() {
    let mut f = fixture();
    let original = f.ws.project_path().unwrap().to_string();
    f.ws.checkpoint("only").unwrap();
    let id = f.ws.checkpoints().history[0].id.clone();

    assert_eq!(
        f.ws.restore_checkpoint(&id, "  ").unwrap_err(),
        "Choose an empty folder to restore the checkpoint into"
    );

    // A destination that is not empty is refused by the backend.
    let occupied = f._dir.path().join("occupied");
    std::fs::create_dir_all(&occupied).unwrap();
    std::fs::write(occupied.join("keep.txt"), b"mine").unwrap();
    let error =
        f.ws.restore_checkpoint(&id, occupied.to_str().unwrap())
            .unwrap_err();
    assert_eq!(f.ws.checkpoints().error.as_deref(), Some(error.as_str()));
    assert_eq!(f.ws.project_path().unwrap(), original);
    assert_eq!(std::fs::read(occupied.join("keep.txt")).unwrap(), b"mine");

    // An unsaved draft that cannot be saved blocks the restore.
    f.ws.edit("Unsaved.");
    let dest = f._dir.path().join("dest.byron");
    break_backend(&f.ws);
    let refused =
        f.ws.restore_checkpoint(&id, dest.to_str().unwrap())
            .unwrap_err();
    assert_eq!(refused, "No project is open.");
    assert!(!dest.exists());
    assert_eq!(f.ws.desk().draft, "Unsaved.");
    assert_eq!(f.ws.desk().save_state, SaveState::Error);
    assert_eq!(f.ws.project_path().unwrap(), original);
}

/// KitsPanel "aborts the pending-changes view when the save fails, draft
/// intact" and "surfaces checkpoint failures verbatim".
#[test]
fn a_failed_save_aborts_checkpoint_operations_and_keeps_the_draft() {
    let mut f = fixture();
    f.ws.checkpoint("first").unwrap();
    f.ws.edit("Cannot be saved.");
    break_backend(&f.ws);
    f.ws.load_pending_changes();
    assert_eq!(f.ws.checkpoints().pending, None);
    assert_eq!(
        f.ws.checkpoints().error.as_deref(),
        Some("No project is open.")
    );
    assert!(f
        .ws
        .checkpoint("second")
        .unwrap_err()
        .contains("No project is open."));
    assert_eq!(f.ws.desk().draft, "Cannot be saved.");
    mend_backend(&f.ws);
    f.ws.checkpoint("second").unwrap();
    assert_eq!(f.ws.checkpoints().history.len(), 2);
    assert_eq!(f.ws.desk().save_state, SaveState::Clean);
}

// ---- KitsPanel.test.tsx ----------------------------------------------------

/// KitsPanel "exports a kit with the chosen scope, bound and destination",
/// "sends no bound for the author archive" and "shows backend export
/// failures verbatim".
#[test]
fn kits_export_by_scope_and_report_failures_verbatim() {
    let mut f = fixture();
    let dir = f._dir.path().to_path_buf();
    let reader = dir.join("reader-kit");
    f.ws.export_kit("reader", "1.1.1.99", reader.to_str().unwrap())
        .unwrap();
    assert_eq!(
        f.ws.kits().exported.as_ref().unwrap().path,
        reader.to_str().unwrap()
    );
    assert!(reader.join("kit.json").is_file());
    assert!(reader
        .join("prose/book-01/ch-000001/scene-0001.md")
        .is_file());
    assert!(
        !reader
            .join("prose/book-01/ch-000001/scene-0002.md")
            .exists(),
        "the second scene is past the bound"
    );

    // The author archive takes no bound, even if one is still typed in.
    let archive = dir.join("archive-out");
    f.ws.export_kit("author", "1.1.1.99", archive.to_str().unwrap())
        .unwrap();
    assert!(!archive.join("kit.json").exists());
    assert!(archive
        .join("prose/book-01/ch-000001/scene-0002.md")
        .is_file());

    let error =
        f.ws.export_kit("reader", "", dir.join("x").to_str().unwrap())
            .unwrap_err();
    assert!(error.starts_with("A reader kit needs a bound."), "{error}");
    assert_eq!(f.ws.kits().error.as_deref(), Some(error.as_str()));
}

/// KitsPanel "publishes markdown by default through publish_markdown",
/// "publishes HTML through the native publish_html command", "publishes
/// DOCX through the native publish_docx command" and "surfaces HTML
/// destination refusals verbatim".
#[test]
fn publishing_writes_markdown_html_and_docx() {
    let mut f = fixture();
    let dir = f._dir.path().to_path_buf();
    // Unsaved prose is saved first, so it is in what gets published.
    f.ws.edit("Published one.");
    let md = dir.join("md-out");
    f.ws.publish("markdown", md.to_str().unwrap()).unwrap();
    assert_eq!(f.ws.desk().save_state, SaveState::Clean);
    let html = dir.join("html-out");
    f.ws.publish("html", html.to_str().unwrap()).unwrap();
    let docx = dir.join("docx-out");
    f.ws.publish("docx", docx.to_str().unwrap()).unwrap();
    assert_eq!(
        f.ws.kits().published.as_deref(),
        Some(docx.to_str().unwrap())
    );
    assert!(std::fs::read_to_string(html.join("manuscript.html"))
        .unwrap()
        .contains("Published one."));
    assert_eq!(
        &std::fs::read(docx.join("manuscript.docx")).unwrap()[..2],
        b"PK"
    );
    assert!(md.is_dir());

    // Publishing the same manuscript to the same place again changes
    // nothing; a destination that holds something else is refused, shown
    // as given.
    f.ws.publish("html", html.to_str().unwrap()).unwrap();
    let error = f.ws.publish("html", md.to_str().unwrap()).unwrap_err();
    assert!(error.contains("already holds something else"), "{error}");
    assert_eq!(f.ws.kits().error.as_deref(), Some(error.as_str()));
    assert!(f
        .ws
        .publish("pdf", dir.join("pdf-out").to_str().unwrap())
        .is_err());
}

/// KitsPanel "shows by-id diff entries with change symbols" and "reports
/// identical kits".
#[test]
fn kit_diff_lists_changes_by_id() {
    let mut f = fixture();
    let dir = f._dir.path().to_path_buf();
    let (a, b) = (dir.join("kit-a"), dir.join("kit-b"));
    f.ws.export_kit("translator", "1.9.1", a.to_str().unwrap())
        .unwrap();
    f.ws.diff_kits(a.to_str().unwrap(), a.to_str().unwrap())
        .unwrap();
    assert_eq!(f.ws.kits().diff.as_ref().unwrap().len(), 0);

    f.ws.edit("Saved one, changed.");
    f.ws.export_kit("translator", "1.9.1", b.to_str().unwrap())
        .unwrap();
    f.ws.diff_kits(a.to_str().unwrap(), b.to_str().unwrap())
        .unwrap();
    let diff: Vec<String> =
        f.ws.kits()
            .diff
            .as_ref()
            .unwrap()
            .iter()
            .map(|e| format!("{} {} {}", e.change, e.table, e.id))
            .collect();
    assert_eq!(diff, ["~ prose prose/book-01/ch-000001/scene-0001.md"]);
}

/// KitsPanel "saves unsaved prose before importing, then imports", "aborts
/// the import when the save fails and keeps the draft", "re-syncs the clean
/// editor after an import changed the active scene", "never reverts edited
/// imported text with a later save" and "surfaces import failures verbatim
/// without changing the snapshot".
#[test]
fn importing_saves_first_and_resyncs_the_clean_editor() {
    let mut f = fixture();
    let dir = f._dir.path().to_path_buf();
    // An archive of the project as it is, then change the scene in the
    // archive so importing it changes the active scene.
    let archive = dir.join("archive-in");
    f.ws.export_kit("author", "", archive.to_str().unwrap())
        .unwrap();
    let scene_file = archive.join("prose/book-01/ch-000001/scene-0001.md");
    let edited = std::fs::read_to_string(&scene_file)
        .unwrap()
        .replace("Saved one.", "Imported one.");
    std::fs::write(&scene_file, edited).unwrap();

    // A failed save aborts the import and keeps the draft.
    f.ws.edit("Draft before import.");
    break_backend(&f.ws);
    assert!(f
        .ws
        .import(archive.to_str().unwrap(), false)
        .unwrap_err()
        .contains("No project is open."));
    assert_eq!(f.ws.desk().draft, "Draft before import.");
    assert!(f.ws.kits().imported.is_none());
    mend_backend(&f.ws);

    // A bad path fails verbatim and changes nothing.
    f.ws.discard_draft();
    let before = f.ws.scenes()[0].text.clone();
    let error =
        f.ws.import(dir.join("no-such-folder").to_str().unwrap(), false)
            .unwrap_err();
    assert_eq!(f.ws.kits().error.as_deref(), Some(error.as_str()));
    assert_eq!(f.ws.scenes()[0].text, before);

    // The import lands, and the clean editor shows the imported text.
    f.ws.import(archive.to_str().unwrap(), false).unwrap();
    assert!(f.ws.kits().imported.is_some());
    assert_eq!(f.ws.desk().draft, "Imported one.");
    assert_eq!(f.ws.desk().saved_text, "Imported one.");
    assert_eq!(f.ws.desk().save_state, SaveState::Clean);

    // Typing on top of it and saving keeps the imported text as the base.
    f.ws.edit("Imported one. And more.");
    assert!(f.ws.save());
    assert_eq!(f.ws.scenes()[0].text, "Imported one. And more.");
}

// ---- kit bounds as the author means them -----------------------------------

/// Every file of a folder, as one string, for "is this text anywhere in the
/// kit" checks.
fn folder_text(dir: &std::path::Path) -> String {
    let mut out = String::new();
    for entry in std::fs::read_dir(dir).unwrap() {
        let path = entry.unwrap().path();
        if path.is_dir() {
            out.push_str(&folder_text(&path));
        } else {
            out.push_str(&String::from_utf8_lossy(&std::fs::read(&path).unwrap()));
        }
    }
    out
}

/// The trap this replaces: the scene's own number, typed as an exact bound,
/// exports none of that scene, because `1.1.1` sorts before `1.1.1.1`.
/// "Through scene 1.1.1" includes all of 1.1.1 and none of 1.1.2, and the
/// preview says so before anything is written.
#[test]
fn a_kit_through_a_scene_includes_all_of_it_and_nothing_after() {
    let mut f = fixture();
    let dir = f._dir.path().to_path_buf();
    // Scene 1 gets a second chunk, so "all of it" means more than one.
    let long = format!("{}\n\nSecond chunk of one.", "x".repeat(1700));
    f.ws.edit(&long);
    assert!(f.ws.save());

    let exact = f.ws.preview_kit(&KitBound::Exact("1.1.1".into())).unwrap();
    assert_eq!(
        (exact.chunks, exact.scenes),
        (0, 0),
        "the trap, made visible"
    );

    let through = KitBound::ThroughScene(f.s1.clone());
    let preview = f.ws.preview_kit(&through).unwrap();
    assert_eq!(preview.upto, "1.1.1.4294967295");
    assert_eq!(preview.description, "through scene 1.1.1 (One)");
    assert_eq!((preview.scenes, preview.total_scenes), (1, 2));
    assert_eq!((preview.chunks, preview.total_chunks), (2, 3));
    assert_eq!(preview.last_scene.as_deref(), Some("1.1.1 One"));

    let out = dir.join("through-scene");
    f.ws.export_kit_through("translator", &through, out.to_str().unwrap())
        .unwrap();
    let kit = byron_formats::read_kit(&out).unwrap();
    let positions: Vec<String> = kit.chunks().map(|c| c.position.to_string()).collect();
    assert_eq!(
        positions,
        ["1.1.1.1", "1.1.1.2"],
        "all of 1.1.1, in the kit as previewed"
    );
    assert_eq!(kit.scenes.len(), 1);
    assert!(kit.chunks().any(|c| c.text == "Second chunk of one."));

    // Nothing of scene 1.1.2 is anywhere in the folder: not its prose, not
    // its file, not its id.
    let text = folder_text(&out);
    assert!(!text.contains("Saved two"), "prose past the bound leaked");
    assert!(
        !text.contains(&f.s2),
        "the id of a scene past the bound leaked"
    );
    assert!(!out.join("prose/book-01/ch-000001/scene-0002.md").exists());

    // The Reader scope takes the same bound.
    let reader = dir.join("through-scene-reader");
    f.ws.export_kit_through("reader", &through, reader.to_str().unwrap())
        .unwrap();
    assert!(!folder_text(&reader).contains("Saved two"));
}

/// "Through chapter N" includes every scene of the chapter and none of the
/// next. The preview counts the unsaved draft, because the export saves it.
#[test]
fn a_kit_through_a_chapter_stops_at_the_chapter_end() {
    let mut f = fixture();
    let dir = f._dir.path().to_path_buf();
    f.ws.create_scene("Three", 2, 1).unwrap();
    let s3 = f.ws.scenes()[2].id.clone();
    assert!(f.ws.open_scene(&s3));
    f.ws.edit("Chapter two, not for the translator yet.");

    let bound = KitBound::ThroughChapter(1);
    let preview = f.ws.preview_kit(&bound).unwrap();
    assert_eq!(preview.description, "through chapter 1");
    assert_eq!((preview.scenes, preview.total_scenes), (2, 3));
    assert_eq!(
        (preview.chunks, preview.total_chunks),
        (2, 3),
        "the draft counts as a chunk outside the bound"
    );
    assert_eq!(preview.last_scene.as_deref(), Some("1.1.2 Two"));

    let out = dir.join("through-chapter");
    f.ws.export_kit_through("translator", &bound, out.to_str().unwrap())
        .unwrap();
    assert_eq!(
        f.ws.desk().save_state,
        SaveState::Clean,
        "the export saved the draft first"
    );
    let kit = byron_formats::read_kit(&out).unwrap();
    let scenes: Vec<String> = kit.scenes.iter().map(|s| s.position.to_string()).collect();
    assert_eq!(scenes, ["1.1.1", "1.1.2"]);
    assert_eq!(kit.chunks().count(), preview.chunks);
    let text = folder_text(&out);
    assert!(
        !text.contains("Chapter two"),
        "prose of the next chapter leaked"
    );
    assert!(!text.contains(&s3));

    assert_eq!(
        f.ws.preview_kit(&KitBound::ThroughChapter(0)).unwrap_err(),
        "Chapter numbers start at 1"
    );
    assert_eq!(
        f.ws.preview_kit(&KitBound::ThroughScene("gone".into()))
            .unwrap_err(),
        "Choose the last scene the kit should include"
    );
    assert!(f
        .ws
        .preview_kit(&KitBound::Exact("not a position".into()))
        .is_err());
}

// ---- CanonPanel.test.tsx, DivergenceReview.test.tsx, divergenceStore.test.ts -

/// A reference-canon project with one character, a ship, and two cited
/// facts (one with an entity object).
fn reference_project() -> (tempfile::TempDir, Workspace, String, String, String) {
    use byron_studio::EntityKind;
    let dir = tempfile::tempdir().unwrap();
    let mut ws = Workspace::new(DraftJournalState::open(dir.path().join("journal")));
    ws.create_project(
        dir.path().join("canon.byron").to_str().unwrap(),
        "The Source",
        "reference",
    )
    .unwrap();
    let mira = ws
        .save_entity(None, EntityKind::Character, "Mira", "")
        .unwrap();
    let ship = ws
        .save_entity(None, EntityKind::Object, "Halcyon", "")
        .unwrap();
    let rank = ws
        .save_fact(&FactInput {
            subject: mira.clone(),
            predicate: "rank".into(),
            object: "cadet".into(),
            true_from: "1.1.1".into(),
            revealed_at: "1.1.1".into(),
            note: "Book 1, ch. 1, p. 12: \"Cadet Mira reporting.\"".into(),
            imported_from: Some("Book 1".into()),
            ..FactInput::default()
        })
        .unwrap();
    ws.save_fact(&FactInput {
        subject: mira.clone(),
        predicate: "serves_on".into(),
        object: ship,
        object_is_entity: true,
        true_from: "1.1.1".into(),
        revealed_at: "1.1.1".into(),
        note: "Book 1, ch. 1, p. 3".into(),
        ..FactInput::default()
    })
    .unwrap();
    (
        dir,
        ws,
        mira,
        rank,
        "Book 1, ch. 1, p. 12: \"Cadet Mira reporting.\"".to_string(),
    )
}

/// CanonPanel "adding an entity calls upsert_entity with a generated ULID",
/// "adding a fact calls upsert_fact with position windows and note",
/// "records a fact whose object is another entity", "records imported
/// provenance with a manual source citation", "defaults to authored
/// provenance", "accepts duplicate canonical names as valid author data"
/// and "reports a failed upsert without dropping the form input".
#[test]
fn canon_records_entities_and_cited_facts() {
    use byron_studio::{EntityKind, FactObject, Provenance};
    let (_dir, mut ws, mira, rank, citation) = reference_project();
    let snapshot = ws.snapshot().unwrap();
    assert_eq!(snapshot.entities.len(), 2);
    assert_eq!(mira.len(), 26, "a generated ULID");
    let fact = snapshot
        .facts
        .iter()
        .find(|f| f.id.as_str() == rank)
        .unwrap();
    assert_eq!(fact.note, citation, "the citation is kept exactly");
    assert_eq!(fact.true_from.to_string(), "1.1.1");
    assert!(matches!(&fact.provenance, Provenance::Imported { source } if source == "Book 1"));
    let serves = snapshot
        .facts
        .iter()
        .find(|f| f.predicate == "serves_on")
        .unwrap();
    assert!(matches!(&serves.object, FactObject::Entity(_)));
    assert!(matches!(serves.provenance, Provenance::Author));

    // A name that is taken is not silently reused or silently doubled:
    // the author is asked, and a namesake is a deliberate second step.
    let taken = ws
        .record_entity(None, EntityKind::Character, "Mira", "the other one", false)
        .unwrap_err();
    assert_eq!(
        taken.message,
        "An entity named Mira (character) already exists."
    );
    assert!(taken.next.contains("allow_same_name") && taken.next.contains(&mira));
    assert_eq!(ws.snapshot().unwrap().entities.len(), 2);
    let namesake = ws
        .add_namesake(EntityKind::Character, "Mira", "the other one")
        .unwrap();
    assert_ne!(namesake, mira);
    assert_eq!(ws.snapshot().unwrap().entities.len(), 3);
    // The same name for a different kind of thing was never a clash.
    ws.save_entity(None, EntityKind::Object, "Mira", "the ship named after her")
        .unwrap();
    assert_eq!(ws.snapshot().unwrap().entities.len(), 4);

    // A bad position is refused and nothing is written.
    let before = ws.snapshot().unwrap().facts.len();
    let error = ws
        .save_fact(&FactInput {
            subject: mira,
            predicate: "age".into(),
            object: "19".into(),
            true_from: "chapter one".into(),
            revealed_at: "1.1.1".into(),
            ..FactInput::default()
        })
        .unwrap_err();
    assert!(error.contains("`true_from` is not a position"), "{error}");
    assert_eq!(ws.snapshot().unwrap().facts.len(), before);
}

/// CanonPanel "edits an existing fact with its retained id and object
/// entity", "keeps every unedited field verbatim when only the note
/// changes", "records a fact window with true_until" and "adding an alias
/// requires known_from and calls upsert_alias".
#[test]
fn editing_a_fact_keeps_its_id_and_what_was_not_edited() {
    let (_dir, mut ws, mira, rank, _) = reference_project();
    let original = ws
        .snapshot()
        .unwrap()
        .facts
        .iter()
        .find(|f| f.id.as_str() == rank)
        .unwrap()
        .clone();
    let id = ws
        .save_fact(&FactInput {
            id: Some(rank.clone()),
            subject: mira.clone(),
            predicate: "rank".into(),
            object: "cadet".into(),
            true_from: "1.1.1".into(),
            true_until: "1.2.1".into(),
            revealed_at: "1.1.1".into(),
            note: "p. 12, corrected".into(),
            ..FactInput::default()
        })
        .unwrap();
    assert_eq!(id, rank);
    let edited = ws
        .snapshot()
        .unwrap()
        .facts
        .iter()
        .find(|f| f.id.as_str() == rank)
        .unwrap()
        .clone();
    assert_eq!(edited.note, "p. 12, corrected");
    assert_eq!(edited.true_until.unwrap().to_string(), "1.2.1");
    assert_eq!(
        serde_json::to_value(&edited.provenance).unwrap(),
        serde_json::to_value(&original.provenance).unwrap(),
        "provenance is kept unless explicitly changed"
    );
    assert_eq!(edited.confidence, original.confidence);
    assert_eq!(ws.snapshot().unwrap().facts.len(), 2);

    // The wider form: confidence, who knows it and the in-world date are
    // set, kept when the form does not send them, and cleared when it
    // sends them empty.
    let wide = FactInput {
        id: Some(rank.clone()),
        subject: mira.clone(),
        predicate: "rank".into(),
        object: "cadet".into(),
        true_from: "1.1.1".into(),
        true_until: "1.2.1".into(),
        revealed_at: "1.1.1".into(),
        note: "p. 12, corrected".into(),
        confidence: "disputed".into(),
        known_by: Some(vec![mira.clone()]),
        when: Some("Year 412, spring".into()),
        ..FactInput::default()
    };
    ws.save_fact(&wide).unwrap();
    let fact = |ws: &Workspace| {
        ws.snapshot()
            .unwrap()
            .facts
            .iter()
            .find(|f| f.id.as_str() == rank)
            .unwrap()
            .clone()
    };
    let saved = fact(&ws);
    assert_eq!(serde_json::to_value(saved.confidence).unwrap(), "disputed");
    assert_eq!(saved.known_by.len(), 1);
    assert_eq!(saved.known_by[0].as_str(), mira);
    assert_eq!(saved.when.as_ref().unwrap().0, "Year 412, spring");
    ws.save_fact(&FactInput {
        confidence: String::new(),
        known_by: None,
        when: None,
        ..wide.clone()
    })
    .unwrap();
    let kept = fact(&ws);
    assert_eq!(serde_json::to_value(kept.confidence).unwrap(), "disputed");
    assert_eq!((kept.known_by.len(), kept.when.is_some()), (1, true));
    ws.save_fact(&FactInput {
        known_by: Some(Vec::new()),
        when: Some(String::new()),
        ..wide
    })
    .unwrap();
    let cleared = fact(&ws);
    assert_eq!((cleared.known_by.len(), cleared.when.is_some()), (0, false));

    assert_eq!(
        ws.save_alias(&mira, "Cadet Kanzaki", "", "", "formal")
            .unwrap_err(),
        "`known_from` is required. Next: Call again with `known_from`, for example \"1.3.1\"."
    );
    ws.save_alias(&mira, "Cadet Kanzaki", "1.1.1", "1.2.1", "formal")
        .unwrap();
    let alias = &ws.snapshot().unwrap().aliases[0];
    assert_eq!(
        (alias.name.as_str(), alias.known_until.unwrap().to_string()),
        ("Cadet Kanzaki", "1.2.1".to_string())
    );
}

/// The #92 workflow from canon to divergence review, and
/// DivergenceReview "explains that only fix-it forks track a reference
/// source", "compares through compare_divergences and labels reference vs
/// fix-it sides", "records an intentional decision with the exact row
/// versions and compared identities", "refuses to record without a written
/// reason", "shows a recorded decision as stale when the compared versions
/// drifted", "refreshes the comparison after manual canon fact changes" and
/// "identifies each compared subject and entity object by its own names and
/// exposes exact citation notes"; divergenceStore "starts idle with no
/// report", "compare moves idle→ready and stores the report", "record
/// replaces the report with the fresh one", "a failed compare keeps the
/// previous report and surfaces the error".
#[test]
fn a_fix_it_fork_keeps_its_source_and_reviews_its_divergences() {
    let (dir, mut ws, mira, rank, citation) = reference_project();
    let source = ws.project_path().unwrap().to_string();

    // A reference project has nothing to compare with.
    assert!(!ws.is_fix_it());
    assert!(ws.divergences().report.is_none());
    assert!(ws.compare_divergences().is_err());
    assert!(ws.divergences().report.is_none());

    // Fork it. The fork is a fix-it project that remembers its source, and
    // the source is left exactly as it was.
    let fork = dir.path().join("fix.byron");
    ws.fork_project(fork.to_str().unwrap(), "The Fix").unwrap();
    assert!(ws.is_fix_it());
    let info = &ws.snapshot().unwrap().project;
    assert_eq!(
        (info.kind.as_str(), info.source_path.as_deref()),
        ("fix_it", Some(source.as_str()))
    );
    assert!(
        ws.divergences().report.is_none(),
        "a new project starts with no report"
    );

    ws.compare_divergences().unwrap();
    let report = ws.divergences().report.clone().unwrap();
    assert_eq!(report.reference_path, source);
    assert_eq!(report.reference, "The Source");
    assert_eq!(report.rows.len(), 2);
    assert!(report.rows.iter().all(|r| r.kind == "unchanged"));

    // The fix: Mira is no cadet here. The review shows it against the
    // source, with names (not ids) and the source's citation.
    ws.save_fact(&FactInput {
        id: Some(rank.clone()),
        subject: mira.clone(),
        predicate: "rank".into(),
        object: "captain".into(),
        true_from: "1.1.1".into(),
        revealed_at: "1.1.1".into(),
        note: "my change: she is promoted before the story starts".into(),
        ..FactInput::default()
    })
    .unwrap();
    ws.compare_divergences().unwrap();
    let report = ws.divergences().report.clone().unwrap();
    let row = report.rows.iter().find(|r| r.fact == rank).unwrap();
    assert_eq!(row.kind, "changed");
    assert!(
        row.reference_text.starts_with("Mira · rank"),
        "{}",
        row.reference_text
    );
    assert_eq!(row.reference_note, citation);
    assert!(row.decision.is_none());
    let ship_row = report.rows.iter().find(|r| r.fact != rank).unwrap();
    assert_eq!(ship_row.kind, "unchanged");
    assert!(
        ship_row.reference_text.ends_with("Halcyon"),
        "{}",
        ship_row.reference_text
    );

    // A decision needs a reason, and records the versions it was taken on.
    assert_eq!(
        ws.decide_divergence(&rank, true, "   ").unwrap_err(),
        "Write why this difference is or is not intentional"
    );
    assert!(ws
        .divergences()
        .report
        .as_ref()
        .unwrap()
        .rows
        .iter()
        .all(|r| r.decision.is_none()));
    ws.decide_divergence(&rank, true, "The premise of the fix-it.")
        .unwrap();
    let decided = ws.divergences().report.clone().unwrap();
    let decision = decided
        .rows
        .iter()
        .find(|r| r.fact == rank)
        .unwrap()
        .decision
        .clone()
        .unwrap();
    assert_eq!((decision.intentional, decision.stale), (true, false));
    assert_eq!(decision.reason, "The premise of the fix-it.");

    // The canon was not changed by deciding.
    let fact = ws
        .snapshot()
        .unwrap()
        .facts
        .iter()
        .find(|f| f.id.as_str() == rank)
        .unwrap()
        .clone();
    assert!(matches!(&fact.object, byron_studio::FactObject::Literal(o) if o == "captain"));

    // Change the fact again: the old decision is shown as stale.
    ws.save_fact(&FactInput {
        id: Some(rank.clone()),
        subject: mira,
        predicate: "rank".into(),
        object: "admiral".into(),
        true_from: "1.1.1".into(),
        revealed_at: "1.1.1".into(),
        ..FactInput::default()
    })
    .unwrap();
    ws.compare_divergences().unwrap();
    let stale = ws.divergences().report.clone().unwrap();
    let decision = stale
        .rows
        .iter()
        .find(|r| r.fact == rank)
        .unwrap()
        .decision
        .clone()
        .unwrap();
    assert!(decision.stale);
    assert_eq!(
        decision.reason, "The premise of the fix-it.",
        "its history is kept"
    );

    // The source project still says cadet.
    ws.open_project(&source).unwrap();
    let fact = ws
        .snapshot()
        .unwrap()
        .facts
        .iter()
        .find(|f| f.id.as_str() == rank)
        .unwrap()
        .clone();
    assert!(matches!(&fact.object, byron_studio::FactObject::Literal(o) if o == "cadet"));
    assert!(
        ws.divergences().report.is_none(),
        "the report belonged to the fork"
    );
}

// ---- translatorReturnStore.test.ts, TranslatorReturnPanel.test.tsx ----------

/// The Housecat round trip on the author side, through the model: export a
/// kit, a translator-side producer writes a returns file from it, the
/// author imports and decides.
///
/// translatorReturnStore "loads the typed list bound to the open project",
/// "imports through the bound command, hydrates the snapshot and refreshes
/// statuses", "decides through the bound command and refreshes the list",
/// "keeps a failed import visible with working reset", "surfaces a failed
/// decision and keeps working reset", "a successful mutation clears the
/// error (store-level M4)" and "drops the old project list at the store
/// level without React cleanup"; TranslatorReturnPanel "lists pending notes
/// with their text, target and derived status", "keeps decided notes
/// visible as history, separated from pending", "resolves a pending note
/// through the bound typed command", "imports through the typed command
/// with the project binding and shows the report", "saves unsaved prose
/// before importing (confirmed-save guard)", "shows a failed import as a
/// visible error and keeps the typed path" and "clears an old import error
/// after a successful decision".
#[test]
fn translator_returns_are_imported_reviewed_and_decided() {
    use byron_formats::returns::{write_translator_notes, TranslatorNoteRow};
    use byron_studio::translator_returns::TranslatorTargetStatus;
    let (dir, mut ws, _mira, rank, _) = reference_project();
    ws.create_scene("Arrival", 1, 1).unwrap();
    let scene = ws.scenes()[0].id.clone();
    assert!(ws.open_scene(&scene));
    ws.edit("Cadet Mira reported aboard the Halcyon.");
    assert!(ws.save());
    assert!(ws.translator_returns().notes.is_empty());

    // The translator's side: nothing but the kit folder.
    let kit_dir = dir.path().join("kit");
    ws.export_kit_through(
        "translator",
        &KitBound::ThroughChapter(1),
        kit_dir.to_str().unwrap(),
    )
    .unwrap();
    let kit = byron_formats::read_kit(&kit_dir).unwrap();
    let returns = dir.path().join("returns.jsonl");
    write_translator_notes(
        &returns,
        &[
            TranslatorNoteRow::for_fact(
                "hc-1",
                kit.fact(&rank).unwrap(),
                "Rank, or job title? 階級?",
            ),
            TranslatorNoteRow::for_chunk(
                "hc-2",
                &kit.chunks().next().unwrap().id,
                "Which ship is this?",
            ),
        ],
    )
    .unwrap();

    // A bad file is refused, shown, and imports nothing.
    let bad = dir.path().join("bad.jsonl");
    std::fs::write(&bad, "not json\n").unwrap();
    let error = ws
        .import_translator_notes(bad.to_str().unwrap())
        .unwrap_err();
    assert_eq!(
        ws.translator_returns().error.as_deref(),
        Some(error.as_str())
    );
    assert!(ws.translator_returns().notes.is_empty());

    // Unsaved prose is saved before the import; the import clears the error.
    ws.edit("Cadet Mira reported aboard the Halcyon. She was early.");
    ws.import_translator_notes(returns.to_str().unwrap())
        .unwrap();
    assert_eq!(ws.desk().save_state, SaveState::Clean);
    let state = ws.translator_returns().clone();
    assert_eq!(state.error, None);
    let report = state.imported.unwrap();
    assert_eq!(
        (report.total, report.imported, report.duplicates),
        (2, 2, 0)
    );
    assert_eq!(state.notes.len(), 2);
    assert!(
        state.notes.iter().all(|n| n.decision.is_none()),
        "notes arrive pending"
    );
    let fact_note = state.notes.iter().find(|n| n.note_id == "hc-1").unwrap();
    assert_eq!(fact_note.note, "Rank, or job title? 階級?");
    assert_eq!(fact_note.target_status, TranslatorTargetStatus::Verified);
    // The chunk the note points at was edited by the save above, so the
    // note keeps its target but it no longer resolves.
    let chunk_note = state.notes.iter().find(|n| n.note_id == "hc-2").unwrap();
    assert_eq!(chunk_note.target_status, TranslatorTargetStatus::Missing);
    // Importing wrote no canon.
    assert_eq!(ws.snapshot().unwrap().facts.len(), 2);

    // Replaying the file imports nothing new.
    ws.import_translator_notes(returns.to_str().unwrap())
        .unwrap();
    let report = ws.translator_returns().imported.unwrap();
    assert_eq!((report.imported, report.duplicates), (0, 2));
    assert_eq!(ws.translator_returns().notes.len(), 2);

    // Decide one: it stays visible as history, the other stays pending.
    let id = fact_note.id.clone();
    ws.decide_translator_note(&id, true).unwrap();
    let notes = &ws.translator_returns().notes;
    assert_eq!(notes.len(), 2);
    assert_eq!(
        notes
            .iter()
            .find(|n| n.id == id)
            .unwrap()
            .decision
            .as_deref(),
        Some("resolved")
    );
    assert_eq!(notes.iter().filter(|n| n.decision.is_none()).count(), 1);

    // Deciding it again is refused and shown; a later success clears that.
    let refused = ws.decide_translator_note(&id, false).unwrap_err();
    assert_eq!(
        ws.translator_returns().error.as_deref(),
        Some(refused.as_str())
    );
    let other = chunk_note.id.clone();
    ws.decide_translator_note(&other, false).unwrap();
    assert_eq!(ws.translator_returns().error, None);
    assert_eq!(
        ws.translator_returns()
            .notes
            .iter()
            .find(|n| n.id == other)
            .unwrap()
            .decision
            .as_deref(),
        Some("rejected")
    );

    // The fact is edited afterwards: the decided note shows that too.
    ws.save_fact(&FactInput {
        id: Some(rank.clone()),
        subject: ws
            .snapshot()
            .unwrap()
            .facts
            .iter()
            .find(|f| f.id.as_str() == rank)
            .unwrap()
            .subject
            .as_str()
            .to_string(),
        predicate: "rank".into(),
        object: "ensign".into(),
        true_from: "1.1.1".into(),
        revealed_at: "1.1.1".into(),
        ..FactInput::default()
    })
    .unwrap();
    ws.refresh_translator_notes();
    assert_eq!(
        ws.translator_returns()
            .notes
            .iter()
            .find(|n| n.id == id)
            .unwrap()
            .target_status,
        TranslatorTargetStatus::Edited
    );

    // Notes belong to their project.
    let other_project = dir.path().join("other.byron");
    ws.create_project(other_project.to_str().unwrap(), "Other", "original")
        .unwrap();
    assert!(ws.translator_returns().notes.is_empty());
    assert!(ws.translator_returns().imported.is_none());
}

// ---- B-03: close without losing work ---------------------------------------

/// App.test "asks before closing the project while the editor is dirty" and
/// "closing the project clears the backend live state and stays closed";
/// projectStore "close awaits close_series and clears the project" and
/// "closing with no project open needs no backend call". Closing asks; it
/// does not refuse, and it never discards without the author saying so.
#[test]
fn closing_with_unsaved_prose_asks_keep_save_or_discard() {
    let mut f = fixture();
    let path = f.ws.project_path().unwrap().to_string();

    // Nothing unsaved: it just closes.
    assert!(f.ws.request_close(CloseTarget::Project).unwrap());
    assert!(f.ws.snapshot().is_none());
    assert!(
        session::get_snapshot(f.ws.studio()).is_err(),
        "the backend has no open project"
    );
    // Closing again with nothing open is fine.
    assert!(f.ws.request_close(CloseTarget::Window).unwrap());

    // Unsaved prose: the close waits, and the draft is journaled already.
    f.ws.open_project(&path).unwrap();
    assert!(f.ws.open_scene(&f.s1));
    f.ws.edit("Unsaved at close.");
    assert!(!f.ws.request_close(CloseTarget::Project).unwrap());
    assert_eq!(f.ws.desk().pending_close, Some(CloseTarget::Project));
    assert!(f.ws.snapshot().is_some(), "nothing closed");
    assert_eq!(f.ws.desk().draft, "Unsaved at close.");
    assert_eq!(
        journal_entry(&f.ws, &f.s1).as_deref(),
        Some("Unsaved at close.")
    );

    // Keep editing: nothing changes.
    assert_eq!(f.ws.resolve_close(CloseChoice::Keep).unwrap(), None);
    assert_eq!(f.ws.desk().pending_close, None);
    assert_eq!(f.ws.desk().draft, "Unsaved at close.");
    assert!(f.ws.is_dirty());

    // Save and close: the text is in the project.
    assert!(!f.ws.request_close(CloseTarget::Project).unwrap());
    assert_eq!(
        f.ws.resolve_close(CloseChoice::Save).unwrap(),
        Some(CloseTarget::Project)
    );
    assert!(f.ws.snapshot().is_none());
    f.ws.open_project(&path).unwrap();
    assert_eq!(f.ws.scenes()[0].text, "Unsaved at close.");
    assert!(f.ws.open_scene(&f.s1));
    assert!(
        f.ws.desk().recovery.is_none(),
        "a saved draft leaves nothing to recover"
    );

    // Discard and close: the saved text stands, and nothing is offered back.
    f.ws.edit("Thrown away.");
    assert!(!f.ws.request_close(CloseTarget::Project).unwrap());
    assert_eq!(
        f.ws.resolve_close(CloseChoice::Discard).unwrap(),
        Some(CloseTarget::Project)
    );
    f.ws.open_project(&path).unwrap();
    assert_eq!(f.ws.scenes()[0].text, "Unsaved at close.");
    assert!(f.ws.open_scene(&f.s1));
    assert!(
        f.ws.desk().recovery.is_none(),
        "an explicit discard is not offered back"
    );

    // The window: the same question, and the project stays open for the
    // shell to close the window itself.
    f.ws.edit("Closing the window.");
    assert!(!f.ws.request_close(CloseTarget::Window).unwrap());
    assert_eq!(
        f.ws.resolve_close(CloseChoice::Save).unwrap(),
        Some(CloseTarget::Window)
    );
    assert_eq!(f.ws.desk().save_state, SaveState::Clean);
    assert!(f.ws.snapshot().is_some());
}

/// App.test "shows the close error and keeps the project when the backend
/// refuses to close"; projectStore "a failed close keeps the project open
/// and surfaces the error", for the save that a close can need.
#[test]
fn a_save_that_fails_at_close_closes_nothing() {
    let mut f = fixture();
    f.ws.edit("Cannot be saved now.");
    assert!(!f.ws.request_close(CloseTarget::Window).unwrap());
    break_backend(&f.ws);
    assert_eq!(
        f.ws.resolve_close(CloseChoice::Save).unwrap_err(),
        "No project is open."
    );
    assert_eq!(
        f.ws.desk().pending_close,
        Some(CloseTarget::Window),
        "still waiting"
    );
    assert_eq!(f.ws.desk().draft, "Cannot be saved now.");
    assert_eq!(
        journal_entry(&f.ws, &f.s1).as_deref(),
        Some("Cannot be saved now."),
        "and the draft is safe in the journal"
    );
}

// ---- actions: the palette, `byron do` and MCP run the same code ------------

/// An action run in the workspace returns what the same action returns to
/// an agent's own session on the same project.
#[test]
fn an_action_run_in_the_workspace_is_the_action_an_agent_runs() {
    use byron_app::actions::{self, AgentSession};
    use serde_json::json;
    let mut f = fixture();
    let path = std::path::PathBuf::from(f.ws.project_path().unwrap());
    for (name, args) in [
        ("project_status", json!({})),
        ("prose_read", json!({})),
        ("continuity_check", json!({})),
        ("check", json!({"from": "1", "until": "1"})),
    ] {
        let here = f.ws.run_action(name, &args).unwrap();
        let agent = AgentSession::open(&path, byron_core::Scope::Author).unwrap();
        assert_eq!(here, actions::call(&agent, name, &args).unwrap(), "{name}");
        let last = f.ws.last_action().unwrap();
        assert_eq!(last.result.as_ref().unwrap(), &here);
        assert_eq!(
            last.name,
            actions::find(name).unwrap().name,
            "an old name is recorded as the action it is"
        );
    }
    f.ws.dismiss_action();
    assert!(f.ws.last_action().is_none());
}

/// A write run as an action saves the editor's text first, and the panels
/// then show what the action did.
#[test]
fn a_write_action_saves_the_draft_first_and_refreshes_the_workspace() {
    use serde_json::json;
    let mut f = fixture();
    f.ws.edit("Unsaved one.");
    assert_eq!(f.ws.desk().save_state, SaveState::Dirty);

    // A dry run changes nothing, the draft included.
    let dry =
        f.ws.run_action(
            "scene_add",
            &json!({"title": "Three", "chapter": 2, "scene": 1, "dry_run": true}),
        )
        .unwrap();
    assert_eq!(dry["changed"], json!(true));
    assert_eq!(f.ws.desk().save_state, SaveState::Dirty);
    assert_eq!(f.ws.scenes().len(), 2);

    let added =
        f.ws.run_action(
            "scene_add",
            &json!({"title": "Three", "chapter": 2, "scene": 1}),
        )
        .unwrap();
    assert_eq!(added["changed"], json!(true));
    assert_eq!(f.ws.desk().save_state, SaveState::Clean);
    assert_eq!(f.ws.desk().saved_text, "Unsaved one.");
    assert_eq!(f.ws.scenes().len(), 3, "the scene list shows the new scene");

    // An action that rewrites the scene on the desk shows there.
    f.ws.run_action(
        "scene_save",
        &json!({"scene": "1.1.1", "text": "Rewritten by an action."}),
    )
    .unwrap();
    assert_eq!(f.ws.desk().active_scene.as_deref(), Some(f.s1.as_str()));
    assert_eq!(f.ws.desk().draft, "Rewritten by an action.");
    assert_eq!(f.ws.desk().save_state, SaveState::Clean);

    // A checkpoint recorded as an action is in the Checkpoints panel.
    f.ws.run_action("checkpoint_record", &json!({"message": "By action"}))
        .unwrap();
    assert!(f
        .ws
        .checkpoints()
        .history
        .iter()
        .any(|c| c.message.contains("By action")));
}

/// A read-only action must not flush the Desk's unsaved draft to disk.
#[test]
fn read_only_bundle_inspect_keeps_an_unsaved_draft() {
    use serde_json::json;
    let mut f = fixture();
    let bundle = f._dir.path().join("inspect.json");
    f.ws.run_action(
        "studio_bundle_export",
        &json!({"out": bundle.to_string_lossy(), "writer_id": "writer-a"}),
    )
    .unwrap();

    f.ws.edit("Unsaved prose that must stay unsaved.");
    assert_eq!(f.ws.desk().save_state, SaveState::Dirty);
    let saved_text = f.ws.desk().saved_text.clone();

    let inspected =
        f.ws.run_action(
            "studio_bundle_inspect",
            &json!({"path": bundle.to_string_lossy()}),
        )
        .unwrap();
    assert_eq!(inspected["valid"], json!(true), "{inspected}");
    assert_eq!(inspected["changed"], json!(false));
    assert_eq!(f.ws.desk().save_state, SaveState::Dirty);
    assert_eq!(f.ws.desk().draft, "Unsaved prose that must stay unsaved.");
    assert_eq!(f.ws.desk().saved_text, saved_text);

    let dry =
        f.ws.run_action(
            "studio_bundle_inspect",
            &json!({"path": bundle.to_string_lossy(), "dry_run": true}),
        )
        .unwrap();
    assert_eq!(dry["dry_run"], json!(true), "{dry}");
    assert_eq!(f.ws.desk().save_state, SaveState::Dirty);
    assert_eq!(f.ws.desk().draft, "Unsaved prose that must stay unsaved.");
    assert_eq!(f.ws.desk().saved_text, saved_text);
}

/// A refusal comes back with its next step, and is kept as the outcome.
#[test]
fn a_refused_action_says_what_to_do_next() {
    use serde_json::json;
    let dir = tempfile::tempdir().unwrap();
    let mut ws = Workspace::new(DraftJournalState::open(dir.path().join("journal")));
    let closed = ws.run_action("project_status", &json!({})).unwrap_err();
    assert_eq!(closed.message, "No project is open.");
    assert!(closed.next.contains("Open or create"));

    let mut f = fixture();
    let unknown = f.ws.run_action("no_such_action", &json!({})).unwrap_err();
    assert!(!unknown.next.is_empty(), "{unknown}");
    let bad =
        f.ws.run_action(
            "scene_add",
            &json!({"title": "X", "chapter": 0, "scene": 1}),
        )
        .unwrap_err();
    assert!(!bad.next.is_empty());
    assert_eq!(f.ws.last_action().unwrap().result, Err(bad));
    assert_eq!(f.ws.scenes().len(), 2);
}

/// A-01: every action in the registry can be chosen and run from its form,
/// which is built from the registry's own parameter list.
#[test]
fn every_registry_action_has_a_form_built_from_its_parameters() {
    use byron_app::actions;
    let mut f = fixture();
    for spec in actions::registry() {
        // Opening never fails; an action that only reads and needs no
        // parameter has already run.
        f.ws.open_action(spec.name)
            .unwrap_or_else(|e| panic!("{}: {e}", spec.name));
        let form = f.ws.action_form().unwrap();
        assert_eq!(form.action.name, spec.name);
        assert_eq!(form.values.len(), spec.params.len());
        assert_eq!(
            f.ws.last_action().is_some(),
            !spec.writes && spec.params.iter().all(|p| !p.required),
            "{}",
            spec.name
        );
    }
    f.ws.close_action();
    assert!(f.ws.action_form().is_none() && f.ws.last_action().is_none());
    assert!(f
        .ws
        .submit_action(false)
        .unwrap_err()
        .next
        .contains("Ctrl+K"));
}

/// The form turns typed text into the action's arguments: numbers are
/// numbers, empty fields are left out, and Preview is the dry run.
#[test]
fn a_form_previews_then_runs_a_write_with_typed_values() {
    use serde_json::json;
    let mut f = fixture();
    f.ws.open_action("scene_add").unwrap();
    let names: Vec<&str> =
        f.ws.action_form()
            .unwrap()
            .action
            .params
            .iter()
            .map(|p| p.name)
            .collect();
    let field = |name: &str| names.iter().position(|n| *n == name).unwrap();
    f.ws.set_action_value(field("title"), " Three ");
    f.ws.set_action_value(field("chapter"), "two");
    f.ws.set_action_value(field("scene"), "1");
    let bad = f.ws.submit_action(true).unwrap_err();
    assert_eq!(bad.message, "`chapter` is `two`.");
    assert!(bad.next.contains("whole number"));
    assert_eq!(f.ws.last_action().unwrap().result, Err(bad));

    f.ws.set_action_value(field("chapter"), "2");
    let preview = f.ws.submit_action(true).unwrap();
    assert_eq!(
        (preview["dry_run"].clone(), preview["changed"].clone()),
        (json!(true), json!(true))
    );
    assert_eq!(f.ws.scenes().len(), 2, "a preview added the scene");
    let done = f.ws.submit_action(false).unwrap();
    assert_eq!(
        (done["dry_run"].clone(), done["title"].clone()),
        (json!(false), json!("Three"))
    );
    assert_eq!(f.ws.scenes().len(), 3);
    assert_eq!(f.ws.submit_action(false).unwrap()["changed"], json!(false));

    // A missing required field is the registry's own refusal.
    f.ws.open_action("checkpoint_record").unwrap();
    let missing = f.ws.submit_action(false).unwrap_err();
    assert!(missing.message.contains("message"), "{missing}");
}

// ---- the Ledger (B-29, B-30) ------------------------------------------------

/// The Ledger panel's model: catch an idea, promote it, see it overdue,
/// pay it, drop and reopen. Each button is a registry action, so what the
/// panel shows is what `thread_list` returns to an agent.
#[test]
fn the_ledger_catches_ideas_and_tracks_promises_through_the_actions() {
    use byron_app::actions::{self, AgentSession};
    use serde_json::json;
    let mut f = fixture();
    // Twelve more chapters of story, so a thread can go quiet.
    for chapter in 2..=12 {
        f.ws.create_scene(&format!("Chapter {chapter}"), chapter, 1)
            .unwrap();
        let id = f.ws.scenes().last().unwrap().id.clone();
        assert!(f.ws.open_scene(&id));
        f.ws.edit(&format!("Prose of chapter {chapter}."));
        assert!(f.ws.save());
    }
    f.ws.refresh_ledger();
    assert!(f.ws.ledger().threads.is_empty() && f.ws.ledger().error.is_none());

    // Catching an idea saves the scene being edited first.
    f.ws.edit("Unsaved while an idea arrives.");
    f.ws.catch_idea("The keeper knows", "ask about the lamp")
        .unwrap();
    assert_eq!(f.ws.desk().save_state, SaveState::Clean);
    f.ws.catch_idea("A second idea", "").unwrap();
    let ledger = f.ws.ledger().clone();
    assert_eq!((ledger.ideas, ledger.open), (2, 0));
    let idea = ledger
        .threads
        .iter()
        .find(|t| t.title == "The keeper knows")
        .unwrap()
        .clone();
    assert_eq!(
        (
            idea.status.as_str(),
            idea.opened_at.clone(),
            idea.notes.as_str()
        ),
        ("idea", None, "ask about the lamp")
    );

    // A refusal is kept with its next step, and nothing changes.
    let refused = f.ws.pay_thread(&idea.id, "1.2.1").unwrap_err();
    assert!(refused.next.contains("thread_promote"));
    assert_eq!(f.ws.ledger().error, Some(refused));
    assert_eq!(f.ws.ledger().ideas, 2);
    let bad_gap = f.ws.promote_thread(&idea.id, "1.2.1", "soon").unwrap_err();
    assert!(bad_gap.next.contains("whole number"));
    assert!(f.ws.promote_thread(&idea.id, "chapter two", "").is_err());
    assert_eq!(f.ws.ledger().ideas, 2);

    // Promoted with a gap of three chapters, in a story of twelve: overdue,
    // and listed first.
    f.ws.promote_thread(&idea.id, "1.2.1", "3").unwrap();
    let ledger = f.ws.ledger().clone();
    assert!(ledger.error.is_none(), "a success clears the last refusal");
    assert_eq!((ledger.ideas, ledger.open, ledger.overdue), (1, 1, 1));
    let first = &ledger.threads[0];
    assert_eq!(
        (first.title.as_str(), first.status.as_str(), first.overdue),
        ("The keeper knows", "open", true)
    );
    assert!(first.attention[0].contains("The keeper knows"));

    // The panel shows what an agent's own session is told.
    let agent = AgentSession::open(
        std::path::Path::new(f.ws.project_path().unwrap()),
        byron_core::Scope::Author,
    )
    .unwrap();
    let told = actions::call(&agent, "thread_list", &json!({})).unwrap();
    assert_eq!(
        told["counts"],
        json!({"ideas": 1, "open": 1, "overdue": 1, "paid": 0, "dropped": 0})
    );
    drop(agent);

    f.ws.pay_thread(&idea.id, "1.9.1").unwrap();
    assert_eq!(
        (
            f.ws.ledger().paid,
            f.ws.ledger().open,
            f.ws.ledger().overdue
        ),
        (1, 0, 0)
    );
    f.ws.drop_thread(&idea.id).unwrap();
    assert_eq!(f.ws.ledger().dropped, 1);
    f.ws.reopen_thread(&idea.id).unwrap();
    assert_eq!((f.ws.ledger().open, f.ws.ledger().dropped), (1, 0));
    // Ideas are listed after open threads.
    assert_eq!(f.ws.ledger().threads.last().unwrap().title, "A second idea");
}

// ---- markers on the Desk (B-16, B-31) ----------------------------------------

/// The Desk's marker model: mark the selection (given as the editor gives
/// it, in bytes), see it over its words, rewrite the words and reattach or
/// reject what waits. Every step is a registry action.
#[test]
fn the_desk_marks_a_selection_and_reattaches_it_after_a_rewrite() {
    let mut f = fixture();
    // S2 holds CJK and an emoji before its second paragraph, so byte and
    // UTF-16 offsets differ.
    assert!(f.ws.open_scene(&f.s2));
    let text = f.ws.desk().saved_text.clone();
    let from = text.find("second paragraph").unwrap();
    let until = from + "second".len();
    assert!(f.ws.markers().marks.is_empty());

    // An unsaved edit before the selection is saved first, and the marker
    // lands on the words that were selected in what is then on disk.
    f.ws.mark_selection(until, from, "foreshadow", "comes back later", None)
        .unwrap();
    let marks = f.ws.markers().marks.clone();
    assert_eq!(marks.len(), 1);
    assert_eq!(
        (
            marks[0].kind.as_str(),
            marks[0].text.as_str(),
            marks[0].note.as_str()
        ),
        ("foreshadow", "second", "comes back later")
    );
    assert_eq!(
        &text[marks[0].start..marks[0].end],
        "second",
        "the mark is drawn over the words it marks"
    );
    // The same selection marked the same way is the same marker.
    f.ws.mark_selection(from, until, "foreshadow", "comes back later", None)
        .unwrap();
    assert_eq!(f.ws.markers().marks.len(), 1);

    // A refusal is kept with its next step.
    let refused =
        f.ws.mark_selection(from, until, "omen", "", None)
            .unwrap_err();
    assert!(refused.next.contains("foreshadow"));
    assert_eq!(f.ws.markers().error, Some(refused));
    assert!(f.ws.mark_selection(from, from, "note", "", None).is_err());
    assert_eq!(f.ws.markers().marks.len(), 1);

    // Markers belong to their scene.
    assert!(f.ws.open_scene(&f.s1));
    assert!(f.ws.markers().marks.is_empty() && f.ws.markers().waiting.is_empty());
    assert!(f.ws.open_scene(&f.s2));
    assert_eq!(f.ws.markers().marks.len(), 1);

    // B-31: the words are rewritten on the Desk. The marker waits.
    f.ws.edit("  Saved two — 東京 🌊\n\n  another paragraph  ");
    assert!(f.ws.save());
    let markers = f.ws.markers().clone();
    assert!(markers.marks.is_empty());
    assert_eq!(markers.waiting.len(), 1);
    assert_eq!(
        (
            markers.waiting[0].was_on.as_str(),
            markers.waiting[0].note.as_str(),
            markers.waiting[0].kind.as_str()
        ),
        ("second", "comes back later", "foreshadow")
    );
    let text = f.ws.desk().saved_text.clone();
    let from = text.find("another").unwrap();
    f.ws.reattach_marker(&markers.waiting[0].proposal, from, from + "another".len())
        .unwrap();
    let markers = f.ws.markers().clone();
    assert!(markers.waiting.is_empty() && markers.error.is_none());
    assert_eq!(
        (
            markers.marks[0].text.as_str(),
            markers.marks[0].note.as_str()
        ),
        ("another", "comes back later")
    );

    // Rewritten again, and this time let go.
    f.ws.edit("  Saved two — 東京 🌊\n\n  a third paragraph  ");
    assert!(f.ws.save());
    let proposal = f.ws.markers().waiting[0].proposal.clone();
    f.ws.reject_marker(&proposal).unwrap();
    assert!(f.ws.markers().waiting.is_empty() && f.ws.markers().marks.is_empty());
    f.ws.reject_marker(&proposal).unwrap();
}

// ---- the notebook (B-18) -------------------------------------------------------

/// Jotting a note keeps it, newest first, and leaves the scene being
/// edited exactly as it was: unsaved, undisturbed.
#[test]
fn jotting_a_note_does_not_touch_the_scene_being_written() {
    let mut f = fixture();
    f.ws.refresh_notebook();
    assert!(f.ws.notebook().notes.is_empty());
    f.ws.edit("Half a sentence");
    f.ws.jot_note("ask what the lamp means").unwrap();
    f.ws.jot_note("second thought").unwrap();
    f.ws.jot_note("ask what the lamp means").unwrap();
    let bodies: Vec<&str> =
        f.ws.notebook()
            .notes
            .iter()
            .map(|n| n.body.as_str())
            .collect();
    assert_eq!(bodies, ["second thought", "ask what the lamp means"]);
    assert_eq!(f.ws.desk().save_state, SaveState::Dirty);
    assert_eq!(f.ws.desk().draft, "Half a sentence");
    assert_eq!(f.ws.desk().saved_text, "Saved one.");

    let refused = f.ws.jot_note("  ").unwrap_err();
    assert!(refused.next.contains("`body`"));
    assert_eq!(f.ws.notebook().error, Some(refused));
    assert_eq!(f.ws.notebook().notes.len(), 2);
}

// ---- names over time and the reader's view (B-21, B-22) -------------------------

/// A character is known by a description until her name is revealed. The
/// preview at a position shows what a reader there knows: the name they
/// have, the facts they were told, and nothing later.
#[test]
fn a_name_is_learned_at_a_position_and_the_preview_shows_a_reader_there() {
    let mut f = fixture();
    let mira =
        f.ws.save_entity(None, byron_studio::EntityKind::Character, "Mira Vance", "")
            .unwrap();
    f.ws.save_fact(&FactInput {
        subject: mira.clone(),
        predicate: "rank".into(),
        object: "cadet".into(),
        true_from: "1.1.1".into(),
        revealed_at: "1.1.1".into(),
        ..FactInput::default()
    })
    .unwrap();
    f.ws.save_fact(&FactInput {
        subject: mira.clone(),
        predicate: "mother".into(),
        object: "the lighthouse keeper".into(),
        true_from: "1.1.1".into(),
        revealed_at: "1.6.1".into(),
        ..FactInput::default()
    })
    .unwrap();

    // By name, not id; an unsaved draft is saved first.
    f.ws.edit("Unsaved while a name is recorded.");
    f.ws.record_alias("Mira Vance", "the cadet", "1.1.1", "description")
        .unwrap();
    assert_eq!(f.ws.desk().save_state, SaveState::Clean);
    f.ws.record_alias(&mira, "Mira Vance", "1.4.1", "").unwrap();
    assert_eq!(f.ws.snapshot().unwrap().aliases.len(), 2);
    f.ws.record_alias(&mira, "Mira Vance", "1.4.1", "").unwrap();
    assert_eq!(
        f.ws.snapshot().unwrap().aliases.len(),
        2,
        "the same name for the same entity is one name"
    );

    let refused = f.ws.record_alias("Nobody", "X", "1.1.1", "").unwrap_err();
    assert!(refused.next.contains("canon_record_entity"));
    assert_eq!(f.ws.names().error, Some(refused));
    assert!(f.ws.record_alias(&mira, "X", "chapter four", "").is_err());
    assert_eq!(f.ws.snapshot().unwrap().aliases.len(), 2);

    // Before the reveal: no real name, one fact.
    f.ws.preview_reader_at("1.2.1").unwrap();
    let early = f.ws.names().clone();
    assert!(early.error.is_none());
    assert_eq!(early.previewed_at, "1.2.1");
    let shown = format!("{:?} {:?}", early.known_entities, early.known_facts);
    assert!(
        !shown.contains("Mira Vance"),
        "the name is shown early: {shown}"
    );
    assert!(shown.contains("the cadet") && shown.contains("rank · cadet"));
    assert!(
        !shown.contains("lighthouse"),
        "a later fact is shown: {shown}"
    );
    assert_eq!(early.known_facts.len(), 1);

    // After both reveals.
    f.ws.preview_reader_at("1.7.1").unwrap();
    let late = f.ws.names().clone();
    assert_eq!(
        late.known_entities,
        ["Mira Vance (character), also the cadet (from 1.1.1)"]
    );
    assert_eq!(
        late.known_facts,
        [
            "Mira Vance · rank · cadet (told at 1.1.1)",
            "Mira Vance · mother · the lighthouse keeper (told at 1.6.1)"
        ]
    );

    // A name recorded while a preview is up shows in it.
    f.ws.record_alias(&mira, "Vance", "1.5.1", "formal")
        .unwrap();
    assert!(f.ws.names().known_entities[0].contains("Vance (from 1.5.1)"));

    let bad = f.ws.preview_reader_at("the end").unwrap_err();
    assert!(bad.next.contains("book.chapter.scene"));
    assert_eq!(
        f.ws.names().previewed_at,
        "1.7.1",
        "the last good preview stays"
    );
}

/// B-32 and B-17: the Map panel plans top-down through `plan_save`, lists
/// what `plan_list` returns in tree order, and the Desk shows the nodes
/// covering the open scene, innermost first, without saving anything.
#[test]
fn the_map_plans_top_down_and_the_desk_shows_the_covering_nodes() {
    use byron_app::workspace::PlanInput;
    let mut f = fixture();
    f.ws.catch_idea("The lamp", "").unwrap();
    let idea = f.ws.ledger().threads[0].id.clone();
    f.ws.promote_thread(&idea, "1.1.1", "").unwrap();
    f.ws.refresh_plan();
    assert!(f.ws.plan().nodes.is_empty() && f.ws.plan().context.is_empty());

    // An act over the chapter, and a scene under it, the scene added first.
    f.ws.edit("Unsaved while planning.");
    let act =
        f.ws.save_plan_node(&PlanInput {
            label: "Act one".into(),
            from: "1.1.1".into(),
            summary: "Everything starts.".into(),
            threads: vec![idea.clone()],
            ..PlanInput::default()
        })
        .unwrap();
    assert_eq!(
        f.ws.desk().save_state,
        SaveState::Clean,
        "a write saves the draft first"
    );
    let scene =
        f.ws.save_plan_node(&PlanInput {
            label: "The arrival".into(),
            parent: act.clone(),
            from: "1.1.1".into(),
            until: "1.1.2".into(),
            summary: "She lands.".into(),
            status: "drafted".into(),
            ..PlanInput::default()
        })
        .unwrap();
    let plan = f.ws.plan().clone();
    let tree: Vec<(&str, usize)> = plan
        .nodes
        .iter()
        .map(|n| (n.label.as_str(), n.depth))
        .collect();
    assert_eq!(tree, [("Act one", 0), ("The arrival", 1)]);
    assert_eq!(plan.nodes[0].threads[0].label, "The lamp");

    // S1 (1.1.1) is on the Desk: both nodes cover it, the scene innermost.
    let covering: Vec<&str> = plan.context.iter().map(|n| n.label.as_str()).collect();
    assert_eq!(covering, ["The arrival", "Act one"]);
    // S2 (1.1.2) is past the scene node's end.
    assert!(f.ws.open_scene(&f.s2));
    let covering: Vec<String> =
        f.ws.plan()
            .context
            .iter()
            .map(|n| n.label.clone())
            .collect();
    assert_eq!(covering, ["Act one"]);

    // A refusal is kept with its next step; nothing changes.
    let refused =
        f.ws.save_plan_node(&PlanInput {
            id: Some(scene.clone()),
            label: "The arrival".into(),
            parent: act.clone(),
            from: "1.1.2".into(),
            until: "1.1.1".into(),
            ..PlanInput::default()
        })
        .unwrap_err();
    assert_eq!(f.ws.plan().error, Some(refused));
    assert_eq!(f.ws.plan().nodes[1].until.as_deref(), Some("1.1.2"));

    // An edit sends the whole form: an emptied field clears.
    f.ws.save_plan_node(&PlanInput {
        id: Some(act.clone()),
        label: "Act one".into(),
        from: "1.1.1".into(),
        ..PlanInput::default()
    })
    .unwrap();
    let act_row = f.ws.plan().nodes[0].clone();
    assert!(act_row.summary.is_empty() && act_row.threads.is_empty());
    assert!(f.ws.plan().error.is_none());
}

/// B-35, B-34, B-14, B-15 in the workspace: the check panel lists what
/// `continuity_check` finds, errors first and the same on a re-run; voice
/// phases save through `voice_phase_save`; the Desk's sidebar and early
/// names follow the draft as it is typed.
#[test]
fn the_check_voices_and_the_desk_sidebar_run_through_the_actions() {
    use byron_app::workspace::PhaseInput;
    let mut f = fixture();
    // A character the reader meets as "the stranger" and learns as Ilse in
    // scene 1.1.2.
    let ilse =
        f.ws.save_entity(None, byron_studio::EntityKind::Character, "Ilse", "")
            .unwrap();
    for (name, from) in [("the stranger", "1.1.1"), ("Ilse", "1.1.2")] {
        f.ws.run_action(
            "canon_record_alias",
            &serde_json::json!({"entity": ilse, "name": name, "known_from": from}),
        )
        .unwrap();
    }

    // B-15: typing her name at 1.1.1 is early, at once and unsaved.
    f.ws.edit("Saved one. Ilse waits.");
    let early = f.ws.here().early.clone();
    assert_eq!(early.len(), 1);
    assert_eq!(
        &f.ws.desk().draft[early[0].byte_start..early[0].byte_end],
        "Ilse"
    );
    assert!(early[0].reason.contains("until 1.1.2"));
    f.ws.edit("Saved one. The stranger waits.");
    assert!(f.ws.here().early.is_empty());

    // B-14: saved, the sidebar knows who is here and as whom.
    f.ws.edit("Saved one. the stranger waits.");
    assert!(f.ws.save());
    let here = f.ws.here().clone();
    assert_eq!(here.at, "1.1.1");
    let row = here.entities.iter().find(|e| e.id == ilse).unwrap();
    assert!(row.met);
    assert_eq!(row.known_as, ["the stranger"]);

    // B-35: the early name in saved prose is a finding, stable on a re-run.
    f.ws.edit("Saved one. Ilse waits.");
    assert!(f.ws.save());
    f.ws.run_check().unwrap();
    let first: Vec<_> =
        f.ws.checks()
            .findings
            .iter()
            .map(|x| x.id.clone())
            .collect();
    let early_reveal =
        f.ws.checks()
            .findings
            .iter()
            .find(|x| x.rule == "early_reveal")
            .unwrap()
            .clone();
    assert_eq!(early_reveal.severity, "error");
    assert!(early_reveal
        .evidence
        .iter()
        .any(|e| e.starts_with("passage in One")));
    f.ws.run_check().unwrap();
    let second: Vec<_> =
        f.ws.checks()
            .findings
            .iter()
            .map(|x| x.id.clone())
            .collect();
    assert_eq!(first, second);

    // B-34: a voice phase with a span and a card.
    f.ws.refresh_voices();
    assert!(f.ws.voices().phases.is_empty());
    f.ws.save_voice_phase(&PhaseInput {
        entity: ilse.clone(),
        label: "as the stranger".into(),
        from: "1.1.1".into(),
        until: "1.1.2".into(),
        personality: "Clipped.".into(),
        ..PhaseInput::default()
    })
    .unwrap();
    let phase = f.ws.voices().phases[0].clone();
    assert_eq!(phase.until.as_deref(), Some("1.1.2"));
    assert_eq!(phase.card_text("personality"), "Clipped.");
    assert_eq!(phase.card_text("name"), "Ilse");
    let refused =
        f.ws.save_voice_phase(&PhaseInput {
            entity: ilse,
            label: "backwards".into(),
            from: "1.1.2".into(),
            until: "1.1.1".into(),
            ..PhaseInput::default()
        })
        .unwrap_err();
    assert_eq!(f.ws.voices().error, Some(refused));
    assert_eq!(f.ws.voices().phases.len(), 1);
}

// ---- Ported when the React and Tauri desktop was removed ------------------

/// projectStore "keeps the launcher state and error on a failed open".
#[test]
fn opening_a_project_that_fails_keeps_the_current_one() {
    let mut f = fixture();
    let before = f.ws.project_path().unwrap().to_string();
    let scenes: Vec<String> = f.ws.scenes().iter().map(|s| s.id.clone()).collect();
    let missing = f._dir.path().join("no such project.byron");

    assert!(f.ws.open_project(missing.to_str().unwrap()).is_err());
    assert_eq!(f.ws.project_path(), Some(before.as_str()));
    let after: Vec<String> = f.ws.scenes().iter().map(|s| s.id.clone()).collect();
    assert_eq!(after, scenes);
    assert_eq!(f.ws.desk().active_scene.as_deref(), Some(f.s1.as_str()));
    assert!(!missing.exists(), "a failed open creates nothing");
    // The backend still has the project: a save still works.
    f.ws.edit("Still mine.");
    assert!(f.ws.save());
}

/// The removed Tauri tests `kit_commands_require_an_open_project`,
/// `restore_requires_an_open_project` and
/// `translator_commands_require_an_open_project`, and translatorReturnStore's
/// two "refuses without an open project" tests.
#[test]
fn panel_operations_without_a_project_refuse_and_change_nothing() {
    let dir = tempfile::tempdir().unwrap();
    let mut ws = Workspace::new(DraftJournalState::open(dir.path().join("journal")));
    let out = |name: &str| dir.path().join(name).to_str().unwrap().to_string();
    let notes = dir.path().join("notes.jsonl");
    std::fs::write(&notes, b"").unwrap();

    let refusals = [
        ws.export_kit("translator", "1.1.1", &out("kit")),
        ws.import(&out("kit"), false),
        ws.checkpoint("nothing open"),
        ws.publish("markdown", &out("md")),
        ws.publish("html", &out("html")),
        ws.publish("docx", &out("docx")),
        ws.restore_checkpoint("0000000", &out("restored")),
        ws.import_translator_notes(notes.to_str().unwrap()),
        ws.decide_translator_note("proposal", true),
    ];
    for (index, refused) in refusals.into_iter().enumerate() {
        let error = refused.expect_err("refused with no project open");
        assert!(
            error.to_lowercase().contains("no project"),
            "refusal {index}: {error}"
        );
    }
    for name in ["kit", "md", "html", "docx", "restored"] {
        assert!(!dir.path().join(name).exists(), "{name} was written");
    }
    assert!(ws.project_path().is_none());
}

/// CanonPanel "edits the selected entity with its retained id".
#[test]
fn renaming_an_entity_keeps_its_id_and_facts() {
    use byron_studio::EntityKind;
    let (_dir, mut ws, mira, rank, _) = reference_project();
    let kept = ws
        .save_entity(Some(&mira), EntityKind::Character, "Mira Okafor", "")
        .unwrap();
    assert_eq!(kept, mira);
    let snapshot = ws.snapshot().unwrap();
    let named: Vec<&str> = snapshot
        .entities
        .iter()
        .filter(|e| e.id.as_str() == mira)
        .map(|e| e.canonical.as_str())
        .collect();
    assert_eq!(named, ["Mira Okafor"]);
    assert_eq!(snapshot.entities.len(), 2, "no entity was added");
    let fact = snapshot
        .facts
        .iter()
        .find(|f| f.id.as_str() == rank)
        .unwrap();
    assert_eq!(fact.subject.as_str(), mira);
}

/// DeskPanel "never annotates when the save fails and keeps the prose".
#[test]
fn a_failed_save_before_marking_marks_nothing() {
    let mut f = fixture();
    let s2 = f.s2.clone();
    assert!(f.ws.open_scene(&s2));
    f.ws.edit("  Saved two — 東京 🌊\n\n  second paragraph, edited  ");
    break_backend(&f.ws);
    assert!(f.ws.mark_selection(2, 7, "note", "", None).is_err());
    assert!(f.ws.markers().marks.is_empty());
    assert!(f.ws.markers().error.is_some());
    assert_eq!(
        f.ws.desk().draft,
        "  Saved two — 東京 🌊\n\n  second paragraph, edited  "
    );
    assert_eq!(f.ws.desk().save_state, SaveState::Error);

    mend_backend(&f.ws);
    f.ws.mark_selection(2, 7, "note", "", None).unwrap();
    assert_eq!(f.ws.markers().marks.len(), 1);
    assert_eq!(f.ws.desk().save_state, SaveState::Clean);
}

/// DeskPanel.recovery "requires conflict review when the saved scene changed
/// since the draft". Restoring stays the author's choice.
#[test]
fn a_draft_typed_on_an_older_save_is_flagged_before_restore() {
    let mut f = fixture();
    f.ws.edit("Draft on the first save.");
    f.ws.flush_journal();
    let path = f.ws.project_path().unwrap().to_string();

    // Another window saves the scene after the draft was journaled.
    let mut other = Workspace::new(DraftJournalState::open(f._dir.path().join("other")));
    other.open_project(&path).unwrap();
    assert!(other.open_scene(&f.s1));
    other.edit("A newer save.");
    assert!(other.save());

    let mut ws = Workspace::new(DraftJournalState::open(f._dir.path().join("journal")));
    ws.open_project(&path).unwrap();
    assert!(ws.open_scene(&f.s1));
    let offer = ws.desk().recovery.clone().expect("offer");
    assert_eq!(offer.base_text, "Saved one.");
    assert_eq!(ws.desk().saved_text, "A newer save.");
    assert!(ws.recovery_base_changed());

    ws.restore_recovery();
    assert_eq!(ws.desk().draft, "Draft on the first save.");
    assert!(!ws.recovery_base_changed(), "nothing is offered any more");

    // A draft typed on the current save is not flagged.
    let mut g = fixture();
    g.ws.edit("Draft on the current save.");
    g.ws.flush_journal();
    let path = g.ws.project_path().unwrap().to_string();
    let mut ws = Workspace::new(DraftJournalState::open(g._dir.path().join("journal")));
    ws.open_project(&path).unwrap();
    assert!(ws.open_scene(&g.s1));
    assert!(ws.desk().recovery.is_some());
    assert!(!ws.recovery_base_changed());
}

/// The removed Tauri test
/// `checkpoint_keeps_live_sqlite_wal_visible_to_other_processes`: while the
/// app holds the project open, a checkpoint leaves the database readable by
/// another opener, which sees what the app sees.
#[test]
fn checkpointing_a_live_project_keeps_its_database_readable_elsewhere() {
    let mut f = fixture();
    let path = std::path::PathBuf::from(f.ws.project_path().unwrap());
    let same = |ws: &Workspace| {
        let elsewhere = byron_studio::StudioProject::open(&path)
            .unwrap()
            .snapshot()
            .unwrap();
        let here = ws.snapshot().unwrap();
        assert_eq!(
            serde_json::to_value(&elsewhere.scenes).unwrap(),
            serde_json::to_value(&here.scenes).unwrap()
        );
        assert_eq!(
            serde_json::to_value(&elsewhere.entities).unwrap(),
            serde_json::to_value(&here.entities).unwrap()
        );
    };
    f.ws.checkpoint("first").unwrap();
    same(&f.ws);
    f.ws.edit("Written after the checkpoint.");
    assert!(f.ws.save());
    same(&f.ws);
}

// ---- User-facing behaviour the React app had (audit of "shell only") -----

/// DeskPanel "creates a scene with book, chapter and scene": a series has
/// more than one book.
#[test]
fn a_scene_is_placed_in_the_book_it_belongs_to() {
    let mut f = fixture();
    f.ws.create_scene_in_book("Book two opens", 2, 1, 1)
        .unwrap();
    let order: Vec<String> =
        f.ws.scenes()
            .iter()
            .map(|s| format!("{} {}", s.position, s.title))
            .collect();
    assert_eq!(order, ["1.1.1 One", "1.1.2 Two", "2.1.1 Book two opens"]);
    assert_eq!(
        f.ws.create_scene_in_book("Zero", 0, 1, 1).unwrap_err(),
        "Book, chapter and scene numbers start at 1"
    );
}

/// DeskPanel.planContext "sends the explicitly chosen thread and fact with
/// the selection": a marker can rest on a fact and belong to a thread.
#[test]
fn a_marker_is_linked_to_the_thread_and_fact_chosen_for_it() {
    let mut f = fixture();
    f.ws.run_action("thread_idea_add", &serde_json::json!({"title": "The tide"}))
        .unwrap();
    f.ws.run_action(
        "thread_promote",
        &serde_json::json!({"thread": "The tide", "opened_at": "1.1.1"}),
    )
    .unwrap();
    let mira =
        f.ws.save_entity(None, byron_studio::EntityKind::Character, "Mira", "")
            .unwrap();
    let fact =
        f.ws.save_fact(&FactInput {
            subject: mira,
            predicate: "arrives_by".into(),
            object: "the tide".into(),
            true_from: "1.1.1".into(),
            revealed_at: "1.1.1".into(),
            ..FactInput::default()
        })
        .unwrap();
    let snapshot = f.ws.snapshot().unwrap().clone();
    let thread = snapshot.threads[0].id.as_str().to_string();
    assert!(f.ws.open_scene(&f.s1));
    // "Saved one." — mark "Saved".
    f.ws.mark_selection_linked(0, 5, "foreshadow", "", Some(&thread), Some(&fact))
        .unwrap();
    let marker = f.ws.snapshot().unwrap().markers[0].clone();
    assert_eq!(marker.thread.map(|t| t.as_str().to_string()), Some(thread));
    assert_eq!(marker.fact.map(|x| x.as_str().to_string()), Some(fact));
}

/// CanonPanel "records an alias with known_until" and "edits an alias
/// keeping its id": a name can stop being used, and recording it again
/// changes it instead of adding another.
#[test]
fn a_name_can_stop_being_used_and_is_edited_in_place() {
    let (_dir, mut ws, mira, _, _) = reference_project();
    ws.record_alias_until(&mira, "the cadet", "1.1.1", "", "")
        .unwrap();
    ws.record_alias_until(&mira, "the cadet", "1.1.1", "1.3.1", "rank")
        .unwrap();
    let aliases: Vec<_> = ws
        .snapshot()
        .unwrap()
        .aliases
        .iter()
        .filter(|a| a.name == "the cadet")
        .cloned()
        .collect();
    assert_eq!(aliases.len(), 1, "recording the name again added another");
    assert_eq!(
        aliases[0].known_until.map(|p| p.to_string()).as_deref(),
        Some("1.3.1")
    );
    assert_eq!(aliases[0].register.as_deref(), Some("rank"));
}

/// DivergenceReview "compares again after a canon edit": the comparison on
/// show follows the fix-it's canon without pressing Compare.
#[test]
fn a_comparison_on_show_follows_a_canon_edit() {
    let (dir, mut ws, mira, rank, _) = reference_project();
    ws.fork_project(dir.path().join("fix.byron").to_str().unwrap(), "The Fix")
        .unwrap();
    ws.compare_divergences().unwrap();
    assert!(ws
        .divergences()
        .report
        .as_ref()
        .unwrap()
        .rows
        .iter()
        .all(|r| r.kind == "unchanged"));
    ws.save_fact(&FactInput {
        id: Some(rank.clone()),
        subject: mira,
        predicate: "rank".into(),
        object: "captain".into(),
        true_from: "1.1.1".into(),
        revealed_at: "1.1.1".into(),
        ..FactInput::default()
    })
    .unwrap();
    let row = ws
        .divergences()
        .report
        .as_ref()
        .unwrap()
        .rows
        .iter()
        .find(|r| r.fact == rank)
        .cloned()
        .unwrap();
    assert_eq!(row.kind, "changed");
}
