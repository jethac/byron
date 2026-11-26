use crate::error::{Error, Result};
use crate::ids::{ChunkId, SceneId};
use crate::model::{Chunk, Embedding, Scene, SceneStatus};
use crate::position::Position;
use crate::scope::{Scope, ScopedTable};
use crate::store::Store;
use rusqlite::params_from_iter;

fn status_str(s: SceneStatus) -> &'static str {
    match s {
        SceneStatus::Planned => "planned",
        SceneStatus::Drafting => "drafting",
        SceneStatus::Written => "written",
    }
}

fn status_from(s: &str) -> SceneStatus {
    match s {
        "drafting" => SceneStatus::Drafting,
        "written" => SceneStatus::Written,
        _ => SceneStatus::Planned,
    }
}

fn map_scene(row: &rusqlite::Row) -> rusqlite::Result<Scene> {
    let pos: String = row.get(1)?;
    Ok(Scene {
        id: SceneId(row.get(0)?),
        position: Position::parse(&pos).map_err(|e| {
            rusqlite::Error::FromSqlConversionFailure(1, rusqlite::types::Type::Text, Box::new(e))
        })?,
        title: row.get(3)?,
        text: row.get(4)?,
        status: status_from(&row.get::<_, String>(5)?),
    })
}

fn map_chunk(row: &rusqlite::Row) -> rusqlite::Result<Chunk> {
    let pos: String = row.get(2)?;
    let entities_json: String = row.get(5)?;
    let emb: Option<Vec<u8>> = row.get(6)?;
    Ok(Chunk {
        id: ChunkId(row.get(0)?),
        scene: SceneId(row.get(1)?),
        position: Position::parse(&pos).map_err(|e| {
            rusqlite::Error::FromSqlConversionFailure(2, rusqlite::types::Type::Text, Box::new(e))
        })?,
        text: row.get(4)?,
        entities: serde_json::from_str::<Vec<String>>(&entities_json)
            .unwrap_or_default()
            .into_iter()
            .map(crate::ids::EntityId)
            .collect(),
        embedding: emb.map(crate::model::Embedding),
    })
}

impl Store {
    // ---------- scenes ----------

    pub fn upsert_scene(&self, s: &Scene) -> Result<()> {
        self.atomic(|store| {
            let prev_title: Option<String> = store
                .conn
                .query_row(
                    "SELECT title FROM scenes WHERE id = ?1",
                    [s.id.as_str()],
                    |r| r.get(0),
                )
                .ok();
            store.conn.execute(
                "INSERT INTO scenes (id, position, pos_sort, title, text, status) VALUES (?1,?2,?3,?4,?5,?6)
                 ON CONFLICT(id) DO UPDATE SET position=excluded.position, pos_sort=excluded.pos_sort,
                    title=excluded.title, text=excluded.text, status=excluded.status",
                rusqlite::params![
                    s.id.as_str(),
                    s.position.to_string(),
                    s.position.sort_key(),
                    s.title,
                    s.text,
                    status_str(s.status)
                ],
            )?;
            // Embeddings include the scene title in the document prompt; when a
            // scene is renamed, invalidate its chunks' vectors and re-queue them.
            if prev_title
                .as_deref()
                .is_some_and(|old| old.trim() != s.title.trim())
            {
                store.conn.execute(
                    "UPDATE chunks SET embedding = NULL WHERE scene = ?1",
                    [s.id.as_str()],
                )?;
                store.conn.execute(
                    "INSERT OR IGNORE INTO embed_queue (chunk)
                     SELECT id FROM chunks WHERE scene = ?1 AND embedding IS NULL",
                    [s.id.as_str()],
                )?;
            }
            Ok(())
        })
    }

    pub fn scene(&self, id: &SceneId) -> Result<Option<Scene>> {
        let mut st = self.conn.prepare(
            "SELECT id, position, pos_sort, title, text, status FROM scenes WHERE id = ?",
        )?;
        let mut rows = st.query_map([id.as_str()], map_scene)?;
        Ok(rows.next().transpose()?)
    }

