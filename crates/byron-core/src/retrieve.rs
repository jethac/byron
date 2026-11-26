//! Retrieval (TDD §4.2 / issue #63): assemble a context pack under a scope.
//! Legs: FTS5 lexical over chunks + facts, entity-graph expansion, and a
//! dense leg over stored embeddings when available. All legs are filtered
//! by the scope predicate before any scoring — scope is never a ranking.

use crate::error::Result;
use crate::ids::{ChunkId, EntityId, NodeId};
use crate::model::{f16_to_f32, Chunk, Embedding, Fact, PlanNode, Thread, ThreadStatus};
use crate::position::Position;
use crate::scope::Scope;
use crate::store::Store;
use std::collections::{HashMap, HashSet};

#[derive(Debug, Default)]
pub struct ContextPack {
    pub chunks: Vec<Chunk>,
    pub facts: Vec<Fact>,
    pub entities: Vec<EntityId>,
    pub threads: Vec<Thread>,
    pub plan: Vec<PlanNode>,
}

#[derive(Debug, Clone)]
pub struct RetrieveOpts {
    /// Token-ish budget (chars/4 heuristic) for chunk text.
    pub budget_chars: usize,
    pub fts_limit: usize,
    pub expand_hops: usize,
}

impl Default for RetrieveOpts {
    fn default() -> Self {
        Self {
            budget_chars: 8_000,
            fts_limit: 20,
            expand_hops: 1,
        }
    }
}

/// Lexical + entity expansion retrieval under `scope`.
pub fn retrieve(
    store: &Store,
    scope: &Scope,
    query: &str,
    entities_hint: &[EntityId],
    opts: &RetrieveOpts,
) -> Result<ContextPack> {
    let mut pack = ContextPack::default();

    // Lexical leg: FTS5 over chunk text (scope applied in SQL).
    let fts_query = fts_escape(query);
    let mut scored: Vec<(Chunk, f64)> = if fts_query.is_empty() {
        Vec::new()
    } else {
        store.search_chunks(scope, &fts_query, opts.fts_limit)?
    };

    // Entity leg: chunks mentioning the hinted entities.
    let mut seen: HashSet<String> = scored
        .iter()
        .map(|(c, _)| c.id.as_str().to_string())
        .collect();
    for e in entities_hint {
        for c in store.chunks_mentioning(scope, e)? {
            if seen.insert(c.id.as_str().to_string()) {
                scored.push((c, 0.0));
            }
        }
    }

    // Budget by chars.
    let mut budget = opts.budget_chars;
    scored.sort_by_key(|c| c.0.position);
    for (c, _) in scored {
        if c.text.len() > budget {
            continue;
        }
        budget -= c.text.len();
        pack.chunks.push(c);
    }

    // Fact leg: FTS over fact side table + facts about hinted entities.
    let mut fact_seen: HashSet<String> = HashSet::new();
    if !fts_query.is_empty() {
        for f in store.search_facts(scope, &fts_query, opts.fts_limit)? {
            if fact_seen.insert(f.id.as_str().to_string()) {
                pack.facts.push(f);
            }
        }
    }
    for e in entities_hint {
        for f in store.facts_about(scope, e)? {
            if fact_seen.insert(f.id.as_str().to_string()) {
                pack.facts.push(f);
            }
        }
    }

    pack.threads = store.threads(scope, false)?;
    pack.entities = entities_hint.to_vec();
    Ok(pack)
}

/// Cosine similarity over packed f16 embedding blobs (TDD §8 chunk_vec).
pub fn cosine(a: &[u8], b: &[u8]) -> f32 {
    let n = a.len().min(b.len()) / 2;
    if n == 0 {
        return 0.0;
    }
    let (mut dot, mut na, mut nb) = (0f32, 0f32, 0f32);
    for i in 0..n {
        let x = f16_to_f32(u16::from_le_bytes([a[i * 2], a[i * 2 + 1]]));
        let y = f16_to_f32(u16::from_le_bytes([b[i * 2], b[i * 2 + 1]]));
        dot += x * y;
        na += x * x;
        nb += y * y;
    }
    if na == 0.0 || nb == 0.0 {
        0.0
    } else {
        dot / (na.sqrt() * nb.sqrt())
    }
}

