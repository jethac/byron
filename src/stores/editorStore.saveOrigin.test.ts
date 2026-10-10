/**
 * F2 origin-identity regressions (#93 audit 6103229897): a save captures its
 * origin scene/project/session at start, and neither completion may claim
 * anything once the editor has moved on. A late FAILED save after confirmed
 * navigation must not flag the new scene and must not file the new scene's
 * draft under the origin scene's journal scope; stale completions after a
 * reset + same-scope reopen claim nothing from the fresh session; same-origin
 * failed saves keep the newest typing protected in the journal; the clean
 * failed-save protection from d36de18 (I-J) is retained.
 *
 * The journal double implements the backend protocol (monotonic generations,
 * CAS on record/discard) like editorStore.recovery.test.ts — assertions read
 * the real recorded calls and durable entries, never mirrored mocks.
 */
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { useEditorStore } from './editorStore';
import { useProjectStore } from './projectStore';
import { setApi } from './apiHolder';
import { apiWith } from '../lib/ipc';
import { setRecoveryApi, resetRecoveryApi } from './recoveryApiHolder';
import { recoveryWith } from '../lib/recoverySingleton';
import { resetProjectStore, emptySnapshot, fakeInvoke, makeScene } from '../test/fixtures';

const PROJECT_PATH = '/tmp/origin.byron';

interface JournalCall {
  cmd: string;
  args: Record<string, unknown>;
}

interface FakeEntry {
  generation: number;
  draft: string;
  base_text: string;
}

let journalIpc: JournalCall[] = [];

/**
 * Stateful protocol double: journal_record enforces the CAS generation and
 * stores entries per project+scene; journal_read/discard/list behave like
 * the backend. Not scoped to one test's expectations.
 */
function installStatefulJournal(
  seeds: Record<string, FakeEntry> = {},
): Map<string, FakeEntry> {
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
      if (cmd === 'journal_discard') {
        if (!entry || entry.generation !== args.expected_generation) {
          return Promise.resolve(false);
        }
        entries.delete(key);
        return Promise.resolve(true);
      }
      if (cmd === 'journal_list') return Promise.resolve([]);
      return Promise.resolve(null);
    }),
  );
  return entries;
}

function journalCalls(cmd: string): JournalCall[] {
  return journalIpc.filter((c) => c.cmd === cmd);
}

function snapshotFor(sceneTexts: Record<string, string>) {
  return emptySnapshot({
    project: { path: PROJECT_PATH, title: 'Origin', kind: 'original', source_path: null },
    scenes: [
      makeScene({ id: 'SA', position: { book: 1, chapter: 1, scene: 1 }, title: 'A', text: sceneTexts.SA ?? 'A saved' }),
      makeScene({ id: 'SB', position: { book: 1, chapter: 1, scene: 2 }, title: 'B', text: sceneTexts.SB ?? 'B saved' }),
    ],
  });
}

beforeEach(() => {
  vi.useFakeTimers();
  useEditorStore.getState().reset();
  resetProjectStore();
  useProjectStore.getState().hydrate(snapshotFor({}));
  installStatefulJournal();
});

afterEach(() => {
  vi.useRealTimers();
  resetRecoveryApi();
});

