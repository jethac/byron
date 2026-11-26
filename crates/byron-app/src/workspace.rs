//! The workspace model: the open project's snapshot and the Desk's editor
//! state, as plain Rust a shell binds its widgets to.
//!
//! This is the native replacement for the former React app's `projectStore` and
//! `editorStore`. The rules are the same ones those stores enforced:
//!
//! * The draft is authoritative until a save succeeds. A failed save keeps
//!   the text, surfaces the error and can be retried.
//! * Nothing that would drop unsaved prose happens silently: opening
//!   another scene, forking, closing the project and closing the window all
//!   ask [`Workspace::is_dirty`] first, and a blocked scene switch waits in
//!   [`Desk::pending_navigation`] for an explicit decision.
//! * Every edit is journaled to the durable draft journal, so unsaved prose
//!   survives a crash. A confirmed save removes only an entry that holds
//!   exactly the saved text; a failed save removes nothing; an explicit
//!   discard removes exactly the entry the author decided about. A journal
//!   failure is surfaced and never blocks editing.
//!
//! What is different from the React stores, and why it is safe: calls into
//! the backend are direct and synchronous here. There is no save "in
//! flight", so there is no coalescing of overlapping saves, no late
//! completion that could land on another scene or project, and no session
//! epoch to tell old completions from new ones. The store's machinery for
//! those races has no counterpart because the races cannot happen. The
//! journal's compare-and-swap is kept: every write reads the entry's
//! current generation first, so a second Byron process on the same project
//! still cannot be overwritten blindly.

use byron_studio::journal::DraftRecord;
use byron_studio::{ProjectSnapshot, SceneView};

use crate::recovery::{self, DraftJournalState};
use crate::session::{self, StudioState};

/// Whether the editor holds prose the backend has not confirmed.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum SaveState {
    /// The draft equals the last confirmed text.
    #[default]
    Clean,
    /// The draft differs from the last confirmed text.
    Dirty,
    /// The last save failed; the draft is kept and the error is shown.
    Error,
}

/// What the author asked to close.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CloseTarget {
    Project,
    Window,
}

/// The author's answer when a close would lose unsaved prose.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CloseChoice {
    /// Save the scene, then close.
    Save,
    /// Throw the unsaved changes away, then close.
    Discard,
    /// Do not close.
    Keep,
}

/// Detailed summary of a scene's waiting recovered draft (B-13).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DraftWaitingInfo {
    pub scene_id: String,
    pub scene_title: String,
    pub position: String,
    pub updated_at: i64,
    pub draft_bytes: usize,
    pub saved_bytes: usize,
    pub generation: u64,
}

/// The Desk: one scene open for writing.
#[derive(Debug, Clone, Default)]
pub struct Desk {
    pub active_scene: Option<String>,
    pub active_title: String,
    /// Text the backend last confirmed.
    pub saved_text: String,
    /// Text currently in the editor.
    pub draft: String,
    pub save_state: SaveState,
    pub save_error: Option<String>,
    /// Set when a scene switch was attempted with unsaved changes.
    pub pending_navigation: Option<String>,
    /// Set when closing the project or the window was asked for with
    /// unsaved changes. The author chooses: save, discard, or keep editing.
    pub pending_close: Option<CloseTarget>,
    /// A recovered draft offered for the active scene.
    pub recovery: Option<DraftRecord>,
    /// The last journal failure. Editing continues; recovery is unavailable.
    pub journal_error: Option<String>,
    /// The draft changed since it was last journaled.
    journal_due: bool,
}

/// One open project with its Desk.
pub struct Workspace {
    studio: StudioState,
    journal: DraftJournalState,
    /// The machine's model settings, for the assistance actions.
    provider: Option<crate::provider::ProviderState>,
    assist: Assist,
    snapshot: Option<ProjectSnapshot>,
    desk: Desk,
    checkpoints: Checkpoints,
    kits: Kits,
    divergences: Divergences,
    returns: TranslatorReturns,
    last_action: Option<ActionOutcome>,
    action_form: Option<ActionForm>,
    ledger: Ledger,
    markers: Markers,
    notebook: Notebook,
    names: Names,
    plan: Plan,
    checks: Checks,
    voices: Voices,
    here: Here,
    lines: StoryLines,
    /// Scenes with a draft in the journal from an earlier run (B-13).
    drafts_waiting: Vec<String>,
}

/// Names the reader learns (B-21) and what a reader knows at a position
/// (B-22). The preview is what the `canon_at` action returns for that
/// position: the same scoped view a kit is cut from.
#[derive(Debug, Clone, Default)]
pub struct Names {
    /// The position the preview was asked for; empty before the first.
    pub previewed_at: String,
    /// One line per entity the reader has met, by the name they know it
    /// by, with its other known names.
    pub known_entities: Vec<String>,
    /// One line per fact the reader has been told.
    pub known_facts: Vec<String>,
    /// The last refusal, with its next step. A later success clears it.
    pub error: Option<crate::actions::ActionError>,
}

/// The continuity check's findings (B-35), as `continuity_check` returns
/// them: errors first, then warnings, then notes, each in story order.
#[derive(Debug, Clone, Default)]
pub struct Checks {
    /// Whether the check has run since the project opened.
    pub ran: bool,
    pub findings: Vec<FindingRow>,
    /// The last refusal, with its next step. A later run clears it.
    pub error: Option<crate::actions::ActionError>,
}

/// One finding, with its evidence in the author's words.
#[derive(Debug, Clone, Default)]
pub struct FindingRow {
    /// Stable across runs while the story and canon are unchanged.
    pub id: String,
    pub rule: String,
    /// error, warning or info.
    pub severity: String,
    pub position: Option<String>,
    /// For ordering: the position's sort key, empty when it has none.
    pub sort: String,
    pub message: String,
    pub evidence: Vec<String>,
    pub fix: Option<String>,
}

/// Story Lines (B-33) as the `story_lines` action returns it: chapters as
/// columns, top-level bands, writing position, kit bound, each thread's
/// stretches, its beats, and the scenes threads share. Indices in spans and
/// beats are into `threads`.
#[derive(Debug, Clone, Default, serde::Deserialize)]
pub struct StoryLines {
    #[serde(default)]
    pub columns: Vec<LineColumn>,
    #[serde(default)]
    pub bands: Vec<LineBand>,
    #[serde(default)]
    pub writing_position: Option<LineMarkerPos>,
    #[serde(default)]
    pub kit_bound: Option<LineMarkerPos>,
    #[serde(default)]
    pub threads: Vec<LineThread>,
    #[serde(default)]
    pub spans: Vec<LineSpan>,
    #[serde(default)]
    pub beats: Vec<LineBeat>,
    #[serde(default)]
    pub shared: Vec<LineShared>,
    #[serde(skip)]
    pub error: Option<crate::actions::ActionError>,
}

#[derive(Debug, Clone, Default, serde::Deserialize)]
pub struct LineBand {
    pub id: String,
    pub label: String,
    pub from: f32,
    pub to: f32,
}

#[derive(Debug, Clone, Default, serde::Deserialize)]
pub struct LineMarkerPos {
    pub position: String,
    pub chapter: String,
    pub at: f32,
}

#[derive(Debug, Clone, Default, serde::Deserialize)]
pub struct LineColumn {
    /// `book.chapter`
    pub chapter: String,
    pub label: String,
}

#[derive(Debug, Clone, Default, serde::Deserialize)]
pub struct LineThread {
    pub id: String,
    pub title: String,
    /// open, overdue, paid or dropped.
    pub status: String,
    #[serde(default)]
    pub load_bearing: bool,
    #[serde(default)]
    pub notes: String,
    #[serde(default)]
    pub overdue_warnings: Vec<String>,
}

#[derive(Debug, Clone, Default, serde::Deserialize)]
pub struct LineSpan {
    pub thread: usize,
    pub from: f32,
    pub to: f32,
    /// written, offstage, overdue or continues.
    pub style: String,
    #[serde(default)]
    pub chapters_quiet: Option<u32>,
    #[serde(default)]
    pub label: Option<String>,
}

#[derive(Debug, Clone, Default, serde::Deserialize)]
pub struct LineBeat {
    pub id: String,
    pub thread: usize,
    pub at: f32,
    /// raised, beat, paid or dropped.
    pub kind: String,
    #[serde(default)]
    pub planned: bool,
    pub label: String,
    /// The scene it happens in (`book.chapter.scene`), to open on the Desk.
    #[serde(default)]
    pub scene: Option<String>,
}

#[derive(Debug, Clone, Default, serde::Deserialize)]
pub struct LineShared {
    pub id: String,
    /// The shared scene (`book.chapter.scene`).
    #[serde(default)]
    pub scene: String,
    pub at: f32,
    pub threads: Vec<usize>,
    pub label: String,
    #[serde(default)]
    pub text: String,
}

/// What the Desk's sidebar shows for the open scene: the canon true and
/// known there (B-14) and the names in the draft that come too early
/// (B-15).
#[derive(Debug, Clone, Default)]
pub struct Here {
    /// The scene's position.
    pub at: String,
    /// The entities the scene mentions, as `canon_here` returns them.
    pub entities: Vec<HereEntity>,
    /// Names in the draft before the reader learns them.
    pub early: Vec<EarlyNameRow>,
    pub error: Option<crate::actions::ActionError>,
}

#[derive(Debug, Clone, Default, serde::Deserialize)]
pub struct HereEntity {
    pub id: String,
    /// The author's name for it.
    pub name: String,
    /// Whether the reader has met it by this point.
    #[serde(default)]
    pub met: bool,
    #[serde(default)]
    pub known_as: Vec<String>,
    #[serde(default)]
    pub no_longer_known_as: Vec<String>,
    /// Facts true here that the reader has been told.
    #[serde(default)]
    pub true_here: Vec<String>,
    pub voice: Option<String>,
    /// Facts the reader learns later, kept apart.
    #[serde(default)]
    pub later: Vec<LaterFact>,
}

#[derive(Debug, Clone, Default, serde::Deserialize)]
pub struct LaterFact {
    pub statement: String,
    pub revealed_at: String,
}

/// A name used before the reader learns it. `byte_start` and `byte_end`
/// are UTF-8 offsets into the draft the Desk holds.
#[derive(Debug, Clone, Default, serde::Deserialize)]
pub struct EarlyNameRow {
    pub byte_start: usize,
    pub byte_end: usize,
    pub name: String,
    pub known_from: Option<String>,
    pub reason: String,
}

/// Voice phases (B-34) as `voice_phase_list` returns them.
#[derive(Debug, Clone, Default)]
pub struct Voices {
    pub phases: Vec<VoicePhaseRow>,
    /// The last refusal, with its next step. A later success clears it.
    pub error: Option<crate::actions::ActionError>,
}

#[derive(Debug, Clone, Default, serde::Deserialize)]
pub struct VoicePhaseRow {
    pub id: String,
    pub entity: String,
    pub entity_name: Option<String>,
    pub label: String,
    pub from: String,
    pub until: Option<String>,
    #[serde(default)]
    pub examples_from_prose: bool,
    /// The SillyTavern card's `data`.
    #[serde(default)]
    pub card: serde_json::Map<String, serde_json::Value>,
}

impl VoicePhaseRow {
    /// A card field as text, empty when the card does not have it.
    pub fn card_text(&self, field: &str) -> String {
        self.card
            .get(field)
            .and_then(serde_json::Value::as_str)
            .unwrap_or_default()
            .to_string()
    }
}

/// A voice phase as the author enters or edits it. Every field is sent, so
/// an emptied field clears it; card keys the form does not show are kept.
#[derive(Debug, Clone, Default)]
pub struct PhaseInput {
    pub id: Option<String>,
    /// The character's id.
    pub entity: String,
    pub label: String,
    pub from: String,
    pub until: String,
    pub description: String,
    pub personality: String,
    pub scenario: String,
    pub mes_example: String,
    pub examples_from_prose: bool,
}

/// The plan (B-32) as `plan_list` returns it, in tree order, and the nodes
/// covering the open scene (B-17) as `plan_context` returns them.
#[derive(Debug, Clone, Default)]
pub struct Plan {
    /// Each node after its parent, siblings by start and order.
    pub nodes: Vec<PlanNodeRow>,
    /// The nodes covering the open scene, innermost first.
    pub context: Vec<PlanNodeRow>,
    /// The last refusal, with its next step. A later success clears it.
    pub error: Option<crate::actions::ActionError>,
}

/// One plan node, as the plan actions return it.
#[derive(Debug, Clone, Default, serde::Deserialize)]
pub struct PlanNodeRow {
    pub id: String,
    pub parent: Option<String>,
    #[serde(default)]
    pub order: u32,
    pub label: String,
    pub from: String,
    pub until: Option<String>,
    /// planned, drafted, written or cut.
    pub status: String,
    #[serde(default)]
    pub synopsis: Option<String>,
    #[serde(default)]
    pub summary: String,
    #[serde(default)]
    pub threads: Vec<PlanLink>,
    #[serde(default)]
    pub facts_to_establish: Vec<PlanLink>,
    #[serde(default)]
    pub facts_to_plant: Vec<PlanLink>,
    /// How many ancestors it has in the list; 0 at the top.
    #[serde(skip)]
    pub depth: usize,
}

