//! Translator-return notes (#98): a validated, atomic, idempotent import of
//! kit-returned translator notes into the Author-only review queue. Exact
//! note text and targets are immutable; target status is derived on read
//! (coordinator ruling: an import-time anchor flag is insufficient); decisions
//! are explicit and Author-only; notes never leak into scoped kits or model
//! context.

use byron_core::repo::queue::{ProposalRecord, ProposalStatus};
use byron_core::testkit;
use byron_studio::translator_returns::{
    self, canonical_fact_fingerprint, fact_fingerprint, list_translator_notes, PublicFactFields,
    TranslatorNoteDecision, TranslatorTargetStatus, TRANSLATOR_NOTE_KIND,
};
use byron_studio::{Confidence, Entity, Fact, FactObject, ProposalId, Provenance, Scope, Store};

fn row(id: &str, target_kind: &str, target_id: &str, note: &str) -> String {
    format!(
        r#"{{"v":1,"id":"{id}","target":{{"kind":"{target_kind}","id":"{target_id}"}},"note":{}}}"#,
        serde_json::to_string(note).unwrap()
    )
}

fn row_with_extra(id: &str, target_kind: &str, target_id: &str, note: &str, extra: &str) -> String {
    format!(
        r#"{{"v":1,"id":"{id}","target":{{"kind":"{target_kind}","id":"{target_id}"}},"note":{},{extra}}}"#,
        serde_json::to_string(note).unwrap()
    )
}

fn write_notes(dir: &std::path::Path, name: &str, lines: &[String]) -> std::path::PathBuf {
    let path = dir.join(name);
    std::fs::write(&path, lines.join("\n") + "\n").unwrap();
    path
}

fn pending_notes(store: &Store) -> Vec<(String, serde_json::Value)> {
    store
        .proposals(Some(ProposalStatus::Pending), Some(TRANSLATOR_NOTE_KIND))
        .unwrap()
        .into_iter()
        .map(|(id, _, payload, _)| (id.0, payload))
        .collect()
}

fn all_records(store: &Store) -> Vec<ProposalRecord> {
    store.proposal_records(&Scope::Author).unwrap()
}

fn view_by_id(
    store: &Store,
    proposal_id: &str,
) -> byron_studio::translator_returns::TranslatorNoteView {
    list_translator_notes(store)
        .unwrap()
        .into_iter()
        .find(|v| v.proposal_id == proposal_id)
        .unwrap_or_else(|| panic!("no queued note {proposal_id}"))
}

/// A seeded world with chunks and one explicit fact.
fn world() -> (Store, Fact, String, String) {
    let store = Store::open_memory().unwrap();
    let f = testkit::build(&store).unwrap();
    let fact = store
        .facts(&Scope::Author, None, Some("occupation"))
        .unwrap()
        .remove(0);
    let chunk = store.chunks(&Scope::Author, Some(&f.scene1)).unwrap();
    (store, fact, chunk[0].id.0.clone(), f.scene1.0)
}

// ---------------------------------------------------------------------------
// Import: validation, mapping, exactness
// ---------------------------------------------------------------------------

#[test]
fn validated_note_import_lands_in_the_queue_with_exact_text_and_target() {
    let (store, fact, chunk_id, _scene) = world();
    let dir = tempfile::tempdir().unwrap();
    let unicode_note = "  Padded start — 海の上 🌊\ttab\tand newline\nkept exactly  ";
    let path = write_notes(
        dir.path(),
        "returns.jsonl",
        &[
            row_with_extra(
                "tn-1",
                "fact",
                &fact.id.0,
                unicode_note,
                &format!(
                    r#""expect":{{"fact_fingerprint":{}}}"#,
                    serde_json::to_string(&fact_fingerprint(&fact)).unwrap()
                ),
            ),
            row("tn-2", "chunk", &chunk_id, "Chunk note about the boat."),
            row_with_extra(
                "tn-3",
                "fact",
                "fact-missing",
                "Note on a target the kit clipped.",
                r#""source":{"kit":"reader-kit","position":"1.1.2","excerpt":"First paragraph."}"#,
            ),
        ],
    );
    let report = translator_returns::import_translator_notes(&store, &path).unwrap();
    assert_eq!(report.total, 3);
    assert_eq!(report.imported, 3);
    assert_eq!(report.duplicates, 0);

    let pending = pending_notes(&store);
    assert_eq!(
        pending.len(),
        3,
        "every note is a distinct pending proposal"
    );
    let by_id: std::collections::HashMap<String, serde_json::Value> = pending.into_iter().collect();
    let first = &by_id["translator_note:tn-1"];
    assert_eq!(first["note_id"], "tn-1");
    assert_eq!(first["target_kind"], "fact");
    assert_eq!(first["target_id"], fact.id.0);
    assert_eq!(
        first["note"], unicode_note,
        "exact note text, byte for byte"
    );
    assert_eq!(first["format_version"], 1);
    assert_eq!(
        first["expect"]["fact_fingerprint"],
        fact_fingerprint(&fact),
        "the supplied evidence is stored verbatim"
    );
    assert_eq!(by_id["translator_note:tn-2"]["target_kind"], "chunk");
    assert_eq!(by_id["translator_note:tn-2"]["target_id"], chunk_id);
    assert_eq!(by_id["translator_note:tn-3"]["target_id"], "fact-missing");
    assert_eq!(by_id["translator_note:tn-3"]["source"]["kit"], "reader-kit");

    // Derived status on read — never a stored flag (coordinator ruling).
    let views = list_translator_notes(&store).unwrap();
    assert_eq!(views.len(), 3);
    assert!(views.iter().all(|v| v.decision.is_none()), "all pending");
    assert_eq!(
        view_by_id(&store, "translator_note:tn-1").target_status,
        TranslatorTargetStatus::Verified,
        "fact exists and the fingerprint matches"
    );
    assert_eq!(
        view_by_id(&store, "translator_note:tn-2").target_status,
        TranslatorTargetStatus::Verified,
        "chunk ids are exact content identities"
    );
    assert_eq!(
        view_by_id(&store, "translator_note:tn-3").target_status,
        TranslatorTargetStatus::Missing,
        "missing target is visibly unanchored with its original identity preserved"
    );
}

