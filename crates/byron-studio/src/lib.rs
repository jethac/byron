//! Shared author-facing operations for the desktop and command-line adapters.

use anyhow::{bail, Context, Result};
pub use byron_core::{ids::*, model::*, Position, Scope, Store};
use serde::{Deserialize, Serialize};
use std::fs;
use std::path::{Path, PathBuf};
mod divergences;
pub mod journal;
mod restore;
pub use restore::{restore_checkpoint_files, RestoreInput, RestoredFile};
pub mod selection;
pub mod translator_returns;

pub use divergences::{
    DivergenceDecisionInput, DivergenceDecisionState, DivergenceFactLabels, DivergenceKind,
    DivergenceReport, DivergenceRow, DIVERGENCE_DECISION_KIND,
};
// Re-exported so the desktop's divergence IPC tests can exercise proposal
// records (e.g. deterministic-id kind collisions) without a direct
// byron-core dependency.
pub use byron_core::repo::queue::{ProposalRecord, ProposalStatus};

const VERSION: u32 = 1;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ProjectInfo {
    pub path: String,
    pub title: String,
    pub kind: String,
    pub source_path: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct Metadata {
    version: u32,
    title: String,
    kind: String,
    source_path: Option<String>,
    #[serde(default)]
    extensions: serde_json::Map<String, serde_json::Value>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SceneView {
    pub status: SceneStatus,
    pub id: String,
    pub title: String,
    pub position: Position,
    pub text: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct NotebookEntry {
    pub id: String,
    pub body: String,
    pub created_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ProjectSnapshot {
    pub project: ProjectInfo,
    pub scenes: Vec<SceneView>,
    pub entities: Vec<Entity>,
    pub aliases: Vec<Alias>,
    pub facts: Vec<Fact>,
    pub threads: Vec<Thread>,
    pub notebook: Vec<NotebookEntry>,
    pub findings: Vec<Finding>,
    pub plans: Vec<PlanNode>,
    pub markers: Vec<Marker>,
    pub phases: Vec<VoicePhase>,
    pub proposals: Vec<ReviewProposal>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ReviewProposal {
    pub id: String,
    pub kind: String,
    pub payload: serde_json::Value,
    pub rank: f64,
}

/// Editor offsets are UTF-16 code units, as used by DOM selectionStart/End.
///
/// Link semantics (#100): on a reattachment, `thread`/`fact` `Some(id)`
/// explicitly replaces that link, `None` keeps the original, and the
/// matching `clear_*` flag (serde default false) explicitly removes it.
/// Supplying both a link and its clear flag is refused. For a new marker
/// the clear flags are refused too — a new marker without a link choice
/// simply has no link.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MarkerSelection {
    pub scene_id: String,
    pub start: u32,
    pub end: u32,
    pub kind: MarkerKind,
    pub note: String,
    pub thread: Option<String>,
    pub fact: Option<String>,
    pub proposal_id: Option<String>,
    #[serde(default)]
    pub clear_thread: bool,
    #[serde(default)]
    pub clear_fact: bool,
}

pub struct StudioProject {
    path: PathBuf,
    metadata: Metadata,
    store: Store,
}

fn validate_kind(kind: &str) -> Result<()> {
    if !matches!(kind, "original" | "reference" | "fix_it") {
        bail!("Choose original, reference, or fix_it as the project kind");
    }
    Ok(())
}

fn validate_position(position: Position) -> Result<()> {
    if position.para.is_some() {
        bail!("Canon positions use book.chapter.scene, without a paragraph index");
    }
    Ok(())
}

fn prepare_destination(path: &Path) -> Result<PathBuf> {
    if path.is_dir() {
        if fs::read_dir(path)?.next().is_some() {
            bail!("Destination is not empty; existing work will not be overwritten");
        }
    } else if path.exists() {
        bail!("Destination is not a directory");
    } else {
        fs::create_dir_all(path).context("Create project directory")?;
    }
    Ok(path.canonicalize()?)
}

fn write_metadata(path: &Path, metadata: &Metadata) -> Result<()> {
    let temporary = path.join(format!(".studio-{}.tmp", ulid::Ulid::new()));
    let manifest = byron_formats::ProjectManifest {
        format: byron_formats::PROJECT_FORMAT.into(),
        version: byron_formats::FORMAT_VERSION.into(),
        title: metadata.title.clone(),
        kind: metadata.kind.clone(),
        source_path: metadata.source_path.clone(),
        extensions: metadata.extensions.clone(),
    };
    let bytes = serde_json::to_vec_pretty(&manifest)?;
    let result = (|| -> Result<()> {
        use std::io::Write;
        let mut file = fs::OpenOptions::new()
            .create_new(true)
            .write(true)
            .open(&temporary)?;
        file.write_all(&bytes)?;
        file.sync_all()?;
        fs::rename(&temporary, path.join("byron.json"))?;
        Ok(())
    })();
    if result.is_err() {
        let _ = fs::remove_file(&temporary);
    }
    result
}

impl StudioProject {
    pub fn create(path: &Path, title: &str, kind: &str) -> Result<Self> {
        validate_kind(kind)?;
        if title.trim().is_empty() {
            bail!("Project title is required");
        }
        let path = prepare_destination(path)?;
        let metadata = Metadata {
            version: VERSION,
            title: title.trim().into(),
            kind: kind.into(),
            source_path: None,
            extensions: Default::default(),
        };
        let store = Store::open(path.join("canon.db"))?;
        write_metadata(&path, &metadata)?;
        Ok(Self {
            path,
            metadata,
            store,
        })
    }

    pub fn open(path: &Path) -> Result<Self> {
        let path = path
            .canonicalize()
            .context("Project directory does not exist")?;
        let metadata = if path.join("byron.json").exists() {
            let manifest = byron_formats::read_project_manifest(&path)?;
            Metadata {
                version: VERSION,
                title: manifest.title,
                kind: manifest.kind,
                source_path: manifest.source_path,
                extensions: manifest.extensions,
            }
        } else {
            // Earlier local builds used studio.json. Retain their readability.
            let metadata: Metadata = serde_json::from_slice(
                &fs::read(path.join("studio.json"))
                    .context("Not a Byron project: byron.json is missing")?,
            )?;
            if metadata.version != VERSION {
                bail!("Unsupported studio version {}", metadata.version);
            }
            metadata
        };
        validate_kind(&metadata.kind)?;
        let db = path.join("canon.db");
        if !db.is_file() {
            bail!("Project database is missing; no new database was created");
        }
        let store = Store::open(db)?;
        Ok(Self {
            path,
            metadata,
            store,
        })
    }

    pub fn store(&self) -> &Store {
        &self.store
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    pub fn snapshot(&self) -> Result<ProjectSnapshot> {
        let scope = Scope::Author;
        Ok(ProjectSnapshot {
            project: ProjectInfo {
                path: self.path.to_string_lossy().into(),
                title: self.metadata.title.clone(),
                kind: self.metadata.kind.clone(),
                source_path: self.metadata.source_path.clone(),
            },
            scenes: self
                .store
                .scenes(&scope)?
                .into_iter()
                .map(|s| SceneView {
                    status: s.status,
                    id: s.id.0,
                    title: s.title,
                    position: s.position,
                    text: s.text,
                })
                .collect(),
            entities: self.store.entities(&scope, None)?,
            aliases: self.store.aliases(&scope, None)?,
            facts: self.store.facts(&scope, None, None)?,
            threads: self.store.threads(&scope, true)?,
            notebook: self
                .store
                .notebook(&scope)?
                .into_iter()
                .map(|(id, body, created_at)| NotebookEntry {
                    id,
                    body,
                    created_at,
                })
                .collect(),
            findings: self.store.findings(&scope)?,
            plans: self.store.nodes(&scope, None)?,
            markers: self.store.markers(&scope, None)?,
            phases: self.store.phases(&scope, None)?,
            proposals: self
                .store
                .proposals(Some(byron_core::repo::queue::ProposalStatus::Pending), None)?
                .into_iter()
                .map(|(id, kind, payload, rank)| ReviewProposal {
                    id: id.0,
                    kind,
                    payload,
                    rank,
                })
                .collect(),
        })
    }

    /// Replace deterministic checker results while retaining private review warnings.
    pub fn check(&self) -> Result<ProjectSnapshot> {
        use byron_core::checker;
        let findings = checker::check(&self.store, &Scope::Author)?;
        let rules = [
            checker::RULE_EARLY_REVEAL,
            checker::RULE_CONTRADICTION,
            checker::RULE_MISSED_BEAT,
            checker::RULE_DROPPED_THREAD,
            checker::RULE_OVERDUE_PAYOFF,
        ];
        self.store.atomic(|store| {
            for previous in store.findings(&Scope::Author)? {
                if rules.contains(&previous.rule.as_str()) {
                    store.remove_finding(&previous.id)?;
                }
            }
            // Reused names can describe the same prose evidence more than once.
            // Persist each deterministic finding once without rejecting author data.
            let mut inserted = std::collections::HashSet::new();
            for finding in &findings {
                if inserted.insert(&finding.id) {
                    store.insert_finding(finding)?;
                }
            }
            Ok(())
        })?;
        self.snapshot()
    }

    pub fn create_scene(&self, title: &str, position: &str) -> Result<ProjectSnapshot> {
        let position = Position::parse(position)?;
        validate_position(position)?;
        if position.book == 0 || position.scene == 0 {
            bail!("Scenes require a positive book and scene number");
        }
        if title.trim().is_empty() {
            bail!("Scene title is required");
        }
        if self
            .store
            .scenes(&Scope::Author)?
            .iter()
            .any(|s| s.position == position)
        {
            bail!("A scene already exists at {position}");
        }
        self.store.upsert_scene(&Scene {
            id: SceneId::new(),
            position,
            title: title.trim().into(),
            text: String::new(),
            status: SceneStatus::Drafting,
        })?;
        self.snapshot()
    }

    pub fn save_scene(&self, id: &str, text: &str) -> Result<ProjectSnapshot> {
        self.store
            .atomic(|s| s.save_scene_text(&SceneId::from_string(id), text))?;
        self.snapshot()
    }

    pub fn upsert_entity(&self, entity: Entity) -> Result<ProjectSnapshot> {
        if entity.canonical.trim().is_empty() {
            bail!("Entity name is required");
        }
        self.store.upsert_entity(&entity)?;
        self.snapshot()
    }

    pub fn upsert_alias(&self, alias: Alias) -> Result<ProjectSnapshot> {
        validate_position(alias.known_from)?;
        if alias.name.trim().is_empty() {
            bail!("Alias name is required");
        }
        if alias.known_until.is_some_and(|p| p <= alias.known_from) {
            bail!("Alias end must follow its start");
        }
        self.require_entity(&alias.entity)?;
        self.store.upsert_alias(&alias)?;
        self.snapshot()
    }

    fn require_entity(&self, id: &EntityId) -> Result<()> {
        if self.store.entity(id, &Scope::Author)?.is_none() {
            bail!("Entity {id} does not exist");
        }
        Ok(())
    }

    pub fn upsert_fact(&self, fact: Fact) -> Result<ProjectSnapshot> {
        validate_position(fact.true_from)?;
        validate_position(fact.revealed_at)?;
        if fact.predicate.trim().is_empty() {
            bail!("Fact predicate is required");
        }
        if fact.true_until.is_some_and(|p| p <= fact.true_from) {
            bail!("Fact end must follow its start");
        }
        self.require_entity(&fact.subject)?;
        if let FactObject::Entity(ref id) = fact.object {
            self.require_entity(id)?;
        }
        for id in &fact.known_by {
            self.require_entity(id)?;
        }
        self.store.atomic(|s| s.insert_fact(&fact))?;
        self.snapshot()
    }

    pub fn upsert_thread(&self, thread: Thread) -> Result<ProjectSnapshot> {
        if thread.title.trim().is_empty() {
            bail!("Thread title is required");
        }
        if thread.status == ThreadStatus::Bunny {
            if thread.opened_at.is_some() || thread.paid_at.is_some() {
                bail!("Plot bunnies have no story position");
            }
        } else {
            validate_position(
                thread
                    .opened_at
                    .context("An active thread needs an opening position")?,
            )?;
        }
        // TDD 3.4 keeps the payoff date optional, so a supplied paid_at is
        // validated and ordered rather than required. It must be a canon
        // position (no paragraph index) and never precede the opening.
        if let Some(paid_at) = thread.paid_at {
            validate_position(paid_at)?;
            if let Some(opened_at) = thread.opened_at {
                if paid_at < opened_at {
                    bail!("The payoff position must not precede the opening position");
                }
            }
        }
        for id in &thread.entities {
            self.require_entity(id)?;
        }
        self.store.upsert_thread(&thread)?;
        self.snapshot()
    }

    pub fn capture_note(&self, body: &str) -> Result<ProjectSnapshot> {
        if body.trim().is_empty() {
            bail!("Note cannot be empty");
        }
        self.store.capture_note(body)?;
        self.snapshot()
    }

    pub fn upsert_marker(&self, marker: Marker) -> Result<ProjectSnapshot> {
        let chunk = self
            .store
            .chunk(&marker.span.chunk)?
            .context("Marker chunk does not exist")?;
        let span = &marker.span;
        if span.byte_start >= span.byte_end
            || span.byte_end > chunk.text.len()
            || !chunk.text.is_char_boundary(span.byte_start)
            || !chunk.text.is_char_boundary(span.byte_end)
        {
            bail!("Marker must select a nonempty range on Unicode character boundaries");
        }
        if marker.position != chunk.position {
            bail!("Marker position must match its chunk");
        }
        if let Some(ref id) = marker.fact {
            if self.store.fact(id, &Scope::Author)?.is_none() {
                bail!("Marker fact does not exist");
            }
        }
        if let Some(ref id) = marker.thread {
            if !self
                .store
                .threads(&Scope::Author, true)?
                .iter()
                .any(|t| &t.id == id)
            {
                bail!("Marker thread does not exist");
            }
        }
        self.store.insert_marker(&marker)?;
        self.snapshot()
    }

    pub fn upsert_plan(&self, plan: PlanNode) -> Result<ProjectSnapshot> {
        validate_position(plan.span.0)?;
        if let Some(end) = plan.span.1 {
            validate_position(end)?;
            if end <= plan.span.0 {
                bail!("Plan span end must follow its start");
            }
        }
        let mut ancestor = plan.parent.clone();
        let mut seen = std::collections::HashSet::from([plan.id.clone()]);
        while let Some(id) = ancestor {
            if !seen.insert(id.clone()) {
                bail!("Plan cannot contain an ancestor cycle");
            }
            ancestor = self
                .store
                .node(&id)?
                .context("Parent plan does not exist")?
                .parent;
        }
        for id in plan.facts_to_establish.iter().chain(&plan.facts_to_plant) {
            if self.store.fact(id, &Scope::Author)?.is_none() {
                bail!("Plan fact {id} does not exist");
            }
        }
        // Thread links are explicit author choices too: refuse dangling IDs
        // exactly like dangling facts, from the CLI and the desktop alike.
        for id in &plan.threads {
            if !self
                .store
                .threads(&Scope::Author, true)?
                .iter()
                .any(|t| t.id == *id)
            {
                bail!("Plan thread {id} does not exist");
            }
        }
        self.store.insert_node(&plan)?;
        self.snapshot()
    }

    pub fn mark_selection(&self, selection: MarkerSelection) -> Result<ProjectSnapshot> {
        let scene = self
            .store
            .scene(&SceneId::from_string(&selection.scene_id))?
            .context("Scene does not exist")?;
        let chunks = self.store.chunks(&Scope::Author, Some(&scene.id))?;
        let (span, position) =
            selection::locate(&scene.text, &chunks, selection.start, selection.end)?;
        let reattaching = selection.proposal_id.is_some();
        // Explicit link overrides travel with the selection; on reattachment
        // they replace the original marker's links, otherwise the links are
        // the new marker's own (issue #100). Clearing is always explicit.
        let explicit_thread = selection.thread.clone().map(ThreadId::from_string);
        let explicit_fact = selection.fact.clone().map(FactId::from_string);
        let mut marker = if let Some(ref id) = selection.proposal_id {
            if selection.clear_thread && explicit_thread.is_some() {
                bail!("Choose either a thread link or clearing it");
            }
            if selection.clear_fact && explicit_fact.is_some() {
                bail!("Choose either a fact link or clearing it");
            }
            let record = self
                .store
                .proposals(
                    Some(byron_core::repo::queue::ProposalStatus::Pending),
                    Some("marker_reanchor"),
                )?
                .into_iter()
                .find(|(pid, _, _, _)| pid.as_str() == id)
                .context("Marker review item is no longer pending")?;
            serde_json::from_value::<Marker>(record.2["marker"].clone())
                .context("Invalid marker review item")?
        } else {
            if selection.clear_thread || selection.clear_fact {
                bail!("Only a reattachment can clear a marker link");
            }
            Marker {
                id: MarkerId::new(),
                span: span.clone(),
                position,
                kind: selection.kind,
                thread: explicit_thread.clone(),
                fact: explicit_fact.clone(),
                note: selection.note,
                note_visibility: NoteVisibility::Author,
            }
        };
        marker.span = span;
        marker.position = position;
        if reattaching {
            if selection.clear_thread {
                marker.thread = None;
            } else if explicit_thread.is_some() {
                marker.thread = explicit_thread;
            }
            if selection.clear_fact {
                marker.fact = None;
            } else if explicit_fact.is_some() {
                marker.fact = explicit_fact;
            }
        }
        self.store.atomic(|store| {
            self.upsert_marker(marker)
                .map_err(|e| byron_core::Error::Other(e.to_string()))?;
            if let Some(ref id) = selection.proposal_id {
                store.decide_proposal(
                    &ProposalId::from_string(id),
                    byron_core::repo::queue::ProposalStatus::Accepted,
                )?;
                store.remove_finding(&FindingId::from_string(format!("marker_reanchor:{id}")))?;
            }
            Ok(())
        })?;
        self.snapshot()
    }

    pub fn reject_proposal(&self, id: &str) -> Result<ProjectSnapshot> {
        self.store.atomic(|store| {
            if !store.decide_proposal(
                &ProposalId::from_string(id),
                byron_core::repo::queue::ProposalStatus::Rejected,
            )? {
                return Err(byron_core::Error::NotFound("Pending review item".into()));
            }
            store.remove_finding(&FindingId::from_string(format!("marker_reanchor:{id}")))?;
            Ok(())
        })?;
        self.snapshot()
    }

    pub fn upsert_phase(&self, phase: VoicePhase) -> Result<ProjectSnapshot> {
        validate_position(phase.from)?;
        if let Some(end) = phase.until {
            validate_position(end)?;
            if end <= phase.from {
                bail!("Voice phase end must follow its start");
            }
        }
        self.require_entity(&phase.entity)?;
        if phase.label.trim().is_empty() {
            bail!("Voice phase label is required");
        }
        self.store.upsert_phase(&phase)?;
        self.snapshot()
    }

    pub fn delete_fact(&self, id: &FactId) -> Result<bool> {
        if self.store.fact(id, &Scope::Author)?.is_none() {
            return Ok(false);
        }
        self.store.delete_fact(id)?;
        Ok(true)
    }

    pub fn delete_alias(&self, id: &AliasId) -> Result<bool> {
        Ok(self.store.delete_alias(id)?)
    }

    pub fn delete_marker(&self, id: &MarkerId) -> Result<bool> {
        Ok(self.store.delete_marker(id)?)
    }

    pub fn update_note(&self, id: &str, body: &str) -> Result<bool> {
        if body.trim().is_empty() {
            bail!("Note cannot be empty");
        }
        Ok(self.store.update_notebook_entry(id, body)?)
    }

    pub fn delete_note(&self, id: &str) -> Result<bool> {
        Ok(self.store.delete_notebook_entry(id)?)
    }

    pub fn delete_plan(&self, id: &NodeId, cascade: bool) -> Result<bool> {
        Ok(self.store.delete_node(id, cascade)?)
    }

    pub fn reorder_plan(&self, parent: Option<&NodeId>, ordered_ids: &[NodeId]) -> Result<()> {
        Ok(self.store.reorder_siblings(parent, ordered_ids)?)
    }

    pub fn fork_to(&self, path: &Path, title: &str) -> Result<Self> {
        if title.trim().is_empty() {
            bail!("Project title is required");
        }
        let path = prepare_destination(path)?;
        self.store.backup_to(path.join("canon.db"))?;
        let metadata = Metadata {
            version: VERSION,
            title: title.trim().into(),
            kind: "fix_it".into(),
            source_path: Some(self.path.to_string_lossy().into()),
            extensions: self.metadata.extensions.clone(),
        };
        write_metadata(&path, &metadata)?;
        Self::open(&path)
    }
}