/// A thread or fact a plan node carries, with how the author reads it.
#[derive(Debug, Clone, Default, serde::Deserialize)]
pub struct PlanLink {
    pub id: String,
    #[serde(alias = "title")]
    pub label: String,
}

/// A plan node as the author enters or edits it. Every field is sent, so
/// an emptied field clears it; positions are `b.c.s` text, links are ids.
#[derive(Debug, Clone, Default)]
pub struct PlanInput {
    pub id: Option<String>,
    pub label: String,
    pub parent: String,
    pub from: String,
    pub until: String,
    pub summary: String,
    pub synopsis: String,
    pub status: String,
    pub threads: Vec<String>,
    pub facts_to_establish: Vec<String>,
    pub facts_to_plant: Vec<String>,
}

/// Put each node after its parent, depth first; siblings keep the order
/// the action gave (start, then order). A node whose parent is not in the
/// list is shown at the top.
fn tree_order(nodes: Vec<PlanNodeRow>) -> Vec<PlanNodeRow> {
    fn visit(
        parent: Option<&str>,
        depth: usize,
        nodes: &[PlanNodeRow],
        placed: &mut Vec<bool>,
        out: &mut Vec<PlanNodeRow>,
    ) {
        for (i, node) in nodes.iter().enumerate() {
            if placed[i] || node.parent.as_deref() != parent {
                continue;
            }
            placed[i] = true;
            let mut node = node.clone();
            node.depth = depth;
            let id = node.id.clone();
            out.push(node);
            visit(Some(&id), depth + 1, nodes, placed, out);
        }
    }
    let mut placed = vec![false; nodes.len()];
    let mut out = Vec::with_capacity(nodes.len());
    visit(None, 0, &nodes, &mut placed, &mut out);
    // Orphans (a parent outside the list) and anything left by a cycle.
    for i in 0..nodes.len() {
        if !placed[i] {
            placed[i] = true;
            let id = nodes[i].id.clone();
            out.push(nodes[i].clone());
            visit(Some(&id), 1, &nodes, &mut placed, &mut out);
        }
    }
    out
}

/// The notebook, as the `note_list` action returns it, newest first.
#[derive(Debug, Clone, Default)]
pub struct Notebook {
    pub notes: Vec<NotebookNote>,
    pub error: Option<crate::actions::ActionError>,
}

#[derive(Debug, Clone, Default, serde::Deserialize)]
pub struct NotebookNote {
    pub id: String,
    pub body: String,
    #[serde(default)]
    pub created_at: String,
}

/// The markers of the scene on the Desk, and the ones that wait to be
/// reattached there. Read with the `marker_list` action; each button runs
/// a `marker_*` action.
#[derive(Debug, Clone, Default)]
pub struct Markers {
    pub marks: Vec<SceneMark>,
    pub waiting: Vec<WaitingMarker>,
    /// The last refusal, with its next step. A later success clears it.
    pub error: Option<crate::actions::ActionError>,
}

/// A marker on the open scene. `start` and `end` are byte offsets into the
/// scene's saved text.
#[derive(Debug, Clone, Default)]
pub struct SceneMark {
    pub id: String,
    pub kind: String,
    pub start: usize,
    pub end: usize,
    pub text: String,
    pub note: String,
    pub thread: Option<String>,
}

/// A marker whose words were rewritten.
#[derive(Debug, Clone, Default, serde::Deserialize)]
pub struct WaitingMarker {
    pub proposal: String,
    #[serde(default)]
    pub kind: String,
    #[serde(default)]
    pub was_on: String,
    #[serde(default)]
    pub note: String,
}

/// Byte offset of a UTF-16 offset in `text`.
fn utf16_to_byte(text: &str, units: u64) -> usize {
    let mut seen = 0u64;
    for (byte, ch) in text.char_indices() {
        if seen >= units {
            return byte;
        }
        seen += ch.len_utf16() as u64;
    }
    text.len()
}

/// UTF-16 offset of a byte offset in `text`.
fn byte_to_utf16(text: &str, byte: usize) -> u64 {
    text.get(..byte.min(text.len()))
        .map(|head| head.encode_utf16().count() as u64)
        .unwrap_or_default()
}

/// The Ledger: ideas, and the promises the story has made. Everything in
/// it comes from the `thread_list` action and every button on it runs a
/// `thread_*` action, so the panel, the palette and an agent see and do
/// the same things.
#[derive(Debug, Clone, Default)]
pub struct Ledger {
    /// Overdue first, then open, ideas, paid and dropped.
    pub threads: Vec<LedgerThread>,
    pub ideas: usize,
    pub open: usize,
    pub overdue: usize,
    pub paid: usize,
    pub dropped: usize,
    /// The last refusal, with its next step. A later success clears it.
    pub error: Option<crate::actions::ActionError>,
}

/// The Assist panel: one request at a time, previewed before it is sent.
#[derive(Debug, Clone, Default)]
pub struct Assist {
    /// "ask", "critique" or "extract".
    pub operation: String,
    /// The action's arguments as previewed.
    pub args: serde_json::Value,
    /// What the dry run returned: `preview` holds the items, the messages,
    /// the provider and the approval.
    pub preview: Option<serde_json::Value>,
    /// The request id while a request is on its way.
    pub sending: Option<String>,
    /// What the send returned: `text`, and for an extraction `suggestions`.
    pub response: Option<serde_json::Value>,
    /// Indexes of the suggestions accepted into canon.
    pub accepted: Vec<usize>,
    /// Whether the response was kept in the notebook.
    pub kept: bool,
    pub error: Option<crate::actions::ActionError>,
}

/// A previewed request to send away from the window's thread.
pub struct AssistJob {
    pub project: std::path::PathBuf,
    pub action: String,
    pub args: serde_json::Value,
    pub provider: crate::provider::ProviderState,
}

impl AssistJob {
    /// Send it, through the same registry action an agent calls, with a
    /// session of its own on the same project. Blocks until the model
    /// answers or the request is cancelled.
    pub fn run(self) -> Result<serde_json::Value, crate::actions::ActionError> {
        let session = crate::actions::AgentSession::open(&self.project, byron_core::Scope::Author)?
            .with_provider(&self.provider);
        crate::actions::call(&session, &self.action, &self.args)
    }
}

/// One row of the Ledger, as `thread_list` returns it.
#[derive(Debug, Clone, Default, serde::Deserialize)]
pub struct LedgerThread {
    pub id: String,
    pub title: String,
    /// "idea", "open", "paid" or "dropped".
    pub status: String,
    pub opened_at: Option<String>,
    pub paid_at: Option<String>,
    pub max_gap: Option<u32>,
    #[serde(default)]
    pub load_bearing: bool,
    #[serde(default)]
    pub notes: String,
    #[serde(default)]
    pub overdue: bool,
    /// What the continuity check says about it, if anything.
    #[serde(default)]
    pub attention: Vec<String>,
    /// Who it concerns, by the author's names for them.
    #[serde(default)]
    pub entities: Vec<LedgerEntity>,
}

#[derive(Debug, Clone, Default, PartialEq, serde::Deserialize)]
pub struct LedgerEntity {
    pub id: String,
    pub name: String,
}

/// What the Ledger's edit form sends. Every field is sent: the form shows
/// the thread as it is, so an unchanged field changes nothing.
#[derive(Debug, Clone, Default)]
pub struct ThreadEdit {
    pub title: String,
    pub notes: String,
    /// Empty for an idea, which has no place in the story yet.
    pub opened_at: String,
    /// Empty for no limit.
    pub max_gap: String,
    pub load_bearing: bool,
    /// Entity ids.
    pub entities: Vec<String>,
}

/// An action chosen from the palette, with what the author has typed for
/// each of its parameters so far. The fields are the registry's parameter
/// list for that action, in order; nothing about the form is written by
/// hand per action.
#[derive(Clone)]
pub struct ActionForm {
    pub action: &'static crate::actions::ActionSpec,
    /// One text value per parameter of `action`, empty when not given.
    pub values: Vec<String>,
}

/// What the last action run from the palette or a menu returned.
#[derive(Debug, Clone)]
pub struct ActionOutcome {
    /// The action's registry name.
    pub name: String,
    pub title: String,
    pub result: Result<serde_json::Value, crate::actions::ActionError>,
}

/// The translator-returns review: notes a translator sent back about a
/// kit, each shown with the current state of what it points at. Pending
/// notes wait for a decision; decided ones stay as history. Belongs to the
/// open project.
#[derive(Debug, Clone, Default)]
pub struct TranslatorReturns {
    pub notes: Vec<ReturnNote>,
    /// What the last import did.
    pub imported: Option<byron_studio::translator_returns::TranslatorImportReport>,
    /// The last failed import or decision. A later successful import or
    /// decision clears it; a list refresh does not.
    pub error: Option<String>,
}

/// A canon fact as the author enters or edits it. Positions are `b.c.s`
/// text. With an `id` the existing fact is edited; without one a new fact
/// is created. `true_until` and `note` are always sent, so emptying one
/// clears it; the optional fields are kept as they were when `None`.
#[derive(Debug, Clone, Default)]
pub struct FactInput {
    pub id: Option<String>,
    pub subject: String,
    pub predicate: String,
    /// The object as text, or (with `object_is_entity`) an entity id.
    pub object: String,
    pub object_is_entity: bool,
    pub true_from: String,
    /// Empty for an open-ended fact.
    pub true_until: String,
    pub revealed_at: String,
    /// The author's source citation or note. Never leaves in a kit.
    pub note: String,
    /// `Some(source)` records the fact as imported from that source. `None`
    /// means authored for a new fact, and "keep what it has" for an edit.
    pub imported_from: Option<String>,
    /// `asserted`, `proposed` or `disputed`. Empty means asserted for a new
    /// fact, and "keep what it has" for an edit.
    pub confidence: String,
    /// The ids of the entities who know it in the story. Ids, not names:
    /// two entities may share a name. `Some(empty)` records nobody; `None`
    /// keeps what an edited fact has.
    pub known_by: Option<Vec<String>>,
    /// The in-world date, in the author's words. `Some("")` clears it;
    /// `None` keeps what an edited fact has.
    pub when: Option<String>,
}

/// The divergence review of a fix-it project: its canon compared with the
/// reference it was forked from. Belongs to the open project.
#[derive(Debug, Clone, Default)]
pub struct Divergences {
    pub report: Option<DivergenceReview>,
    pub error: Option<String>,
}

/// A translator note as the `returns_list` action gives it.
#[derive(Debug, Clone, serde::Deserialize)]
pub struct ReturnNote {
    /// The note's id in Byron's queue.
    pub id: String,
    /// The translator's own id for it.
    #[serde(default)]
    pub note_id: String,
    pub note: String,
    pub target: ReturnTarget,
    pub target_status: byron_studio::translator_returns::TranslatorTargetStatus,
    /// `resolved`, `rejected`, or `None` while it waits.
    #[serde(default)]
    pub decision: Option<String>,
    #[serde(default)]
    pub source: Option<serde_json::Value>,
}

#[derive(Debug, Clone, serde::Deserialize)]
pub struct ReturnTarget {
    /// `fact` or `chunk`.
    pub kind: String,
    pub id: String,
}

/// A comparison with the reference, as `divergence_compare` gives it.
#[derive(Debug, Clone, serde::Deserialize)]
pub struct DivergenceReview {
    /// The reference's title.
    pub reference: String,
    pub reference_path: String,
    pub rows: Vec<DivergenceItem>,
}

#[derive(Debug, Clone, serde::Deserialize)]
pub struct DivergenceItem {
    pub fact: String,
    /// unchanged, added, removed or changed.
    pub kind: String,
    /// Each side in words; "(absent)" when the fact is not there.
    pub reference_text: String,
    pub fix_it_text: String,
    #[serde(default)]
    pub reference_note: String,
    #[serde(default)]
    pub decision: Option<DivergenceVerdict>,
}

#[derive(Debug, Clone, serde::Deserialize)]
pub struct DivergenceVerdict {
    pub intentional: bool,
    pub reason: String,
    #[serde(default)]
    pub stale: bool,
}

/// An action's refusal as one line for a panel: what went wrong and what
/// to do.
fn refused_text(refused: crate::actions::ActionError) -> String {
    refused.to_string()
}

/// How far a Reader or Translator kit goes, as the author says it.
///
/// A kit's bound is a position, and prose is compared by chunk position
/// (`b.c.s.p`). The position `1.1.1` sorts before `1.1.1.1`, so typing the
/// scene's own number as the bound would export none of that scene. These
/// forms say what is meant and resolve to the bound just after the last
/// chunk that could be in it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum KitBound {
    /// Everything up to and including this scene (by scene id).
    ThroughScene(String),
    /// Everything up to and including this chapter of book 1.
    ThroughChapter(u32),
    /// An exact position, `b.c.s[.p]`, taken literally. Advanced.
    Exact(String),
}

/// What a kit export with a given bound would contain, shown before the
/// export runs.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct KitPreview {
    /// The resolved bound as the exporter receives it.
    pub upto: String,
    /// The bound in words, for example `through scene 1.1.1 (Arrival)`.
    pub description: String,
    /// Scenes with at least one chunk inside the bound, and all scenes.
    pub scenes: usize,
    pub total_scenes: usize,
    /// Prose chunks inside the bound, and all chunks.
    pub chunks: usize,
    pub total_chunks: usize,
    /// Position and title of the last scene with prose inside the bound.
    pub last_scene: Option<String>,
}

