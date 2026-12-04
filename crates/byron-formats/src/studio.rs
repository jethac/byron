//! B-50 / #88: deterministic multi-writer studio canon bundles.
//!
//! One `.byron` database per writer; writers share a canonical JSON bundle
//! (`byron-studio-bundle-v1`) instead of one concurrent database. The bundle
//! carries only shared canon: entities, aliases, facts, voice phases, plan
//! nodes, threads and marker metadata. Private notebook captures, entity
//! notebook notes, author-only fact citations, author-only plan summaries,
//! thread notebook scratch and `Author`-visibility marker notes never leave
//! the writer's store.
//!
//! The format is deterministic: arrays are sorted by id and the content
//! SHA-256 is computed over canonical JSON with `content_sha256` removed.
//! Import verifies the digest before touching the store, so a tampered
//! bundle is refused. Re-importing the same bundle is a no-op.

use std::collections::{BTreeMap, HashSet};
use std::io::Write;
use std::path::Path;

use anyhow::{bail, Context, Result};
use byron_core::ids::{EntityId, FactId, NodeId, ProposalId, ThreadId};
use byron_core::model::{
    CharacterCardData, Entity, Marker, MarkerKind, NoteVisibility, PlanNode, Thread, ThreadStatus,
    VoicePhase,
};
use byron_core::repo::queue::{ProposalRecord, ProposalStatus};
use byron_core::{Scope, Store};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use crate::wire::{pos_from_string, pos_to_string, WireAlias, WireFact, WireNode, WireThread};

pub const STUDIO_BUNDLE_FORMAT: &str = "byron-studio-bundle-v1";
/// Queue lane for non-fact conflicts preserved by `FlagReview`.
pub const STUDIO_CONFLICT_KIND: &str = "studio_conflict";

const DRY_RUN_ROLLBACK: &str = "__byron_studio_bundle_dry_run__";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum ConflictPolicy {
    /// Keep the local record, record the conflict, and surface it in the
    /// Unified Queue (a Proposed fact for fact conflicts, a conflict item
    /// for other records).
    #[default]
    FlagReview,
    /// Keep the local record and report the conflict without queue items.
    KeepLocal,
    /// Replace the local shared fields with the incoming record. Private
    /// local-only fields (notes/summaries) are always preserved.
    TakeIncoming,
}

impl ConflictPolicy {
    pub fn parse(value: &str) -> Option<Self> {
        match value.trim().to_ascii_lowercase().replace('-', "_").as_str() {
            "flag_review" | "flag" | "review" => Some(Self::FlagReview),
            "keep_local" | "local" => Some(Self::KeepLocal),
            "take_incoming" | "incoming" | "take" => Some(Self::TakeIncoming),
            _ => None,
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::FlagReview => "flag_review",
            Self::KeepLocal => "keep_local",
            Self::TakeIncoming => "take_incoming",
        }
    }
}

/// A voice phase with string positions and its full shared card.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct StudioPhase {
    pub id: String,
    pub entity: String,
    pub label: String,
    pub from: String,
    pub until: Option<String>,
    pub card: CharacterCardData,
    pub examples_from_prose: bool,
}

impl StudioPhase {
    fn from_model(phase: &VoicePhase) -> Self {
        Self {
            id: phase.id.as_str().to_string(),
            entity: phase.entity.as_str().to_string(),
            label: phase.label.clone(),
            from: pos_to_string(&phase.from),
            until: phase.until.as_ref().map(pos_to_string),
            card: phase.card.clone(),
            examples_from_prose: phase.examples_from_prose,
        }
    }

    fn to_model(&self) -> Result<VoicePhase> {
        Ok(VoicePhase {
            id: byron_core::PhaseId::from_string(self.id.clone()),
            entity: EntityId::from_string(self.entity.clone()),
            label: self.label.clone(),
            from: pos_from_string(&self.from)
                .with_context(|| format!("voice phase {}", self.id))?,
            until: self
                .until
                .as_deref()
                .map(pos_from_string)
                .transpose()
                .with_context(|| format!("voice phase {}", self.id))?,
            card: self.card.clone(),
            examples_from_prose: self.examples_from_prose,
        })
    }
}

/// Shared marker metadata. `note` is `None` for Author-only markers: the
/// marker may be shared, its private note never is.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct StudioMarker {
    pub id: String,
    pub chunk: String,
    pub byte_start: usize,
    pub byte_end: usize,
    pub position: String,
    pub kind: MarkerKind,
    pub thread: Option<String>,
    pub fact: Option<String>,
    #[serde(default)]
    pub note: Option<String>,
    pub note_visibility: NoteVisibility,
}

impl StudioMarker {
    fn from_model(marker: &Marker) -> Self {
        Self {
            id: marker.id.as_str().to_string(),
            chunk: marker.span.chunk.as_str().to_string(),
            byte_start: marker.span.byte_start,
            byte_end: marker.span.byte_end,
            position: pos_to_string(&marker.position),
            kind: marker.kind,
            thread: marker.thread.as_ref().map(|t| t.as_str().to_string()),
            fact: marker.fact.as_ref().map(|f| f.as_str().to_string()),
            note: (marker.note_visibility != NoteVisibility::Author).then(|| marker.note.clone()),
            note_visibility: marker.note_visibility,
        }
    }

    fn to_model(&self) -> Result<Marker> {
        Ok(Marker {
            id: byron_core::MarkerId::from_string(self.id.clone()),
            span: byron_core::model::Span {
                chunk: byron_core::ChunkId::from_string(self.chunk.clone()),
                byte_start: self.byte_start,
                byte_end: self.byte_end,
            },
            position: pos_from_string(&self.position)
                .with_context(|| format!("marker {}", self.id))?,
            kind: self.kind,
            thread: self.thread.clone().map(ThreadId::from_string),
            fact: self.fact.clone().map(FactId::from_string),
            note: self.note.clone().unwrap_or_default(),
            note_visibility: self.note_visibility,
        })
    }
}

