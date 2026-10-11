//! Durable unsaved-draft journal (#94). The journal is app-private data,
//! keyed by canonical project path + stable scene id, outside the project
//! folder, with exact text preservation and explicit confirm/discard.
//!
//! Cleanup is generation-based (coordinator review): every entry carries a
//! monotonic generation; record is compare-and-swap; confirm/discard clear
//! only the exact generation under the journal mutex, so a delayed or
//! stale write can never erase a newer unsaved draft.

use anyhow::Result;
use byron_studio::journal::{resolve_root, DraftJournal, Platform};
use std::fs;
use std::path::{Path, PathBuf};

fn journal_at(dir: &Path) -> DraftJournal {
    DraftJournal::open(dir.to_path_buf())
}

const UNICODE_DRAFT: &str = "東京 🌊\r\n  spaced  \ttab\n\n";
const EMPTY: &str = "";

#[test]
fn journal_record_and_read_preserve_exact_text() {
    let dir = tempfile::tempdir().unwrap();
    let journal = journal_at(dir.path());
    let project = dir.path().join("series.byron");
    fs::create_dir_all(&project).unwrap();

    // Empty, Unicode and whitespace drafts must round-trip byte-exact.
    let written = journal
        .record(&project, "sceneA", UNICODE_DRAFT, "base text", 0)
        .unwrap();
    assert_eq!(written.generation, 1);
    let record = journal
        .read(&project, "sceneA")
        .unwrap()
        .expect("journal entry recorded");
    assert_eq!(record.draft, UNICODE_DRAFT);
    assert_eq!(record.base_text, "base text");
    assert_eq!(record.scene_id, "sceneA");
    assert_eq!(record.version, 1);
    assert_eq!(record.generation, 1);
    assert!(record.updated_at > 0);

    // An emptied scene is still unsaved work: the empty draft (base moved)
    // must round-trip exactly so recovery restores emptiness, not old prose.
    let written = journal
        .record(&project, "sceneB", EMPTY, "previously saved", 0)
        .unwrap();
    assert_eq!(written.generation, 1);
    let record = journal.read(&project, "sceneB").unwrap().unwrap();
    assert_eq!(record.draft, EMPTY);
    assert_eq!(record.base_text, "previously saved");
}

#[test]
fn journal_record_overwrites_with_newest_draft_under_cas() {
    let dir = tempfile::tempdir().unwrap();
    let journal = journal_at(dir.path());
    let project = dir.path().join("series.byron");
    fs::create_dir_all(&project).unwrap();

    let first = journal
        .record(&project, "sceneA", "first", "base", 0)
        .unwrap();
    assert_eq!(first.generation, 1);
    // Newer typing during an in-flight save must be journaled over the old.
    let second = journal
        .record(&project, "sceneA", "second draft", "base", first.generation)
        .unwrap();
    assert_eq!(second.generation, 2);
    let record = journal.read(&project, "sceneA").unwrap().unwrap();
    assert_eq!(record.draft, "second draft");
    assert_eq!(record.generation, 2);
}

#[test]
fn journal_stale_out_of_order_record_is_refused_and_keeps_the_newer_entry() {
    let dir = tempfile::tempdir().unwrap();
    let journal = journal_at(dir.path());
    let project = dir.path().join("series.byron");
    fs::create_dir_all(&project).unwrap();

    journal
        .record(&project, "sceneA", "first", "base", 0)
        .unwrap();
    journal
        .record(&project, "sceneA", "second draft", "base", 1)
        .unwrap();
    // A delayed older write (stale expected generation) must be refused
    // instead of overwriting the newer unsaved draft.
    let error = journal
        .record(&project, "sceneA", "stale delayed write", "base", 1)
        .expect_err("stale record must be refused");
    assert!(
        error.to_string().to_lowercase().contains("conflict"),
        "unexpected error: {error}"
    );
    let record = journal.read(&project, "sceneA").unwrap().unwrap();
    assert_eq!(record.draft, "second draft");
    assert_eq!(record.generation, 2);
}

