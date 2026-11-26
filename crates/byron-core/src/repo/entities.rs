use crate::error::{Error, Result};
use crate::ids::{AliasId, EntityId};
use crate::model::{Alias, Entity, EntityKind};
use crate::position::Position;
use crate::scope::{kind_from_str, kind_str, Scope, ScopedTable};
use crate::store::Store;
use rusqlite::params_from_iter;

fn entity_cols(scope: &Scope) -> &'static str {
    if scope.is_author() {
        "id, kind, canonical, notes"
    } else {
        // Notebook field: no code path out of the store.
        "id, kind, canonical, '' AS notes"
    }
}

fn map_entity(row: &rusqlite::Row) -> rusqlite::Result<Entity> {
    let kind: String = row.get(1)?;
    Ok(Entity {
        id: EntityId(row.get(0)?),
        kind: kind_from_str(&kind).unwrap_or(EntityKind::Concept),
        canonical: row.get(2)?,
        notes: row.get(3)?,
    })
}

fn map_alias(row: &rusqlite::Row) -> rusqlite::Result<Alias> {
    let kf: String = row.get(3)?;
    let ku: Option<String> = row.get(5)?;
    Ok(Alias {
        id: AliasId(row.get(0)?),
        entity: EntityId(row.get(1)?),
        name: row.get(2)?,
        known_from: Position::parse(&kf).map_err(|e| {
            rusqlite::Error::FromSqlConversionFailure(3, rusqlite::types::Type::Text, Box::new(e))
        })?,
        known_until: ku
            .as_deref()
            .map(Position::parse)
            .transpose()
            .map_err(|e| {
                rusqlite::Error::FromSqlConversionFailure(
                    5,
                    rusqlite::types::Type::Text,
                    Box::new(e),
                )
            })?,
        register: row.get(7)?,
    })
}

impl Store {
    // ---------- entities ----------

    pub fn upsert_entity(&self, e: &Entity) -> Result<()> {
        self.conn.execute(
            "INSERT INTO entities (id, kind, canonical, notes) VALUES (?1,?2,?3,?4)
             ON CONFLICT(id) DO UPDATE SET kind=excluded.kind, canonical=excluded.canonical, notes=excluded.notes",
            rusqlite::params![e.id.as_str(), kind_str(e.kind), e.canonical, e.notes],
        )?;
        Ok(())
    }

    pub fn entity(&self, id: &EntityId, scope: &Scope) -> Result<Option<Entity>> {
        let sql = format!(
            "SELECT {} FROM entities WHERE id = ? AND {}",
            entity_cols(scope),
            scope.where_for(ScopedTable::Entities).clause
        );
        let mut params = vec![id.as_str().to_string()];
        params.extend(scope.where_for(ScopedTable::Entities).params);
        let mut st = self.conn.prepare(&sql)?;
        let mut rows = st.query_map(params_from_iter(params), map_entity)?;
        Ok(rows.next().transpose()?)
    }

    pub fn entities(&self, scope: &Scope, kind: Option<EntityKind>) -> Result<Vec<Entity>> {
        let f = scope.where_for(ScopedTable::Entities);
        let mut sql = format!(
            "SELECT {} FROM entities WHERE {}",
            entity_cols(scope),
            f.clause
        );
        let mut params = f.params;
        if let Some(k) = kind {
            sql.push_str(" AND kind = ?");
            params.push(kind_str(k).to_string());
        }
        sql.push_str(" ORDER BY canonical");
        let mut st = self.conn.prepare(&sql)?;
        let rows = st.query_map(params_from_iter(params), map_entity)?;
        rows.collect::<std::result::Result<Vec<_>, _>>()
            .map_err(Into::into)
    }

    // ---------- aliases ----------

    pub fn upsert_alias(&self, a: &Alias) -> Result<()> {
        self.conn.execute(
            "INSERT INTO aliases (id, entity, name, known_from, known_from_sort, known_until, known_until_sort, register)
             VALUES (?1,?2,?3,?4,?5,?6,?7,?8)
             ON CONFLICT(id) DO UPDATE SET entity=excluded.entity, name=excluded.name,
               known_from=excluded.known_from, known_from_sort=excluded.known_from_sort,
               known_until=excluded.known_until, known_until_sort=excluded.known_until_sort,
               register=excluded.register",
            rusqlite::params![
                a.id.as_str(), a.entity.as_str(), a.name,
                a.known_from.to_string(), a.known_from.sort_key(),
                a.known_until.map(|p| p.to_string()), a.known_until.map(|p| p.sort_key()),
                a.register
            ],
        )?;
        Ok(())
    }

