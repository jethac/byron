//! The reveal gate (TDD §3.2): keeps names/facts that are not yet known at
//! position N out of any output bound for a non-Author scope — summaries,
//! kits, previews, model context.
//!
//! `gate(scope, text)` returns the spoiler strings found. `genericise`
//! rewrites text replacing each spoiler with the entity's genericisation
//! lexicon term (per-project `generic_names`), or a pronoun-ish placeholder
//! when the lexicon has no entry.

use crate::error::Result;
use crate::ids::EntityId;
use crate::position::Position;
use crate::scope::{Scope, ScopedTable};
use crate::store::Store;

#[derive(Debug, Clone)]
pub struct Spoiler {
    /// The literal string found in the text.
    pub found: String,
    /// Entity it would reveal.
    pub entity: EntityId,
    /// Why it is hidden at N.
    pub reason: SpoilerReason,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SpoilerReason {
    /// Alias whose `known_from` is after N.
    AliasNotYetKnown,
    /// Alias expired before N (no longer the name the reader uses).
    AliasExpired,
    /// Canonical name never aliased to the reader at N.
    CanonicalUnrevealed,
}

/// All strings that would spoil something at `scope`'s position:
/// every alias whose window does not cover N, plus canonical names of
/// entities with NO alias known at N.
pub fn spoilers_at(store: &Store, scope: &Scope) -> Result<Vec<Spoiler>> {
    if scope.is_author() {
        return Ok(Vec::new());
    }
    let upto: Position = match scope.upto() {
        Some(p) => *p,
        None => return Ok(Vec::new()),
    };
    let mut out = Vec::new();
    let all_aliases = store.all_aliases_raw()?;
    // Entity -> does it have any alias known at N?
    let mut known_entities: std::collections::HashSet<String> = Default::default();
    for a in &all_aliases {
        let known = a.known_from <= upto && a.known_until.map(|u| u > upto).unwrap_or(true);
        if known {
            known_entities.insert(a.entity.as_str().to_string());
        } else {
            let reason = if a.known_from > upto {
                SpoilerReason::AliasNotYetKnown
            } else {
                SpoilerReason::AliasExpired
            };
            out.push(Spoiler {
                found: a.name.clone(),
                entity: a.entity.clone(),
                reason,
            });
        }
    }
    // Canonical names are author-facing and may themselves be spoilers:
    // flag the canonical string whenever it differs from every alias the
    // reader currently knows for that entity (and always when none known).
    let known_names: std::collections::HashSet<String> = all_aliases
        .iter()
        .filter(|a| known_entities.contains(a.entity.as_str()))
        .map(|a| a.name.clone())
        .collect();
    let entities = store.entities(scope, None)?;
    for e in entities {
        let has_known_alias = known_entities.contains(e.id.as_str());
        if !has_known_alias || !known_names.contains(&e.canonical) {
            out.push(Spoiler {
                found: e.canonical.clone(),
                entity: e.id.clone(),
                reason: SpoilerReason::CanonicalUnrevealed,
            });
        }
    }
    // Longest first so replacement doesn't leave partial hits.
    out.sort_by_key(|s| std::cmp::Reverse(s.found.len()));
    Ok(out)
}

/// Find spoilers in `text` at `scope`. Whole-word-ish matching: hit must be
/// bounded by non-alphanumeric characters (or string edges).
pub fn gate(store: &Store, scope: &Scope, text: &str) -> Result<Vec<Spoiler>> {
    let candidates = spoilers_at(store, scope)?;
    Ok(candidates
        .into_iter()
        .filter(|s| contains_word(text, &s.found))
        .collect())
}

fn contains_word(haystack: &str, needle: &str) -> bool {
    if needle.is_empty() {
        return false;
    }
    let mut start = 0;
    while let Some(off) = haystack[start..].find(needle) {
        let idx = start + off;
        let before_ok = haystack[..idx]
            .chars()
            .next_back()
            .map(|c| !c.is_alphanumeric())
            .unwrap_or(true);
        let after_idx = idx + needle.len();
        let after_ok = haystack[after_idx..]
            .chars()
            .next()
            .map(|c| !c.is_alphanumeric())
            .unwrap_or(true);
        if before_ok && after_ok {
            return true;
        }
        start = idx
            + haystack[idx..]
                .chars()
                .next()
                .map(char::len_utf8)
                .unwrap_or(1);
    }
    false
}

/// Rewrite `text` for `scope`: replace each spoiler with the entity's
/// genericisation term (from the project lexicon) or `"a figure"`.
pub fn genericise(store: &Store, scope: &Scope, text: &str) -> Result<String> {
    let found = gate(store, scope, text)?;
    let mut out = text.to_string();
    for s in found {
        let replacement = store
            .generic_for(&s.entity)?
            .unwrap_or_else(|| "a figure".to_string());
        out = replace_word(&out, &s.found, &replacement);
    }
    Ok(out)
}

fn replace_word(haystack: &str, needle: &str, replacement: &str) -> String {
    let mut result = String::with_capacity(haystack.len());
    let mut start = 0;
    while let Some(off) = haystack[start..].find(needle) {
        let idx = start + off;
        let before_ok = haystack[..idx]
            .chars()
            .next_back()
            .map(|c| !c.is_alphanumeric())
            .unwrap_or(true);
        let after_idx = idx + needle.len();
        let after_ok = haystack[after_idx..]
            .chars()
            .next()
            .map(|c| !c.is_alphanumeric())
            .unwrap_or(true);
        if before_ok && after_ok {
            result.push_str(&haystack[start..idx]);
            result.push_str(replacement);
            start = after_idx;
        } else {
            result.push_str(&haystack[start..after_idx]);
            start = after_idx;
        }
    }
    result.push_str(&haystack[start..]);
    result
}

/// Convenience: is this fact row's marker/fact note table scoped at all?
/// Facts themselves gate on `revealed_sort`, handled by the SQL predicate —
/// this module only handles *text* bound for a scoped reader.
pub(crate) fn _scope_table_marker(_: &Scope, _: ScopedTable) {}
