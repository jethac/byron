//! Private author lanes in interchange (#14 correction 4): a full Author
//! archive carries `notebook/captures.jsonl` and `review/proposals.jsonl`
//! with ALL statuses and stable ids/dates; no non-Author export may contain
//! these files or any of their data.

mod common;

use byron_core::repo::queue::{ProposalRecord, ProposalStatus};
use byron_core::{Scope, Store};
use byron_formats::{export_series, import_series, run_leaktest};
use common::*;

const NOTE_BODY: &str = "plot bunny: the lighthouse keeper lies 东京";
const ANCHOR_NOTE: &str = "re-anchor the omen marker after the rewrite";

/// Rich store plus private lanes: notebook captures and proposal records in
/// every status, including a marker_reanchor payload whose chunk reference
/// no longer exists in the store. Captures use the archival upsert API so
/// ids and capture dates are stable.
fn store_with_private_lanes() -> (Store, Vec<ProposalRecord>) {
    let (store, _rich) = rich_store();
    store
        .upsert_notebook_entry(
            "01NOTEBOOK00000000000000000001",
            NOTE_BODY,
            "2026-01-05T08:00:00Z",
        )
        .unwrap();
    store
        .upsert_notebook_entry(
            "01NOTEBOOK00000000000000000002",
            "second thought: cut the tavern scene",
            "2026-01-06T09:30:00Z",
        )
        .unwrap();

    let mut records: Vec<ProposalRecord> = Vec::new();
    let statuses = [
        ProposalStatus::Pending,
        ProposalStatus::Accepted,
        ProposalStatus::Edited,
        ProposalStatus::Rejected,
        ProposalStatus::Stale,
    ];
    for (i, status) in statuses.iter().enumerate() {
        records.push(ProposalRecord {
            id: byron_core::ProposalId::from_string(format!("01PRIVATEPROP000000000000000{i}")),
            kind: "fact_candidate".into(),
            payload: serde_json::json!({"subject": "x", "predicate": "mood"}),
            status: *status,
            rank: i as f64,
            created_at: format!("2026-01-0{}T10:00:00Z", i + 1),
        });
    }
    // Archived re-anchor whose selected chunk was since removed: import must
    // accept it as archived data, not validate it like a live marker.
    records.push(ProposalRecord {
        id: byron_core::ProposalId::new(),
        kind: "marker_reanchor".into(),
        payload: serde_json::json!({
            "marker": {"id": "01MARKERGONE00000000000000000", "chunk": "ch_chunk_removed",
                       "byte_start": 0, "byte_end": 5},
            "selected_text": "\"Captain Vane,\" Bob breathed.",
            "scene_id": "01SCENEWHATEVER000000000000000",
            "reason": "chunk deleted in save",
            "note": ANCHOR_NOTE
        }),
        status: ProposalStatus::Pending,
        rank: 1.5,
        created_at: "2026-02-01T09:30:00Z".into(),
    });
    for r in &records {
        store.upsert_proposal_record(r).unwrap();
    }
    (store, records)
}

