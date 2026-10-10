//! Kit-artifact regressions for as-of-N thread settlement (#100 ruling,
//! R2/R3): a Translator kit exported at a past bound must not carry the
//! recorded native leak (`"status":"paid"`, `"paid_at":"1.1.2"`) while the
//! thread row, the visible fact row and the linked marker row stay present.
//! Empty scoped-store import succeeds, the populated-Author destructive
//! guard stays enforced, and Author archives roundtrip byte-identically.

use byron_core::ids::*;
use byron_core::model::*;
use byron_core::{Position, Redaction, Scope, Store};
use byron_formats::{export_series, import_series};
use tempfile::tempdir;

fn pos(b: u16, c: u32, s: u16) -> Position {
    Position::new(b, c, s)
}

/// The recorded artifact shape (#100 comment 6103105919): a thread opened
/// 1.1.1 and paid 1.1.2, a visible fact, and a foreshadow marker at 1.1.1.1
/// linking thread + fact on a chunk of visible prose.
fn settlement_store() -> Store {
    let store = Store::open_memory().unwrap();
    let alice = EntityId::new();
    store
        .upsert_entity(&Entity {
            id: alice.clone(),
            kind: EntityKind::Character,
            canonical: "Idris".into(),
            notes: String::new(),
        })
        .unwrap();
    store
        .insert_fact(&Fact {
            id: FactId::from_string("fact_visible_debt"),
            subject: alice.clone(),
            predicate: "owes".into(),
            object: FactObject::Literal("a favour".into()),
            true_from: pos(1, 1, 1),
            true_until: None,
            revealed_at: pos(1, 1, 1),
            known_by: vec![],
            provenance: Provenance::Author,
            confidence: Confidence::Asserted,
            note: String::new(),
            when: None,
        })
        .unwrap();
    store
        .upsert_thread(&Thread {
            id: ThreadId::from_string("01M4KXQRGM2RZ9CWST737XAYT1"),
            title: "debt arc".into(),
            status: ThreadStatus::Paid,
            opened_at: Some(pos(1, 1, 1)),
            paid_at: Some(pos(1, 1, 2)),
            max_gap: None,
            load_bearing: false,
            entities: vec![alice.clone()],
            notes: "author notebook".into(),
        })
        .unwrap();
    let scene = SceneId::new();
    store
        .upsert_scene(&Scene {
            id: scene.clone(),
            position: pos(1, 1, 1),
            title: "Arrival".into(),
            text: "Idris counted the coins twice.".into(),
            status: SceneStatus::Written,
        })
        .unwrap();
    let chunks = store
        .save_scene_text(&scene, "Idris counted the coins twice.")
        .unwrap();
    store
        .insert_marker(&Marker {
            id: MarkerId::new(),
            span: Span {
                chunk: chunks[0].clone(),
                byte_start: 0,
                byte_end: 12,
            },
            position: Position::para_pos(1, 1, 1, 1),
            kind: MarkerKind::Foreshadow,
            thread: Some(ThreadId::from_string("01M4KXQRGM2RZ9CWST737XAYT1")),
            fact: Some(FactId::from_string("fact_visible_debt")),
            note: "set-up".into(),
            note_visibility: NoteVisibility::Reader,
        })
        .unwrap();
    store
}

fn translator_bound_1111() -> Scope {
    Scope::Translator {
        upto: Position::para_pos(1, 1, 1, 1),
        redact: Redaction::default(),
    }
}

fn assert_no_settlement_anywhere_in(kit: &std::path::Path) {
    fn walk(dir: &std::path::Path, hits: &mut Vec<std::path::PathBuf>) {
        for entry in std::fs::read_dir(dir).unwrap() {
            let p = entry.unwrap().path();
            if p.is_dir() {
                walk(&p, hits);
            } else {
                hits.push(p);
            }
        }
    }
    let mut files = Vec::new();
    walk(kit, &mut files);
    assert!(!files.is_empty(), "fixture: kit folder must not be empty");
    for f in files {
        let body = std::fs::read_to_string(&f).unwrap_or_default();
        assert!(
            !body.contains("1.1.2"),
            "future settlement position leaked into {}: {body}",
            f.display()
        );
        assert!(
            !body.contains("\"status\":\"paid\""),
            "future settlement status leaked into {}: {body}",
            f.display()
        );
    }
}

