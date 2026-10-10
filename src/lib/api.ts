/**
 * Typed Tauri IPC bindings. Command names and payload shapes are fixed by
 * coordination issue #92; every command returns a snapshot or rejects with a
 * string error.
 *
 * `invokeFn` is injectable so behavior tests can run without a Tauri backend.
 */
import type {
  CreateSceneParams,
  CreateSeriesParams,
  Entity,
  Alias,
  Fact,
  MarkerSelectionParams,
  PlanNode,
  ProjectSnapshot,
  SaveSceneParams,
  Thread,
  VoicePhase,
} from '@contract/snapshot';
import type {
  Checkpoint,
  CheckpointReport,
  ExportReport,
  ImportResult,
  KitDiffEntry,
  KitScope,
  PublishReport,
} from '@contract/kits';

export type InvokeFn = (cmd: string, args?: Record<string, unknown>) => Promise<unknown>;

export type ByronCommand = {
  create_series: { path: string; title: string; kind: CreateSeriesParams['kind'] };
  open_series: { path: string };
  get_snapshot: Record<string, never>;
  create_scene: { title: string; position: CreateSceneParams['position'] };
  save_scene: { id: SaveSceneParams['id']; text: SaveSceneParams['text'] };
  upsert_entity: { entity: Entity };
  upsert_alias: { alias: Alias };
  upsert_fact: { fact: Fact };
  upsert_thread: { thread: Thread };
  capture_note: { body: string };
  fork_series: { path: string; title: string };
  check_series: Record<string, never>;
  mark_selection: { selection: MarkerSelectionParams };
  reject_proposal: { id: string };
  upsert_plan: { plan: PlanNode };
  upsert_phase: { phase: VoicePhase };
  /** Clears the backend live project state; resolves without a snapshot. */
  close_series: Record<string, never>;
  /** Kits and checkpoints: report-returning commands (issue #21). */
  export_kit: { scope: KitScope; upto: string | null; out: string };
  import_kit: { path: string };
  import_manuscript: { path: string };
  publish_markdown: { out: string };
  publish_html: { out: string };
  publish_docx: { out: string };
  diff_kits: { a: string; b: string };
  checkpoint_project: { message: string };
  checkpoint_log: { limit: number };
  checkpoint_diff: Record<string, never>;
};

export type ByronCommandName = keyof ByronCommand;

function isRecord(value: unknown): value is Record<string, unknown> {
  return typeof value === 'object' && value !== null;
}

/** Normalises IPC failures (string, Error, object) into an Error with a message. */
export function toError(error: unknown): Error {
  if (error instanceof Error) return error;
  if (typeof error === 'string') return new Error(error);
  if (isRecord(error) && typeof error.message === 'string') return new Error(error.message);
  return new Error(String(error));
}

export class ByronApi {
  constructor(private readonly invokeFn: InvokeFn) {}

  private async call<K extends ByronCommandName>(
    cmd: K,
    args: ByronCommand[K],
  ): Promise<ProjectSnapshot> {
    try {
      const snapshot = await this.invokeFn(cmd, args as Record<string, unknown>);
      if (!isRecord(snapshot) || !isRecord(snapshot['project'])) {
        throw new Error(`Malformed snapshot from ${cmd}`);
      }
      return snapshot as unknown as ProjectSnapshot;
    } catch (error) {
      throw toError(error);
    }
  }

  createSeries(params: CreateSeriesParams): Promise<ProjectSnapshot> {
    return this.call('create_series', params);
  }

  openSeries(path: string): Promise<ProjectSnapshot> {
    return this.call('open_series', { path });
  }

  getSnapshot(): Promise<ProjectSnapshot> {
    return this.call('get_snapshot', {});
  }

  createScene(title: string, position: CreateSceneParams['position']): Promise<ProjectSnapshot> {
    return this.call('create_scene', { title, position });
  }

  saveScene(id: SaveSceneParams['id'], text: SaveSceneParams['text']): Promise<ProjectSnapshot> {
    return this.call('save_scene', { id, text });
  }

  upsertEntity(entity: Entity): Promise<ProjectSnapshot> {
    return this.call('upsert_entity', { entity });
  }

