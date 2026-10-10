/**
 * Wire contract between the frontend and the Tauri commands, mirroring the
 * byron-core serde model and the snapshot shape agreed in coordination
 * issue #92. Ids are ULID strings. Positions serialise as the
 * `{ book, chapter, scene, para? }` object.
 *
 * Do not invent fields here: this file must stay in lockstep with
 * `crates/byron-core/src/model.rs` as re-exported through byron-studio.
 */

export type EntityId = string;
export type AliasId = string;
export type FactId = string;
export type ThreadId = string;
export type SceneId = string;
export type FindingId = string;
export type NodeId = string;
export type PhaseId = string;
export type ChunkId = string;
export type MarkerId = string;

export interface Position {
  book: number;
  chapter: number;
  scene: number;
  para?: number;
}

export function positionKey(p: Position): string {
  return p.para === undefined
    ? `${p.book}.${p.chapter}.${p.scene}`
    : `${p.book}.${p.chapter}.${p.scene}.${p.para}`;
}

export function positionLabel(p: Position): string {
  return p.para === undefined
    ? `${p.book}.${p.chapter}.${p.scene}`
    : `${p.book}.${p.chapter}.${p.scene}.${p.para}`;
}

/** Sorts positions in reading order. */
export function comparePositions(a: Position, b: Position): number {
  if (a.book !== b.book) return a.book - b.book;
  if (a.chapter !== b.chapter) return a.chapter - b.chapter;
  if (a.scene !== b.scene) return a.scene - b.scene;
  const ap = a.para ?? -1;
  const bp = b.para ?? -1;
  return ap - bp;
}

/** True when `p` is at or before `upto` in reading order. */
export function positionWithin(p: Position, upto: Position): boolean {
  return comparePositions(p, upto) <= 0;
}

export type EntityKind = 'character' | 'place' | 'object' | 'faction' | 'concept' | 'rule';

export interface Entity {
  id: EntityId;
  kind: EntityKind;
  /** Author-facing name; may itself be a spoiler. */
  canonical: string;
  /** Author scope only. */
  notes: string;
}

export interface Alias {
  id: AliasId;
  entity: EntityId;
  name: string;
  /** Reader learns this name here. */
  known_from: Position;
  known_until?: Position | null;
  /** "formal", "pet name", "title" - free-form. */
  register?: string | null;
}

export type FactObject = { entity: EntityId } | { literal: string };

export type Provenance =
  | 'author'
  | { extracted: { model: string; chunk?: ChunkId | null } }
  | { imported: { source: string } };

export type Confidence = 'asserted' | 'proposed' | 'disputed';

export interface Fact {
  id: FactId;
  subject: EntityId;
  predicate: string;
  object: FactObject;
  /** In-world: becomes true here. */
  true_from: Position;
  true_until?: Position | null;
  /** Reader clock: learned here. `revealed_at >= true_from` not required. */
  revealed_at: Position;
  /** In-world knowledge - who knows. */
  known_by: EntityId[];
  provenance: Provenance;
  confidence: Confidence;
  note: string;
  /** Optional in-world clock; never used by scope predicates. */
  when?: string | null;
}

export type ThreadStatus = 'bunny' | 'open' | 'paid' | 'dropped';

export interface Thread {
  id: ThreadId;
  title: string;
  status: ThreadStatus;
  /** None while bunny - bunnies carry no position. */
  opened_at?: Position | null;
  paid_at?: Position | null;
  /** Chapters before the thread is "overdue". */
  max_gap?: number | null;
  load_bearing: boolean;
  entities: EntityId[];
  /** Notebook; never exported to a non-Author scope. */
  notes: string;
}

export type SceneStatus = 'planned' | 'drafting' | 'written';

export interface Scene {
  id: SceneId;
  position: Position;
  title: string;
  text: string;
  status: SceneStatus;
}

export type Severity = 'error' | 'warning' | 'info';

export type EvidenceRef =
  | { fact: FactId }
  | { chunk: ChunkId }
  | { node: NodeId }
  | { thread: ThreadId };

export interface Span {
  chunk: ChunkId;
  byte_start: number;
  byte_end: number;
}