#[test]
fn author_archive_writes_both_private_files() {
    let (store, records) = store_with_private_lanes();
    let tmp = tempfile::tempdir().unwrap();
    let kit = tmp.path().join("backup.byron");
    export_series(&store, &Scope::Author, &kit).unwrap();

    let caps = std::fs::read_to_string(kit.join("notebook/captures.jsonl")).unwrap();
    let bodies: Vec<serde_json::Value> = caps
        .lines()
        .filter(|l| !l.trim().is_empty())
        .map(|l| serde_json::from_str(l).unwrap())
        .collect();
    assert_eq!(bodies.len(), 2, "both captures exported");
    assert_eq!(bodies[0]["body"], NOTE_BODY);
    assert_eq!(
        bodies[0]["id"], "01NOTEBOOK00000000000000000001",
        "stable capture ids"
    );
    assert_eq!(bodies[0]["created_at"], "2026-01-05T08:00:00Z");

    let props = std::fs::read_to_string(kit.join("review/proposals.jsonl")).unwrap();
    let rows: Vec<serde_json::Value> = props
        .lines()
        .filter(|l| !l.trim().is_empty())
        .map(|l| serde_json::from_str(l).unwrap())
        .collect();
    assert_eq!(rows.len(), records.len(), "ALL statuses export");
    let statuses: Vec<&str> = rows.iter().map(|r| r["status"].as_str().unwrap()).collect();
    for want in ["pending", "accepted", "edited", "rejected", "stale"] {
        assert!(
            statuses.contains(&want),
            "missing status {want}: {statuses:?}"
        );
    }
    assert!(
        props.contains(ANCHOR_NOTE),
        "archived re-anchor note must be preserved in the author archive"
    );

    // Stable export: re-export byte-identically.
    let kit2 = tmp.path().join("backup2.byron");
    export_series(&store, &Scope::Author, &kit2).unwrap();
    assert_eq!(dir_snapshot(&kit), dir_snapshot(&kit2));
}

#[test]
fn non_author_kits_contain_no_private_files_or_data() {
    let (store, _records) = store_with_private_lanes();
    let tmp = tempfile::tempdir().unwrap();

    for (name, scope) in [
        ("reader", reader(9, 9) as Scope),
        (
            "translator",
            Scope::Translator {
                upto: pos(1, 9, 9),
                redact: Default::default(),
            },
        ),
    ] {
        let kit = tmp.path().join(format!("kit-{name}.byron"));
        export_series(&store, &scope, &kit).unwrap();
        assert!(
            !kit.join("notebook/captures.jsonl").exists(),
            "{name} kit must not contain the notebook lane"
        );
        assert!(
            !kit.join("review/proposals.jsonl").exists(),
            "{name} kit must not contain the review lane"
        );
        assert!(!kit.join("notebook").exists());
        assert!(!kit.join("review").exists());
        let text = folder_text(&kit);
        for secret in [NOTE_BODY, ANCHOR_NOTE, "second thought", "marker_reanchor"] {
            assert!(!text.contains(secret), "{name} kit leaked {secret:?}");
        }
    }
}

#[test]
fn leaktest_covers_private_lanes_and_detects_their_text_in_kits() {
    let tmp = tempfile::tempdir().unwrap();

    // Clean store: leaktest passes and carries explicit private-lane checks.
    let (store, _records) = store_with_private_lanes();
    let report = run_leaktest(&store, &[reader(9, 9)], &tmp.path().join("work")).unwrap();
    assert!(
        report.is_clean(),
        "export must not leak private lanes: {report:?}"
    );
    assert!(
        report
            .results
            .iter()
            .any(|c| c.name.contains("private") || c.name.contains("notebook")),
        "leaktest must scan the private lanes: {:?}",
        report.results.iter().map(|c| &c.name).collect::<Vec<_>>()
    );

    // Authoring error: the quick-capture body was pasted into prose. The
    // reader kit then contains notebook text and the leaktest must fail.
    let (leaky, rich) = rich_store();
    let mut scenes = leaky.scenes(&Scope::Author).unwrap();
    scenes[0].text = format!("He muttered: {NOTE_BODY}");
    leaky
        .save_scene_text(&scenes[0].id, &scenes[0].text)
        .unwrap();
    leaky.capture_note(NOTE_BODY).unwrap();
    let report = run_leaktest(&leaky, &[reader(1, 9)], &tmp.path().join("work2")).unwrap();
    assert!(!report.is_clean(), "notebook text in prose must be caught");
    assert!(
        report
            .results
            .iter()
            .any(|c| !c.passed && c.detail.contains("plot bunny")),
        "{report:?}"
    );
    let _ = rich;
}

