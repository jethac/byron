use crate::ids::*;
use crate::position::{Position, StoryTime};
use serde::{Deserialize, Serialize};

// ---------- Entities & aliases (TDD §3.2) ----------

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EntityKind {
    Character,
    Place,
    Object,
    Faction,
    Concept,
    Rule,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Entity {
    pub id: EntityId,
    pub kind: EntityKind,
    /// Author-facing name; may itself be a spoiler — never used at reader scope.
    pub canonical: String,
    /// Author scope only. Never selected under any non-Author predicate.
    pub notes: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Alias {
    pub id: AliasId,
    pub entity: EntityId,
    pub name: String,
    /// Reader learns this name here.
    pub known_from: Position,
    pub known_until: Option<Position>,
    /// "formal", "pet name", "title" — free-form.
    pub register: Option<String>,
}

// ---------- Facts (TDD §3.3) ----------

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FactObject {
    Entity(EntityId),
    Literal(String),
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Provenance {
    Author,
    Extracted {
        model: String,
        chunk: Option<ChunkId>,
    },
    Imported {
        source: String,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Confidence {
    Asserted,
    Proposed,
    Disputed,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Fact {
    pub id: FactId,
    pub subject: EntityId,
    pub predicate: String,
    pub object: FactObject,
    /// In-world: becomes true here.
    pub true_from: Position,
    pub true_until: Option<Position>,
    /// Reader clock: learned here. `revealed_at >= true_from` not required
    /// (backstory is revealed late).
    pub revealed_at: Position,
    /// In-world knowledge — who knows.
    pub known_by: Vec<EntityId>,
    pub provenance: Provenance,
    pub confidence: Confidence,
    pub note: String,
    /// Optional in-world clock; never used by scope predicates.
    pub when: Option<StoryTime>,
}

// ---------- Threads, bunnies, markers (TDD §3.4) ----------

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ThreadStatus {
    Bunny,
    Open,
    Paid,
    Dropped,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Thread {
    pub id: ThreadId,
    pub title: String,
    pub status: ThreadStatus,
    /// None while `Bunny` — bunnies carry no position, so no scope predicate
    /// can ever admit them. Enforced here by construction.
    pub opened_at: Option<Position>,
    pub paid_at: Option<Position>,
    /// Chapters before the thread is "overdue".
    pub max_gap: Option<u32>,
    pub load_bearing: bool,
    pub entities: Vec<EntityId>,
    /// Notebook; never exported or shown to a non-Author scope.
    pub notes: String,
}

impl Thread {
    /// A bunny cannot be given a position — there is no `opened_at` until
    /// it is promoted to `Open` via [`Thread::promote`].
    pub fn new_bunny(title: impl Into<String>, notes: impl Into<String>) -> Self {
        Self {
            id: ThreadId::new(),
            title: title.into(),
            status: ThreadStatus::Bunny,
            opened_at: None,
            paid_at: None,
            max_gap: None,
            load_bearing: false,
            entities: Vec::new(),
            notes: notes.into(),
        }
    }

    pub fn promote(&mut self, opened_at: Position) {
        self.status = ThreadStatus::Open;
        self.opened_at = Some(opened_at);
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MarkerKind {
    Foreshadow,
    Payoff,
    Motif,
    Wordplay,
    MeaningfulName,
    LoadBearing,
    Note,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum NoteVisibility {
    Reader,
    Translator,
    Author,
}

/// A span of prose: chunk id + byte range (TDD §3.4).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Span {
    pub chunk: ChunkId,
    pub byte_start: usize,
    pub byte_end: usize,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Marker {
    pub id: MarkerId,
    pub span: Span,
    /// Denormalised position of the span's chunk, for scope predicates.
    pub position: Position,
    pub kind: MarkerKind,
    pub thread: Option<ThreadId>,
    pub fact: Option<FactId>,
    pub note: String,
    pub note_visibility: NoteVisibility,
}

// ---------- Plan tree (TDD §3.6) ----------

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum NodeStatus {
    Planned,
    Drafted,
    Written,
    Cut,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PlanNode {
    pub id: NodeId,
    /// None = series root.
    pub parent: Option<NodeId>,
    /// Order among siblings.
    pub order: u32,
    /// "arc", "act", "chapter", "scene", "beat", or anything.
    pub label: String,
    /// [from, until); `until` None = open-ended.
    pub span: (Position, Option<Position>),
    /// Author scope only; written with hindsight.
    pub summary: String,
    /// Reader-safe; passes the reveal gate; the only text that leaves the app.
    pub synopsis: Option<String>,
    pub synopsis_provenance: Option<Provenance>,
    pub threads: Vec<ThreadId>,
    /// Facts that become true/revealed within this span.
    pub facts_to_establish: Vec<FactId>,
    /// The plant-only lane.
    pub facts_to_plant: Vec<FactId>,
    pub status: NodeStatus,
}

// ---------- Voice phases (TDD §3.5) ----------

/// SillyTavern V2/V3 `data` payload. Kept as an open map so unknown keys and
/// `extensions` survive a round trip verbatim.
pub type CharacterCardData = serde_json::Map<String, serde_json::Value>;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct VoicePhase {
    pub id: PhaseId,
    pub entity: EntityId,
    /// "before the exile", "as Duke".
    pub label: String,
    pub from: Position,
    /// None = current.
    pub until: Option<Position>,
    pub card: CharacterCardData,
    /// Fill `mes_example` from dialogue chunks in [from, until).
    pub examples_from_prose: bool,
}

// ---------- Prose (TDD §3.7) ----------

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SceneStatus {
    Planned,
    Drafting,
    Written,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Scene {
    pub id: SceneId,
    pub position: Position,
    pub title: String,
    pub text: String,
    pub status: SceneStatus,
}

/// Fixed-point embedding stored little-endian f16, 768-d; the coarse leg
/// reads the first 256 dims only.
#[derive(Debug, Clone, PartialEq)]
pub struct Embedding(pub Vec<u8>);

impl Embedding {
    pub const DIMS: usize = 768;
    pub const COARSE_DIMS: usize = 256;
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Chunk {
    pub id: ChunkId,
    pub scene: SceneId,
    /// Always carries `para`.
    pub position: Position,
    pub text: String,
    /// Linked entity mentions.
    pub entities: Vec<EntityId>,
    #[serde(skip)]
    pub embedding: Option<Embedding>,
}

// ---------- Checker findings (TDD §6) ----------

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Severity {
    Error,
    Warning,
    Info,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EvidenceRef {
    Fact(FactId),
    Chunk(ChunkId),
    Node(NodeId),
    Thread(ThreadId),
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Finding {
    pub id: FindingId,
    pub rule: String,
    pub severity: Severity,
    pub span: Option<Span>,
    pub position: Option<Position>,
    pub message: String,
    pub evidence: Vec<EvidenceRef>,
    /// Text or canon edit; never auto-applied.
    pub fix: Option<String>,
    /// Exact context sent to the model for model-backed rules.
    pub context_sent: Option<String>,
}
