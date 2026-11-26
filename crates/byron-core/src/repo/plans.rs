use crate::error::{Error, Result};
use crate::ids::{EntityId, FactId, NodeId, ThreadId};
use crate::model::{NodeStatus, PlanNode};
use crate::position::Position;
use crate::scope::{Scope, ScopedTable};
use crate::store::Store;
use rusqlite::params_from_iter;

fn status_str(s: NodeStatus) -> &'static str {
    match s {
        NodeStatus::Planned => "planned",
        NodeStatus::Drafted => "drafted",
        NodeStatus::Written => "written",
        NodeStatus::Cut => "cut",
    }
}

fn status_from(s: &str) -> NodeStatus {
    match s {
        "drafted" => NodeStatus::Drafted,
        "written" => NodeStatus::Written,
        "cut" => NodeStatus::Cut,
        _ => NodeStatus::Planned,
    }
}

fn prov_from(s: &str) -> crate::model::Provenance {
    if let Some(rest) = s.strip_prefix("extracted:") {
        crate::model::Provenance::Extracted {
            model: rest.to_string(),
            chunk: None,
        }
    } else if let Some(src) = s.strip_prefix("imported:") {
        crate::model::Provenance::Imported {
            source: src.to_string(),
        }
    } else {
        crate::model::Provenance::Author
    }
}

fn map_node(row: &rusqlite::Row) -> rusqlite::Result<PlanNode> {
    let parent: Option<String> = row.get(1)?;
    let span_from: String = row.get(3)?;
    let span_until: Option<String> = row.get(5)?;
    let parse = |s: &str, idx: usize| -> rusqlite::Result<Position> {
        Position::parse(s).map_err(|e| {
            rusqlite::Error::FromSqlConversionFailure(idx, rusqlite::types::Type::Text, Box::new(e))
        })
    };
    let syn_prov: Option<String> = row.get(9)?;
    let threads_json: String = row.get(11)?;
    let fte_json: String = row.get(12)?;
    let ftp_json: String = row.get(13)?;
    let order: i64 = row.get(14)?;
    let id_list = |s: &str| -> Vec<String> { serde_json::from_str(s).unwrap_or_default() };
    Ok(PlanNode {
        id: NodeId(row.get(0)?),
        parent: parent.map(NodeId),
        label: row.get(2)?,
        span: (
            parse(&span_from, 3)?,
            span_until.as_deref().map(|s| parse(s, 5)).transpose()?,
        ),
        summary: row.get(7)?,
        synopsis: row.get(8)?,
        synopsis_provenance: syn_prov.map(|p| prov_from(&p)),
        status: status_from(&row.get::<_, String>(10)?),
        threads: id_list(&threads_json).into_iter().map(ThreadId).collect(),
        facts_to_establish: id_list(&fte_json).into_iter().map(FactId).collect(),
        facts_to_plant: id_list(&ftp_json).into_iter().map(FactId).collect(),
        order: order as u32,
    })
}

impl Store {
    /// Insert a plan node. Invariants (TDD §5.2): a node's span is contained
    /// by its parent's span; ord is unique within the parent.
    pub fn insert_node(&self, n: &PlanNode) -> Result<()> {
        if n.span.1.is_some_and(|end| end <= n.span.0) {
            return Err(Error::Invariant(
                "plan span must have a positive length".into(),
            ));
        }
        let contains = |parent: &PlanNode, child: &PlanNode| {
            child.span.0 >= parent.span.0
                && match parent.span.1 {
                    None => true,
                    Some(end) => {
                        child.span.0 < end && child.span.1.is_some_and(|child_end| child_end <= end)
                    }
                }
        };
        let mut ancestor = n.parent.clone();
        let mut seen = std::collections::HashSet::from([n.id.clone()]);
        while let Some(id) = ancestor {
            if !seen.insert(id.clone()) {
                return Err(Error::Invariant("plan ancestry contains a cycle".into()));
            }
            ancestor = self
                .node(&id)?
                .ok_or_else(|| Error::NotFound(format!("plan node {id}")))?
                .parent;
        }
        if let Some(parent_id) = &n.parent {
            let parent = self
                .node(parent_id)?
                .ok_or_else(|| Error::NotFound(format!("plan node {parent_id}")))?;
            if !contains(&parent, n) {
                return Err(Error::Invariant(format!(
                    "node {} escapes the span of parent {}",
                    n.id, parent.id
                )));
            }
        }
        for child in self.nodes(&Scope::Author, Some(&n.id))? {
            if !contains(n, &child) {
                return Err(Error::Invariant(format!(
                    "updated plan {} would exclude child {}",
                    n.id, child.id
                )));
            }
        }
        self.write_node(n)
    }