/// Dense re-rank: given a query embedding, rescore candidate chunks.
pub fn dense_rank(query: &[u8], chunks: &[Chunk]) -> Vec<(Chunk, f32)> {
    let mut out: Vec<(Chunk, f32)> = chunks
        .iter()
        .filter_map(|c| {
            c.embedding
                .as_ref()
                .map(|e| (c.clone(), cosine(query, &e.0)))
        })
        .collect();
    out.sort_by(|a, b| b.1.partial_cmp(&a.1).unwrap_or(std::cmp::Ordering::Equal));
    out
}

fn fts_escape(q: &str) -> String {
    let terms: Vec<String> = q
        .split_whitespace()
        .filter(|t| t.chars().any(|c| c.is_alphanumeric()))
        .map(|t| format!("\"{}\"", t.replace('"', "")))
        .collect();
    terms.join(" OR ")
}

/// Coarse-to-fine merge used by the search pipeline: fold `dense` order into
/// `lexical` hits, dense hits not already present appended by score.
pub fn merge_legs(
    lexical: Vec<(Chunk, f64)>,
    dense: Vec<(Chunk, f32)>,
    limit: usize,
) -> Vec<Chunk> {
    let mut seen: HashSet<String> = HashSet::new();
    let mut out = Vec::new();
    for (c, _) in lexical {
        if seen.insert(c.id.as_str().to_string()) {
            out.push(c);
        }
    }
    let mut rest: Vec<(Chunk, f32)> = dense
        .into_iter()
        .filter(|(c, _)| !seen.contains(c.id.as_str()))
        .collect();
    rest.sort_by(|a, b| b.1.partial_cmp(&a.1).unwrap_or(std::cmp::Ordering::Equal));
    out.extend(rest.into_iter().map(|(c, _)| c));
    out.truncate(limit);
    out
}

// ---------------------------------------------------------------------------
// Hybrid retrieval (TDD §4.2, issue #63)
//
//   1. Scope predicate -> visible subset (in SQL, before anything else).
//   2. Lexical leg: FTS5 over visible chunks.
//   3. Semantic leg: exact 256-d cosine scan over visible embeddings, then a
//      768-d re-rank of the top-K. No ANN index — the visible subset is small
//      enough to scan exactly, and exactness keeps the candidate set
//      auditable for the leak tests.
//   4. Reciprocal-rank fusion, then structured boosts for entities named in
//      the target node and its ancestors, and for open threads.
// ---------------------------------------------------------------------------

#[derive(Debug, Clone)]
pub struct HybridOpts {
    /// FTS5 match cap on the lexical leg.
    pub fts_limit: usize,
    /// Candidates the coarse 256-d scan passes to the 768-d re-rank.
    pub coarse_k: usize,
    /// RRF damping constant (60 is the conventional default).
    pub rrf_k: f64,
    /// Added to the fused score when a chunk mentions an entity that appears
    /// in the target node's span or an ancestor's span.
    pub entity_boost: f64,
    /// Added when a chunk is marked against, or mentions an entity of, an
    /// open thread.
    pub thread_boost: f64,
    /// Final result cap.
    pub limit: usize,
}

impl Default for HybridOpts {
    fn default() -> Self {
        Self {
            fts_limit: 20,
            coarse_k: 16,
            rrf_k: 60.0,
            entity_boost: 0.02,
            thread_boost: 0.01,
            limit: 20,
        }
    }
}

/// A fused retrieval result with its provenance — which legs saw it and how
/// much structure boosted it. Kept transparent because the UI shows every
/// item before it reaches a prompt.
#[derive(Debug, Clone)]
pub struct RankedChunk {
    pub chunk: Chunk,
    pub score: f64,
    pub lexical_rank: Option<usize>,
    pub semantic_rank: Option<usize>,
    pub boost: f64,
}

