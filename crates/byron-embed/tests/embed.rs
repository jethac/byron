//! Issue #62: fallback embedder, prompt templates, and the background queue.
//! Everything here runs with no network and no model weights — the ONNX path
//! is a runtime dependency exercised only when `--features onnx` and weights
//! are present.

use byron_core::ids::{ChunkId, SceneId};
use byron_core::model::{Chunk, Embedding, Scene, SceneStatus};
use byron_core::position::Position;
use byron_core::Store;
use byron_embed::{
    document_prompt, drain_pending, open, query_prompt, ChunkEmbedder, EmbedWorker,
    HashedTokenEmbedder, SEMANTIC_DIMS,
};
use std::sync::Arc;
use std::time::{Duration, Instant};

fn pos(b: u16, c: u32, s: u16) -> Position {
    Position {
        book: b,
        chapter: c,
        scene: s,
        para: None,
    }
}

fn add_scene(store: &Store, position: Position) -> SceneId {
    let id = SceneId::new();
    store
        .upsert_scene(&Scene {
            id: id.clone(),
            position,
            title: "s".into(),
            text: String::new(),
            status: SceneStatus::Written,
        })
        .unwrap();
    id
}

fn add_bare_chunk(store: &Store, scene: &SceneId, position: Position, text: &str) -> ChunkId {
    let c = Chunk {
        id: ChunkId::new(),
        scene: scene.clone(),
        position,
        text: text.into(),
        entities: vec![],
        embedding: None,
    };
    store.insert_chunk(&c).unwrap();
    c.id
}

#[test]
fn prompts_match_the_trained_templates() {
    // EmbeddingGemma's trained prompt formats (model card).
    assert_eq!(
        query_prompt("who owes whom?"),
        "task: search result | query: who owes whom?"
    );
    assert_eq!(
        document_prompt(Some("Arrival"), "Alice stepped off the boat."),
        "title: Arrival | text: Alice stepped off the boat."
    );
    assert_eq!(document_prompt(None, "body"), "title: none | text: body");
}

#[test]
fn fallback_is_deterministic_shaped_and_nonsemantic() {
    let e = HashedTokenEmbedder::new();
    assert_eq!(e.name(), "hashed-token-projection");
    assert!(!e.is_semantic());

    let a = e
        .embed_document(None, "Alice stepped off the boat.")
        .unwrap();
    let b = e
        .embed_document(None, "Alice stepped off the boat.")
        .unwrap();
    assert_eq!(a, b, "fallback must be deterministic");
    assert_eq!(a.len(), SEMANTIC_DIMS);
    let norm: f32 = a.iter().map(|x| x * x).sum::<f32>().sqrt();
    assert!(
        (norm - 1.0).abs() < 1e-5,
        "embedding not unit-normed: {norm}"
    );

    // Query and document templates diverge on identical text (asymmetric
    // retrieval requires it).
    let q = e.embed_query("Alice stepped off the boat.").unwrap();
    assert_ne!(a, q);
    assert_eq!(q.len(), SEMANTIC_DIMS);

    // Overlapping vocabulary still ranks — that's the point of the fallback.
    let sim: f32 = a.iter().zip(b.iter()).map(|(x, y)| x * y).sum();
    assert!(sim > 0.99);
    let unrelated = e.embed_document(None, "quantum chromodynamics").unwrap();
    let sim2: f32 = a.iter().zip(unrelated.iter()).map(|(x, y)| x * y).sum();
    assert!(sim2 < sim);

    // Batch path agrees with the single-doc path.
    let docs = e
        .embed_documents(&[(None, "Alice stepped off the boat.".to_string())])
        .unwrap();
    assert_eq!(docs, vec![a]);
}

#[test]
fn open_without_weights_falls_back() {
    let tmp = tempfile::tempdir().unwrap();
    let empty_dir = tmp.path().join("no-model-here");
    std::fs::create_dir(&empty_dir).unwrap();

    for dir in [None, Some(empty_dir.as_path())] {
        let e = open(dir).unwrap();
        assert_eq!(e.name(), "hashed-token-projection");
        assert!(!e.is_semantic());
    }
}

