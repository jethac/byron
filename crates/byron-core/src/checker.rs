//! Deterministic continuity checker (TDD §6, issue #36).
//!
//! Every rule is a pure function over scope-respecting reads: at non-Author
//! scopes the checker only sees rows the scope predicates admit, so a
//! reader-scoped run cannot surface hidden aliases, facts, titles, or notes.
//! `check` performs no writes — prose and canon are never edited, and
//! persistence of findings is a caller concern.
//!
//! Rule ids (stable strings, togglable through [`CheckOpts::skip`]):
//! `early_reveal`, `contradiction_structured`, `missed_beat`,
//! `dropped_thread`, `overdue_payoff`. Finding ids are derived from rule,
//! position, evidence, and message, so repeated runs on the same store
//! produce byte-identical output.
//!
//! Honest heuristic limits, by design: structured contradictions are only
//! reported for the explicit functional-predicate allowlist in
//! [`CheckOpts::functional_predicates`] (multi-valued relations legitimately
//! coexist); alias mentions after an alias window has ended are never early
//! reveals (characters may recall old names); and cross-book thread gaps
//! are grounded in observed chapter maxima, skipping the rule when a needed
//! book length cannot be observed.

use crate::error::Result;
use crate::ids::FindingId;
use crate::model::{
    Alias, Chunk, Confidence, Entity, EvidenceRef, Fact, FactObject, Finding, Marker, PlanNode,
    Severity, Span, Thread, ThreadStatus,
};
use crate::position::Position;
use crate::scope::Scope;
use crate::store::Store;
use std::cmp::Reverse;
use std::collections::{BTreeMap, BTreeSet};
use std::hash::{DefaultHasher, Hash, Hasher};

pub const RULE_EARLY_REVEAL: &str = "early_reveal";
pub const RULE_CONTRADICTION: &str = "contradiction_structured";
pub const RULE_MISSED_BEAT: &str = "missed_beat";
pub const RULE_DROPPED_THREAD: &str = "dropped_thread";
pub const RULE_OVERDUE_PAYOFF: &str = "overdue_payoff";

/// Predicates treated as single-valued ("functional") by default: two
/// asserted, non-disputed facts about the same subject and one of these
/// predicates with conflicting objects and overlapping truth windows are a
/// reportable structured contradiction. Deliberately narrow — multi-valued
/// relations such as owns/member_of/likes/event/relationship_to are excluded
/// because several values legitimately coexist; a run compares exactly the
/// predicates listed in [`CheckOpts::functional_predicates`] (empty list
/// means this default).
pub const DEFAULT_FUNCTIONAL_PREDICATES: &[&str] =
    &["status", "age", "birth_date", "death_date", "alive"];

/// Options for [`check_with`]: an optional position window, rule ids to
/// skip, and the functional-predicate allowlist. Default = whole visible
/// store, all rules, built-in functional predicates.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CheckOpts {
    /// Only scan prose in [from, until] and use `until` as the reading
    /// frontier for thread and beat rules.
    pub range: Option<(Position, Position)>,
    /// Rule ids (e.g. [`RULE_EARLY_REVEAL`]) to leave out of this run.
    pub skip: Vec<String>,
    /// Predicates this run treats as single-valued for
    /// [`RULE_CONTRADICTION`]. Empty = [`DEFAULT_FUNCTIONAL_PREDICATES`];
    /// a non-empty list replaces the default entirely.
    pub functional_predicates: Vec<String>,
}

impl Default for CheckOpts {
    fn default() -> Self {
        Self {
            range: None,
            skip: Vec::new(),
            functional_predicates: DEFAULT_FUNCTIONAL_PREDICATES
                .iter()
                .map(|s| (*s).to_string())
                .collect(),
        }
    }
}

/// Full check at `scope` over the whole visible store.
pub fn check(store: &Store, scope: &Scope) -> Result<Vec<Finding>> {
    check_with(store, scope, &CheckOpts::default())
}