  upsertAlias(alias: Alias): Promise<ProjectSnapshot> {
    return this.call('upsert_alias', { alias });
  }

  upsertFact(fact: Fact): Promise<ProjectSnapshot> {
    return this.call('upsert_fact', { fact });
  }

  upsertThread(thread: Thread): Promise<ProjectSnapshot> {
    return this.call('upsert_thread', { thread });
  }

  captureNote(body: string): Promise<ProjectSnapshot> {
    return this.call('capture_note', { body });
  }

  forkSeries(path: string, title: string): Promise<ProjectSnapshot> {
    return this.call('fork_series', { path, title });
  }

  checkSeries(): Promise<ProjectSnapshot> {
    return this.call('check_series', {});
  }

  markSelection(selection: MarkerSelectionParams): Promise<ProjectSnapshot> {
    return this.call('mark_selection', { selection });
  }

  rejectProposal(id: string): Promise<ProjectSnapshot> {
    return this.call('reject_proposal', { id });
  }

  upsertPlan(plan: PlanNode): Promise<ProjectSnapshot> {
    return this.call('upsert_plan', { plan });
  }

  upsertPhase(phase: VoicePhase): Promise<ProjectSnapshot> {
    return this.call('upsert_phase', { phase });
  }

  /**
   * Closes the backend project, clearing the live StudioState. Unlike the
   * snapshot commands there is nothing to return; the promise settles when
   * the backend state is cleared. Closing with nothing open is idempotent.
   */
  async closeSeries(): Promise<void> {
    try {
      await this.invokeFn('close_series', {});
    } catch (error) {
      throw toError(error);
    }
  }

  /**
   * Kits and checkpoints return reports rather than snapshots, so they do
   * not go through the snapshot-validating `call` above. Errors are still
   * normalised, exactly like every other command.
   */
  private async raw<K extends ByronCommandName, R>(
    cmd: K,
    args: ByronCommand[K],
  ): Promise<R> {
    try {
      return (await this.invokeFn(cmd, args as Record<string, unknown>)) as R;
    } catch (error) {
      throw toError(error);
    }
  }

  /** Exports a scoped kit folder. `upto` is a `b.c.s[.p]` bound; author archives carry none. */
  exportKit(scope: KitScope, upto: string | null, out: string): Promise<ExportReport> {
    return this.raw('export_kit', { scope, upto, out });
  }

  /** Imports an interchange kit folder atomically; resolves with the fresh snapshot. */
  importKit(path: string): Promise<ImportResult> {
    return this.raw('import_kit', { path });
  }

  /** Imports a Markdown manuscript folder atomically; resolves with the fresh snapshot. */
  importManuscript(path: string): Promise<ImportResult> {
    return this.raw('import_manuscript', { path });
  }

  /** Publishes the Author-scope manuscript losslessly into a fresh directory. */
  publishMarkdown(out: string): Promise<PublishReport> {
    return this.raw('publish_markdown', { out });
  }

  /** Publishes the Author-scope manuscript as one self-contained HTML file. */
  publishHtml(out: string): Promise<PublishReport> {
    return this.raw('publish_html', { out });
  }

  /** Publishes the Author-scope manuscript as a real OOXML DOCX. */
  publishDocx(out: string): Promise<PublishReport> {
    return this.raw('publish_docx', { out });
  }

  /** Diffs two kit folders by id; `+`/`-`/`~` symbols as `byron kit diff`. */
  diffKits(a: string, b: string): Promise<KitDiffEntry[]> {
    return this.raw('diff_kits', { a, b });
  }

  /** Records a local checkpoint of the human-readable project state. */
  checkpointProject(message: string): Promise<CheckpointReport> {
    return this.raw('checkpoint_project', { message });
  }

  /** Up to `limit` checkpoints, newest first. */
  checkpointLog(limit: number): Promise<Checkpoint[]> {
    return this.raw('checkpoint_log', { limit });
  }

  /** The pending human-readable changes as a unified patch. */
  checkpointDiff(): Promise<string> {
    return this.raw('checkpoint_diff', {});
  }
}