    pub fn scenes(&self, scope: &Scope) -> Result<Vec<Scene>> {
        let f = scope.where_for(ScopedTable::Chunks);
        let sql = format!(
            "SELECT id, position, pos_sort, title, text, status FROM scenes WHERE {}",
            f.clause
        );
        let mut st = self.conn.prepare(&sql)?;
        let rows = st.query_map(params_from_iter(f.params), map_scene)?;
        rows.collect::<std::result::Result<Vec<_>, _>>()
            .map_err(Into::into)
    }

    /// Ordering-table entry (decision #4): scene ord drives rebuild_positions.
    pub fn set_scene_order(&self, scene: &SceneId, ord: f64) -> Result<()> {
        self.conn.execute(
            "INSERT INTO scene_order (scene, ord) VALUES (?1, ?2)
             ON CONFLICT(scene) DO UPDATE SET ord=excluded.ord",
            rusqlite::params![scene.as_str(), ord],
        )?;
        Ok(())
    }

    pub fn scene_order(&self) -> Result<Vec<(SceneId, f64)>> {
        let mut st = self
            .conn
            .prepare("SELECT scene, ord FROM scene_order ORDER BY ord")?;
        let rows = st.query_map([], |r| Ok((SceneId(r.get(0)?), r.get(1)?)))?;
        rows.collect::<std::result::Result<Vec<_>, _>>()
            .map_err(Into::into)
    }

    /// Decision #4 — reorder chapters by rewriting all position-bearing rows
    /// in ONE transaction. `order` is the new chapter ordering for a book:
    /// (old chapter, new chapter) pairs; scene/para keep their within-chapter
    /// ordinals.
    pub fn reorder_chapters(&self, book: u16, chapter_map: &[(u32, u32)]) -> Result<()> {
        let tx = self.conn.unchecked_transaction()?;
        // Two passes through a scratch prefix so swaps (1<->2) can't collide.
        let tables_pos: &[(&str, &str)] = &[
            ("scenes", "pos_sort"),
            ("chunks", "pos_sort"),
            ("markers", "pos_sort"),
        ];
        let multi_cols: &[(&str, &[&str])] = &[
            (
                "facts",
                &["true_from_sort", "true_until_sort", "revealed_sort"],
            ),
            ("aliases", &["known_from_sort", "known_until_sort"]),
            ("threads", &["opened_at_sort", "paid_at_sort"]),
            ("voice_phases", &["from_sort", "until_sort"]),
            ("plan_nodes", &["span_from_sort", "span_until_sort"]),
        ];
        // Display columns hold the unpadded `b.c.s[.p]` text; scratch
        // prefixes use a `tmp{i:08}` pseudo-chapter so the same two-pass
        // applies. `padded` selects which form to generate.
        let display_cols: &[(&str, &str)] = &[
            ("scenes", "position"),
            ("chunks", "position"),
            ("markers", "position"),
            ("facts", "true_from"),
            ("facts", "true_until"),
            ("facts", "revealed_at"),
            ("aliases", "known_from"),
            ("aliases", "known_until"),
            ("threads", "opened_at"),
            ("threads", "paid_at"),
            ("voice_phases", "from_pos"),
            ("voice_phases", "until_pos"),
            ("plan_nodes", "span_from"),
            ("plan_nodes", "span_until"),
        ];
        let rewrite = |old_sp: &str, new_sp: &str, old_dp: &str, new_dp: &str| -> Result<()> {
            for (table, col) in display_cols {
                tx.execute(
                    &format!(
                        "UPDATE {table} SET {col} = ?1 || substr({col}, length(?2)+1)
                         WHERE {col} LIKE ?2 || '%'"
                    ),
                    rusqlite::params![new_dp, old_dp],
                )?;
            }
            for (table, col) in tables_pos {
                tx.execute(
                    &format!(
                        "UPDATE {table} SET {col} = ?1 || substr({col}, length(?2)+1)
                         WHERE {col} LIKE ?2 || '%'"
                    ),
                    rusqlite::params![new_sp, old_sp],
                )?;
            }
            for (table, cols) in multi_cols {
                for col in *cols {
                    tx.execute(
                        &format!(
                            "UPDATE {table} SET {col} = ?1 || substr({col}, length(?2)+1)
                             WHERE {col} LIKE ?2 || '%'"
                        ),
                        rusqlite::params![new_sp, old_sp],
                    )?;
                }
            }
            Ok(())
        };
        for (i, (old, _)) in chapter_map.iter().enumerate() {
            let old_sp = format!("{book:04}.{old:08}.");
            let old_dp = format!("{book}.{old}.");
            let scr_sp = format!("{book:04}.tmp{i:04}.");
            let scr_dp = format!("{book}.tmp{i}.");
            rewrite(&old_sp, &scr_sp, &old_dp, &scr_dp)?;
        }
        for (i, (_, new)) in chapter_map.iter().enumerate() {
            let scr_sp = format!("{book:04}.tmp{i:04}.");
            let scr_dp = format!("{book}.tmp{i}.");
            let new_sp = format!("{book:04}.{new:08}.");
            let new_dp = format!("{book}.{new}.");
            rewrite(&scr_sp, &new_sp, &scr_dp, &new_dp)?;
        }
        tx.commit()?;
        Ok(())
    }