/// The Kits panel: what the last export, publish, import and diff did.
/// Cleared when the project changes.
#[derive(Debug, Clone, Default)]
pub struct Kits {
    pub exported: Option<session::ExportReport>,
    pub published: Option<String>,
    pub imported: Option<session::ImportReportWire>,
    /// By-id differences between two kit folders; `Some(vec![])` when they
    /// are identical. `None` until a diff is run.
    pub diff: Option<Vec<session::KitDiffWire>>,
    pub error: Option<String>,
}

/// The Checkpoints panel: the project's history and what the last action
/// did. It belongs to the open project and is cleared whenever the project
/// changes, so one project's report, diff or error is never shown on
/// another.
#[derive(Debug, Clone, Default)]
pub struct Checkpoints {
    /// Newest first. Empty before the first checkpoint.
    pub history: Vec<byron_git::Checkpoint>,
    /// False until the project has its first checkpoint. That is an
    /// ordinary empty state, not an error.
    pub has_history: bool,
    /// The checkpoint recorded most recently in this session.
    pub last: Option<session::CheckpointReport>,
    /// Saved changes since the last checkpoint, as a patch; `Some("")` when
    /// there are none. `None` until asked for.
    pub pending: Option<String>,
    pub error: Option<String>,
}

impl Workspace {
    pub fn new(journal: DraftJournalState) -> Self {
        Self {
            studio: StudioState::new(),
            journal,
            snapshot: None,
            desk: Desk::default(),
            checkpoints: Checkpoints::default(),
            kits: Kits::default(),
            divergences: Divergences::default(),
            returns: TranslatorReturns::default(),
            last_action: None,
            action_form: None,
            ledger: Ledger::default(),
            markers: Markers::default(),
            notebook: Notebook::default(),
            names: Names::default(),
            plan: Plan::default(),
            checks: Checks::default(),
            voices: Voices::default(),
            here: Here::default(),
            lines: StoryLines::default(),
            drafts_waiting: Vec::new(),
            provider: None,
            assist: Assist::default(),
        }
    }

    /// Give the workspace the machine's model settings, for the Assist
    /// panel and the assistance actions in the palette.
    pub fn set_provider(&mut self, provider: &crate::provider::ProviderState) {
        self.provider = Some(crate::provider::ProviderState(std::sync::Arc::clone(
            &provider.0,
        )));
    }

    // ------------------------------------------------------------ assist

    pub fn assist(&self) -> &Assist {
        &self.assist
    }

    /// Build a request and show what it would send, to whom, without
    /// sending it. `operation` is "ask", "critique" or "extract"; `args` are
    /// that action's arguments.
    pub fn assist_preview(
        &mut self,
        operation: &str,
        args: serde_json::Value,
    ) -> Result<(), crate::actions::ActionError> {
        let name = format!("assist_{operation}");
        let mut with_dry_run = args.clone();
        with_dry_run["dry_run"] = serde_json::json!(true);
        self.assist = Assist {
            operation: operation.to_string(),
            ..Assist::default()
        };
        match self.panel_action(&name, &with_dry_run) {
            Ok(done) => {
                self.assist.args = args;
                // An ask with nothing established answers without a call.
                if done["sent"] == serde_json::json!(false) && done["preview"].is_null() {
                    self.assist.response = Some(done);
                } else {
                    self.assist.preview = Some(done);
                }
                Ok(())
            }
            Err(refused) => {
                self.assist.error = Some(refused.clone());
                Err(refused)
            }
        }
    }

    /// The previewed request, ready to send on another thread, so the
    /// window stays live while the model answers. It is sent only with the
    /// preview's approval; [`Workspace::assist_finished`] takes the result.
    pub fn assist_send(&mut self) -> Result<AssistJob, crate::actions::ActionError> {
        let refuse = |message: &str, next: &str| crate::actions::ActionError::new(message, next);
        let Some(preview) = &self.assist.preview else {
            return Err(refuse(
                "Nothing has been previewed.",
                "Preview the request first, then send it.",
            ));
        };
        if self.assist.sending.is_some() {
            return Err(refuse(
                "A request is already on its way.",
                "Wait for it, or cancel it.",
            ));
        }
        let Some(path) = self.project_path().map(std::path::PathBuf::from) else {
            return Err(refuse("No project is open.", "Open a project first."));
        };
        let Some(provider) = &self.provider else {
            return Err(refuse(
                "This window has no model settings.",
                "Restart Byron; its model settings are read at start.",
            ));
        };
        static SENT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        let key = format!(
            "{}-{}",
            std::process::id(),
            SENT.fetch_add(1, std::sync::atomic::Ordering::SeqCst)
        );
        let mut args = self.assist.args.clone();
        args["approval"] = preview["preview"]["approval"].clone();
        args["request_key"] = serde_json::json!(key);
        self.assist.sending = Some(format!("assist-key-{key}"));
        self.assist.error = None;
        Ok(AssistJob {
            project: path,
            action: format!("assist_{}", self.assist.operation),
            args,
            provider: crate::provider::ProviderState(std::sync::Arc::clone(&provider.0)),
        })
    }

    /// The result of an [`AssistJob`], back on the window's thread.
    pub fn assist_finished(
        &mut self,
        result: Result<serde_json::Value, crate::actions::ActionError>,
    ) {
        // A cancelled request's late answer is dropped.
        if self.assist.sending.take().is_none() {
            return;
        }
        match result {
            Ok(done) => {
                self.assist.response = Some(done);
                self.assist.error = None;
            }
            Err(refused) => self.assist.error = Some(refused),
        }
    }

    /// Show why a send did not start.
    pub fn assist_finished_refusal(&mut self, refused: crate::actions::ActionError) {
        self.assist.error = Some(refused);
    }

    /// Stop the request on its way. Its result, if any arrives, is dropped.
    pub fn assist_cancel(&mut self) -> bool {
        let Some(id) = self.assist.sending.take() else {
            return false;
        };
        let cancelled = self
            .provider
            .as_ref()
            .is_some_and(|provider| provider.0.cancel(&id));
        self.assist.error = Some(crate::actions::ActionError::new(
            "The request was cancelled.",
            "Nothing was written. Preview and send again when you want an answer.",
        ));
        cancelled
    }

    /// Keep the response, as edited, in the notebook.
    pub fn assist_keep(&mut self, text: &str) -> Result<(), crate::actions::ActionError> {
        let Some(id) = self.assist_request_id() else {
            return Err(crate::actions::ActionError::new(
                "There is no response to keep.",
                "Send a request first.",
            ));
        };
        let result = self
            .panel_action(
                "assist_keep",
                &serde_json::json!({ "request_id": id, "text": text }),
            )
            .map(|_| ());
        self.assist.error = result.clone().err();
        if result.is_ok() {
            self.assist.kept = true;
            self.refresh_notebook();
        }
        result
    }

    /// Record one extracted suggestion as a proposed fact.
    pub fn assist_accept(&mut self, index: usize) -> Result<(), crate::actions::ActionError> {
        let Some(id) = self.assist_request_id() else {
            return Err(crate::actions::ActionError::new(
                "There is no extraction to accept from.",
                "Extract from a scene first.",
            ));
        };
        let result = self
            .panel_action(
                "assist_accept",
                &serde_json::json!({ "request_id": id, "index": index }),
            )
            .map(|_| ());
        self.assist.error = result.clone().err();
        if result.is_ok() && !self.assist.accepted.contains(&index) {
            self.assist.accepted.push(index);
        }
        result
    }

    fn assist_request_id(&self) -> Option<String> {
        self.assist
            .response
            .as_ref()
            .and_then(|r| r["request_id"].as_str())
            .map(str::to_string)
    }

    // -------------------------------------------------- names and preview

    pub fn names(&self) -> &Names {
        &self.names
    }

    /// B-21: record a name for an entity and where the reader learns it.
    /// `entity` is an id or a name. Empty `register` means none.
    pub fn record_alias(
        &mut self,
        entity: &str,
        name: &str,
        known_from: &str,
        register: &str,
    ) -> Result<(), crate::actions::ActionError> {
        self.record_alias_until(entity, name, known_from, "", register)
    }

    /// [`Self::record_alias`], with where the name stops being used; empty
    /// while it still is. The same name for the same entity is the same
    /// alias, so recording it again changes its dates and register.
    pub fn record_alias_until(
        &mut self,
        entity: &str,
        name: &str,
        known_from: &str,
        known_until: &str,
        register: &str,
    ) -> Result<(), crate::actions::ActionError> {
        let mut args = serde_json::json!({
            "entity": entity, "name": name, "known_from": known_from,
        });
        if !known_until.trim().is_empty() {
            args["known_until"] = serde_json::json!(known_until.trim());
        }
        if !register.trim().is_empty() {
            args["register"] = serde_json::json!(register.trim());
        }
        let result = self.panel_action("canon_record_alias", &args).map(|_| ());
        self.names.error = result.clone().err();
        // A preview on screen would now be out of date.
        if result.is_ok() && !self.names.previewed_at.is_empty() {
            let at = self.names.previewed_at.clone();
            let _ = self.preview_reader_at(&at);
        }
        result
    }

    /// B-22: what a reader knows at `position`.
    pub fn preview_reader_at(&mut self, position: &str) -> Result<(), crate::actions::ActionError> {
        let seen = match self.panel_action("canon_at", &serde_json::json!({ "upto": position })) {
            Ok(seen) => seen,
            Err(refused) => {
                self.names.error = Some(refused.clone());
                return Err(refused);
            }
        };
        let list = |key: &str| seen[key].as_array().cloned().unwrap_or_default();
        let name_of = |id: &serde_json::Value| {
            list("entities")
                .iter()
                .find(|e| &e["id"] == id)
                .and_then(|e| e["name"].as_str().map(str::to_string))
                .unwrap_or_else(|| "someone".to_string())
        };
        let known_entities = list("entities")
            .iter()
            .map(|entity| {
                let name = entity["name"].as_str().unwrap_or_default();
                let others: Vec<String> = list("aliases")
                    .iter()
                    .filter(|a| a["entity"] == entity["id"] && a["name"] != entity["name"])
                    .map(|a| {
                        format!(
                            "{} (from {})",
                            a["name"].as_str().unwrap_or_default(),
                            a["known_from"].as_str().unwrap_or_default()
                        )
                    })
                    .collect();
                let kind = entity["kind"].as_str().unwrap_or_default();
                if others.is_empty() {
                    format!("{name} ({kind})")
                } else {
                    format!("{name} ({kind}), also {}", others.join(", "))
                }
            })
            .collect();
        let known_facts = list("facts")
            .iter()
            .map(|fact| {
                let object = match (&fact["object"]["literal"], &fact["object"]["entity"]) {
                    (serde_json::Value::String(text), _) => text.clone(),
                    (_, id) => name_of(id),
                };
                format!(
                    "{} · {} · {} (told at {})",
                    name_of(&fact["subject"]),
                    fact["predicate"].as_str().unwrap_or_default(),
                    object,
                    fact["revealed_at"].as_str().unwrap_or_default()
                )
            })
            .collect();
        self.names = Names {
            previewed_at: seen["as_of"].as_str().unwrap_or(position).to_string(),
            known_entities,
            known_facts,
            error: None,
        };
        Ok(())
    }

    // ----------------------------------------------------------- notebook

    pub fn notebook(&self) -> &Notebook {
        &self.notebook
    }

    /// Read the notebook again (the `note_list` action).
    pub fn refresh_notebook(&mut self) {
        let error = self.notebook.error.take();
        self.notebook = match self.panel_action("note_list", &serde_json::json!({})) {
            Ok(list) => {
                let mut notes: Vec<NotebookNote> =
                    serde_json::from_value(list["notes"].clone()).unwrap_or_default();
                notes.reverse();
                Notebook { notes, error }
            }
            Err(refused) => Notebook {
                notes: Vec::new(),
                error: Some(refused),
            },
        };
    }

    /// B-18: keep a line in the notebook. The scene being edited is left
    /// exactly as it is: a note is not part of the story, so jotting one
    /// saves nothing and interrupts nothing.
    pub fn jot_note(&mut self, body: &str) -> Result<(), crate::actions::ActionError> {
        let result = self
            .studio
            .author_action("note_add", &serde_json::json!({ "body": body }))
            .map(|_| ());
        self.notebook.error = result.clone().err();
        self.refresh_notebook();
        result
    }

    // ------------------------------------------------------------- checks

    pub fn checks(&self) -> &Checks {
        &self.checks
    }

    /// B-35: run the continuity check (the `continuity_check` action) and
    /// list its findings, errors first, each with its evidence in words.
    pub fn run_check(&mut self) -> Result<(), crate::actions::ActionError> {
        let result = self.panel_action("continuity_check", &serde_json::json!({}));
        match result {
            Ok(report) => {
                let findings: Vec<byron_studio::Finding> =
                    serde_json::from_value(report["findings"].clone()).unwrap_or_default();
                let mut rows: Vec<FindingRow> =
                    findings.iter().map(|f| self.finding_row(f)).collect();
                let rank = |s: &str| match s {
                    "error" => 0,
                    "warning" => 1,
                    _ => 2,
                };
                rows.sort_by(|a, b| {
                    (rank(&a.severity), a.sort.as_str(), a.id.as_str()).cmp(&(
                        rank(&b.severity),
                        b.sort.as_str(),
                        b.id.as_str(),
                    ))
                });
                self.checks = Checks {
                    ran: true,
                    findings: rows,
                    error: None,
                };
                Ok(())
            }
            Err(refused) => {
                self.checks.error = Some(refused.clone());
                Err(refused)
            }
        }
    }

