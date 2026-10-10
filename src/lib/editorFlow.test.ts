/**
 * The confirmed-save guard contract: file-producing operations may only run
 * against prose the backend actually confirmed for the project/scene the
 * guard was entered with. A bare save() bool is not enough — save() returns
 * true while a newer draft stays dirty by design.
 */
import { describe, expect, it, beforeEach } from 'vitest';
import { ensureSaved } from './editorFlow';
import { useEditorStore } from '../stores/editorStore';
import { useProjectStore } from '../stores/projectStore';
import { setApi } from '../stores/apiHolder';
import { apiWith } from './ipc';
import { resetProjectStore, emptySnapshot, fakeInvoke, makeScene } from '../test/fixtures';
import type { ProjectSnapshot as Snapshot } from '@contract/snapshot';
import type { FakeResponder } from '../test/fixtures';

const SCENE = { id: 'S1', position: { book: 1, chapter: 1, scene: 1 }, title: 'One' };
const SNAPSHOT: Snapshot = emptySnapshot({
  scenes: [makeScene({ ...SCENE, text: 'Saved prose.' })],
});

function snapshotWithText(text: string): Snapshot {
  return emptySnapshot({ scenes: [makeScene({ ...SCENE, text })] });
}

function setup(responder: FakeResponder) {
  const { fn, calls } = fakeInvoke(responder);
  setApi(apiWith(fn));
  useProjectStore.getState().hydrate(SNAPSHOT);
  return { calls };
}

beforeEach(() => {
  useEditorStore.getState().reset();
  resetProjectStore();
});

describe('ensureSaved', () => {
  it('confirms a clean editor without invoking anything', async () => {
    const { calls } = setup(() => SNAPSHOT);
    useEditorStore.getState().openScene({ id: 'S1', title: 'One', text: 'Saved prose.' });
    await expect(ensureSaved()).resolves.toEqual({ ok: true });
    expect(calls).toEqual([]);
  });

  it('returns the save error verbatim and does not loop saves on failure', async () => {
    const { calls } = setup(() => {
      throw new Error('database is locked');
    });
    useEditorStore.getState().openScene({ id: 'S1', title: 'One', text: 'Saved prose.' });
    useEditorStore.getState().edit('Unsaved draft.');
    const result = await ensureSaved();
    expect(result).toEqual({ ok: false, reason: 'database is locked' });
    expect(calls.filter((c) => c.cmd === 'save_scene')).toHaveLength(1);
    expect(useEditorStore.getState().draft).toBe('Unsaved draft.');
  });

  it('refuses with a retry message when the draft moved past the saved text', async () => {
    // The double echoes the submitted text. The author typed on during the
    // flight: the store's own coalescing issues the follow-up save (its job,
    // not the guard's), the newest draft still outlives the reply, and the
    // guard refuses instead of looping yet another save.
    const { calls } = setup(() => SNAPSHOT);
    useEditorStore.getState().openScene({ id: 'S1', title: 'One', text: 'Saved prose.' });
    useEditorStore.getState().edit('Draft two.');
    const inFlight = useEditorStore.getState().save();
    useEditorStore.getState().edit('Draft three.');
    const result = await ensureSaved();
    await inFlight;
    expect(result).toEqual({
      ok: false,
      reason: expect.stringMatching(/save again, then retry/i),
    });
    expect(calls.filter((c) => c.cmd === 'save_scene')).toHaveLength(2);
    expect(useEditorStore.getState().draft).toBe('Draft three.');
    expect(useEditorStore.getState().saveState).toBe('dirty');
  });

  it('confirms after one save persisted the newest draft', async () => {
    const { calls } = setup((cmd) => {
      if (cmd === 'save_scene') return snapshotWithText('Draft two.');
      return SNAPSHOT;
    });
    useEditorStore.getState().openScene({ id: 'S1', title: 'One', text: 'Saved prose.' });
    useEditorStore.getState().edit('Draft two.');
    await expect(ensureSaved()).resolves.toEqual({ ok: true });
    expect(calls.map((c) => c.cmd)).toEqual(['save_scene']);
    expect(useEditorStore.getState().saveState).toBe('clean');
  });
});