#[test]
fn author_archive_roundtrips_private_lanes_exactly() {
    let (store, records) = store_with_private_lanes();
    let tmp = tempfile::tempdir().unwrap();
    let kit = tmp.path().join("backup.byron");
    export_series(&store, &Scope::Author, &kit).unwrap();

    let restored = Store::open_memory().unwrap();
    import_series(&restored, &kit).unwrap();

    let want_notebook = store.notebook(&Scope::Author).unwrap();
    let got_notebook = restored.notebook(&Scope::Author).unwrap();
    assert_eq!(
        want_notebook, got_notebook,
        "notebook ids/bodies/dates restored"
    );

    let mut want = records.clone();
    let mut got = restored.proposal_records(&Scope::Author).unwrap();
    want.sort_by(|a, b| a.id.as_str().cmp(b.id.as_str()));
    got.sort_by(|a, b| a.id.as_str().cmp(b.id.as_str()));
    let want = serde_json::to_string(&want).unwrap();
    let got = serde_json::to_string(&got).unwrap();
    assert_eq!(want, got, "proposal records restored with status/rank/date");

    // The archived re-anchor payload keeps its dead chunk reference: it is
    // archived data, not a live marker.
    let reanchor = restored
        .proposal_records(&Scope::Author)
        .unwrap()
        .into_iter()
        .find(|r| r.kind == "marker_reanchor")
        .unwrap();
    assert!(
        serde_json::to_string(&reanchor.payload)
            .unwrap()
            .contains("ch_chunk_removed"),
        "payload preserved verbatim"
    );
}

#[test]
fn malformed_private_rows_rejected_before_writes() {
    let (store, _records) = store_with_private_lanes();
    let tmp = tempfile::tempdir().unwrap();
    let kit = tmp.path().join("backup.byron");
    export_series(&store, &Scope::Author, &kit).unwrap();
    write_file(&kit.join("review/proposals.jsonl"), "{ not json }\n");

    let target = Store::open_memory().unwrap();
    target.capture_note("keep me").unwrap();
    let before = target.notebook(&Scope::Author).unwrap();
    let err = import_series(&target, &kit).unwrap_err();
    assert!(err.to_string().contains("proposals"), "{err}");
    assert_eq!(before, target.notebook(&Scope::Author).unwrap());
}

#[test]
fn private_lanes_apply_inside_the_import_transaction() {
    // Seeded target + failing apply elsewhere must also roll back the
    // private lanes that were applied earlier in the same transaction.
    let (store, _records) = store_with_private_lanes();
    let tmp = tempfile::tempdir().unwrap();
    let kit = tmp.path().join("backup.byron");
    export_series(&store, &Scope::Author, &kit).unwrap();

    // Corrupt a late-applying table (phases) so the apply fails after the
    // private lanes were written.
    let cards = walk_cards(&kit);
    assert!(!cards.is_empty());
    for c in cards {
        std::fs::write(&c, b"{ nope }").unwrap();
    }

    let target = Store::open_memory().unwrap();
    assert!(
        import_series(&target, &kit).is_err(),
        "corrupted card fails"
    );
    assert!(
        target.notebook(&Scope::Author).unwrap().is_empty(),
        "notebook written before the failure must roll back"
    );
    assert!(
        target.proposal_records(&Scope::Author).unwrap().is_empty(),
        "proposals written before the failure must roll back"
    );
}

fn walk_cards(root: &std::path::Path) -> Vec<std::path::PathBuf> {
    fn walk(dir: &std::path::Path, out: &mut Vec<std::path::PathBuf>) {
        for e in std::fs::read_dir(dir).unwrap() {
            let e = e.unwrap();
            let p = e.path();
            if p.is_dir() {
                walk(&p, out);
            } else if p.extension().map(|x| x == "json").unwrap_or(false)
                && p.file_name().unwrap() != std::ffi::OsStr::new("kit.json")
                && p.file_name().unwrap() != std::ffi::OsStr::new("byron.json")
                && p.file_name().unwrap() != std::ffi::OsStr::new("lorebook.json")
            {
                out.push(p);
            }
        }
    }
    let mut out = Vec::new();
    walk(&root.join("style/voice"), &mut out);
    out
}