    fn finding_row(&self, finding: &byron_studio::Finding) -> FindingRow {
        let snapshot = self.snapshot.as_ref();
        let entity = |id: &byron_studio::EntityId| {
            snapshot
                .and_then(|s| s.entities.iter().find(|e| &e.id == id))
                .map(|e| e.canonical.clone())
                .unwrap_or_else(|| id.as_str().to_string())
        };
        let evidence = finding
            .evidence
            .iter()
            .map(|e| match e {
                byron_studio::EvidenceRef::Fact(id) => snapshot
                    .and_then(|s| s.facts.iter().find(|f| &f.id == id))
                    .map(|f| {
                        let value = match &f.object {
                            byron_studio::FactObject::Literal(text) => text.clone(),
                            byron_studio::FactObject::Entity(other) => entity(other),
                        };
                        format!(
                            "fact: {} · {} · {value} (revealed at {})",
                            entity(&f.subject),
                            f.predicate,
                            f.revealed_at
                        )
                    })
                    .unwrap_or_else(|| format!("fact {}", id.as_str())),
                byron_studio::EvidenceRef::Thread(id) => snapshot
                    .and_then(|s| s.threads.iter().find(|t| &t.id == id))
                    .map(|t| format!("thread: {}", t.title))
                    .unwrap_or_else(|| format!("thread {}", id.as_str())),
                byron_studio::EvidenceRef::Node(id) => snapshot
                    .and_then(|s| s.plans.iter().find(|n| &n.id == id))
                    .map(|n| format!("plan: {} ({})", n.label, n.span.0))
                    .unwrap_or_else(|| format!("plan node {}", id.as_str())),
                byron_studio::EvidenceRef::Chunk(id) => {
                    let scene = finding.position.and_then(|p| {
                        snapshot.and_then(|s| {
                            s.scenes.iter().find(|scene| {
                                scene.position.book == p.book
                                    && scene.position.chapter == p.chapter
                                    && scene.position.scene == p.scene
                            })
                        })
                    });
                    match scene {
                        Some(scene) => format!("passage in {} ({})", scene.title, scene.position),
                        None => format!("passage {}", id.as_str()),
                    }
                }
            })
            .collect();
        FindingRow {
            id: finding.id.as_str().to_string(),
            rule: finding.rule.clone(),
            severity: match finding.severity {
                byron_studio::Severity::Error => "error",
                byron_studio::Severity::Warning => "warning",
                byron_studio::Severity::Info => "info",
            }
            .to_string(),
            position: finding.position.map(|p| p.to_string()),
            sort: finding.position.map(|p| p.sort_key()).unwrap_or_default(),
            message: finding.message.clone(),
            evidence,
            fix: finding.fix.clone(),
        }
    }

    // -------------------------------------------------------- story lines

    pub fn story_lines(&self) -> &StoryLines {
        &self.lines
    }

    /// B-33: read Story Lines again (the `story_lines` action).
    pub fn refresh_story_lines(&mut self) {
        self.lines = match self.panel_action("story_lines", &serde_json::json!({})) {
            Ok(found) => serde_json::from_value(found).unwrap_or_default(),
            Err(refused) => StoryLines {
                error: Some(refused),
                ..StoryLines::default()
            },
        };
    }

    /// B-49: the scene a Story Lines beat or shared scene happens in, as
    /// the id of a scene to open on the Desk. `None` when the item is not on
    /// the map, or its chapter has no scene written yet.
    pub fn story_lines_scene(&self, item: &str) -> Option<String> {
        let at = self
            .lines
            .shared
            .iter()
            .find(|s| s.id == item)
            .map(|s| s.scene.clone())
            .or_else(|| {
                self.lines
                    .beats
                    .iter()
                    .find(|b| b.id == item)
                    .and_then(|b| b.scene.clone())
            })?;
        let scenes = &self.snapshot.as_ref()?.scenes;
        // The scene itself, or the first scene of its chapter when a beat
        // falls where nothing is written yet.
        scenes
            .iter()
            .find(|s| s.position.to_string() == at)
            .or_else(|| {
                let chapter = at.rsplit_once('.').map(|(c, _)| c)?;
                scenes
                    .iter()
                    .filter(|s| {
                        s.position.to_string().rsplit_once('.').map(|(c, _)| c) == Some(chapter)
                    })
                    .min_by_key(|s| s.position)
            })
            .map(|s| s.id.clone())
    }

    // --------------------------------------------------------------- here

    pub fn here(&self) -> &Here {
        &self.here
    }

    /// The open scene's position, as text.
    fn active_position(&self) -> Option<String> {
        self.desk
            .active_scene
            .as_deref()
            .and_then(|id| self.scene(id))
            .map(|scene| scene.position.to_string())
    }

    /// B-14: what is true and known where the author is writing (the
    /// `canon_here` action), for the entities the scene mentions.
    fn refresh_here(&mut self) {
        let Some(at) = self.active_position() else {
            self.here = Here::default();
            return;
        };
        let found = self.studio.author_action(
            "canon_here",
            &serde_json::json!({ "at": at, "text": self.desk.draft }),
        );
        match found {
            Ok(found) => {
                self.here.at = at;
                self.here.entities =
                    serde_json::from_value(found["entities"].clone()).unwrap_or_default();
                self.here.error = None;
            }
            Err(refused) => {
                self.here.entities = Vec::new();
                self.here.error = Some(refused);
            }
        }
        self.refresh_early_names();
    }

    /// B-15: names in the draft that the reader has not learned at the
    /// scene's position (the `prose_early_names` action), as the author
    /// types. Offsets are into the draft, so they hold while it is unsaved.
    fn refresh_early_names(&mut self) {
        let Some(at) = self.active_position() else {
            self.here.early = Vec::new();
            return;
        };
        self.here.early = self
            .studio
            .author_action(
                "prose_early_names",
                &serde_json::json!({ "at": at, "text": self.desk.draft }),
            )
            .ok()
            .and_then(|found| serde_json::from_value(found["names"].clone()).ok())
            .unwrap_or_default();
    }

    // ------------------------------------------------------------- voices

    pub fn voices(&self) -> &Voices {
        &self.voices
    }

    /// Read the voice phases again (the `voice_phase_list` action).
    pub fn refresh_voices(&mut self) {
        let error = self.voices.error.take();
        self.voices = match self.panel_action("voice_phase_list", &serde_json::json!({})) {
            Ok(list) => Voices {
                phases: serde_json::from_value(list["phases"].clone()).unwrap_or_default(),
                error,
            },
            Err(refused) => Voices {
                phases: Vec::new(),
                error: Some(refused),
            },
        };
    }

    /// B-34: add a voice phase, or change one (`input.id`). Returns its id.
    pub fn save_voice_phase(
        &mut self,
        input: &PhaseInput,
    ) -> Result<String, crate::actions::ActionError> {
        let mut args = serde_json::json!({
            "entity": input.entity.trim(),
            "label": input.label.trim(),
            "from": input.from.trim(),
            "until": input.until.trim(),
            "description": input.description.trim(),
            "personality": input.personality.trim(),
            "scenario": input.scenario.trim(),
            "mes_example": input.mes_example.trim(),
            "examples_from_prose": input.examples_from_prose,
        });
        if let Some(id) = &input.id {
            args["id"] = serde_json::json!(id);
        }
        let result = self.panel_action("voice_phase_save", &args).map(|saved| {
            saved["phase"]["id"]
                .as_str()
                .unwrap_or_default()
                .to_string()
        });
        self.voices.error = result.clone().err();
        self.refresh_voices();
        result
    }

    // --------------------------------------------------------------- plan

    pub fn plan(&self) -> &Plan {
        &self.plan
    }

    /// Read the plan again (the `plan_list` action), and what it says
    /// about the open scene.
    pub fn refresh_plan(&mut self) {
        let error = self.plan.error.take();
        match self.panel_action("plan_list", &serde_json::json!({})) {
            Ok(list) => {
                let nodes: Vec<PlanNodeRow> =
                    serde_json::from_value(list["nodes"].clone()).unwrap_or_default();
                self.plan.nodes = tree_order(nodes);
                self.plan.error = error;
            }
            Err(refused) => {
                self.plan.nodes = Vec::new();
                self.plan.error = Some(refused);
            }
        }
        self.refresh_plan_context();
    }

    /// B-17: the plan nodes covering the open scene, innermost first (the
    /// `plan_context` action). Reading it saves nothing.
    fn refresh_plan_context(&mut self) {
        let position = self
            .desk
            .active_scene
            .as_deref()
            .and_then(|id| self.scene(id))
            .map(|scene| scene.position.to_string());
        self.plan.context = match position {
            None => Vec::new(),
            Some(at) => self
                .studio
                .author_action("plan_context", &serde_json::json!({ "at": at }))
                .ok()
                .and_then(|found| serde_json::from_value(found["nodes"].clone()).ok())
                .unwrap_or_default(),
        };
    }

    /// B-32: add a plan node, or change one (`input.id`). Returns its id.
    /// On a refusal nothing changes and the caller keeps its form.
    pub fn save_plan_node(
        &mut self,
        input: &PlanInput,
    ) -> Result<String, crate::actions::ActionError> {
        let mut args = serde_json::json!({
            "label": input.label.trim(),
            "from": input.from.trim(),
            "until": input.until.trim(),
            "summary": input.summary.trim(),
            "synopsis": input.synopsis.trim(),
            "status": if input.status.is_empty() { "planned" } else { input.status.as_str() },
            "parent": input.parent.trim(),
            "threads": input.threads.join(","),
            "facts_to_establish": input.facts_to_establish.join(","),
            "facts_to_plant": input.facts_to_plant.join(","),
        });
        if let Some(id) = &input.id {
            args["id"] = serde_json::json!(id);
        }
        let result = self
            .panel_action("plan_save", &args)
            .map(|saved| saved["node"]["id"].as_str().unwrap_or_default().to_string());
        self.plan.error = result.clone().err();
        self.refresh_plan();
        result
    }

    // ------------------------------------------------------------ markers

    pub fn markers(&self) -> &Markers {
        &self.markers
    }