#[test]
fn fact_edited_after_import_surfaces_edited_with_evidence_and_unverified_without() {
    let (store, fact, _chunk_id, _scene) = world();
    let dir = tempfile::tempdir().unwrap();
    let path = write_notes(
        dir.path(),
        "returns.jsonl",
        &[
            row_with_extra(
                "tn-ev",
                "fact",
                &fact.id.0,
                "note with evidence",
                &format!(
                    r#""expect":{{"fact_fingerprint":{}}}"#,
                    serde_json::to_string(&fact_fingerprint(&fact)).unwrap()
                ),
            ),
            row("tn-noev", "fact", &fact.id.0, "note without evidence"),
        ],
    );
    translator_returns::import_translator_notes(&store, &path).unwrap();
    assert_eq!(
        view_by_id(&store, "translator_note:tn-ev").target_status,
        TranslatorTargetStatus::Verified
    );
    assert_eq!(
        view_by_id(&store, "translator_note:tn-noev").target_status,
        TranslatorTargetStatus::Unverified,
        "no evidence: never claim unchanged from id existence alone"
    );

    // Edit the fact in place (same id, changed object).
    let mut edited = fact.clone();
    edited.object = byron_core::FactObject::Literal("boatswain".into());
    store.insert_fact(&edited).unwrap();

    assert_eq!(
        view_by_id(&store, "translator_note:tn-ev").target_status,
        TranslatorTargetStatus::Edited,
        "an edited same-ID fact must surface stale with supplied evidence"
    );
    assert_eq!(
        view_by_id(&store, "translator_note:tn-noev").target_status,
        TranslatorTargetStatus::Unverified,
        "without evidence the note stays unverified, not trusted"
    );
    // The stored payload is untouched by the read: the original evidence is
    // exactly what the file carried.
    let payload = &pending_notes(&store)
        .into_iter()
        .find(|(id, _)| id == "translator_note:tn-ev")
        .unwrap()
        .1;
    assert_eq!(
        payload["expect"]["fact_fingerprint"],
        fact_fingerprint(&fact)
    );
}

#[test]
fn chunk_deleted_after_import_stays_as_missing_with_original_identity() {
    let (store, _fact, chunk_id, scene) = world();
    let dir = tempfile::tempdir().unwrap();
    let path = write_notes(
        dir.path(),
        "returns.jsonl",
        &[row(
            "tn-1",
            "chunk",
            &chunk_id,
            "The paragraph was rewritten.",
        )],
    );
    translator_returns::import_translator_notes(&store, &path).unwrap();
    assert_eq!(
        view_by_id(&store, "translator_note:tn-1").target_status,
        TranslatorTargetStatus::Verified
    );

    // Rewriting the scene re-chunks it: the old chunk id is deleted, which
    // is exactly the "edited away" case the queue must display.
    store
        .save_scene_text(
            &byron_studio::SceneId::from_string(&scene),
            "Brand new prose.",
        )
        .unwrap();
    let view = view_by_id(&store, "translator_note:tn-1");
    assert_eq!(view.target_status, TranslatorTargetStatus::Missing);
    assert_eq!(
        view.record.target_id, chunk_id,
        "original target identity preserved"
    );
    assert_eq!(view.record.note, "The paragraph was rewritten.");
    assert!(view.decision.is_none(), "reads never mutate stored history");
}

#[test]
fn canonical_fact_fingerprint_is_stable_and_changes_with_public_edits_only() {
    let (store, fact, _chunk_id, _scene) = world();
    let base = fact_fingerprint(&fact);
    assert_eq!(base, fact_fingerprint(&fact), "stable across reads");

    // A private note edit is NOT part of the public fingerprint.
    let mut noted = fact.clone();
    noted.note = "private research detail".into();
    assert_eq!(base, fact_fingerprint(&noted), "private notes are excluded");

    // Any public semantic change is detected.
    let mut revealed = fact.clone();
    revealed.revealed_at = byron_studio::Position::new(1, 2, 1);
    assert_ne!(base, fact_fingerprint(&revealed));
    let mut object = fact.clone();
    object.object = byron_core::FactObject::Literal("boatswain".into());
    assert_ne!(base, fact_fingerprint(&object));

    let _ = &store;
}