/// The semantic leg alone (TDD §4.2 step 3): exact cosine scan at the first
/// [`Embedding::COARSE_DIMS`] dims over the scope-visible subset, re-rank of
/// the top `coarse_k` at full [`Embedding::DIMS`]. Returns re-ranked order.
///
/// **CRITICAL INVARIANT:** `store.embedded_chunks(scope)` applies the SQL
/// scope predicate BEFORE any vector is read or scored, so out-of-scope chunks
/// never participate in coarse scanning, top-K selection, or re-ranking.
pub fn semantic_leg(
    store: &Store,
    scope: &Scope,
    query: &Embedding,
    coarse_k: usize,
) -> Result<Vec<(Chunk, f32)>> {
    // Scope predicate first — `embedded_chunks` reads only id + blob under it.
    let visible = store.embedded_chunks(scope)?;
    let query_coarse = query.prefix(Embedding::COARSE_DIMS);
    let mut coarse: Vec<(usize, f32)> = visible
        .iter()
        .enumerate()
        .map(|(i, (_, emb))| (i, cosine(query_coarse, emb.prefix(Embedding::COARSE_DIMS))))
        .collect();
    coarse.sort_by(|a, b| b.1.partial_cmp(&a.1).unwrap_or(std::cmp::Ordering::Equal));
    coarse.truncate(coarse_k);

    // 768-d re-rank of the coarse top-K only.
    let top_ids: Vec<ChunkId> = coarse.iter().map(|(i, _)| visible[*i].0.clone()).collect();
    let fine: HashMap<String, f32> = coarse
        .iter()
        .map(|(i, _)| {
            let (id, emb) = &visible[*i];
            (id.as_str().to_string(), cosine(&query.0, &emb.0))
        })
        .collect();
    let rows = store.chunks_by_ids(scope, &top_ids)?; // still scoped
    let mut out: Vec<(Chunk, f32)> = rows
        .into_iter()
        .map(|c| {
            let s = fine.get(c.id.as_str()).copied().unwrap_or(0.0);
            (c, s)
        })
        .collect();
    out.sort_by(|a, b| b.1.partial_cmp(&a.1).unwrap_or(std::cmp::Ordering::Equal));
    Ok(out)
}

/// Reciprocal-rank fusion over the two legs (TDD §4.2 step 4). Rank is
/// 1-based within each leg; a chunk absent from a leg gets no contribution.
pub fn fuse_rrf(
    lexical: &[(Chunk, f64)],
    semantic: &[(Chunk, f32)],
    k: f64,
) -> Vec<(Chunk, f64, Option<usize>, Option<usize>)> {
    let mut acc: HashMap<String, (Chunk, f64, Option<usize>, Option<usize>)> = HashMap::new();
    for (i, (c, _)) in lexical.iter().enumerate() {
        let e = acc
            .entry(c.id.as_str().to_string())
            .or_insert_with(|| (c.clone(), 0.0, None, None));
        e.1 += 1.0 / (k + i as f64 + 1.0);
        e.2 = Some(i + 1);
    }
    for (i, (c, _)) in semantic.iter().enumerate() {
        let e = acc
            .entry(c.id.as_str().to_string())
            .or_insert_with(|| (c.clone(), 0.0, None, None));
        e.1 += 1.0 / (k + i as f64 + 1.0);
        e.3 = Some(i + 1);
    }
    let mut out: Vec<_> = acc.into_values().collect();
    out.sort_by(|a, b| {
        b.1.partial_cmp(&a.1)
            .unwrap_or(std::cmp::Ordering::Equal)
            .then(a.0.position.cmp(&b.0.position))
            .then(a.0.id.cmp(&b.0.id))
    });
    out
}

/// Entity ids relevant to a drafting target (TDD §4.2 step 4): every entity
/// with a chunk mention inside the target leaf's span or any ancestor's span
/// (clamped to the scope's bound), plus entities on the chain's threads and
/// facts_to_* lists when permitted by scope. Filtered to entities visible
/// under `scope` so redaction holds even for boost inputs.
fn target_entities(store: &Store, scope: &Scope, target: &NodeId) -> Result<HashSet<String>> {
    let far_future = Position {
        book: u16::MAX,
        chapter: u32::MAX,
        scene: u16::MAX,
        para: Some(u32::MAX),
    };
    let bound = scope.upto().copied().unwrap_or(far_future);
    let can_read_plan_links = scope.is_author() || matches!(scope, Scope::Drafter { .. });
    let mut wanted: HashSet<String> = HashSet::new();
    let scope_threads = store.threads(scope, false)?;
    let thread_entities: HashMap<String, &Thread> = scope_threads
        .iter()
        .map(|t| (t.id.as_str().to_string(), t))
        .collect();
    for node in store.drafter_plan(target)? {
        // Never consult a future plan node past the scope bound when not Author/Drafter.
        if !can_read_plan_links && node.span.0 > bound {
            continue;
        }
        let until = node.span.1.unwrap_or(far_future).min(bound);
        if node.span.0 <= until {
            for e in store.entities_in_span(&node.span.0, &until)? {
                wanted.insert(e.as_str().to_string());
            }
        }
        if can_read_plan_links {
            for t in &node.threads {
                if let Some(th) = thread_entities.get(t.as_str()) {
                    for e in &th.entities {
                        wanted.insert(e.as_str().to_string());
                    }
                }
            }
            for fid in node
                .facts_to_establish
                .iter()
                .chain(node.facts_to_plant.iter())
            {
                if let Some(f) = store.fact(fid, scope)? {
                    wanted.insert(f.subject.as_str().to_string());
                    if let crate::model::FactObject::Entity(e) = &f.object {
                        wanted.insert(e.as_str().to_string());
                    }
                }
            }
        }
    }
    // Translator redaction can omit whole entity kinds; scope-filter the set.
    let visible: HashSet<String> = store
        .entities(scope, None)?
        .into_iter()
        .map(|e| e.id.as_str().to_string())
        .collect();
    Ok(wanted.intersection(&visible).cloned().collect())
}

