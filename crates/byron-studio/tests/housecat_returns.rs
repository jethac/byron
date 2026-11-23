//! Cross-repo check (TDD §9.1, step 6): a translator-returns file that
//! Housecat itself wrote, from the shared fixture kit, imports here.
//!
//! `fixtures/housecat-returns-v1.jsonl` is a byte copy of
//! `crates/housecat-core/tests/fixtures/byron/housecat-returns-v1.jsonl` at
//! Housecat commit `a4b6316` (built against Byron rev `2c078d2`). Housecat
//! tests the same file against the same fixture, so if either side changes
//! the fixture, the chunker, or the fingerprint, one of the two tests fails.
//! Do not regenerate the file here: it must stay what Housecat produced.

use byron_formats::fixture::{
    revise_fixture_store, seed_fixture_store, FACT_RANK, FACT_SHIP, SCENE_2,
};
use byron_studio::translator_returns::{
    import_translator_notes, list_translator_notes, TranslatorTargetStatus,
};
use byron_studio::{SceneId, Scope};
use std::collections::BTreeMap;

fn artifact() -> std::path::PathBuf {
    std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures/housecat-returns-v1.jsonl")
}

fn statuses(store: &byron_studio::Store) -> BTreeMap<String, TranslatorTargetStatus> {
    list_translator_notes(store)
        .unwrap()
        .into_iter()
        .map(|v| (v.record.target_id.clone(), v.target_status))
        .collect()
}

#[test]
fn a_returns_file_written_by_housecat_imports_as_verified_then_tracks_edits() {
    let store = seed_fixture_store().unwrap();
    let scene2_chunks = store
        .chunks(&Scope::Author, Some(&SceneId::from_string(SCENE_2)))
        .unwrap();
    assert_eq!(scene2_chunks.len(), 1);
    let chunk_id = scene2_chunks[0].id.as_str().to_string();

    // The file is exactly what Housecat wrote: LF only, no BOM.
    let bytes = std::fs::read(artifact()).unwrap();
    assert!(
        !bytes.contains(&b'\r'),
        "artifact must keep LF line endings"
    );
    assert!(!bytes.starts_with(&[0xEF, 0xBB, 0xBF]));

    let report = import_translator_notes(&store, &artifact()).unwrap();
    assert_eq!(
        (report.total, report.imported, report.duplicates),
        (3, 3, 0)
    );

    // Every target resolves, and both fact fingerprints Housecat computed
    // from the kit match the author store.
    let expected: BTreeMap<String, TranslatorTargetStatus> = [
        (FACT_RANK.to_string(), TranslatorTargetStatus::Verified),
        (FACT_SHIP.to_string(), TranslatorTargetStatus::Verified),
        (chunk_id.clone(), TranslatorTargetStatus::Verified),
    ]
    .into();
    assert_eq!(statuses(&store), expected);

    // Note text survives byte for byte, including the newline and the CJK.
    let notes = list_translator_notes(&store).unwrap();
    let chunk_note = notes
        .iter()
        .find(|v| v.record.target_id == chunk_id)
        .unwrap();
    assert_eq!(
        chunk_note.record.note,
        "Who is on the comm here?\nSecond line of the note."
    );
    assert_eq!(
        chunk_note.record.source.as_ref().unwrap()["position"],
        "1.2.1.1"
    );
    let rank_note = notes
        .iter()
        .find(|v| v.record.target_id == FACT_RANK)
        .unwrap();
    assert!(rank_note
        .record
        .note
        .ends_with("「士官候補生」と訳しました。"));

    // Replay changes nothing.
    let replay = import_translator_notes(&store, &artifact()).unwrap();
    assert_eq!((replay.imported, replay.duplicates), (0, 3));

    // The author's second pass edits the rank fact and rewrites scene 2:
    // the rank note is flagged as edited, the untouched fact stays
    // verified, and the note on the replaced chunk keeps its identity but
    // no longer resolves.
    revise_fixture_store(&store).unwrap();
    let expected: BTreeMap<String, TranslatorTargetStatus> = [
        (FACT_RANK.to_string(), TranslatorTargetStatus::Edited),
        (FACT_SHIP.to_string(), TranslatorTargetStatus::Verified),
        (chunk_id, TranslatorTargetStatus::Missing),
    ]
    .into();
    assert_eq!(statuses(&store), expected);
}