export interface Finding {
  id: FindingId;
  rule: string;
  severity: Severity;
  span?: Span | null;
  position?: Position | null;
  message: string;
  evidence: EvidenceRef[];
  /** Text or canon edit; never auto-applied. */
  fix?: string | null;
  /** Exact context sent to the model for model-backed rules. */
  context_sent?: string | null;
}

export type NodeStatus = 'planned' | 'drafted' | 'written' | 'cut';

export interface PlanNode {
  id: NodeId;
  /** None = series root. */
  parent?: NodeId | null;
  order: number;
  label: string;
  span: [Position, Position | null];
  summary: string;
  synopsis?: string | null;
  synopsis_provenance?: Provenance | null;
  threads: ThreadId[];
  facts_to_establish: FactId[];
  facts_to_plant: FactId[];
  status: NodeStatus;
}

export type MarkerKind =
  | 'foreshadow'
  | 'payoff'
  | 'motif'
  | 'wordplay'
  | 'meaningful_name'
  | 'load_bearing'
  | 'note';

export type NoteVisibility = 'reader' | 'translator' | 'author';

export interface Marker {
  id: MarkerId;
  span: Span;
  position: Position;
  kind: MarkerKind;
  thread?: ThreadId | null;
  fact?: FactId | null;
  note: string;
  note_visibility: NoteVisibility;
}

/** SillyTavern V2/V3 `data` payload; open map, unknown keys preserved. */
export type CharacterCardData = Record<string, unknown>;

export interface VoicePhase {
  id: PhaseId;
  entity: EntityId;
  label: string;
  from: Position;
  until?: Position | null;
  card: CharacterCardData;
  examples_from_prose: boolean;
}

export interface NotebookEntry {
  id: string;
  body: string;
  created_at: string;
}

/** Pending author-review item, per byron-studio's snapshot `proposals`. */
export interface ReviewProposal {
  id: string;
  kind: string;
  /** Kind-specific JSON payload; `marker_reanchor` carries
   * `{ marker, selected_text, scene_id, reason }`. */
  payload: Record<string, unknown>;
  rank: number;
}

export interface ProjectInfo {
  path: string;
  title: string;
  kind: string;
  /** Set on fix_it forks: the origin project the fork came from. */
  source_path?: string | null;
}

/** Snapshot returned by every mutation and read; shape per #92. */
export interface ProjectSnapshot {
  project: ProjectInfo;
  scenes: Scene[];
  entities: Entity[];
  aliases: Alias[];
  facts: Fact[];
  threads: Thread[];
  notebook: NotebookEntry[];
  findings: Finding[];
  plans: PlanNode[];
  markers: Marker[];
  phases: VoicePhase[];
  proposals: ReviewProposal[];
}

/** The kinds byron-studio's facade accepts. */
export type ProjectKind = 'original' | 'reference' | 'fix_it';

/** Params for `create_series(path, title, kind)`. */
export interface CreateSeriesParams {
  path: string;
  title: string;
  kind: ProjectKind;
}

/** Params for `mark_selection(selection)`: DOM UTF-16 offsets.
 *
 * On a reattachment (`proposal_id` set) `thread`/`fact` `Some(id)`
 * explicitly replaces that link, `null` keeps the original, and the
 * matching `clear_*` flag explicitly removes it. Both a link and its clear
 * flag are refused by the backend. New markers ignore the clear flags. */
export interface MarkerSelectionParams {
  scene_id: SceneId;
  start: number;
  end: number;
  kind: MarkerKind;
  note: string;
  thread?: ThreadId | null;
  fact?: FactId | null;
  proposal_id?: string | null;
  clear_thread?: boolean;
  clear_fact?: boolean;
}

/** Params for `create_scene(title, position)`. */
export interface CreateSceneParams {
  title: string;
  position: Position;
}

/** Params for `save_scene(id, text)`. */
export interface SaveSceneParams {
  id: SceneId;
  text: string;
}

/** Params for `fork_series(path, title)`. */
export interface ForkSeriesParams {
  path: string;
  title: string;
}