/// Chunks tied to open threads at this scope: they carry a marker on the
/// thread, or they mention one of the thread's entities. A thread whose
/// payoff occurs AFTER `scope.upto()` is still open at `scope`.
fn open_thread_boosts(store: &Store, scope: &Scope) -> Result<(HashSet<String>, HashSet<String>)> {
    let open: Vec<Thread> = store
        .threads(scope, false)?
        .into_iter()
        .filter(|t| {
            t.status == ThreadStatus::Open
                || (t.status == ThreadStatus::Paid
                    && scope
                        .upto()
                        .is_some_and(|u| t.paid_at.is_some_and(|p| p > *u)))
        })
        .collect();
    let open_ids: HashSet<String> = open.iter().map(|t| t.id.as_str().to_string()).collect();
    let entities: HashSet<String> = open
        .iter()
        .flat_map(|t| t.entities.iter().map(|e| e.as_str().to_string()))
        .collect();
    let chunks: HashSet<String> = store
        .markers(scope, None)?
        .into_iter()
        .filter(|m| m.thread.as_ref().map(|t| open_ids.contains(t.as_str())) == Some(true))
        .map(|m| m.span.chunk.as_str().to_string())
        .collect();
    Ok((chunks, entities))
}

/// Full hybrid retrieval (TDD §4.2): scope, lexical + semantic legs, RRF
/// fusion, structured boosts. `query_embedding` is optional — when absent
/// (no embedder wired) the fused list is the lexical leg alone. `target` is
/// the plan leaf being drafted; its ancestors drive the entity boost.
pub fn hybrid_retrieve(
    store: &Store,
    scope: &Scope,
    query_text: &str,
    query_embedding: Option<&Embedding>,
    target: Option<&NodeId>,
    opts: &HybridOpts,
) -> Result<Vec<RankedChunk>> {
    // Step 2: lexical leg under scope.
    let fts_query = fts_escape(query_text);
    let lexical: Vec<(Chunk, f64)> = if fts_query.is_empty() {
        Vec::new()
    } else {
        store.search_chunks(scope, &fts_query, opts.fts_limit)?
    };

    // Step 3: semantic leg under scope.
    let semantic: Vec<(Chunk, f32)> = match query_embedding {
        Some(q) => semantic_leg(store, scope, q, opts.coarse_k)?,
        None => Vec::new(),
    };

    // Step 4: fuse, then boost.
    let fused = fuse_rrf(&lexical, &semantic, opts.rrf_k);
    let (thread_chunks, thread_entities) = open_thread_boosts(store, scope)?;
    let boost_entities = match target {
        Some(t) => target_entities(store, scope, t)?,
        None => HashSet::new(),
    };

    let mut out: Vec<RankedChunk> = fused
        .into_iter()
        .map(|(chunk, score, lex, sem)| {
            let mut boost = 0.0;
            if chunk
                .entities
                .iter()
                .any(|e| boost_entities.contains(e.as_str()))
            {
                boost += opts.entity_boost;
            }
            if thread_chunks.contains(chunk.id.as_str())
                || chunk
                    .entities
                    .iter()
                    .any(|e| thread_entities.contains(e.as_str()))
            {
                boost += opts.thread_boost;
            }
            RankedChunk {
                chunk,
                score: score + boost,
                lexical_rank: lex,
                semantic_rank: sem,
                boost,
            }
        })
        .collect();
    out.sort_by(|a, b| {
        b.score
            .partial_cmp(&a.score)
            .unwrap_or(std::cmp::Ordering::Equal)
            .then(a.chunk.position.cmp(&b.chunk.position))
            .then(a.chunk.id.cmp(&b.chunk.id))
    });
    out.truncate(opts.limit);
    Ok(out)
}