#[test]
fn fingerprint_is_reproducible_from_an_exported_kit_wire_row() {
    // The producer boundary (corrective ruling I2): a translator-side
    // producer sees only the kit's `facts.jsonl` rows (`WireFact` wire
    // encoding — position STRINGS, no private note). The evidence it
    // computes from that row must be byte-identical to the reader-side
    // fingerprint of the stored fact.
    let (store, fact, _chunk_id, _scene) = world();
    let kit = tempfile::tempdir().unwrap();
    byron_formats::export_series(
        &store,
        &byron_studio::Scope::Translator {
            upto: byron_studio::Position::end_of_chapter(1, 40),
            redact: Default::default(),
        },
        &kit.path().join("translator-kit"),
    )
    .unwrap();

    // Read the kit row as plain JSON — exactly what an external producer
    // can do — and compute the documented recipe from it (no author helper,
    // no Fact, no private fields).
    let raw = std::fs::read_to_string(kit.path().join("translator-kit/facts.jsonl")).unwrap();
    let rows: Vec<serde_json::Value> = raw
        .lines()
        .filter(|l| !l.trim().is_empty())
        .map(|l| serde_json::from_str(l).unwrap())
        .collect();
    let wire = rows
        .iter()
        .find(|r| r["id"] == fact.id.0.as_str())
        .unwrap_or_else(|| panic!("fact {} missing from the exported kit", fact.id.0));
    assert!(
        wire.get("note").is_some(),
        "the wire row shape is the real producer input"
    );
    let mut known_by: Vec<String> = wire["known_by"]
        .as_array()
        .unwrap()
        .iter()
        .map(|v| v.as_str().unwrap().to_string())
        .collect();
    known_by.sort();
    let evidence = serde_json::json!({
        "confidence": wire["confidence"],
        "known_by": known_by,
        "object": wire["object"],
        "predicate": wire["predicate"],
        "provenance": wire["provenance"],
        "revealed_at": wire["revealed_at"],
        "subject": wire["subject"],
        "true_from": wire["true_from"],
        "true_until": wire["true_until"],
        "when": wire["when"],
    })
    .to_string();
    assert_eq!(
        evidence,
        fact_fingerprint(&fact),
        "producer-side (kit row) and author-side (stored fact) fingerprints are byte-identical"
    );

    // The producer's evidence imports as Verified.
    let dir = tempfile::tempdir().unwrap();
    let path = write_notes(
        dir.path(),
        "returns.jsonl",
        &[row_with_extra(
            "tn-wire",
            "fact",
            &fact.id.0,
            "Producer evidence from the kit row.",
            &format!(
                r#""expect":{{"fact_fingerprint":{}}}"#,
                serde_json::to_string(&evidence).unwrap()
            ),
        )],
    );
    translator_returns::import_translator_notes(&store, &path).unwrap();
    assert_eq!(
        view_by_id(&store, "translator_note:tn-wire").target_status,
        TranslatorTargetStatus::Verified
    );

    // A PRIVATE note edit does not invalidate the producer's evidence.
    let mut noted = fact.clone();
    noted.note = "private research detail".into();
    store.insert_fact(&noted).unwrap();
    assert_eq!(
        view_by_id(&store, "translator_note:tn-wire").target_status,
        TranslatorTargetStatus::Verified,
        "the private/redacted note is excluded from the canonical encoding"
    );

    // A PUBLIC edit is detected against the same producer evidence.
    let mut edited = fact.clone();
    edited.object = byron_core::FactObject::Literal("adrift".into());
    store.insert_fact(&edited).unwrap();
    assert_eq!(
        view_by_id(&store, "translator_note:tn-wire").target_status,
        TranslatorTargetStatus::Edited
    );
}

#[test]
fn canonical_fingerprint_encoding_is_pinned_for_producers() {
    // The exact canonical string the format pins (docs/translator-returns.md):
    // compact JSON, lexicographic key order, position strings, snake_case
    // enums, `known_by` order-normalized, `true_until`/`when` null-able.
    let provenance = Provenance::Imported {
        source: "source-canon".into(),
    };
    let fields = PublicFactFields {
        subject: "e-pilot",
        predicate: "status",
        object: &FactObject::Literal("missing".into()),
        true_from: "1.1.1",
        true_until: None,
        revealed_at: "1.2.0",
        known_by: vec!["e-bob".into(), "e-alice".into()],
        provenance: &provenance,
        confidence: Confidence::Asserted,
        when: Some("operation-uresu"),
    };
    assert_eq!(
        canonical_fact_fingerprint(&fields),
        r#"{"confidence":"asserted","known_by":["e-alice","e-bob"],"object":{"literal":"missing"},"predicate":"status","provenance":{"imported":{"source":"source-canon"}},"revealed_at":"1.2.0","subject":"e-pilot","true_from":"1.1.1","true_until":null,"when":"operation-uresu"}"#
    );
    // Entity objects and open-ended nulls encode the same pinned way.
    let entity = FactObject::Entity(byron_studio::EntityId::from_string("e-tavern"));
    let fields = PublicFactFields {
        object: &entity,
        true_until: Some("2.1.0"),
        when: None,
        ..fields
    };
    assert_eq!(
        canonical_fact_fingerprint(&fields),
        r#"{"confidence":"asserted","known_by":["e-alice","e-bob"],"object":{"entity":"e-tavern"},"predicate":"status","provenance":{"imported":{"source":"source-canon"}},"revealed_at":"1.2.0","subject":"e-pilot","true_from":"1.1.1","true_until":"2.1.0","when":null}"#
    );
    // Nested provenance keys are canonical too: chunk precedes model,
    // regardless of the enum's Rust field declaration order.
    let extracted = Provenance::Extracted {
        model: "synthetic-model".into(),
        chunk: Some(byron_studio::ChunkId::from_string("c-fixture")),
    };
    let fields = PublicFactFields {
        provenance: &extracted,
        ..fields
    };
    assert_eq!(
        canonical_fact_fingerprint(&fields),
        r#"{"confidence":"asserted","known_by":["e-alice","e-bob"],"object":{"entity":"e-tavern"},"predicate":"status","provenance":{"extracted":{"chunk":"c-fixture","model":"synthetic-model"}},"revealed_at":"1.2.0","subject":"e-pilot","true_from":"1.1.1","true_until":"2.1.0","when":null}"#
    );
}