#[test]
fn journal_confirm_requires_the_exact_generation_not_text_equality() {
    let dir = tempfile::tempdir().unwrap();
    let journal = journal_at(dir.path());
    let project = dir.path().join("series.byron");
    fs::create_dir_all(&project).unwrap();

    // Two entries with the SAME draft text but different bases/generations.
    journal
        .record(&project, "sceneA", "same text", "old base", 0)
        .unwrap();
    journal
        .record(&project, "sceneA", "same text", "new base", 1)
        .unwrap();

    // A delayed confirmation of the older generation is refused even though
    // the draft text matches exactly.
    let cleared = journal.confirm(&project, "sceneA", "same text", 1).unwrap();
    assert!(
        !cleared,
        "same-text/older-generation confirm must not clear"
    );
    let record = journal.read(&project, "sceneA").unwrap().unwrap();
    assert_eq!(record.base_text, "new base");

    // The exact current generation with the confirmed text clears.
    let cleared = journal.confirm(&project, "sceneA", "same text", 2).unwrap();
    assert!(cleared);
    assert!(journal.read(&project, "sceneA").unwrap().is_none());

    // Confirming with no entry is a harmless no-op.
    let cleared = journal.confirm(&project, "sceneA", "same text", 2).unwrap();
    assert!(!cleared);
}

#[test]
fn journal_delayed_discard_of_a_replaced_entry_is_refused() {
    let dir = tempfile::tempdir().unwrap();
    let journal = journal_at(dir.path());
    let project = dir.path().join("series.byron");
    fs::create_dir_all(&project).unwrap();

    journal
        .record(&project, "sceneA", "first draft", "base", 0)
        .unwrap();
    journal
        .record(&project, "sceneA", "replacement draft", "base", 1)
        .unwrap();

    // A discard decided against the first entry must not delete the
    // replacement that was written after the decision was read.
    let removed = journal.discard(&project, "sceneA", 1).unwrap();
    assert!(
        !removed,
        "delayed discard of a replaced entry must be refused"
    );
    let record = journal.read(&project, "sceneA").unwrap().unwrap();
    assert_eq!(record.draft, "replacement draft");
    assert_eq!(record.generation, 2);

    // Discarding the exact current generation works.
    let removed = journal.discard(&project, "sceneA", 2).unwrap();
    assert!(removed);
    assert!(journal.read(&project, "sceneA").unwrap().is_none());
}

#[test]
fn journal_draft_equal_base_stale_write_does_not_delete_newer_entry() {
    let dir = tempfile::tempdir().unwrap();
    let journal = journal_at(dir.path());
    let project = dir.path().join("series.byron");
    fs::create_dir_all(&project).unwrap();

    journal
        .record(&project, "sceneA", "unsaved AB", "saved A", 0)
        .unwrap();
    journal
        .record(&project, "sceneA", "unsaved AB2", "saved A", 1)
        .unwrap();

    // An older "author reverted to the base" write with a stale generation
    // must NOT clear the newer unsaved entry.
    let error = journal
        .record(&project, "sceneA", "saved A", "saved A", 1)
        .expect_err("stale draft==base write must be refused");
    assert!(error.to_string().to_lowercase().contains("conflict"));
    let record = journal.read(&project, "sceneA").unwrap().unwrap();
    assert_eq!(record.draft, "unsaved AB2");

    // With the current generation the revert legitimately clears.
    journal
        .record(&project, "sceneA", "saved A", "saved A", 2)
        .unwrap();
    assert!(journal.read(&project, "sceneA").unwrap().is_none());
}

#[test]
fn journal_generations_never_reuse_after_delete() {
    let dir = tempfile::tempdir().unwrap();
    let journal = journal_at(dir.path());
    let project = dir.path().join("series.byron");
    fs::create_dir_all(&project).unwrap();

    journal
        .record(&project, "sceneA", "first", "base", 0)
        .unwrap();
    assert!(journal.discard(&project, "sceneA", 1).unwrap());
    // The next entry must not reuse generation 1, or a delayed confirm or
    // discard aimed at the deleted entry could match the new one.
    let next = journal
        .record(&project, "sceneA", "second", "base", 0)
        .unwrap();
    assert!(
        next.generation > 1,
        "generations must be monotonic per scene"
    );
    // The stale discard aimed at the deleted generation cannot remove it.
    let removed = journal.discard(&project, "sceneA", 1).unwrap();
    assert!(!removed);
    assert!(journal.read(&project, "sceneA").unwrap().is_some());
}

