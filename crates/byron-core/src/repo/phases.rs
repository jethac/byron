use crate::error::{Error, Result};
use crate::ids::{EntityId, PhaseId};
use crate::model::{CharacterCardData, VoicePhase};
use crate::position::Position;
use crate::scope::{Scope, ScopedTable};
use crate::store::Store;
use rusqlite::params_from_iter;

fn map_phase(row: &rusqlite::Row) -> rusqlite::Result<VoicePhase> {
    let from_s: String = row.get(3)?;
    let until_s: Option<String> = row.get(5)?;
    let card_json: String = row.get(7)?;
    let parse = |s: &str, idx: usize| -> rusqlite::Result<Position> {
        Position::parse(s).map_err(|e| {
            rusqlite::Error::FromSqlConversionFailure(idx, rusqlite::types::Type::Text, Box::new(e))
        })
    };
    let card: CharacterCardData =
        serde_json::from_str::<serde_json::Map<String, serde_json::Value>>(&card_json)
            .unwrap_or_default();
    Ok(VoicePhase {
        id: PhaseId(row.get(0)?),
        entity: EntityId(row.get(1)?),
        label: row.get(2)?,
        from: parse(&from_s, 3)?,
        until: until_s.as_deref().map(|s| parse(s, 5)).transpose()?,
        card,
        examples_from_prose: row.get::<_, i64>(8)? != 0,
    })
}

impl Store {
    /// Upsert a voice phase. Overlapping phases for the same entity are
    /// rejected (TDD §7.2): a phase's [from, until) may not intersect another's.
    pub fn upsert_phase(&self, p: &VoicePhase) -> Result<()> {
        let my_from = p.from.sort_key();
        let my_until = p
            .until
            .map(|u| u.sort_key())
            .unwrap_or_else(|| "\u{ffff}".to_string());
        let overlap: i64 = self.conn.query_row(
            "SELECT count(*) FROM voice_phases
             WHERE entity = ? AND id != ?
               AND from_sort < ? AND COALESCE(until_sort, char(0x10ffff)) > ?",
            rusqlite::params![p.entity.as_str(), p.id.as_str(), my_until, my_from],
            |r| r.get(0),
        )?;
        if overlap > 0 {
            return Err(Error::Invariant(format!(
                "voice phase {} for {} overlaps an existing phase",
                p.id, p.entity
            )));
        }
        self.conn.execute(
            "INSERT INTO voice_phases (id, entity, label, from_pos, from_sort, until_pos, until_sort, card_json, examples_from_prose)
             VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9)
             ON CONFLICT(id) DO UPDATE SET entity=excluded.entity, label=excluded.label,
                from_pos=excluded.from_pos, from_sort=excluded.from_sort,
                until_pos=excluded.until_pos, until_sort=excluded.until_sort,
                card_json=excluded.card_json, examples_from_prose=excluded.examples_from_prose",
            rusqlite::params![
                p.id.as_str(), p.entity.as_str(), p.label,
                p.from.to_string(), p.from.sort_key(),
                p.until.map(|u| u.to_string()), p.until.map(|u| u.sort_key()),
                serde_json::to_string(&p.card)?, p.examples_from_prose as i64
            ],
        )?;
        Ok(())
    }

    /// Phases visible under `scope`. For Translator kits the card's
    /// `system_prompt` field is stripped (TDD §4.1 — never exported).
    pub fn phases(&self, scope: &Scope, entity: Option<&EntityId>) -> Result<Vec<VoicePhase>> {
        let f = scope.where_for(ScopedTable::VoicePhases);
        let mut sql = format!(
            "SELECT id, entity, label, from_pos, from_sort, until_pos, until_sort, card_json, examples_from_prose
             FROM voice_phases WHERE {}",
            f.clause
        );
        let mut params = f.params;
        if let Some(e) = entity {
            sql.push_str(" AND entity = ?");
            params.push(e.as_str().to_string());
        }
        sql.push_str(" ORDER BY entity, from_sort");
        let mut st = self.conn.prepare(&sql)?;
        let rows = st.query_map(params_from_iter(params), map_phase)?;
        let mut out: Vec<VoicePhase> = rows.collect::<std::result::Result<Vec<_>, _>>()?;
        if !scope.is_author() {
            for p in &mut out {
                p.card.remove("system_prompt");
                p.card.remove("post_history_instructions");
                p.card.remove("character_book");
                // mes_example must draw only from chunks <= N: if the card
                // marks examples_from_prose, rebuild it from scoped chunks.
                if p.examples_from_prose {
                    let chunks = self.chunks_mentioning(scope, &p.entity).unwrap_or_default();
                    let example = chunks
                        .iter()
                        .take(4)
                        .map(|c| c.text.clone())
                        .collect::<Vec<_>>()
                        .join("\n\n");
                    if example.is_empty() {
                        p.card.remove("mes_example");
                    } else {
                        p.card.insert(
                            "mes_example".to_string(),
                            serde_json::Value::String(example),
                        );
                    }
                }
            }
        }
        Ok(out)
    }

    /// The phase in force at `pos` for `entity` (Author view used by
    /// extraction/voice checks).
    pub fn phase_at(&self, entity: &EntityId, pos: &Position) -> Result<Option<VoicePhase>> {
        let mut st = self.conn.prepare(
            "SELECT id, entity, label, from_pos, from_sort, until_pos, until_sort, card_json, examples_from_prose
             FROM voice_phases WHERE entity = ? AND from_sort <= ?
               AND (until_sort IS NULL OR until_sort > ?)
             ORDER BY from_sort DESC LIMIT 1",
        )?;
        let mut rows = st.query_map(
            rusqlite::params![entity.as_str(), pos.sort_key(), pos.sort_key()],
            map_phase,
        )?;
        Ok(rows.next().transpose()?)
    }
}
