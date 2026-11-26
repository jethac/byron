use crate::error::Result;
use crate::ids::{EntityId, FactId};
use crate::model::{Confidence, Fact, FactObject, Provenance};
use crate::position::{Position, StoryTime};
use crate::scope::{Scope, ScopedTable};
use crate::store::Store;
use rusqlite::params_from_iter;

const FACT_COLS: &str = "id, subject, predicate, object_kind, object_entity, object_literal,
    true_from, true_from_sort, true_until, true_until_sort, revealed_at, revealed_sort,
    known_by, provenance_kind, provenance_detail, confidence, note, when_label";

fn pos_from_row(s: &str, idx: usize) -> rusqlite::Result<Position> {
    Position::parse(s).map_err(|e| {
        rusqlite::Error::FromSqlConversionFailure(idx, rusqlite::types::Type::Text, Box::new(e))
    })
}

fn map_fact(row: &rusqlite::Row) -> rusqlite::Result<Fact> {
    let object_kind: String = row.get(3)?;
    let object_entity: Option<String> = row.get(4)?;
    let object_literal: Option<String> = row.get(5)?;
    let object = match object_kind.as_str() {
        "entity" => FactObject::Entity(EntityId(object_entity.unwrap_or_default())),
        _ => FactObject::Literal(object_literal.unwrap_or_default()),
    };
    let true_from: String = row.get(6)?;
    let true_until: Option<String> = row.get(8)?;
    let revealed_at: String = row.get(10)?;
    let known_by_json: String = row.get(12)?;
    let prov_kind: String = row.get(13)?;
    let prov_detail: Option<String> = row.get(14)?;
    let confidence: String = row.get(15)?;

    let known_by: Vec<EntityId> = serde_json::from_str::<Vec<String>>(&known_by_json)
        .unwrap_or_default()
        .into_iter()
        .map(EntityId)
        .collect();

    let provenance = match prov_kind.as_str() {
        "extracted" => {
            match prov_detail
                .as_deref()
                .and_then(|detail| serde_json::from_str::<Provenance>(detail).ok())
            {
                Some(provenance @ Provenance::Extracted { .. }) => provenance,
                _ => {
                    // Older databases stored model[:chunk] without escaping.
                    let (model, chunk) =
                        match prov_detail.as_deref().map(|detail| detail.split_once(':')) {
                            Some(Some((model, chunk))) => (
                                model.to_string(),
                                Some(crate::ids::ChunkId(chunk.to_string())),
                            ),
                            _ => (prov_detail.clone().unwrap_or_default(), None),
                        };
                    Provenance::Extracted { model, chunk }
                }
            }
        }
        "imported" => Provenance::Imported {
            source: prov_detail.clone().unwrap_or_default(),
        },
        _ => Provenance::Author,
    };

    Ok(Fact {
        id: FactId(row.get(0)?),
        subject: EntityId(row.get(1)?),
        predicate: row.get(2)?,
        object,
        true_from: pos_from_row(&true_from, 6)?,
        true_until: true_until
            .as_deref()
            .map(Position::parse)
            .transpose()
            .map_err(|e| {
                rusqlite::Error::FromSqlConversionFailure(
                    8,
                    rusqlite::types::Type::Text,
                    Box::new(e),
                )
            })?,
        revealed_at: pos_from_row(&revealed_at, 10)?,
        known_by,
        provenance,
        confidence: match confidence.as_str() {
            "proposed" => Confidence::Proposed,
            "disputed" => Confidence::Disputed,
            _ => Confidence::Asserted,
        },
        note: row.get(16)?,
        when: row.get::<_, Option<String>>(17)?.map(StoryTime),
    })
}

