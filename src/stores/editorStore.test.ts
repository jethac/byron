import { beforeEach, describe, expect, it } from 'vitest';
import { useEditorStore, editorIsDirty } from './editorStore';
import { useProjectStore } from './projectStore';
import { setApi } from './apiHolder';
import { apiWith } from '../lib/ipc';
import { resetProjectStore, emptySnapshot, fakeInvoke, makeScene } from '../test/fixtures';

beforeEach(() => {
  useEditorStore.getState().reset();
  resetProjectStore();
  // Contract-accurate state (review 6103396073): a scene editor exists only
  // inside an open project, and saves verify their origin project identity.
  useProjectStore.getState().hydrate(projectSnapshot('Existing prose.'));
});

function openScene(text = 'Existing prose.') {
  useEditorStore.getState().openScene({ id: 'S1', title: 'One', text });
}

function projectSnapshot(sceneText: string) {
  return emptySnapshot({
    project: { path: '/tmp/p1.byron', title: 'P1', kind: 'original', source_path: null },
    scenes: [makeScene({ id: 'S1', position: { book: 1, chapter: 1, scene: 1 }, title: 'One', text: sceneText })],
  });
}

describe('editorStore save protection', () => {
  it('starts clean after openScene', () => {
    openScene();
    const s = useEditorStore.getState();
    expect(s.saveState).toBe('clean');
    expect(s.draft).toBe('Existing prose.');
  });

  it('editing marks the draft dirty', () => {
    openScene();
    useEditorStore.getState().edit('Changed.');
    expect(useEditorStore.getState().saveState).toBe('dirty');
  });

  it('a failed save keeps the text and surfaces an error', async () => {
    openScene('Keep me.');
    useEditorStore.getState().edit('New text that must survive.');
    const { fn } = fakeInvoke(() => {
      throw 'disk write failed';
    });
    setApi(apiWith(fn));
    const ok = await useEditorStore.getState().save();
    const s = useEditorStore.getState();
    expect(ok).toBe(false);
    expect(s.saveState).toBe('error');
    expect(s.saveError).toBe('disk write failed');
    expect(s.draft).toBe('New text that must survive.');
  });

  it('a failed save can be retried and then succeeds', async () => {
    openScene('Keep me.');
    useEditorStore.getState().edit('Retry text.');
    let failing = true;
    const { fn } = fakeInvoke(() => {
      if (failing) throw 'still down';
      return projectSnapshot('Retry text.');
    });
    setApi(apiWith(fn));
    expect(await useEditorStore.getState().save()).toBe(false);
    failing = false;
    expect(await useEditorStore.getState().save()).toBe(true);
    const s = useEditorStore.getState();
    expect(s.saveState).toBe('clean');
    expect(s.draft).toBe('Retry text.');
  });

  it('a successful save clears the dirty state', async () => {
    openScene('Draft.');
    useEditorStore.getState().edit('Saved text.');
    const { fn, calls } = fakeInvoke(() => projectSnapshot('Saved text.'));
    setApi(apiWith(fn));
    expect(await useEditorStore.getState().save()).toBe(true);
    expect(calls[0]).toEqual({ cmd: 'save_scene', args: { id: 'S1', text: 'Saved text.' } });
    expect(useEditorStore.getState().saveState).toBe('clean');
  });
});

