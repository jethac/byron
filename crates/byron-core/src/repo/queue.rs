//! Queue-adjacent tables: proposals (extraction candidates), findings
//! (checker output), checkpoints, kits, notebook captures.

use crate::error::Result;
use crate::ids::{FindingId, ProposalId};
use crate::model::{EvidenceRef, Finding, Severity};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ProposalStatus {
    Pending,
    Accepted,
    Edited,
    Rejected,
    Stale,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ProposalRecord {
    pub id: ProposalId,
    pub kind: String,
    pub payload: serde_json::Value,
    pub status: ProposalStatus,
    pub rank: f64,
    pub created_at: String,
}

fn status_name(status: ProposalStatus) -> &'static str {
    match status {
        ProposalStatus::Pending => "pending",
        ProposalStatus::Accepted => "accepted",
        ProposalStatus::Edited => "edited",
        ProposalStatus::Rejected => "rejected",
        ProposalStatus::Stale => "stale",
    }
}
use crate::position::Position;
use crate::scope::Scope;
use crate::store::Store;
use rusqlite::params_from_iter;

fn map_finding(row: &rusqlite::Row) -> rusqlite::Result<Finding> {
    let span_json: Option<String> = row.get(3)?;
    let pos: Option<String> = row.get(4)?;
    let ev_json: String = row.get(7)?;
    let severity: String = row.get(2)?;
    Ok(Finding {
        id: FindingId(row.get(0)?),
        rule: row.get(1)?,
        severity: match severity.as_str() {
            "error" => Severity::Error,
            "info" => Severity::Info,
            _ => Severity::Warning,
        },
        span: span_json.and_then(|s| serde_json::from_str(&s).ok()),
        position: pos
            .as_deref()
            .map(Position::parse)
            .transpose()
            .map_err(|e| {
                rusqlite::Error::FromSqlConversionFailure(
                    4,
                    rusqlite::types::Type::Text,
                    Box::new(e),
                )
            })?,
        message: row.get(6)?,
        evidence: serde_json::from_str::<Vec<EvidenceRef>>(&ev_json).unwrap_or_default(),
        fix: row.get(8)?,
        context_sent: row.get(9)?,
    })
}

impl Store {
    /// Stable author-archive records; never exposed to a reader/model scope.
    pub fn proposal_records(&self, scope: &Scope) -> Result<Vec<ProposalRecord>> {
        if !scope.is_author() {
            return Ok(Vec::new());
        }
        let mut statement = self.conn.prepare(
            "SELECT id,kind,payload,status,rank_score,created FROM proposals ORDER BY created,id",
        )?;
        let rows = statement.query_map([], |row| {
            let payload: String = row.get(2)?;
            let status: String = row.get(3)?;
            Ok(ProposalRecord {
                id: ProposalId(row.get(0)?),
                kind: row.get(1)?,
                payload: serde_json::from_str(&payload).map_err(|e| {
                    rusqlite::Error::FromSqlConversionFailure(
                        2,
                        rusqlite::types::Type::Text,
                        Box::new(e),
                    )
                })?,
                status: match status.as_str() {
                    "accepted" => ProposalStatus::Accepted,
                    "edited" => ProposalStatus::Edited,
                    "rejected" => ProposalStatus::Rejected,
                    "stale" => ProposalStatus::Stale,
                    _ => ProposalStatus::Pending,
                },
                rank: row.get(4)?,
                created_at: row.get(5)?,
            })
        })?;
        rows.collect::<std::result::Result<Vec<_>, _>>()
            .map_err(Into::into)
    }

    pub fn upsert_proposal_record(&self, record: &ProposalRecord) -> Result<()> {
        if record.id.as_str().is_empty()
            || record.kind.trim().is_empty()
            || !record.rank.is_finite()
        {
            return Err(crate::Error::Invariant("invalid proposal record".into()));
        }
        self.conn.execute("INSERT INTO proposals(id,kind,payload,status,rank_score,created)
            VALUES(?1,?2,?3,?4,?5,?6) ON CONFLICT(id) DO UPDATE SET kind=excluded.kind,
            payload=excluded.payload,status=excluded.status,rank_score=excluded.rank_score,created=excluded.created",
            rusqlite::params![record.id.as_str(),record.kind,serde_json::to_string(&record.payload)?,status_name(record.status),record.rank,record.created_at])?;
        Ok(())
    }

    pub fn upsert_notebook_entry(&self, id: &str, body: &str, created_at: &str) -> Result<()> {
        if id.is_empty() || created_at.trim().is_empty() {
            return Err(crate::Error::Invariant(
                "notebook entry needs an id and creation date".into(),
            ));
        }
        self.conn.execute(
            "INSERT INTO notebook(id,body,created) VALUES(?1,?2,?3)
            ON CONFLICT(id) DO UPDATE SET body=excluded.body,created=excluded.created",
            rusqlite::params![id, body, created_at],
        )?;
        Ok(())
    }
    // ---------- proposals ----------

    pub fn insert_proposal(
        &self,
        kind: &str,
        payload: &serde_json::Value,
        rank: f64,
    ) -> Result<ProposalId> {
        let id = ProposalId::new();
        self.conn.execute(
            "INSERT INTO proposals (id, kind, payload, rank_score) VALUES (?1,?2,?3,?4)",
            rusqlite::params![id.as_str(), kind, serde_json::to_string(payload)?, rank],
        )?;
        Ok(id)
    }