describe('editorStore persist origin guards (F2)', () => {
  it('a late save failure after confirmed navigation flags nothing and journals nothing', async () => {
    let rejectSave: (error: Error) => void = () => {};
    setApi(
      apiWith((cmd, args) => {
        if (cmd === 'save_scene' && (args as { id?: string })?.id === 'SA') {
          return new Promise<never>((_resolve, reject) => {
            rejectSave = reject;
          });
        }
        return Promise.resolve(snapshotFor({}));
      }),
    );
    const editor = useEditorStore.getState();
    editor.openScene({ id: 'SA', title: 'A', text: 'A saved' });
    editor.edit('A unsaved typing');
    const saving = editor.save();
    await vi.advanceTimersByTimeAsync(0);
    // The author confirms navigation to SB while the save is in flight and
    // types into SB; SB's debounced journal write is now pending.
    expect(editor.tryNavigate('SB')).toBe(false);
    editor.confirmNavigation();
    useEditorStore.getState().edit('B typed text');

    rejectSave(new Error('disk write failed'));
    expect(await saving).toBe(false);

    // (a) SB's editor is NOT flagged: the failure belonged to SA.
    const s = useEditorStore.getState();
    expect(s.activeSceneId).toBe('SB');
    expect(s.saveState).toBe('dirty');
    expect(s.saveError).toBeNull();
    expect(s.draft).toBe('B typed text');

    // (b) Nothing was journaled by the stale failure; SB's own pending
    // debounce then journals B's draft under B's scope.
    await vi.advanceTimersByTimeAsync(400);
    expect(journalCalls('journal_record')).toEqual([
      {
        cmd: 'journal_record',
        args: {
          project_path: PROJECT_PATH,
          scene_id: 'SB',
          draft: 'B typed text',
          base_text: 'B saved',
          expected_generation: 0,
        },
      },
    ]);
  });

  it('a late save failure with an untouched new scene keeps that scene clean', async () => {
    let rejectSave: (error: Error) => void = () => {};
    setApi(
      apiWith((cmd, args) => {
        if (cmd === 'save_scene' && (args as { id?: string })?.id === 'SA') {
          return new Promise<never>((_resolve, reject) => {
            rejectSave = reject;
          });
        }
        return Promise.resolve(snapshotFor({}));
      }),
    );
    const editor = useEditorStore.getState();
    editor.openScene({ id: 'SA', title: 'A', text: 'A saved' });
    editor.edit('A unsaved typing');
    const saving = editor.save();
    await vi.advanceTimersByTimeAsync(0);
    expect(editor.tryNavigate('SB')).toBe(false);
    editor.confirmNavigation();
    rejectSave(new Error('disk write failed'));
    expect(await saving).toBe(false);

    const s = useEditorStore.getState();
    expect(s.activeSceneId).toBe('SB');
    expect(s.saveState).toBe('clean');
    expect(s.saveError).toBeNull();
    expect(journalCalls('journal_record')).toEqual([]);
  });

  it('a same-origin failed save still surfaces the error and journals the newest draft', async () => {
    const entries = installStatefulJournal();
    let rejectSave: (error: Error) => void = () => {};
    setApi(
      apiWith((cmd, args) => {
        if (cmd === 'save_scene' && (args as { id?: string })?.id === 'SA') {
          return new Promise<never>((_resolve, reject) => {
            rejectSave = reject;
          });
        }
        return Promise.resolve(snapshotFor({}));
      }),
    );
    const editor = useEditorStore.getState();
    editor.openScene({ id: 'SA', title: 'A', text: 'A saved' });
    editor.edit('first attempt');
    const saving = editor.save();
    await vi.advanceTimersByTimeAsync(0);
    // Same-origin newer typing while the save is in flight.
    editor.edit('first attempt, then more');
    rejectSave(new Error('disk write failed'));
    expect(await saving).toBe(false);

    const s = useEditorStore.getState();
    expect(s.activeSceneId).toBe('SA');
    expect(s.saveState).toBe('error');
    expect(s.saveError).toBe('disk write failed');
    expect(s.draft).toBe('first attempt, then more');
    // The newest same-origin draft is protected in the journal — not the
    // stale text that was submitted.
    await vi.advanceTimersByTimeAsync(0);
    const records = journalCalls('journal_record');
    expect(records[records.length - 1]?.args).toEqual({
      project_path: PROJECT_PATH,
      scene_id: 'SA',
      draft: 'first attempt, then more',
      base_text: 'A saved',
      expected_generation: 0,
    });
    expect(entries.get(`${PROJECT_PATH}|SA`)?.draft).toBe('first attempt, then more');
  });

  it('a late FAILED save after reset + same-scope reopen claims nothing from the fresh session', async () => {
    const entries = installStatefulJournal();
    let rejectOldSave: () => void = () => {};
    let oldSaveSeen = false;
    setApi(
      apiWith((cmd, args) => {
        if (cmd === 'save_scene' && (args as { id?: string })?.id === 'SA' && !oldSaveSeen) {
          oldSaveSeen = true;
          return new Promise<never>((_resolve, reject) => {
            rejectOldSave = () => reject(new Error('disk write failed'));
          });
        }
        return Promise.resolve(snapshotFor({}));
      }),
    );
    const editor = useEditorStore.getState();
    editor.openScene({ id: 'SA', title: 'A', text: 'A saved' });
    editor.edit('session one draft');
    const saving = editor.save();
    await vi.advanceTimersByTimeAsync(0);

    // The project is closed and the SAME project/scene reopens in a fresh
    // session; the author types a new draft there.
    useEditorStore.getState().reset();
    useProjectStore.getState().hydrate(snapshotFor({}));
    useEditorStore.getState().openScene({ id: 'SA', title: 'A', text: 'A saved' });
    useEditorStore.getState().edit('fresh session draft');

    rejectOldSave();
    expect(await saving).toBe(false);

    // The fresh session is untouched by the stale failure: no error flags,
    // and the fresh typing journals normally afterwards.
    const s = useEditorStore.getState();
    expect(s.saveState).toBe('dirty');
    expect(s.saveError).toBeNull();
    expect(s.draft).toBe('fresh session draft');
    expect(journalCalls('journal_record')).toEqual([]);
    await vi.advanceTimersByTimeAsync(400);
    expect(journalCalls('journal_record')).toEqual([
      {
        cmd: 'journal_record',
        args: {
          project_path: PROJECT_PATH,
          scene_id: 'SA',
          draft: 'fresh session draft',
          base_text: 'A saved',
          expected_generation: 0,
        },
      },
    ]);
    expect(entries.get(`${PROJECT_PATH}|SA`)?.draft).toBe('fresh session draft');
  });

  it('a late SUCCESSFUL save after reset + same-scope reopen claims nothing from the fresh session', async () => {
    installStatefulJournal();
    let resolveOldSave: (snapshot: unknown) => void = () => {};
    let oldSaveSeen = false;
    setApi(
      apiWith((cmd, args) => {
        if (cmd === 'save_scene' && (args as { id?: string })?.id === 'SA' && !oldSaveSeen) {
          oldSaveSeen = true;
          return new Promise((resolve) => {
            resolveOldSave = resolve;
          });
        }
        return Promise.resolve(snapshotFor({}));
      }),
    );
    const editor = useEditorStore.getState();
    editor.openScene({ id: 'SA', title: 'A', text: 'A saved' });
    editor.edit('session one draft');
    const saving = editor.save();
    await vi.advanceTimersByTimeAsync(0);

    useEditorStore.getState().reset();
    useProjectStore.getState().hydrate(snapshotFor({}));
    useEditorStore.getState().openScene({ id: 'SA', title: 'A', text: 'A saved' });
    useEditorStore.getState().edit('fresh session draft');

    resolveOldSave(snapshotFor({ SA: 'session one draft' }));
    expect(await saving).toBe(true);

    // The fresh session keeps its own draft and dirty state; the stale
    // success must not adopt its savedText or cancel/retarget journal work.
    const s = useEditorStore.getState();
    expect(s.draft).toBe('fresh session draft');
    expect(s.savedText).toBe('A saved');
    expect(s.saveState).toBe('dirty');
    await vi.advanceTimersByTimeAsync(400);
    const records = journalCalls('journal_record');
    expect(records).toHaveLength(1);
    expect(records[0]?.args.draft).toBe('fresh session draft');
    expect(records[0]?.args.scene_id).toBe('SA');
  });
});