    /// All aliases visible under `scope` (for `entity` if given).
    pub fn aliases(&self, scope: &Scope, entity: Option<&EntityId>) -> Result<Vec<Alias>> {
        let f = scope.where_for(ScopedTable::Aliases);
        let mut sql = format!(
            "SELECT id, entity, name, known_from, known_from_sort, known_until, known_until_sort, register
             FROM aliases WHERE {}",
            f.clause
        );
        let mut params = f.params;
        if let Some(e) = entity {
            sql.push_str(" AND entity = ?");
            params.push(e.as_str().to_string());
        }
        sql.push_str(" ORDER BY known_from_sort DESC");
        let mut st = self.conn.prepare(&sql)?;
        let rows = st.query_map(params_from_iter(params), map_alias)?;
        rows.collect::<std::result::Result<Vec<_>, _>>()
            .map_err(Into::into)
    }

    /// The name the reader knows at the scope's position: alias with the
    /// greatest `known_from <= N` that is not expired (TDD §3.2).
    pub fn alias_at(&self, entity: &EntityId, scope: &Scope) -> Result<Option<Alias>> {
        let f = scope.where_for(ScopedTable::Aliases);
        let sql = format!(
            "SELECT id, entity, name, known_from, known_from_sort, known_until, known_until_sort, register
             FROM aliases WHERE entity = ? AND {} ORDER BY known_from_sort DESC LIMIT 1",
            f.clause
        );
        let mut params = vec![entity.as_str().to_string()];
        params.extend(f.params);
        let mut st = self.conn.prepare(&sql)?;
        let rows = st.query_map(params_from_iter(params), map_alias)?;
        rows.collect::<std::result::Result<Vec<_>, _>>()
            .map(|v| v.into_iter().next())
            .map_err(Into::into)
    }

    /// Every alias name known at `scope` (for mention detection / warnings).
    pub fn names_known_at(&self, scope: &Scope) -> Result<Vec<(EntityId, String)>> {
        let f = scope.where_for(ScopedTable::Aliases);
        let sql = format!("SELECT entity, name FROM aliases WHERE {}", f.clause);
        let mut st = self.conn.prepare(&sql)?;
        let rows = st.query_map(params_from_iter(f.params), |r| {
            Ok((EntityId(r.get(0)?), r.get::<_, String>(1)?))
        })?;
        rows.collect::<std::result::Result<Vec<_>, _>>()
            .map_err(Into::into)
    }

    /// Per-project genericisation lexicon (TDD §3.2).
    pub fn set_generic(&self, entity: &EntityId, term: &str) -> Result<()> {
        self.conn.execute(
            "INSERT INTO generic_names (entity, term) VALUES (?1, ?2)
             ON CONFLICT(entity) DO UPDATE SET term=excluded.term",
            rusqlite::params![entity.as_str(), term],
        )?;
        Ok(())
    }

    pub fn generic_for(&self, entity: &EntityId) -> Result<Option<String>> {
        let mut st = self
            .conn
            .prepare("SELECT term FROM generic_names WHERE entity = ?")?;
        let mut rows = st.query([entity.as_str()])?;
        Ok(rows.next()?.map(|r| r.get(0)).transpose()?)
    }

    /// All aliases in the store regardless of scope — internal use only
    /// (reveal gate needs to know which strings are spoilers at N).
    pub(crate) fn all_aliases_raw(&self) -> Result<Vec<Alias>> {
        let mut st = self.conn.prepare(
            "SELECT id, entity, name, known_from, known_from_sort, known_until, known_until_sort, register FROM aliases",
        )?;
        let rows = st.query_map([], map_alias)?;
        rows.collect::<std::result::Result<Vec<_>, _>>()
            .map_err(Into::into)
    }

    pub fn delete_alias(&self, id: &AliasId) -> Result<bool> {
        Ok(self
            .conn
            .execute("DELETE FROM aliases WHERE id = ?", [id.as_str()])?
            > 0)
    }

    pub fn delete_entity(&self, id: &EntityId) -> Result<()> {
        let n = self
            .conn
            .execute("DELETE FROM entities WHERE id = ?", [id.as_str()])?;
        if n == 0 {
            return Err(Error::NotFound(format!("entity {id}")));
        }
        Ok(())
    }
}
