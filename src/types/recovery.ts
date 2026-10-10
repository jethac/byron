/**
 * Recovery contract types (#94): the durable draft journal and checkpoint
 * restore. Shapes mirror the serde structs in byron-studio exactly.
 */
import type { ProjectSnapshot } from './snapshot';

/** One persisted unsaved draft (byron_studio::journal::DraftRecord). */
export interface DraftRecord {
  version: number;
  project_path: string;
  scene_id: string;
  /** Exact unsaved text: empty, Unicode and whitespace preserved. */
  draft: string;
  /** The last confirmed saved base seen while this draft was typed. */
  base_text: string;
  /** Unix seconds when the draft was last journaled. */
  updated_at: number;
  /**
   * Monotonic per (project, scene) revision, never reused: the CAS token
   * for confirm/discard/record. 0 in a returned record means "no entry".
   */
  generation: number;
}

/** A pending-draft summary for one project (DraftSummary). */
export interface DraftSummary {
  scene_id: string;
  updated_at: number;
  draft_bytes: number;
}

/** The snapshot returned by a successful checkpoint restore. */
export type RestoredSnapshot = ProjectSnapshot;