#[test]
fn canon_and_manuscript_rows_are_untouched_by_import_and_decisions() {
    let (store, fact, _chunk_id, _scene) = world();
    let dir = tempfile::tempdir().unwrap();
    let path = write_notes(
        dir.path(),
        "returns.jsonl",
        &[row(
            "tn-1",
            "fact",
            &fact.id.0,
            "A note that must not touch canon.",
        )],
    );
    let before = serde_json::json!({
        "scenes": store.scenes(&Scope::Author).unwrap(),
        "facts": store.facts(&Scope::Author, None, None).unwrap(),
        "entities": store.entities(&Scope::Author, None).unwrap(),
        "notebook": store.notebook(&Scope::Author).unwrap(),
    });

    translator_returns::import_translator_notes(&store, &path).unwrap();
    translator_returns::decide_translator_note(
        &store,
        "translator_note:tn-1",
        TranslatorNoteDecision::Resolve,
    )
    .unwrap();

    let after = serde_json::json!({
        "scenes": store.scenes(&Scope::Author).unwrap(),
        "facts": store.facts(&Scope::Author, None, None).unwrap(),
        "entities": store.entities(&Scope::Author, None).unwrap(),
        "notebook": store.notebook(&Scope::Author).unwrap(),
    });
    assert_eq!(
        before, after,
        "import and decisions never touch canon or manuscript"
    );
}

// ---------------------------------------------------------------------------
// Idempotence, conflicts, collisions, resolved notes
// ---------------------------------------------------------------------------

#[test]
fn exact_replay_is_idempotent_and_never_duplicates_or_reorders() {
    let (store, fact, chunk_id, _scene) = world();
    let dir = tempfile::tempdir().unwrap();
    let path = write_notes(
        dir.path(),
        "returns.jsonl",
        &[
            row("tn-1", "fact", &fact.id.0, "first"),
            row("tn-2", "chunk", &chunk_id, "second"),
        ],
    );
    translator_returns::import_translator_notes(&store, &path).unwrap();
    let report = translator_returns::import_translator_notes(&store, &path).unwrap();
    assert_eq!(report.total, 2);
    assert_eq!(report.imported, 0);
    assert_eq!(report.duplicates, 2, "exact replay is a no-op");
    assert_eq!(pending_notes(&store).len(), 2);
}

#[test]
fn replay_after_edits_preserves_original_evidence_and_decisions() {
    let (store, fact, _chunk_id, _scene) = world();
    let dir = tempfile::tempdir().unwrap();
    let path = write_notes(
        dir.path(),
        "returns.jsonl",
        &[row_with_extra(
            "tn-1",
            "fact",
            &fact.id.0,
            "decided note",
            &format!(
                r#""expect":{{"fact_fingerprint":{}}}"#,
                serde_json::to_string(&fact_fingerprint(&fact)).unwrap()
            ),
        )],
    );
    translator_returns::import_translator_notes(&store, &path).unwrap();
    translator_returns::decide_translator_note(
        &store,
        "translator_note:tn-1",
        TranslatorNoteDecision::Resolve,
    )
    .unwrap();

    // The fact is edited after the decision.
    let mut edited = fact.clone();
    edited.object = byron_core::FactObject::Literal("changed".into());
    store.insert_fact(&edited).unwrap();

    // Replaying the ORIGINAL file is still a no-op: it must not refresh the
    // stored evidence (edits are derived state) nor reopen the decision.
    let report = translator_returns::import_translator_notes(&store, &path).unwrap();
    assert_eq!((report.imported, report.duplicates), (0, 1));
    let record = all_records(&store).remove(0);
    assert_eq!(record.status, ProposalStatus::Accepted, "stays decided");
    assert_eq!(
        record.payload["expect"]["fact_fingerprint"],
        fact_fingerprint(&fact)
    );
    assert_eq!(
        view_by_id(&store, "translator_note:tn-1").target_status,
        TranslatorTargetStatus::Edited,
        "the queue still surfaces the edit after replay"
    );
    assert!(pending_notes(&store).is_empty());
}

#[test]
fn conflicting_same_id_rejects_the_whole_file_without_partial_import() {
    let (store, fact, chunk_id, _scene) = world();
    let dir = tempfile::tempdir().unwrap();
    let first = write_notes(
        dir.path(),
        "a.jsonl",
        &[row("tn-1", "fact", &fact.id.0, "original text")],
    );
    translator_returns::import_translator_notes(&store, &first).unwrap();

    // Same id, different note: rejected. The file also carries one fresh,
    // valid row — it must NOT be inserted (atomic rejection).
    let conflicting = write_notes(
        dir.path(),
        "b.jsonl",
        &[
            row("tn-1", "fact", &fact.id.0, "rewritten by a later return"),
            row("tn-9", "chunk", &chunk_id, "would-be partial insert"),
        ],
    );
    let error = translator_returns::import_translator_notes(&store, &conflicting).unwrap_err();
    assert!(
        error.to_string().contains("tn-1"),
        "the conflict names the note id: {error}"
    );
    let pending = pending_notes(&store);
    assert_eq!(pending.len(), 1, "nothing new was inserted");
    assert_eq!(
        pending[0].1["note"], "original text",
        "the stored note is immutable"
    );
}

