//! Divergence comparison and decision recording (issue #95).
//!
//! A fix-it fork must be comparable against its recorded reference source
//! without ever mutating the source, and the author must be able to record
//! an explicit reason for each intentional divergence against the exact
//! compared versions. Decisions ride the Author-only review lane, so they
//! survive reopen, fork and Author archive roundtrips while never leaking
//! into Reader/Translator kits.

use byron_core::model::{Confidence, EntityKind, FactObject, Provenance};
use byron_formats::{export_series, import_series};
use byron_studio::*;
use std::path::{Path, PathBuf};

fn pos(book: u16, chapter: u32, scene: u16) -> Position {
    Position::new(book, chapter, scene)
}

fn entity(id: &str, name: &str) -> Entity {
    Entity {
        id: EntityId::from_string(id),
        kind: EntityKind::Character,
        canonical: name.into(),
        notes: String::new(),
    }
}

fn fact(id: &str, subject: &str, predicate: &str, literal: &str, revealed: Position) -> Fact {
    Fact {
        id: FactId::from_string(id),
        subject: EntityId::from_string(subject),
        predicate: predicate.into(),
        object: FactObject::Literal(literal.into()),
        true_from: revealed,
        true_until: None,
        revealed_at: revealed,
        known_by: vec![],
        provenance: Provenance::Imported {
            source: "Reference transcript".into(),
        },
        confidence: Confidence::Asserted,
        note: String::new(),
        when: None,
    }
}

/// A reference project with three facts and one scene. Returns the project
/// and the scene id.
fn seed_reference(path: &Path) -> (StudioProject, String) {
    let project = StudioProject::create(path, "Reference Canon", "reference").unwrap();
    project.upsert_entity(entity("ent-mara", "Mara")).unwrap();
    project.upsert_entity(entity("ent-idris", "Idris")).unwrap();
    project
        .upsert_fact(fact(
            "fact-status",
            "ent-mara",
            "status",
            "missing",
            pos(1, 1, 0),
        ))
        .unwrap();
    project
        .upsert_fact(fact(
            "fact-base",
            "ent-mara",
            "stationed_at",
            "Selma Base",
            pos(1, 2, 0),
        ))
        .unwrap();
    project
        .upsert_fact(fact(
            "fact-ship",
            "ent-idris",
            "flies",
            "CFA-44",
            pos(1, 3, 0),
        ))
        .unwrap();
    let snapshot = project.create_scene("Briefing", "1.1.1").unwrap();
    let scene_id = snapshot.scenes[0].id.clone();
    let snapshot = project
        .save_scene(&scene_id, "The pilot is missing.\n\nSecond paragraph.")
        .unwrap();
    assert_eq!(
        snapshot.scenes[0].text,
        "The pilot is missing.\n\nSecond paragraph."
    );
    (project, scene_id)
}

/// Fork the reference and diverge: one changed fact, one added fact, one
/// deleted fact, one untouched fact.
fn forked_fixit(reference: &StudioProject, fork_path: &Path) -> StudioProject {
    let fixit = reference.fork_to(fork_path, "Fix-it").unwrap();
    assert_eq!(fixit.snapshot().unwrap().project.kind, "fix_it");
    fixit
        .upsert_fact(fact(
            "fact-status",
            "ent-mara",
            "status",
            "rescued",
            pos(1, 1, 0),
        ))
        .unwrap();
    fixit
        .upsert_fact(fact(
            "fact-future",
            "ent-mara",
            "escapes_to",
            "North Point",
            pos(2, 1, 0),
        ))
        .unwrap();
    fixit
        .store()
        .delete_fact(&FactId::from_string("fact-base"))
        .unwrap();
    fixit
}

fn row<'a>(report: &'a DivergenceReport, fact_id: &str) -> &'a DivergenceRow {
    report
        .rows
        .iter()
        .find(|r| r.fact_id == fact_id)
        .unwrap_or_else(|| panic!("row {fact_id} missing in report"))
}