/// Full check restricted to a reading-order window; `until` is the frontier
/// thread and beat rules are measured against.
pub fn check_range(
    store: &Store,
    scope: &Scope,
    from: &Position,
    until: &Position,
) -> Result<Vec<Finding>> {
    check_with(
        store,
        scope,
        &CheckOpts {
            range: Some((*from, *until)),
            ..CheckOpts::default()
        },
    )
}

/// Check with explicit toggles (issue #36: "toggles/range option").
pub fn check_with(store: &Store, scope: &Scope, opts: &CheckOpts) -> Result<Vec<Finding>> {
    let skipped = |rule: &str| opts.skip.iter().any(|s| s == rule);

    // Shared inputs — every read goes through the scoped repo APIs (Author
    // additionally sees the full alias table, which Author may see anyway).
    let all_chunks = store.chunks(scope, None)?;
    // Book lengths observed in visible prose; used to ground cross-book
    // thread distances. Derived from the whole visible store, not the scan
    // window, so the reading distance never depends on the chosen range.
    let maxima = chapter_maxima(&all_chunks);
    let chunks: Vec<Chunk> = match &opts.range {
        Some((from, until)) => all_chunks
            .into_iter()
            .filter(|c| c.position >= *from && c.position <= *until)
            .collect(),
        None => all_chunks,
    };
    let aliases: Vec<Alias> = if scope.is_author() {
        store.all_aliases_raw()?
    } else {
        store.aliases(scope, None)?
    };
    let entities: Vec<Entity> = store.entities(scope, None)?;
    let facts: Vec<Fact> = store.facts(scope, None, None)?;
    let markers: Vec<Marker> = store.markers(scope, None)?;
    let threads: Vec<Thread> = store.threads(scope, true)?;
    let nodes: Vec<PlanNode> = store.nodes(scope, None)?;

    // Reading frontier: range end, else the scope bound, else the latest
    // visible prose.
    let frontier: Option<Position> = match &opts.range {
        Some((_, until)) => Some(*until),
        None => scope
            .upto()
            .cloned()
            .or_else(|| chunks.last().map(|c| c.position)),
    };

    let mut out: Vec<Finding> = Vec::new();
    if !skipped(RULE_EARLY_REVEAL) {
        out.extend(early_reveal(&chunks, &aliases, &entities));
    }
    if !skipped(RULE_CONTRADICTION) {
        out.extend(contradictions(&facts, &opts.functional_predicates));
    }
    if !skipped(RULE_DROPPED_THREAD) || !skipped(RULE_OVERDUE_PAYOFF) {
        out.extend(thread_rules(
            &markers,
            &threads,
            &nodes,
            frontier.as_ref(),
            &maxima,
        ));
    }
    if !skipped(RULE_MISSED_BEAT) {
        out.extend(missed_beats(
            &chunks,
            &facts,
            &markers,
            &nodes,
            frontier.as_ref(),
            scope,
        ));
    }
    out.sort_by(|a, b| {
        let ka = (
            a.position
                .as_ref()
                .map(|p| p.sort_key())
                .unwrap_or_default(),
            a.rule.as_str(),
            a.id.as_str(),
        );
        let kb = (
            b.position
                .as_ref()
                .map(|p| p.sort_key())
                .unwrap_or_default(),
            b.rule.as_str(),
            b.id.as_str(),
        );
        ka.cmp(&kb)
    });
    // Distinct entities/aliases may yield identical evidence for a reused name.
    // The public checker contract returns each deterministic finding once.
    let mut seen = std::collections::HashSet::new();
    out.retain(|finding| seen.insert(finding.id.clone()));
    Ok(out)
}

// ---------- stable finding ids ----------

fn stable_id(
    rule: &str,
    position: Option<&Position>,
    evidence: &[EvidenceRef],
    message: &str,
) -> FindingId {
    let mut h = DefaultHasher::new();
    rule.hash(&mut h);
    position.map(|p| p.sort_key()).hash(&mut h);
    for e in evidence {
        hash_evidence(&mut h, e);
    }
    message.hash(&mut h);
    let pos_key = position.map(|p| p.sort_key()).unwrap_or_default();
    FindingId(format!("{rule}:{pos_key}:{:016x}", h.finish()))
}