#[test]
fn collision_with_another_proposal_kind_is_refused_without_overwriting() {
    let (store, fact, _chunk_id, _scene) = world();
    store
        .upsert_proposal_record(&ProposalRecord {
            id: ProposalId::from_string("translator_note:tn-1"),
            kind: "marker_reanchor".into(),
            payload: serde_json::json!({"marker": {"note": "keep me"}}),
            status: ProposalStatus::Pending,
            rank: 2.0,
            created_at: "2026-10-10T00:00:00".into(),
        })
        .unwrap();

    let dir = tempfile::tempdir().unwrap();
    let path = write_notes(
        dir.path(),
        "c.jsonl",
        &[row("tn-1", "fact", &fact.id.0, "collide")],
    );
    let error = translator_returns::import_translator_notes(&store, &path).unwrap_err();
    assert!(
        error.to_string().contains("marker_reanchor"),
        "the refusal names the other proposal kind: {error}"
    );
    let record = &all_records(&store)[0];
    assert_eq!(
        record.kind, "marker_reanchor",
        "the other kind is untouched"
    );
    assert_eq!(record.payload["marker"]["note"], "keep me");
    assert!(pending_notes(&store).is_empty());
}

#[test]
fn resolved_notes_are_never_reopened_by_replay_or_moved_by_conflict() {
    let (store, fact, _chunk_id, _scene) = world();
    let dir = tempfile::tempdir().unwrap();
    let path = write_notes(
        dir.path(),
        "returns.jsonl",
        &[row("tn-1", "fact", &fact.id.0, "decided note")],
    );
    translator_returns::import_translator_notes(&store, &path).unwrap();
    translator_returns::decide_translator_note(
        &store,
        "translator_note:tn-1",
        TranslatorNoteDecision::Resolve,
    )
    .unwrap();

    // Exact replay: silent no-op, still resolved.
    let report = translator_returns::import_translator_notes(&store, &path).unwrap();
    assert_eq!(report.duplicates, 1);
    assert_eq!(report.imported, 0);
    assert!(
        pending_notes(&store).is_empty(),
        "a resolved note stays resolved"
    );
    let record = all_records(&store).remove(0);
    assert_eq!(record.status, ProposalStatus::Accepted);
    assert_eq!(record.payload["note"], "decided note", "history preserved");

    // Conflicting content against the resolved note: rejected, not reopened.
    let conflicting = write_notes(
        dir.path(),
        "conflict.jsonl",
        &[row("tn-1", "fact", &fact.id.0, "different")],
    );
    assert!(translator_returns::import_translator_notes(&store, &conflicting).is_err());
    let record = all_records(&store).remove(0);
    assert_eq!(record.status, ProposalStatus::Accepted);
    assert_eq!(record.payload["note"], "decided note");
}

#[test]
fn duplicate_ids_inside_one_file_collapse_when_identical_and_reject_when_not() {
    let (store, fact, chunk_id, _scene) = world();
    let dir = tempfile::tempdir().unwrap();

    let identical = write_notes(
        dir.path(),
        "same.jsonl",
        &[
            row("tn-1", "fact", &fact.id.0, "same"),
            row("tn-1", "fact", &fact.id.0, "same"),
        ],
    );
    let report = translator_returns::import_translator_notes(&store, &identical).unwrap();
    assert_eq!(
        (report.total, report.imported, report.duplicates),
        (1, 1, 0)
    );
    assert_eq!(pending_notes(&store).len(), 1);

    let conflicting = write_notes(
        dir.path(),
        "mixed.jsonl",
        &[
            row("tn-2", "fact", &fact.id.0, "one"),
            row("tn-2", "chunk", &chunk_id, "two"),
        ],
    );
    assert!(translator_returns::import_translator_notes(&store, &conflicting).is_err());
    assert_eq!(
        pending_notes(&store).len(),
        1,
        "the mixed file imported nothing"
    );
}

// ---------------------------------------------------------------------------
// Decisions: explicit, typed, pending-only, history-preserving
// ---------------------------------------------------------------------------