#[test]
fn journal_discard_removes_only_selected_entry() {
    let dir = tempfile::tempdir().unwrap();
    let journal = journal_at(dir.path());
    let project = dir.path().join("series.byron");
    fs::create_dir_all(&project).unwrap();

    let kept = journal
        .record(&project, "sceneA", "keep me", "base", 0)
        .unwrap();
    let dropped = journal
        .record(&project, "sceneB", "drop me", "base", 0)
        .unwrap();
    assert!(journal
        .discard(&project, "sceneB", dropped.generation)
        .unwrap());
    assert!(journal.read(&project, "sceneB").unwrap().is_none());
    let record = journal.read(&project, "sceneA").unwrap().unwrap();
    assert_eq!(record.draft, "keep me");
    // Discarding a missing entry with generation 0 is idempotent.
    assert!(!journal.discard(&project, "sceneB", 0).unwrap());
    let _ = kept;
}

#[test]
fn journal_entries_are_isolated_between_projects() {
    let dir = tempfile::tempdir().unwrap();
    let journal = journal_at(dir.path());
    let project_a = dir.path().join("a.byron");
    let project_b = dir.path().join("b.byron");
    fs::create_dir_all(&project_a).unwrap();
    fs::create_dir_all(&project_b).unwrap();

    let a = journal
        .record(&project_a, "sceneA", "draft for a", "base", 0)
        .unwrap();
    let b = journal
        .record(&project_b, "sceneA", "draft for b", "base", 0)
        .unwrap();

    // Same scene id in another project is a different record.
    let record = journal.read(&project_a, "sceneA").unwrap().unwrap();
    assert_eq!(record.draft, "draft for a");
    assert_eq!(
        record.project_path,
        project_a.canonicalize().unwrap().to_string_lossy()
    );

    // Confirm/discard in one project never touches the other.
    assert!(journal
        .confirm(&project_a, "sceneA", "draft for a", a.generation)
        .unwrap());
    assert!(journal.read(&project_b, "sceneA").unwrap().is_some());

    let again = journal
        .record(&project_a, "sceneA", "draft for a", "base", 0)
        .unwrap();
    assert!(journal.discard(&project_b, "sceneA", b.generation).unwrap());
    assert!(journal.read(&project_a, "sceneA").unwrap().is_some());
    assert!(journal.read(&project_b, "sceneA").unwrap().is_none());
    let _ = again;
}

#[test]
fn journal_rejects_unsafe_scene_ids() {
    let dir = tempfile::tempdir().unwrap();
    let journal = journal_at(dir.path());
    let project = dir.path().join("series.byron");
    fs::create_dir_all(&project).unwrap();

    for hostile in [
        "a/b",
        "..",
        ".",
        "",
        "   ",
        "a\\b",
        "scene\nid",
        "scene\u{0000}id",
        &"x".repeat(129),
    ] {
        let error = journal
            .record(&project, hostile, "draft", "base", 0)
            .err()
            .unwrap_or_else(|| panic!("scene id {hostile:?} must be rejected"));
        assert!(
            error.to_string().to_lowercase().contains("scene id"),
            "unexpected error for {hostile:?}: {error}"
        );
        assert!(journal.read(&project, hostile).is_err());
    }
    // A normal ULID-shaped id is fine.
    journal
        .record(&project, "01J00000000000000000000000", "ok", "base", 0)
        .unwrap();
}

