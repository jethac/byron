use crate::error::Result;
use crate::ids::{EntityId, ThreadId};
use crate::model::{Thread, ThreadStatus};
use crate::position::Position;
use crate::scope::{Scope, ScopedTable};
use crate::store::Store;
use rusqlite::params_from_iter;

fn status_str(s: ThreadStatus) -> &'static str {
    match s {
        ThreadStatus::Bunny => "bunny",
        ThreadStatus::Open => "open",
        ThreadStatus::Paid => "paid",
        ThreadStatus::Dropped => "dropped",
    }
}

fn status_from(s: &str) -> ThreadStatus {
    match s {
        "open" => ThreadStatus::Open,
        "paid" => ThreadStatus::Paid,
        "dropped" => ThreadStatus::Dropped,
        _ => ThreadStatus::Bunny,
    }
}

fn map_thread(row: &rusqlite::Row, titles_hidden: bool) -> rusqlite::Result<Thread> {
    let opened: Option<String> = row.get(3)?;
    let paid: Option<String> = row.get(5)?;
    let entities_json: String = row.get(9)?;
    let parse_pos = |s: &str, idx: usize| -> rusqlite::Result<Position> {
        Position::parse(s).map_err(|e| {
            rusqlite::Error::FromSqlConversionFailure(idx, rusqlite::types::Type::Text, Box::new(e))
        })
    };
    Ok(Thread {
        id: ThreadId(row.get(0)?),
        title: if titles_hidden {
            String::new()
        } else {
            row.get(1)?
        },
        status: status_from(&row.get::<_, String>(2)?),
        opened_at: opened.as_deref().map(|s| parse_pos(s, 3)).transpose()?,
        paid_at: paid.as_deref().map(|s| parse_pos(s, 5)).transpose()?,
        max_gap: row.get::<_, Option<i64>>(7)?.map(|v| v as u32),
        load_bearing: row.get::<_, i64>(8)? != 0,
        entities: serde_json::from_str::<Vec<String>>(&entities_json)
            .unwrap_or_default()
            .into_iter()
            .map(EntityId)
            .collect(),
        notes: row.get(10)?,
    })
}

impl Store {
    pub fn upsert_thread(&self, t: &Thread) -> Result<()> {
        let entities =
            serde_json::to_string(&t.entities.iter().map(|e| e.as_str()).collect::<Vec<_>>())?;
        self.conn.execute(
            "INSERT INTO threads (id, title, status, opened_at, opened_at_sort, paid_at, paid_at_sort,
                max_gap, load_bearing, entities, notes)
             VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11)
             ON CONFLICT(id) DO UPDATE SET title=excluded.title, status=excluded.status,
                opened_at=excluded.opened_at, opened_at_sort=excluded.opened_at_sort,
                paid_at=excluded.paid_at, paid_at_sort=excluded.paid_at_sort,
                max_gap=excluded.max_gap, load_bearing=excluded.load_bearing,
                entities=excluded.entities, notes=excluded.notes",
            rusqlite::params![
                t.id.as_str(), t.title, status_str(t.status),
                t.opened_at.map(|p| p.to_string()), t.opened_at.map(|p| p.sort_key()),
                t.paid_at.map(|p| p.to_string()), t.paid_at.map(|p| p.sort_key()),
                t.max_gap.map(|v| v as i64), t.load_bearing as i64, entities, t.notes
            ],
        )?;
        Ok(())
    }

    /// Threads visible under scope. Thread titles are notes-adjacent
    /// (TDD §4.2): hidden entirely when the scope's redaction asks for it.
    ///
    /// Settlement is projected as-of-N at non-Author scopes (#100): a row
    /// admitted by the eligibility predicate reads `Paid`/`paid_at` only when
    /// a present `paid_at` sorts at or before the scope bound — otherwise
    /// (including a `paid` row with no date) it reads `Open`/`None`, since a
    /// past-bound reader cannot prove settlement preceded N. Row eligibility,
    /// title/notes masking and dropped semantics are unchanged; Author rows
    /// are verbatim. Kits and the checker read through this boundary.
    pub fn threads(&self, scope: &Scope, include_dropped: bool) -> Result<Vec<Thread>> {
        let f = scope.where_for(ScopedTable::Threads);
        let titles_hidden = matches!(scope, Scope::Translator { redact, .. } if redact.hide_thread_titles)
            || !scope.is_author();
        let notes_col = if scope.is_author() {
            "notes"
        } else {
            "'' AS notes"
        };
        let mut params = f.params;
        let (status_col, paid_col) = if scope.is_author() {
            ("status".to_string(), "paid_at".to_string())
        } else {
            // The SELECT placeholders bind before the WHERE params.
            let bound = scope
                .upto()
                .expect("non-Author scopes carry a bound")
                .sort_key();
            params.push(bound.clone());
            params.push(bound);
            (
                "CASE WHEN status = 'paid' AND paid_at_sort IS NOT NULL \
                     AND paid_at_sort <= ? THEN 'paid' \
                     WHEN status = 'paid' THEN 'open' ELSE status END AS status"
                    .to_string(),
                "CASE WHEN status = 'paid' AND paid_at_sort IS NOT NULL \
                     AND paid_at_sort <= ? THEN paid_at ELSE NULL END AS paid_at"
                    .to_string(),
            )
        };
        let mut sql = format!(
            "SELECT id, title, {status_col}, opened_at, opened_at_sort, {paid_col}, paid_at_sort,
                max_gap, load_bearing, entities, {notes_col} FROM threads WHERE {}",
            f.clause
        );
        if !include_dropped {
            sql.push_str(" AND status != 'dropped'");
        }
        sql.push_str(" ORDER BY opened_at_sort");
        let mut st = self.conn.prepare(&sql)?;
        let rows = st.query_map(params_from_iter(params), |r| map_thread(r, titles_hidden))?;
        rows.collect::<std::result::Result<Vec<_>, _>>()
            .map_err(Into::into)
    }

    /// Tracker: open threads last touched before `before`, i.e. no visible
    /// marker on this thread after `before` (TDD §6.4).
    pub fn overdue_threads(
        &self,
        scope: &Scope,
        before: &Position,
    ) -> Result<Vec<(Thread, Option<Position>)>> {
        let threads = self.threads(scope, false)?;
        let mut out = Vec::new();
        for t in threads {
            let max_pos: Option<String> = self.conn.query_row(
                "SELECT MAX(pos_sort) FROM markers WHERE thread = ?",
                [t.id.as_str()],
                |r| r.get(0),
            )?;
            let last = max_pos.map(|s| Position::parse(&s)).transpose()?;
            let stale = match last {
                None => true,
                Some(p) => p <= *before,
            };
            if stale {
                out.push((t, last));
            }
        }
        Ok(out)
    }

    /// Markers that reference no thread (orphans feed the Planner, TDD §6.4).
    pub fn orphan_markers(&self, scope: &Scope) -> Result<Vec<crate::model::Marker>> {
        let f = scope.where_for(ScopedTable::Markers);
        let sql = format!(
            "SELECT id, chunk, byte_start, byte_end, position, kind, thread, fact, note, note_visibility
             FROM markers WHERE {} AND thread IS NULL",
            f.clause
        );
        let mut st = self.conn.prepare(&sql)?;
        let rows = st.query_map(params_from_iter(f.params), |r| {
            crate::repo::markers::map_marker_pub(r)
        })?;
        rows.collect::<std::result::Result<Vec<_>, _>>()
            .map_err(Into::into)
    }
}
