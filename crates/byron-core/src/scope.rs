use crate::model::{EntityKind, NoteVisibility};
use crate::position::Position;
use serde::{Deserialize, Serialize};

/// The four scopes (TDD §4.1). Each compiles to a SQL `WHERE` fragment that
/// is applied to every table BEFORE any search runs — scope is a hard
/// filter, never a ranking.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Scope {
    /// Identity predicate: sees everything including notebook and future plan.
    Author,
    /// Facts revealed <= N, aliases known <= N, prose <= N.
    Reader { upto: Position },
    /// Reader(N) plus load-bearing markers <= N, glossary, style sheet.
    /// Never the notebook.
    Translator { upto: Position, redact: Redaction },
    /// Reader(N) plus the plant-only lane: explicitly chosen future facts
    /// tagged `PlantOnly` — the only way future canon reaches a reader scope.
    Drafter { upto: Position, plant: Vec<String> },
}

/// Redaction controls for kit export (issue #49): marker notes, thread
/// names, entity types.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Redaction {
    /// Marker notes with visibility below this level are not exported.
    /// Decision #59: default is `Translator` (author-only notes stay home);
    /// a marker must be promoted to `Reader` to leave in Reader-visible form.
    pub marker_note_min: NoteVisibility,
    /// Replace thread titles with bare ids in the export.
    pub hide_thread_titles: bool,
    /// Entity kinds omitted entirely from the export.
    pub omit_entity_kinds: Vec<EntityKind>,
}

impl Default for Redaction {
    /// Decision (TDD §11 q5, issue #59): marker notes default to
    /// Author-only — a note leaves only when explicitly promoted.
    fn default() -> Self {
        Self {
            marker_note_min: NoteVisibility::Translator,
            hide_thread_titles: false,
            omit_entity_kinds: Vec::new(),
        }
    }
}

/// Tables that carry scope predicates (TDD §4.1).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ScopedTable {
    Facts,
    Aliases,
    Threads,
    Markers,
    VoicePhases,
    Chunks,
    PlanNodes,
    Entities,
}

/// A compiled predicate: a SQL fragment plus bound text params (positions are
/// stored/compared as zero-padded sort keys, ids as ULID strings).
#[derive(Debug, Clone)]
pub struct ScopeSql {
    pub clause: String,
    pub params: Vec<String>,
}

impl ScopeSql {
    fn identity() -> Self {
        Self {
            clause: "1=1".to_string(),
            params: Vec::new(),
        }
    }
}

impl Scope {
    pub fn is_author(&self) -> bool {
        matches!(self, Scope::Author)
    }

    /// The `upto` position for reader-scoped variants.
    pub fn upto(&self) -> Option<&Position> {
        match self {
            Scope::Author => None,
            Scope::Reader { upto } => Some(upto),
            Scope::Translator { upto, .. } => Some(upto),
            Scope::Drafter { upto, .. } => Some(upto),
        }
    }

    /// Plant ids for the Drafter lane.
    pub fn plant_ids(&self) -> &[String] {
        match self {
            Scope::Drafter { plant, .. } => plant,
            _ => &[],
        }
    }

