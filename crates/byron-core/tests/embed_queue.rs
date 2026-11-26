//! Issue #62: the embed queue — chunks inserted without an embedding are
//! enqueued; embedding clears the row; re-saves with identical text keep the
//! stored embedding; changed text re-queues.

use byron_core::*;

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

fn chunk(scene: &SceneId, id: &str, position: Position, text: &str, e: Option<Embedding>) -> Chunk {
    Chunk {
        id: ChunkId::from_string(id),
        scene: scene.clone(),
        position,
        text: text.into(),
        entities: vec![],
        embedding: e,
    }
}

fn one_dim() -> Embedding {
    Embedding::from_f32(&vec![1.0; Embedding::DIMS])
}

#[test]
fn bare_chunks_enqueue_and_embedding_dequeues() {
    let store = Store::open_memory().unwrap();
    let s = add_scene(&store, pos(1, 1, 1));

    let c1 = chunk(&s, "c1", Position::para_pos(1, 1, 1, 1), "first", None);
    let c2 = chunk(&s, "c2", Position::para_pos(1, 1, 1, 2), "second", None);
    store.insert_chunk(&c1).unwrap();
    store.insert_chunk(&c2).unwrap();
    assert_eq!(store.pending_embed_count().unwrap(), 2);

    let pending = store.embed_pending(10).unwrap();
    assert_eq!(pending.len(), 2);
    assert!(pending.iter().all(|c| c.embedding.is_none()));

    store.set_chunk_embedding(&c1.id, &one_dim()).unwrap();
    assert_eq!(store.pending_embed_count().unwrap(), 1);
    let done = store.chunk(&c1.id).unwrap().unwrap();
    assert!(done.embedding.is_some());

    store.set_chunk_embedding(&c2.id, &one_dim()).unwrap();
    assert_eq!(store.pending_embed_count().unwrap(), 0);
}

#[test]
fn failed_attempts_stay_queued_with_error() {
    let store = Store::open_memory().unwrap();
    let s = add_scene(&store, pos(1, 1, 1));
    let c1 = chunk(&s, "c1", Position::para_pos(1, 1, 1, 1), "first", None);
    store.insert_chunk(&c1).unwrap();

    store.note_embed_failure(&c1.id, "weights gone").unwrap();
    assert_eq!(store.pending_embed_count().unwrap(), 1);
}

#[test]
fn same_text_upsert_keeps_embedding_and_skips_queue() {
    let store = Store::open_memory().unwrap();
    let s = add_scene(&store, pos(1, 1, 1));
    let c1 = chunk(&s, "c1", Position::para_pos(1, 1, 1, 1), "same words", None);
    store.insert_chunk(&c1).unwrap();
    store.set_chunk_embedding(&c1.id, &one_dim()).unwrap();

    // Re-save identical text with no embedding: stored vector survives.
    let again = chunk(&s, "c1", Position::para_pos(1, 1, 1, 1), "same words", None);
    store.insert_chunk(&again).unwrap();
    assert_eq!(store.pending_embed_count().unwrap(), 0);
    assert!(store.chunk(&c1.id).unwrap().unwrap().embedding.is_some());

    // A different text under a recycled id clears the vector and re-queues.
    let changed = chunk(
        &s,
        "c1",
        Position::para_pos(1, 1, 1, 1),
        "different words",
        None,
    );
    store.insert_chunk(&changed).unwrap();
    assert_eq!(store.pending_embed_count().unwrap(), 1);
    assert!(store.chunk(&c1.id).unwrap().unwrap().embedding.is_none());
}

#[test]
fn chunks_inserted_with_embeddings_never_enqueue() {
    let store = Store::open_memory().unwrap();
    let s = add_scene(&store, pos(1, 1, 1));
    let c = chunk(
        &s,
        "c1",
        Position::para_pos(1, 1, 1, 1),
        "ready",
        Some(one_dim()),
    );
    store.insert_chunk(&c).unwrap();
    assert_eq!(store.pending_embed_count().unwrap(), 0);
}

#[test]
fn deleting_a_chunk_clears_its_queue_row() {
    let store = Store::open_memory().unwrap();
    let s = add_scene(&store, pos(1, 1, 1));
    let c = chunk(&s, "c1", Position::para_pos(1, 1, 1, 1), "gone soon", None);
    store.insert_chunk(&c).unwrap();
    assert_eq!(store.pending_embed_count().unwrap(), 1);
    store.delete_chunk(&c.id).unwrap();
    assert_eq!(store.pending_embed_count().unwrap(), 0);
}