fn hash_evidence(h: &mut DefaultHasher, e: &EvidenceRef) {
    match e {
        EvidenceRef::Fact(x) => {
            "fact".hash(h);
            x.as_str().hash(h);
        }
        EvidenceRef::Chunk(x) => {
            "chunk".hash(h);
            x.as_str().hash(h);
        }
        EvidenceRef::Node(x) => {
            "node".hash(h);
            x.as_str().hash(h);
        }
        EvidenceRef::Thread(x) => {
            "thread".hash(h);
            x.as_str().hash(h);
        }
    }
}

fn finding(
    rule: &str,
    severity: Severity,
    span: Option<Span>,
    position: Option<Position>,
    message: String,
    evidence: Vec<EvidenceRef>,
) -> Finding {
    let id = stable_id(rule, position.as_ref(), &evidence, &message);
    Finding {
        id,
        rule: rule.to_string(),
        severity,
        span,
        position,
        message,
        evidence,
        fix: None,
        context_sent: None,
    }
}

// ---------- word-bounded matching (reveal-gate semantics) ----------

/// First word-bounded occurrence of `needle` in `haystack`: the hit must be
/// bordered by non-alphanumeric characters or the string edges. Advances by
/// whole characters so multi-byte text can never split a code point.
fn match_span(haystack: &str, needle: &str) -> Option<(usize, usize)> {
    if needle.is_empty() {
        return None;
    }
    let mut start = 0;
    while let Some(off) = haystack[start..].find(needle) {
        let idx = start + off;
        let after_idx = idx + needle.len();
        let before_ok = haystack[..idx]
            .chars()
            .next_back()
            .map(|c| !c.is_alphanumeric())
            .unwrap_or(true);
        let after_ok = haystack[after_idx..]
            .chars()
            .next()
            .map(|c| !c.is_alphanumeric())
            .unwrap_or(true);
        if before_ok && after_ok {
            return Some((idx, after_idx));
        }
        start = idx + haystack[idx..].chars().next().map_or(1, char::len_utf8);
    }
    None
}

/// Every word-bounded place `needle` appears in `text`, as UTF-8 byte
/// ranges: how the checker finds a name in prose.
pub fn name_spans(text: &str, needle: &str) -> Vec<(usize, usize)> {
    let mut found = Vec::new();
    let mut from = 0;
    while from < text.len() {
        let Some((s, e)) = match_span(&text[from..], needle) else {
            break;
        };
        found.push((from + s, from + e));
        from += e;
    }
    found
}

// ---------- early names in a draft (B-15) ----------

/// A name in prose that the reader has not learned at the prose's position.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EarlyName {
    /// UTF-8 byte range in the text that was searched.
    pub start: usize,
    pub end: usize,
    pub name: String,
    pub entity: crate::ids::EntityId,
    /// Where the reader learns this name; `None` for an author's name that
    /// no alias ever gives the reader.
    pub known_from: Option<Position>,
}

