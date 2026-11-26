//! The background embed queue (issue #62, TDD §1.1). `insert_chunk` enqueues
//! every chunk that lands without an embedding; this module drains that
//! queue on a worker thread over its own store connection — WAL mode lets it
//! share the database file with the editor without blocking it.

use crate::embedder::{ChunkEmbedder, EmbedError, Result, SEMANTIC_DIMS};
use byron_core::model::Embedding;
use byron_core::Store;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::thread::JoinHandle;
use std::time::Duration;

/// Embed up to `batch` pending chunks synchronously. Returns the number of
/// embeddings written. Chunks that fail are marked on the queue row
/// (`attempts`, `last_error`) and left for a later drain — one bad chunk
/// never stalls the rest.
pub fn drain_pending(store: &Store, embedder: &dyn ChunkEmbedder, batch: usize) -> Result<usize> {
    let pending = store.embed_pending_with_titles(batch)?;
    let mut done = 0;
    for (chunk, title) in pending {
        match embedder.embed_document(title.as_deref(), &chunk.text) {
            Ok(v) if v.len() == SEMANTIC_DIMS => {
                if store.set_chunk_embedding_if_unchanged(
                    &chunk.id,
                    &chunk.text,
                    title.as_deref(),
                    &Embedding::from_f32(&v),
                )? {
                    done += 1;
                }
            }
            Ok(v) => {
                store.note_embed_failure(
                    &chunk.id,
                    &format!(
                        "unexpected embedding width {} (expected {SEMANTIC_DIMS})",
                        v.len()
                    ),
                )?;
            }
            Err(e) => {
                store.note_embed_failure(&chunk.id, &e.to_string())?;
            }
        }
    }
    Ok(done)
}

/// A background drainer. `spawn` returns immediately; the thread loops —
/// drain a batch, idle, repeat — until `stop`. The store it uses is a second
/// connection to the same database, so the editor's connection is never
/// touched or blocked.
pub struct EmbedWorker {
    stop: Arc<AtomicBool>,
    handle: Option<JoinHandle<()>>,
}

impl EmbedWorker {
    /// Start draining `db_path` in the background. `idle` is the sleep
    /// between empty polls; keep it small — the queue is for interactivity,
    /// not throughput.
    pub fn spawn(
        db_path: impl Into<PathBuf>,
        embedder: Arc<dyn ChunkEmbedder>,
        batch: usize,
        idle: Duration,
    ) -> Result<Self> {
        let db_path = db_path.into();
        let stop = Arc::new(AtomicBool::new(false));
        let flag = Arc::clone(&stop);
        let handle = std::thread::Builder::new()
            .name("byron-embed-queue".into())
            .spawn(move || {
                let store = match Store::open(&db_path) {
                    Ok(s) => s,
                    Err(_) => return,
                };
                while !flag.load(Ordering::Relaxed) {
                    match drain_pending(&store, embedder.as_ref(), batch) {
                        Ok(0) => std::thread::sleep(idle),
                        Ok(_) => std::thread::yield_now(),
                        Err(_) => std::thread::sleep(idle),
                    }
                }
            })
            .map_err(EmbedError::Io)?;
        Ok(Self {
            stop,
            handle: Some(handle),
        })
    }

    /// Signal the worker to exit and wait for it.
    pub fn shutdown(mut self) {
        self.stop.store(true, Ordering::Relaxed);
        if let Some(h) = self.handle.take() {
            let _ = h.join();
        }
    }
}

impl Drop for EmbedWorker {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        if let Some(h) = self.handle.take() {
            let _ = h.join();
        }
    }
}

/// Convenience for callers holding a path, not a handle: drain whatever is
/// pending right now against a fresh connection.
pub fn drain_at(
    db_path: impl AsRef<Path>,
    embedder: &dyn ChunkEmbedder,
    batch: usize,
) -> Result<usize> {
    let store = Store::open(db_path).map_err(EmbedError::Store)?;
    drain_pending(&store, embedder, batch)
}