describe('editorStore navigation protection', () => {
  it('blocks navigation while dirty and records the intent', () => {
    openScene();
    useEditorStore.getState().edit('unsaved');
    expect(useEditorStore.getState().tryNavigate('S2')).toBe(false);
    expect(useEditorStore.getState().pendingNavigation).toBe('S2');
    expect(useEditorStore.getState().draft).toBe('unsaved');
  });

  it('allows navigation when clean', () => {
    openScene();
    expect(useEditorStore.getState().tryNavigate('S2')).toBe(true);
    expect(useEditorStore.getState().pendingNavigation).toBeNull();
  });

  it('confirmNavigation switches to the target scene and loads its saved text as the base', () => {
    // The target's saved prose comes from the authoritative snapshot: the
    // editor must never sit on a manufactured empty scene.
    useProjectStore.getState().hydrate(
      emptySnapshot({
        project: { path: '/tmp/p1.byron', title: 'P1', kind: 'original', source_path: null },
        scenes: [
          makeScene({ id: 'S1', position: { book: 1, chapter: 1, scene: 1 }, title: 'One', text: 'old' }),
          makeScene({ id: 'S2', position: { book: 1, chapter: 1, scene: 2 }, title: 'Two', text: 'Two saved 東京' }),
        ],
      }),
    );
    openScene('old');
    useEditorStore.getState().edit('unsaved');
    useEditorStore.getState().tryNavigate('S2');
    expect(useEditorStore.getState().confirmNavigation()).toBe(true);
    const s = useEditorStore.getState();
    expect(s.pendingNavigation).toBeNull();
    expect(s.activeSceneId).toBe('S2');
    expect(s.savedText).toBe('Two saved 東京');
    expect(s.draft).toBe('Two saved 東京');
    expect(s.saveState).toBe('clean');
  });

  it('confirmNavigation without the target in the snapshot refuses and keeps the origin draft', () => {
    openScene('kept');
    useEditorStore.getState().edit('unsaved');
    useEditorStore.getState().tryNavigate('S2');
    // No project snapshot holds S2 (deleted or replaced meanwhile).
    expect(useEditorStore.getState().confirmNavigation()).toBe(false);
    const s = useEditorStore.getState();
    expect(s.pendingNavigation).toBeNull();
    expect(s.activeSceneId).toBe('S1');
    expect(s.draft).toBe('unsaved');
    expect(s.saveState).toBe('dirty');
  });

  it('cancelNavigation keeps the current scene and draft', () => {
    openScene('kept');
    useEditorStore.getState().edit('more');
    useEditorStore.getState().tryNavigate('S2');
    useEditorStore.getState().cancelNavigation();
    const s = useEditorStore.getState();
    expect(s.pendingNavigation).toBeNull();
    expect(s.activeSceneId).toBe('S1');
    expect(s.draft).toBe('more');
  });

  it('openScene refuses to clobber unsaved work', () => {
    openScene('kept');
    useEditorStore.getState().edit('changed');
    const accepted = useEditorStore.getState().openScene({ id: 'S2', title: 'Two', text: 'other' });
    expect(accepted).toBe(false);
    expect(useEditorStore.getState().draft).toBe('changed');
    expect(useEditorStore.getState().pendingNavigation).toBe('S2');
  });

  it('a failed save also blocks navigation', async () => {
    openScene('text');
    useEditorStore.getState().edit('changed');
    const { fn } = fakeInvoke(() => {
      throw 'down';
    });
    setApi(apiWith(fn));
    await useEditorStore.getState().save();
    expect(useEditorStore.getState().tryNavigate('S2')).toBe(false);
    expect(useEditorStore.getState().draft).toBe('changed');
  });
});