    fn write_node(&self, n: &PlanNode) -> Result<()> {
        let threads =
            serde_json::to_string(&n.threads.iter().map(|t| t.as_str()).collect::<Vec<_>>())?;
        let fte = serde_json::to_string(
            &n.facts_to_establish
                .iter()
                .map(|f| f.as_str())
                .collect::<Vec<_>>(),
        )?;
        let ftp = serde_json::to_string(
            &n.facts_to_plant
                .iter()
                .map(|f| f.as_str())
                .collect::<Vec<_>>(),
        )?;
        let syn_prov = n.synopsis_provenance.as_ref().map(|p| match p {
            crate::model::Provenance::Author => "author".to_string(),
            crate::model::Provenance::Extracted { model, .. } => format!("extracted:{model}"),
            crate::model::Provenance::Imported { source } => format!("imported:{source}"),
        });
        self.conn.execute(
            "INSERT INTO plan_nodes (id, parent, ord, label, span_from, span_from_sort,
                span_until, span_until_sort, summary, synopsis, synopsis_provenance, status,
                threads, facts_to_establish, facts_to_plant)
             VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13,?14,?15)
             ON CONFLICT(id) DO UPDATE SET parent=excluded.parent, ord=excluded.ord,
                label=excluded.label, span_from=excluded.span_from, span_from_sort=excluded.span_from_sort,
                span_until=excluded.span_until, span_until_sort=excluded.span_until_sort,
                summary=excluded.summary, synopsis=excluded.synopsis,
                synopsis_provenance=excluded.synopsis_provenance, status=excluded.status,
                threads=excluded.threads, facts_to_establish=excluded.facts_to_establish,
                facts_to_plant=excluded.facts_to_plant",
            rusqlite::params![
                n.id.as_str(), n.parent.as_ref().map(|p| p.as_str()), n.order as i64, n.label,
                n.span.0.to_string(), n.span.0.sort_key(),
                n.span.1.map(|p| p.to_string()), n.span.1.map(|p| p.sort_key()),
                n.summary, n.synopsis, syn_prov, status_str(n.status),
                threads, fte, ftp,
            ],
        )?;
        Ok(())
    }

    /// Delete a plan node. Refuses if the node has children unless `cascade` is
    /// true, in which case its subtree is deleted atomically.
    pub fn delete_node(&self, id: &NodeId, cascade: bool) -> Result<bool> {
        if self.node(id)?.is_none() {
            return Ok(false);
        }
        let children = self.nodes(&Scope::Author, Some(id))?;
        if !children.is_empty() && !cascade {
            return Err(Error::Invariant(format!(
                "plan node {id} still has {} child node(s); delete or reparent them first, or pass cascade",
                children.len()
            )));
        }
        self.atomic(|s| {
            fn remove_subtree(store: &Store, node_id: &NodeId) -> Result<()> {
                for child in store.nodes(&Scope::Author, Some(node_id))? {
                    remove_subtree(store, &child.id)?;
                }
                store
                    .conn
                    .execute("DELETE FROM plan_nodes WHERE id = ?", [node_id.as_str()])?;
                Ok(())
            }
            remove_subtree(s, id)
        })?;
        Ok(true)
    }

    /// Assign sequential `ord` values (0, 1, 2, …) to siblings sharing `parent`.
    pub fn reorder_siblings(&self, parent: Option<&NodeId>, ordered_ids: &[NodeId]) -> Result<()> {
        self.atomic(|s| {
            for (idx, id) in ordered_ids.iter().enumerate() {
                let node = s
                    .node(id)?
                    .ok_or_else(|| Error::NotFound(format!("plan node {id}")))?;
                if node.parent.as_ref() != parent {
                    return Err(Error::Invariant(format!(
                        "plan node {id} does not belong to the requested parent"
                    )));
                }
                s.conn.execute(
                    "UPDATE plan_nodes SET ord = ?1 WHERE id = ?2",
                    rusqlite::params![idx as i64, id.as_str()],
                )?;
            }
            Ok(())
        })
    }

    pub fn node(&self, id: &NodeId) -> Result<Option<PlanNode>> {
        let mut st = self.conn.prepare(
            "SELECT id, parent, label, span_from, span_from_sort, span_until, span_until_sort,
                summary, synopsis, synopsis_provenance, status, threads, facts_to_establish, facts_to_plant, ord
             FROM plan_nodes WHERE id = ?",
        )?;
        let mut rows = st.query_map([id.as_str()], map_node)?;
        Ok(rows.next().transpose()?)
    }

    /// Plan nodes visible under scope. `summary` is a notebook field — never
    /// selected for non-Author scopes; `synopsis` is the shared field.
    /// The link arrays (`threads`, `facts_to_establish`, `facts_to_plant`)
    /// are Author planning intent (#100): at any non-Author scope they are
    /// read as empty, so hidden threads/future facts cannot be learned from
    /// plan rows, scoped kits, or checker findings derived from them.
    /// `parent=None` returns every visible node (the whole plan frontier).
    pub fn nodes(&self, scope: &Scope, parent: Option<&NodeId>) -> Result<Vec<PlanNode>> {
        let f = scope.where_for(ScopedTable::PlanNodes);
        let (summary_col, threads_col, fte_col, ftp_col) = if scope.is_author() {
            ("summary", "threads", "facts_to_establish", "facts_to_plant")
        } else {
            (
                "'' AS summary",
                "'[]' AS threads",
                "'[]' AS facts_to_establish",
                "'[]' AS facts_to_plant",
            )
        };
        let mut sql = format!(
            "SELECT id, parent, label, span_from, span_from_sort, span_until, span_until_sort,
                {summary_col}, synopsis, synopsis_provenance, status, {threads_col}, {fte_col}, {ftp_col}, ord
             FROM plan_nodes WHERE {}",
            f.clause
        );
        let mut params = f.params;
        if let Some(p) = parent {
            sql.push_str(" AND parent = ?");
            params.push(p.as_str().to_string());
        }
        sql.push_str(" ORDER BY span_from_sort, id");
        let mut st = self.conn.prepare(&sql)?;
        let rows = st.query_map(params_from_iter(params), map_node)?;
        rows.collect::<std::result::Result<Vec<_>, _>>()
            .map_err(Into::into)
    }

    /// The Drafter's plan lane (TDD §4.1): leaf L + ancestors' summaries.
    /// Returns (ancestors of L inclusive) — leaves of L's subtree are excluded.
    pub fn drafter_plan(&self, leaf: &NodeId) -> Result<Vec<PlanNode>> {
        let mut chain = Vec::new();
        let mut cur = Some(leaf.clone());
        while let Some(id) = cur {
            let n = self
                .node(&id)?
                .ok_or_else(|| Error::NotFound(format!("plan node {id}")))?;
            cur = n.parent.clone();
            chain.push(n);
        }
        chain.reverse();
        Ok(chain)
    }

    /// Coverage support (checker §6.3): nodes whose facts_to_establish contain
    /// `fact`, used to detect "established but unplanned" drift.
    pub fn nodes_establishing(&self, fact: &FactId) -> Result<Vec<PlanNode>> {
        let mut st = self.conn.prepare(
            "SELECT id, parent, label, span_from, span_from_sort, span_until, span_until_sort,
                summary, synopsis, synopsis_provenance, status, threads, facts_to_establish, facts_to_plant, ord
             FROM plan_nodes WHERE facts_to_establish LIKE '%' || ? || '%'",
        )?;
        let rows = st.query_map([fact.as_str()], map_node)?;
        rows.collect::<std::result::Result<Vec<_>, _>>()
            .map_err(Into::into)
    }

    /// Entities appearing in a node's span: for drift detection — entity
    /// present in scene chunks within [span_from, span_until] but absent from
    /// the node's expected threads (TDD §6.3 "material presence").
    pub fn entities_in_span(&self, from: &Position, until: &Position) -> Result<Vec<EntityId>> {
        let mut st = self.conn.prepare(
            "SELECT DISTINCT j.value FROM chunks c, json_each(c.entities) j
             WHERE c.pos_sort >= ? AND c.pos_sort <= ?",
        )?;
        let rows = st.query_map(rusqlite::params![from.sort_key(), until.sort_key()], |r| {
            r.get::<_, String>(0)
        })?;
        rows.collect::<std::result::Result<Vec<_>, _>>()
            .map(|v| v.into_iter().map(EntityId).collect())
            .map_err(Into::into)
    }
}