/// Every place in `text`, prose at `at`, where a name appears before the
/// reader learns it: the `early_reveal` rule, over every mention and over
/// text that may not be saved yet, except that a name the reader already
/// knows for another entity (a namesake) is not flagged, so the Desk can underline as
/// the author types. Nothing is stored and no model is asked.
pub fn early_names(
    text: &str,
    at: &Position,
    aliases: &[Alias],
    entities: &[Entity],
) -> Vec<EarlyName> {
    let all = |needle: &str| name_spans(text, needle);
    let mut out: Vec<EarlyName> = Vec::new();
    let mut named: BTreeSet<String> = BTreeSet::new();
    for a in aliases {
        if a.known_from <= *at {
            continue;
        }
        // A name the reader already knows for someone else is not early.
        if aliases
            .iter()
            .any(|b| b.name == a.name && b.known_from <= *at)
        {
            continue;
        }
        named.insert(a.name.clone());
        for (start, end) in all(&a.name) {
            out.push(EarlyName {
                start,
                end,
                name: a.name.clone(),
                entity: a.entity.clone(),
                known_from: Some(a.known_from),
            });
        }
    }
    for ent in entities {
        if named.contains(&ent.canonical)
            || aliases
                .iter()
                .any(|a| a.entity == ent.id && a.known_from <= *at)
            || aliases
                .iter()
                .any(|a| a.name == ent.canonical && a.known_from <= *at)
        {
            continue;
        }
        for (start, end) in all(&ent.canonical) {
            out.push(EarlyName {
                start,
                end,
                name: ent.canonical.clone(),
                entity: ent.id.clone(),
                known_from: None,
            });
        }
    }
    // One mark per stretch: the earliest reveal wins where names overlap.
    out.sort_by_key(|n| (n.start, n.known_from.is_none(), n.known_from));
    out.dedup_by(|later, kept| later.start < kept.end);
    out
}

// ---------- early reveal (TDD §6.1 rule 1) ----------

/// A name the reader does not know *yet* mentioned in prose at P. Aliases
/// that have already been introduced are never early reveals — including
/// aliases whose window has ended: characters may recall old names, and a
/// previously known historical name is not unrevealed (the reveal gate can
/// flag register/ambiguity concerns separately). Alias rows beyond the
/// scope bound are not visible to non-Author scopes, so those mentions are
/// only detectable at Author scope — a documented tradeoff: reader-scoped
/// checks flag only what visible data proves.
fn early_reveal(chunks: &[Chunk], aliases: &[Alias], entities: &[Entity]) -> Vec<Finding> {
    let mut out = Vec::new();
    for chunk in chunks {
        let p = &chunk.position;
        let mut reported: BTreeSet<String> = BTreeSet::new();
        for a in aliases {
            if a.known_from <= *p {
                // Already revealed: currently known, or expired and fairly
                // recallable. Never an early reveal.
                continue;
            }
            let Some((s, e)) = match_span(&chunk.text, &a.name) else {
                continue;
            };
            reported.insert(a.name.clone());
            out.push(finding(
                RULE_EARLY_REVEAL,
                Severity::Error,
                Some(Span {
                    chunk: chunk.id.clone(),
                    byte_start: s,
                    byte_end: e,
                }),
                Some(*p),
                format!(
                    "'{}' appears in prose at {} before the reader learns that name at {}",
                    a.name, p, a.known_from
                ),
                vec![EvidenceRef::Chunk(chunk.id.clone())],
            ));
        }
        // Canonical names are author-facing and may themselves be spoilers;
        // flag a mention only when the entity has never been introduced to
        // the reader at P (no alias known at or before P). Once introduced
        // — even by an alias whose window has since ended — the reader has
        // met the character, so the canonical name is treated as known.
        // Heuristic limit, recorded: the checker cannot prove the canonical
        // string itself was ever shown to readers.
        for ent in entities {
            if reported.contains(&ent.canonical) {
                continue;
            }
            if aliases
                .iter()
                .any(|a| a.entity == ent.id && a.known_from <= *p)
            {
                continue;
            }
            let Some((s, e)) = match_span(&chunk.text, &ent.canonical) else {
                continue;
            };
            out.push(finding(
                RULE_EARLY_REVEAL,
                Severity::Error,
                Some(Span {
                    chunk: chunk.id.clone(),
                    byte_start: s,
                    byte_end: e,
                }),
                Some(*p),
                format!(
                    "'{}' appears in prose at {} but no alias known to the reader at that position covers that name",
                    ent.canonical, p
                ),
                vec![EvidenceRef::Chunk(chunk.id.clone())],
            ));
        }
    }
    out
}

// ---------- structured contradiction (TDD §6.1 rule 2, comparison half) ----