/// R2: the Translator kit at bound 1.1.1.1 carries `"status":"open"` with no
/// paid_at, the string `1.1.2` appears nowhere in the kit folder, the kit
/// imports into an empty scoped store, and the populated-Author
/// destructive-import guard still refuses.
#[test]
fn translator_kit_at_past_bound_ships_no_future_settlement() {
    let tmp = tempdir().unwrap();
    let store = settlement_store();

    let kit = tmp.path().join("translator-kit");
    export_series(&store, &translator_bound_1111(), &kit).unwrap();

    let threads = std::fs::read_to_string(kit.join("threads.jsonl")).unwrap();
    assert!(
        threads.contains("\"status\":\"open\""),
        "eligible row must read as-of-N open: {threads}"
    );
    assert!(
        !threads.contains("\"paid_at\":\"1.1.2\"") && !threads.contains("\"status\":\"paid\""),
        "recorded settlement leak in threads.jsonl: {threads}"
    );
    assert_no_settlement_anywhere_in(&kit);

    // Empty scoped store import succeeds.
    let fresh = Store::open(tmp.path().join("fresh.db")).unwrap();
    import_series(&fresh, &kit).unwrap();

    // The populated-Author destructive-import guard stays enforced.
    let err = import_series(&store, &kit).unwrap_err();
    assert!(
        err.to_string().contains("Cannot merge a scoped kit"),
        "unexpected error: {err}"
    );
}

/// R2 (Author identity): the Author archive keeps verbatim settlement and
/// the export→import→export roundtrip is byte-identical for threads.jsonl.
#[test]
fn author_archive_preserves_settlement_verbatim_through_roundtrip() {
    let tmp = tempdir().unwrap();
    let store = settlement_store();

    let archive = tmp.path().join("author-archive");
    export_series(&store, &Scope::Author, &archive).unwrap();
    let threads = std::fs::read_to_string(archive.join("threads.jsonl")).unwrap();
    assert!(
        threads.contains("\"status\":\"paid\"") && threads.contains("\"paid_at\":\"1.1.2\""),
        "Author archive must keep verbatim settlement: {threads}"
    );

    let restored = Store::open(tmp.path().join("restored.db")).unwrap();
    import_series(&restored, &archive).unwrap();
    let again = tmp.path().join("author-archive-2");
    export_series(&restored, &Scope::Author, &again).unwrap();
    let threads2 = std::fs::read_to_string(again.join("threads.jsonl")).unwrap();
    assert_eq!(threads, threads2, "Author roundtrip must be byte-identical");
    let rows = restored.threads(&Scope::Author, true).unwrap();
    assert_eq!(rows[0].status, ThreadStatus::Paid);
    assert_eq!(rows[0].paid_at, Some(pos(1, 1, 2)));
}

/// R3: native-shape mirror of the recorded artifact — after the fix the
/// exact recorded leak is gone from the Translator kit while the marker row
/// (with its links), the visible fact row and the thread row itself all
/// remain present.
#[test]
fn recorded_native_leak_is_gone_while_visible_rows_survive() {
    let tmp = tempdir().unwrap();
    let store = settlement_store();

    let kit = tmp.path().join("translator-native-kit");
    export_series(&store, &translator_bound_1111(), &kit).unwrap();

    let threads = std::fs::read_to_string(kit.join("threads.jsonl")).unwrap();
    assert!(
        threads.contains("01M4KXQRGM2RZ9CWST737XAYT1"),
        "the thread row itself must stay present: {threads}"
    );
    let facts = std::fs::read_to_string(kit.join("facts.jsonl")).unwrap();
    assert!(
        facts.contains("fact_visible_debt"),
        "the visible fact row must stay present: {facts}"
    );
    let markers = std::fs::read_to_string(kit.join("markers.jsonl")).unwrap();
    assert!(
        markers.contains("01M4KXQRGM2RZ9CWST737XAYT1") && markers.contains("fact_visible_debt"),
        "the foreshadow marker row with its visible links must stay present: {markers}"
    );
    assert!(
        !threads.contains("\"status\":\"paid\"") && !threads.contains("\"paid_at\":\"1.1.2\""),
        "recorded leak must be gone from threads.jsonl: {threads}"
    );
    assert_no_settlement_anywhere_in(&kit);
}