    pub fn proposals(
        &self,
        status: Option<ProposalStatus>,
        kind: Option<&str>,
    ) -> Result<Vec<(ProposalId, String, serde_json::Value, f64)>> {
        let mut sql = "SELECT id, kind, payload, rank_score FROM proposals WHERE 1=1".to_string();
        let mut params: Vec<String> = Vec::new();
        if let Some(s) = status {
            sql.push_str(" AND status = ?");
            params.push(
                match s {
                    ProposalStatus::Pending => "pending",
                    ProposalStatus::Accepted => "accepted",
                    ProposalStatus::Edited => "edited",
                    ProposalStatus::Rejected => "rejected",
                    ProposalStatus::Stale => "stale",
                }
                .to_string(),
            );
        }
        if let Some(k) = kind {
            sql.push_str(" AND kind = ?");
            params.push(k.to_string());
        }
        sql.push_str(" ORDER BY rank_score DESC, created");
        let mut st = self.conn.prepare(&sql)?;
        let rows = st.query_map(params_from_iter(params), |r| {
            Ok((
                ProposalId(r.get(0)?),
                r.get::<_, String>(1)?,
                serde_json::from_str(&r.get::<_, String>(2)?).unwrap_or_default(),
                r.get::<_, f64>(3)?,
            ))
        })?;
        rows.collect::<std::result::Result<Vec<_>, _>>()
            .map_err(Into::into)
    }

    /// Decide a proposal; returns false if it is not pending (prevents
    /// re-emission races — decision flow in TDD §6.2).
    pub fn decide_proposal(&self, id: &ProposalId, status: ProposalStatus) -> Result<bool> {
        let s = match status {
            ProposalStatus::Pending => "pending",
            ProposalStatus::Accepted => "accepted",
            ProposalStatus::Edited => "edited",
            ProposalStatus::Rejected => "rejected",
            ProposalStatus::Stale => "stale",
        };
        let n = self.conn.execute(
            "UPDATE proposals SET status = ? WHERE id = ? AND status = 'pending'",
            rusqlite::params![s, id.as_str()],
        )?;
        Ok(n > 0)
    }

    // ---------- findings ----------

    pub fn insert_finding(&self, f: &Finding) -> Result<()> {
        let sev = match f.severity {
            Severity::Error => "error",
            Severity::Warning => "warning",
            Severity::Info => "info",
        };
        self.conn.execute(
            "INSERT INTO findings (id, rule, severity, span_json, position, pos_sort, message, evidence, fix, context_sent)
             VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10)",
            rusqlite::params![
                f.id.as_str(), f.rule, sev,
                f.span.as_ref().map(serde_json::to_string).transpose()?,
                f.position.map(|p| p.to_string()), f.position.map(|p| p.sort_key()),
                f.message, serde_json::to_string(&f.evidence)?, f.fix, f.context_sent
            ],
        )?;
        Ok(())
    }

    /// Checker output is Author-scope material: findings reference real ids.
    pub fn findings(&self, scope: &Scope) -> Result<Vec<Finding>> {
        if !scope.is_author() {
            return Ok(Vec::new());
        }
        let mut st = self.conn.prepare(
            "SELECT id, rule, severity, span_json, position, pos_sort, message, evidence, fix, context_sent
             FROM findings ORDER BY created",
        )?;
        let rows = st.query_map([], map_finding)?;
        rows.collect::<std::result::Result<Vec<_>, _>>()
            .map_err(Into::into)
    }

    pub fn clear_findings(&self) -> Result<()> {
        self.conn.execute("DELETE FROM findings", [])?;
        Ok(())
    }

    pub fn remove_finding(&self, id: &FindingId) -> Result<bool> {
        Ok(self
            .conn
            .execute("DELETE FROM findings WHERE id = ?", [id.as_str()])?
            > 0)
    }

    // ---------- notebook ----------

    /// The Author's notebook — write-only by construction for other scopes:
    /// no read path exists on a non-author scope at all.
    pub fn capture_note(&self, body: &str) -> Result<String> {
        let id = ulid::Ulid::new().to_string();
        self.conn.execute(
            "INSERT INTO notebook (id, body) VALUES (?1, ?2)",
            rusqlite::params![id, body],
        )?;
        Ok(id)
    }

    pub fn update_notebook_entry(&self, id: &str, body: &str) -> Result<bool> {
        let n = self.conn.execute(
            "UPDATE notebook SET body = ?1 WHERE id = ?2",
            rusqlite::params![body, id],
        )?;
        Ok(n > 0)
    }

    pub fn delete_notebook_entry(&self, id: &str) -> Result<bool> {
        Ok(self
            .conn
            .execute("DELETE FROM notebook WHERE id = ?1", [id])?
            > 0)
    }

    pub fn notebook(&self, scope: &Scope) -> Result<Vec<(String, String, String)>> {
        if !scope.is_author() {
            return Ok(Vec::new());
        }
        let mut st = self
            .conn
            .prepare("SELECT id, body, created FROM notebook ORDER BY created")?;
        let rows = st.query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?;
        rows.collect::<std::result::Result<Vec<_>, _>>()
            .map_err(Into::into)
    }

    // ---------- checkpoints / kits ----------

    pub fn insert_checkpoint(&self, git_commit: Option<&str>, message: &str) -> Result<String> {
        let id = ulid::Ulid::new().to_string();
        self.conn.execute(
            "INSERT INTO checkpoints (id, git_commit, message) VALUES (?1,?2,?3)",
            rusqlite::params![id, git_commit, message],
        )?;
        Ok(id)
    }

    pub fn record_kit(
        &self,
        scope: &Scope,
        checkpoint: Option<&str>,
        path: Option<&str>,
    ) -> Result<String> {
        let id = ulid::Ulid::new().to_string();
        self.conn.execute(
            "INSERT INTO kits (id, scope_json, checkpoint, path) VALUES (?1,?2,?3,?4)",
            rusqlite::params![id, serde_json::to_string(scope)?, checkpoint, path],
        )?;
        Ok(id)
    }
}