fn windows_overlap(
    f1: &Position,
    u1: &Option<Position>,
    f2: &Position,
    u2: &Option<Position>,
) -> bool {
    let before = |p: &Position, u: &Option<Position>| u.as_ref().is_none_or(|e| p < e);
    before(f1, u2) && before(f2, u1)
}

/// Only compare like with like; an entity object next to a literal object is
/// not provably conflicting without a model.
fn objects_conflict(a: &FactObject, b: &FactObject) -> bool {
    match (a, b) {
        (FactObject::Entity(x), FactObject::Entity(y)) => x != y,
        (FactObject::Literal(x), FactObject::Literal(y)) => {
            x.trim().to_lowercase() != y.trim().to_lowercase()
        }
        _ => false,
    }
}

fn object_str(o: &FactObject) -> String {
    match o {
        FactObject::Entity(e) => format!("entity {e}"),
        FactObject::Literal(l) => format!("\"{l}\""),
    }
}

/// Two asserted, non-disputed facts with the same subject+functional-
/// predicate, conflicting objects, and overlapping half-open truth windows.
/// Only predicates in the explicit allowlist are compared: different values
/// of a multi-valued relation (owns, member_of, likes, event,
/// relationship_to, …) legitimately coexist and are never reported.
fn contradictions(facts: &[Fact], functional: &[String]) -> Vec<Finding> {
    let allow: BTreeSet<&str> = functional.iter().map(|s| s.as_str()).collect();
    let mut groups: BTreeMap<(&str, &str), Vec<&Fact>> = BTreeMap::new();
    for f in facts {
        if f.confidence == Confidence::Disputed {
            continue;
        }
        if !allow.contains(f.predicate.as_str()) {
            continue;
        }
        groups
            .entry((f.subject.as_str(), f.predicate.as_str()))
            .or_default()
            .push(f);
    }
    let mut out = Vec::new();
    for ((subject, predicate), mut group) in groups {
        if group.len() < 2 {
            continue;
        }
        group.sort_by_key(|f| (f.true_from.sort_key(), f.id.as_str().to_string()));
        for i in 0..group.len() {
            for j in i + 1..group.len() {
                let (a, b) = (group[i], group[j]);
                if !windows_overlap(&a.true_from, &a.true_until, &b.true_from, &b.true_until) {
                    continue;
                }
                if !objects_conflict(&a.object, &b.object) {
                    continue;
                }
                let message = format!(
                    "facts {} and {} conflict: {} '{}' is {} and {} with overlapping truth windows ({}.., {}..)",
                    a.id,
                    b.id,
                    subject,
                    predicate,
                    object_str(&a.object),
                    object_str(&b.object),
                    a.true_from,
                    b.true_from,
                );
                out.push(finding(
                    RULE_CONTRADICTION,
                    Severity::Error,
                    None,
                    Some(b.true_from),
                    message,
                    vec![
                        EvidenceRef::Fact(a.id.clone()),
                        EvidenceRef::Fact(b.id.clone()),
                    ],
                ));
            }
        }
    }
    out
}

// ---------- thread rules (TDD §6.1 dropped thread / overdue payoff) --------

/// Highest chapter number observed per book in visible prose.
fn chapter_maxima(chunks: &[Chunk]) -> BTreeMap<u16, u32> {
    let mut m: BTreeMap<u16, u32> = BTreeMap::new();
    for c in chunks {
        m.entry(c.position.book)
            .and_modify(|v| {
                if c.position.chapter > *v {
                    *v = c.position.chapter;
                }
            })
            .or_insert(c.position.chapter);
    }
    m
}

/// Reading distance in chapters, or `Uninferable` when it cannot be
/// established from the store. Same-book distances are plain numeric
/// chapter gaps. Cross-book distances (forward in reading order) are
/// grounded: chapters remaining in `from.book` after the touch (using its
/// observed chapter maximum as the book's length), plus full lengths of
/// intermediate books, plus chapters read into `to.book`. If a needed book
/// length is not observable, the distance is unknowable and callers must
/// skip the rule rather than invent a number.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ChapterDist {
    Exact(u64),
    Uninferable,
}