#[test]
fn decisions_are_explicit_pending_only_and_leave_other_kinds_alone() {
    let (store, fact, _chunk_id, _scene) = world();
    let dir = tempfile::tempdir().unwrap();
    let path = write_notes(
        dir.path(),
        "returns.jsonl",
        &[
            row("tn-1", "fact", &fact.id.0, "resolve me"),
            row("tn-2", "fact", &fact.id.0, "reject me"),
        ],
    );
    translator_returns::import_translator_notes(&store, &path).unwrap();
    store
        .upsert_proposal_record(&ProposalRecord {
            id: ProposalId::from_string("translator_note:tn-keep"),
            kind: "marker_reanchor".into(),
            payload: serde_json::json!({"marker": {"note": "still pending"}}),
            status: ProposalStatus::Pending,
            rank: 1.0,
            created_at: "2026-10-10T00:00:00".into(),
        })
        .unwrap();

    translator_returns::decide_translator_note(
        &store,
        "translator_note:tn-1",
        TranslatorNoteDecision::Resolve,
    )
    .unwrap();
    translator_returns::decide_translator_note(
        &store,
        "translator_note:tn-2",
        TranslatorNoteDecision::Reject,
    )
    .unwrap();

    let statuses: Vec<(String, ProposalStatus)> = all_records(&store)
        .into_iter()
        .map(|r| (r.id.0, r.status))
        .collect();
    assert!(statuses.contains(&("translator_note:tn-1".into(), ProposalStatus::Accepted)));
    assert!(statuses.contains(&("translator_note:tn-2".into(), ProposalStatus::Rejected)));
    assert!(
        statuses.contains(&("translator_note:tn-keep".into(), ProposalStatus::Pending)),
        "a note decision never sweeps other kinds: {statuses:?}"
    );
    // Records keep their full payload (original content/history preserved).
    for record in all_records(&store) {
        if record.id.0 == "translator_note:tn-1" {
            assert_eq!(record.payload["note"], "resolve me");
        }
    }

    // Deciding again is refused: only pending rows are decidable.
    let error = translator_returns::decide_translator_note(
        &store,
        "translator_note:tn-1",
        TranslatorNoteDecision::Reject,
    )
    .unwrap_err();
    assert!(error.to_string().contains("pending"), "got {error}");
    // Unknown ids are refused without touching anything.
    assert!(translator_returns::decide_translator_note(
        &store,
        "translator_note:tn-404",
        TranslatorNoteDecision::Resolve,
    )
    .is_err());
}

#[test]
fn decisions_verify_the_typed_record_before_deciding() {
    let (store, _fact, _chunk_id, _scene) = world();
    // A proposal row of the right kind whose payload is not a valid typed
    // translator note must never be decided through the note path.
    store
        .upsert_proposal_record(&ProposalRecord {
            id: ProposalId::from_string("translator_note:tn-broken"),
            kind: TRANSLATOR_NOTE_KIND.into(),
            payload: serde_json::json!({"unexpected": "shape"}),
            status: ProposalStatus::Pending,
            rank: 1.0,
            created_at: "2026-10-10T00:00:00".into(),
        })
        .unwrap();
    let error = translator_returns::decide_translator_note(
        &store,
        "translator_note:tn-broken",
        TranslatorNoteDecision::Resolve,
    )
    .unwrap_err();
    assert!(error.to_string().contains("translator note"), "got {error}");
    assert_eq!(all_records(&store)[0].status, ProposalStatus::Pending);
}

// ---------------------------------------------------------------------------
// Malformed input: size/shape/path safety with atomic rollback
// ---------------------------------------------------------------------------