#[test]
fn journal_validates_stored_identity_against_the_request() {
    let dir = tempfile::tempdir().unwrap();
    let journal = journal_at(dir.path());
    let project_a = dir.path().join("a.byron");
    let project_b = dir.path().join("b.byron");
    fs::create_dir_all(&project_a).unwrap();
    fs::create_dir_all(&project_b).unwrap();
    let a_canonical = project_a
        .canonicalize()
        .unwrap()
        .to_string_lossy()
        .into_owned();

    journal
        .record(&project_a, "sceneA", "draft for a", "base", 0)
        .unwrap();

    // Simulate an FNV collision or corruption: project B's directory holds
    // an entry whose stored identity is project A's.
    let collision_dir = journal.test_entry_dir(&project_b);
    fs::create_dir_all(&collision_dir).unwrap();
    let collided = format!(
        "{{\"version\":1,\"project_path\":\"{a_canonical}\",\"scene_id\":\"sceneA\",\"draft\":\"secret of a\",\"base_text\":\"base\",\"updated_at\":1,\"generation\":1}}"
    );
    fs::write(collision_dir.join("sceneA.json"), collided).unwrap();

    // Project B must never see, overwrite, confirm or discard it.
    assert!(journal.read(&project_b, "sceneA").is_err());
    assert!(
        journal
            .record(&project_b, "sceneA", "b draft", "base", 1)
            .is_err(),
        "a collided entry must not be replaceable"
    );
    assert!(journal
        .confirm(&project_b, "sceneA", "secret of a", 1)
        .is_err());
    assert!(journal.discard(&project_b, "sceneA", 1).is_err());
    let listed = journal.list(&project_b).unwrap();
    assert!(
        listed.iter().all(|s| s.scene_id != "sceneA"),
        "a collided entry must not be listed for another project"
    );
    // Project A's own data is untouched.
    let record = journal.read(&project_a, "sceneA").unwrap().unwrap();
    assert_eq!(record.draft, "draft for a");
}

#[test]
fn journal_list_scopes_to_one_project() {
    let dir = tempfile::tempdir().unwrap();
    let journal = journal_at(dir.path());
    let project_a = dir.path().join("a.byron");
    let project_b = dir.path().join("b.byron");
    fs::create_dir_all(&project_a).unwrap();
    fs::create_dir_all(&project_b).unwrap();

    journal
        .record(&project_a, "scene1", "one two three", "base", 0)
        .unwrap();
    journal
        .record(&project_a, "scene2", "四", "base", 0)
        .unwrap();
    journal
        .record(&project_b, "scene3", "other project", "base", 0)
        .unwrap();

    let mut summaries = journal.list(&project_a).unwrap();
    summaries.sort_by(|a, b| a.scene_id.cmp(&b.scene_id));
    assert_eq!(summaries.len(), 2);
    assert_eq!(summaries[0].scene_id, "scene1");
    assert_eq!(summaries[0].draft_bytes, "one two three".len());
    assert_eq!(summaries[1].scene_id, "scene2");
    assert!(summaries.iter().all(|s| s.scene_id != "scene3"));

    // A project without pending drafts lists nothing.
    let project_c = dir.path().join("c.byron");
    fs::create_dir_all(&project_c).unwrap();
    assert!(journal.list(&project_c).unwrap().is_empty());
}

#[test]
fn journal_root_resolution_never_falls_back_to_temp() {
    // XDG wins on Linux.
    let root = resolve_root(Platform::Linux, Some("/xdg/data"), Some("/home/a"), None).unwrap();
    assert_eq!(root, PathBuf::from("/xdg/data/byron/drafts"));
    // HOME fallback when XDG is unset.
    let root = resolve_root(Platform::Linux, None, Some("/home/a"), None).unwrap();
    assert_eq!(root, PathBuf::from("/home/a/.local/share/byron/drafts"));
    // Empty strings are treated as unset, not as writable roots.
    let root = resolve_root(Platform::Linux, Some("  "), Some("/home/a"), None).unwrap();
    assert_eq!(root, PathBuf::from("/home/a/.local/share/byron/drafts"));
    // Other platforms resolve their documented app-data roots.
    let root = resolve_root(Platform::MacOs, None, Some("/home/a"), None).unwrap();
    assert_eq!(
        root,
        PathBuf::from("/home/a")
            .join("Library")
            .join("Application Support")
            .join("byron")
            .join("drafts")
    );
    let root = resolve_root(Platform::Windows, None, None, Some("C:\\Data")).unwrap();
    assert_eq!(root, PathBuf::from("C:\\Data").join("byron").join("drafts"));
    // No durable location at all: explicit error, never a temp directory.
    let error = resolve_root(Platform::Linux, None, None, None).unwrap_err();
    assert!(error.to_string().to_lowercase().contains("unavailable"));
}

