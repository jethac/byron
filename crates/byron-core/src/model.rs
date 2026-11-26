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
/// reads the first 256 dims only (Matryoshka prefix, TDD §4.2).
#[derive(Debug, Clone, PartialEq)]
pub struct Embedding(pub Vec<u8>);

impl Embedding {
    pub const DIMS: usize = 768;
    pub const COARSE_DIMS: usize = 256;

    /// Pack an f32 vector as little-endian f16 bytes.
    pub fn from_f32(v: &[f32]) -> Self {
        let mut out = Vec::with_capacity(v.len() * 2);
        for x in v {
            out.extend_from_slice(&f32_to_f16(*x).to_le_bytes());
        }
        Self(out)
    }

    /// Number of stored dims (two bytes each).
    pub fn dims(&self) -> usize {
        self.0.len() / 2
    }

    /// The first `dims` dims as an f16 byte slice — Matryoshka truncation
    /// is literally a prefix of the stored blob.
    pub fn prefix(&self, dims: usize) -> &[u8] {
        let n = self.dims().min(dims) * 2;
        &self.0[..n]
    }

    /// Decode up to `dims` dims to f32.
    pub fn decode(&self, dims: usize) -> Vec<f32> {
        let n = self.dims().min(dims);
        (0..n)
            .map(|i| f16_to_f32(u16::from_le_bytes([self.0[i * 2], self.0[i * 2 + 1]])))
            .collect()
    }
}

/// IEEE 754 half-float decode (embeddings are stored little-endian f16).
pub(crate) fn f16_to_f32(h: u16) -> f32 {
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

/// IEEE 754 f32 -> f16, round-to-nearest-even.
pub(crate) fn f32_to_f16(x: f32) -> u16 {
    let bits = x.to_bits();
    let sign = ((bits >> 16) & 0x8000) as u16;
    let exp = ((bits >> 23) & 0xff) as i32;
    let frac = bits & 0x7f_ffff;
    if exp == 255 {
        // inf keeps payload-empty; nan pins a mantissa bit
        return sign | 0x7c00 | u16::from(frac != 0);
    }
    let e = exp - 127;
    if e >= 31 - 15 {
        return sign | 0x7c00; // overflow -> inf
    }
    if e < -14 {
        // Subnormal (down to 2^-25, which ties to even -> 0).
        if e < -25 {
            return sign;
        }
        let g = frac | 0x80_0000; // implicit leading 1
        let shift = (-e - 1) as u32; // 14..=24
        let mut m = g >> shift;
        let rem = g & ((1 << shift) - 1);
        let halfway = 1 << (shift - 1);
        if rem > halfway || (rem == halfway && (m & 1) == 1) {
            m += 1;
        }
        return sign | m as u16;
    }
    let mut half = sign | (((e + 15) as u16) << 10) | ((frac >> 13) as u16);
    let rem = frac & 0x1fff;
    if rem > 0x1000 || (rem == 0x1000 && (half & 1) == 1) {
        half += 1; // carries into the exponent on its own
    }
    half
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
