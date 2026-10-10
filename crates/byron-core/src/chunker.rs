//! Stable chunker (TDD §3.3 / issue: chunks carry `pos`, ids are content
//! addressed so re-chunking a scene preserves marker spans where text is
//! unchanged).
//!
//! Strategy: split scene text on blank lines into paragraph groups of at
//! most ~2000 chars. A chunk's id is `ch_<xxhash-ish>` of
//! (scene_id, chunk_index, normalized text) — identical text at the same
//! index reuses the id, so markers survive edits elsewhere in the scene.

use crate::error::Result;
use crate::ids::{ChunkId, EntityId, SceneId};
use crate::model::{Chunk, Scene};
use crate::store::Store;
use std::collections::hash_map::DefaultHasher;
use std::hash::{Hash, Hasher};

pub const CHUNK_TARGET_CHARS: usize = 1600;
pub const CHUNK_MAX_CHARS: usize = 2400;

fn chunk_id(scene: &SceneId, index: usize, text: &str) -> ChunkId {
    let mut h = DefaultHasher::new();
    scene.as_str().hash(&mut h);
    index.hash(&mut h);
    text.hash(&mut h);
    ChunkId(format!("ch_{:016x}", h.finish()))
}

/// Split `text` into chunk bodies. Paragraphs (blank-line separated) are
/// grouped up to CHUNK_MAX_CHARS; a single paragraph longer than the max is
/// hard-split on sentence boundaries.
pub fn split_text(text: &str) -> Vec<String> {
    let mut chunks: Vec<String> = Vec::new();
    let mut cur = String::new();
    for para in text.split("\n\n") {
        let para = para.trim();
        if para.is_empty() {
            continue;
        }
        if cur.len() + para.len() + 2 > CHUNK_MAX_CHARS && !cur.is_empty() {
            chunks.push(std::mem::take(&mut cur));
        }
        if para.len() > CHUNK_MAX_CHARS {
            if !cur.is_empty() {
                chunks.push(std::mem::take(&mut cur));
            }
            for piece in split_long_paragraph(para) {
                chunks.push(piece);
            }
            continue;
        }
        if !cur.is_empty() {
            cur.push_str("\n\n");
        }
        cur.push_str(para);
        if cur.len() >= CHUNK_TARGET_CHARS {
            chunks.push(std::mem::take(&mut cur));
        }
    }
    if !cur.is_empty() {
        chunks.push(cur);
    }
    chunks
}

fn split_long_paragraph(para: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut cur = String::new();
    for sent in para.split_inclusive(['.', '!', '?', '\n']) {
        if cur.len() + sent.len() > CHUNK_MAX_CHARS && !cur.is_empty() {
            out.push(std::mem::take(&mut cur));
        }
        cur.push_str(sent);
    }
    if !cur.trim().is_empty() {
        out.push(cur);
    }
    if out.is_empty() {
        out.push(para.chars().take(CHUNK_MAX_CHARS).collect());
    }
    out
}

/// Re-chunk a scene (TDD §3.3): paragraph index `i` maps to
/// `position.para = i+1`. Existing chunks whose (index, text) is unchanged
/// keep their ids; removed chunks are deleted and their markers are preserved
/// as pending reattachment proposals, with the old selection and annotation.
pub fn rechunk_scene(store: &Store, scene: &Scene) -> Result<Vec<ChunkId>> {
    let bodies = split_text(&scene.text);
    let old_ids: Vec<ChunkId> = store.chunk_ids_for_scene(&scene.id)?;
    let mut new_ids = Vec::with_capacity(bodies.len());

    for (i, body) in bodies.iter().enumerate() {
        let mut pos = scene.position;
        pos.para = Some(i as u32 + 1);
        let id = chunk_id(&scene.id, i, body);
        // Carry over entity mentions from the old chunk with the same id.
        let entities = store.chunk(&id)?.map(|c| c.entities).unwrap_or_default();
        let chunk = Chunk {
            id: id.clone(),
            scene: scene.id.clone(),
            position: pos,
            text: body.clone(),
            entities,
            embedding: None,
        };
        store.insert_chunk(&chunk)?;
        new_ids.push(id);
    }
    for id in old_ids {
        if !new_ids.contains(&id) {
            store.delete_chunk(&id)?;
        }
    }
    Ok(new_ids)
}

/// Attach an entity mention to a chunk (extraction writes these).
pub fn tag_chunk_entity(store: &Store, chunk_id: &ChunkId, entity: &EntityId) -> Result<()> {
    if let Some(mut c) = store.chunk(chunk_id)? {
        if !c.entities.contains(entity) {
            c.entities.push(entity.clone());
            store.insert_chunk(&c)?;
        }
    }
    Ok(())
}