impl Store {
    pub fn insert_fact(&self, f: &Fact) -> Result<()> {
        let (obj_kind, obj_ent, obj_lit) = match &f.object {
            FactObject::Entity(e) => ("entity", Some(e.as_str().to_string()), None),
            FactObject::Literal(l) => ("literal", None, Some(l.clone())),
        };
        let (pk, pd) = match &f.provenance {
            Provenance::Author => ("author", None),
            Provenance::Extracted { .. } => {
                ("extracted", Some(serde_json::to_string(&f.provenance)?))
            }
            Provenance::Imported { source } => ("imported", Some(source.clone())),
        };
        let known_by =
            serde_json::to_string(&f.known_by.iter().map(|e| e.as_str()).collect::<Vec<_>>())?;
        let conf = match f.confidence {
            Confidence::Asserted => "asserted",
            Confidence::Proposed => "proposed",
            Confidence::Disputed => "disputed",
        };
        self.conn.execute(
            "INSERT INTO facts (id, subject, predicate, object_kind, object_entity, object_literal,
                true_from, true_from_sort, true_until, true_until_sort, revealed_at, revealed_sort,
                known_by, provenance_kind, provenance_detail, confidence, note, when_label)
             VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13,?14,?15,?16,?17,?18)
             ON CONFLICT(id) DO UPDATE SET
                subject=excluded.subject, predicate=excluded.predicate, object_kind=excluded.object_kind,
                object_entity=excluded.object_entity, object_literal=excluded.object_literal,
                true_from=excluded.true_from, true_from_sort=excluded.true_from_sort,
                true_until=excluded.true_until, true_until_sort=excluded.true_until_sort,
                revealed_at=excluded.revealed_at, revealed_sort=excluded.revealed_sort,
                known_by=excluded.known_by, provenance_kind=excluded.provenance_kind,
                provenance_detail=excluded.provenance_detail, confidence=excluded.confidence,
                note=excluded.note, when_label=excluded.when_label",
            rusqlite::params![
                f.id.as_str(),
                f.subject.as_str(),
                f.predicate,
                obj_kind,
                obj_ent,
                obj_lit,
                f.true_from.to_string(),
                f.true_from.sort_key(),
                f.true_until.map(|p| p.to_string()),
                f.true_until.map(|p| p.sort_key()),
                f.revealed_at.to_string(),
                f.revealed_at.sort_key(),
                known_by,
                pk,
                pd,
                conf,
                f.note,
                f.when.as_ref().map(|w| w.0.clone()),
            ],
        )?;
        // Keep the fact FTS side table in sync.
        self.conn
            .execute("DELETE FROM fact_fts WHERE fact_id = ?", [f.id.as_str()])?;
        self.conn.execute(
            "INSERT INTO fact_fts (fact_id, predicate, object_text, note) VALUES (?1,?2,?3,?4)",
            rusqlite::params![
                f.id.as_str(),
                f.predicate,
                obj_lit.unwrap_or_default(),
                f.note
            ],
        )?;
        Ok(())
    }

    pub fn fact(&self, id: &FactId, scope: &Scope) -> Result<Option<Fact>> {
        let f = scope.where_for(ScopedTable::Facts);
        let sql = format!(
            "SELECT {FACT_COLS} FROM facts WHERE id = ? AND {}",
            f.clause
        );
        let mut params = vec![id.as_str().to_string()];
        params.extend(f.params);
        let mut st = self.conn.prepare(&sql)?;
        let mut rows = st.query_map(params_from_iter(params), map_fact)?;
        Ok(rows.next().transpose()?)
    }

    /// Facts visible under `scope`, optionally filtered to one subject.
    /// Predicate is the only horizontal slice (TDD §4.1).
    pub fn facts(
        &self,
        scope: &Scope,
        subject: Option<&EntityId>,
        predicate: Option<&str>,
    ) -> Result<Vec<Fact>> {
        let f = scope.where_for(ScopedTable::Facts);
        let mut sql = format!("SELECT {FACT_COLS} FROM facts WHERE {}", f.clause);
        let mut params = f.params;
        if let Some(s) = subject {
            sql.push_str(" AND subject = ?");
            params.push(s.as_str().to_string());
        }
        if let Some(p) = predicate {
            sql.push_str(" AND predicate = ?");
            params.push(p.to_string());
        }
        sql.push_str(" ORDER BY revealed_sort, id");
        let mut st = self.conn.prepare(&sql)?;
        let rows = st.query_map(params_from_iter(params), map_fact)?;
        rows.collect::<std::result::Result<Vec<_>, _>>()
            .map_err(Into::into)
    }

    /// Facts where `entity` is the subject OR the object (graph expansion leg).
    pub fn facts_about(&self, scope: &Scope, entity: &EntityId) -> Result<Vec<Fact>> {
        let f = scope.where_for(ScopedTable::Facts);
        let sql = format!(
            "SELECT {FACT_COLS} FROM facts WHERE {} AND (subject = ? OR object_entity = ?)
             ORDER BY revealed_sort, id",
            f.clause
        );
        let mut params = f.params;
        params.push(entity.as_str().to_string());
        params.push(entity.as_str().to_string());
        let mut st = self.conn.prepare(&sql)?;
        let rows = st.query_map(params_from_iter(params), map_fact)?;
        rows.collect::<std::result::Result<Vec<_>, _>>()
            .map_err(Into::into)
    }

    /// Raw FTS5 match on fact side table, then scope-filtered.
    pub fn search_facts(&self, scope: &Scope, query: &str, limit: usize) -> Result<Vec<Fact>> {
        let f = scope.where_for(ScopedTable::Facts);
        let sql = format!(
            "SELECT {FACT_COLS} FROM facts
             WHERE {} AND facts.id IN (
               SELECT ff.fact_id FROM fact_fts ff WHERE fact_fts MATCH ?
             )
             ORDER BY revealed_sort LIMIT ?",
            f.clause
        );
        let mut params = f.params;
        params.push(query.to_string());
        params.push(limit.to_string());
        let mut st = self.conn.prepare(&sql)?;
        let rows = st.query_map(params_from_iter(params), map_fact)?;
        rows.collect::<std::result::Result<Vec<_>, _>>()
            .map_err(Into::into)
    }

    /// Temporal slice: facts true at story-time T among those revealed by the
    /// scope's position (TDD §4.2 "what was true at story-time T").
    pub fn facts_true_at(
        &self,
        scope: &Scope,
        entity: &EntityId,
        story_time: &Position,
    ) -> Result<Vec<Fact>> {
        let f = scope.where_for(ScopedTable::Facts);
        let sql = format!(
            "SELECT {FACT_COLS} FROM facts WHERE {} AND subject = ?
             AND true_from_sort <= ? AND (true_until_sort IS NULL OR true_until_sort > ?)
             ORDER BY true_from_sort",
            f.clause
        );
        let mut params = f.params;
        params.push(entity.as_str().to_string());
        params.push(story_time.sort_key());
        params.push(story_time.sort_key());
        let mut st = self.conn.prepare(&sql)?;
        let rows = st.query_map(params_from_iter(params), map_fact)?;
        rows.collect::<std::result::Result<Vec<_>, _>>()
            .map_err(Into::into)
    }

    /// Late reveal detector support: revealed > true window boundary (TDD §6.1).
    /// Returns facts whose `revealed_at` falls inside (from, to].
    pub fn facts_revealed_between(
        &self,
        scope: &Scope,
        from: &Position,
        to: &Position,
    ) -> Result<Vec<Fact>> {
        let f = scope.where_for(ScopedTable::Facts);
        let sql = format!(
            "SELECT {FACT_COLS} FROM facts WHERE {}
             AND revealed_sort > ? AND revealed_sort <= ?
             ORDER BY revealed_sort",
            f.clause
        );
        let mut params = f.params;
        params.push(from.sort_key());
        params.push(to.sort_key());
        let mut st = self.conn.prepare(&sql)?;
        let rows = st.query_map(params_from_iter(params), map_fact)?;
        rows.collect::<std::result::Result<Vec<_>, _>>()
            .map_err(Into::into)
    }

    /// Contradiction detector support: all asserted facts about subject+pred
    /// regardless of scope visibility (checker runs Author-side).
    pub fn facts_for_check(
        &self,
        subject: &EntityId,
        predicate: Option<&str>,
    ) -> Result<Vec<Fact>> {
        let mut sql =
            format!("SELECT {FACT_COLS} FROM facts WHERE subject = ? AND confidence != 'proposed'");
        let mut params = vec![subject.as_str().to_string()];
        if let Some(p) = predicate {
            sql.push_str(" AND predicate = ?");
            params.push(p.to_string());
        }
        let mut st = self.conn.prepare(&sql)?;
        let rows = st.query_map(params_from_iter(params), map_fact)?;
        rows.collect::<std::result::Result<Vec<_>, _>>()
            .map_err(Into::into)
    }

    pub fn delete_fact(&self, id: &FactId) -> Result<()> {
        self.atomic(|s| {
            // Clear marker references so FK constraints never block deletion.
            s.conn.execute(
                "UPDATE markers SET fact = NULL WHERE fact = ?",
                [id.as_str()],
            )?;
            // Also prune references from plan_nodes link arrays.
            let mut st = s
                .conn
                .prepare("SELECT id, facts_to_establish, facts_to_plant FROM plan_nodes")?;
            let rows: Vec<(String, String, String)> = st
                .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?
                .collect::<std::result::Result<Vec<_>, _>>()?;
            drop(st);
            for (nid, fte_json, ftp_json) in rows {
                let mut fte: Vec<String> = serde_json::from_str(&fte_json).unwrap_or_default();
                let mut ftp: Vec<String> = serde_json::from_str(&ftp_json).unwrap_or_default();
                let before = (fte.len(), ftp.len());
                fte.retain(|x| x != id.as_str());
                ftp.retain(|x| x != id.as_str());
                if (fte.len(), ftp.len()) != before {
                    s.conn.execute(
                        "UPDATE plan_nodes SET facts_to_establish = ?1, facts_to_plant = ?2 WHERE id = ?3",
                        rusqlite::params![
                            serde_json::to_string(&fte)?,
                            serde_json::to_string(&ftp)?,
                            nid
                        ],
                    )?;
                }
            }
            s.conn
                .execute("DELETE FROM facts WHERE id = ?", [id.as_str()])?;
            s.conn
                .execute("DELETE FROM fact_fts WHERE fact_id = ?", [id.as_str()])?;
            Ok(())
        })
    }
}