    // ---------- chunks ----------

    /// Insert a chunk and its FTS row. Chunk text is body text, never notes.
    ///
    /// Chunk ids are content-addressed (scene, index, text), so a rewrite
    /// with the same id and same text keeps the stored embedding; only a
    /// different text under a recycled id clears it. Any chunk left without
    /// an embedding is enqueued for the background embed worker (issue #62).
    pub fn insert_chunk(&self, c: &Chunk) -> Result<()> {
        let entities =
            serde_json::to_string(&c.entities.iter().map(|e| e.as_str()).collect::<Vec<_>>())?;
        self.conn.execute(
            "INSERT INTO chunks (id, scene, position, pos_sort, text, entities, embedding)
             VALUES (?1,?2,?3,?4,?5,?6,?7)
             ON CONFLICT(id) DO UPDATE SET scene=excluded.scene, position=excluded.position,
                pos_sort=excluded.pos_sort, text=excluded.text, entities=excluded.entities,
                embedding = CASE WHEN chunks.text = excluded.text
                                 THEN COALESCE(excluded.embedding, chunks.embedding)
                                 ELSE excluded.embedding END",
            rusqlite::params![
                c.id.as_str(),
                c.scene.as_str(),
                c.position.to_string(),
                c.position.sort_key(),
                c.text,
                entities,
                c.embedding.as_ref().map(|e| e.0.clone())
            ],
        )?;
        self.conn
            .execute("DELETE FROM chunk_fts WHERE chunk_id = ?", [c.id.as_str()])?;
        self.conn.execute(
            "INSERT INTO chunk_fts (chunk_id, text) VALUES (?1, ?2)",
            rusqlite::params![c.id.as_str(), c.text],
        )?;
        self.enqueue_embed(c)?;
        Ok(())
    }

    /// Queue a chunk for embedding iff its stored row has none (issue #62,
    /// TDD §1.1: "embed queue (background): re-embed changed chunks").
    fn enqueue_embed(&self, c: &Chunk) -> Result<()> {
        if c.embedding.is_some() {
            self.conn
                .execute("DELETE FROM embed_queue WHERE chunk = ?1", [c.id.as_str()])?;
            return Ok(());
        }
        self.conn.execute(
            "INSERT OR IGNORE INTO embed_queue (chunk)
             SELECT ?1 WHERE EXISTS (SELECT 1 FROM chunks WHERE id = ?1 AND embedding IS NULL)",
            [c.id.as_str()],
        )?;
        Ok(())
    }

    /// Chunks waiting for embeddings, oldest first, paired with their scene's
    /// non-empty trimmed title (if any) for document prompt context.
    pub fn embed_pending_with_titles(&self, limit: usize) -> Result<Vec<(Chunk, Option<String>)>> {
        let mut st = self.conn.prepare(
            "SELECT c.id, c.scene, c.position, c.pos_sort, c.text, c.entities, c.embedding, s.title
             FROM embed_queue q
             JOIN chunks c ON c.id = q.chunk
             LEFT JOIN scenes s ON s.id = c.scene
             WHERE c.embedding IS NULL
             ORDER BY q.enqueued_at, c.pos_sort LIMIT ?",
        )?;
        let rows = st.query_map([limit as i64], |r| {
            let chunk = map_chunk(r)?;
            let raw_title: Option<String> = r.get(7)?;
            let title = raw_title
                .map(|t| t.trim().to_string())
                .filter(|t| !t.is_empty());
            Ok((chunk, title))
        })?;
        rows.collect::<std::result::Result<Vec<_>, _>>()
            .map_err(Into::into)
    }

