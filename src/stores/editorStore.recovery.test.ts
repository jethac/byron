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

/** A journal call whose RESOLUTION is held (the mutation already applied). */
interface HeldResponse {
  release: () => void;
}
let heldResponses: HeldResponse[] = [];

/** Releases every held journal call so its queued job can continue. */
function releaseHeld(): void {
  for (const held of heldResponses.splice(0)) held.release();
}

/**
 * A stateful journal double implementing the same protocol as the backend:
 * monotonic generations, CAS on record/confirm/discard, and read returning
 * the exact stored entry. Tests exercise the real write/cleanup protocol.
 * `hold` delays the RESOLUTION of matching calls (the backend has already
 * persisted and the caller is waiting), keeping the serial queue busy.
 */
function installStatefulJournal(
  seeds: Record<string, FakeEntry> = {},
  options: { hold?: (cmd: string, args: Record<string, unknown>) => boolean } = {},
): Map<string, FakeEntry> {
  const entries = new Map<string, FakeEntry>(Object.entries(seeds));
  journalIpc = [];
  heldResponses = [];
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
      // Holds delay only the resolution; the persisted result is computed
      // now, exactly like a backend that wrote durably and answers slowly.
      const settle = (value: unknown): Promise<unknown> => {
        if (options.hold?.(cmd, rawArgs ?? {})) {
          return new Promise((resolve) => {
            heldResponses.push({ release: () => resolve(value) });
          });
        }
        return Promise.resolve(value);
      };
      if (cmd === 'journal_read') {
        return settle(entry ? shape(entry.generation) : null);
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
          return settle(shape(0));
        }
        const next: FakeEntry = {
          generation: currentGeneration + 1,
          draft: args.draft ?? '',
          base_text: args.base_text ?? '',
        };
        entries.set(key, next);
        return settle({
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
        if (!entry) return settle(false);
        const matches =
          entry.generation === args.expected_generation &&
          (cmd === 'journal_discard' || entry.draft === args.saved_text);
        if (matches) {
          entries.delete(key);
          return settle(true);
        }
        return settle(false);
      }
      if (cmd === 'journal_list') return settle([]);
      return settle(null);
    }),
  );
  return entries;
}

function journalCalls(cmd: string): RecoveryCall[] {
  return journalIpc.filter((c) => c.cmd === cmd);
}

