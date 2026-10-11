/**
 * Typed recovery IPC bindings (#94): the durable draft journal and safe
 * checkpoint restore. Command names and payload shapes are fixed by the
 * recovery_commands module; every command rejects with a string error, as
 * everywhere else in the API layer.
 */
import type { ProjectSnapshot } from '@contract/snapshot';
import type { DraftRecord, DraftSummary } from '@contract/recovery';
import type { InvokeFn } from './api';
import { toError } from './api';

export type RecoveryCommand = {
  journal_record: {
    project_path: string;
    scene_id: string;
    draft: string;
    base_text: string;
    expected_generation: number;
  };
  journal_read: { project_path: string; scene_id: string };
  journal_list: { project_path: string };
  journal_confirm: { project_path: string; scene_id: string; saved_text: string; expected_generation: number };
  journal_discard: { project_path: string; scene_id: string; expected_generation: number };
  restore_checkpoint: { project_path: string; commit_id: string; destination: string };
};

export type RecoveryCommandName = keyof RecoveryCommand;

export class RecoveryApi {
  constructor(private readonly invokeFn: InvokeFn) {}

  private async raw<K extends RecoveryCommandName, R>(
    cmd: K,
    args: RecoveryCommand[K],
  ): Promise<R> {
    try {
      return (await this.invokeFn(cmd, args as Record<string, unknown>)) as R;
    } catch (error) {
      throw toError(error);
    }
  }

  /**
   * Journals the newest unsaved draft as a compare-and-swap write: the
   * caller passes the entry generation it currently sees (0 = none). A
   * stale or out-of-order write is refused so it can never overwrite a
   * newer unsaved draft. Resolves with the stored record and its new
   * generation (0 when nothing is journaled).
   */
  journalRecord(
    projectPath: string,
    sceneId: string,
    draft: string,
    baseText: string,
    expectedGeneration: number,
  ): Promise<DraftRecord> {
    return this.raw('journal_record', {
      project_path: projectPath,
      scene_id: sceneId,
      draft,
      base_text: baseText,
      expected_generation: expectedGeneration,
    });
  }

  /** The journaled draft for this project + scene, or null. */
  async journalRead(projectPath: string, sceneId: string): Promise<DraftRecord | null> {
    const record = await this.raw('journal_read', {
      project_path: projectPath,
      scene_id: sceneId,
    });
    return (record ?? null) as DraftRecord | null;
  }

  /** Pending drafts for one project, isolated from every other project. */
  journalList(projectPath: string): Promise<DraftSummary[]> {
    return this.raw('journal_list', { project_path: projectPath });
  }

  /**
   * Clears the entry only when BOTH the exact generation and the exact
   * confirmed saved text match; a delayed confirmation against a replaced
   * entry is refused.
   */
  journalConfirm(
    projectPath: string,
    sceneId: string,
    savedText: string,
    expectedGeneration: number,
  ): Promise<boolean> {
    return this.raw('journal_confirm', {
      project_path: projectPath,
      scene_id: sceneId,
      saved_text: savedText,
      expected_generation: expectedGeneration,
    });
  }

  /**
   * Explicit author discard of exactly this entry at the exact generation
   * the decision was made against; a delayed discard of a replaced entry
   * is refused and the replacement survives.
   */
  journalDiscard(projectPath: string, sceneId: string, expectedGeneration: number): Promise<boolean> {
    return this.raw('journal_discard', {
      project_path: projectPath,
      scene_id: sceneId,
      expected_generation: expectedGeneration,
    });
  }

  /**
   * Restores a checkpoint of the OPEN project into a NEW destination. The
   * returned snapshot is the restored copy's authoritative state — the
   * backend context is switched only on success.
   */
  restoreCheckpoint(projectPath: string, commitId: string, destination: string): Promise<ProjectSnapshot> {
    return this.raw('restore_checkpoint', {
      project_path: projectPath,
      commit_id: commitId,
      destination,
    });
  }
}