#[cfg(not(feature = "onnx"))]
#[test]
fn weights_present_but_feature_off_is_an_error() {
    // Silently falling back here would hide a real misconfiguration.
    let tmp = tempfile::tempdir().unwrap();
    std::fs::write(tmp.path().join("model.onnx"), b"fake").unwrap();
    match open(Some(tmp.path())) {
        Err(byron_embed::EmbedError::FeatureDisabled(_)) => {}
        Err(e) => panic!("expected FeatureDisabled, got {e}"),
        Ok(e) => panic!("expected FeatureDisabled, got embedder {}", e.name()),
    }
}

#[test]
fn drain_pending_embeds_queued_chunks() {
    let tmp = tempfile::tempdir().unwrap();
    let db = tmp.path().join("canon.db");
    let store = Store::open(&db).unwrap();
    let s = add_scene(&store, pos(1, 1, 1));
    let c1 = add_bare_chunk(&store, &s, Position::para_pos(1, 1, 1, 1), "first para");
    let c2 = add_bare_chunk(&store, &s, Position::para_pos(1, 1, 1, 2), "second para");
    assert_eq!(store.pending_embed_count().unwrap(), 2);

    let e = HashedTokenEmbedder::new();
    let done = drain_pending(&store, &e, 50).unwrap();
    assert_eq!(done, 2);
    assert_eq!(store.pending_embed_count().unwrap(), 0);

    for id in [&c1, &c2] {
        let emb = store.chunk(id).unwrap().unwrap().embedding.unwrap();
        assert_eq!(emb.dims(), SEMANTIC_DIMS);
        // Stored little-endian f16 — decodes back to a unit-ish vector.
        let v = emb.decode(SEMANTIC_DIMS);
        let norm: f32 = v.iter().map(|x| x * x).sum::<f32>().sqrt();
        assert!((norm - 1.0).abs() < 1e-2, "stored vector off-norm: {norm}");
    }
    // Second drain is a no-op.
    assert_eq!(drain_pending(&store, &e, 50).unwrap(), 0);
}

#[test]
fn embed_f16_storage_roundtrips() {
    let v: Vec<f32> = (0..SEMANTIC_DIMS)
        .map(|i| (i as f32 * 0.001) - 0.4)
        .collect();
    let e = Embedding::from_f32(&v);
    assert_eq!(e.dims(), SEMANTIC_DIMS);
    let back = e.decode(SEMANTIC_DIMS);
    for (x, y) in v.iter().zip(back.iter()) {
        assert!((x - y).abs() < 1e-3, "f16 roundtrip drifted: {x} vs {y}");
    }
    // Matryoshka: the 256-d prefix is a byte prefix, not a re-encode.
    assert_eq!(e.prefix(256).len(), 512);
    assert_eq!(&e.0[..512], e.prefix(256));
}

/// Fallback that blocks inside its first embed until the test releases a gate —
/// deterministically proves the editor can write concurrently while the worker
/// is mid-embed, without any wall-clock timing flakiness on slow CI disks.
struct GatedEmbedder {
    inner: HashedTokenEmbedder,
    started: Arc<std::sync::atomic::AtomicBool>,
    release: Arc<std::sync::atomic::AtomicBool>,
}

impl ChunkEmbedder for GatedEmbedder {
    fn name(&self) -> &str {
        "gated-fallback"
    }

    fn embed_document(&self, title: Option<&str>, text: &str) -> byron_embed::Result<Vec<f32>> {
        self.started
            .store(true, std::sync::atomic::Ordering::SeqCst);
        while !self.release.load(std::sync::atomic::Ordering::SeqCst) {
            std::thread::sleep(Duration::from_millis(5));
        }
        self.inner.embed_document(title, text)
    }

    fn embed_query(&self, q: &str) -> byron_embed::Result<Vec<f32>> {
        self.inner.embed_query(q)
    }
}