    /// Read the open scene's markers again (the `marker_list` action).
    fn refresh_markers(&mut self) {
        let error = self.markers.error.take();
        let Some(scene) = self.desk.active_scene.clone() else {
            self.markers = Markers::default();
            return;
        };
        let listed = self
            .studio
            .author_action("marker_list", &serde_json::json!({ "scene": scene }));
        let saved = self.desk.saved_text.clone();
        self.markers = match listed {
            Ok(list) => Markers {
                marks: list["markers"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(|m| {
                        Some(SceneMark {
                            id: m["id"].as_str()?.to_string(),
                            kind: m["kind"].as_str()?.to_string(),
                            start: utf16_to_byte(&saved, m["start"].as_u64()?),
                            end: utf16_to_byte(&saved, m["end"].as_u64()?),
                            text: m["text"].as_str().unwrap_or_default().to_string(),
                            note: m["note"].as_str().unwrap_or_default().to_string(),
                            thread: m["thread"].as_str().map(str::to_string),
                        })
                    })
                    .collect(),
                waiting: serde_json::from_value(list["needs_reattaching"].clone())
                    .unwrap_or_default(),
                error,
            },
            Err(refused) => Markers {
                error: Some(refused),
                ..Markers::default()
            },
        };
    }

    fn marker_action(
        &mut self,
        name: &str,
        args: serde_json::Value,
    ) -> Result<(), crate::actions::ActionError> {
        let result = self.panel_action(name, &args).map(|_| ());
        self.markers.error = result.clone().err();
        result
    }

    /// The selection as the actions take it: UTF-16 offsets into the saved
    /// scene. `anchor` and `cursor` are the editor's byte offsets.
    fn selection_args(&mut self, anchor: usize, cursor: usize) -> Option<(String, u64, u64)> {
        let scene = self.desk.active_scene.clone()?;
        // The offsets are into the draft; the action marks saved prose.
        if self.ensure_saved().is_err() {
            return None;
        }
        let text = &self.desk.saved_text;
        let (from, until) = (anchor.min(cursor), anchor.max(cursor));
        Some((scene, byte_to_utf16(text, from), byte_to_utf16(text, until)))
    }

    fn no_selection(&mut self) -> crate::actions::ActionError {
        let refused = crate::actions::ActionError::new(
            "There is no scene to mark, or it could not be saved first.",
            "Open a scene, select the words, and try again.",
        );
        self.markers.error = Some(refused.clone());
        refused
    }

    /// B-16: mark the editor's selection.
    pub fn mark_selection(
        &mut self,
        anchor: usize,
        cursor: usize,
        kind: &str,
        note: &str,
        thread: Option<&str>,
    ) -> Result<(), crate::actions::ActionError> {
        self.mark_selection_linked(anchor, cursor, kind, note, thread, None)
    }

    /// B-16: mark the editor's selection, linked to the thread it belongs to
    /// and the fact it rests on, either or both. Ids, from the snapshot.
    pub fn mark_selection_linked(
        &mut self,
        anchor: usize,
        cursor: usize,
        kind: &str,
        note: &str,
        thread: Option<&str>,
        fact: Option<&str>,
    ) -> Result<(), crate::actions::ActionError> {
        let Some((scene, start, end)) = self.selection_args(anchor, cursor) else {
            return Err(self.no_selection());
        };
        let mut args = serde_json::json!({
            "scene": scene, "kind": kind, "start": start, "end": end, "note": note,
        });
        if let Some(thread) = thread.filter(|t| !t.is_empty()) {
            args["thread"] = serde_json::json!(thread);
        }
        if let Some(fact) = fact.filter(|f| !f.is_empty()) {
            args["fact"] = serde_json::json!(fact);
        }
        self.marker_action("marker_add", args)
    }

    /// B-31: attach a waiting marker to the editor's selection.
    pub fn reattach_marker(
        &mut self,
        proposal: &str,
        anchor: usize,
        cursor: usize,
    ) -> Result<(), crate::actions::ActionError> {
        let Some((scene, start, end)) = self.selection_args(anchor, cursor) else {
            return Err(self.no_selection());
        };
        self.marker_action(
            "marker_reattach",
            serde_json::json!({ "proposal": proposal, "scene": scene, "start": start, "end": end }),
        )
    }

    /// B-31: let a waiting marker go.
    pub fn reject_marker(&mut self, proposal: &str) -> Result<(), crate::actions::ActionError> {
        self.marker_action("marker_reject", serde_json::json!({ "proposal": proposal }))
    }

    // ------------------------------------------------------------- ledger

    pub fn ledger(&self) -> &Ledger {
        &self.ledger
    }

    /// Read the Ledger again from the project (the `thread_list` action).
    pub fn refresh_ledger(&mut self) {
        let error = self.ledger.error.take();
        match self.panel_action("thread_list", &serde_json::json!({})) {
            Ok(list) => {
                let mut threads: Vec<LedgerThread> =
                    serde_json::from_value(list["threads"].clone()).unwrap_or_default();
                let rank = |t: &LedgerThread| match (t.status.as_str(), t.overdue) {
                    ("open", true) => 0,
                    ("open", false) => 1,
                    ("idea", _) => 2,
                    ("paid", _) => 3,
                    _ => 4,
                };
                threads.sort_by_key(rank);
                let count = |name: &str| list["counts"][name].as_u64().unwrap_or_default() as usize;
                self.ledger = Ledger {
                    threads,
                    ideas: count("ideas"),
                    open: count("open"),
                    overdue: count("overdue"),
                    paid: count("paid"),
                    dropped: count("dropped"),
                    error,
                };
            }
            Err(refused) => {
                self.ledger = Ledger {
                    error: Some(refused),
                    ..Ledger::default()
                }
            }
        }
    }

    /// Run one of the Ledger's actions and show the Ledger as it left it.
    fn ledger_action(
        &mut self,
        name: &str,
        args: serde_json::Value,
    ) -> Result<(), crate::actions::ActionError> {
        let result = self.panel_action(name, &args).map(|_| ());
        self.ledger.error = result.clone().err();
        self.refresh_ledger();
        result
    }

    /// B-29: keep an idea that has no place in the story yet.
    pub fn catch_idea(
        &mut self,
        title: &str,
        notes: &str,
    ) -> Result<(), crate::actions::ActionError> {
        self.ledger_action(
            "thread_idea_add",
            serde_json::json!({ "title": title, "notes": notes }),
        )
    }

    /// B-29: give an idea its place; it becomes an open thread. `max_gap`
    /// is the number of chapters it may go untouched, or empty for none.
    pub fn promote_thread(
        &mut self,
        id: &str,
        opened_at: &str,
        max_gap: &str,
    ) -> Result<(), crate::actions::ActionError> {
        let mut args = serde_json::json!({ "thread": id, "opened_at": opened_at });
        let max_gap = max_gap.trim();
        if !max_gap.is_empty() {
            match max_gap.parse::<u32>() {
                Ok(gap) => args["max_gap"] = serde_json::json!(gap),
                Err(_) => {
                    let refused = crate::actions::ActionError::new(
                        format!("`max_gap` is `{max_gap}`."),
                        "Type a whole number of chapters, or leave it empty.",
                    );
                    self.ledger.error = Some(refused.clone());
                    return Err(refused);
                }
            }
        }
        self.ledger_action("thread_promote", args)
    }

    /// B-30: record where the story keeps the promise.
    pub fn pay_thread(
        &mut self,
        id: &str,
        paid_at: &str,
    ) -> Result<(), crate::actions::ActionError> {
        self.ledger_action(
            "thread_pay",
            serde_json::json!({ "thread": id, "paid_at": paid_at }),
        )
    }

    pub fn drop_thread(&mut self, id: &str) -> Result<(), crate::actions::ActionError> {
        self.ledger_action("thread_drop", serde_json::json!({ "thread": id }))
    }

    pub fn reopen_thread(&mut self, id: &str) -> Result<(), crate::actions::ActionError> {
        self.ledger_action("thread_reopen", serde_json::json!({ "thread": id }))
    }

    /// Change a thread's title, notes, place, quiet limit, weight and who it
    /// concerns, through `thread_edit`.
    pub fn edit_thread(
        &mut self,
        id: &str,
        edit: &ThreadEdit,
    ) -> Result<(), crate::actions::ActionError> {
        let mut args = serde_json::json!({
            "thread": id,
            "title": edit.title,
            "notes": edit.notes,
            "max_gap": edit.max_gap.trim(),
            "load_bearing": edit.load_bearing,
            "entities": edit.entities.join(","),
        });
        if !edit.opened_at.trim().is_empty() {
            args["opened_at"] = serde_json::json!(edit.opened_at.trim());
        }
        self.ledger_action("thread_edit", args)
    }

    // ------------------------------------------------------------ actions

    /// Run an action from the registry on the open project, as the author.
    /// This is the same call `byron do` and the MCP server make. A write is
    /// run on saved prose: unsaved text in the editor is saved first, and
    /// afterwards every panel shows the project as the action left it.
    pub fn run_action(
        &mut self,
        name: &str,
        args: &serde_json::Value,
    ) -> Result<serde_json::Value, crate::actions::ActionError> {
        let result = self.panel_action(name, args);
        if let Some(spec) = crate::actions::find(name) {
            self.last_action = Some(ActionOutcome {
                name: spec.name.to_string(),
                title: spec.title.to_string(),
                result: result.clone(),
            });
        }
        result
    }

    /// What a panel's button calls: the registry action, on saved prose,
    /// with the workspace brought up to date afterwards. [`run_action`]
    /// is this plus a record of the outcome for the action form.
    ///
    /// [`run_action`]: Workspace::run_action
    fn panel_action(
        &mut self,
        name: &str,
        args: &serde_json::Value,
    ) -> Result<serde_json::Value, crate::actions::ActionError> {
        use crate::actions::{self, ActionError};
        let Some(spec) = actions::find(name) else {
            // Let the registry word the refusal, with its list of names.
            return self.studio.author_action(name, args);
        };
        let dry_run = args.get("dry_run") == Some(&serde_json::Value::Bool(true));
        let changes = spec.writes && !dry_run;
        if changes {
            self.ensure_saved().map_err(|error| {
                ActionError::new(
                    format!("The scene being edited could not be saved first: {error}"),
                    "Nothing was run. Fix the save, then run the action again.",
                )
            })?;
        }
        let result = self
            .studio
            .author_action_with(spec.name, args, self.provider.as_ref());
        if changes {
            if let Ok(snapshot) = session::get_snapshot(&self.studio) {
                self.hydrate(snapshot);
            }
            // The scene on the desk may have been rewritten or removed.
            if let Some(id) = self.desk.active_scene.clone() {
                match self.scene(&id).cloned() {
                    Some(scene) if scene.text != self.desk.saved_text => self.load_scene(scene),
                    Some(_) => {}
                    None => self.desk = Desk::default(),
                }
            }
            self.refresh_checkpoints();
            self.refresh_translator_notes();
            self.refresh_markers();
            self.refresh_plan_context();
            self.refresh_here();
            // A comparison on show is kept current: a canon edit in the
            // fix-it changes what differs from its source.
            if self.divergences.report.is_some() && name != "divergence_decide" {
                let _ = self.compare_divergences();
            }
        }
        result
    }

    /// Choose an action, as the palette does. An action that only reads
    /// and needs no parameter runs at once, and its form stays up to narrow
    /// the question and run again. Any other opens its form, which
    /// [`Workspace::submit_action`] runs.
    pub fn open_action(&mut self, name: &str) -> Result<(), crate::actions::ActionError> {
        let Some(spec) = crate::actions::find(name) else {
            return self
                .studio
                .author_action(name, &serde_json::json!({}))
                .map(|_| ());
        };
        self.last_action = None;
        self.action_form = Some(ActionForm {
            action: spec,
            values: vec![String::new(); spec.params.len()],
        });
        if !spec.writes && spec.params.iter().all(|param| !param.required) {
            // A refusal is this action's outcome, shown in the form.
            let _ = self.submit_action(false);
        }
        Ok(())
    }

    pub fn action_form(&self) -> Option<&ActionForm> {
        self.action_form.as_ref()
    }

    /// Type into the form's field for parameter `index`.
    pub fn set_action_value(&mut self, index: usize, value: &str) {
        if let Some(slot) = self
            .action_form
            .as_mut()
            .and_then(|form| form.values.get_mut(index))
        {
            *slot = value.to_string();
        }
    }

    /// Run the open form's action with what was typed. Empty fields are
    /// left out. For an action that writes, `dry_run` previews it.
    pub fn submit_action(
        &mut self,
        dry_run: bool,
    ) -> Result<serde_json::Value, crate::actions::ActionError> {
        use crate::actions::{ActionError, ParamKind};
        let Some(form) = self.action_form.clone() else {
            return Err(ActionError::new(
                "No action is chosen.",
                "Choose an action from the palette (Ctrl+K) first.",
            ));
        };
        let mut args = serde_json::Map::new();
        let mut refused = None;
        for (param, value) in form.action.params.iter().zip(&form.values) {
            let value = value.trim();
            if value.is_empty() {
                continue;
            }
            let parsed = match param.kind {
                ParamKind::String => Some(serde_json::Value::String(value.to_string())),
                ParamKind::Integer => value.parse::<i64>().ok().map(serde_json::Value::from),
                ParamKind::Boolean => match value.to_ascii_lowercase().as_str() {
                    "true" | "yes" | "1" => Some(serde_json::Value::Bool(true)),
                    "false" | "no" | "0" => Some(serde_json::Value::Bool(false)),
                    _ => None,
                },
            };
            match parsed {
                Some(parsed) => {
                    args.insert(param.name.to_string(), parsed);
                }
                None => {
                    refused = Some(ActionError::new(
                        format!("`{}` is `{value}`.", param.name),
                        match param.kind {
                            ParamKind::Integer => "Type a whole number, for example 3.",
                            _ => "Type yes or no.",
                        },
                    ));
                    break;
                }
            }
        }
        if let Some(error) = refused {
            self.last_action = Some(ActionOutcome {
                name: form.action.name.to_string(),
                title: form.action.title.to_string(),
                result: Err(error.clone()),
            });
            return Err(error);
        }
        if dry_run && form.action.previews() {
            args.insert("dry_run".to_string(), serde_json::Value::Bool(true));
        }
        // A model request is sent only as it was previewed: Run after
        // Preview carries that preview's approval, and is refused if what
        // would be sent has changed since.
        let wants_approval = !dry_run
            && form.action.params.iter().any(|p| p.name == "approval")
            && !args.contains_key("approval");
        if wants_approval {
            let previewed = self
                .last_action
                .as_ref()
                .filter(|last| last.name == form.action.name)
                .and_then(|last| last.result.as_ref().ok())
                .and_then(|done| done["preview"]["approval"].as_str());
            if let Some(approval) = previewed {
                args.insert("approval".to_string(), serde_json::json!(approval));
            }
        }
        self.run_action(form.action.name, &serde_json::Value::Object(args))
    }

    /// Close the action form and forget its outcome.
    pub fn close_action(&mut self) {
        self.action_form = None;
        self.last_action = None;
    }

    /// The outcome of the last [`Workspace::run_action`], until dismissed.
    pub fn last_action(&self) -> Option<&ActionOutcome> {
        self.last_action.as_ref()
    }

    pub fn dismiss_action(&mut self) {
        self.last_action = None;
    }

    pub fn studio(&self) -> &StudioState {
        &self.studio
    }

    pub fn journal(&self) -> &DraftJournalState {
        &self.journal
    }

    /// The authoritative snapshot of the open project, if one is open.
    pub fn snapshot(&self) -> Option<&ProjectSnapshot> {
        self.snapshot.as_ref()
    }

    pub fn desk(&self) -> &Desk {
        &self.desk
    }

    /// Canonical path of the open project.
    pub fn project_path(&self) -> Option<&str> {
        self.snapshot.as_ref().map(|s| s.project.path.as_str())
    }

    /// Scenes in reading order.
    pub fn scenes(&self) -> Vec<&SceneView> {
        let mut scenes: Vec<&SceneView> = self
            .snapshot
            .as_ref()
            .map(|s| s.scenes.iter().collect())
            .unwrap_or_default();
        scenes.sort_by_key(|s| s.position);
        scenes
    }

    /// True while the editor holds prose the backend has not confirmed: an
    /// unsaved draft or a failed save. Every transition that could drop
    /// prose consults this.
    pub fn is_dirty(&self) -> bool {
        self.desk.save_state != SaveState::Clean
    }

    // ------------------------------------------------------------ project

    fn refuse_if_dirty(&self, action: &str) -> Result<(), String> {
        if self.is_dirty() {
            return Err(format!(
                "Save or discard the unsaved scene before you {action}"
            ));
        }
        Ok(())
    }

    fn adopt_project(&mut self, snapshot: ProjectSnapshot) {
        self.snapshot = Some(snapshot);
        self.desk = Desk::default();
        self.checkpoints = Checkpoints::default();
        self.kits = Kits::default();
        self.divergences = Divergences::default();
        self.returns = TranslatorReturns::default();
        self.ledger = Ledger::default();
        self.markers = Markers::default();
        self.notebook = Notebook::default();
        self.names = Names::default();
        self.plan = Plan::default();
        self.checks = Checks::default();
        self.voices = Voices::default();
        self.here = Here::default();
        self.lines = StoryLines::default();
        self.refresh_checkpoints();
        self.refresh_translator_notes();
        self.refresh_drafts_waiting();
    }

    /// B-13: the scenes, other than the one on the Desk, that have an
    /// unsaved draft in the journal from an earlier run, as (id, title).
    /// Opening one offers its draft back.
    pub fn drafts_waiting(&self) -> Vec<(String, String)> {
        self.drafts_waiting
            .iter()
            .filter(|id| self.desk.active_scene.as_deref() != Some(id.as_str()))
            .filter_map(|id| self.scene(id).map(|s| (id.clone(), s.title.clone())))
            .collect()
    }

    fn refresh_drafts_waiting(&mut self) {
        self.drafts_waiting = match self.project_path() {
            Some(path) => recovery::journal_list(path.to_string(), &self.journal)
                .map(|list| list.into_iter().map(|d| d.scene_id).collect())
                .unwrap_or_default(),
            None => Vec::new(),
        };
    }

    /// Create a project and open it. Refused while the Desk is dirty.
    pub fn create_project(&mut self, path: &str, title: &str, kind: &str) -> Result<(), String> {
        self.refuse_if_dirty("create another project")?;
        let snapshot =
            session::create_series(path.into(), title.into(), kind.into(), &self.studio)?;
        self.adopt_project(snapshot);
        Ok(())
    }

    /// Open a project. Refused while the Desk is dirty.
    pub fn open_project(&mut self, path: &str) -> Result<(), String> {
        self.refuse_if_dirty("open another project")?;
        let snapshot = session::open_series(path.into(), &self.studio)?;
        self.adopt_project(snapshot);
        Ok(())
    }

    /// Fork the open project into `path` and switch to the fork. Refused
    /// while the Desk is dirty: the fork copies saved state, so unsaved
    /// prose would be left behind without the author deciding that.
    pub fn fork_project(&mut self, path: &str, title: &str) -> Result<(), String> {
        self.refuse_if_dirty("fork the project")?;
        // The `project_fork` action writes the fork; the fork is then the
        // open project.
        let done = self
            .panel_action(
                "project_fork",
                &serde_json::json!({ "title": title, "out": path }),
            )
            .map_err(refused_text)?;
        let fork = done["path"].as_str().unwrap_or(path).to_string();
        let snapshot = session::open_series(fork, &self.studio)?;
        self.adopt_project(snapshot);
        Ok(())
    }

    /// Close the project. Refused while the Desk is dirty. Journal entries
    /// are durable and are not touched: a later open offers them again.
    pub fn close_project(&mut self) -> Result<(), String> {
        self.refuse_if_dirty("close the project")?;
        session::close_series(&self.studio)?;
        self.snapshot = None;
        self.desk = Desk::default();
        self.checkpoints = Checkpoints::default();
        self.kits = Kits::default();
        self.divergences = Divergences::default();
        self.returns = TranslatorReturns::default();
        self.drafts_waiting.clear();
        Ok(())
    }

    /// Install a snapshot a backend call returned. Every mutation returns
    /// the whole snapshot; panels read from here.
    pub fn hydrate(&mut self, snapshot: ProjectSnapshot) {
        self.snapshot = Some(snapshot);
    }

    /// Create a scene. `chapter` and `scene` are 1-based; zero is refused,
    /// because position zero is reserved for chapter starts.
    pub fn create_scene(&mut self, title: &str, chapter: u32, scene: u16) -> Result<(), String> {
        self.create_scene_in_book(title, 1, chapter, scene)
    }

    /// A scene in a book of a series: book, chapter and scene from 1.
    pub fn create_scene_in_book(
        &mut self,
        title: &str,
        book: u16,
        chapter: u32,
        scene: u16,
    ) -> Result<(), String> {
        if book == 0 || chapter == 0 || scene == 0 {
            return Err("Book, chapter and scene numbers start at 1".to_string());
        }
        // The `scene_add` action.
        self.panel_action(
            "scene_add",
            &serde_json::json!({ "title": title, "book": book, "chapter": chapter, "scene": scene }),
        )
        .map(|_| ())
        .map_err(|refused| refused.to_string())
    }

    // --------------------------------------------------------------- desk

    fn scene(&self, id: &str) -> Option<&SceneView> {
        self.snapshot.as_ref()?.scenes.iter().find(|s| s.id == id)
    }

    fn load_scene(&mut self, scene: SceneView) {
        self.desk = Desk {
            active_scene: Some(scene.id.clone()),
            active_title: scene.title,
            saved_text: scene.text.clone(),
            draft: scene.text,
            ..Desk::default()
        };
        self.offer_recovery();
        self.refresh_markers();
        self.refresh_plan_context();
        self.refresh_here();
        self.refresh_drafts_waiting();
    }

    /// Read the journal entry for the active scene and offer it when it
    /// holds text that differs from the saved scene.
    fn offer_recovery(&mut self) {
        let (Some(path), Some(scene)) = (
            self.project_path().map(str::to_string),
            self.desk.active_scene.clone(),
        ) else {
            return;
        };
        match recovery::journal_read(path, scene, &self.journal) {
            Ok(record) => {
                self.desk.recovery = record.filter(|r| r.draft != self.desk.saved_text);
                self.desk.journal_error = None;
            }
            Err(error) => {
                self.desk.recovery = None;
                self.desk.journal_error = Some(error);
            }
        }
    }

    /// Open a scene on the Desk. Refuses to clobber unsaved work: the
    /// request is parked in `pending_navigation` and `false` is returned.
    pub fn open_scene(&mut self, id: &str) -> bool {
        if self.is_dirty() {
            self.desk.pending_navigation = Some(id.to_string());
            return false;
        }
        let Some(scene) = self.scene(id).cloned() else {
            return false;
        };
        self.load_scene(scene);
        true
    }

    /// The editor's text changed.
    pub fn edit(&mut self, text: &str) {
        if self.desk.active_scene.is_none() || text == self.desk.draft {
            return;
        }
        self.desk.draft = text.to_string();
        // Dirty even when the text is typed back to the saved text: the
        // author leaves that state by saving or by an explicit discard.
        self.desk.save_state = SaveState::Dirty;
        self.desk.journal_due = true;
        self.refresh_early_names();
    }

    /// Explicit save. On success the snapshot is replaced by the backend's
    /// and the editor adopts the saved text; on failure the draft is kept,
    /// the error is surfaced and the draft is journaled at once.
    pub fn save(&mut self) -> bool {
        let Some(scene_id) = self.desk.active_scene.clone() else {
            return false;
        };
        if self.snapshot.is_none() {
            return false;
        }
        let saved = self
            .studio
            .author_action(
                "scene_save",
                &serde_json::json!({ "scene": scene_id, "text": self.desk.draft }),
            )
            .map_err(|refused| refused.message)
            .and_then(|_| session::get_snapshot(&self.studio));
        match saved {
            Ok(snapshot) => {
                let saved = snapshot
                    .scenes
                    .iter()
                    .find(|s| s.id == scene_id)
                    .map(|s| s.text.clone())
                    .unwrap_or_else(|| self.desk.draft.clone());
                self.snapshot = Some(snapshot);
                self.desk.saved_text = saved;
                self.desk.save_error = None;
                self.desk.save_state = if self.desk.draft == self.desk.saved_text {
                    SaveState::Clean
                } else {
                    SaveState::Dirty
                };
                self.desk.journal_due = false;
                if self.desk.save_state == SaveState::Clean {
                    self.journal_cleanup();
                } else {
                    self.journal_write();
                }
                // A save can move a marker's words out from under it,
                // and change who the scene mentions.
                self.refresh_markers();
                self.refresh_here();
                true
            }
            Err(error) => {
                self.desk.save_state = SaveState::Error;
                self.desk.save_error = Some(error);
                // A failed save on an unchanged editor has nothing to
                // protect, and must not write a draft-equals-base entry
                // over an undecided recovery offer.
                if self.desk.draft != self.desk.saved_text {
                    self.journal_write();
                }
                false
            }
        }
    }

    /// May the Desk move to `id` now? When prose is unconfirmed the request
    /// is parked and `false` is returned.
    pub fn try_navigate(&mut self, id: &str) -> bool {
        if self.is_dirty() {
            self.desk.pending_navigation = Some(id.to_string());
            return false;
        }
        true
    }

    /// The author chose to discard and switch. Abandons only the origin
    /// scene's unsaved draft, then loads the target's saved text and title
    /// from the snapshot. A target that is no longer in the snapshot
    /// refuses safely: nothing is discarded and `false` is returned.
    pub fn confirm_navigation(&mut self) -> bool {
        let Some(target_id) = self.desk.pending_navigation.take() else {
            return true;
        };
        let Some(target) = self.scene(&target_id).cloned() else {
            return false;
        };
        self.journal_discard_active();
        self.load_scene(target);
        true
    }

    pub fn cancel_navigation(&mut self) {
        self.desk.pending_navigation = None;
    }

    /// Dismiss a save error; the draft stays dirty.
    pub fn clear_error(&mut self) {
        if self.desk.save_state == SaveState::Error {
            self.desk.save_error = None;
            self.desk.save_state = if self.desk.draft == self.desk.saved_text {
                SaveState::Clean
            } else {
                SaveState::Dirty
            };
        }
    }

    /// The author chose to abandon the active scene's unsaved draft and go
    /// back to the saved text (for example "discard and continue" before a
    /// fork). Removes the scene's journal entry.
    pub fn discard_draft(&mut self) {
        if self.desk.active_scene.is_none() {
            return;
        }
        self.journal_discard_active();
        self.desk.draft = self.desk.saved_text.clone();
        self.desk.save_state = SaveState::Clean;
        self.desk.save_error = None;
        self.desk.recovery = None;
        self.desk.journal_due = false;
    }

    // ------------------------------------------------------------ journal

    fn journal_scope(&self) -> Option<(String, String)> {
        Some((
            self.project_path()?.to_string(),
            self.desk.active_scene.clone()?,
        ))
    }

    /// Journal the draft if it changed since the last write. The shell
    /// calls this from a short timer after typing stops, and before the
    /// window closes.
    pub fn flush_journal(&mut self) {
        if !self.desk.journal_due {
            return;
        }
        self.desk.journal_due = false;
        // An editor back at its confirmed base has no unsaved text. Writing
        // a draft-equals-base entry could replace an undecided recovery
        // offer without the author deciding anything.
        if self.desk.draft == self.desk.saved_text {
            return;
        }
        self.journal_write();
    }

    /// True when a journal write is waiting for [`Self::flush_journal`].
    pub fn journal_due(&self) -> bool {
        self.desk.journal_due
    }

    fn journal_write(&mut self) {
        let Some((path, scene)) = self.journal_scope() else {
            return;
        };
        let result = recovery::journal_read(path.clone(), scene.clone(), &self.journal).and_then(
            |current| {
                recovery::journal_record(
                    path,
                    scene,
                    self.desk.draft.clone(),
                    self.desk.saved_text.clone(),
                    current.map(|r| r.generation).unwrap_or(0),
                    &self.journal,
                )
            },
        );
        self.desk.journal_error = result.err();
    }

    /// After a clean save: drop the entry only when it holds exactly the
    /// saved text, through its own generation.
    fn journal_cleanup(&mut self) {
        self.remove_confirmed_draft();
        self.refresh_drafts_waiting();
    }

    fn remove_confirmed_draft(&mut self) {
        let Some((path, scene)) = self.journal_scope() else {
            return;
        };
        let saved = self.desk.saved_text.clone();
        let result = recovery::journal_read(path.clone(), scene.clone(), &self.journal).and_then(
            |current| match current {
                Some(record) if record.draft == saved => {
                    recovery::journal_discard(path, scene, record.generation, &self.journal)
                        .map(|_| ())
                }
                _ => Ok(()),
            },
        );
        self.desk.journal_error = result.err();
        if self.desk.journal_error.is_none() {
            // A clean save also settles any offer for this scene whose text
            // is now the saved text.
            if self
                .desk
                .recovery
                .as_ref()
                .is_some_and(|r| r.draft == saved)
            {
                self.desk.recovery = None;
            }
        }
    }

    fn journal_discard_active(&mut self) {
        let Some((path, scene)) = self.journal_scope() else {
            return;
        };
        let result = recovery::journal_read(path.clone(), scene.clone(), &self.journal).and_then(
            |current| match current {
                Some(record) => {
                    recovery::journal_discard(path, scene, record.generation, &self.journal)
                        .map(|_| ())
                }
                None => Ok(()),
            },
        );
        self.desk.journal_error = result.err();
    }

    /// Whether the offered draft was typed on a saved text that has changed
    /// since: restoring it would replace a newer save. The shell warns, and
    /// restore stays the author's choice.
    pub fn recovery_base_changed(&self) -> bool {
        self.desk
            .recovery
            .as_ref()
            .is_some_and(|record| record.base_text != self.desk.saved_text)
    }

    /// Apply the offered recovered draft. The editor stays dirty until the
    /// author saves; the journal keeps the entry.
    pub fn restore_recovery(&mut self) {
        let Some(record) = self.desk.recovery.take() else {
            return;
        };
        // A record for another scene is never restorable into this editor.
        if self.desk.active_scene.as_deref() != Some(record.scene_id.as_str()) {
            self.desk.recovery = Some(record);
            return;
        }
        self.desk.draft = record.draft;
        self.desk.save_state = SaveState::Dirty;
        self.desk.save_error = None;
        self.desk.journal_due = false;
    }

    /// Explicitly discard the offered recovered draft: removes exactly that
    /// entry. If the entry was replaced meanwhile, the newer one is offered.
    pub fn discard_recovery(&mut self) {
        self.discard_offered_draft();
        self.refresh_drafts_waiting();
    }

    fn discard_offered_draft(&mut self) {
        let (Some(record), Some((path, scene))) =
            (self.desk.recovery.clone(), self.journal_scope())
        else {
            return;
        };
        match recovery::journal_discard(
            path.clone(),
            scene.clone(),
            record.generation,
            &self.journal,
        ) {
            Ok(true) => {
                self.desk.recovery = None;
                self.desk.journal_error = None;
            }
            Ok(false) => self.offer_recovery(),
            Err(error) => self.desk.journal_error = Some(error),
        }
    }

    /// Detailed waiting drafts for all scenes in this project (including byte
    /// counts, timestamps, and positions) so the recovery banner can show full
    /// details and offer per-scene discard.
    pub fn drafts_waiting_details(&self) -> Vec<DraftWaitingInfo> {
        let Some(path) = self.project_path() else {
            return Vec::new();
        };
        let Ok(list) = recovery::journal_list(path.to_string(), &self.journal) else {
            return Vec::new();
        };
        let mut out = Vec::new();
        for summary in list {
            let record =
                recovery::journal_read(path.to_string(), summary.scene_id.clone(), &self.journal)
                    .ok()
                    .flatten();
            let scene = self.scene(&summary.scene_id);
            out.push(DraftWaitingInfo {
                scene_id: summary.scene_id,
                scene_title: scene.map(|s| s.title.clone()).unwrap_or_default(),
                position: scene.map(|s| s.position.to_string()).unwrap_or_default(),
                updated_at: summary.updated_at,
                draft_bytes: summary.draft_bytes,
                saved_bytes: scene.map(|s| s.text.len()).unwrap_or(0),
                generation: record.map(|r| r.generation).unwrap_or(0),
            });
        }
        out
    }

    /// Explicitly discard a waiting journaled draft for any scene in the open
    /// project (not only the active scene).
    pub fn discard_waiting_draft(&mut self, scene_id: &str) -> Result<bool, String> {
        let Some(path) = self.project_path().map(str::to_string) else {
            return Err("No project open".to_string());
        };
        let current = recovery::journal_read(path.clone(), scene_id.to_string(), &self.journal)?;
        let Some(record) = current else {
            return Ok(false);
        };
        let removed = recovery::journal_discard(
            path,
            scene_id.to_string(),
            record.generation,
            &self.journal,
        )?;
        if removed {
            if self.desk.active_scene.as_deref() == Some(scene_id) {
                self.desk.recovery = None;
            }
            self.refresh_drafts_waiting();
        }
        Ok(removed)
    }

    // -------------------------------------------------------- checkpoints

    pub fn checkpoints(&self) -> &Checkpoints {
        &self.checkpoints
    }

    /// Reload the history. A project with no checkpoint yet has no
    /// repository; that shows as an empty history, not as an error.
    pub fn refresh_checkpoints(&mut self) {
        if self.snapshot.is_none() {
            self.checkpoints = Checkpoints::default();
            return;
        }
        // The `checkpoint_list` action. A project with no checkpoint yet
        // lists none.
        match self.panel_action("checkpoint_list", &serde_json::json!({})) {
            Ok(found) => {
                let history: Vec<byron_git::Checkpoint> =
                    serde_json::from_value(found["checkpoints"].clone()).unwrap_or_default();
                self.checkpoints.has_history = !history.is_empty();
                self.checkpoints.history = history;
                self.checkpoints.error = None;
            }
            Err(refused) => self.checkpoints.error = Some(refused.message),
        }
    }

    /// Operations that read or write project files (checkpoints, kits,
    /// publishing, imports) work from saved state. Unsaved prose is saved
    /// first, with one save. If that save fails the operation does not run,
    /// the draft is kept, and the save error is the reason given.
    fn ensure_saved(&mut self) -> Result<(), String> {
        if self.is_dirty() && !self.save() {
            return Err(self
                .desk
                .save_error
                .clone()
                .unwrap_or_else(|| "Save failed; retry the operation.".to_string()));
        }
        Ok(())
    }

    /// Record the saved state of the project as a checkpoint. Unsaved prose
    /// is saved first, so the checkpoint holds what the author sees.
    pub fn checkpoint(&mut self, message: &str) -> Result<(), String> {
        if message.trim().is_empty() {
            return Err("Write a message for the checkpoint".to_string());
        }
        // The `checkpoint_record` action; it saves the Desk first.
        match self.panel_action(
            "checkpoint_record",
            &serde_json::json!({ "message": message }),
        ) {
            Ok(done) => {
                let text = |key: &str| done[key].as_str().unwrap_or_default().to_string();
                self.checkpoints.last = Some(session::CheckpointReport {
                    id: text("id"),
                    archive_path: text("archive_path"),
                    manuscript_path: text("manuscript_path"),
                });
                self.checkpoints.pending = None;
                self.refresh_checkpoints();
                Ok(())
            }
            Err(refused) => {
                let error = refused_text(refused);
                self.checkpoints.error = Some(error.clone());
                Err(error)
            }
        }
    }

    /// Compute the saved changes since the last checkpoint. Before the
    /// first checkpoint there is nothing to compare with; that is an empty
    /// result, not an error.
    pub fn load_pending_changes(&mut self) {
        if self.snapshot.is_none() {
            return;
        }
        if let Err(error) = self.ensure_saved() {
            self.checkpoints.error = Some(error);
            return;
        }
        // The `checkpoint_pending` action.
        match self.panel_action("checkpoint_pending", &serde_json::json!({})) {
            Ok(found) => {
                self.checkpoints.pending =
                    Some(found["patch"].as_str().unwrap_or_default().to_string());
                self.checkpoints.error = None;
            }
            Err(refused) => self.checkpoints.error = Some(refused.message),
        }
    }

    /// Restore a checkpoint into `destination` as a new project and switch
    /// to that copy. The open project is never modified. Refused without a
    /// destination. Unsaved prose is saved first, and if that fails nothing
    /// is restored. On failure the current project stays open and the error
    /// is recorded.
    pub fn restore_checkpoint(&mut self, commit_id: &str, destination: &str) -> Result<(), String> {
        if destination.trim().is_empty() {
            return Err("Choose an empty folder to restore the checkpoint into".to_string());
        }
        self.ensure_saved()?;
        if self.project_path().is_none() {
            return Err("No project open".to_string());
        }
        // The `checkpoint_restore` action writes the copy; the copy is then
        // the open project, with its own history.
        let result = self
            .panel_action(
                "checkpoint_restore",
                &serde_json::json!({ "id": commit_id, "out": destination }),
            )
            .map_err(refused_text)
            .and_then(|done| {
                let path = done["path"].as_str().unwrap_or(destination).to_string();
                session::open_series(path, &self.studio)
            });
        match result {
            Ok(snapshot) => {
                self.adopt_project(snapshot);
                Ok(())
            }
            Err(error) => {
                self.checkpoints.error = Some(error.clone());
                Err(error)
            }
        }
    }

    // --------------------------------------------------------------- kits

    pub fn kits(&self) -> &Kits {
        &self.kits
    }

    fn kit_result<T>(&mut self, result: Result<T, String>) -> Result<T, String> {
        self.kits.error = result.as_ref().err().cloned();
        result
    }

    /// Export a kit. `scope` is `author`, `reader` or `translator`; the
    /// last two need `upto` (`b.c.s[.p]`), and the author archive sends no
    /// bound. Unsaved prose is saved first.
    ///
    /// The bound is compared with chunk positions, which carry a paragraph
    /// number, and `1.1.1` sorts before `1.1.1.1`. So a bound of `1.1.1`
    /// includes none of that scene's prose; "through scene 1.1.1" is a bound
    /// in the next scene, or a high paragraph such as `1.1.1.9999`.
    pub fn export_kit(&mut self, scope: &str, upto: &str, out: &str) -> Result<(), String> {
        // `archive_export` for the author, `kit_export` for the others;
        // both save the Desk first.
        let result = if scope == "author" {
            self.panel_action("archive_export", &serde_json::json!({ "out": out }))
        } else if upto.trim().is_empty() {
            Err(crate::actions::ActionError::new(
                format!("A {scope} kit needs a bound."),
                "Say how far it goes: through a scene, through a chapter, or an exact position.",
            ))
        } else {
            self.panel_action(
                "kit_export",
                &serde_json::json!({ "scope": scope, "upto": upto.trim(), "out": out }),
            )
        };
        let result = result.map_err(refused_text);
        let done = self.kit_result(result)?;
        self.kits.exported = Some(session::ExportReport {
            path: done["path"].as_str().unwrap_or(out).to_string(),
            scope: scope.to_string(),
        });
        Ok(())
    }

    /// Publish the manuscript into `out`, a fresh folder. `format` is
    /// `markdown` (one file per scene), `html` (`manuscript.html`) or `docx`
    /// (`manuscript.docx`). Unsaved prose is saved first.
    pub fn publish(&mut self, format: &str, out: &str) -> Result<(), String> {
        // The `publish` action; it saves the Desk first.
        let result = self
            .panel_action(
                "publish",
                &serde_json::json!({ "format": format, "out": out }),
            )
            .map_err(refused_text);
        let done = self.kit_result(result)?;
        self.kits.published = Some(done["path"].as_str().unwrap_or(out).to_string());
        Ok(())
    }

    /// Import a `.byron` folder or (with `manuscript`) a Markdown
    /// manuscript folder into the open project. Unsaved prose is saved
    /// first; if that fails nothing is imported. Afterwards the clean
    /// editor reloads the active scene, so a later save cannot write
    /// pre-import text back over imported text.
    pub fn import(&mut self, path: &str, manuscript: bool) -> Result<(), String> {
        // `manuscript_import` or `archive_import`; both save the Desk first,
        // and a clean editor takes up the imported text.
        let name = if manuscript {
            "manuscript_import"
        } else {
            "archive_import"
        };
        let result = self
            .panel_action(name, &serde_json::json!({ "path": path }))
            .map_err(refused_text);
        let done = self.kit_result(result)?;
        let count = |key: &str| done["imported"][key].as_u64().unwrap_or(0) as usize;
        self.kits.imported = Some(session::ImportReportWire {
            entities: count("entities"),
            aliases: count("aliases"),
            facts: count("facts"),
            threads: count("threads"),
            markers: count("markers"),
            scenes: count("scenes"),
            nodes: count("plan_nodes"),
            phases: count("phases"),
            notebook: count("notebook"),
            proposals: count("proposals"),
        });
        self.resync_clean_editor();
        Ok(())
    }

    /// Reload the active scene's text from the snapshot when the editor is
    /// clean. A dirty editor is never touched.
    fn resync_clean_editor(&mut self) {
        if self.is_dirty() {
            return;
        }
        let Some(id) = self.desk.active_scene.clone() else {
            return;
        };
        match self.scene(&id).cloned() {
            Some(scene) => {
                self.desk.active_title = scene.title;
                self.desk.saved_text = scene.text.clone();
                self.desk.draft = scene.text;
            }
            None => self.desk = Desk::default(),
        }
    }

    /// Compare two kit folders by id.
    pub fn diff_kits(&mut self, a: &str, b: &str) -> Result<(), String> {
        // The `kit_diff` action.
        let result = self
            .panel_action("kit_diff", &serde_json::json!({ "old": a, "new": b }))
            .map_err(refused_text);
        let done = self.kit_result(result)?;
        let text =
            |v: &serde_json::Value, key: &str| v[key].as_str().unwrap_or_default().to_string();
        self.kits.diff = Some(
            done["changes"]
                .as_array()
                .map(|changes| {
                    changes
                        .iter()
                        .map(|c| session::KitDiffWire {
                            table: text(c, "table"),
                            id: text(c, "id"),
                            change: text(c, "change"),
                        })
                        .collect()
                })
                .unwrap_or_default(),
        );
        Ok(())
    }

    /// Resolve a bound to the position the exporter compares against, and
    /// describe it.
    fn resolve_bound(&self, bound: &KitBound) -> Result<(byron_studio::Position, String), String> {
        use byron_studio::Position;
        match bound {
            KitBound::ThroughScene(id) => {
                let scene = self
                    .scene(id)
                    .ok_or_else(|| "Choose the last scene the kit should include".to_string())?;
                let p = scene.position;
                Ok((
                    Position::para_pos(p.book, p.chapter, p.scene, u32::MAX),
                    format!("through scene {p} ({})", scene.title),
                ))
            }
            KitBound::ThroughChapter(chapter) => {
                if *chapter == 0 {
                    return Err("Chapter numbers start at 1".to_string());
                }
                Ok((
                    Position::end_of_chapter(1, *chapter),
                    format!("through chapter {chapter}"),
                ))
            }
            KitBound::Exact(text) => {
                let text = text.trim();
                if text.is_empty() {
                    return Err("Type a position (b.c.s.p)".to_string());
                }
                let position = Position::parse(text).map_err(|e| e.to_string())?;
                Ok((position, format!("up to exactly {position}")))
            }
        }
    }

    /// What a Reader or Translator kit with this bound would contain. It
    /// counts with the same chunker the store uses, over the text an export
    /// would see: the saved scenes, with the active scene's unsaved draft in
    /// place of its saved text, because an export saves first.
    pub fn preview_kit(&self, bound: &KitBound) -> Result<KitPreview, String> {
        use byron_studio::Position;
        let (upto, description) = self.resolve_bound(bound)?;
        let mut preview = KitPreview {
            upto: upto.to_string(),
            description,
            scenes: 0,
            total_scenes: 0,
            chunks: 0,
            total_chunks: 0,
            last_scene: None,
        };
        for scene in self.scenes() {
            let text = if self.desk.active_scene.as_deref() == Some(scene.id.as_str()) {
                self.desk.draft.as_str()
            } else {
                scene.text.as_str()
            };
            let total = byron_core::chunker::split_text(text).len();
            let p = scene.position;
            let inside = (1..=total as u32)
                .filter(|para| Position::para_pos(p.book, p.chapter, p.scene, *para).within(&upto))
                .count();
            preview.total_scenes += 1;
            preview.total_chunks += total;
            preview.chunks += inside;
            if inside > 0 {
                preview.scenes += 1;
                preview.last_scene = Some(format!("{p} {}", scene.title));
            }
        }
        Ok(preview)
    }

    /// Export a Reader or Translator kit up to a bound given as the author
    /// means it. See [`KitBound`].
    pub fn export_kit_through(
        &mut self,
        scope: &str,
        bound: &KitBound,
        out: &str,
    ) -> Result<(), String> {
        let resolved = self.resolve_bound(bound).map(|(upto, _)| upto.to_string());
        let upto = self.kit_result(resolved)?;
        self.export_kit(scope, &upto, out)
    }

    // -------------------------------------------------------------- canon

    /// Add an entity, or rename the one with `id`: the
    /// `canon_record_entity` action. A name and kind that is already taken
    /// is refused; [`Workspace::add_namesake`] is the author saying a
    /// second one is meant. Returns the entity's id.
    pub fn save_entity(
        &mut self,
        id: Option<&str>,
        kind: byron_studio::EntityKind,
        canonical: &str,
        notes: &str,
    ) -> Result<String, String> {
        self.record_entity(id, kind, canonical, notes, false)
            .map_err(|refused| refused.to_string())
    }

    /// Add an entity although one of this name and kind exists.
    pub fn add_namesake(
        &mut self,
        kind: byron_studio::EntityKind,
        canonical: &str,
        notes: &str,
    ) -> Result<String, String> {
        self.record_entity(None, kind, canonical, notes, true)
            .map_err(|refused| refused.to_string())
    }

    /// As [`Workspace::save_entity`], keeping the refusal's two parts, so
    /// a shell can tell "the name is taken" from other failures and offer
    /// the choice.
    pub fn record_entity(
        &mut self,
        id: Option<&str>,
        kind: byron_studio::EntityKind,
        canonical: &str,
        notes: &str,
        allow_same_name: bool,
    ) -> Result<String, crate::actions::ActionError> {
        let mut args = serde_json::json!({
            "name": canonical.trim(),
            "kind": byron_core::scope::kind_str(kind),
        });
        if allow_same_name {
            args["allow_same_name"] = serde_json::json!(true);
        }
        if let Some(id) = id {
            args["id"] = serde_json::json!(id);
        }
        if !notes.is_empty() {
            args["notes"] = serde_json::json!(notes);
        }
        let saved = self.panel_action("canon_record_entity", &args)?;
        Ok(saved["id"].as_str().unwrap_or_default().to_string())
    }

    /// Record a name with the window in which the reader uses it: the
    /// `canon_record_alias` action. `known_until` and `register` may be
    /// empty. The same name for the same entity is the same alias.
    pub fn save_alias(
        &mut self,
        entity: &str,
        name: &str,
        known_from: &str,
        known_until: &str,
        register: &str,
    ) -> Result<(), String> {
        let mut args = serde_json::json!({
            "entity": entity, "name": name.trim(), "known_from": known_from.trim(),
        });
        if !known_until.trim().is_empty() {
            args["known_until"] = serde_json::json!(known_until.trim());
        }
        if !register.trim().is_empty() {
            args["register"] = serde_json::json!(register.trim());
        }
        self.panel_action("canon_record_alias", &args)
            .map(|_| ())
            .map_err(|refused| refused.to_string())
    }

    /// Create or edit a fact. See [`FactInput`]. Returns the fact's id. On
    /// failure nothing changes and the caller keeps its form input.
    pub fn save_fact(&mut self, input: &FactInput) -> Result<String, String> {
        // The `canon_record_fact` action. For an edit, the action keeps
        // whatever is not sent; `true_until` and `note` are sent even when
        // empty, because an emptied field means "clear it".
        let mut args = serde_json::json!({
            "subject": input.subject,
            "predicate": input.predicate.trim(),
            "true_from": input.true_from.trim(),
            "revealed_at": input.revealed_at.trim(),
            "note": input.note,
        });
        if let Some(when) = &input.when {
            args["when"] = serde_json::json!(when.trim());
        }
        if let Some(known_by) = &input.known_by {
            args["known_by"] = serde_json::json!(known_by.join(","));
        }
        if !input.confidence.is_empty() {
            args["confidence"] = serde_json::json!(input.confidence);
        }
        args[if input.object_is_entity {
            "object_entity"
        } else {
            "object"
        }] = serde_json::json!(input.object);
        if let Some(id) = &input.id {
            args["id"] = serde_json::json!(id);
            args["true_until"] = serde_json::json!(input.true_until.trim());
        } else if !input.true_until.trim().is_empty() {
            args["true_until"] = serde_json::json!(input.true_until.trim());
        }
        if let Some(source) = &input.imported_from {
            args["source"] = serde_json::json!(source);
        }
        let saved = self
            .panel_action("canon_record_fact", &args)
            .map_err(|refused| refused.to_string())?;
        Ok(saved["fact"]["id"].as_str().unwrap_or_default().to_string())
    }

    // -------------------------------------------------------- divergences

    pub fn divergences(&self) -> &Divergences {
        &self.divergences
    }

    /// Only a fix-it fork has a reference to compare with.
    pub fn is_fix_it(&self) -> bool {
        self.snapshot
            .as_ref()
            .is_some_and(|s| s.project.kind == "fix_it" && s.project.source_path.is_some())
    }

    /// Compare this fix-it project's canon with its reference. Read-only on
    /// both sides. A failed comparison keeps any earlier report and records
    /// the error.
    pub fn compare_divergences(&mut self) -> Result<(), String> {
        // The `divergence_compare` action.
        match self.panel_action("divergence_compare", &serde_json::json!({})) {
            Ok(found) => {
                self.divergences.report =
                    Some(serde_json::from_value(found).map_err(|e| e.to_string())?);
                self.divergences.error = None;
                Ok(())
            }
            Err(refused) => {
                let error = refused_text(refused);
                self.divergences.error = Some(error.clone());
                Err(error)
            }
        }
    }

    /// Record the author's decision on one compared fact: intentional
    /// (`accepted`) or not (`rejected`), with a written reason. The
    /// decision carries the exact versions and paths of the comparison it
    /// was taken from; the backend re-checks them. Nothing in the canon is
    /// changed either way. On refusal the report is kept.
    pub fn decide_divergence(
        &mut self,
        fact_id: &str,
        intentional: bool,
        reason: &str,
    ) -> Result<(), String> {
        if reason.trim().is_empty() {
            return Err("Write why this difference is or is not intentional".to_string());
        }
        let report = self
            .divergences
            .report
            .as_ref()
            .ok_or_else(|| "Compare with the reference first".to_string())?;
        if !report.rows.iter().any(|row| row.fact == fact_id) {
            return Err("That fact is not in the comparison; compare again".to_string());
        }
        // The `divergence_decide` action, then the comparison again.
        let decided = self.panel_action(
            "divergence_decide",
            &serde_json::json!({ "fact": fact_id, "intentional": intentional, "reason": reason.trim() }),
        );
        match decided {
            Ok(_) => self.compare_divergences(),
            Err(refused) => {
                let error = refused_text(refused);
                self.divergences.error = Some(error.clone());
                Err(error)
            }
        }
    }

    // -------------------------------------------------- translator returns

    pub fn translator_returns(&self) -> &TranslatorReturns {
        &self.returns
    }

    /// Reload the notes with their current target status. A failed reload
    /// keeps the notes already shown.
    pub fn refresh_translator_notes(&mut self) {
        if self.snapshot.is_none() {
            self.returns = TranslatorReturns::default();
            return;
        }
        // The `returns_list` action.
        match self.panel_action("returns_list", &serde_json::json!({})) {
            Ok(found) => {
                self.returns.notes =
                    serde_json::from_value(found["notes"].clone()).unwrap_or_default();
            }
            Err(refused) => self.returns.error = Some(refused.message),
        }
    }

    /// Import a translator-returns file into the review queue. Unsaved
    /// prose is saved first. Importing writes no canon and no prose; the
    /// notes arrive pending. On failure nothing is imported and the error
    /// is kept for the panel.
    pub fn import_translator_notes(&mut self, file: &str) -> Result<(), String> {
        if self.project_path().is_none() {
            return Err("No project open".to_string());
        }
        // The `returns_import` action; it saves the Desk first.
        match self.panel_action("returns_import", &serde_json::json!({ "path": file })) {
            Ok(done) => {
                let count = |key: &str| done[key].as_u64().unwrap_or(0) as usize;
                self.returns.imported =
                    Some(byron_studio::translator_returns::TranslatorImportReport {
                        total: count("total"),
                        imported: count("imported"),
                        duplicates: count("duplicates"),
                    });
                self.returns.error = None;
                self.refresh_translator_notes();
                Ok(())
            }
            Err(refused) => {
                let error = refused_text(refused);
                self.returns.error = Some(error.clone());
                Err(error)
            }
        }
    }

    /// Resolve (`true`) or reject (`false`) a pending note, by its queue
    /// id. A decision changes only the note's status.
    pub fn decide_translator_note(
        &mut self,
        proposal_id: &str,
        resolve: bool,
    ) -> Result<(), String> {
        if self.project_path().is_none() {
            return Err("No project open".to_string());
        }
        // The `returns_decide` action.
        let decision = if resolve { "resolve" } else { "reject" };
        match self.panel_action(
            "returns_decide",
            &serde_json::json!({ "id": proposal_id, "decision": decision }),
        ) {
            Ok(_) => {
                self.returns.error = None;
                self.refresh_translator_notes();
                Ok(())
            }
            Err(refused) => {
                let error = refused_text(refused);
                self.returns.error = Some(error.clone());
                Err(error)
            }
        }
    }

    // -------------------------------------------------------------- closing

    /// Ask to close the project or the window. With nothing unsaved it
    /// happens (for the project) or may go ahead (for the window) and
    /// `true` is returned. With unsaved prose nothing is closed and nothing
    /// is discarded: the request waits in [`Desk::pending_close`] for the
    /// author's choice, and `false` is returned.
    pub fn request_close(&mut self, target: CloseTarget) -> Result<bool, String> {
        self.flush_journal();
        if self.is_dirty() {
            self.desk.pending_close = Some(target);
            return Ok(false);
        }
        if target == CloseTarget::Project {
            self.close_project()?;
        }
        Ok(true)
    }

    /// Answer a waiting close request. Returns what may now close, or
    /// `None` when nothing closes (the author kept editing, or nothing was
    /// waiting). `Save` that fails closes nothing, keeps the draft and the
    /// request, and returns the save error.
    pub fn resolve_close(&mut self, choice: CloseChoice) -> Result<Option<CloseTarget>, String> {
        let Some(target) = self.desk.pending_close else {
            return Ok(None);
        };
        match choice {
            CloseChoice::Keep => {
                self.desk.pending_close = None;
                return Ok(None);
            }
            CloseChoice::Save => self.ensure_saved()?,
            CloseChoice::Discard => self.discard_draft(),
        }
        self.desk.pending_close = None;
        if target == CloseTarget::Project {
            self.close_project()?;
        }
        Ok(Some(target))
    }
}