/// A decision input taken verbatim from a comparison row: the exact version
/// tokens plus the compared source identity and canonical working path.
fn decision(
    report: &DivergenceReport,
    fact_id: &str,
    status: &str,
    reason: &str,
) -> DivergenceDecisionInput {
    let r = row(report, fact_id);
    DivergenceDecisionInput {
        fact_id: fact_id.into(),
        status: status.into(),
        reason: reason.into(),
        source_version: r.source_version.clone(),
        working_version: r.working_version.clone(),
        source_path: report.source_path.clone(),
        working_path: report.working_path.clone(),
    }
}

#[test]
fn comparison_reports_unchanged_added_removed_changed_rows_with_exact_facts() {
    let d = tempfile::tempdir().unwrap();
    let (reference, _) = seed_reference(&d.path().join("reference.byron"));
    let fixit = forked_fixit(&reference, &d.path().join("fixit.byron"));

    let report = fixit.compare_source_divergences().unwrap();
    assert_eq!(report.working_path, fixit.path().to_string_lossy());
    assert_eq!(
        Path::new(&report.source_path),
        reference.path(),
        "source path must be the fork's recorded reference"
    );
    assert_eq!(report.source_title, "Reference Canon");

    assert_eq!(row(&report, "fact-ship").kind, DivergenceKind::Unchanged);
    assert_eq!(row(&report, "fact-future").kind, DivergenceKind::Added);
    assert_eq!(row(&report, "fact-base").kind, DivergenceKind::Removed);
    assert_eq!(row(&report, "fact-status").kind, DivergenceKind::Changed);

    let changed = row(&report, "fact-status");
    let source = changed.source.as_ref().expect("source side of changed row");
    let working = changed
        .working
        .as_ref()
        .expect("working side of changed row");
    assert_eq!(
        source.object,
        FactObject::Literal("missing".into()),
        "source side keeps reference content"
    );
    assert_eq!(working.object, FactObject::Literal("rescued".into()));
    assert!(
        changed.source_version.is_some() && changed.working_version.is_some(),
        "each side carries its exact version token"
    );
    assert_ne!(
        changed.source_version.as_ref().unwrap(),
        changed.working_version.as_ref().unwrap()
    );

    let removed = row(&report, "fact-base");
    assert!(removed.source.is_some() && removed.working.is_none());
    let added = row(&report, "fact-future");
    assert!(added.source.is_none() && added.working.is_some());
    // Every row starts without a decision.
    assert!(report.rows.iter().all(|r| r.decision.is_none()));
}

#[test]
fn comparison_and_recording_leave_source_bytes_manifest_and_canon_untouched() {
    let d = tempfile::tempdir().unwrap();
    let (reference, _) = seed_reference(&d.path().join("reference.byron"));
    let source_root = reference.path().to_path_buf();
    let fixit = forked_fixit(&reference, &d.path().join("fixit.byron"));

    let db_before = std::fs::read(source_root.join("canon.db")).unwrap();
    let manifest_before = std::fs::read(source_root.join("byron.json")).unwrap();

    let report = fixit.compare_source_divergences().unwrap();
    fixit
        .record_divergence_decision(&decision(
            &report,
            "fact-status",
            "accepted",
            "Intentional rescue arc; reference stays canon for the parallel fic.",
        ))
        .unwrap();

    assert_eq!(
        std::fs::read(source_root.join("canon.db")).unwrap(),
        db_before,
        "comparison/recording mutated the source database bytes"
    );
    assert_eq!(
        std::fs::read(source_root.join("byron.json")).unwrap(),
        manifest_before,
        "comparison/recording mutated the source manifest"
    );

    // Logical source state intact: same facts, same scene prose.
    let reopened = StudioProject::open(&source_root).unwrap();
    let snapshot = reopened.snapshot().unwrap();
    assert_eq!(snapshot.facts.len(), 3);
    let status = snapshot
        .facts
        .iter()
        .find(|f| f.id.0 == "fact-status")
        .unwrap();
    assert_eq!(status.object, FactObject::Literal("missing".into()));
    assert_eq!(
        snapshot.scenes[0].text,
        "The pilot is missing.\n\nSecond paragraph."
    );
}