    /// Chunks waiting for embeddings, oldest first.
    pub fn embed_pending(&self, limit: usize) -> Result<Vec<Chunk>> {
        let mut st = self.conn.prepare(
            "SELECT c.id, c.scene, c.position, c.pos_sort, c.text, c.entities, c.embedding
             FROM embed_queue q JOIN chunks c ON c.id = q.chunk
             WHERE c.embedding IS NULL
             ORDER BY q.enqueued_at, c.pos_sort LIMIT ?",
        )?;
        let rows = st.query_map([limit as i64], map_chunk)?;
        rows.collect::<std::result::Result<Vec<_>, _>>()
            .map_err(Into::into)
    }

    pub fn pending_embed_count(&self) -> Result<usize> {
        let n: i64 = self.conn.query_row(
            "SELECT count(*) FROM embed_queue q JOIN chunks c ON c.id = q.chunk
             WHERE c.embedding IS NULL",
            [],
            |r| r.get(0),
        )?;
        Ok(n as usize)
    }

    /// Store a chunk's embedding and clear its queue entry atomically.
    pub fn set_chunk_embedding(&self, id: &ChunkId, emb: &Embedding) -> Result<()> {
        self.atomic(|s| {
            s.conn.execute(
                "UPDATE chunks SET embedding = ?2 WHERE id = ?1",
                rusqlite::params![id.as_str(), emb.0],
            )?;
            s.conn
                .execute("DELETE FROM embed_queue WHERE chunk = ?1", [id.as_str()])?;
            Ok(())
        })
    }

    /// Store a chunk's embedding only if its stored text still matches
    /// `expected_text`, avoiding a stale background embed overwriting a newer
    /// edit. Returns `true` if updated, `false` if the chunk was edited or
    /// deleted in the meantime.
    pub fn set_chunk_embedding_if_text_matches(
        &self,
        id: &ChunkId,
        expected_text: &str,
        emb: &Embedding,
    ) -> Result<bool> {
        self.atomic(|s| {
            let updated = s.conn.execute(
                "UPDATE chunks SET embedding = ?2 WHERE id = ?1 AND text = ?3",
                rusqlite::params![id.as_str(), emb.0, expected_text],
            )?;
            if updated > 0 {
                s.conn
                    .execute("DELETE FROM embed_queue WHERE chunk = ?1", [id.as_str()])?;
                Ok(true)
            } else {
                Ok(false)
            }
        })
    }

    /// Store a chunk's embedding only if its stored text AND its scene's
    /// trimmed title still match what was embedded, preventing a stale
    /// background write from overwriting a concurrent edit or scene rename.
    pub fn set_chunk_embedding_if_unchanged(
        &self,
        id: &ChunkId,
        expected_text: &str,
        expected_title: Option<&str>,
        emb: &Embedding,
    ) -> Result<bool> {
        let norm_title = expected_title.map(str::trim).unwrap_or("");
        self.atomic(|s| {
            let updated = s.conn.execute(
                "UPDATE chunks SET embedding = ?2
                 WHERE id = ?1 AND text = ?3
                   AND COALESCE(TRIM((SELECT title FROM scenes WHERE id = chunks.scene)), '') = ?4",
                rusqlite::params![id.as_str(), emb.0, expected_text, norm_title],
            )?;
            if updated > 0 {
                s.conn
                    .execute("DELETE FROM embed_queue WHERE chunk = ?1", [id.as_str()])?;
                Ok(true)
            } else {
                Ok(false)
            }
        })
    }

    /// Record a failed embed attempt; the row stays queued for a retry.
    pub fn note_embed_failure(&self, id: &ChunkId, err: &str) -> Result<()> {
        self.conn.execute(
            "UPDATE embed_queue SET attempts = attempts + 1, last_error = ?2 WHERE chunk = ?1",
            rusqlite::params![id.as_str(), err],
        )?;
        Ok(())
    }