#[test]
fn queue_drains_in_background_without_blocking() {
    use std::sync::atomic::{AtomicBool, Ordering};

    let tmp = tempfile::tempdir().unwrap();
    let db = tmp.path().join("canon.db");
    let editor = Store::open(&db).unwrap();
    let s = add_scene(&editor, pos(1, 1, 1));
    add_bare_chunk(&editor, &s, Position::para_pos(1, 1, 1, 1), "para one");
    add_bare_chunk(&editor, &s, Position::para_pos(1, 1, 1, 2), "para two");
    assert_eq!(editor.pending_embed_count().unwrap(), 2);

    let started = Arc::new(AtomicBool::new(false));
    let release = Arc::new(AtomicBool::new(false));
    let worker = EmbedWorker::spawn(
        &db,
        Arc::new(GatedEmbedder {
            inner: HashedTokenEmbedder::new(),
            started: Arc::clone(&started),
            release: Arc::clone(&release),
        }),
        4,
        Duration::from_millis(10),
    )
    .unwrap();

    // Wait until the worker is actively mid-embed on the first chunk.
    let start_deadline = Instant::now() + Duration::from_secs(10);
    while !started.load(Ordering::SeqCst) {
        assert!(
            Instant::now() < start_deadline,
            "embed worker never started"
        );
        std::thread::sleep(Duration::from_millis(5));
    }

    // While the worker is held mid-embed, the editor connection keeps writing
    // 20 new chunks on the same database without blocking on the worker.
    for i in 0..20u32 {
        add_bare_chunk(
            &editor,
            &s,
            Position::para_pos(1, 1, 1, 10 + i),
            &format!("editor keeps typing {i}"),
        );
    }
    assert_eq!(editor.pending_embed_count().unwrap(), 22);

    // Release the worker and confirm all 22 chunks drain in the background.
    release.store(true, Ordering::SeqCst);
    let deadline = Instant::now() + Duration::from_secs(30);
    loop {
        if editor.pending_embed_count().unwrap() == 0 {
            break;
        }
        assert!(Instant::now() < deadline, "embed queue never drained");
        std::thread::sleep(Duration::from_millis(20));
    }
    worker.shutdown();
}

#[test]
fn drain_pending_passes_scene_title_and_reembeds_after_rename() {
    use std::sync::Mutex;

    struct RecordingEmbedder {
        inner: HashedTokenEmbedder,
        seen: Mutex<Vec<(Option<String>, String)>>,
    }

    impl ChunkEmbedder for RecordingEmbedder {
        fn name(&self) -> &str {
            "recording-fallback"
        }

        fn embed_document(&self, title: Option<&str>, text: &str) -> byron_embed::Result<Vec<f32>> {
            self.seen
                .lock()
                .unwrap()
                .push((title.map(str::to_string), text.to_string()));
            self.inner.embed_document(title, text)
        }

        fn embed_query(&self, query: &str) -> byron_embed::Result<Vec<f32>> {
            self.inner.embed_query(query)
        }
    }

    let store = Store::open_memory().unwrap();
    let s = SceneId::new();
    store
        .upsert_scene(&Scene {
            id: s.clone(),
            position: pos(1, 1, 1),
            title: "The Siege of Greyhaven".into(),
            text: String::new(),
            status: SceneStatus::Written,
        })
        .unwrap();
    let c = add_bare_chunk(&store, &s, Position::para_pos(1, 1, 1, 1), "Hold the gate.");

    let rec = RecordingEmbedder {
        inner: HashedTokenEmbedder::new(),
        seen: Mutex::new(Vec::new()),
    };
    assert_eq!(drain_pending(&store, &rec, 10).unwrap(), 1);
    let first_emb = store.chunk(&c).unwrap().unwrap().embedding.unwrap();

    // Rename scene -> invalidates embedding and re-queues with the new title.
    store
        .upsert_scene(&Scene {
            id: s.clone(),
            position: pos(1, 1, 1),
            title: "The Fall of Greyhaven".into(),
            text: String::new(),
            status: SceneStatus::Written,
        })
        .unwrap();
    assert_eq!(drain_pending(&store, &rec, 10).unwrap(), 1);
    let second_emb = store.chunk(&c).unwrap().unwrap().embedding.unwrap();
    assert_ne!(
        first_emb.0, second_emb.0,
        "renamed scene must produce an updated embedding"
    );

    let seen = rec.seen.lock().unwrap();
    assert_eq!(
        *seen,
        vec![
            (
                Some("The Siege of Greyhaven".to_string()),
                "Hold the gate.".to_string()
            ),
            (
                Some("The Fall of Greyhaven".to_string()),
                "Hold the gate.".to_string()
            ),
        ]
    );
}