fn chapter_distance(from: &Position, to: &Position, maxima: &BTreeMap<u16, u32>) -> ChapterDist {
    if to < from {
        return ChapterDist::Exact(0);
    }
    if from.book == to.book {
        return ChapterDist::Exact((to.chapter - from.chapter) as u64);
    }
    let Some(&last) = maxima.get(&from.book) else {
        return ChapterDist::Uninferable;
    };
    if last < from.chapter {
        return ChapterDist::Uninferable;
    }
    let mut dist = (last - from.chapter) as u64;
    for b in from.book + 1..to.book {
        match maxima.get(&b) {
            Some(&m) => dist += m as u64,
            None => return ChapterDist::Uninferable,
        }
    }
    dist += to.chapter as u64;
    ChapterDist::Exact(dist)
}

fn thread_rules(
    markers: &[Marker],
    threads: &[Thread],
    nodes: &[PlanNode],
    frontier: Option<&Position>,
    maxima: &BTreeMap<u16, u32>,
) -> Vec<Finding> {
    let mut out = Vec::new();
    let Some(frontier) = frontier else {
        return out;
    };
    // Structured touch evidence: the latest marker referencing the thread.
    let mut last_touch: BTreeMap<&str, Position> = BTreeMap::new();
    for m in markers {
        if let Some(t) = &m.thread {
            last_touch
                .entry(t.as_str())
                .and_modify(|p| {
                    if m.position > *p {
                        *p = m.position;
                    }
                })
                .or_insert(m.position);
        }
    }
    for t in threads {
        if t.status != ThreadStatus::Open {
            continue;
        }
        let Some(opened) = t.opened_at else {
            continue;
        };
        let base = last_touch.get(t.id.as_str()).copied().unwrap_or(opened);
        if let Some(max_gap) = t.max_gap {
            match chapter_distance(&base, frontier, maxima) {
                ChapterDist::Exact(quiet_for) if quiet_for > max_gap as u64 => {
                    let name = if t.title.is_empty() {
                        t.id.to_string()
                    } else {
                        format!("'{}'", t.title)
                    };
                    let message = format!(
                        "open thread {name} (opened at {opened}) has had no tracked marker for {quiet_for} chapters (max_gap {max_gap}); last touch at {base}, reading frontier at {frontier}"
                    );
                    out.push(finding(
                        RULE_DROPPED_THREAD,
                        Severity::Warning,
                        None,
                        Some(base),
                        message,
                        vec![EvidenceRef::Thread(t.id.clone())],
                    ));
                }
                // Quiet within the gap, or the cross-book distance cannot be
                // grounded in observed chapter maxima (documented limitation:
                // the rule skips rather than guessing a book's length).
                _ => {}
            }
        }
        if t.load_bearing {
            for n in nodes {
                if !n.threads.iter().any(|x| x == &t.id) {
                    continue;
                }
                let Some(end) = n.span.1 else {
                    continue;
                };
                if *frontier > end {
                    let name = if t.title.is_empty() {
                        t.id.to_string()
                    } else {
                        format!("'{}'", t.title)
                    };
                    let message = format!(
                        "load-bearing open thread {name} is unpaid past the planned end {end} of '{}' (frontier at {frontier})",
                        n.label
                    );
                    out.push(finding(
                        RULE_OVERDUE_PAYOFF,
                        Severity::Warning,
                        None,
                        Some(end),
                        message,
                        vec![
                            EvidenceRef::Thread(t.id.clone()),
                            EvidenceRef::Node(n.id.clone()),
                        ],
                    ));
                }
            }
        }
    }
    out
}

// ---------- missed beats (issue #36: establish / plant coverage) -----------

fn in_span(p: &Position, span: &(Position, Option<Position>)) -> bool {
    p >= &span.0 && span.1.as_ref().is_none_or(|u| p < u)
}

fn span_str(span: &(Position, Option<Position>)) -> String {
    match &span.1 {
        Some(u) => format!("{}..{}", span.0, u),
        None => format!("{}..", span.0),
    }
}