    /// (id, embedding) for every embedded chunk visible under `scope` — the
    /// semantic leg's coarse-scan input (TDD §4.2). Reads no text, so the scan
    /// stays cheap; the scope predicate is the first clause.
    pub fn embedded_chunks(&self, scope: &Scope) -> Result<Vec<(ChunkId, Embedding)>> {
        let f = scope.where_for(ScopedTable::Chunks);
        let sql = format!(
            "SELECT id, embedding FROM chunks WHERE {} AND embedding IS NOT NULL
             ORDER BY pos_sort",
            f.clause
        );
        let mut st = self.conn.prepare(&sql)?;
        let rows = st.query_map(params_from_iter(f.params), |r| {
            let blob: Vec<u8> = r.get(1)?;
            Ok((ChunkId(r.get(0)?), Embedding(blob)))
        })?;
        rows.collect::<std::result::Result<Vec<_>, _>>()
            .map_err(Into::into)
    }

    /// Fetch full chunk rows by id, still under the scope predicate — used by
    /// the semantic leg's re-rank and by callers materializing results.
    pub fn chunks_by_ids(&self, scope: &Scope, ids: &[ChunkId]) -> Result<Vec<Chunk>> {
        if ids.is_empty() {
            return Ok(Vec::new());
        }
        let f = scope.where_for(ScopedTable::Chunks);
        let mut out = Vec::new();
        for batch in ids.chunks(500) {
            let ph = batch.iter().map(|_| "?").collect::<Vec<_>>().join(",");
            let sql = format!(
                "SELECT id, scene, position, pos_sort, text, entities, embedding
                 FROM chunks WHERE {} AND id IN ({ph}) ORDER BY pos_sort",
                f.clause
            );
            let mut params = f.params.clone();
            params.extend(batch.iter().map(|i| i.as_str().to_string()));
            let mut st = self.conn.prepare(&sql)?;
            let rows = st.query_map(params_from_iter(params), map_chunk)?;
            for r in rows {
                out.push(r?);
            }
        }
        out.sort_by_key(|c| c.position);
        Ok(out)
    }

    pub fn chunk(&self, id: &ChunkId) -> Result<Option<Chunk>> {
        let mut st = self.conn.prepare(
            "SELECT id, scene, position, pos_sort, text, entities, embedding FROM chunks WHERE id = ?",
        )?;
        let mut rows = st.query_map([id.as_str()], map_chunk)?;
        Ok(rows.next().transpose()?)
    }

    /// Chunks visible under `scope` — the spine of every reader view.
    pub fn chunks(&self, scope: &Scope, scene: Option<&SceneId>) -> Result<Vec<Chunk>> {
        let f = scope.where_for(ScopedTable::Chunks);
        let mut sql = format!(
            "SELECT id, scene, position, pos_sort, text, entities, embedding FROM chunks WHERE {}",
            f.clause
        );
        let mut params = f.params;
        if let Some(s) = scene {
            sql.push_str(" AND scene = ?");
            params.push(s.as_str().to_string());
        }
        sql.push_str(" ORDER BY pos_sort");
        let mut st = self.conn.prepare(&sql)?;
        let rows = st.query_map(params_from_iter(params), map_chunk)?;
        rows.collect::<std::result::Result<Vec<_>, _>>()
            .map_err(Into::into)
    }

    /// Scoped FTS5 search over chunk text — the lexical retrieval leg.
    /// `query` is an FTS5 MATCH expression built by the caller.
    pub fn search_chunks(
        &self,
        scope: &Scope,
        query: &str,
        limit: usize,
    ) -> Result<Vec<(Chunk, f64)>> {
        let f = scope.where_for(ScopedTable::Chunks);
        let sql = format!(
            "SELECT c.id, c.scene, c.position, c.pos_sort, c.text, c.entities, c.embedding, bm25(chunk_fts) AS rank
             FROM chunks c JOIN chunk_fts ON chunk_fts.chunk_id = c.id
             WHERE {} AND chunk_fts MATCH ?
             ORDER BY rank LIMIT ?",
            f.clause.replace("pos_sort", "c.pos_sort")
        );
        let mut params = f.params;
        params.push(query.to_string());
        params.push(limit.to_string());
        let mut st = self.conn.prepare(&sql)?;
        let rows = st.query_map(params_from_iter(params), |r| {
            let c = map_chunk(r)?;
            let rank: f64 = r.get(7)?;
            Ok((c, rank))
        })?;
        rows.collect::<std::result::Result<Vec<_>, _>>()
            .map_err(Into::into)
    }