#[test]
fn malformed_files_reject_atomically_and_never_partially_import() {
    let (store, fact, _chunk_id, _scene) = world();
    let dir = tempfile::tempdir().unwrap();
    let good = row("tn-1", "fact", &fact.id.0, "valid row");

    let cases: Vec<(&str, Vec<u8>)> = vec![
        ("broken-json.jsonl", format!("{good}\n{{\"v\":1,\"id\":").into_bytes()),
        ("bad-version.jsonl", format!("{good}\n{{\"v\":2,\"id\":\"x\",\"target\":{{\"kind\":\"fact\",\"id\":\"f\"}},\"note\":\"n\"}}").into_bytes()),
        ("missing-version.jsonl", format!("{good}\n{{\"id\":\"x\",\"target\":{{\"kind\":\"fact\",\"id\":\"f\"}},\"note\":\"n\"}}").into_bytes()),
        ("empty-note.jsonl", format!("{good}\n{}", row("tn-2", "fact", &fact.id.0, "")).into_bytes()),
        ("whitespace-note.jsonl", format!("{good}\n{}", row("tn-2", "fact", &fact.id.0, "   ")).into_bytes()),
        ("empty-id.jsonl", format!("{good}\n{}", row("", "fact", &fact.id.0, "n")).into_bytes()),
        ("long-id.jsonl", format!("{good}\n{}", row(&"x".repeat(129), "fact", &fact.id.0, "n")).into_bytes()),
        ("bad-target-kind.jsonl", format!("{good}\n{}", row("tn-2", "scene", "s1", "n")).into_bytes()),
        ("empty-target-id.jsonl", format!("{good}\n{}", row("tn-2", "fact", "", "n")).into_bytes()),
        ("note-not-string.jsonl", format!("{good}\n{{\"v\":1,\"id\":\"tn-2\",\"target\":{{\"kind\":\"fact\",\"id\":\"f\"}},\"note\":17}}").into_bytes()),
        ("source-not-object.jsonl", format!("{good}\n{}", row_with_extra("tn-2", "fact", &fact.id.0, "n", r#""source":"just a string""#)).into_bytes()),
        ("fingerprint-on-chunk.jsonl", format!("{good}\n{}", row_with_extra("tn-2", "chunk", "c1", "n", r#""expect":{"fact_fingerprint":"abc"}"#)).into_bytes()),
        ("unknown-expect-key.jsonl", format!("{good}\n{}", row_with_extra("tn-2", "fact", &fact.id.0, "n", r#""expect":{"chunk_fingerprint":"abc"}"#)).into_bytes()),
        ("not-utf8.bin", {
            let mut bytes = good.into_bytes();
            bytes.push(0xFF);
            bytes
        }),
    ];
    for (name, bytes) in cases {
        let path = dir.path().join(name);
        std::fs::write(&path, &bytes).unwrap();
        let error = translator_returns::import_translator_notes(&store, &path).unwrap_err();
        assert!(
            !error.to_string().is_empty(),
            "{name} must be rejected with a message"
        );
        assert!(
            pending_notes(&store).is_empty(),
            "{name}: a rejected file must import nothing, got {:?}",
            pending_notes(&store)
        );
    }

    // Boundary: exactly 16384 bytes of note text is accepted, one more is not.
    let limit = 16384usize;
    let boundary = "海".repeat(limit / 3) + "x"; // 3 bytes each, padded to exactly the limit
    assert_eq!(boundary.len(), limit);
    let ok = write_notes(
        dir.path(),
        "boundary.jsonl",
        &[row("tn-b", "fact", &fact.id.0, &boundary)],
    );
    translator_returns::import_translator_notes(&store, &ok).unwrap();
    let oversized = "x".repeat(limit + 1);
    let big = write_notes(
        dir.path(),
        "big-note.jsonl",
        &[row("tn-c", "fact", &fact.id.0, &oversized)],
    );
    assert!(translator_returns::import_translator_notes(&store, &big).is_err());

    // Oversized file: just over the 4 MiB limit.
    let pad = row("tn-pad", "fact", &fact.id.0, &"p".repeat(80));
    let many: Vec<String> = std::iter::repeat_n(pad, 56_000).collect();
    let huge = write_notes(dir.path(), "huge.jsonl", &many);
    assert!(huge.metadata().unwrap().len() > 4 * 1024 * 1024);
    assert!(translator_returns::import_translator_notes(&store, &huge).is_err());
    assert!(
        pending_notes(&store).len() == 1,
        "only the boundary note from this test exists"
    );

    // Path safety: missing file, directory, and symlink are all refused.
    assert!(
        translator_returns::import_translator_notes(&store, &dir.path().join("absent.jsonl"))
            .is_err()
    );
    assert!(translator_returns::import_translator_notes(&store, dir.path()).is_err());
    #[cfg(unix)]
    {
        std::os::unix::fs::symlink(
            dir.path().join("boundary.jsonl"),
            dir.path().join("link.jsonl"),
        )
        .unwrap();
        assert!(translator_returns::import_translator_notes(
            &store,
            &dir.path().join("link.jsonl")
        )
        .is_err());
    }
}

#[test]
fn parse_rejects_non_object_rows_and_reports_line_numbers() {
    let error = translator_returns::parse_translator_notes(b"[1,2]\n").unwrap_err();
    assert!(error.to_string().contains("line 1"), "got {error}");
    let error =
        translator_returns::parse_translator_notes(b"{\"v\":1,\"id\":\"a\",\"target\":{\"kind\":\"fact\",\"id\":\"f\"},\"note\":\"n\"}\n{\"v\":1,\n")
            .unwrap_err();
    assert!(error.to_string().contains("line 2"), "got {error}");
}

#[test]
fn empty_expect_object_is_accepted_for_chunk_targets() {
    let (store, _fact, chunk_id, _scene) = world();
    let dir = tempfile::tempdir().unwrap();
    let path = write_notes(
        dir.path(),
        "returns.jsonl",
        &[row_with_extra(
            "tn-1",
            "chunk",
            &chunk_id,
            "n",
            r#""expect":{}"#,
        )],
    );
    translator_returns::import_translator_notes(&store, &path).unwrap();
    assert_eq!(
        view_by_id(&store, "translator_note:tn-1").target_status,
        TranslatorTargetStatus::Verified
    );
}

// ---------------------------------------------------------------------------
// Privacy: scoped kits and model context never carry returned notes
// ---------------------------------------------------------------------------

fn walk_contains(dir: &std::path::Path, needle: &str) -> Vec<String> {
    let mut hits = Vec::new();
    for entry in walkdir(dir) {
        if let Ok(content) = std::fs::read_to_string(&entry) {
            if content.contains(needle) {
                hits.push(entry.display().to_string());
            }
        }
    }
    hits
}

fn walkdir(dir: &std::path::Path) -> Vec<std::path::PathBuf> {
    let mut out = Vec::new();
    let mut stack = vec![dir.to_path_buf()];
    while let Some(current) = stack.pop() {
        for entry in std::fs::read_dir(&current).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                stack.push(path);
            } else {
                out.push(path);
            }
        }
    }
    out
}

#[test]
fn notes_stay_out_of_scoped_exports_and_model_context_but_ride_author_archives() {
    let (store, fact, chunk_id, _scene) = world();
    let dir = tempfile::tempdir().unwrap();
    let secret = "TRANSLATOR-PRIVATE-NOTE-海の上";
    let path = write_notes(
        dir.path(),
        "returns.jsonl",
        &[
            row("tn-1", "fact", &fact.id.0, secret),
            row("tn-2", "chunk", &chunk_id, "second, to be rejected"),
        ],
    );
    translator_returns::import_translator_notes(&store, &path).unwrap();
    translator_returns::decide_translator_note(
        &store,
        "translator_note:tn-1",
        TranslatorNoteDecision::Resolve,
    )
    .unwrap();
    translator_returns::decide_translator_note(
        &store,
        "translator_note:tn-2",
        TranslatorNoteDecision::Reject,
    )
    .unwrap();

    // Reader and Translator kits: no note text anywhere in the folder.
    for (name, scope) in [
        (
            "reader-kit",
            byron_studio::Scope::Reader {
                upto: byron_studio::Position::new(1, 9, 9),
            },
        ),
        (
            "translator-kit",
            byron_studio::Scope::Translator {
                upto: byron_studio::Position::new(1, 9, 9),
                redact: Default::default(),
            },
        ),
    ] {
        let out = dir.path().join(name);
        byron_formats::export_series(&store, &scope, &out).unwrap();
        assert!(
            walk_contains(&out, secret).is_empty(),
            "{name} must not contain private returned notes"
        );
        assert!(
            !out.join("review").exists(),
            "{name} carries no review lane at all"
        );
    }

    // Model context (Author scope retrieval) never contains the note.
    let pack = byron_core::retrieve::retrieve(
        &store,
        &Scope::Author,
        "TRANSLATOR-PRIVATE-NOTE",
        &[],
        &byron_core::RetrieveOpts::default(),
    )
    .unwrap();
    for chunk in &pack.chunks {
        assert!(!chunk.text.contains(secret), "model context leaked a note");
    }
    for packed_fact in &pack.facts {
        assert!(
            !packed_fact.note.contains(secret),
            "model context leaked a note"
        );
    }

    // The Author archive carries the notes with their decisions and a fresh
    // import of that archive preserves them byte-for-byte (roundtrip).
    let archive = dir.path().join("author-archive");
    byron_formats::export_series(&store, &Scope::Author, &archive).unwrap();
    assert!(archive.join("review/proposals.jsonl").is_file());
    let restored = Store::open_memory().unwrap();
    byron_formats::import_series(&restored, &archive).unwrap();
    let original = list_translator_notes(&store).unwrap();
    let roundtripped = list_translator_notes(&restored).unwrap();
    assert_eq!(
        original, roundtripped,
        "decisions and content survive archives"
    );
    assert_eq!(roundtripped.len(), 2);
}

#[test]
fn entities_note_privacy_is_not_used_for_note_import() {
    let (store, fact, _chunk_id, _scene) = world();
    // The queue import path must not read or reuse entity private notes;
    // this pins the module to the proposals lane only.
    store
        .upsert_entity(&Entity {
            id: byron_studio::EntityId::from_string("e-secret"),
            kind: byron_studio::EntityKind::Character,
            canonical: "Secretive".into(),
            notes: "PRIVATE ENTITY NOTE".into(),
        })
        .unwrap();
    let dir = tempfile::tempdir().unwrap();
    let path = write_notes(
        dir.path(),
        "returns.jsonl",
        &[row("tn-1", "fact", &fact.id.0, "note")],
    );
    translator_returns::import_translator_notes(&store, &path).unwrap();
    let payload = &pending_notes(&store)[0].1;
    assert!(
        serde_json::to_string(payload)
            .unwrap()
            .find("PRIVATE ENTITY NOTE")
            .is_none(),
        "entity private notes never enter translator note payloads"
    );
}

// ---------------------------------------------------------------------------
// Producer boundary: the shared kit reader and returns writer (Housecat's
// code path) against this importer
// ---------------------------------------------------------------------------

#[test]
fn returns_written_from_a_kit_by_the_shared_producer_import_as_verified() {
    use byron_formats::returns::{write_translator_notes, TranslatorNoteRow};

    let (store, fact, chunk_id, _scene) = world();
    let dir = tempfile::tempdir().unwrap();
    let kit_dir = dir.path().join("translator-kit");
    byron_formats::export_series(
        &store,
        &Scope::Translator {
            upto: byron_studio::Position::end_of_chapter(1, 40),
            redact: Default::default(),
        },
        &kit_dir,
    )
    .unwrap();

    // Translator side: nothing but the kit folder. Chunk ids come from the
    // store-free reader and must be the author store's ids.
    let kit = byron_formats::read_kit(&kit_dir).unwrap();
    let wire_fact = kit.fact(&fact.id.0).expect("fact in kit");
    let kit_chunk = kit
        .chunks()
        .find(|c| c.id == chunk_id)
        .expect("the reader derives the author-side chunk id");
    let returns = dir.path().join("returns.jsonl");
    write_translator_notes(
        &returns,
        &[
            TranslatorNoteRow::for_fact("hc-fact", wire_fact, "Is this her rank or her job?")
                .with_source(serde_json::json!({"kit": "translator-kit", "tool": "housecat"})),
            TranslatorNoteRow::for_chunk("hc-chunk", &kit_chunk.id, "「boat」: 船 or 小舟?"),
        ],
    )
    .unwrap();

    // Author side.
    let report = translator_returns::import_translator_notes(&store, &returns).unwrap();
    assert_eq!(
        (report.total, report.imported, report.duplicates),
        (2, 2, 0)
    );
    for id in ["translator_note:hc-fact", "translator_note:hc-chunk"] {
        assert_eq!(
            view_by_id(&store, id).target_status,
            TranslatorTargetStatus::Verified,
            "{id}"
        );
    }
    assert_eq!(
        view_by_id(&store, "translator_note:hc-chunk").record.note,
        "「boat」: 船 or 小舟?"
    );

    // Replay is a no-op; an author-side edit under the fact id is detected.
    let replay = translator_returns::import_translator_notes(&store, &returns).unwrap();
    assert_eq!((replay.imported, replay.duplicates), (0, 2));
    let mut edited = fact.clone();
    edited.object = byron_core::FactObject::Literal("boatswain".into());
    store.insert_fact(&edited).unwrap();
    assert_eq!(
        view_by_id(&store, "translator_note:hc-fact").target_status,
        TranslatorTargetStatus::Edited
    );
}
