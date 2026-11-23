//! Stable chunker (TDD §3.3 / issue: chunks carry `pos`, ids are content
//! addressed so re-chunking a scene preserves marker spans where text is
//! unchanged).
//!
//! Strategy: split scene text on blank lines into paragraph groups of at
//! most ~2000 chars. A chunk's id is `ch_<SipHash-1-3>` of
//! (scene_id, chunk_index, text) — identical text at the same index reuses
//! the id, so markers survive edits elsewhere in the scene. The hash is
//! specified here, byte for byte (see [`chunk_id_for`]), because the ids are
//! persisted outside this process: in stores, kits and translator returns.

use crate::error::Result;
use crate::ids::{ChunkId, EntityId, SceneId};
use crate::model::{Chunk, Scene};
use crate::store::Store;

pub const CHUNK_TARGET_CHARS: usize = 1600;
pub const CHUNK_MAX_CHARS: usize = 2400;

fn chunk_id(scene: &SceneId, index: usize, text: &str) -> ChunkId {
    let scene = scene.as_str().as_bytes();
    let text = text.as_bytes();
    let mut bytes = Vec::with_capacity(scene.len() + text.len() + 10);
    bytes.extend_from_slice(scene);
    bytes.push(0xFF);
    bytes.extend_from_slice(&(index as u64).to_le_bytes());
    bytes.extend_from_slice(text);
    bytes.push(0xFF);
    ChunkId(format!("ch_{:016x}", siphash13_zero_key(&bytes)))
}

/// SipHash-1-3 (one compression round, three finalization rounds) with the
/// all-zero 128-bit key, 64-bit output. Written out here rather than taken
/// from `std::hash::DefaultHasher`, whose algorithm std leaves unspecified:
/// chunk ids must not depend on the toolchain.
fn siphash13_zero_key(data: &[u8]) -> u64 {
    // The initialization constants XORed with a zero key.
    let mut v0: u64 = 0x736f_6d65_7073_6575;
    let mut v1: u64 = 0x646f_7261_6e64_6f6d;
    let mut v2: u64 = 0x6c79_6765_6e65_7261;
    let mut v3: u64 = 0x7465_6462_7974_6573;

    macro_rules! sipround {
        () => {
            v0 = v0.wrapping_add(v1);
            v1 = v1.rotate_left(13);
            v1 ^= v0;
            v0 = v0.rotate_left(32);
            v2 = v2.wrapping_add(v3);
            v3 = v3.rotate_left(16);
            v3 ^= v2;
            v0 = v0.wrapping_add(v3);
            v3 = v3.rotate_left(21);
            v3 ^= v0;
            v2 = v2.wrapping_add(v1);
            v1 = v1.rotate_left(17);
            v1 ^= v2;
            v2 = v2.rotate_left(32);
        };
    }

    let (words, tail) = data.as_chunks::<8>();
    for word in words {
        let m = u64::from_le_bytes(*word);
        v3 ^= m;
        sipround!();
        v0 ^= m;
    }
    // Final word: the remaining 0..=7 bytes, little-endian, with the low
    // byte of the total length in the top byte.
    let mut last = (data.len() as u64 & 0xFF) << 56;
    for (i, byte) in tail.iter().enumerate() {
        last |= u64::from(*byte) << (8 * i);
    }
    v3 ^= last;
    sipround!();
    v0 ^= last;

    v2 ^= 0xFF;
    sipround!();
    sipround!();
    sipround!();
    v0 ^ v1 ^ v2 ^ v3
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

/// Content-addressed id of chunk `index` (0-based) of scene `scene` with
/// body `text` — the one definition every producer and consumer shares:
///
/// ```text
/// "ch_" + 16 lowercase hex digits of SipHash-1-3, zero key, over
/// scene_id UTF-8 || 0xFF || index as u64 little-endian || text UTF-8 || 0xFF
/// ```
///
/// These ids are persisted (stores, kits, translator returns, Housecat
/// segments), so the definition is fixed. It yields exactly the ids earlier
/// builds produced through `std::hash::DefaultHasher` on 64-bit
/// little-endian targets; `tests/chunk_id_golden.rs` holds vectors recorded
/// from that implementation, and existing stores need no migration.
pub fn chunk_id_for(scene: &SceneId, index: usize, text: &str) -> ChunkId {
    chunk_id(scene, index, text)
}

/// Deterministically chunk scene text without a store: `(id, position, body)`
/// per chunk, exactly as [`rechunk_scene`] would store them (paragraph index
/// `i` maps to `position.para = i + 1`). Store-free consumers (kit readers)
/// use this so they can never diverge from the author side.
pub fn chunk_scene_text(
    scene: &SceneId,
    scene_position: crate::Position,
    text: &str,
) -> Vec<(ChunkId, crate::Position, String)> {
    split_text(text)
        .into_iter()
        .enumerate()
        .map(|(i, body)| {
            let mut pos = scene_position;
            pos.para = Some(i as u32 + 1);
            (chunk_id(scene, i, &body), pos, body)
        })
        .collect()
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