/// A planned fact counts as covered in a node span when a visible marker
/// references it there, or (establish semantics) the fact's reader clock
/// `revealed_at` falls inside the span.
fn missed_beats(
    chunks: &[Chunk],
    facts: &[Fact],
    markers: &[Marker],
    nodes: &[PlanNode],
    frontier: Option<&Position>,
    scope: &Scope,
) -> Vec<Finding> {
    let mut out = Vec::new();
    let Some(frontier) = frontier else {
        return out;
    };
    let fact_by_id: BTreeMap<&str, &Fact> = facts.iter().map(|f| (f.id.as_str(), f)).collect();
    let mut by_fact: BTreeMap<&str, Vec<&Marker>> = BTreeMap::new();
    for m in markers {
        if let Some(f) = &m.fact {
            by_fact.entry(f.as_str()).or_default().push(m);
        }
    }

    // (fact id, node) candidates; the innermost node per fact is reported.
    let mut candidates: Vec<(String, &PlanNode)> = Vec::new();
    for n in nodes {
        // Non-Author scopes: only judge spans that end inside the visible
        // window, so invisible markers beyond the frontier cannot produce
        // false misses. Author: open-ended spans are judged up to the
        // frontier (markers always sit on chunks at or before it).
        let end_visible = n
            .span
            .1
            .as_ref()
            .map_or(scope.is_author(), |e| e <= frontier);
        if !end_visible {
            continue;
        }
        // A node with no prose in its span is unwritten, not missed.
        let has_prose = chunks.iter().any(|c| in_span(&c.position, &n.span));
        if !has_prose {
            continue;
        }
        for fid in n.facts_to_establish.iter().chain(n.facts_to_plant.iter()) {
            let marked = by_fact
                .get(fid.as_str())
                .is_some_and(|ms| ms.iter().any(|m| in_span(&m.position, &n.span)));
            let revealed = fact_by_id
                .get(fid.as_str())
                .is_some_and(|f| in_span(&f.revealed_at, &n.span));
            if marked || revealed {
                continue;
            }
            candidates.push((fid.0.clone(), n));
        }
    }
    // Innermost = latest span start, then earliest span end, then id.
    let innermost = |n: &PlanNode| (n.span.0, Reverse(n.span.1), n.id.0.clone());
    let mut chosen: BTreeMap<String, &PlanNode> = BTreeMap::new();
    for (fid, n) in candidates {
        match chosen.get(&fid) {
            None => {
                chosen.insert(fid, n);
            }
            Some(cur) => {
                if innermost(n) > innermost(cur) {
                    chosen.insert(fid, n);
                }
            }
        }
    }
    for (fid, n) in chosen {
        let establishing = n.facts_to_establish.iter().any(|f| f.0 == fid);
        let visible_fact = fact_by_id.get(fid.as_str());
        let message = match visible_fact {
            Some(f) => format!(
                "plan '{}' ({}) lists fact {} ({}) to be {} in its span, but no marker references it there and it is not revealed in the span",
                n.label,
                span_str(&n.span),
                fid,
                f.predicate,
                if establishing { "established" } else { "planted" },
            ),
            None => format!(
                "plan '{}' ({}) lists fact {} to be {} in its span, but nothing in the visible span covers it",
                n.label,
                span_str(&n.span),
                fid,
                if establishing { "established" } else { "planted" },
            ),
        };
        let mut evidence = vec![EvidenceRef::Node(n.id.clone())];
        if let Some(f) = visible_fact {
            evidence.push(EvidenceRef::Fact(f.id.clone()));
        }
        out.push(finding(
            RULE_MISSED_BEAT,
            Severity::Warning,
            None,
            Some(n.span.0),
            message,
            evidence,
        ));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn p(b: u16, c: u32, s: u16) -> Position {
        Position::new(b, c, s)
    }

    #[test]
    fn match_span_is_word_bounded() {
        assert_eq!(match_span("Say Vane now.", "Vane"), Some((4, 8)));
        assert_eq!(match_span("Janet Vanderbilt", "Vane"), None);
        assert_eq!(match_span("vane", "Vane"), None);
        assert_eq!(match_span("", "Vane"), None);
        // Multi-byte safe: advancing past a non-bounded multi-byte hit must
        // not split a code point (and letters stay word-bound, even accented).
        assert_eq!(match_span("éé", "é"), None);
        assert_eq!(match_span("à b", "à"), Some((0, 2)));
    }

    #[test]
    fn window_overlap_is_half_open() {
        assert!(windows_overlap(&p(1, 1, 1), &None, &p(1, 2, 1), &None));
        assert!(!windows_overlap(
            &p(1, 1, 1),
            &Some(p(1, 3, 1)),
            &p(1, 3, 1),
            &None
        ));
        assert!(windows_overlap(
            &p(1, 1, 1),
            &Some(p(1, 3, 1)),
            &p(1, 2, 9),
            &None
        ));
        assert!(!windows_overlap(
            &p(1, 1, 1),
            &Some(p(1, 2, 1)),
            &p(1, 2, 1),
            &None
        ));
    }

    #[test]
    fn chapter_distance_is_grounded_and_same_book_numeric() {
        let maxima = BTreeMap::from([(1u16, 40u32), (2u16, 10u32)]);
        // Same book: plain numeric chapter gap, no inference needed.
        assert_eq!(
            chapter_distance(&p(1, 1, 1), &p(1, 6, 1), &maxima),
            ChapterDist::Exact(5)
        );
        assert_eq!(
            chapter_distance(&p(1, 6, 1), &p(1, 1, 1), &maxima),
            ChapterDist::Exact(0)
        );
        // Cross-book: remaining chapters in the first book (grounded on its
        // observed maximum), then full intermediate books, then the frontier
        // chapter. A book boundary is one chapter of reading, not 2^32.
        assert_eq!(
            chapter_distance(&p(1, 40, 1), &p(2, 1, 1), &maxima),
            ChapterDist::Exact(1)
        );
        assert_eq!(
            chapter_distance(&p(1, 38, 1), &p(2, 2, 1), &maxima),
            ChapterDist::Exact(4)
        );
        assert_eq!(
            chapter_distance(&p(1, 39, 1), &p(3, 2, 1), &maxima),
            ChapterDist::Exact(13)
        );
        // Unobservable book length: the distance is unknowable.
        assert_eq!(
            chapter_distance(&p(1, 41, 1), &p(2, 1, 1), &maxima),
            ChapterDist::Uninferable
        );
        assert_eq!(
            chapter_distance(&p(1, 40, 1), &p(3, 1, 1), &BTreeMap::from([(1u16, 40u32)])),
            ChapterDist::Uninferable
        );
    }

    #[test]
    fn stable_id_is_deterministic_and_discriminating() {
        let e = vec![EvidenceRef::Thread(crate::ids::ThreadId::from_string("t1"))];
        let a = stable_id(RULE_DROPPED_THREAD, Some(&p(1, 2, 3)), &e, "m");
        let b = stable_id(RULE_DROPPED_THREAD, Some(&p(1, 2, 3)), &e, "m");
        let c = stable_id(RULE_DROPPED_THREAD, Some(&p(1, 2, 4)), &e, "m");
        let d = stable_id(RULE_OVERDUE_PAYOFF, Some(&p(1, 2, 3)), &e, "m");
        assert_eq!(a, b);
        assert_ne!(a, c);
        assert_ne!(a, d);
        assert!(a.as_str().starts_with("dropped_thread:0001.00000002.0003:"));
    }

    #[test]
    fn in_span_handles_para_positions() {
        let span = (p(1, 1, 1), Some(p(1, 3, 1)));
        assert!(in_span(&Position::para_pos(1, 1, 1, 7), &span));
        assert!(in_span(&p(1, 1, 1), &span));
        assert!(!in_span(&p(1, 3, 1), &span));
    }
}
