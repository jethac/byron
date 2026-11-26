/// SQLite schema (TDD §8). One database per series, WAL mode.
/// Positions are stored as zero-padded sort keys (`*_sort` TEXT columns) so
/// scope predicates are plain `<=` comparisons, plus display columns.
pub const SCHEMA_VERSION: i64 = 2;

pub const SCHEMA_SQL: &str = r#"
PRAGMA journal_mode = WAL;

CREATE TABLE IF NOT EXISTS meta (
    key TEXT PRIMARY KEY,
    value TEXT NOT NULL
);

CREATE TABLE IF NOT EXISTS series (
    id TEXT PRIMARY KEY,
    title TEXT NOT NULL,
    created_at TEXT NOT NULL DEFAULT (datetime('now'))
);

CREATE TABLE IF NOT EXISTS entities (
    id TEXT PRIMARY KEY,
    kind TEXT NOT NULL,
    canonical TEXT NOT NULL,
    notes TEXT NOT NULL DEFAULT ''
);

CREATE TABLE IF NOT EXISTS aliases (
    id TEXT PRIMARY KEY,
    entity TEXT NOT NULL REFERENCES entities(id),
    name TEXT NOT NULL,
    known_from TEXT NOT NULL,
    known_from_sort TEXT NOT NULL,
    known_until TEXT,
    known_until_sort TEXT,
    register TEXT
);
CREATE INDEX IF NOT EXISTS idx_aliases_entity_from ON aliases(entity, known_from_sort);

CREATE TABLE IF NOT EXISTS facts (
    id TEXT PRIMARY KEY,
    subject TEXT NOT NULL REFERENCES entities(id),
    predicate TEXT NOT NULL,
    object_kind TEXT NOT NULL CHECK (object_kind IN ('entity','literal')),
    object_entity TEXT REFERENCES entities(id),
    object_literal TEXT,
    true_from TEXT NOT NULL,
    true_from_sort TEXT NOT NULL,
    true_until TEXT,
    true_until_sort TEXT,
    revealed_at TEXT NOT NULL,
    revealed_sort TEXT NOT NULL,
    known_by TEXT NOT NULL DEFAULT '[]',
    provenance_kind TEXT NOT NULL,
    provenance_detail TEXT,
    confidence TEXT NOT NULL CHECK (confidence IN ('asserted','proposed','disputed')),
    note TEXT NOT NULL DEFAULT '',
    when_label TEXT
);
CREATE INDEX IF NOT EXISTS idx_facts_subject_reveal ON facts(subject, revealed_sort);
CREATE INDEX IF NOT EXISTS idx_facts_subject_true ON facts(subject, true_from_sort);
CREATE INDEX IF NOT EXISTS idx_facts_reveal ON facts(revealed_sort);

CREATE TABLE IF NOT EXISTS threads (
    id TEXT PRIMARY KEY,
    title TEXT NOT NULL,
    status TEXT NOT NULL CHECK (status IN ('bunny','open','paid','dropped')),
    opened_at TEXT,
    opened_at_sort TEXT,
    paid_at TEXT,
    paid_at_sort TEXT,
    max_gap INTEGER,
    load_bearing INTEGER NOT NULL DEFAULT 0,
    entities TEXT NOT NULL DEFAULT '[]',
    notes TEXT NOT NULL DEFAULT ''
);
CREATE INDEX IF NOT EXISTS idx_threads_opened ON threads(opened_at_sort);

CREATE TABLE IF NOT EXISTS chunks (
    id TEXT PRIMARY KEY,
    scene TEXT NOT NULL REFERENCES scenes(id),
    position TEXT NOT NULL,
    pos_sort TEXT NOT NULL,
    text TEXT NOT NULL,
    entities TEXT NOT NULL DEFAULT '[]',
    embedding BLOB
);
CREATE INDEX IF NOT EXISTS idx_chunks_pos ON chunks(pos_sort);
CREATE INDEX IF NOT EXISTS idx_chunks_scene ON chunks(scene);

CREATE VIRTUAL TABLE IF NOT EXISTS chunk_fts USING fts5(
    chunk_id UNINDEXED, text
);

CREATE TABLE IF NOT EXISTS scenes (
    id TEXT PRIMARY KEY,
    position TEXT NOT NULL,
    pos_sort TEXT NOT NULL,
    title TEXT NOT NULL DEFAULT '',
    text TEXT NOT NULL DEFAULT '',
    status TEXT NOT NULL DEFAULT 'planned' CHECK (status IN ('planned','drafting','written'))
);
CREATE INDEX IF NOT EXISTS idx_scenes_pos ON scenes(pos_sort);

-- Issue #4 decision: ordering table keyed by scene ULID. Reordering chapters
-- rewrites positions in one transaction; this table is the ordering source.
CREATE TABLE IF NOT EXISTS scene_order (
    scene TEXT PRIMARY KEY REFERENCES scenes(id),
    ord REAL NOT NULL
);

