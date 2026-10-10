import { beforeEach, describe, expect, it } from 'vitest';
import { useProjectStore } from './projectStore';
import { editorIsDirty, useEditorStore } from './editorStore';
import { setApi } from './apiHolder';
import { apiWith } from '../lib/ipc';
import { contractInvoke, emptySnapshot, fakeInvoke, liveStudioInvoke, makeScene } from '../test/fixtures';
import type { ProjectKind } from '@contract/snapshot';

beforeEach(async () => {
  await useProjectStore.getState().close();
});

describe('projectStore', () => {
  it('hydrates a created series', async () => {
    const created = emptySnapshot();
    const { fn, calls } = fakeInvoke(() => created);
    setApi(apiWith(fn));
    const ok = await useProjectStore.getState().createSeries({ path: '/tmp/s.byron', title: 'T', kind: 'original' });
    expect(ok).toBe(true);
    expect(calls[0]?.cmd).toBe('create_series');
    expect(useProjectStore.getState().status).toBe('ready');
    expect(useProjectStore.getState().project?.title).toBe('Test Series');
  });

  it('refuses the retired kind the facade no longer accepts', async () => {
    const { fn } = contractInvoke(() => emptySnapshot());
    setApi(apiWith(fn));
    // 'source' was the old launcher default; byron-studio rejects it.
    const retiredKind = 'source' as unknown as ProjectKind;
    const ok = await useProjectStore.getState().createSeries({ path: '/tmp/s.byron', title: 'T', kind: retiredKind });
    expect(ok).toBe(false);
    expect(useProjectStore.getState().error).toMatch(/Choose original, reference, or fix_it/);
    expect(useProjectStore.getState().status).toBe('error');
    expect(useProjectStore.getState().project).toBeNull();
  });

  it('keeps the launcher state and error on a failed open', async () => {
    const { fn } = fakeInvoke(() => {
      throw 'not a series';
    });
    setApi(apiWith(fn));
    const ok = await useProjectStore.getState().openSeries('/nope');
    expect(ok).toBe(false);
    const state = useProjectStore.getState();
    expect(state.status).toBe('error');
    expect(state.error).toBe('not a series');
    expect(state.project).toBeNull();
  });

  it('applies capture_note snapshots to the notebook', async () => {
    let noteAdded = false;
    const { fn } = fakeInvoke(() => {
      if (noteAdded) {
        return emptySnapshot({ notebook: [{ id: 'N1', body: 'a thought', created_at: '2026-10-10T00:00:00Z' }] });
      }
      return emptySnapshot();
    });
    setApi(apiWith(fn));
    await useProjectStore.getState().openSeries('/tmp/s.byron');
    noteAdded = true;
    const ok = await useProjectStore.getState().captureNote('a thought');
    expect(ok).toBe(true);
    expect(useProjectStore.getState().snapshot?.notebook).toHaveLength(1);
  });

  it('hydrates the forked project and reports source_path', async () => {
    const fork = emptySnapshot({
      project: { path: '/tmp/fork.byron', title: 'Fix It', kind: 'fix_it', source_path: '/tmp/s.byron' },
    });
    const { fn, calls } = fakeInvoke(() => fork);
    setApi(apiWith(fn));
    const ok = await useProjectStore.getState().forkSeries('/tmp/fork.byron', 'Fix It');
    expect(ok).toBe(true);
    expect(calls[0]?.cmd).toBe('fork_series');
    const state = useProjectStore.getState();
    expect(state.project?.kind).toBe('fix_it');
    expect(state.project?.source_path).toBe('/tmp/s.byron');
  });

  it('runs check_series and stores findings', async () => {
    const withFindings = emptySnapshot({
      findings: [
        { id: 'FD1', rule: 'dropped_thread', severity: 'warning', span: null, position: { book: 1, chapter: 3, scene: 0 }, message: 'Thread opened but not mentioned', evidence: [], fix: null, context_sent: null },
      ],
    });
    const { fn } = fakeInvoke(() => withFindings);
    setApi(apiWith(fn));
    const ok = await useProjectStore.getState().checkSeries();
    expect(ok).toBe(true);
    expect(useProjectStore.getState().snapshot?.findings).toHaveLength(1);
  });

  it('surfaces mutation errors without clearing the project', async () => {
    const { fn } = fakeInvoke(() => emptySnapshot());
    setApi(apiWith(fn));
    await useProjectStore.getState().openSeries('/tmp/s.byron');
    const failInvoke = fakeInvoke(() => {
      throw 'backend exploded';
    });
    setApi(apiWith(failInvoke.fn));
    const ok = await useProjectStore.getState().checkSeries();
    expect(ok).toBe(false);
    const state = useProjectStore.getState();
    expect(state.error).toBe('backend exploded');
    expect(state.project).not.toBeNull();
  });

  it('close awaits close_series and clears the project', async () => {
    const live = liveStudioInvoke();
    setApi(apiWith(live.fn));
    await useProjectStore.getState().openSeries('/tmp/s.byron');
    expect(useProjectStore.getState().project).not.toBeNull();
    const ok = await useProjectStore.getState().close();
    expect(ok).toBe(true);
    expect(live.calls.some((c) => c.cmd === 'close_series')).toBe(true);
    const state = useProjectStore.getState();
    expect(state.project).toBeNull();
    expect(state.snapshot).toBeNull();
    expect(state.status).toBe('idle');
    expect(live.openSnapshot()).toBeNull();
  });

  it('a failed close keeps the project open and surfaces the error', async () => {
    const live = liveStudioInvoke();
    setApi(apiWith(live.fn));
    await useProjectStore.getState().openSeries('/tmp/s.byron');
    // Simulate a poisoned backend: close_series fails after the open.
    const failing = fakeInvoke((cmd) => {
      if (cmd === 'close_series') throw 'studio state poisoned';
      return emptySnapshot();
    });
    setApi(apiWith(failing.fn));
    const ok = await useProjectStore.getState().close();
    expect(ok).toBe(false);
    const state = useProjectStore.getState();
    expect(state.error).toBe('studio state poisoned');
    expect(state.project).not.toBeNull();
    expect(state.snapshot).not.toBeNull();
  });

  it('after close the live backend rejects get_snapshot instead of reopening', async () => {
    const live = liveStudioInvoke();
    setApi(apiWith(live.fn));
    await useProjectStore.getState().openSeries('/tmp/s.byron');
    await useProjectStore.getState().close();
    // The backend state is really gone: a fresh boot-restore read fails.
    await expect(live.fn('get_snapshot', {})).rejects.toThrow('No project open');
  });

  it('closing with no project open needs no backend call', async () => {
    const live = liveStudioInvoke();
    setApi(apiWith(live.fn));
    const ok = await useProjectStore.getState().close();
    expect(ok).toBe(true);
    expect(live.calls.some((c) => c.cmd === 'close_series')).toBe(false);
  });

  it('close while a save is in flight stays guarded by the editor', async () => {
    // Guard preservation: close does not touch the editor store; App resets
    // it only after the backend confirmed. The guard consults editorIsDirty.
    const live = liveStudioInvoke();
    setApi(apiWith(live.fn));
    await useProjectStore.getState().openSeries('/tmp/s.byron');
    let releaseSave: (snapshot: ReturnType<typeof emptySnapshot>) => void = () => {};
    const gate = new Promise<ReturnType<typeof emptySnapshot>>((resolve) => {
      releaseSave = resolve;
    });
    const gated = fakeInvoke((cmd) => {
      if (cmd === 'save_scene') return gate;
      return emptySnapshot();
    });
    setApi(apiWith(gated.fn));
    useProjectStore.getState().hydrate(
      emptySnapshot({
        scenes: [makeScene({ id: 'S1', position: { book: 1, chapter: 1, scene: 0 }, title: 'One', text: 'prose' })],
      }),
    );
    useEditorStore.getState().openScene({ id: 'S1', title: 'One', text: 'prose' });
    useEditorStore.getState().edit('prose, unsaved');
    const saving = useEditorStore.getState().save();
    expect(editorIsDirty(useEditorStore.getState())).toBe(true);
    releaseSave(emptySnapshot({
      scenes: [makeScene({ id: 'S1', position: { book: 1, chapter: 1, scene: 0 }, title: 'One', text: 'prose, unsaved' })],
    }));
    await saving;
    setApi(apiWith(live.fn));
    await useProjectStore.getState().close();
    // The editor still holds its state until App explicitly resets after a
    // successful close; the store itself never discards prose.
    expect(useEditorStore.getState().draft).toBe('prose, unsaved');
  });
});