#[test]
fn recorded_decision_links_reason_status_and_exact_versions() {
    let d = tempfile::tempdir().unwrap();
    let (reference, _) = seed_reference(&d.path().join("reference.byron"));
    let fixit = forked_fixit(&reference, &d.path().join("fixit.byron"));

    let report = fixit.compare_source_divergences().unwrap();
    let changed = row(&report, "fact-status").clone();
    let input = decision(
        &report,
        "fact-status",
        "accepted",
        "Intentional rescue arc.",
    );
    let report = fixit.record_divergence_decision(&input).unwrap();

    let recorded = row(&report, "fact-status")
        .decision
        .as_ref()
        .expect("decision attached to the row");
    assert_eq!(recorded.status, "accepted");
    assert_eq!(recorded.reason, "Intentional rescue arc.");
    assert!(!recorded.stale);
    assert_eq!(recorded.source_version, changed.source_version);
    assert_eq!(recorded.working_version, changed.working_version);
    assert!(recorded.id.starts_with("divergence:fact-status"));
    // The recorded decision carries the exact compared source/working
    // identities, not just versions.
    assert_eq!(recorded.source_path, report.source_path);
    assert_eq!(recorded.working_path, report.working_path);

    // Re-recording with a new reason updates the same explicit record.
    let updated = DivergenceDecisionInput {
        reason: "Reason refined after rereading the reference.".into(),
        status: "rejected".into(),
        ..input
    };
    let report = fixit.record_divergence_decision(&updated).unwrap();
    let recorded = row(&report, "fact-status").decision.as_ref().unwrap();
    assert_eq!(recorded.status, "rejected");
    assert_eq!(
        recorded.reason,
        "Reason refined after rereading the reference."
    );
    assert_eq!(recorded.source_path, report.source_path);
    assert_eq!(recorded.working_path, report.working_path);
    assert_eq!(fixit.divergence_decisions().unwrap().len(), 1);
}

#[test]
fn recording_rejects_stale_source_versions_and_reports_recompare() {
    let d = tempfile::tempdir().unwrap();
    let (reference, _) = seed_reference(&d.path().join("reference.byron"));
    let source_root = reference.path().to_path_buf();
    let fixit = forked_fixit(&reference, &d.path().join("fixit.byron"));

    let report = fixit.compare_source_divergences().unwrap();
    let input = decision(
        &report,
        "fact-status",
        "accepted",
        "Intentional rescue arc.",
    );

    // The reference canon itself moves on (an actively edited reference).
    drop(reference);
    let source = StudioProject::open(&source_root).unwrap();
    source
        .upsert_fact(fact(
            "fact-status",
            "ent-mara",
            "status",
            "missing, presumed dead",
            pos(1, 1, 0),
        ))
        .unwrap();
    drop(source);

    let Err(error) = fixit.record_divergence_decision(&input) else {
        panic!("stale source version must be rejected");
    };
    let message = error.to_string();
    assert!(
        message.contains("changed since") && message.contains("compare"),
        "error must direct the author to re-compare, got: {message}"
    );
    // Nothing was recorded.
    assert!(fixit.divergence_decisions().unwrap().is_empty());
}

#[test]
fn recording_rejects_stale_working_versions() {
    let d = tempfile::tempdir().unwrap();
    let (reference, _) = seed_reference(&d.path().join("reference.byron"));
    let fixit = forked_fixit(&reference, &d.path().join("fixit.byron"));

    let report = fixit.compare_source_divergences().unwrap();
    let input = decision(
        &report,
        "fact-status",
        "accepted",
        "Intentional rescue arc.",
    );

    // The working fact changes after the comparison was taken.
    fixit
        .upsert_fact(fact(
            "fact-status",
            "ent-mara",
            "status",
            "rescued at dawn",
            pos(1, 1, 0),
        ))
        .unwrap();

    let Err(error) = fixit.record_divergence_decision(&input) else {
        panic!("stale working version must be rejected");
    };
    assert!(error.to_string().contains("changed since"));
    assert!(fixit.divergence_decisions().unwrap().is_empty());
}