describe('persist origin project-path ownership (review 6103396073)', () => {
  /**
   * projectStore swaps its path (fork/apply) or clears it (close)
   * synchronously BEFORE the outer awaited App call resets the editor, so a
   * save completion can land in that window with the origin scene still on
   * the desk and the epoch unchanged. Both completions must re-verify the
   * captured project path: a completion whose project is no longer open
   * under the same path claims nothing — no flags, no snapshot/editor
   * adoption, no journal work (an undecided crash entry stays undecided).
   */
  function snapshotForProject(path: string) {
    return emptySnapshot({
      project: { path, title: 'Next', kind: 'fix_it', source_path: PROJECT_PATH },
      scenes: [
        makeScene({ id: 'SA', position: { book: 1, chapter: 1, scene: 1 }, title: 'A', text: 'A saved' }),
        makeScene({ id: 'SB', position: { book: 1, chapter: 1, scene: 2 }, title: 'B', text: 'B saved' }),
      ],
    });
  }

  it('a late save failure after the project path changed flags nothing and journals nothing', async () => {
    let rejectSave: (error: Error) => void = () => {};
    setApi(
      apiWith((cmd, args) => {
        if (cmd === 'save_scene' && (args as { id?: string })?.id === 'SA') {
          return new Promise<never>((_resolve, reject) => {
            rejectSave = reject;
          });
        }
        return Promise.resolve(snapshotFor({}));
      }),
    );
    const editor = useEditorStore.getState();
    editor.openScene({ id: 'SA', title: 'A', text: 'A saved' });
    editor.edit('A unsaved typing');
    const saving = editor.save();
    await vi.advanceTimersByTimeAsync(0);
    // Real projectStore transition: the next project hydrates synchronously
    // while the save is on the wire; the outer awaited App reset has not run.
    useProjectStore.getState().hydrate(snapshotForProject('/tmp/next.byron'));

    rejectSave(new Error('disk write failed'));
    expect(await saving).toBe(false);

    // Window before App's reset: the stale failure owns nothing — no error
    // or dirty flag on the editor now showing, prose kept, no journal write
    // anywhere (the origin scope belongs to a project that is no longer
    // open; the new project's draft is never filed under it).
    const s = useEditorStore.getState();
    expect(s.activeSceneId).toBe('SA');
    expect(s.saveState).toBe('saving');
    expect(s.saveError).toBeNull();
    expect(s.draft).toBe('A unsaved typing');
    await vi.advanceTimersByTimeAsync(0);
    expect(journalCalls('journal_record')).toEqual([]);
    expect(journalCalls('journal_discard')).toEqual([]);
    // App then resets the editor for the new project; the fresh session is
    // clean and empty.
    useEditorStore.getState().reset();
    const after = useEditorStore.getState();
    expect(after.saveState).toBe('clean');
    expect(after.draft).toBe('');
    await vi.advanceTimersByTimeAsync(400);
    expect(journalCalls('journal_record')).toEqual([]);
  });

  it('a late save failure after the project closed flags nothing and journals nothing', async () => {
    let rejectSave: (error: Error) => void = () => {};
    setApi(
      apiWith((cmd) => {
        if (cmd === 'save_scene') {
          return new Promise<never>((_resolve, reject) => {
            rejectSave = reject;
          });
        }
        if (cmd === 'close_series') return Promise.resolve(null);
        return Promise.resolve(snapshotFor({}));
      }),
    );
    const editor = useEditorStore.getState();
    editor.openScene({ id: 'SA', title: 'A', text: 'A saved' });
    editor.edit('A unsaved typing');
    const saving = editor.save();
    await vi.advanceTimersByTimeAsync(0);
    // Real close transition: close_series confirmed and projectStore
    // cleared the project synchronously; App's reset comes after the
    // awaited close() returns.
    expect(await useProjectStore.getState().close()).toBe(true);
    expect(useProjectStore.getState().project).toBeNull();

    rejectSave(new Error('disk write failed'));
    expect(await saving).toBe(false);

    const s = useEditorStore.getState();
    expect(s.activeSceneId).toBe('SA');
    expect(s.saveState).toBe('saving');
    expect(s.saveError).toBeNull();
    expect(s.draft).toBe('A unsaved typing');
    await vi.advanceTimersByTimeAsync(0);
    expect(journalCalls('journal_record')).toEqual([]);
    useEditorStore.getState().reset();
    await vi.advanceTimersByTimeAsync(400);
    expect(journalCalls('journal_record')).toEqual([]);
  });

  it('a late SUCCESSFUL save after the project path changed hydrates nothing and adopts nothing', async () => {
    // An undecided crash draft exists for the origin scope: a stale success
    // must leave it exactly as it is (no cleanup, no re-record, no cancel).
    const entries = installStatefulJournal({
      [`${PROJECT_PATH}|SA`]: { generation: 2, draft: 'crash draft 東京', base_text: 'A saved' },
    });
    let resolveSave: (snapshot: unknown) => void = () => {};
    setApi(
      apiWith((cmd, args) => {
        if (cmd === 'save_scene' && (args as { id?: string })?.id === 'SA') {
          return new Promise((resolve) => {
            resolveSave = resolve;
          });
        }
        return Promise.resolve(snapshotFor({}));
      }),
    );
    const editor = useEditorStore.getState();
    editor.openScene({ id: 'SA', title: 'A', text: 'A saved' });
    editor.edit('A unsaved typing');
    const saving = editor.save();
    await vi.advanceTimersByTimeAsync(0);
    useProjectStore.getState().hydrate(snapshotForProject('/tmp/next.byron'));

    resolveSave(snapshotFor({ SA: 'A unsaved typing' }));
    expect(await saving).toBe(true);

    // No snapshot adoption into the next project, no editor adoption, no
    // journal upkeep: the origin crash entry stays undecided.
    expect(useProjectStore.getState().project?.path).toBe('/tmp/next.byron');
    expect(useProjectStore.getState().snapshot?.project.title).toBe('Next');
    const s = useEditorStore.getState();
    expect(s.savedText).toBe('A saved');
    expect(s.draft).toBe('A unsaved typing');
    expect(s.saveState).toBe('saving');
    expect(s.saveError).toBeNull();
    await vi.advanceTimersByTimeAsync(0);
    expect(journalCalls('journal_read')).toEqual([]);
    expect(journalCalls('journal_record')).toEqual([]);
    expect(journalCalls('journal_discard')).toEqual([]);
    expect(entries.get(`${PROJECT_PATH}|SA`)).toEqual({
      generation: 2,
      draft: 'crash draft 東京',
      base_text: 'A saved',
    });
    useEditorStore.getState().reset();
  });

  it('a late SUCCESSFUL save after the project closed claims nothing before the reset', async () => {
    const entries = installStatefulJournal({
      [`${PROJECT_PATH}|SA`]: { generation: 3, draft: 'crash draft 東京', base_text: 'A saved' },
    });
    let resolveSave: (snapshot: unknown) => void = () => {};
    setApi(
      apiWith((cmd, args) => {
        if (cmd === 'save_scene' && (args as { id?: string })?.id === 'SA') {
          return new Promise((resolve) => {
            resolveSave = resolve;
          });
        }
        if (cmd === 'close_series') return Promise.resolve(null);
        return Promise.resolve(snapshotFor({}));
      }),
    );
    const editor = useEditorStore.getState();
    editor.openScene({ id: 'SA', title: 'A', text: 'A saved' });
    editor.edit('A unsaved typing');
    const saving = editor.save();
    await vi.advanceTimersByTimeAsync(0);
    expect(await useProjectStore.getState().close()).toBe(true);

    resolveSave(snapshotFor({ SA: 'A unsaved typing' }));
    expect(await saving).toBe(true);

    // The cleared projectStore must not be rehydrated with the closed
    // project's snapshot; the editor must not mark the text saved; the
    // undecided crash entry must survive untouched.
    expect(useProjectStore.getState().project).toBeNull();
    expect(useProjectStore.getState().snapshot).toBeNull();
    const s = useEditorStore.getState();
    expect(s.savedText).toBe('A saved');
    expect(s.draft).toBe('A unsaved typing');
    expect(s.saveState).toBe('saving');
    expect(s.saveError).toBeNull();
    await vi.advanceTimersByTimeAsync(0);
    expect(journalCalls('journal_read')).toEqual([]);
    expect(journalCalls('journal_record')).toEqual([]);
    expect(journalCalls('journal_discard')).toEqual([]);
    expect(entries.get(`${PROJECT_PATH}|SA`)?.generation).toBe(3);
    // App's reset then gives the next launch a clean session.
    useEditorStore.getState().reset();
    const after = useEditorStore.getState();
    expect(after.saveState).toBe('clean');
  });

  it('a save with no open project refuses without flagging', async () => {
    resetProjectStore();
    useEditorStore.getState().openScene({ id: 'SA', title: 'A', text: 'A saved' });
    useEditorStore.getState().edit('orphan typing');
    const { fn, calls } = fakeInvoke(() => snapshotFor({}));
    setApi(apiWith(fn));
    // No origin project: there is nothing to save into and no identity a
    // completion could verify. The save is refused before flagging anything
    // and never marks the text saved (no unsafe null-path adoption).
    expect(await useEditorStore.getState().save()).toBe(false);
    expect(calls.some((c) => c.cmd === 'save_scene')).toBe(false);
    const s = useEditorStore.getState();
    expect(s.saveState).toBe('dirty');
    expect(s.saveError).toBeNull();
    expect(s.draft).toBe('orphan typing');
  });
});