#[test]
fn journal_default_root_resolves_on_this_platform() {
    let root = byron_studio::journal::default_root().expect("durable data dir on this machine");
    assert!(root.ends_with(Path::new("byron/drafts")));
}

#[test]
fn journal_survives_actual_process_restart() {
    // Child half: invoked as a fresh process by the parent branch below.
    if let Ok(root) = std::env::var("BYRON_JOURNAL_CHILD_ROOT") {
        let journal = DraftJournal::open(PathBuf::from(root));
        journal
            .record(
                Path::new("/restart-proj"),
                "sceneX",
                "typed in a child process 東京 \t\n",
                "base",
                0,
            )
            .unwrap();
        return;
    }
    let dir = tempfile::tempdir().unwrap();
    let exe = std::env::current_exe().unwrap();
    let status = std::process::Command::new(exe)
        .args([
            "--exact",
            "journal_survives_actual_process_restart",
            "--nocapture",
        ])
        .env("BYRON_JOURNAL_CHILD_ROOT", dir.path())
        .status()
        .expect("spawn test binary as a child process");
    assert!(status.success(), "child process must exit cleanly");

    // Parent half: a brand-new journal instance over the same storage root
    // is the post-restart state; the exact text must still be there.
    let journal = journal_at(dir.path());
    let record = journal
        .read(Path::new("/restart-proj"), "sceneX")
        .unwrap()
        .expect("journal entry survives an actual process restart");
    assert_eq!(record.draft, "typed in a child process 東京 \t\n");
    assert_eq!(record.base_text, "base");
    // The restarted process continues the generation sequence safely.
    let next = journal
        .record(
            Path::new("/restart-proj"),
            "sceneX",
            "typed after restart",
            "base",
            record.generation,
        )
        .unwrap();
    assert!(next.generation > record.generation);
}

#[test]
fn corrupt_generation_metadata_never_reuses_an_old_cleanup_token() {
    for malformed in [true, false] {
        let dir = tempfile::tempdir().unwrap();
        let journal = journal_at(dir.path());
        let project = dir.path().join("project.byron");
        let first = journal
            .record(&project, "scene-safe", "old draft", "base", 0)
            .unwrap();
        assert!(journal
            .discard(&project, "scene-safe", first.generation)
            .unwrap());
        let watermark = journal.test_entry_dir(&project).join("scene-safe.gen");
        if malformed {
            fs::write(&watermark, "not a generation").unwrap();
        } else {
            fs::remove_file(&watermark).unwrap();
            fs::create_dir(&watermark).unwrap();
        }
        let result = journal.record(&project, "scene-safe", "new draft", "base", 0);
        assert!(
            result.is_err(),
            "invalid/unreadable persisted generation must be visible, never reset and reuse {}",
            first.generation
        );
        assert!(journal.read(&project, "scene-safe").unwrap().is_none());
        if malformed {
            assert_eq!(fs::read_to_string(&watermark).unwrap(), "not a generation");
        } else {
            assert!(watermark.is_dir());
        }
    }
}

/// Builds the failure-sequence state the durable watermark exists for: the
/// high-water mark has advanced past a stored entry's generation (exactly
/// what a crash between the durable watermark write and the entry rename
/// leaves behind, with the older entry file recovered from the surviving
/// bytes). Returns the journal, the project path and the saved older entry.
fn watermark_ahead_of_entry(dir: &Path, scene: &str) -> (DraftJournal, PathBuf) {
    let journal = journal_at(dir);
    let project = dir.join("project.byron");
    let entry_path = journal
        .test_entry_dir(&project)
        .join(format!("{scene}.json"));
    let first = journal
        .record(&project, scene, "older draft", "base", 0)
        .unwrap();
    assert_eq!(first.generation, 1);
    let older_entry = fs::read(&entry_path).unwrap();
    let second = journal
        .record(&project, scene, "newer draft", "base", first.generation)
        .unwrap();
    assert_eq!(second.generation, 2);
    assert!(journal.discard(&project, scene, second.generation).unwrap());
    // The durable watermark now reads 3 while no entry exists.
    // Crash/backup state: the older entry file is back, watermark still 3.
    fs::write(&entry_path, older_entry).unwrap();
    (journal, project)
}