#[test]
fn comparison_flags_recorded_decisions_stale_after_drift() {
    let d = tempfile::tempdir().unwrap();
    let (reference, _) = seed_reference(&d.path().join("reference.byron"));
    let fixit = forked_fixit(&reference, &d.path().join("fixit.byron"));

    let report = fixit.compare_source_divergences().unwrap();
    fixit
        .record_divergence_decision(&decision(
            &report,
            "fact-status",
            "accepted",
            "Intentional rescue arc.",
        ))
        .unwrap();

    // Working canon moves on: the recorded decision no longer matches.
    fixit
        .upsert_fact(fact(
            "fact-status",
            "ent-mara",
            "status",
            "rescued at dawn",
            pos(1, 1, 0),
        ))
        .unwrap();

    let report = fixit.compare_source_divergences().unwrap();
    let recorded = row(&report, "fact-status").decision.as_ref().unwrap();
    assert!(recorded.stale, "drifted versions must surface as stale");
    assert_eq!(recorded.status, "accepted");
}

#[test]
fn recording_rejects_a_wrong_working_project_path() {
    let d = tempfile::tempdir().unwrap();
    let (reference, _) = seed_reference(&d.path().join("reference.byron"));
    let fixit = forked_fixit(&reference, &d.path().join("fixit.byron"));
    let other = StudioProject::create(&d.path().join("other.byron"), "Other", "original").unwrap();

    let report = fixit.compare_source_divergences().unwrap();
    let Err(error) = fixit.record_divergence_decision(&DivergenceDecisionInput {
        working_path: other.path().to_string_lossy().into(),
        ..decision(
            &report,
            "fact-status",
            "accepted",
            "Intentional rescue arc.",
        )
    }) else {
        panic!("decision naming another project must be rejected");
    };
    let message = error.to_string();
    assert!(
        message.contains("open project") && message.contains("reload"),
        "error must ask for a reload against the open project, got: {message}"
    );
    assert!(fixit.divergence_decisions().unwrap().is_empty());
}

#[test]
fn recording_requires_a_reason_and_an_actual_divergence() {
    let d = tempfile::tempdir().unwrap();
    let (reference, _) = seed_reference(&d.path().join("reference.byron"));
    let fixit = forked_fixit(&reference, &d.path().join("fixit.byron"));

    let report = fixit.compare_source_divergences().unwrap();

    let Err(empty_reason) =
        fixit.record_divergence_decision(&decision(&report, "fact-ship", "accepted", "   "))
    else {
        panic!("an empty reason must be rejected");
    };
    assert!(empty_reason.to_string().contains("reason"));

    // The unchanged row carries no divergence to record at all.
    let Err(no_divergence) = fixit.record_divergence_decision(&decision(
        &report,
        "fact-ship",
        "accepted",
        "Same as reference",
    )) else {
        panic!("recording against an unchanged row must be rejected");
    };
    assert!(no_divergence.to_string().contains("no divergence"));
    assert!(fixit.divergence_decisions().unwrap().is_empty());
}

#[test]
fn missing_or_moved_source_errors_actionably_and_working_prose_survives() {
    let d = tempfile::tempdir().unwrap();
    let (reference, scene_id) = seed_reference(&d.path().join("reference.byron"));
    let source_root = reference.path().to_path_buf();
    let fixit = forked_fixit(&reference, &d.path().join("fixit.byron"));
    drop(reference);

    let moved = d.path().join("reference-moved.byron");
    std::fs::rename(&source_root, &moved).unwrap();

    let Err(error) = fixit.compare_source_divergences() else {
        panic!("missing source must be an error");
    };
    let message = error.to_string();
    assert!(
        message.contains(&source_root.to_string_lossy().to_string())
            && (message.contains("missing") || message.contains("moved")),
        "error must name the missing source path, got: {message}"
    );

    // Working project and prose remain fully usable.
    let snapshot = fixit
        .save_scene(&scene_id, "Rewritten while the source is away.")
        .unwrap();
    assert_eq!(
        snapshot.scenes[0].text,
        "Rewritten while the source is away."
    );
    let snapshot = fixit.snapshot().unwrap();
    assert_eq!(snapshot.project.kind, "fix_it");
    assert_eq!(snapshot.facts.len(), 3);
}

