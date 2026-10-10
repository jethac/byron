import { beforeEach, describe, expect, it } from 'vitest';
import { useEditorStore } from './editorStore';
import { setApi } from './apiHolder';
import { apiWith } from '../lib/ipc';
import { emptySnapshot, fakeInvoke } from '../test/fixtures';

beforeEach(() => {
  useEditorStore.getState().reset();
});

function openScene(text = 'Existing prose.') {
  useEditorStore.getState().openScene({ id: 'S1', title: 'One', text });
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
      return emptySnapshot();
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
    const { fn, calls } = fakeInvoke(() => emptySnapshot());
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

  it('confirmNavigation switches to the target scene', () => {
    openScene('old');
    useEditorStore.getState().edit('unsaved');
    useEditorStore.getState().tryNavigate('S2');
    useEditorStore.getState().confirmNavigation();
    const s = useEditorStore.getState();
    expect(s.pendingNavigation).toBeNull();
    expect(s.activeSceneId).toBe('S2');
    expect(s.draft).toBe('');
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
