use crate::error::Result;
use crate::ids::{ChunkId, FactId, MarkerId, ThreadId};
use crate::model::{Marker, MarkerKind, NoteVisibility, Span};
use crate::position::Position;
use crate::scope::{visibility_from_str, visibility_str, Scope, ScopedTable};
use crate::store::Store;
use rusqlite::params_from_iter;

fn kind_str(k: MarkerKind) -> &'static str {
    match k {
        MarkerKind::Foreshadow => "foreshadow",
        MarkerKind::Payoff => "payoff",
        MarkerKind::Motif => "motif",
        MarkerKind::Wordplay => "wordplay",
        MarkerKind::MeaningfulName => "meaningful_name",
        MarkerKind::LoadBearing => "load_bearing",
        MarkerKind::Note => "note",
    }
}

fn kind_from(s: &str) -> MarkerKind {
    match s {
        "foreshadow" => MarkerKind::Foreshadow,
        "payoff" => MarkerKind::Payoff,
        "motif" => MarkerKind::Motif,
        "wordplay" => MarkerKind::Wordplay,
        "meaningful_name" => MarkerKind::MeaningfulName,
        "load_bearing" => MarkerKind::LoadBearing,
        _ => MarkerKind::Note,
    }
}

pub(crate) fn map_marker_pub(row: &rusqlite::Row) -> rusqlite::Result<Marker> {
    let pos: String = row.get(4)?;
    let kind: String = row.get(5)?;
    let thread: Option<String> = row.get(6)?;
    let fact: Option<String> = row.get(7)?;
    let vis: String = row.get(9)?;
    Ok(Marker {
        id: MarkerId(row.get(0)?),
        span: Span {
            chunk: ChunkId(row.get(1)?),
            byte_start: row.get::<_, i64>(2)? as usize,
            byte_end: row.get::<_, i64>(3)? as usize,
        },
        position: Position::parse(&pos).map_err(|e| {
            rusqlite::Error::FromSqlConversionFailure(4, rusqlite::types::Type::Text, Box::new(e))
        })?,
        kind: kind_from(&kind),
        thread: thread.map(ThreadId),
        fact: fact.map(FactId),
        note: row.get(8)?,
        note_visibility: visibility_from_str(&vis).unwrap_or(NoteVisibility::Author),
    })
}

impl Store {
    pub fn marker(&self, id: &MarkerId) -> Result<Option<Marker>> {
        let mut st = self.conn.prepare(
            "SELECT id, chunk, byte_start, byte_end, position, kind, thread, fact, note, note_visibility
             FROM markers WHERE id = ?",
        )?;
        let mut rows = st.query_map([id.as_str()], map_marker_pub)?;
        Ok(rows.next().transpose()?)
    }

    pub fn delete_marker(&self, id: &MarkerId) -> Result<bool> {
        Ok(self
            .conn
            .execute("DELETE FROM markers WHERE id = ?", [id.as_str()])?
            > 0)
    }

    pub fn insert_marker(&self, m: &Marker) -> Result<()> {
        self.conn.execute(
            "INSERT INTO markers (id, chunk, byte_start, byte_end, position, pos_sort, kind, thread, fact, note, note_visibility)
             VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11)
             ON CONFLICT(id) DO UPDATE SET chunk=excluded.chunk, byte_start=excluded.byte_start,
                byte_end=excluded.byte_end, position=excluded.position, pos_sort=excluded.pos_sort,
                kind=excluded.kind, thread=excluded.thread, fact=excluded.fact,
                note=excluded.note, note_visibility=excluded.note_visibility",
            rusqlite::params![
                m.id.as_str(), m.span.chunk.as_str(), m.span.byte_start as i64,
                m.span.byte_end as i64, m.position.to_string(), m.position.sort_key(),
                kind_str(m.kind), m.thread.as_ref().map(|t| t.as_str()),
                m.fact.as_ref().map(|f| f.as_str()), m.note,
                visibility_str(m.note_visibility),
            ],
        )?;
        Ok(())
    }

    /// Markers visible under `scope`. `note` is gated by `note_visibility`:
    /// the scope sees the note only when its implied read level >= the note's
    /// visibility; translator kits additionally honour `redact.marker_note_min`.
    ///
    /// Thread/fact links are filtered at this same boundary (#100): a visible
    /// marker must not reference rows the scope cannot see (future facts,
    /// not-yet-opened or bunny threads), or scoped kits would leak hidden ids
    /// and fail referential import. Links to genuinely visible rows are kept.
    pub fn markers(&self, scope: &Scope, chunk: Option<&ChunkId>) -> Result<Vec<Marker>> {
        let f = scope.where_for(ScopedTable::Markers);
        let mut sql = format!(
            "SELECT id, chunk, byte_start, byte_end, position, kind, thread, fact, note, note_visibility
             FROM markers WHERE {}",
            f.clause
        );
        let mut params = f.params;
        if let Some(c) = chunk {
            sql.push_str(" AND chunk = ?");
            params.push(c.as_str().to_string());
        }
        sql.push_str(" ORDER BY pos_sort, byte_start");
        let mut st = self.conn.prepare(&sql)?;
        let rows = st.query_map(params_from_iter(params), map_marker_pub)?;
        let mut out: Vec<Marker> = rows.collect::<std::result::Result<Vec<_>, _>>()?;
        let level = scope.note_level();
        let min = scope.marker_note_min();
        let (visible_facts, visible_threads): (
            Option<std::collections::HashSet<String>>,
            Option<std::collections::HashSet<String>>,
        ) = if scope.is_author() {
            (None, None)
        } else {
            (
                Some(
                    self.facts(scope, None, None)?
                        .into_iter()
                        .map(|f| f.id.0)
                        .collect(),
                ),
                Some(
                    self.threads(scope, true)?
                        .into_iter()
                        .map(|t| t.id.0)
                        .collect(),
                ),
            )
        };
        for m in &mut out {
            if m.note_visibility > level || m.note_visibility < min {
                m.note.clear();
            }
            if let Some(facts) = &visible_facts {
                if m.fact.as_ref().is_some_and(|f| !facts.contains(&f.0)) {
                    m.fact = None;
                }
            }
            if let Some(threads) = &visible_threads {
                if m.thread.as_ref().is_some_and(|t| !threads.contains(&t.0)) {
                    m.thread = None;
                }
            }
        }
        Ok(out)
    }
}
