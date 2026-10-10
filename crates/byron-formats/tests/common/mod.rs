//! Shared helpers for byron-formats integration tests.
#![allow(dead_code)]

pub use byron_core::ids::*;
pub use byron_core::model::*;
use byron_core::{testkit, Position, Scope, Store, ThreadId};
use serde::Serialize;
use std::collections::BTreeMap;
use std::fs;
use std::path::Path;

pub fn pos(b: u16, c: u32, s: u16) -> Position {
    Position {
        book: b,
        chapter: c,
        scene: s,
        para: None,
    }
}

pub fn reader(c: u32, s: u16) -> Scope {
    Scope::Reader { upto: pos(1, c, s) }
}

pub fn json_of<T: Serialize>(v: &T) -> serde_json::Value {
    serde_json::to_value(v).unwrap()
}

pub struct Rich {
    pub fixture: testkit::Fixture,
    pub bunny: ThreadId,
    pub node: NodeId,
    pub phase: PhaseId,
    pub marker: MarkerId,
}

/// The testkit fixture plus notebook-ish extras: thread notes, a bunny, a
/// plan node with a secret summary, a voice phase with a system prompt and
/// unknown card keys, and an Author-visibility marker note.
pub fn rich_store() -> (Store, Rich) {
    let store = Store::open_memory().unwrap();
    let f = testkit::build(&store).unwrap();

    let mut debt = store
        .threads(&Scope::Author, true)
        .unwrap()
        .into_iter()
        .find(|t| t.id == f.thread_debt)
        .unwrap();
    debt.notes = "owe context".into();
    store.upsert_thread(&debt).unwrap();

    let bunny = Thread::new_bunny("maybe a ghost?", "bunny notebook");
    store.upsert_thread(&bunny).unwrap();

    let node = NodeId::new();
    store
        .insert_node(&PlanNode {
            id: node.clone(),
            parent: None,
            order: 0,
            label: "book 1".into(),
            span: (pos(1, 1, 1), Some(pos(1, 10, 1))),
            summary: "secret: Alice is Vane".into(),
            synopsis: Some("Alice arrives in port".into()),
            synopsis_provenance: Some(Provenance::Author),
            threads: vec![],
            facts_to_establish: vec![],
            facts_to_plant: vec![],
            status: NodeStatus::Planned,
        })
        .unwrap();

    let mut card = CharacterCardData::new();
    card.insert(
        "system_prompt".into(),
        serde_json::json!("SECRET direction"),
    );
    card.insert("description".into(), serde_json::json!("deckhand voice"));
    card.insert("unknown_key".into(), serde_json::json!({"nested": [1, 2]}));
    let phase = PhaseId::new();
    store
        .upsert_phase(&VoicePhase {
            id: phase.clone(),
            entity: f.alice.clone(),
            label: "as deckhand".into(),
            from: pos(1, 1, 1),
            until: None,
            card,
            examples_from_prose: false,
        })
        .unwrap();

    let chunk = store.chunk_ids_for_scene(&f.scene1).unwrap().remove(0);
    let marker = MarkerId::new();
    store
        .insert_marker(&Marker {
            id: marker.clone(),
            span: Span {
                chunk,
                byte_start: 0,
                byte_end: 5,
            },
            position: pos(1, 1, 1),
            kind: MarkerKind::Foreshadow,
            thread: Some(f.thread_debt.clone()),
            fact: None,
            note: "she is lying about the debt".into(),
            note_visibility: NoteVisibility::Author,
        })
        .unwrap();

    (
        store,
        Rich {
            fixture: f,
            bunny: bunny.id,
            node,
            phase,
            marker,
        },
    )
}

/// Relative path -> bytes for every file under `dir`.
pub fn dir_snapshot(dir: &Path) -> BTreeMap<String, Vec<u8>> {
    let mut out = BTreeMap::new();
    walk(dir, dir, &mut out);
    out
}

fn walk(root: &Path, dir: &Path, out: &mut BTreeMap<String, Vec<u8>>) {
    for e in fs::read_dir(dir).unwrap() {
        let e = e.unwrap();
        let p = e.path();
        if p.is_dir() {
            walk(root, &p, out);
        } else {
            let rel = p
                .strip_prefix(root)
                .unwrap()
                .to_string_lossy()
                .replace('\\', "/");
            out.insert(rel, fs::read(&p).unwrap());
        }
    }
}

/// Concatenated text of every file under `dir` (for substring scans).
pub fn folder_text(dir: &Path) -> String {
    let mut s = String::new();
    for (rel, bytes) in dir_snapshot(dir) {
        s.push_str(&rel);
        s.push('\n');
        s.push_str(&String::from_utf8_lossy(&bytes));
        s.push('\n');
    }
    s
}

pub fn write_file(path: &Path, content: &str) {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).unwrap();
    }
    fs::write(path, content).unwrap();
}

/// Count rows via Author-scope repos (for corruption checks).
pub struct Counts {
    pub entities: usize,
    pub aliases: usize,
    pub facts: usize,
    pub threads: usize,
    pub scenes: usize,
    pub chunks: usize,
}

pub fn counts(store: &Store) -> Counts {
    Counts {
        entities: store.entities(&Scope::Author, None).unwrap().len(),
        aliases: store.aliases(&Scope::Author, None).unwrap().len(),
        facts: store.facts(&Scope::Author, None, None).unwrap().len(),
        threads: store.threads(&Scope::Author, true).unwrap().len(),
        scenes: store.scenes(&Scope::Author).unwrap().len(),
        chunks: store.chunks(&Scope::Author, None).unwrap().len(),
    }
}
