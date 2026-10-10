/**
 * editorStore journal integration (#94, generation/CAS discipline): every
 * edit is journaled through a serial queue with compare-and-swap
 * generations, confirmed saves clear only via the entry's exact generation
 * after earlier writes settle, newer typing during an in-flight save is
 * journaled immediately, failed saves never clear, and explicit discards
 * carry the generation the decision was made against.
 */
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { useEditorStore } from './editorStore';
import { useProjectStore } from './projectStore';
import { setRecoveryApi, resetRecoveryApi } from './recoveryApiHolder';
import { recoveryWith } from '../lib/recoverySingleton';
import { resetProjectStore, emptySnapshot, fakeInvoke, makeScene } from '../test/fixtures';
import { setApi } from './apiHolder';
import { apiWith } from '../lib/ipc';
import type { DraftRecord } from '@contract/recovery';

const PROJECT_PATH = '/tmp/p1.byron';

interface RecoveryCall {
  cmd: string;
  args: Record<string, unknown>;
}

/** Every journal/restore IPC call made by the store under test. */
let journalIpc: RecoveryCall[] = [];

interface FakeEntry {
  generation: number;
  draft: string;
  base_text: string;
}

/**
 * A stateful journal double implementing the same protocol as the backend:
 * monotonic generations, CAS on record/confirm/discard, and read returning
 * the exact stored entry. Tests exercise the real write/cleanup protocol.
 */
function installStatefulJournal(seeds: Record<string, FakeEntry> = {}): Map<string, FakeEntry> {
  const entries = new Map<string, FakeEntry>(Object.entries(seeds));
  journalIpc = [];
  setRecoveryApi(
    recoveryWith((rawCmd: string, rawArgs?: Record<string, unknown>) => {
      const cmd = rawCmd;
      const args = (rawArgs ?? {}) as Record<string, never> & {
        project_path: string;
        scene_id: string;
        draft?: string;
        base_text?: string;
        saved_text?: string;
        expected_generation?: number;
      };
      journalIpc.push({ cmd, args: rawArgs ?? {} });
      const key = `${args.project_path}|${args.scene_id}`;
      const entry = entries.get(key);
      const shape = (generation: number): unknown => ({
        version: 1,
        project_path: args.project_path,
        scene_id: args.scene_id,
        draft: entry?.draft ?? '',
        base_text: entry?.base_text ?? '',
        updated_at: 1,
        generation,
      });
      if (cmd === 'journal_read') {
        return Promise.resolve(entry ? shape(entry.generation) : null);
      }
      if (cmd === 'journal_record') {
        const currentGeneration = entry ? entry.generation : 0;
        if ((args.expected_generation ?? 0) !== currentGeneration) {
          return Promise.reject(
            new Error(
              `Draft journal generation conflict: expected ${args.expected_generation}, current is ${currentGeneration}`,
            ),
          );
        }
        if (args.draft === args.base_text) {
          entries.delete(key);
          return Promise.resolve(shape(0));
        }
        const next: FakeEntry = {
          generation: currentGeneration + 1,
          draft: args.draft ?? '',
          base_text: args.base_text ?? '',
        };
        entries.set(key, next);
        return Promise.resolve({
          version: 1,
          project_path: args.project_path,
          scene_id: args.scene_id,
          draft: next.draft,
          base_text: next.base_text,
          updated_at: 1,
          generation: next.generation,
        });
      }
      if (cmd === 'journal_confirm' || cmd === 'journal_discard') {
        if (!entry) return Promise.resolve(false);
        const matches =
          entry.generation === args.expected_generation &&
          (cmd === 'journal_discard' || entry.draft === args.saved_text);
        if (matches) {
          entries.delete(key);
          return Promise.resolve(true);
        }
        return Promise.resolve(false);
      }
      if (cmd === 'journal_list') return Promise.resolve([]);
      return Promise.resolve(null);
    }),
  );
  return entries;
}

function journalCalls(cmd: string): RecoveryCall[] {
  return journalIpc.filter((c) => c.cmd === cmd);
}

function installRejectingRecoveryApi(cmd: string, message: string): void {
  journalIpc = [];
  setRecoveryApi(
    recoveryWith((c: string, args?: Record<string, unknown>) => {
      journalIpc.push({ cmd: c, args: args ?? {} });
      if (c === cmd) return Promise.reject(new Error(message));
      if (c === 'journal_read') return Promise.resolve(null);
      if (c === 'journal_list') return Promise.resolve([]);
      return Promise.resolve(null);
    }),
  );
}

