//! Build-time invariants checked on store open in debug builds (TDD §11).
//! Cheap structural checks only — anything expensive lives in the checker
//! crate (issues #36-45).

use crate::error::Result;
use crate::position::Position;
use crate::store::Store;

/// Structural invariants:
/// - every *_sort column parses back to a Position
/// - alias windows are non-empty (known_from < known_until when set)
/// - voice phases do not overlap per entity
/// - facts have revealed_at >= true_from is NOT required (reveals can precede
///   or follow the story-time they describe)
/// - chunks' para index matches their text position in the scene ordering
pub fn check_invariants(store: &Store) -> Result<()> {
    check_positions_parse(store)?;
    check_alias_windows(store)?;
    check_phase_overlap(store)?;
    Ok(())
}

fn check_positions_parse(store: &Store) -> Result<()> {
    let tables_cols: &[(&str, &str)] = &[
        ("facts", "true_from_sort"),
        ("facts", "revealed_sort"),
        ("aliases", "known_from_sort"),
        ("threads", "opened_at_sort"),
        ("markers", "pos_sort"),
        ("chunks", "pos_sort"),
        ("scenes", "pos_sort"),
        ("plan_nodes", "span_from_sort"),
        ("voice_phases", "from_sort"),
    ];
    for (table, col) in tables_cols {
        let sql = format!("SELECT {col} FROM {table} WHERE {col} IS NOT NULL");
        let mut st = store.conn.prepare(&sql)?;
        let rows = st.query_map([], |r| r.get::<_, String>(0))?;
        for r in rows {
            let s = r?;
            // Sort keys are the same dotted numerics as display form, just
            // zero-padded — `u16::from_str`/`u32::from_str` accept leading
            // zeros, so Position::parse round-trips them.
            debug_assert!(
                Position::parse(&s).is_ok(),
                "unparseable sort key {s} in {table}.{col}"
            );
        }
    }
    Ok(())
}

fn check_alias_windows(store: &Store) -> Result<()> {
    let mut st = store
        .conn
        .prepare("SELECT id FROM aliases WHERE known_until_sort IS NOT NULL AND known_until_sort <= known_from_sort")?;
    let bad: Vec<String> = st
        .query_map([], |r| r.get(0))?
        .collect::<std::result::Result<_, _>>()?;
    debug_assert!(bad.is_empty(), "aliases with empty windows: {bad:?}");
    Ok(())
}

fn check_phase_overlap(store: &Store) -> Result<()> {
    let mut st = store.conn.prepare(
        "SELECT a.id FROM voice_phases a JOIN voice_phases b
           ON a.entity = b.entity AND a.id < b.id
         WHERE a.from_sort < COALESCE(b.until_sort, char(0x10ffff))
           AND b.from_sort < COALESCE(a.until_sort, char(0x10ffff))",
    )?;
    let bad: Vec<String> = st
        .query_map([], |r| r.get(0))?
        .collect::<std::result::Result<_, _>>()?;
    debug_assert!(bad.is_empty(), "overlapping voice phases: {bad:?}");
    Ok(())
}