    /// Compile the predicate for a table. Every repository query ANDs this in
    /// as the first clause — there is no unscoped read path.
    pub fn where_for(&self, table: ScopedTable) -> ScopeSql {
        let upto = match self.upto() {
            None => {
                // Author scope: identity, except the Entity-kind redaction
                // never applies (Author sees all kinds).
                return ScopeSql::identity();
            }
            Some(p) => p.sort_key(),
        };

        match table {
            ScopedTable::Facts => {
                // Non-Author scopes never see Proposed facts (TDD §6.2).
                match self {
                    Scope::Drafter { plant, .. } if !plant.is_empty() => {
                        let ph = plant
                            .iter()
                            .map(|_| "?".to_string())
                            .collect::<Vec<_>>()
                            .join(",");
                        let mut params = vec![upto];
                        params.extend(plant.iter().cloned());
                        ScopeSql {
                            clause: format!(
                                "((revealed_sort <= ? AND confidence != 'proposed') OR id IN ({ph}))"
                            ),
                            params,
                        }
                    }
                    _ => ScopeSql {
                        clause: "(revealed_sort <= ? AND confidence != 'proposed')".to_string(),
                        params: vec![upto],
                    },
                }
            }
            ScopedTable::Aliases => ScopeSql {
                clause:
                    "(known_from_sort <= ? AND (known_until_sort IS NULL OR known_until_sort > ?))"
                        .to_string(),
                params: vec![upto.clone(), upto],
            },
            ScopedTable::Threads => ScopeSql {
                // Bunnies have no position and can never satisfy this clause.
                clause: "(status != 'bunny' AND opened_at_sort <= ?)".to_string(),
                params: vec![upto],
            },
            ScopedTable::Markers => ScopeSql {
                clause: "pos_sort <= ?".to_string(),
                params: vec![upto],
            },
            ScopedTable::VoicePhases => ScopeSql {
                clause: "from_sort <= ?".to_string(),
                params: vec![upto],
            },
            ScopedTable::Chunks => ScopeSql {
                clause: "pos_sort <= ?".to_string(),
                params: vec![upto],
            },
            ScopedTable::PlanNodes => ScopeSql {
                clause: "span_from_sort <= ?".to_string(),
                params: vec![upto],
            },
            ScopedTable::Entities => match self {
                Scope::Translator { redact, .. } if !redact.omit_entity_kinds.is_empty() => {
                    let ph = redact
                        .omit_entity_kinds
                        .iter()
                        .map(|_| "?".to_string())
                        .collect::<Vec<_>>()
                        .join(",");
                    ScopeSql {
                        clause: format!("kind NOT IN ({ph})"),
                        params: redact
                            .omit_entity_kinds
                            .iter()
                            .map(|k| kind_str(*k).to_string())
                            .collect(),
                    }
                }
                _ => ScopeSql::identity(),
            },
        }
    }

    /// Whether a Drafter-scope result row is a PlantOnly item. Given the SQL
    /// above, a fact is plant-only iff its id is in `plant` and it would not
    /// have been returned at plain Reader scope.
    pub fn is_plant_only(&self, fact_id: &str) -> bool {
        self.plant_ids().iter().any(|p| p == fact_id)
    }
}

pub fn kind_str(k: EntityKind) -> &'static str {
    match k {
        EntityKind::Character => "character",
        EntityKind::Place => "place",
        EntityKind::Object => "object",
        EntityKind::Faction => "faction",
        EntityKind::Concept => "concept",
        EntityKind::Rule => "rule",
    }
}

pub fn kind_from_str(s: &str) -> Option<EntityKind> {
    match s {
        "character" => Some(EntityKind::Character),
        "place" => Some(EntityKind::Place),
        "object" => Some(EntityKind::Object),
        "faction" => Some(EntityKind::Faction),
        "concept" => Some(EntityKind::Concept),
        "rule" => Some(EntityKind::Rule),
        _ => None,
    }
}

pub fn visibility_str(v: NoteVisibility) -> &'static str {
    match v {
        NoteVisibility::Reader => "reader",
        NoteVisibility::Translator => "translator",
        NoteVisibility::Author => "author",
    }
}

pub fn visibility_from_str(s: &str) -> Option<NoteVisibility> {
    match s {
        "reader" => Some(NoteVisibility::Reader),
        "translator" => Some(NoteVisibility::Translator),
        "author" => Some(NoteVisibility::Author),
        _ => None,
    }
}

impl Scope {
    /// The read level this scope implies for marker-note visibility.
    pub fn note_level(&self) -> NoteVisibility {
        match self {
            Scope::Author => NoteVisibility::Author,
            Scope::Translator { .. } => NoteVisibility::Translator,
            Scope::Reader { .. } | Scope::Drafter { .. } => NoteVisibility::Reader,
        }
    }

    /// Minimum visibility a marker note must have to be included at all
    /// (translator kits can raise this floor — decision #59 makes notes
    /// Author-only by default until promoted).
    pub fn marker_note_min(&self) -> NoteVisibility {
        match self {
            Scope::Translator { redact, .. } => redact.marker_note_min,
            _ => NoteVisibility::Reader,
        }
    }
}