/** Drains the serial journal queue's microtasks after releasing held calls. */
async function settleJournal(): Promise<void> {
  await vi.advanceTimersByTimeAsync(0);
  await vi.advanceTimersByTimeAsync(0);
  await vi.advanceTimersByTimeAsync(0);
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

describe('editorStore journal scope corrections (#94 review 6102415292 / assignment 21:44:18)', () => {
  it('a queued post-save write never targets another scene after navigation (S1→S2 generation-2 collision)', async () => {
    // The reported repro: S2 holds a previous-session crash-recovery entry
    // at generation 2 — numerically equal to what the S1 writes produce —
    // and a post-save write queued on S1 executes after navigation, reads
    // the NEW scene with the OLD scene's token, and its blank-editor
    // draft==savedText clear erases S2's crash draft without any author
    // decision.
    const entries = installStatefulJournal(
      { [`${PROJECT_PATH}|S2`]: { generation: 2, draft: 'S2 crash draft 東京', base_text: 'two text' } },
      { hold: (cmd, args) => cmd === 'journal_record' && args.scene_id === 'S1' && args.draft === 'AB' },
    );
    openScene();
    useEditorStore.getState().edit('A');
    await vi.advanceTimersByTimeAsync(400); // S1 journaled at generation 1
    useEditorStore.getState().edit('AB');
    await vi.advanceTimersByTimeAsync(400); // the "AB" write starts and hangs
    useEditorStore.getState().edit('ABC'); // newest typing, debounce pending
    let resolveSave: (value: unknown) => void = () => {};
    const { fn } = fakeInvoke(
      () =>
        new Promise((resolve) => {
          resolveSave = resolve;
        }),
    );
    setApi(apiWith(fn));
    const saving = useEditorStore.getState().save();
    // save_scene returns the FULL authoritative snapshot (the real backend
    // contract): S1 saved as "A", S2 still present for the navigation.
    resolveSave(
      emptySnapshot({
        project: { path: PROJECT_PATH, title: 'P1', kind: 'original', source_path: null },
        scenes: [
          makeScene({ id: 'S1', position: { book: 1, chapter: 1, scene: 1 }, title: 'One', text: 'A' }),
          makeScene({ id: 'S2', position: { book: 1, chapter: 1, scene: 2 }, title: 'Two', text: 'two text' }),
        ],
      }),
    ); // save resolves while "ABC" is typed
    await saving; // post-save write W1 is enqueued behind the hung write
    // The author explicitly abandons S1 and moves to S2.
    expect(useEditorStore.getState().tryNavigate('S2')).toBe(false);
    useEditorStore.getState().confirmNavigation();
    expect(useEditorStore.getState().activeSceneId).toBe('S2');
    // The held "AB" write lands (S1 → generation 2), then W1 runs.
    releaseHeld();
    await settleJournal();
    // S2's crash draft must survive untouched: no S2-targeted record, and
    // the stored entry is still there.
    expect(
      journalCalls('journal_record').filter((c) => c.args.scene_id === 'S2'),
    ).toEqual([]);
    expect(entries.get(`${PROJECT_PATH}|S2`)?.draft).toBe('S2 crash draft 東京');
    // The explicit navigation discard still removes S1's entry after the
    // preceding writes finish (the abandoned draft must not resurface).
    expect(entries.has(`${PROJECT_PATH}|S1`)).toBe(false);
  });

  it('an explicit navigation discard removes the entry even when an earlier write moved its generation', async () => {
    const entries = installStatefulJournal(
      {},
      { hold: (cmd, args) => cmd === 'journal_record' && args.draft === 'second draft' },
    );
    openScene();
    useEditorStore.getState().edit('first draft');
    await vi.advanceTimersByTimeAsync(400); // generation 1
    useEditorStore.getState().edit('second draft');
    await vi.advanceTimersByTimeAsync(400); // write in flight, held
    useEditorStore.getState().tryNavigate('S2');
    useEditorStore.getState().confirmNavigation();
    releaseHeld();
    await settleJournal();
    expect(entries.has(`${PROJECT_PATH}|S1`)).toBe(false);
  });

  it('a journal completion after reset lands the entry but cannot leak its token into a fresh session', async () => {
    const entries = installStatefulJournal(
      {},
      { hold: (cmd, args) => cmd === 'journal_record' && args.scene_id === 'S1' },
    );
    openScene();
    useEditorStore.getState().edit('draft kept for later recovery');
    await vi.advanceTimersByTimeAsync(400); // write in flight, held
    useEditorStore.getState().reset(); // project closed / switched
    resetProjectStore();
    useProjectStore.getState().hydrate(
      emptySnapshot({
        project: { path: '/tmp/p2.byron', title: 'P2', kind: 'original', source_path: null },
        scenes: [makeScene({ id: 'S9', position: { book: 1, chapter: 1, scene: 1 }, title: 'Nine', text: 'nine text' })],
      }),
    );
    releaseHeld();
    await settleJournal();
    // The abandoned scene's draft stays durable for a later open/offer.
    expect(entries.get(`${PROJECT_PATH}|S1`)?.draft).toBe('draft kept for later recovery');
    // The fresh session is untouched by the late completion.
    const state = useEditorStore.getState();
    expect(state.journalState).toBe('idle');
    expect(state.journalError).toBeNull();
    expect(state.activeSceneId).toBeNull();
    // The new project/scene's first write re-syncs its own token: exactly
    // one record, expected 0 — never the closed scene's generation.
    useEditorStore.getState().openScene({ id: 'S9', title: 'Nine', text: 'nine text' });
    useEditorStore.getState().edit('new session typing');
    await vi.advanceTimersByTimeAsync(400);
    const records = journalCalls('journal_record').filter((c) => c.args.scene_id === 'S9');
    expect(records).toEqual([
      {
        cmd: 'journal_record',
        args: {
          project_path: '/tmp/p2.byron',
          scene_id: 'S9',
          draft: 'new session typing',
          base_text: 'nine text',
          expected_generation: 0,
        },
      },
    ]);
  });

  it('after a confirmed-save cleanup the next write starts from the re-synced absent token (M1)', async () => {
    openScene();
    const apiCalls = fakeInvoke(() => snapshotWithSceneText('final text'));
    setApi(apiWith(apiCalls.fn));
    useEditorStore.getState().edit('final text');
    await vi.advanceTimersByTimeAsync(400);
    await useEditorStore.getState().save(); // cleanup removes the entry
    expect(journalCalls('journal_discard')).toEqual([
      { cmd: 'journal_discard', args: { project_path: PROJECT_PATH, scene_id: 'S1', expected_generation: 1 } },
    ]);
    // The removed entry's generation must not linger as the scoped token:
    // the next write sees "absent" (0) on its FIRST attempt.
    useEditorStore.getState().edit('newer typing');
    await vi.advanceTimersByTimeAsync(400);
    const records = journalCalls('journal_record');
    expect(records).toHaveLength(2);
    expect(records[1]?.args.draft).toBe('newer typing');
    expect(records[1]?.args.expected_generation).toBe(0);
  });

  it('a conflicting retry with the same text but a moved base re-records the confirmed base (M2)', async () => {
    // The stored entry carries the same text the author just typed but a
    // stale base: adoption must not keep the stale conflict baseline.
    const entries = installStatefulJournal({
      [`${PROJECT_PATH}|S1`]: { generation: 3, draft: 'newest draft', base_text: 'stale base' },
    });
    // A deliberately stale token (9) forces the CAS conflict → re-sync path.
    useEditorStore.getState().setRecovery({
      version: 1,
      project_path: PROJECT_PATH,
      scene_id: 'S1',
      draft: 'x',
      base_text: 'y',
      updated_at: 1,
      generation: 9,
    });
    openScene();
    useEditorStore.getState().edit('newest draft');
    await vi.advanceTimersByTimeAsync(400);
    const records = journalCalls('journal_record');
    expect(records).toHaveLength(2); // first attempt conflicts, retry re-records
    expect(records[1]?.args.expected_generation).toBe(3);
    expect(records[1]?.args.base_text).toBe('saved base');
    expect(entries.get(`${PROJECT_PATH}|S1`)?.base_text).toBe('saved base');
    expect(entries.get(`${PROJECT_PATH}|S1`)?.generation).toBe(4);
  });
});

describe('editorStore recovery boundary corrections (#94 review 6102935993 / assignment 22:39:14)', () => {
  it('a failed save on a clean editor never issues a clear-capable journal write (I-J)', async () => {
    // A previous-session crash draft is offered on the active scene; the
    // editor itself is clean (Ctrl+S is reachable when clean).
    const entries = installStatefulJournal({
      [`${PROJECT_PATH}|S1`]: { generation: 2, draft: 'crash draft 東京', base_text: 'saved base' },
    });
    openScene();
    useEditorStore.getState().setRecovery({
      version: 1,
      project_path: PROJECT_PATH,
      scene_id: 'S1',
      draft: 'crash draft 東京',
      base_text: 'saved base',
      updated_at: 1,
      generation: 2,
    });
    const failing = fakeInvoke(() => {
      throw 'disk write failed';
    });
    setApi(apiWith(failing.fn));
    const ok = await useEditorStore.getState().save();
    expect(ok).toBe(false);
    // A clean editor has nothing unsaved to protect: no journal write at
    // all — a draft==base record at the offered generation would erase the
    // undecided crash draft.
    expect(journalCalls('journal_record')).toEqual([]);
    expect(entries.get(`${PROJECT_PATH}|S1`)?.draft).toBe('crash draft 東京');
    // The offered token is retained, not consumed or nulled: the next write
    // spends it directly.
    useEditorStore.getState().edit('new typing on top');
    await vi.advanceTimersByTimeAsync(400);
    const records = journalCalls('journal_record');
    expect(records).toHaveLength(1);
    expect(records[0]?.args.expected_generation).toBe(2);
    expect(entries.get(`${PROJECT_PATH}|S1`)?.draft).toBe('new typing on top');
  });

  it('a successful clean save retains a differing crash entry and its token (I-J cleanup variant)', async () => {
    const entries = installStatefulJournal({
      [`${PROJECT_PATH}|S1`]: { generation: 5, draft: 'crash draft 東京', base_text: 'saved base' },
    });
    openScene();
    useEditorStore.getState().setRecovery({
      version: 1,
      project_path: PROJECT_PATH,
      scene_id: 'S1',
      draft: 'crash draft 東京',
      base_text: 'saved base',
      updated_at: 1,
      generation: 5,
    });
    const apiCalls = fakeInvoke(() => snapshotWithSceneText('saved base'));
    setApi(apiWith(apiCalls.fn));
    const ok = await useEditorStore.getState().save();
    expect(ok).toBe(true);
    // The cleanup's content compare refuses: the crash draft is not the
    // confirmed text, so it stays journaled for an explicit decision.
    expect(journalCalls('journal_discard')).toEqual([]);
    expect(entries.get(`${PROJECT_PATH}|S1`)?.draft).toBe('crash draft 東京');
    // The token is retained at the entry's current generation.
    useEditorStore.getState().edit('newer typing');
    await vi.advanceTimersByTimeAsync(400);
    const records = journalCalls('journal_record');
    expect(records).toHaveLength(1);
    expect(records[0]?.args.expected_generation).toBe(5);
  });

  it('a late journal failure after reset and same-scope reopen cannot flip the new session (M-A)', async () => {
    // Protocol double: the session-one record is held and later REJECTED,
    // and its re-sync retry is rejected too, so its completion is a journal
    // FAILURE that lands after the editor was reset and the SAME
    // project/scene reopened. Session-two records follow the real protocol
    // against the seeded entry.
    const entries = installStatefulJournal({
      [`${PROJECT_PATH}|S1`]: { generation: 5, draft: 'crash draft 東京', base_text: 'saved base' },
    });
    let rejectRecord!: (error: Error) => void;
    let released = false;
    setRecoveryApi(
      recoveryWith((cmd: string, rawArgs?: Record<string, unknown>) => {
        const args = (rawArgs ?? {}) as Record<string, never> & {
          scene_id?: string;
          draft?: string;
          base_text?: string;
          expected_generation?: number;
        };
        journalIpc.push({ cmd, args: rawArgs ?? {} });
        if (cmd === 'journal_record' && args.scene_id === 'S1' && args.draft === 'session one draft') {
          if (!released) {
            return new Promise((_resolve, reject) => {
              rejectRecord = reject;
            });
          }
          return Promise.reject(new Error('journal storage failing'));
        }
        if (cmd === 'journal_record' && args.scene_id === 'S1') {
          const entry = entries.get(`${PROJECT_PATH}|S1`);
          const currentGeneration = entry ? entry.generation : 0;
          if ((args.expected_generation ?? 0) !== currentGeneration) {
            return Promise.reject(
              new Error(
                `Draft journal generation conflict: expected ${args.expected_generation}, current is ${currentGeneration}`,
              ),
            );
          }
          const next = {
            generation: currentGeneration + 1,
            draft: args.draft ?? '',
            base_text: args.base_text ?? '',
          };
          entries.set(`${PROJECT_PATH}|S1`, next);
          return Promise.resolve({
            version: 1,
            project_path: PROJECT_PATH,
            scene_id: 'S1',
            draft: next.draft,
            base_text: next.base_text,
            updated_at: 1,
            generation: next.generation,
          });
        }
        if (cmd === 'journal_read') {
          const entry = entries.get(`${PROJECT_PATH}|S1`);
          return Promise.resolve(
            entry
              ? {
                  version: 1,
                  project_path: PROJECT_PATH,
                  scene_id: 'S1',
                  draft: entry.draft,
                  base_text: entry.base_text,
                  updated_at: 1,
                  generation: entry.generation,
                }
              : null,
          );
        }
        return Promise.resolve(null);
      }),
    );
    openScene();
    useEditorStore.getState().edit('session one draft');
    await vi.advanceTimersByTimeAsync(400); // session-one write in flight (held)
    useEditorStore.getState().reset(); // project closed / switched
    // The SAME project/scene reopens in a fresh session; the panel plants
    // the crash entry's offer and its generation again.
    useEditorStore.getState().openScene({ id: 'S1', title: 'One', text: 'saved base' });
    useEditorStore.getState().setRecovery({
      version: 1,
      project_path: PROJECT_PATH,
      scene_id: 'S1',
      draft: 'crash draft 東京',
      base_text: 'saved base',
      updated_at: 1,
      generation: 5,
    });
    released = true;
    rejectRecord(new Error('journal storage failing'));
    await settleJournal();
    // The new session's journal status/error must be untouched.
    const state = useEditorStore.getState();
    expect(state.journalState).toBe('idle');
    expect(state.journalError).toBeNull();
    // The new session's own typing still journals correctly, spending the
    // token its own offer planted.
    useEditorStore.getState().edit('session two typing');
    await vi.advanceTimersByTimeAsync(400);
    const records = journalCalls('journal_record').filter(
      (c) => (c.args as { draft?: string }).draft === 'session two typing',
    );
    expect(records).toHaveLength(1);
    expect(records[0]?.args.expected_generation).toBe(5);
  });

  it('a late successful discard for a previous scene cannot hide the current scene offer (M-B)', async () => {
    const entries = installStatefulJournal(
      { [`${PROJECT_PATH}|S1`]: { generation: 2, draft: 'S1 crash draft', base_text: 'saved base' } },
      { hold: (cmd, args) => cmd === 'journal_discard' && args.scene_id === 'S1' },
    );
    openScene();
    useEditorStore.getState().setRecovery({
      version: 1,
      project_path: PROJECT_PATH,
      scene_id: 'S1',
      draft: 'S1 crash draft',
      base_text: 'saved base',
      updated_at: 1,
      generation: 2,
    });
    const discarding = useEditorStore.getState().discardRecovery();
    // While the discard is on the wire the author navigates to S2, whose
    // own crash entry the panel then offers.
    useEditorStore.getState().openScene({ id: 'S2', title: 'Two', text: 'two text' });
    useEditorStore.getState().setRecovery({
      version: 1,
      project_path: PROJECT_PATH,
      scene_id: 'S2',
      draft: 'S2 crash draft',
      base_text: 'two text',
      updated_at: 1,
      generation: 3,
    });
    releaseHeld();
    await discarding;
    await settleJournal();
    // The explicit S1 discard still removed S1's entry…
    expect(entries.has(`${PROJECT_PATH}|S1`)).toBe(false);
    // …but its completion must not hide S2's live recovery offer.
    expect(useEditorStore.getState().recovery?.scene_id).toBe('S2');
    expect(useEditorStore.getState().recovery?.generation).toBe(3);
  });

  it('a refused late discard for a previous scene cannot replace the current scene offer (M-B)', async () => {
    const entries = installStatefulJournal(
      { [`${PROJECT_PATH}|S1`]: { generation: 3, draft: 'S1 newer crash draft', base_text: 'saved base' } },
      { hold: (cmd, args) => cmd === 'journal_discard' && args.scene_id === 'S1' },
    );
    openScene();
    // A stale offer (generation 2) whose removal the backend refuses.
    useEditorStore.getState().setRecovery({
      version: 1,
      project_path: PROJECT_PATH,
      scene_id: 'S1',
      draft: 'S1 older view',
      base_text: 'saved base',
      updated_at: 1,
      generation: 2,
    });
    const discarding = useEditorStore.getState().discardRecovery();
    useEditorStore.getState().openScene({ id: 'S2', title: 'Two', text: 'two text' });
    useEditorStore.getState().setRecovery({
      version: 1,
      project_path: PROJECT_PATH,
      scene_id: 'S2',
      draft: 'S2 crash draft',
      base_text: 'two text',
      updated_at: 1,
      generation: 7,
    });
    releaseHeld();
    await discarding;
    await settleJournal();
    // The refused removal must not adopt the old scene's entry into the
    // current scene's offer…
    expect(useEditorStore.getState().recovery?.scene_id).toBe('S2');
    expect(useEditorStore.getState().recovery?.generation).toBe(7);
    // …and S1's newer entry stays on disk, untouched.
    expect(entries.get(`${PROJECT_PATH}|S1`)?.generation).toBe(3);
    expect(entries.get(`${PROJECT_PATH}|S1`)?.draft).toBe('S1 newer crash draft');
  });

  it('restoreRecovery refuses a record that is not the active scene (M-B defensive)', async () => {
    openScene();
    // A stale record for another scene left in the store must never be
    // restorable into the current editor.
    useEditorStore.getState().setRecovery({
      version: 1,
      project_path: PROJECT_PATH,
      scene_id: 'S2',
      draft: 'S2 prose 東京',
      base_text: 'two text',
      updated_at: 1,
      generation: 4,
    });
    useEditorStore.getState().restoreRecovery();
    await settleJournal();
    const state = useEditorStore.getState();
    expect(state.draft).toBe('saved base');
    expect(state.saveState).toBe('clean');
    expect(state.recovery?.scene_id).toBe('S2');
    expect(journalCalls('journal_record')).toEqual([]);
  });

  it('a late successful discard after reset and same-scope reopen cannot hide the reopened offer (M-B/M-A)', async () => {
    const entries = installStatefulJournal(
      { [`${PROJECT_PATH}|S1`]: { generation: 2, draft: 'S1 crash draft', base_text: 'saved base' } },
      { hold: (cmd, args) => cmd === 'journal_discard' && args.scene_id === 'S1' },
    );
    openScene();
    useEditorStore.getState().setRecovery({
      version: 1,
      project_path: PROJECT_PATH,
      scene_id: 'S1',
      draft: 'S1 crash draft',
      base_text: 'saved base',
      updated_at: 1,
      generation: 2,
    });
    const discarding = useEditorStore.getState().discardRecovery();
    // The project is closed and the same project/scene reopened in a fresh
    // session; meanwhile another writer replaced the entry, and the
    // reopened panel offers the replacement.
    useEditorStore.getState().reset();
    entries.set(`${PROJECT_PATH}|S1`, { generation: 6, draft: 'replaced crash draft 東京', base_text: 'saved base' });
    useEditorStore.getState().openScene({ id: 'S1', title: 'One', text: 'saved base' });
    useEditorStore.getState().setRecovery({
      version: 1,
      project_path: PROJECT_PATH,
      scene_id: 'S1',
      draft: 'replaced crash draft 東京',
      base_text: 'saved base',
      updated_at: 2,
      generation: 6,
    });
    releaseHeld();
    await discarding;
    await settleJournal();
    // The closed session's late completion must not hide the reopened
    // session's offer…
    expect(useEditorStore.getState().recovery?.generation).toBe(6);
    // …nor clobber the reopened session's token ownership.
    useEditorStore.getState().edit('fresh typing');
    await vi.advanceTimersByTimeAsync(400);
    const records = journalCalls('journal_record');
    expect(records).toHaveLength(1);
    expect(records[0]?.args.expected_generation).toBe(6);
    expect(entries.get(`${PROJECT_PATH}|S1`)?.draft).toBe('fresh typing');
  });
});

export type { DraftRecord };