fn watermark_of(journal: &DraftJournal, project: &Path, scene: &str) -> u64 {
    let path = journal.test_entry_dir(project).join(format!("{scene}.gen"));
    fs::read_to_string(&path)
        .unwrap_or_else(|_| panic!("watermark {} must be readable", path.display()))
        .trim()
        .parse()
        .unwrap()
}

#[test]
fn clear_paths_never_rewind_the_durable_generation_watermark() {
    // discard (clear path 1): the stored entry is generation 1, the durable
    // mark is 3. Writing stored+1 would rewind the mark to 2 and let a new
    // entry reuse the retired generation 3 — which an older cleanup token
    // may already target.
    let dir = tempfile::tempdir().unwrap();
    let (journal, project) = watermark_ahead_of_entry(dir.path(), "scene-wm");
    let removed = journal.discard(&project, "scene-wm", 1).unwrap();
    assert!(removed);
    assert!(
        watermark_of(&journal, &project, "scene-wm") >= 3,
        "a clear path must never rewind the durable watermark (discard)"
    );
    let next = journal
        .record(&project, "scene-wm", "fresh draft", "base", 0)
        .unwrap();
    assert!(
        next.generation > 3,
        "no retired generation may be reused after a clear-path watermark rewind"
    );

    // confirm (clear path 2): same failure-sequence state.
    let dir = tempfile::tempdir().unwrap();
    let (journal, project) = watermark_ahead_of_entry(dir.path(), "scene-wm");
    let confirmed = journal
        .confirm(&project, "scene-wm", "older draft", 1)
        .unwrap();
    assert!(confirmed);
    assert!(
        watermark_of(&journal, &project, "scene-wm") >= 3,
        "a clear path must never rewind the durable watermark (confirm)"
    );

    // record's draft==base clear (clear path 3): same state; the caller
    // confirms the scene now equals the saved base.
    let dir = tempfile::tempdir().unwrap();
    let (journal, project) = watermark_ahead_of_entry(dir.path(), "scene-wm");
    let cleared = journal
        .record(&project, "scene-wm", "older draft", "older draft", 1)
        .unwrap();
    assert_eq!(cleared.generation, 0);
    assert!(
        watermark_of(&journal, &project, "scene-wm") >= 3,
        "a clear path must never rewind the durable watermark (record clear)"
    );
    let next = journal
        .record(&project, "scene-wm", "fresh draft", "base", 0)
        .unwrap();
    assert!(
        next.generation > 3,
        "no retired generation may be reused after a record-clear watermark rewind"
    );
}

#[test]
fn clear_paths_refuse_to_run_when_the_durable_watermark_is_unreadable() {
    // A clear path must surface a read/parse failure of the durable
    // watermark instead of proceeding with a rewound mark; entry and files
    // stay untouched.
    for clear in ["discard", "confirm", "record-clear"] {
        let dir = tempfile::tempdir().unwrap();
        let (journal, project) = watermark_ahead_of_entry(dir.path(), "scene-wm");
        let watermark = journal.test_entry_dir(&project).join("scene-wm.gen");
        fs::write(&watermark, "not a generation").unwrap();
        let result: Result<bool> = match clear {
            "discard" => journal.discard(&project, "scene-wm", 1),
            "confirm" => journal.confirm(&project, "scene-wm", "older draft", 1),
            _ => journal
                .record(&project, "scene-wm", "older draft", "older draft", 1)
                .map(|record| record.generation == 0),
        };
        assert!(
            result.is_err(),
            "{clear} must refuse to run when the durable watermark is unreadable"
        );
        assert_eq!(
            fs::read_to_string(&watermark).unwrap(),
            "not a generation",
            "{clear} must leave the failing watermark file untouched"
        );
        let stored = journal.read(&project, "scene-wm").unwrap();
        assert!(stored.is_some(), "{clear} must leave the entry untouched");
    }
}