beforeEach(() => {
  vi.useFakeTimers();
  useEditorStore.getState().reset();
  resetProjectStore();
  useProjectStore.getState().hydrate(
    emptySnapshot({
      project: { path: PROJECT_PATH, title: 'P1', kind: 'original', source_path: null },
      scenes: [
        makeScene({ id: 'S1', position: { book: 1, chapter: 1, scene: 1 }, title: 'One', text: 'saved base' }),
        makeScene({ id: 'S2', position: { book: 1, chapter: 1, scene: 2 }, title: 'Two', text: 'two text' }),
      ],
    }),
  );
  installStatefulJournal();
});

afterEach(() => {
  vi.useRealTimers();
  resetRecoveryApi();
});

function openScene() {
  useEditorStore.getState().openScene({ id: 'S1', title: 'One', text: 'saved base' });
}

function snapshotWithSceneText(sceneText: string) {
  return emptySnapshot({
    project: { path: PROJECT_PATH, title: 'P1', kind: 'original', source_path: null },
    scenes: [
      makeScene({ id: 'S1', position: { book: 1, chapter: 1, scene: 1 }, title: 'One', text: sceneText }),
    ],
  });
}

describe('editorStore draft journal', () => {
  it('journals the newest draft after the debounce window with a CAS generation', async () => {
    openScene();
    useEditorStore.getState().edit('typed 東京 \t');
    await vi.advanceTimersByTimeAsync(400);
    expect(journalCalls('journal_record')).toEqual([
      {
        cmd: 'journal_record',
        args: {
          project_path: PROJECT_PATH,
          scene_id: 'S1',
          draft: 'typed 東京 \t',
          base_text: 'saved base',
          expected_generation: 0,
        },
      },
    ]);
    expect(useEditorStore.getState().journalState).toBe('idle');
    expect(useEditorStore.getState().journalError).toBeNull();
  });

  it('coalesces continued typing into one journaled newest draft', async () => {
    openScene();
    useEditorStore.getState().edit('A');
    await vi.advanceTimersByTimeAsync(100);
    useEditorStore.getState().edit('AB');
    await vi.advanceTimersByTimeAsync(400);
    const records = journalCalls('journal_record');
    expect(records).toHaveLength(1);
    expect(records[0]?.args.draft).toBe('AB');
  });

  it('a confirmed clean save clears the journal via its exact generation', async () => {
    openScene();
    const apiCalls = fakeInvoke(() => snapshotWithSceneText('final text'));
    setApi(apiWith(apiCalls.fn));
    useEditorStore.getState().edit('final text');
    await vi.advanceTimersByTimeAsync(400);
    await useEditorStore.getState().save();
    // The cleanup ran after the write settled: read the entry, then discard
    // it by its generation (1) because its content is the confirmed text.
    expect(journalCalls('journal_discard')).toEqual([
      { cmd: 'journal_discard', args: { project_path: PROJECT_PATH, scene_id: 'S1', expected_generation: 1 } },
    ]);
    expect(useEditorStore.getState().saveState).toBe('clean');
  });

  it('cleanup never touches an entry whose content is not the saved text', async () => {
    // A foreign entry (e.g. from a previous session) whose draft differs
    // from the confirmed save must stay journaled.
    installStatefulJournal({
      [`${PROJECT_PATH}|S1`]: { generation: 7, draft: 'older recovery candidate', base_text: 'x' },
    });
    openScene();
    const apiCalls = fakeInvoke(() => snapshotWithSceneText('final text'));
    setApi(apiWith(apiCalls.fn));
    await useEditorStore.getState().save();
    expect(journalCalls('journal_discard')).toEqual([]);
  });

  it('newer typing during an in-flight save is journaled immediately after it', async () => {
    openScene();
    let resolveSave: (value: unknown) => void = () => {};
    const { fn } = fakeInvoke(
      () =>
        new Promise((resolve) => {
          resolveSave = resolve;
        }),
    );
    setApi(apiWith(fn));
    useEditorStore.getState().edit('A');
    const saving = useEditorStore.getState().save();
    // The author types on while the save is on the wire.
    useEditorStore.getState().edit('AB');
    resolveSave(snapshotWithSceneText('A'));
    await saving;
    // The immediate post-save journal must not wait for the debounce, and
    // must carry the newest draft with the newest confirmed base.
    await vi.advanceTimersByTimeAsync(0);
    const records = journalCalls('journal_record');
    const latest = records[records.length - 1];
    expect(latest?.args.draft).toBe('AB');
    expect(latest?.args.base_text).toBe('A');
    expect(journalCalls('journal_discard')).toEqual([]);
  });

  it('a failed save never clears the journal and re-journals the draft', async () => {
    openScene();
    useEditorStore.getState().edit('unsaved work');
    await vi.advanceTimersByTimeAsync(400);
    const failing = fakeInvoke(() => {
      throw 'disk write failed';
    });
    setApi(apiWith(failing.fn));
    const ok = await useEditorStore.getState().save();
    expect(ok).toBe(false);
    expect(journalCalls('journal_discard')).toEqual([]);
    const records = journalCalls('journal_record');
    expect(records[records.length - 1]?.args.draft).toBe('unsaved work');
    expect(useEditorStore.getState().draft).toBe('unsaved work');
  });

  it('a stale journal write is retried after re-syncing the generation', async () => {
    // The tracked generation is stale (as after a crash or a failed write);
    // the CAS conflict must trigger one re-sync and a successful retry.
    installStatefulJournal({
      [`${PROJECT_PATH}|S1`]: { generation: 3, draft: 'older stored draft', base_text: 'x' },
    });
    useEditorStore.getState().setRecovery({
      version: 1,
      project_path: PROJECT_PATH,
      scene_id: 'S1',
      draft: 'stale view',
      base_text: 'x',
      updated_at: 1,
      generation: 9,
    });
    openScene(); // clears the banner; tracking now from the read path
    useEditorStore.getState().edit('newest draft');
    await vi.advanceTimersByTimeAsync(400);
    const records = journalCalls('journal_record');
    const latest = records[records.length - 1];
    expect(latest?.args.draft).toBe('newest draft');
    expect(latest?.args.expected_generation).toBe(3); // re-synced from storage
    expect(useEditorStore.getState().journalError).toBeNull();
  });

  it('confirming an explicit navigation discard removes exactly that scene entry', async () => {
    openScene();
    useEditorStore.getState().edit('abandoned draft');
    await vi.advanceTimersByTimeAsync(400);
    expect(useEditorStore.getState().tryNavigate('S2')).toBe(false);
    useEditorStore.getState().confirmNavigation();
    await vi.advanceTimersByTimeAsync(0);
    expect(journalCalls('journal_discard')).toEqual([
      { cmd: 'journal_discard', args: { project_path: PROJECT_PATH, scene_id: 'S1', expected_generation: 1 } },
    ]);
  });

  it('markSaved (explicit adopt) discards via a synced generation', async () => {
    installStatefulJournal({
      [`${PROJECT_PATH}|S1`]: { generation: 7, draft: 'old pending', base_text: 'x' },
    });
    openScene();
    useEditorStore.getState().markSaved('adopted text');
    await vi.advanceTimersByTimeAsync(0);
    expect(journalCalls('journal_discard')).toEqual([
      { cmd: 'journal_discard', args: { project_path: PROJECT_PATH, scene_id: 'S1', expected_generation: 7 } },
    ]);
  });

  it('journal failures surface an explicit error and never block editing', async () => {
    installRejectingRecoveryApi('journal_record', 'storage unavailable');
    openScene();
    useEditorStore.getState().edit('still editable');
    await vi.advanceTimersByTimeAsync(400);
    const state = useEditorStore.getState();
    expect(state.journalState).toBe('failed');
    expect(state.journalError).toBe('storage unavailable');
    expect(state.draft).toBe('still editable');
    expect(state.saveState).toBe('dirty');
    // Editing continues after the failure.
    useEditorStore.getState().edit('still editable 2');
    expect(useEditorStore.getState().draft).toBe('still editable 2');
  });

  it('restoreRecovery applies the recovered draft as dirty and clears the banner', () => {
    openScene();
    useEditorStore.getState().setRecovery({
      version: 1,
      project_path: PROJECT_PATH,
      scene_id: 'S1',
      draft: 'recovered 東京',
      base_text: 'saved base',
      updated_at: 1700000000,
      generation: 4,
    });
    useEditorStore.getState().restoreRecovery();
    const state = useEditorStore.getState();
    expect(state.draft).toBe('recovered 東京');
    expect(state.saveState).toBe('dirty');
    expect(state.recovery).toBeNull();
  });

  it('openScene clears a previous scene recovery banner', () => {
    openScene();
    useEditorStore.getState().setRecovery({
      version: 1,
      project_path: PROJECT_PATH,
      scene_id: 'S1',
      draft: 'x',
      base_text: 'saved base',
      updated_at: 1,
      generation: 1,
    });
    useEditorStore.getState().openScene({ id: 'S2', title: 'Two', text: 'two text' });
    expect(useEditorStore.getState().recovery).toBeNull();
  });

  it('reset cancels pending journals and clears state without discarding entries', async () => {
    openScene();
    useEditorStore.getState().edit('kept on disk');
    // Reset before the debounce fires: the timer is cancelled and the
    // stored entry is NOT discarded.
    useEditorStore.getState().reset();
    await vi.advanceTimersByTimeAsync(400);
    expect(journalCalls('journal_record')).toEqual([]);
    expect(journalCalls('journal_discard')).toEqual([]);
    const state = useEditorStore.getState();
    expect(state.recovery).toBeNull();
    expect(state.journalState).toBe('idle');
    expect(state.journalError).toBeNull();
  });
});

export type { DraftRecord };