#[test]
fn source_path_resolving_to_the_working_project_is_rejected() {
    let d = tempfile::tempdir().unwrap();
    let (reference, _) = seed_reference(&d.path().join("reference.byron"));
    let fixit_path = d.path().join("fixit.byron");
    let fixit = forked_fixit(&reference, &fixit_path);
    drop(reference);

    // Simulate corrupted metadata: the fork names itself as its source.
    let manifest_path = fixit_path.join("byron.json");
    let mut manifest: serde_json::Value =
        serde_json::from_slice(&std::fs::read(&manifest_path).unwrap()).unwrap();
    manifest["source_path"] = serde_json::Value::String(fixit.path().to_string_lossy().into());
    std::fs::write(&manifest_path, serde_json::to_vec(&manifest).unwrap()).unwrap();

    let reopened = StudioProject::open(&fixit_path).unwrap();
    let Err(error) = reopened.compare_source_divergences() else {
        panic!("self-referential source must be rejected");
    };
    assert!(
        error.to_string().contains("working project"),
        "error must identify the self-reference, got: {error}"
    );
}

#[test]
fn non_fix_it_project_reports_missing_reference_actionably() {
    let d = tempfile::tempdir().unwrap();
    let project =
        StudioProject::create(&d.path().join("original.byron"), "Original", "original").unwrap();
    let Err(error) = project.compare_source_divergences() else {
        panic!("projects without a recorded source cannot compare");
    };
    let message = error.to_string();
    assert!(
        message.contains("reference source") && message.contains("fix-it"),
        "error must explain that only fix-it forks track a source, got: {message}"
    );
}

#[test]
fn decision_survives_reopen_fork_and_author_archive_roundtrip_and_stays_out_of_kits() {
    let d = tempfile::tempdir().unwrap();
    let (reference, _) = seed_reference(&d.path().join("reference.byron"));
    let fixit_path = d.path().join("fixit.byron");
    let fixit = forked_fixit(&reference, &d.path().join("fixit.byron"));
    let reason = "Intentional rescue arc; keep the reference intact.";

    let report = fixit.compare_source_divergences().unwrap();
    fixit
        .record_divergence_decision(&decision(&report, "fact-status", "accepted", reason))
        .unwrap();

    // Reopen: the decision is still there and still current.
    drop(fixit);
    let reopened = StudioProject::open(&fixit_path).unwrap();
    let decisions = reopened.divergence_decisions().unwrap();
    assert_eq!(decisions.len(), 1);
    assert_eq!(decisions[0].reason, reason);
    assert_eq!(decisions[0].status, "accepted");
    let report = reopened.compare_source_divergences().unwrap();
    let recorded = row(&report, "fact-status").decision.as_ref().unwrap();
    assert!(!recorded.stale);

    // Fork the fix-it: decisions ride along in the copied store.
    let fork2 = reopened
        .fork_to(&d.path().join("fixit-2.byron"), "Fix-it two")
        .unwrap();
    assert_eq!(fork2.divergence_decisions().unwrap().len(), 1);

    // Author archive roundtrip: decisions are part of the private lanes.
    let archive = d.path().join("author-archive.byron");
    export_series(reopened.store(), &Scope::Author, &archive).unwrap();
    let archive_bytes = std::fs::read(archive.join("review/proposals.jsonl")).unwrap();
    let archive_text = String::from_utf8(archive_bytes).unwrap();
    assert!(
        archive_text.contains(reason),
        "author archive must carry the recorded decision"
    );

    let fresh =
        StudioProject::create(&d.path().join("restored.byron"), "Restored", "fix_it").unwrap();
    import_series(fresh.store(), &archive).unwrap();
    let restored = fresh.divergence_decisions().unwrap();
    assert_eq!(restored.len(), 1, "archive import restores decisions");
    assert_eq!(restored[0].id, decisions[0].id);
    assert_eq!(restored[0].reason, reason);

    // Privacy: the decision never leaves Author scope.
    assert!(fresh
        .store()
        .proposal_records(&Scope::Reader { upto: pos(9, 9, 9) })
        .unwrap()
        .is_empty());
    let kit = d.path().join("translator-kit.byron");
    export_series(
        reopened.store(),
        &Scope::Translator {
            upto: pos(9, 9, 9),
            redact: Default::default(),
        },
        &kit,
    )
    .unwrap();
    for entry in walk_files(&kit) {
        let text = String::from_utf8_lossy(&std::fs::read(&entry).unwrap()).into_owned();
        assert!(
            !text.contains(reason),
            "kit file {} leaks the divergence decision",
            entry.display()
        );
        assert!(
            !text.contains("divergence_decision"),
            "kit file {} leaks the decision record kind",
            entry.display()
        );
        // Source/working identities bound into the decision are equally
        // Author-private.
        assert!(
            !text.contains(&decisions[0].source_path),
            "kit file {} leaks the recorded source identity",
            entry.display()
        );
        assert!(
            !text.contains(&decisions[0].working_path),
            "kit file {} leaks the recorded working identity",
            entry.display()
        );
    }
}

