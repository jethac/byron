use byron_core::repo::queue::{ProposalRecord, ProposalStatus};
use byron_core::*;

#[test]
fn author_archive_preserves_private_record_ids_dates_and_decisions() {
    let s = Store::open_memory().unwrap();
    s.upsert_notebook_entry("saved-note", "A thought to keep", "2026-10-10 17:00:00")
        .unwrap();
    s.upsert_notebook_entry("saved-note", "A revised thought", "2026-10-10 17:00:00")
        .unwrap();
    let entries = s.notebook(&Scope::Author).unwrap();
    assert_eq!(
        entries,
        vec![(
            "saved-note".into(),
            "A revised thought".into(),
            "2026-10-10 17:00:00".into()
        )]
    );
    let record = ProposalRecord {
        id: ProposalId::new(),
        kind: "marker_reanchor".into(),
        payload: serde_json::json!({"selected_text":"Promise", "note":"Private"}),
        status: ProposalStatus::Rejected,
        rank: 1.0,
        created_at: "2026-10-10 17:00:00".into(),
    };
    s.upsert_proposal_record(&record).unwrap();
    let records = s.proposal_records(&Scope::Author).unwrap();
    assert_eq!(records.len(), 1);
    assert_eq!(records[0].id, record.id);
    assert_eq!(records[0].status, ProposalStatus::Rejected);
    assert_eq!(records[0].payload, record.payload);
    assert_eq!(records[0].created_at, record.created_at);
    for scope in [
        Scope::Reader {
            upto: Position::end_of_chapter(1, 999),
        },
        Scope::Translator {
            upto: Position::end_of_chapter(1, 999),
            redact: scope::Redaction::default(),
        },
        Scope::Drafter {
            upto: Position::end_of_chapter(1, 999),
            plant: vec![],
        },
    ] {
        assert!(s.notebook(&scope).unwrap().is_empty());
        assert!(s.proposal_records(&scope).unwrap().is_empty());
    }
}
