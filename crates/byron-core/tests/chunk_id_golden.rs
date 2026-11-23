//! Golden vectors for the content-addressed chunk id.
//!
//! Chunk ids are persisted in author stores, kits (marker spans),
//! translator returns and Housecat segments. They are
//!
//! ```text
//! "ch_" + 16 lowercase hex digits of SipHash-1-3, zero key, over
//! scene_id UTF-8 || 0xFF || chunk index as u64 little-endian || body UTF-8 || 0xFF
//! ```
//!
//! The vectors below were recorded on 2026-11-23 from the ORIGINAL
//! implementation, which hashed `(scene id, index, text)` through
//! `std::hash::DefaultHasher` (rustc 1.98.1, x86_64 Windows), before the
//! chunker switched to its own SipHash-1-3. An independent SipHash-1-3 over
//! the byte string above gave the same four values. They are therefore the
//! proof that the explicit hash changed no id. Do NOT update these values to
//! make the test pass: a change here is a format migration.

use byron_core::chunker::{chunk_id_for, chunk_scene_text};
use byron_core::ids::SceneId;
use byron_core::Position;

#[test]
fn chunk_ids_match_the_pinned_vectors() {
    let scene = SceneId::from_string("01HZZZZZZZZZZZZZZZZZZZZZZZ");
    let cases: [(usize, &str, &str); 4] = [
        (0, "Alice stepped off the boat.", "ch_04e0dc2df0031b4d"),
        (1, "Alice stepped off the boat.", "ch_bbcf2aa2ed3740e7"),
        (0, "", "ch_2f62aaff4cada6cd"),
        (
            7,
            "船が港に着いた。\n\n「ヴェイン船長」",
            "ch_a9dab11d140956dc",
        ),
    ];
    for (index, text, expected) in cases {
        assert_eq!(
            chunk_id_for(&scene, index, text).as_str(),
            expected,
            "index {index}, text {text:?}"
        );
    }
}

#[test]
fn store_free_chunking_numbers_paragraph_positions_from_one() {
    let scene = SceneId::from_string("scene-a");
    let long = "x".repeat(1700);
    let text = format!("{long}\n\nsecond\n\n\n\nthird");
    let chunks = chunk_scene_text(&scene, Position::new(2, 5, 3), &text);
    assert_eq!(chunks.len(), 2);
    assert_eq!(chunks[0].1, Position::para_pos(2, 5, 3, 1));
    assert_eq!(chunks[1].1, Position::para_pos(2, 5, 3, 2));
    assert_eq!(chunks[0].2, long);
    assert_eq!(chunks[1].2, "second\n\nthird");
    assert_eq!(chunks[0].0, chunk_id_for(&scene, 0, &long));
    assert_eq!(chunks[1].0, chunk_id_for(&scene, 1, "second\n\nthird"));
}

/// The explicit hash against the implementation it replaced, over inputs of
/// every length class (SipHash treats the tail bytes specially) and
/// multi-byte text. Ignored by default because it compares against
/// `DefaultHasher`, which std may change; it is the on-demand check that
/// "today's std and the pinned definition agree", and it was run when the
/// chunker switched. The golden vectors above are the permanent guard.
#[test]
#[ignore = "compares against std's unspecified DefaultHasher; run on demand"]
fn explicit_hash_matches_the_default_hasher_it_replaced() {
    use std::hash::{Hash, Hasher};

    fn legacy(scene: &str, index: usize, text: &str) -> String {
        let mut h = std::collections::hash_map::DefaultHasher::new();
        scene.hash(&mut h);
        index.hash(&mut h);
        text.hash(&mut h);
        format!("ch_{:016x}", h.finish())
    }

    // Small deterministic generator: no extra dependency, same inputs every run.
    let mut state: u64 = 0x9E37_79B9_7F4A_7C15;
    let mut next = move || {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        state
    };
    let alphabet: Vec<char> = "abc XYZ.\n\u{e9}\u{8239}\u{304c}\u{1f30a}"
        .chars()
        .collect();
    let mut checked = 0;
    for scene_len in 0..40usize {
        for text_len in 0..120usize {
            let scene: String = (0..scene_len)
                .map(|_| alphabet[(next() % alphabet.len() as u64) as usize])
                .collect();
            let text: String = (0..text_len)
                .map(|_| alphabet[(next() % alphabet.len() as u64) as usize])
                .collect();
            let index = (next() % 5000) as usize;
            assert_eq!(
                chunk_id_for(&SceneId::from_string(scene.clone()), index, &text).as_str(),
                legacy(&scene, index, &text),
                "scene {scene:?} index {index} text {text:?}"
            );
            checked += 1;
        }
    }
    assert_eq!(checked, 4800);
}
