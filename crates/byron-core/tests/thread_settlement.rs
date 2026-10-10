//! As-of-N thread settlement at the scoped READ boundary (#100 ruling,
//! regressions R1/R4): a thread genuinely visible at bound N (opened_at <= N)
//! must not disclose its later settlement (`status: "paid"`, `paid_at > N`)
//! through any non-Author read. Kits and the checker consume the same store
//! projection; Author reads stay verbatim.

use byron_core::checker;
use byron_core::*;

fn pos(b: u16, c: u32, s: u16) -> Position {
    Position::new(b, c, s)
}

fn paid_thread(paid_at: Option<Position>) -> Thread {
    Thread {
        id: ThreadId::new(),
        title: "debt".into(),
        status: ThreadStatus::Paid,
        opened_at: Some(pos(1, 1, 1)),
        paid_at,
        max_gap: Some(5),
        load_bearing: false,
        entities: vec![],
        notes: "author notebook".into(),
    }
}

fn settlement_store(paid_at: Option<Position>) -> (Store, ThreadId) {
    let store = Store::open_memory().unwrap();
    let t = paid_thread(paid_at);
    let id = t.id.clone();
    store.upsert_thread(&t).unwrap();
    (store, id)
}

/// R1: settlement metadata is projected as-of-N at every non-Author scope.
/// A thread opened 1.1.1 and paid 1.1.2 reads open/None at bound 1.1.1.1
/// (Reader, Translator, Drafter with and without plants) and paid/Some(1.1.2)
/// once the bound reaches the settlement itself. Author reads verbatim.
#[test]
fn settlement_after_bound_reads_open_at_every_non_author_scope() {
    let (store, _) = settlement_store(Some(pos(1, 1, 2)));

    let bound = Position::para_pos(1, 1, 1, 1);
    let before = [
        Scope::Reader {
            upto: bound,
        },
        Scope::Translator {
            upto: bound,
            redact: Redaction::default(),
        },
        Scope::Drafter {
            upto: bound,
            plant: vec![],
        },
        Scope::Drafter {
            upto: bound,
            plant: vec!["01ARZ3NDEKTSV4RRFFQ69G5FAV".into()],
        },
    ];
    for scope in &before {
        let rows = store.threads(scope, true).unwrap();
        assert_eq!(rows.len(), 1, "{scope:?}");
        assert_eq!(rows[0].status, ThreadStatus::Open, "{scope:?}");
        assert_eq!(rows[0].paid_at, None, "{scope:?}");
    }

    let at_settlement = [
        Scope::Reader { upto: pos(1, 1, 2) },
        Scope::Translator {
            upto: pos(1, 1, 2),
            redact: Redaction::default(),
        },
    ];
    for scope in &at_settlement {
        let rows = store.threads(scope, true).unwrap();
        assert_eq!(rows.len(), 1, "{scope:?}");
        assert_eq!(rows[0].status, ThreadStatus::Paid, "{scope:?}");
        assert_eq!(rows[0].paid_at, Some(pos(1, 1, 2)), "{scope:?}");
    }

    let author = store.threads(&Scope::Author, true).unwrap();
    assert_eq!(author.len(), 1);
    assert_eq!(author[0].status, ThreadStatus::Paid);
    assert_eq!(author[0].paid_at, Some(pos(1, 1, 2)));
    assert_eq!(author[0].notes, "author notebook");
}

/// R1 (paid-without-date variant, TDD 3.4): a `paid` row with no `paid_at`
/// cannot prove settlement preceded N, so non-Author scopes read open/None;
/// Author sees `Paid`/`None` verbatim.
#[test]
fn paid_without_a_date_stays_unproven_at_non_author_scopes() {
    let (store, _) = settlement_store(None);

    let bound = Position::para_pos(1, 1, 1, 1);
    let before = [
        Scope::Reader {
            upto: bound,
        },
        Scope::Translator {
            upto: bound,
            redact: Redaction::default(),
        },
        Scope::Drafter {
            upto: bound,
            plant: vec![],
        },
    ];
    for scope in &before {
        let rows = store.threads(scope, true).unwrap();
        assert_eq!(rows.len(), 1, "{scope:?}");
        assert_eq!(rows[0].status, ThreadStatus::Open, "{scope:?}");
        assert_eq!(rows[0].paid_at, None, "{scope:?}");
    }

    let author = store.threads(&Scope::Author, true).unwrap();
    assert_eq!(author[0].status, ThreadStatus::Paid);
    assert_eq!(author[0].paid_at, None);
}

/// R4: the scoped checker shares the projection. At Reader(1.1.1.1) the
/// paid-after-bound thread is judged open by `thread_rules` (a dropped_thread
/// finding as of N is as-of-N truth), and no finding message or evidence
/// carries settlement data. The Author run at the same range sees the thread
/// as genuinely paid and stays quiet.
#[test]
fn scoped_checker_treats_paid_after_bound_as_open_without_settlement_data() {
    let (store, thread_id) = settlement_store(Some(pos(1, 1, 2)));
    let mut t = paid_thread(Some(pos(1, 1, 2)));
    t.id = thread_id.clone();
    t.max_gap = Some(1);
    store.upsert_thread(&t).unwrap();

    let reader = Scope::Reader {
        upto: Position::para_pos(1, 1, 1, 1),
    };
    let findings = checker::check_range(&store, &reader, &pos(1, 1, 1), &pos(1, 4, 1)).unwrap();
    let dropped: Vec<_> = findings
        .iter()
        .filter(|f| f.rule == checker::RULE_DROPPED_THREAD)
        .collect();
    assert_eq!(
        dropped.len(),
        1,
        "as-of-N the paid-after-bound thread is open and overdue: {findings:?}"
    );
    for f in &findings {
        assert!(
            !f.message.contains("1.1.2") && !f.message.contains("paid"),
            "settlement data leaked into finding {}: {}",
            f.id,
            f.message
        );
        for e in &f.evidence {
            let rendered = format!("{e:?}");
            assert!(
                !rendered.contains("1.1.2") && !rendered.contains("Paid"),
                "settlement data leaked into evidence: {rendered}"
            );
        }
    }

    let author =
        checker::check_range(&store, &Scope::Author, &pos(1, 1, 1), &pos(1, 4, 1)).unwrap();
    assert!(
        author
            .iter()
            .all(|f| f.rule != checker::RULE_DROPPED_THREAD),
        "Author sees the thread as paid; no as-of-N finding should exist: {author:?}"
    );
}
