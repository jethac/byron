import { beforeEach, expect, it } from 'vitest';
import { useEditorStore } from '../stores/editorStore';
import { useProjectStore } from '../stores/projectStore';
import { setApi } from '../stores/apiHolder';
import { apiWith } from '../lib/ipc';
import { emptySnapshot, makeScene, resetProjectStore } from './fixtures';

beforeEach(() => {
  useEditorStore.getState().reset();
  // Deterministic test-seam reset (review 6103396073): the previous
  // un-awaited async close() could wipe the hydrate below from a dangling
  // continuation; saves also require an open project now. Store close/
  // backend lifecycle stays covered by projectStore's own tests.
  resetProjectStore();
  const snapshot = emptySnapshot({ scenes: [makeScene({ id: 'S1', title: 'One', position: { book: 1, chapter: 1, scene: 1 }, text: 'Old prose' })] });
  snapshot.project.kind = 'original';
  useProjectStore.getState().hydrate(snapshot);
  useEditorStore.getState().openScene({ id: 'S1', title: 'One', text: 'Old prose' });
});

function savedSnapshot(text: string) {
  const snapshot = emptySnapshot({ scenes: [makeScene({ id: 'S1', title: 'One', position: { book: 1, chapter: 1, scene: 1 }, text })] });
  snapshot.project.kind = 'original';
  return snapshot;
}

it('a successful save refreshes the scene used for later navigation', async () => {
  setApi(apiWith(async () => savedSnapshot('Saved prose')));
  useEditorStore.getState().edit('Saved prose');
  await useEditorStore.getState().save();
  expect(useProjectStore.getState().snapshot?.scenes[0]?.text).toBe('Saved prose');
});

it('typing while a save is pending remains dirty after the older save completes', async () => {
  let resolve!: (value: unknown) => void;
  setApi(apiWith(() => new Promise((done) => { resolve = done; })));
  useEditorStore.getState().edit('First draft');
  const saving = useEditorStore.getState().save();
  useEditorStore.getState().edit('Newer draft');
  resolve(savedSnapshot('First draft'));
  await saving;
  expect(useEditorStore.getState().draft).toBe('Newer draft');
  expect(useEditorStore.getState().savedText).toBe('First draft');
  expect(useEditorStore.getState().saveState).toBe('dirty');
  expect(useEditorStore.getState().tryNavigate('S2')).toBe(false);
});

it('pending saves block scene navigation until the request settles', async () => {
  let resolve!: (value: unknown) => void;
  setApi(apiWith(() => new Promise((done) => { resolve = done; })));
  useEditorStore.getState().edit('Pending prose');
  const saving = useEditorStore.getState().save();
  const navigation = useEditorStore.getState().tryNavigate('S2');
  const replacement = useEditorStore.getState().openScene({ id: 'S2', title: 'Two', text: 'Other prose' });
  resolve(savedSnapshot('Pending prose'));
  await saving;
  expect(navigation).toBe(false);
  expect(replacement).toBe(false);
  expect(useEditorStore.getState().draft).toBe('Pending prose');
});