/// Forking a fix-it retargets its immediate source to the parent working
/// project. A decision copied down the fork must stay durable history but be
/// stale for the new reference — even when the fact tokens coincide exactly —
/// and must never be reinterpreted against a different reference.
#[test]
fn fork_of_fixit_marks_copied_decision_stale_for_its_new_reference() {
    let d = tempfile::tempdir().unwrap();
    let (reference, _) = seed_reference(&d.path().join("reference.byron"));
    let reference_path = reference.path().to_string_lossy().to_string();
    let fixit1_path = d.path().join("fixit1.byron");
    let fixit1 = forked_fixit(&reference, &fixit1_path);

    // F1 records an accepted decision against R for the changed status fact.
    let report = fixit1.compare_source_divergences().unwrap();
    assert_eq!(report.source_path, reference_path);
    fixit1
        .record_divergence_decision(&decision(
            &report,
            "fact-status",
            "accepted",
            "F1 rescue arc against the original reference.",
        ))
        .unwrap();

    // F1 reverts its fact back to the reference value...
    fixit1
        .upsert_fact(fact(
            "fact-status",
            "ent-mara",
            "status",
            "missing",
            pos(1, 1, 0),
        ))
        .unwrap();

    // ...and F2 forks the fix-it: its immediate reference is F1, not R.
    let fixit2 = fixit1
        .fork_to(&d.path().join("fixit2.byron"), "Fix-it two")
        .unwrap();
    assert_eq!(
        fixit2.snapshot().unwrap().project.source_path,
        Some(fixit1.path().to_string_lossy().into()),
        "the fork's recorded source is its parent fix-it"
    );

    // F2 re-applies the same edit F1 originally made: the compared fact
    // tokens now coincide exactly with the copied decision's versions.
    fixit2
        .upsert_fact(fact(
            "fact-status",
            "ent-mara",
            "status",
            "rescued",
            pos(1, 1, 0),
        ))
        .unwrap();

    let report = fixit2.compare_source_divergences().unwrap();
    assert_eq!(
        report.source_path,
        fixit1.path().to_string_lossy(),
        "F2 compares against F1, its own recorded reference"
    );
    let copied = row(&report, "fact-status")
        .decision
        .as_ref()
        .expect("copied decision is attached as durable history");
    assert_eq!(
        copied.reason,
        "F1 rescue arc against the original reference."
    );
    assert_eq!(
        copied.source_path, reference_path,
        "the copied decision keeps the reference it was recorded against"
    );
    assert_eq!(
        copied.working_path,
        fixit1.path().to_string_lossy(),
        "the copied decision keeps its originating working project"
    );
    assert!(
        copied.stale,
        "equal fact tokens on a different reference must not present the \
         copied decision as current"
    );

    // The durable history is also what divergence_decisions reports.
    let decisions = fixit2.divergence_decisions().unwrap();
    assert_eq!(decisions.len(), 1);
    assert_eq!(decisions[0].source_path, reference_path);
    assert_eq!(decisions[0].working_path, fixit1.path().to_string_lossy());

    // Recording in F2 while claiming the old reference identity is refused.
    let Err(wrong_reference) = fixit2.record_divergence_decision(&DivergenceDecisionInput {
        source_path: reference_path.clone(),
        ..decision(
            &report,
            "fact-status",
            "accepted",
            "Attempting to reuse the old reference identity.",
        )
    }) else {
        panic!("recording against a different reference identity must be rejected");
    };
    let message = wrong_reference.to_string();
    assert!(
        message.contains("reference") && message.contains("compare"),
        "error must demand a re-compare against the current reference, got: {message}"
    );
    assert_eq!(
        fixit2.divergence_decisions().unwrap()[0].reason,
        "F1 rescue arc against the original reference.",
        "a refused record never rewrites the copied history"
    );

    // An explicit F2 re-record binds F2's own compared identity; the same
    // deterministic record is updated, now current for F1 as reference.
    let report = fixit2
        .record_divergence_decision(&decision(
            &report,
            "fact-status",
            "accepted",
            "F2's own rescue arc against F1.",
        ))
        .unwrap();
    let recorded = row(&report, "fact-status").decision.as_ref().unwrap();
    assert!(!recorded.stale);
    assert_eq!(recorded.reason, "F2's own rescue arc against F1.");
    assert_eq!(
        recorded.source_path,
        fixit1.path().to_string_lossy(),
        "the new decision is bound to the reference F2 actually compares"
    );
    assert_eq!(recorded.working_path, fixit2.path().to_string_lossy());
    assert_eq!(
        fixit2.divergence_decisions().unwrap().len(),
        1,
        "re-record updates the same deterministic record"
    );
}