describe('editorStore save hydration', () => {
  it('installs the returned snapshot into the project store', async () => {
    useProjectStore.getState().hydrate(projectSnapshot('old text'));
    openScene('old text');
    useEditorStore.getState().edit('new text');
    const { fn, calls } = fakeInvoke(() => projectSnapshot('new text'));
    setApi(apiWith(fn));
    expect(await useEditorStore.getState().save()).toBe(true);
    expect(calls[0]).toEqual({ cmd: 'save_scene', args: { id: 'S1', text: 'new text' } });
    // The project store now holds the authoritative snapshot, so scene
    // links and panels read the persisted text instead of a stale copy.
    expect(useProjectStore.getState().snapshot?.scenes.find((s) => s.id === 'S1')?.text).toBe('new text');
    const s = useEditorStore.getState();
    expect(s.savedText).toBe('new text');
    expect(s.saveState).toBe('clean');
  });

  it('keeps a newer draft dirty when the save resolves after more typing', async () => {
    let resolveSave!: (snapshot: unknown) => void;
    const { fn } = fakeInvoke(
      () => new Promise((resolve) => {
        resolveSave = resolve;
      }),
    );
    setApi(apiWith(fn));
    openScene('A');
    useEditorStore.getState().edit('A plus');
    const saving = useEditorStore.getState().save();
    // The author keeps typing while the first save is on the wire.
    useEditorStore.getState().edit('B');
    resolveSave(projectSnapshot('A plus'));
    expect(await saving).toBe(true);
    const s = useEditorStore.getState();
    expect(s.savedText).toBe('A plus');
    expect(s.draft).toBe('B');
    expect(s.saveState).toBe('dirty');
    expect(s.tryNavigate('S2')).toBe(false);
  });

  it('does not let a stale save result cross into another open project', async () => {
    useProjectStore.getState().hydrate(projectSnapshot('old text'));
    openScene('old text');
    useEditorStore.getState().edit('new text');
    let resolveSave!: (snapshot: unknown) => void;
    const { fn } = fakeInvoke(
      () => new Promise((resolve) => {
        resolveSave = resolve;
      }),
    );
    setApi(apiWith(fn));
    const saving = useEditorStore.getState().save();
    // Meanwhile the author forked into a different project.
    useProjectStore.getState().hydrate(
      emptySnapshot({ project: { path: '/tmp/p2.byron', title: 'P2', kind: 'fix_it', source_path: '/tmp/p1.byron' } }),
    );
    resolveSave(projectSnapshot('new text'));
    expect(await saving).toBe(true);
    expect(useProjectStore.getState().project?.path).toBe('/tmp/p2.byron');
    expect(useProjectStore.getState().snapshot?.project.title).toBe('P2');
    // The editor never claims prose it cannot verify: the draft survives.
    expect(useEditorStore.getState().draft).toBe('new text');
  });
});

describe('editorStore serialized saves', () => {
  it('coalesces a second save during flight and persists the newest draft', async () => {
    const resolvers: Array<(snapshot: unknown) => void> = [];
    const { fn, calls } = fakeInvoke(
      () => new Promise((resolve) => {
        resolvers.push(resolve);
      }),
    );
    setApi(apiWith(fn));
    openScene('A');
    useEditorStore.getState().edit('A2');
    const first = useEditorStore.getState().save();
    useEditorStore.getState().edit('A3');
    const second = useEditorStore.getState().save();
    // No second in-flight call while the first is unresolved.
    expect(calls).toHaveLength(1);
    expect(calls[0]?.args).toEqual({ id: 'S1', text: 'A2' });
    resolvers[0]?.(projectSnapshot('A2'));
    expect(await first).toBe(true);
    await waitForCall(calls, 2);
    expect(calls[1]?.args).toEqual({ id: 'S1', text: 'A3' });
    resolvers[1]?.(projectSnapshot('A3'));
    expect(await second).toBe(true);
    const s = useEditorStore.getState();
    expect(s.savedText).toBe('A3');
    expect(s.draft).toBe('A3');
    expect(s.saveState).toBe('clean');
  });

  it('blocks the navigation guards while a save is in flight', async () => {
    let resolveSave!: (snapshot: unknown) => void;
    const { fn } = fakeInvoke(
      () => new Promise((resolve) => {
        resolveSave = resolve;
      }),
    );
    setApi(apiWith(fn));
    openScene('A');
    useEditorStore.getState().edit('A2');
    const saving = useEditorStore.getState().save();
    expect(useEditorStore.getState().tryNavigate('S2')).toBe(false);
    expect(editorIsDirty(useEditorStore.getState())).toBe(true);
    resolveSave(projectSnapshot('A2'));
    expect(await saving).toBe(true);
    expect(useEditorStore.getState().tryNavigate('S2')).toBe(true);
  });
});

async function waitForCall(calls: unknown[], count: number): Promise<void> {
  for (let i = 0; i < 50; i += 1) {
    if (calls.length >= count) return;
    await new Promise((resolve) => setTimeout(resolve, 0));
  }
  throw new Error(`expected ${count} calls, saw ${calls.length}`);
}