CREATE TABLE IF NOT EXISTS markers (
    id TEXT PRIMARY KEY,
    chunk TEXT NOT NULL REFERENCES chunks(id),
    byte_start INTEGER NOT NULL,
    byte_end INTEGER NOT NULL,
    position TEXT NOT NULL,
    pos_sort TEXT NOT NULL,
    kind TEXT NOT NULL,
    thread TEXT REFERENCES threads(id),
    fact TEXT REFERENCES facts(id),
    note TEXT NOT NULL DEFAULT '',
    note_visibility TEXT NOT NULL DEFAULT 'author'
);
CREATE INDEX IF NOT EXISTS idx_markers_pos ON markers(pos_sort);

CREATE TABLE IF NOT EXISTS plan_nodes (
    id TEXT PRIMARY KEY,
    parent TEXT REFERENCES plan_nodes(id),
    ord INTEGER NOT NULL DEFAULT 0,
    label TEXT NOT NULL DEFAULT '',
    span_from TEXT NOT NULL,
    span_from_sort TEXT NOT NULL,
    span_until TEXT,
    span_until_sort TEXT,
    summary TEXT NOT NULL DEFAULT '',
    synopsis TEXT,
    synopsis_provenance TEXT,
    status TEXT NOT NULL DEFAULT 'planned' CHECK (status IN ('planned','drafted','written','cut')),
    threads TEXT NOT NULL DEFAULT '[]',
    facts_to_establish TEXT NOT NULL DEFAULT '[]',
    facts_to_plant TEXT NOT NULL DEFAULT '[]'
);
CREATE INDEX IF NOT EXISTS idx_plan_span ON plan_nodes(span_from_sort, span_until_sort);
CREATE INDEX IF NOT EXISTS idx_plan_parent ON plan_nodes(parent, ord);

CREATE TABLE IF NOT EXISTS voice_phases (
    id TEXT PRIMARY KEY,
    entity TEXT NOT NULL REFERENCES entities(id),
    label TEXT NOT NULL DEFAULT '',
    from_pos TEXT NOT NULL,
    from_sort TEXT NOT NULL,
    until_pos TEXT,
    until_sort TEXT,
    card_json TEXT NOT NULL,
    examples_from_prose INTEGER NOT NULL DEFAULT 0
);
CREATE INDEX IF NOT EXISTS idx_phases_entity ON voice_phases(entity, from_sort);

-- Genericisation lexicon: per-project table (TDD §3.2), e.g.
-- character -> "a stranger". Used when no alias is known at N.
CREATE TABLE IF NOT EXISTS generic_names (
    entity TEXT PRIMARY KEY REFERENCES entities(id),
    term TEXT NOT NULL
);

CREATE VIRTUAL TABLE IF NOT EXISTS fact_fts USING fts5(
    fact_id UNINDEXED, predicate, object_text, note
);

CREATE TABLE IF NOT EXISTS checkpoints (
    id TEXT PRIMARY KEY,
    git_commit TEXT,
    ts TEXT NOT NULL DEFAULT (datetime('now')),
    message TEXT NOT NULL DEFAULT ''
);

CREATE TABLE IF NOT EXISTS findings (
    id TEXT PRIMARY KEY,
    rule TEXT NOT NULL,
    severity TEXT NOT NULL,
    span_json TEXT,
    position TEXT,
    pos_sort TEXT,
    message TEXT NOT NULL,
    evidence TEXT NOT NULL DEFAULT '[]',
    fix TEXT,
    context_sent TEXT,
    created TEXT NOT NULL DEFAULT (datetime('now'))
);

CREATE TABLE IF NOT EXISTS kits (
    id TEXT PRIMARY KEY,
    scope_json TEXT NOT NULL,
    checkpoint TEXT,
    path TEXT,
    exported_at TEXT NOT NULL DEFAULT (datetime('now'))
);

CREATE TABLE IF NOT EXISTS proposals (
    id TEXT PRIMARY KEY,
    kind TEXT NOT NULL,
    payload TEXT NOT NULL,
    status TEXT NOT NULL DEFAULT 'pending' CHECK (status IN ('pending','accepted','edited','rejected','stale')),
    rank_score REAL NOT NULL DEFAULT 0,
    created TEXT NOT NULL DEFAULT (datetime('now'))
);

CREATE TABLE IF NOT EXISTS notebook (
    id TEXT PRIMARY KEY,
    body TEXT NOT NULL,
    created TEXT NOT NULL DEFAULT (datetime('now'))
);
"#;

/// v2: background embed queue (issue #62). Chunks whose text was written or
/// changed without an embedding land here; the byron-embed worker drains it
/// on its own connection without blocking the editor.
const MIGRATION_2: &str = r#"
CREATE TABLE IF NOT EXISTS embed_queue (
    chunk TEXT PRIMARY KEY REFERENCES chunks(id) ON DELETE CASCADE,
    enqueued_at TEXT NOT NULL DEFAULT (datetime('now')),
    attempts INTEGER NOT NULL DEFAULT 0,
    last_error TEXT
);
INSERT OR IGNORE INTO embed_queue (chunk)
SELECT id FROM chunks WHERE embedding IS NULL;
"#;

/// Idempotent migrations. `apply` runs whatever is needed to bring `meta`
/// schema_version to SCHEMA_VERSION.
pub const MIGRATIONS: &[(i64, &str)] = &[(1, SCHEMA_SQL), (2, MIGRATION_2)];