/// A recorded divergence decision is an explicit typed record, not a generic
/// pending review item: the pending queue never lists it and the generic
/// reject path cannot flip its status into a contradictory state.
#[test]
fn generic_queue_cannot_mutate_recorded_divergence_decisions() {
    let d = tempfile::tempdir().unwrap();
    let (reference, _) = seed_reference(&d.path().join("reference.byron"));
    let fixit = forked_fixit(&reference, &d.path().join("fixit.byron"));

    let report = fixit.compare_source_divergences().unwrap();
    fixit
        .record_divergence_decision(&decision(
            &report,
            "fact-status",
            "accepted",
            "Intentional rescue arc.",
        ))
        .unwrap();

    // The pending queue (the only list the generic review UI acts on) does
    // not contain the decision.
    let snapshot = fixit.snapshot().unwrap();
    assert!(
        snapshot
            .proposals
            .iter()
            .all(|p| !p.id.starts_with("divergence:")),
        "recorded decisions must never appear as generic pending items"
    );

    // The generic reject path only mutates pending rows; an accepted
    // decision is not pending, so the flip is refused outright.
    let Err(error) = fixit.reject_proposal("divergence:fact-status") else {
        panic!("the generic queue must not be able to mutate a recorded decision");
    };
    assert!(
        error.to_string().contains("Pending review item"),
        "refusal must come from the not-pending guard, got: {error}"
    );

    // The decision survives unchanged in status, reason and currency.
    let decisions = fixit.divergence_decisions().unwrap();
    assert_eq!(decisions.len(), 1);
    assert_eq!(decisions[0].status, "accepted");
    assert_eq!(decisions[0].reason, "Intentional rescue arc.");
    let report = fixit.compare_source_divergences().unwrap();
    let recorded = row(&report, "fact-status").decision.as_ref().unwrap();
    assert!(!recorded.stale, "the untouched decision stays current");
}

/// A deterministic decision id that already exists with a different kind is
/// unrelated author review data: recording must refuse instead of overwrite.
#[test]
fn recording_rejects_kind_collision_on_the_deterministic_record_id() {
    use byron_core::repo::queue::{ProposalRecord, ProposalStatus};

    let d = tempfile::tempdir().unwrap();
    let (reference, _) = seed_reference(&d.path().join("reference.byron"));
    let fixit = forked_fixit(&reference, &d.path().join("fixit.byron"));

    // An unrelated review record already occupies the deterministic id.
    let colliding = ProposalRecord {
        id: ProposalId::from_string("divergence:fact-status"),
        kind: "marker_reanchor".into(),
        payload: serde_json::json!({"marker": {"note": "kept author metadata"}}),
        status: ProposalStatus::Pending,
        rank: 0.0,
        created_at: "2026-10-10 10:00:00".into(),
    };
    fixit
        .store()
        .atomic(|store| store.upsert_proposal_record(&colliding))
        .unwrap();

    let report = fixit.compare_source_divergences().unwrap();
    let Err(error) = fixit.record_divergence_decision(&decision(
        &report,
        "fact-status",
        "accepted",
        "Intentional rescue arc.",
    )) else {
        panic!("a kind collision on the deterministic id must be rejected");
    };
    let message = error.to_string();
    assert!(
        message.contains("marker_reanchor") && message.contains("already exists"),
        "error must name the conflicting kind, got: {message}"
    );

    // The unrelated record is untouched and no decision was recorded.
    let records = fixit.store().proposal_records(&Scope::Author).unwrap();
    let kept = records
        .iter()
        .find(|r| r.id.as_str() == "divergence:fact-status")
        .expect("the colliding record must survive");
    assert_eq!(kept.kind, "marker_reanchor");
    assert_eq!(kept.status, ProposalStatus::Pending);
    assert_eq!(
        kept.payload["marker"]["note"],
        serde_json::json!("kept author metadata")
    );
    assert!(fixit.divergence_decisions().unwrap().is_empty());
}