/// The deterministic shared-canon bundle. `content_sha256` covers the
/// canonical JSON of every other field.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct StudioBundle {
    pub format: String,
    pub writer_id: String,
    #[serde(default)]
    pub exported_at: Option<String>,
    #[serde(default)]
    pub entities: Vec<Entity>,
    #[serde(default)]
    pub aliases: Vec<WireAlias>,
    #[serde(default)]
    pub facts: Vec<WireFact>,
    #[serde(default)]
    pub voice_phases: Vec<StudioPhase>,
    #[serde(default)]
    pub plan_nodes: Vec<WireNode>,
    #[serde(default)]
    pub threads: Vec<WireThread>,
    #[serde(default)]
    pub markers: Vec<StudioMarker>,
    pub content_sha256: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct StudioBundleCounts {
    pub entities: usize,
    pub aliases: usize,
    pub facts: usize,
    pub voice_phases: usize,
    pub plan_nodes: usize,
    pub threads: usize,
    pub markers: usize,
}

impl StudioBundleCounts {
    fn of(bundle: &StudioBundle) -> Self {
        Self {
            entities: bundle.entities.len(),
            aliases: bundle.aliases.len(),
            facts: bundle.facts.len(),
            voice_phases: bundle.voice_phases.len(),
            plan_nodes: bundle.plan_nodes.len(),
            threads: bundle.threads.len(),
            markers: bundle.markers.len(),
        }
    }

