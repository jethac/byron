//! Wire (interchange) shapes. Positions are serialised as `"b.c.s[.p]"`
//! strings per TDD §5 — core model serde keeps object-form positions for
//! IPC; the interchange uses these diff-friendly string forms instead.
//! Non-position fields reuse the core serde types verbatim.

use anyhow::{Context, Result};
use byron_core::ids::{ChunkId, EntityId, FactId, MarkerId, NodeId, ThreadId};
use byron_core::model::{
    Alias, Confidence, Fact, FactObject, Marker, MarkerKind, NodeStatus, NoteVisibility, PlanNode,
    Provenance, SceneStatus, Span, Thread, ThreadStatus, VoicePhase,
};
use byron_core::Position;
use serde::{Deserialize, Serialize};

pub(crate) fn pos_to_string(p: &Position) -> String {
    p.to_string()
}

pub(crate) fn pos_from_string(s: &str) -> Result<Position> {
    Position::parse(s).map_err(|e| anyhow::anyhow!("bad position {s:?}: {e}"))
}

/// Deterministic tag for scope provenance in kit metadata.
pub(crate) fn scope_tag(scope: &byron_core::Scope) -> String {
    match scope {
        byron_core::Scope::Author => "author".to_string(),
        byron_core::Scope::Reader { upto } => format!("reader@{upto}"),
        byron_core::Scope::Translator { upto, .. } => format!("translator@{upto}"),
        byron_core::Scope::Drafter { upto, .. } => format!("drafter@{upto}"),
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WireAlias {
    pub id: String,
    pub entity: String,
    pub name: String,
    pub known_from: String,
    pub known_until: Option<String>,
    pub register: Option<String>,
}

impl WireAlias {
    pub fn from_model(a: &Alias) -> Self {
        Self {
            id: a.id.as_str().to_string(),
            entity: a.entity.as_str().to_string(),
            name: a.name.clone(),
            known_from: pos_to_string(&a.known_from),
            known_until: a.known_until.as_ref().map(pos_to_string),
            register: a.register.clone(),
        }
    }

    pub fn to_model(&self) -> Result<Alias> {
        Ok(Alias {
            id: byron_core::AliasId::from_string(self.id.clone()),
            entity: EntityId::from_string(self.entity.clone()),
            name: self.name.clone(),
            known_from: pos_from_string(&self.known_from)
                .with_context(|| format!("alias {}", self.id))?,
            known_until: self
                .known_until
                .as_deref()
                .map(pos_from_string)
                .transpose()
                .with_context(|| format!("alias {}", self.id))?,
            register: self.register.clone(),
        })
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WireFact {
    pub id: String,
    pub subject: String,
    pub predicate: String,
    pub object: FactObject,
    pub true_from: String,
    pub true_until: Option<String>,
    pub revealed_at: String,
    pub known_by: Vec<String>,
    pub provenance: Provenance,
    pub confidence: Confidence,
    pub note: String,
    pub when: Option<String>,
}

impl WireFact {
    pub fn from_model(f: &Fact) -> Self {
        Self {
            id: f.id.as_str().to_string(),
            subject: f.subject.as_str().to_string(),
            predicate: f.predicate.clone(),
            object: f.object.clone(),
            true_from: pos_to_string(&f.true_from),
            true_until: f.true_until.as_ref().map(pos_to_string),
            revealed_at: pos_to_string(&f.revealed_at),
            known_by: f.known_by.iter().map(|e| e.as_str().to_string()).collect(),
            provenance: f.provenance.clone(),
            confidence: f.confidence,
            note: f.note.clone(),
            when: f.when.as_ref().map(|w| w.0.clone()),
        }
    }

    pub fn to_model(&self) -> Result<Fact> {
        Ok(Fact {
            id: FactId::from_string(self.id.clone()),
            subject: EntityId::from_string(self.subject.clone()),
            predicate: self.predicate.clone(),
            object: self.object.clone(),
            true_from: pos_from_string(&self.true_from)
                .with_context(|| format!("fact {}", self.id))?,
            true_until: self
                .true_until
                .as_deref()
                .map(pos_from_string)
                .transpose()
                .with_context(|| format!("fact {}", self.id))?,
            revealed_at: pos_from_string(&self.revealed_at)
                .with_context(|| format!("fact {}", self.id))?,
            known_by: self.known_by.iter().map(EntityId::from_string).collect(),
            provenance: self.provenance.clone(),
            confidence: self.confidence,
            note: self.note.clone(),
            when: self.when.clone().map(byron_core::StoryTime),
        })
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WireThread {
    pub id: String,
    pub title: String,
    pub status: ThreadStatus,
    pub opened_at: Option<String>,
    pub paid_at: Option<String>,
    pub max_gap: Option<u32>,
    pub load_bearing: bool,
    pub entities: Vec<String>,
    pub notes: String,
}

impl WireThread {
    pub fn from_model(t: &Thread) -> Self {
        Self {
            id: t.id.as_str().to_string(),
            title: t.title.clone(),
            status: t.status,
            opened_at: t.opened_at.as_ref().map(pos_to_string),
            paid_at: t.paid_at.as_ref().map(pos_to_string),
            max_gap: t.max_gap,
            load_bearing: t.load_bearing,
            entities: t.entities.iter().map(|e| e.as_str().to_string()).collect(),
            notes: t.notes.clone(),
        }
    }

    pub fn to_model(&self) -> Result<Thread> {
        Ok(Thread {
            id: ThreadId::from_string(self.id.clone()),
            title: self.title.clone(),
            status: self.status,
            opened_at: self
                .opened_at
                .as_deref()
                .map(pos_from_string)
                .transpose()
                .with_context(|| format!("thread {}", self.id))?,
            paid_at: self
                .paid_at
                .as_deref()
                .map(pos_from_string)
                .transpose()
                .with_context(|| format!("thread {}", self.id))?,
            max_gap: self.max_gap,
            load_bearing: self.load_bearing,
            entities: self.entities.iter().map(EntityId::from_string).collect(),
            notes: self.notes.clone(),
        })
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WireMarker {
    pub id: String,
    pub chunk: String,
    pub byte_start: usize,
    pub byte_end: usize,
    pub position: String,
    pub kind: MarkerKind,
    pub thread: Option<String>,
    pub fact: Option<String>,
    pub note: String,
    pub note_visibility: NoteVisibility,
}

impl WireMarker {
    pub fn from_model(m: &Marker) -> Self {
        Self {
            id: m.id.as_str().to_string(),
            chunk: m.span.chunk.as_str().to_string(),
            byte_start: m.span.byte_start,
            byte_end: m.span.byte_end,
            position: pos_to_string(&m.position),
            kind: m.kind,
            thread: m.thread.as_ref().map(|t| t.as_str().to_string()),
            fact: m.fact.as_ref().map(|f| f.as_str().to_string()),
            note: m.note.clone(),
            note_visibility: m.note_visibility,
        }
    }

    pub fn to_model(&self) -> Result<Marker> {
        Ok(Marker {
            id: MarkerId::from_string(self.id.clone()),
            span: Span {
                chunk: ChunkId::from_string(self.chunk.clone()),
                byte_start: self.byte_start,
                byte_end: self.byte_end,
            },
            position: pos_from_string(&self.position)
                .with_context(|| format!("marker {}", self.id))?,
            kind: self.kind,
            thread: self.thread.clone().map(ThreadId::from_string),
            fact: self.fact.clone().map(FactId::from_string),
            note: self.note.clone(),
            note_visibility: self.note_visibility,
        })
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WireNode {
    pub id: String,
    pub parent: Option<String>,
    pub order: u32,
    pub label: String,
    pub span_from: String,
    pub span_until: Option<String>,
    pub summary: String,
    pub synopsis: Option<String>,
    pub synopsis_provenance: Option<Provenance>,
    pub threads: Vec<String>,
    pub facts_to_establish: Vec<String>,
    pub facts_to_plant: Vec<String>,
    pub status: NodeStatus,
}

impl WireNode {
    pub fn from_model(n: &PlanNode) -> Self {
        Self {
            id: n.id.as_str().to_string(),
            parent: n.parent.as_ref().map(|p| p.as_str().to_string()),
            order: n.order,
            label: n.label.clone(),
            span_from: pos_to_string(&n.span.0),
            span_until: n.span.1.as_ref().map(pos_to_string),
            summary: n.summary.clone(),
            synopsis: n.synopsis.clone(),
            synopsis_provenance: n.synopsis_provenance.clone(),
            threads: n.threads.iter().map(|t| t.as_str().to_string()).collect(),
            facts_to_establish: n
                .facts_to_establish
                .iter()
                .map(|f| f.as_str().to_string())
                .collect(),
            facts_to_plant: n
                .facts_to_plant
                .iter()
                .map(|f| f.as_str().to_string())
                .collect(),
            status: n.status,
        }
    }

    pub fn to_model(&self) -> Result<PlanNode> {
        Ok(PlanNode {
            id: NodeId::from_string(self.id.clone()),
            parent: self.parent.clone().map(NodeId::from_string),
            order: self.order,
            label: self.label.clone(),
            span: (
                pos_from_string(&self.span_from)
                    .with_context(|| format!("plan node {}", self.id))?,
                self.span_until
                    .as_deref()
                    .map(pos_from_string)
                    .transpose()
                    .with_context(|| format!("plan node {}", self.id))?,
            ),
            summary: self.summary.clone(),
            synopsis: self.synopsis.clone(),
            synopsis_provenance: self.synopsis_provenance.clone(),
            threads: self.threads.iter().map(ThreadId::from_string).collect(),
            facts_to_establish: self
                .facts_to_establish
                .iter()
                .map(FactId::from_string)
                .collect(),
            facts_to_plant: self
                .facts_to_plant
                .iter()
                .map(FactId::from_string)
                .collect(),
            status: self.status,
        })
    }
}

/// Row of `style/voice/<entity-id>/phases.yaml`; the card itself lives in
/// `style/voice/<entity-id>/<phase-id>.json`.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WirePhase {
    pub id: String,
    pub entity: String,
    pub label: String,
    pub from: String,
    pub until: Option<String>,
    pub examples_from_prose: bool,
}

impl WirePhase {
    pub fn from_model(p: &VoicePhase) -> Self {
        Self {
            id: p.id.as_str().to_string(),
            entity: p.entity.as_str().to_string(),
            label: p.label.clone(),
            from: pos_to_string(&p.from),
            until: p.until.as_ref().map(pos_to_string),
            examples_from_prose: p.examples_from_prose,
        }
    }

    pub fn to_model(&self, card: byron_core::model::CharacterCardData) -> Result<VoicePhase> {
        Ok(VoicePhase {
            id: byron_core::PhaseId::from_string(self.id.clone()),
            entity: EntityId::from_string(self.entity.clone()),
            label: self.label.clone(),
            from: pos_from_string(&self.from).with_context(|| format!("phase {}", self.id))?,
            until: self
                .until
                .as_deref()
                .map(pos_from_string)
                .transpose()
                .with_context(|| format!("phase {}", self.id))?,
            card,
            examples_from_prose: self.examples_from_prose,
        })
    }
}

/// Row of `notebook/captures.jsonl` (Author-only archive lane).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WireNotebook {
    pub id: String,
    pub body: String,
    pub created_at: String,
}

/// Front matter of `prose/book-NN/ch-NNNNNN/scene-NNNN.md`, serialised as a
/// single-line JSON object between `---` markers.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WireScene {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub export_scope: Option<byron_core::Scope>,
    pub scene_id: String,
    pub position: String,
    #[serde(default)]
    pub title: String,
    pub status: SceneStatus,
}

impl WireScene {
    pub fn from_model(s: &byron_core::model::Scene) -> Self {
        Self {
            export_scope: None,
            scene_id: s.id.as_str().to_string(),
            position: pos_to_string(&s.position),
            title: s.title.clone(),
            status: s.status,
        }
    }
}

/// Entity id / phase id as they may appear in file names: `A-Za-z0-9_-`
/// only, 1..=64 chars. Anything else (including `.`/`/`) is rejected before
/// a path is ever opened.
pub(crate) fn is_safe_id(s: &str) -> bool {
    !s.is_empty()
        && s.len() <= 64
        && s.chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-')
}