#[test]
fn stale_embed_does_not_overwrite_edited_chunk_text() {
    let store = Store::open_memory().unwrap();
    let s = add_scene(&store, pos(1, 1, 1));
    let c = chunk(&s, "c1", Position::para_pos(1, 1, 1, 1), "original", None);
    store.insert_chunk(&c).unwrap();
    assert_eq!(store.pending_embed_count().unwrap(), 1);

    // Editor modifies the chunk text while background worker is encoding "original".
    let edited = chunk(&s, "c1", Position::para_pos(1, 1, 1, 1), "edited", None);
    store.insert_chunk(&edited).unwrap();

    // Background worker tries to save embedding computed for "original".
    let wrote = store
        .set_chunk_embedding_if_text_matches(&c.id, "original", &one_dim())
        .unwrap();
    assert!(!wrote, "stale embed must not overwrite edited chunk");
    assert!(store.chunk(&c.id).unwrap().unwrap().embedding.is_none());
    assert_eq!(store.pending_embed_count().unwrap(), 1);

    // Matching text succeeds and dequeues.
    let wrote = store
        .set_chunk_embedding_if_text_matches(&c.id, "edited", &one_dim())
        .unwrap();
    assert!(wrote);
    assert!(store.chunk(&c.id).unwrap().unwrap().embedding.is_some());
    assert_eq!(store.pending_embed_count().unwrap(), 0);
}

#[test]
fn renaming_scene_invalidates_embeddings_and_guards_stale_title_writes() {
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
    let c = chunk(
        &s,
        "c1",
        Position::para_pos(1, 1, 1, 1),
        "Hold the gate.",
        None,
    );
    store.insert_chunk(&c).unwrap();
    let pending = store.embed_pending_with_titles(10).unwrap();
    assert_eq!(pending.len(), 1);
    assert_eq!(pending[0].1.as_deref(), Some("The Siege of Greyhaven"));

    // Embed under the initial title.
    assert!(store
        .set_chunk_embedding_if_unchanged(
            &c.id,
            "Hold the gate.",
            Some("The Siege of Greyhaven"),
            &one_dim()
        )
        .unwrap());
    assert_eq!(store.pending_embed_count().unwrap(), 0);
    assert!(store.chunk(&c.id).unwrap().unwrap().embedding.is_some());

    // Renaming the scene invalidates stored embeddings and re-queues the chunk.
    store
        .upsert_scene(&Scene {
            id: s.clone(),
            position: pos(1, 1, 1),
            title: "The Fall of Greyhaven".into(),
            text: String::new(),
            status: SceneStatus::Written,
        })
        .unwrap();
    assert_eq!(store.pending_embed_count().unwrap(), 1);
    assert!(store.chunk(&c.id).unwrap().unwrap().embedding.is_none());

    // A stale background write computed for the old title is rejected.
    assert!(!store
        .set_chunk_embedding_if_unchanged(
            &c.id,
            "Hold the gate.",
            Some("The Siege of Greyhaven"),
            &one_dim()
        )
        .unwrap());
    assert_eq!(store.pending_embed_count().unwrap(), 1);

    // Writing under the new title succeeds and dequeues.
    assert!(store
        .set_chunk_embedding_if_unchanged(
            &c.id,
            "Hold the gate.",
            Some("The Fall of Greyhaven"),
            &one_dim()
        )
        .unwrap());
    assert_eq!(store.pending_embed_count().unwrap(), 0);
}

#[test]
fn upgrading_v1_store_to_v2_backfills_unembedded_chunks_into_embed_queue() {
    let tmp = tempfile::tempdir().unwrap();
    let db = tmp.path().join("v1.db");
    // Seed a schema v1 database directly via rusqlite with one unembedded chunk
    // and one already-embedded chunk, then open with Store::open (running MIGRATION_2).
    {
        let conn = rusqlite::Connection::open(&db).unwrap();
        let (_, v1_sql) = byron_core::schema::MIGRATIONS[0];
        conn.execute_batch(v1_sql).unwrap();
        conn.execute(
            "INSERT INTO meta (key, value) VALUES ('schema_version', '1')",
            [],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO scenes (id, position, pos_sort, title, text, status)
             VALUES ('sc1', '1.1.1', '0001.00000001.0001', 'Prologue', 'body', 'written')",
            [],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO chunks (id, scene, position, pos_sort, text, entities, embedding)
             VALUES ('c_missing', 'sc1', '1.1.1.1', '0001.00000001.0001.00000001', 'needs embed', '[]', NULL)",
            [],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO chunks (id, scene, position, pos_sort, text, entities, embedding)
             VALUES ('c_done', 'sc1', '1.1.1.2', '0001.00000001.0001.00000002', 'already done', '[]', ?1)",
            [one_dim().0],
        )
        .unwrap();
    }

    let store = Store::open(&db).unwrap();
    assert_eq!(store.pending_embed_count().unwrap(), 1);
    let pending = store.embed_pending_with_titles(10).unwrap();
    assert_eq!(pending.len(), 1);
    assert_eq!(pending[0].0.id.as_str(), "c_missing");
    assert_eq!(pending[0].1.as_deref(), Some("Prologue"));
}