    /// Chunks that mention `entity` (used to rebuild mes_example under scope).
    pub fn chunks_mentioning(
        &self,
        scope: &Scope,
        entity: &crate::ids::EntityId,
    ) -> Result<Vec<Chunk>> {
        let f = scope.where_for(ScopedTable::Chunks);
        let sql = format!(
            "SELECT id, scene, position, pos_sort, text, entities, embedding FROM chunks
             WHERE {} AND entities LIKE '%' || ? || '%' ORDER BY pos_sort",
            f.clause
        );
        let mut params = f.params;
        params.push(entity.as_str().to_string());
        let mut st = self.conn.prepare(&sql)?;
        let rows = st.query_map(params_from_iter(params), map_chunk)?;
        rows.collect::<std::result::Result<Vec<_>, _>>()
            .map_err(Into::into)
    }

    pub fn delete_chunk(&self, id: &ChunkId) -> Result<()> {
        self.atomic(|store| {
            // An edit changes content-addressed chunk IDs. Preserve annotations
            // as explicit review items rather than losing notes or blocking saves.
            let old_chunk = store.chunk(id)?;
            for marker in store.markers(&Scope::Author, Some(id))? {
                let selected_text = old_chunk.as_ref().and_then(|c|
                    c.text.get(marker.span.byte_start..marker.span.byte_end)).unwrap_or("");
                let proposal_id = store.insert_proposal("marker_reanchor", &serde_json::json!({
                    "marker": marker, "selected_text": selected_text,
                    "scene_id": old_chunk.as_ref().map(|c| c.scene.as_str()),
                    "reason": "Marked prose changed; choose a new selection to reattach this annotation"
                }), 1.0)?;
                store.insert_finding(&crate::model::Finding {
                    id: crate::ids::FindingId::from_string(format!("marker_reanchor:{proposal_id}")), rule: "marker_needs_review".into(),
                    severity: crate::model::Severity::Warning, span: None, position: Some(marker.position),
                    message: "A marker's prose changed. Its annotation is preserved in the review queue; reattach it to a new selection.".into(),
                    evidence: vec![], fix: None, context_sent: None,
                })?;
                store.conn.execute("DELETE FROM markers WHERE id = ?", [marker.id.as_str()])?;
            }
            store.conn.execute("DELETE FROM chunks WHERE id = ?", [id.as_str()])?;
            store.conn.execute("DELETE FROM chunk_fts WHERE chunk_id = ?", [id.as_str()])?;
            store.conn.execute("DELETE FROM embed_queue WHERE chunk = ?", [id.as_str()])?;
            Ok(())
        })
    }

    /// All chunk ids for a scene, ordered — used by the re-chunking pass.
    pub fn chunk_ids_for_scene(&self, scene: &SceneId) -> Result<Vec<ChunkId>> {
        let mut st = self
            .conn
            .prepare("SELECT id FROM chunks WHERE scene = ? ORDER BY pos_sort")?;
        let rows = st.query_map([scene.as_str()], |r| Ok(ChunkId(r.get(0)?)))?;
        rows.collect::<std::result::Result<Vec<_>, _>>()
            .map_err(Into::into)
    }

    pub fn max_position_sort(&self) -> Result<Option<String>> {
        let mut st = self.conn.prepare("SELECT MAX(pos_sort) FROM chunks")?;
        Ok(st.query_row([], |r| r.get(0))?)
    }
}

/// Guard used by editors: a scene's text may only be edited through paths
/// that re-chunk it. Callers should use `Store::save_scene_text`.
impl Store {
    pub fn save_scene_text(&self, scene_id: &SceneId, text: &str) -> Result<Vec<ChunkId>> {
        self.atomic(|store| {
            let mut scene = store
                .scene(scene_id)?
                .ok_or_else(|| Error::NotFound(format!("scene {scene_id}")))?;
            scene.text = text.to_string();
            store.upsert_scene(&scene)?;
            crate::chunker::rechunk_scene(store, &scene)
        })
    }
}