fn walk_files(root: &Path) -> Vec<PathBuf> {
    let mut out = Vec::new();
    let mut stack = vec![root.to_path_buf()];
    while let Some(dir) = stack.pop() {
        for entry in std::fs::read_dir(&dir).unwrap() {
            let entry = entry.unwrap().path();
            if entry.is_dir() {
                stack.push(entry);
            } else {
                out.push(entry);
            }
        }
    }
    out
}

#[test]
fn comparison_resolves_human_labels_independently_and_retains_citations() {
    let dir = tempfile::tempdir().unwrap();
    let source_path = dir.path().join("reference.byron");
    let (reference, _) = seed_reference(&source_path);
    let mut relation = fact(
        "fact-relation",
        "ent-mara",
        "trusts",
        "unused",
        pos(1, 1, 0),
    );
    relation.object = FactObject::Entity(EntityId::from_string("ent-idris"));
    relation.note = "Synthetic source citation: page 7.\n  exact note".into();
    reference.upsert_fact(relation).unwrap();
    let fixit = forked_fixit(&reference, &dir.path().join("fixit.byron"));
    fixit
        .upsert_entity(entity("ent-mara", "Mara (fix-it)"))
        .unwrap();
    fixit
        .upsert_entity(entity("ent-idris", "Idris (fix-it)"))
        .unwrap();
    let before = std::fs::read(source_path.join("canon.db")).unwrap();
    let report = fixit.compare_source_divergences().unwrap();
    let row = report
        .rows
        .iter()
        .find(|r| r.fact_id == "fact-relation")
        .unwrap();
    let wire = serde_json::to_value(row).unwrap();
    assert_eq!(wire["source_labels"]["subject"], "Mara");
    assert_eq!(wire["source_labels"]["object_entity"], "Idris");
    assert_eq!(wire["working_labels"]["subject"], "Mara (fix-it)");
    assert_eq!(wire["working_labels"]["object_entity"], "Idris (fix-it)");
    assert_eq!(
        wire["source"]["note"],
        "Synthetic source citation: page 7.\n  exact note"
    );
    assert_eq!(wire["working"]["note"], wire["source"]["note"]);
    assert_eq!(wire["source_version"], wire["working_version"]);
    assert_eq!(row.kind, DivergenceKind::Unchanged);
    let literal = serde_json::to_value(
        report
            .rows
            .iter()
            .find(|r| r.fact_id == "fact-status")
            .unwrap(),
    )
    .unwrap();
    assert_eq!(literal["source_labels"]["subject"], "Mara");
    assert_eq!(
        literal["source_labels"]["object_entity"],
        serde_json::Value::Null
    );
    let added = serde_json::to_value(
        report
            .rows
            .iter()
            .find(|r| r.fact_id == "fact-future")
            .unwrap(),
    )
    .unwrap();
    assert_eq!(added["source_labels"], serde_json::Value::Null);
    assert_eq!(added["working_labels"]["subject"], "Mara (fix-it)");
    let removed = serde_json::to_value(
        report
            .rows
            .iter()
            .find(|r| r.fact_id == "fact-base")
            .unwrap(),
    )
    .unwrap();
    assert_eq!(removed["working_labels"], serde_json::Value::Null);
    assert_eq!(removed["source_labels"]["subject"], "Mara");
    assert_eq!(std::fs::read(source_path.join("canon.db")).unwrap(), before);
}