    fn add_write(&mut self, kind: &str) {
        match kind {
            "entity" => self.entities += 1,
            "alias" => self.aliases += 1,
            "fact" => self.facts += 1,
            "voice_phase" => self.voice_phases += 1,
            "plan_node" => self.plan_nodes += 1,
            "thread" => self.threads += 1,
            "marker" => self.markers += 1,
            _ => {}
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct StudioConflict {
    pub kind: String,
    pub id: String,
    pub resolution: String,
    pub local: Value,
    pub incoming: Value,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct StudioExportReport {
    pub path: String,
    pub writer_id: String,
    pub content_sha256: String,
    pub dry_run: bool,
    pub changed: bool,
    pub counts: StudioBundleCounts,
    pub entities: usize,
    pub aliases: usize,
    pub facts: usize,
    pub voice_phases: usize,
    pub plan_nodes: usize,
    pub threads: usize,
    pub markers: usize,
}

impl StudioExportReport {
    fn new(path: &Path, bundle: &StudioBundle, dry_run: bool, changed: bool) -> Self {
        let counts = StudioBundleCounts::of(bundle);
        Self {
            path: path.display().to_string(),
            writer_id: bundle.writer_id.clone(),
            content_sha256: bundle.content_sha256.clone(),
            dry_run,
            changed,
            entities: counts.entities,
            aliases: counts.aliases,
            facts: counts.facts,
            voice_phases: counts.voice_phases,
            plan_nodes: counts.plan_nodes,
            threads: counts.threads,
            markers: counts.markers,
            counts,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct StudioInspectReport {
    pub format: String,
    pub writer_id: String,
    pub exported_at: Option<String>,
    pub content_sha256: String,
    pub counts: StudioBundleCounts,
    pub entities: usize,
    pub aliases: usize,
    pub facts: usize,
    pub voice_phases: usize,
    pub plan_nodes: usize,
    pub threads: usize,
    pub markers: usize,
}

impl StudioInspectReport {
    fn of(bundle: &StudioBundle) -> Self {
        let counts = StudioBundleCounts::of(bundle);
        Self {
            format: bundle.format.clone(),
            writer_id: bundle.writer_id.clone(),
            exported_at: bundle.exported_at.clone(),
            content_sha256: bundle.content_sha256.clone(),
            entities: counts.entities,
            aliases: counts.aliases,
            facts: counts.facts,
            voice_phases: counts.voice_phases,
            plan_nodes: counts.plan_nodes,
            threads: counts.threads,
            markers: counts.markers,
            counts,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct StudioImportReport {
    pub writer_id: String,
    pub content_sha256: String,
    pub dry_run: bool,
    pub changed: bool,
    pub conflict_policy: ConflictPolicy,
    /// Counts of records in the bundle.
    pub counts: StudioBundleCounts,
    /// Records actually inserted or updated (zero on an idempotent repeat).
    pub imported: StudioBundleCounts,
    pub writes: usize,
    /// Records skipped because a referenced local row (chunk/parent) is
    /// not present in this writer's database.
    pub skipped: usize,
    pub conflicts: Vec<StudioConflict>,
    // Direct mirrors of `imported`, convenient for callers.
    pub entities: usize,
    pub aliases: usize,
    pub facts: usize,
    pub voice_phases: usize,
    pub plan_nodes: usize,
    pub threads: usize,
    pub markers: usize,
}

impl StudioImportReport {
    fn new(bundle: &StudioBundle, policy: ConflictPolicy, dry_run: bool) -> Self {
        let counts = StudioBundleCounts::of(bundle);
        Self {
            writer_id: bundle.writer_id.clone(),
            content_sha256: bundle.content_sha256.clone(),
            dry_run,
            changed: false,
            conflict_policy: policy,
            counts,
            imported: StudioBundleCounts::default(),
            writes: 0,
            skipped: 0,
            conflicts: Vec::new(),
            entities: 0,
            aliases: 0,
            facts: 0,
            voice_phases: 0,
            plan_nodes: 0,
            threads: 0,
            markers: 0,
        }
    }

    fn note_write(&mut self, kind: &str) {
        self.changed = true;
        self.writes += 1;
        self.imported.add_write(kind);
        match kind {
            "entity" => self.entities += 1,
            "alias" => self.aliases += 1,
            "fact" => self.facts += 1,
            "voice_phase" => self.voice_phases += 1,
            "plan_node" => self.plan_nodes += 1,
            "thread" => self.threads += 1,
            "marker" => self.markers += 1,
            _ => {}
        }
    }
}

fn shared_entity(entity: &Entity) -> Entity {
    Entity {
        id: entity.id.clone(),
        kind: entity.kind,
        canonical: entity.canonical.clone(),
        notes: String::new(),
    }
}

fn shared_fact(fact: &WireFact) -> WireFact {
    let mut fact = fact.clone();
    fact.note.clear();
    fact
}

fn shared_node(node: &WireNode) -> WireNode {
    let mut node = node.clone();
    node.summary.clear();
    node
}

fn shared_thread(thread: &WireThread) -> WireThread {
    let mut thread = thread.clone();
    thread.notes.clear();
    thread
}

fn local_thread(thread: &Thread) -> WireThread {
    shared_thread(&WireThread::from_model(thread))
}

fn local_marker(marker: &Marker) -> StudioMarker {
    StudioMarker::from_model(marker)
}

fn local_phase(phase: &VoicePhase) -> StudioPhase {
    StudioPhase::from_model(phase)
}

fn collect_bundle(store: &Store, writer_id: &str) -> Result<StudioBundle> {
    let mut entities: Vec<Entity> = store
        .entities(&Scope::Author, None)?
        .iter()
        .map(shared_entity)
        .collect();
    entities.sort_by(|a, b| a.id.cmp(&b.id));

    let mut aliases: Vec<WireAlias> = store
        .aliases(&Scope::Author, None)?
        .iter()
        .map(WireAlias::from_model)
        .collect();
    aliases.sort_by(|a, b| a.id.cmp(&b.id));

    let mut facts: Vec<WireFact> = store
        .facts(&Scope::Author, None, None)?
        .iter()
        .map(WireFact::from_model)
        .map(|fact| shared_fact(&fact))
        .collect();
    facts.sort_by(|a, b| a.id.cmp(&b.id));

    let mut voice_phases: Vec<StudioPhase> = store
        .phases(&Scope::Author, None)?
        .iter()
        .map(local_phase)
        .collect();
    voice_phases.sort_by(|a, b| a.id.cmp(&b.id));

    let mut plan_nodes: Vec<WireNode> = store
        .nodes(&Scope::Author, None)?
        .iter()
        .map(WireNode::from_model)
        .map(|node| shared_node(&node))
        .collect();
    plan_nodes.sort_by(|a, b| a.id.cmp(&b.id));

    // Bunnies are unplaced private ideas, not shared canon: like other
    // non-Author exports, a studio bundle leaves them in the writer's DB.
    let mut threads: Vec<WireThread> = store
        .threads(&Scope::Author, true)?
        .iter()
        .filter(|thread| thread.status != ThreadStatus::Bunny)
        .map(local_thread)
        .collect();
    threads.sort_by(|a, b| a.id.cmp(&b.id));

    let mut markers: Vec<StudioMarker> = store
        .markers(&Scope::Author, None)?
        .iter()
        .map(local_marker)
        .collect();
    markers.sort_by(|a, b| a.id.cmp(&b.id));

    Ok(StudioBundle {
        format: STUDIO_BUNDLE_FORMAT.to_string(),
        writer_id: writer_id.to_string(),
        exported_at: None,
        entities,
        aliases,
        facts,
        voice_phases,
        plan_nodes,
        threads,
        markers,
        content_sha256: String::new(),
    })
}

fn canonical_content_bytes(bundle: &StudioBundle) -> Result<Vec<u8>> {
    let mut value = serde_json::to_value(bundle)?;
    if let Some(object) = value.as_object_mut() {
        object.remove("content_sha256");
    }
    Ok(serde_json::to_vec(&value)?)
}

fn seal(mut bundle: StudioBundle) -> Result<StudioBundle> {
    bundle.content_sha256 = sha256_hex(&canonical_content_bytes(&bundle)?);
    Ok(bundle)
}

fn validate(bundle: &StudioBundle) -> Result<()> {
    if bundle.format != STUDIO_BUNDLE_FORMAT {
        bail!(
            "not a {STUDIO_BUNDLE_FORMAT} bundle (found {:?})",
            bundle.format
        );
    }
    if bundle.writer_id.trim().is_empty() {
        bail!("studio bundle has no writer_id");
    }
    let expected = sha256_hex(&canonical_content_bytes(bundle)?);
    if !constant_time_eq(expected.as_bytes(), bundle.content_sha256.as_bytes()) {
        bail!("studio bundle content_sha256 does not match its contents (tampered or corrupt)");
    }
    Ok(())
}

fn constant_time_eq(a: &[u8], b: &[u8]) -> bool {
    if a.len() != b.len() {
        return false;
    }
    let mut diff = 0u8;
    for (left, right) in a.iter().zip(b.iter()) {
        diff |= left ^ right;
    }
    diff == 0
}

fn same_value<T: Serialize>(left: &T, right: &T) -> bool {
    serde_json::to_value(left).ok() == serde_json::to_value(right).ok()
}

fn same_entity(left: &Entity, right: &Entity) -> bool {
    left.id == right.id
        && left.kind == right.kind
        && left.canonical == right.canonical
        && left.notes == right.notes
}

fn read_bundle(path: &Path) -> Result<StudioBundle> {
    let bytes =
        std::fs::read(path).with_context(|| format!("reading studio bundle {}", path.display()))?;
    let bundle: StudioBundle = serde_json::from_slice(&bytes)
        .with_context(|| format!("parsing studio bundle {}", path.display()))?;
    validate(&bundle)?;
    Ok(bundle)
}

fn write_fresh_file(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    let mut file = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(path)?;
    if let Err(error) = file.write_all(bytes).and_then(|()| file.sync_all()) {
        drop(file);
        let _ = std::fs::remove_file(path);
        return Err(error);
    }
    Ok(())
}

fn refuse_different_bytes(path: &Path, bytes: &[u8]) -> Result<()> {
    match std::fs::read(path) {
        Ok(existing) if existing != bytes => bail!(
            "{} already exists with different content; refusing to overwrite it",
            path.display()
        ),
        Ok(_) => Ok(()),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => bail!(
            "{} disappeared while the bundle was being written; retry the export",
            path.display()
        ),
        Err(error) => Err(error).with_context(|| format!("reading destination {}", path.display())),
    }
}

fn write_new_file(path: &Path, bytes: &[u8]) -> Result<()> {
    if let Some(parent) = path.parent().filter(|p| !p.as_os_str().is_empty()) {
        std::fs::create_dir_all(parent)
            .with_context(|| format!("creating {}", parent.display()))?;
    }
    let file_name = path
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_else(|| "studio-bundle.json".to_string());
    static TMP_SEQ: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let seq = TMP_SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let tmp = path.with_file_name(format!(".{file_name}.tmp-{}-{seq}", std::process::id()));
    write_fresh_file(&tmp, bytes)
        .with_context(|| format!("creating temporary bundle for {}", path.display()))?;

    match std::fs::hard_link(&tmp, path) {
        Ok(()) => {
            let _ = std::fs::remove_file(&tmp);
            Ok(())
        }
        Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {
            let _ = std::fs::remove_file(&tmp);
            refuse_different_bytes(path, bytes)
        }
        Err(_) => {
            let _ = std::fs::remove_file(&tmp);
            match write_fresh_file(path, bytes) {
                Ok(()) => Ok(()),
                Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {
                    refuse_different_bytes(path, bytes)
                }
                Err(error) => {
                    Err(error).with_context(|| format!("writing studio bundle {}", path.display()))
                }
            }
        }
    }
}

/// Export the shared canon of `store` into a deterministic bundle.
///
/// The notebook table is never read. `dry_run` reports what would be
/// written without creating a file. An existing identical bundle is a
/// no-op; an existing different file is refused, never overwritten.
pub fn export_studio_bundle(
    store: &Store,
    out_path: &Path,
    writer_id: &str,
    dry_run: bool,
) -> Result<StudioExportReport> {
    if writer_id.trim().is_empty() {
        bail!("writer_id must not be empty");
    }
    if out_path.is_dir() {
        bail!("{} is a directory, not a bundle file", out_path.display());
    }
    let bundle = seal(collect_bundle(store, writer_id.trim())?)?;
    let mut value = serde_json::to_value(&bundle)?;
    if let Some(object) = value.as_object_mut() {
        // Keep the hash in the file, but serialize the same canonical map.
        object.insert(
            "content_sha256".to_string(),
            Value::String(bundle.content_sha256.clone()),
        );
    }
    let mut bytes = serde_json::to_vec_pretty(&value)?;
    bytes.push(b'\n');

    let existing = match std::fs::read(out_path) {
        Ok(existing) => Some(existing),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => None,
        Err(error) => {
            return Err(error)
                .with_context(|| format!("reading destination {}", out_path.display()))
        }
    };
    let changed = match existing.as_deref() {
        Some(existing) if existing != bytes.as_slice() => {
            bail!(
                "{} already exists with different content; refusing to overwrite it",
                out_path.display()
            )
        }
        Some(_) => false,
        None => true,
    };
    if changed && !dry_run {
        write_new_file(out_path, &bytes)?;
    }
    Ok(StudioExportReport::new(out_path, &bundle, dry_run, changed))
}

/// Validate a bundle and report its shared record counts without opening a
/// store. A bad format or checksum is refused.
pub fn inspect_studio_bundle(bundle_path: &Path) -> Result<StudioInspectReport> {
    let bundle = read_bundle(bundle_path)?;
    Ok(StudioInspectReport::of(&bundle))
}

fn conflict(
    report: &mut StudioImportReport,
    kind: &str,
    id: &str,
    resolution: &str,
    local: Value,
    incoming: Value,
) {
    report.conflicts.push(StudioConflict {
        kind: kind.to_string(),
        id: id.to_string(),
        resolution: resolution.to_string(),
        local,
        incoming,
    });
}

fn conflict_digest(
    bundle: &StudioBundle,
    kind: &str,
    id: &str,
    local: &Value,
    incoming: &Value,
) -> String {
    let material = serde_json::to_vec(&(kind, id, local, incoming, &bundle.content_sha256))
        .unwrap_or_default();
    sha256_hex(&material)
}

fn surface_conflict(
    store: &Store,
    bundle: &StudioBundle,
    kind: &str,
    id: &str,
    local: &Value,
    incoming: &Value,
    report: &mut StudioImportReport,
) -> Result<()> {
    let digest = conflict_digest(bundle, kind, id, local, incoming);
    let proposal_id = ProposalId::from_string(format!("studio_conflict_{}", &digest[..32]));
    let already = store
        .proposals(None, Some(STUDIO_CONFLICT_KIND))?
        .into_iter()
        .any(|(existing, _, _, _)| existing == proposal_id);
    if already {
        return Ok(());
    }
    let mut payload = json!({
        "kind": kind,
        "id": id,
        "local": local,
        "incoming": incoming,
        "writer_id": bundle.writer_id,
        "content_sha256": bundle.content_sha256,
    });
    if kind == "fact" {
        payload["fact_id"] = json!(id);
    }
    store.upsert_proposal_record(&ProposalRecord {
        id: proposal_id,
        kind: STUDIO_CONFLICT_KIND.to_string(),
        payload,
        status: ProposalStatus::Pending,
        rank: 0.5,
        created_at: bundle.exported_at.clone().unwrap_or_default(),
    })?;
    report.note_write("conflict");
    Ok(())
}

fn skip_conflict(
    store: &Store,
    bundle: &StudioBundle,
    policy: ConflictPolicy,
    report: &mut StudioImportReport,
    conflict: StudioConflict,
) -> Result<()> {
    if policy == ConflictPolicy::FlagReview {
        surface_conflict(
            store,
            bundle,
            &conflict.kind,
            &conflict.id,
            &conflict.local,
            &conflict.incoming,
            report,
        )?;
    }
    report.skipped += 1;
    report.conflicts.push(conflict);
    Ok(())
}

fn insert_plan_node(
    store: &Store,
    bundle: &StudioBundle,
    policy: ConflictPolicy,
    report: &mut StudioImportReport,
    incoming: &WireNode,
    model: PlanNode,
    local: Option<&WireNode>,
) -> Result<bool> {
    match store.insert_node(&model) {
        Ok(()) => Ok(true),
        Err(byron_core::Error::Invariant(message))
            if message.contains("span")
                || message.contains("parent")
                || message.contains("child") =>
        {
            let parent = incoming
                .parent
                .as_deref()
                .map(NodeId::from_string)
                .map(|id| store.node(&id))
                .transpose()?
                .flatten();
            let mut local_value = json!({
                "parent": incoming.parent,
                "reason": message,
            });
            if let Some(parent) = &parent {
                local_value["parent_label"] = json!(parent.label);
                local_value["parent_span_from"] = json!(pos_to_string(&parent.span.0));
                local_value["parent_span_until"] = json!(parent.span.1.as_ref().map(pos_to_string));
            }
            if let Some(local) = local {
                local_value["local"] = serde_json::to_value(local)?;
            }
            let incoming_value = serde_json::to_value(shared_node(incoming))?;
            skip_conflict(
                store,
                bundle,
                policy,
                report,
                StudioConflict {
                    kind: "plan_node".to_string(),
                    id: incoming.id.clone(),
                    resolution: "skipped_parent_span".to_string(),
                    local: local_value,
                    incoming: incoming_value,
                },
            )?;
            Ok(false)
        }
        Err(byron_core::Error::NotFound(message)) => {
            let local_value = json!({
                "parent": incoming.parent,
                "reason": message,
            });
            let incoming_value = serde_json::to_value(shared_node(incoming))?;
            skip_conflict(
                store,
                bundle,
                policy,
                report,
                StudioConflict {
                    kind: "plan_node".to_string(),
                    id: incoming.id.clone(),
                    resolution: "skipped_missing_parent".to_string(),
                    local: local_value,
                    incoming: incoming_value,
                },
            )?;
            Ok(false)
        }
        Err(error) => Err(error.into()),
    }
}

type RetainedPhase = (
    StudioPhase,
    byron_core::Position,
    Option<byron_core::Position>,
);

fn phase_intervals_overlap(
    a_from: &byron_core::Position,
    a_until: &Option<byron_core::Position>,
    b_from: &byron_core::Position,
    b_until: &Option<byron_core::Position>,
) -> bool {
    let a_before_b_end = match a_until {
        None => true,
        Some(end) => b_from < end,
    };
    let b_before_a_end = match b_until {
        None => true,
        Some(end) => a_from < end,
    };
    a_before_b_end && b_before_a_end
}

fn overlapping_phase<'a>(
    retained: &'a BTreeMap<String, RetainedPhase>,
    incoming: &StudioPhase,
    from: &byron_core::Position,
    until: &Option<byron_core::Position>,
) -> Option<&'a StudioPhase> {
    retained
        .values()
        .find_map(|(phase, local_from, local_until)| {
            (phase.id != incoming.id
                && phase.entity == incoming.entity
                && phase_intervals_overlap(from, until, local_from, local_until))
            .then_some(phase)
        })
}

fn apply_import(
    store: &Store,
    bundle: &StudioBundle,
    policy: ConflictPolicy,
    report: &mut StudioImportReport,
) -> Result<()> {
    let local_entities: BTreeMap<String, Entity> = store
        .entities(&Scope::Author, None)?
        .into_iter()
        .map(|entity| (entity.id.as_str().to_string(), entity))
        .collect();
    for incoming in &bundle.entities {
        let id = incoming.id.as_str().to_string();
        match local_entities.get(&id) {
            None => {
                store.upsert_entity(incoming)?;
                report.note_write("entity");
            }
            Some(local) if same_entity(&shared_entity(local), &shared_entity(incoming)) => {}
            Some(local) => {
                let local_value = serde_json::to_value(shared_entity(local))?;
                let incoming_value = serde_json::to_value(shared_entity(incoming))?;
                let take = policy == ConflictPolicy::TakeIncoming;
                conflict(
                    report,
                    "entity",
                    &id,
                    if take { "incoming_taken" } else { "local_kept" },
                    local_value.clone(),
                    incoming_value.clone(),
                );
                if policy == ConflictPolicy::FlagReview {
                    surface_conflict(
                        store,
                        bundle,
                        "entity",
                        &id,
                        &local_value,
                        &incoming_value,
                        report,
                    )?;
                }
                if take {
                    let mut merged = incoming.clone();
                    merged.notes = local.notes.clone();
                    store.upsert_entity(&merged)?;
                    report.note_write("entity");
                }
            }
        }
    }

    let local_aliases: BTreeMap<String, WireAlias> = store
        .aliases(&Scope::Author, None)?
        .iter()
        .map(WireAlias::from_model)
        .map(|alias| (alias.id.clone(), alias))
        .collect();
    for incoming in &bundle.aliases {
        match local_aliases.get(&incoming.id) {
            None => {
                store.upsert_alias(&incoming.to_model()?)?;
                report.note_write("alias");
            }
            Some(local) if same_value(local, incoming) => {}
            Some(local) => {
                let local_value = serde_json::to_value(local)?;
                let incoming_value = serde_json::to_value(incoming)?;
                let take = policy == ConflictPolicy::TakeIncoming;
                conflict(
                    report,
                    "alias",
                    &incoming.id,
                    if take { "incoming_taken" } else { "local_kept" },
                    local_value.clone(),
                    incoming_value.clone(),
                );
                if policy == ConflictPolicy::FlagReview {
                    surface_conflict(
                        store,
                        bundle,
                        "alias",
                        &incoming.id,
                        &local_value,
                        &incoming_value,
                        report,
                    )?;
                }
                if take {
                    store.upsert_alias(&incoming.to_model()?)?;
                    report.note_write("alias");
                }
            }
        }
    }

    let local_facts: BTreeMap<String, WireFact> = store
        .facts(&Scope::Author, None, None)?
        .iter()
        .map(WireFact::from_model)
        .map(|fact| (fact.id.clone(), shared_fact(&fact)))
        .collect();
    for incoming in &bundle.facts {
        match local_facts.get(&incoming.id) {
            None => {
                store.insert_fact(&incoming.to_model()?)?;
                report.note_write("fact");
            }
            Some(local) if same_value(local, &shared_fact(incoming)) => {}
            Some(local) => {
                let local_value = serde_json::to_value(local)?;
                let incoming_value = serde_json::to_value(shared_fact(incoming))?;
                let take = policy == ConflictPolicy::TakeIncoming;
                conflict(
                    report,
                    "fact",
                    &incoming.id,
                    if take { "incoming_taken" } else { "local_kept" },
                    local_value.clone(),
                    incoming_value.clone(),
                );
                if policy == ConflictPolicy::FlagReview {
                    surface_conflict(
                        store,
                        bundle,
                        "fact",
                        &incoming.id,
                        &local_value,
                        &incoming_value,
                        report,
                    )?;
                }
                if take {
                    let mut model = incoming.to_model()?;
                    let local_model =
                        store.fact(&FactId::from_string(incoming.id.clone()), &Scope::Author)?;
                    if let Some(local_model) = local_model {
                        model.note = local_model.note;
                    }
                    store.insert_fact(&model)?;
                    report.note_write("fact");
                }
            }
        }
    }

    let local_phases: BTreeMap<String, StudioPhase> = store
        .phases(&Scope::Author, None)?
        .iter()
        .map(local_phase)
        .map(|phase| (phase.id.clone(), phase))
        .collect();
    let mut retained_phases: BTreeMap<String, RetainedPhase> = BTreeMap::new();
    for phase in local_phases.values() {
        retained_phases.insert(
            phase.id.clone(),
            (
                phase.clone(),
                pos_from_string(&phase.from)?,
                phase.until.as_deref().map(pos_from_string).transpose()?,
            ),
        );
    }
    let mut incoming_phases: Vec<&StudioPhase> = bundle.voice_phases.iter().collect();
    incoming_phases.sort_by_key(|phase| !local_phases.contains_key(&phase.id));
    for incoming in incoming_phases {
        let incoming_model = incoming.to_model()?;
        let incoming_from = pos_from_string(&incoming.from)?;
        let incoming_until = incoming.until.as_deref().map(pos_from_string).transpose()?;
        let overlapping =
            overlapping_phase(&retained_phases, incoming, &incoming_from, &incoming_until).cloned();
        match local_phases.get(&incoming.id) {
            None => {
                if let Some(local_overlap) = overlapping {
                    skip_conflict(
                        store,
                        bundle,
                        policy,
                        report,
                        StudioConflict {
                            kind: "voice_phase".to_string(),
                            id: incoming.id.clone(),
                            resolution: "skipped_overlap".to_string(),
                            local: serde_json::to_value(local_overlap)?,
                            incoming: serde_json::to_value(incoming)?,
                        },
                    )?;
                    continue;
                }
                store.upsert_phase(&incoming_model)?;
                retained_phases.insert(
                    incoming.id.clone(),
                    (incoming.clone(), incoming_from, incoming_until),
                );
                report.note_write("voice_phase");
            }
            Some(local) if same_value(local, incoming) => {}
            Some(local) => {
                let local_value = serde_json::to_value(local)?;
                let incoming_value = serde_json::to_value(incoming)?;
                let take = policy == ConflictPolicy::TakeIncoming;
                if take {
                    if let Some(local_overlap) = overlapping {
                        skip_conflict(
                            store,
                            bundle,
                            policy,
                            report,
                            StudioConflict {
                                kind: "voice_phase".to_string(),
                                id: incoming.id.clone(),
                                resolution: "skipped_overlap".to_string(),
                                local: serde_json::to_value(local_overlap)?,
                                incoming: incoming_value,
                            },
                        )?;
                        continue;
                    }
                    conflict(
                        report,
                        "voice_phase",
                        &incoming.id,
                        "incoming_taken",
                        local_value,
                        incoming_value,
                    );
                    store.upsert_phase(&incoming_model)?;
                    retained_phases.insert(
                        incoming.id.clone(),
                        (incoming.clone(), incoming_from, incoming_until),
                    );
                    report.note_write("voice_phase");
                } else {
                    conflict(
                        report,
                        "voice_phase",
                        &incoming.id,
                        "local_kept",
                        local_value.clone(),
                        incoming_value.clone(),
                    );
                    if policy == ConflictPolicy::FlagReview {
                        surface_conflict(
                            store,
                            bundle,
                            "voice_phase",
                            &incoming.id,
                            &local_value,
                            &incoming_value,
                            report,
                        )?;
                    }
                }
            }
        }
    }

    let local_threads: BTreeMap<String, WireThread> = store
        .threads(&Scope::Author, true)?
        .iter()
        .map(local_thread)
        .map(|thread| (thread.id.clone(), thread))
        .collect();
    for incoming in &bundle.threads {
        match local_threads.get(&incoming.id) {
            None => {
                store.upsert_thread(&incoming.to_model()?)?;
                report.note_write("thread");
            }
            Some(local) if same_value(local, &shared_thread(incoming)) => {}
            Some(local) => {
                let local_value = serde_json::to_value(local)?;
                let incoming_value = serde_json::to_value(shared_thread(incoming))?;
                let take = policy == ConflictPolicy::TakeIncoming;
                conflict(
                    report,
                    "thread",
                    &incoming.id,
                    if take { "incoming_taken" } else { "local_kept" },
                    local_value.clone(),
                    incoming_value.clone(),
                );
                if policy == ConflictPolicy::FlagReview {
                    surface_conflict(
                        store,
                        bundle,
                        "thread",
                        &incoming.id,
                        &local_value,
                        &incoming_value,
                        report,
                    )?;
                }
                if take {
                    let mut model = incoming.to_model()?;
                    let local_model = store
                        .threads(&Scope::Author, true)?
                        .into_iter()
                        .find(|thread| thread.id.as_str() == incoming.id);
                    if let Some(local_model) = local_model {
                        model.notes = local_model.notes;
                    }
                    store.upsert_thread(&model)?;
                    report.note_write("thread");
                }
            }
        }
    }

    // Plan nodes need parents first; bundle arrays are id-sorted, so compute
    // a topological order for insertion without changing the file format.
    let node_map: BTreeMap<String, WireNode> = bundle
        .plan_nodes
        .iter()
        .map(|node| (node.id.clone(), node.clone()))
        .collect();
    fn depth(id: &str, map: &BTreeMap<String, WireNode>, seen: &mut HashSet<String>) -> usize {
        if !seen.insert(id.to_string()) {
            return 0;
        }
        match map.get(id).and_then(|node| node.parent.as_deref()) {
            Some(parent) if map.contains_key(parent) => 1 + depth(parent, map, seen),
            _ => 0,
        }
    }
    let mut ordered_nodes = bundle.plan_nodes.clone();
    ordered_nodes.sort_by_key(|node| {
        let mut seen = HashSet::new();
        (depth(&node.id, &node_map, &mut seen), node.id.clone())
    });
    let local_nodes: BTreeMap<String, WireNode> = store
        .nodes(&Scope::Author, None)?
        .iter()
        .map(WireNode::from_model)
        .map(|node| (node.id.clone(), shared_node(&node)))
        .collect();
    for incoming in &ordered_nodes {
        match local_nodes.get(&incoming.id) {
            None => {
                if let Some(parent) = &incoming.parent {
                    if store.node(&NodeId::from_string(parent.clone()))?.is_none() {
                        report.skipped += 1;
                        continue;
                    }
                }
                let model = incoming.to_model()?;
                if insert_plan_node(store, bundle, policy, report, incoming, model, None)? {
                    report.note_write("plan_node");
                }
            }
            Some(local) if same_value(local, &shared_node(incoming)) => {}
            Some(local) => {
                let local_value = serde_json::to_value(local)?;
                let incoming_value = serde_json::to_value(shared_node(incoming))?;
                let take = policy == ConflictPolicy::TakeIncoming;
                if take {
                    let mut model = incoming.to_model()?;
                    let local_model = store.node(&NodeId::from_string(incoming.id.clone()))?;
                    if let Some(local_model) = local_model {
                        model.summary = local_model.summary;
                    }
                    if insert_plan_node(
                        store,
                        bundle,
                        policy,
                        report,
                        incoming,
                        model,
                        Some(local),
                    )? {
                        conflict(
                            report,
                            "plan_node",
                            &incoming.id,
                            "incoming_taken",
                            local_value,
                            incoming_value,
                        );
                        report.note_write("plan_node");
                    }
                } else {
                    conflict(
                        report,
                        "plan_node",
                        &incoming.id,
                        "local_kept",
                        local_value.clone(),
                        incoming_value.clone(),
                    );
                    if policy == ConflictPolicy::FlagReview {
                        surface_conflict(
                            store,
                            bundle,
                            "plan_node",
                            &incoming.id,
                            &local_value,
                            &incoming_value,
                            report,
                        )?;
                    }
                }
            }
        }
    }

    let local_markers: BTreeMap<String, StudioMarker> = store
        .markers(&Scope::Author, None)?
        .iter()
        .map(local_marker)
        .map(|marker| (marker.id.clone(), marker))
        .collect();
    for incoming in &bundle.markers {
        let shared_incoming = StudioMarker {
            note: if incoming.note_visibility == NoteVisibility::Author {
                None
            } else {
                incoming.note.clone()
            },
            ..incoming.clone()
        };
        match local_markers.get(&incoming.id) {
            None => {
                if store
                    .chunk(&byron_core::ChunkId::from_string(incoming.chunk.clone()))?
                    .is_none()
                {
                    report.skipped += 1;
                    continue;
                }
                store.insert_marker(&shared_incoming.to_model()?)?;
                report.note_write("marker");
            }
            Some(local) if local == &shared_incoming => {}
            Some(local) => {
                let local_value = serde_json::to_value(local)?;
                let incoming_value = serde_json::to_value(&shared_incoming)?;
                let take = policy == ConflictPolicy::TakeIncoming;
                let local_model = if take {
                    store.marker(&byron_core::MarkerId::from_string(incoming.id.clone()))?
                } else {
                    None
                };
                let protected_author_note = local_model.as_ref().filter(|marker| {
                    marker.note_visibility == NoteVisibility::Author && !marker.note.is_empty()
                });
                let note_collision =
                    take && protected_author_note.is_some() && shared_incoming.note.is_some();
                if take
                    && store
                        .chunk(&byron_core::ChunkId::from_string(incoming.chunk.clone()))?
                        .is_none()
                {
                    skip_conflict(
                        store,
                        bundle,
                        policy,
                        report,
                        StudioConflict {
                            kind: "marker".to_string(),
                            id: incoming.id.clone(),
                            resolution: "skipped_missing_chunk".to_string(),
                            local: local_value,
                            incoming: incoming_value,
                        },
                    )?;
                    continue;
                }
                conflict(
                    report,
                    "marker",
                    &incoming.id,
                    if note_collision {
                        "local_author_note_kept"
                    } else if take {
                        "incoming_taken"
                    } else {
                        "local_kept"
                    },
                    local_value.clone(),
                    incoming_value.clone(),
                );
                if policy == ConflictPolicy::FlagReview || note_collision {
                    surface_conflict(
                        store,
                        bundle,
                        "marker",
                        &incoming.id,
                        &local_value,
                        &incoming_value,
                        report,
                    )?;
                }
                if take {
                    let mut model = shared_incoming.to_model()?;
                    if let Some(local_model) = local_model {
                        if local_model.note_visibility == NoteVisibility::Author
                            && !local_model.note.is_empty()
                        {
                            model.note = local_model.note;
                            model.note_visibility = NoteVisibility::Author;
                        } else if shared_incoming.note.is_none() {
                            model.note = local_model.note;
                        }
                    }
                    store.insert_marker(&model)?;
                    report.note_write("marker");
                }
            }
        }
    }

    Ok(())
}

/// Merge a verified bundle into `store`.
///
/// `FlagReview` (the default) never overwrites a conflicting local record;
/// it records the conflict and surfaces it in the Unified Queue. `KeepLocal`
/// also preserves local data, while `TakeIncoming` updates shared fields but
/// still preserves private local-only notes/summaries. The whole merge is
/// one transaction, and `dry_run` rolls it back before returning the report.
pub fn import_studio_bundle(
    store: &Store,
    bundle_path: &Path,
    conflict_policy: ConflictPolicy,
    dry_run: bool,
) -> Result<StudioImportReport> {
    let bundle = read_bundle(bundle_path)?;
    let mut report = StudioImportReport::new(&bundle, conflict_policy, dry_run);
    let result = store.atomic(|store| {
        apply_import(store, &bundle, conflict_policy, &mut report)
            .map_err(|error| byron_core::Error::Other(format!("{error:#}")))?;
        if dry_run {
            return Err(byron_core::Error::Other(DRY_RUN_ROLLBACK.to_string()));
        }
        Ok(())
    });
    match result {
        Ok(()) => Ok(report),
        Err(byron_core::Error::Other(message)) if message == DRY_RUN_ROLLBACK => Ok(report),
        Err(error) => Err(anyhow::anyhow!(error.to_string())),
    }
}

// ---------------------------------------------------------------------------
// Minimal dependency-free SHA-256 (FIPS 180-4). Kept local so the bundle
// format needs no new crate.

const K: [u32; 64] = [
    0x428a2f98, 0x71374491, 0xb5c0fbcf, 0xe9b5dba5, 0x3956c25b, 0x59f111f1, 0x923f82a4, 0xab1c5ed5,
    0xd807aa98, 0x12835b01, 0x243185be, 0x550c7dc3, 0x72be5d74, 0x80deb1fe, 0x9bdc06a7, 0xc19bf174,
    0xe49b69c1, 0xefbe4786, 0x0fc19dc6, 0x240ca1cc, 0x2de92c6f, 0x4a7484aa, 0x5cb0a9dc, 0x76f988da,
    0x983e5152, 0xa831c66d, 0xb00327c8, 0xbf597fc7, 0xc6e00bf3, 0xd5a79147, 0x06ca6351, 0x14292967,
    0x27b70a85, 0x2e1b2138, 0x4d2c6dfc, 0x53380d13, 0x650a7354, 0x766a0abb, 0x81c2c92e, 0x92722c85,
    0xa2bfe8a1, 0xa81a664b, 0xc24b8b70, 0xc76c51a3, 0xd192e819, 0xd6990624, 0xf40e3585, 0x106aa070,
    0x19a4c116, 0x1e376c08, 0x2748774c, 0x34b0bcb5, 0x391c0cb3, 0x4ed8aa4a, 0x5b9cca4f, 0x682e6ff3,
    0x748f82ee, 0x78a5636f, 0x84c87814, 0x8cc70208, 0x90befffa, 0xa4506ceb, 0xbef9a3f7, 0xc67178f2,
];

fn sha256_hex(data: &[u8]) -> String {
    let mut hash: [u32; 8] = [
        0x6a09e667, 0xbb67ae85, 0x3c6ef372, 0xa54ff53a, 0x510e527f, 0x9b05688c, 0x1f83d9ab,
        0x5be0cd19,
    ];
    let bit_len = (data.len() as u64).wrapping_mul(8);
    let mut padded = data.to_vec();
    padded.push(0x80);
    while padded.len() % 64 != 56 {
        padded.push(0);
    }
    padded.extend_from_slice(&bit_len.to_be_bytes());

    for chunk_start in (0..padded.len()).step_by(64) {
        let chunk = &padded[chunk_start..chunk_start + 64];
        let mut w = [0u32; 64];
        for index in 0..16 {
            let word = &chunk[index * 4..index * 4 + 4];
            w[index] = u32::from_be_bytes([word[0], word[1], word[2], word[3]]);
        }
        for index in 16..64 {
            let s0 = w[index - 15].rotate_right(7)
                ^ w[index - 15].rotate_right(18)
                ^ (w[index - 15] >> 3);
            let s1 = w[index - 2].rotate_right(17)
                ^ w[index - 2].rotate_right(19)
                ^ (w[index - 2] >> 10);
            w[index] = w[index - 16]
                .wrapping_add(s0)
                .wrapping_add(w[index - 7])
                .wrapping_add(s1);
        }
        let (mut a, mut b, mut c, mut d, mut e, mut f, mut g, mut h) = (
            hash[0], hash[1], hash[2], hash[3], hash[4], hash[5], hash[6], hash[7],
        );
        for index in 0..64 {
            let s1 = e.rotate_right(6) ^ e.rotate_right(11) ^ e.rotate_right(25);
            let ch = (e & f) ^ ((!e) & g);
            let temp1 = h
                .wrapping_add(s1)
                .wrapping_add(ch)
                .wrapping_add(K[index])
                .wrapping_add(w[index]);
            let s0 = a.rotate_right(2) ^ a.rotate_right(13) ^ a.rotate_right(22);
            let maj = (a & b) ^ (a & c) ^ (b & c);
            let temp2 = s0.wrapping_add(maj);
            h = g;
            g = f;
            f = e;
            e = d.wrapping_add(temp1);
            d = c;
            c = b;
            b = a;
            a = temp1.wrapping_add(temp2);
        }
        hash[0] = hash[0].wrapping_add(a);
        hash[1] = hash[1].wrapping_add(b);
        hash[2] = hash[2].wrapping_add(c);
        hash[3] = hash[3].wrapping_add(d);
        hash[4] = hash[4].wrapping_add(e);
        hash[5] = hash[5].wrapping_add(f);
        hash[6] = hash[6].wrapping_add(g);
        hash[7] = hash[7].wrapping_add(h);
    }

    hash.iter().map(|word| format!("{word:08x}")).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sha256_matches_standard_vectors() {
        assert_eq!(
            sha256_hex(b""),
            "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"
        );
        assert_eq!(
            sha256_hex(b"abc"),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
        assert_eq!(
            sha256_hex(b"The quick brown fox jumps over the lazy dog"),
            "d7a8fbb307d7809469ca9abcb0082e4f8d5651e46d3cdb762d02d0bf37c9e592"
        );
    }
}
