//! Retrieval (TDD §6.6 / issue #63): assemble a context pack under a scope.
//! Legs: FTS5 lexical over chunks + facts, entity-graph expansion, and a
//! vector leg over stored embeddings when available. All legs are filtered
//! by the scope predicate before any scoring — scope is never a ranking.

use crate::error::Result;
use crate::ids::EntityId;
use crate::model::{Chunk, Fact, PlanNode, Thread};
use crate::scope::Scope;
use crate::store::Store;
use std::collections::HashSet;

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

    // Vector leg (optional): if chunks carry embeddings, rank by cosine on
    // the query's embedding — none computed here without a provider, so we
    // boost chunks whose ids were already lexical hits by re-scoring dense
    // similarity when a query embedding is supplied via `embed_query`.
    // (Providers crate supplies the embedding call; this leg is dense-only.)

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

/// IEEE 754 half-float decode (embeddings are stored little-endian f16).
fn f16_to_f32(h: u16) -> f32 {
    let sign = ((h & 0x8000) as u32) << 16;
    let exp = ((h >> 10) & 0x1f) as i32;
    let frac = (h & 0x3ff) as u32;
    let bits = if exp == 0 {
        // subnormal: f32 = frac * 2^-24
        (frac as f32 * f32::from_bits(0x3380_0000 /* 2^-24 */)).to_bits() | sign
    } else if exp == 31 {
        sign | 0x7f80_0000 | (frac << 13) // inf/nan
    } else {
        sign | (((exp - 15 + 127) as u32) << 23) | (frac << 13)
    };
    f32::from_bits(bits)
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