describe('editorStore debounced typing never issues clear-capable writes (I-K)', () => {
  it('typing and reverting to the saved base within one debounce journals nothing and keeps the crash entry', async () => {
    // A differing crash draft exists for the active scene and its offer
    // planted the scoped token (the normal DeskPanel offer read).
    const entries = installStatefulJournal({
      [`${PROJECT_PATH}|SA`]: { generation: 2, draft: 'crash draft 東京', base_text: 'A saved' },
    });
    useEditorStore.getState().openScene({ id: 'SA', title: 'A', text: 'A saved' });
    useEditorStore.getState().setRecovery({
      version: 1,
      project_path: PROJECT_PATH,
      scene_id: 'SA',
      draft: 'crash draft 東京',
      base_text: 'A saved',
      updated_at: 1,
      generation: 2,
    });
    // One character typed and reverted within one debounce window: every
    // edit restarts the timer, so no dirty write ever lands.
    useEditorStore.getState().edit('A saved X');
    useEditorStore.getState().edit('A saved');
    await vi.advanceTimersByTimeAsync(400);
    // A clean editor has nothing unsaved to journal: zero records, and the
    // undecided crash draft and its offer survive untouched.
    expect(journalCalls('journal_record')).toEqual([]);
    expect(entries.get(`${PROJECT_PATH}|SA`)?.draft).toBe('crash draft 東京');
    expect(entries.get(`${PROJECT_PATH}|SA`)?.generation).toBe(2);
    expect(useEditorStore.getState().recovery?.generation).toBe(2);
    // The next genuinely dirty typing spends the planted generation
    // directly: no forced re-sync read, no token loss.
    useEditorStore.getState().edit('new typing on top');
    await vi.advanceTimersByTimeAsync(400);
    expect(journalCalls('journal_read')).toEqual([]);
    const records = journalCalls('journal_record');
    expect(records).toEqual([
      {
        cmd: 'journal_record',
        args: {
          project_path: PROJECT_PATH,
          scene_id: 'SA',
          draft: 'new typing on top',
          base_text: 'A saved',
          expected_generation: 2,
        },
      },
    ]);
    expect(entries.get(`${PROJECT_PATH}|SA`)?.draft).toBe('new typing on top');
  });

  it('the cleanup-resynced token variant also skips the clean enqueue', async () => {
    // A successful clean save ran the cleanup's re-sync against a differing
    // crash entry (retained, token left at its generation). Type+revert
    // within one debounce afterwards must not issue a clear-capable record.
    const entries = installStatefulJournal({
      [`${PROJECT_PATH}|SA`]: { generation: 5, draft: 'crash draft 東京', base_text: 'A saved' },
    });
    useEditorStore.getState().openScene({ id: 'SA', title: 'A', text: 'A saved' });
    const apiCalls = fakeInvoke(() => snapshotFor({}));
    setApi(apiWith(apiCalls.fn));
    expect(await useEditorStore.getState().save()).toBe(true);
    expect(journalCalls('journal_discard')).toEqual([]); // differing entry retained
    useEditorStore.getState().edit('A saved X');
    useEditorStore.getState().edit('A saved');
    await vi.advanceTimersByTimeAsync(400);
    expect(journalCalls('journal_record')).toEqual([]);
    expect(entries.get(`${PROJECT_PATH}|SA`)?.draft).toBe('crash draft 東京');
    expect(entries.get(`${PROJECT_PATH}|SA`)?.generation).toBe(5);
    // Dirty typing still spends the re-synced token directly.
    useEditorStore.getState().edit('new typing on top');
    await vi.advanceTimersByTimeAsync(400);
    const records = journalCalls('journal_record');
    expect(records).toHaveLength(1);
    expect(records[0]?.args.expected_generation).toBe(5);
    expect(entries.get(`${PROJECT_PATH}|SA`)?.draft).toBe('new typing on top');
  });
});
