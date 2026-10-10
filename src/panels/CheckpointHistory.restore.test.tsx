/**
 * CheckpointHistory restore controls (#94): explicit restore of a selected
 * checkpoint into a NEW destination folder, naming checkpoint and
 * destination, with the confirmed-save guard and the backend now holding
 * the restored copy (hydrated exactly like a fork).
 */
import { fireEvent, render, screen, waitFor, within } from '@testing-library/react';
import { afterEach, beforeEach, describe, expect, it } from 'vitest';
import { CheckpointHistory } from './CheckpointHistory';
import { useProjectStore } from '../stores/projectStore';
import { useEditorStore } from '../stores/editorStore';
import { setApi } from '../stores/apiHolder';
import { apiWith } from '../lib/ipc';
import { setRecoveryApi, resetRecoveryApi } from '../stores/recoveryApiHolder';
import { recoveryWith } from '../lib/recoverySingleton';
import { resetProjectStore, emptySnapshot, fakeInvoke, makeScene } from '../test/fixtures';
import type { ProjectSnapshot } from '@contract/snapshot';

const PROJECT_PATH = '/tmp/p1.byron';
const RESTORED_PATH = '/tmp/restored.byron';

const restoredSnapshot: ProjectSnapshot = emptySnapshot({
  project: { path: RESTORED_PATH, title: 'Restored', kind: 'original', source_path: null },
  scenes: [
    makeScene({ id: 'R1', position: { book: 1, chapter: 1, scene: 1 }, title: 'Old', text: 'earlier prose 東京' }),
  ],
});

const checkpointLog = [
  { id: 'aaaaaaaaaabbbbbbbbbbccccccccccdddddddddd', message: 'first checkpoint', timestamp: 1700000000 },
  { id: 'eeeeeeeeeeffffffffffgggggggggghhhhhhhhhh', message: 'second checkpoint', timestamp: 1700000900 },
];

beforeEach(() => {
  useEditorStore.getState().reset();
  resetProjectStore();
  useProjectStore.getState().hydrate(
    emptySnapshot({
      project: { path: PROJECT_PATH, title: 'P1', kind: 'original', source_path: null },
      scenes: [
        makeScene({ id: 'S1', position: { book: 1, chapter: 1, scene: 1 }, title: 'One', text: 'current prose' }),
      ],
    }),
  );
});

afterEach(() => {
  resetRecoveryApi();
});

function install(overrides: { restoreError?: string } = {}) {
  const { fn, calls } = fakeInvoke((cmd: string): unknown => {
    if (cmd === 'checkpoint_log') return checkpointLog;
    if (cmd === 'save_scene') throw new Error('unexpected save');
    return emptySnapshot();
  });
  setApi(apiWith(fn));
  setRecoveryApi(
    recoveryWith((cmd: string, args?: Record<string, unknown>) => {
      calls.push({ cmd, args: args ?? {} });
      if (cmd === 'restore_checkpoint' && overrides.restoreError) {
        return Promise.reject(new Error(overrides.restoreError));
      }
      if (cmd === 'restore_checkpoint') return Promise.resolve(restoredSnapshot);
      if (cmd === 'journal_read') return Promise.resolve(null);
      return Promise.resolve(null);
    }),
  );
  return calls;
}

describe('CheckpointHistory restore', () => {
  it('restores a selected checkpoint into an empty destination and adopts the copy', async () => {
    const calls = install();
    render(<CheckpointHistory />);
    const row = (await screen.findByText(/first checkpoint/)).closest('li') as HTMLElement;
    fireEvent.click(within(row).getByRole('button', { name: /restore/i }));

    // The dialog names the chosen checkpoint before anything happens.
    const dialog = screen.getByTestId('restore-dialog');
    expect(dialog).toHaveTextContent('first checkpoint');
    expect(within(dialog).getAllByText(/aaaaaaaaaa/).length).toBeGreaterThan(0);

    fireEvent.change(within(dialog).getByLabelText(/destination folder/i), {
      target: { value: '/tmp/restored.byron' },
    });
    fireEvent.click(within(dialog).getByRole('button', { name: 'Restore here' }));

    await waitFor(() =>
      expect(calls.some((c) => c.cmd === 'restore_checkpoint')).toBe(true),
    );
    const restore = calls.find((c) => c.cmd === 'restore_checkpoint');
    expect(restore).toBeDefined();
    expect(restore?.args).toEqual({
      project_path: PROJECT_PATH,
      commit_id: checkpointLog[0]?.id,
      destination: '/tmp/restored.byron',
    });
    // The backend now holds the restored copy: the workspace adopts it.
    await waitFor(() => expect(useProjectStore.getState().project?.path).toBe(RESTORED_PATH));
    expect(useEditorStore.getState().activeSceneId).toBeNull();
    const notice = await screen.findByTestId('restore-notice');
    expect(notice).toHaveTextContent(/restored .*first checkpoint/i);
    expect(notice).toHaveTextContent(RESTORED_PATH);
  });

  it('refuses to run without a destination and keeps the dialog open', async () => {
    install();
    render(<CheckpointHistory />);
    const row = (await screen.findByText(/first checkpoint/)).closest('li') as HTMLElement;
    fireEvent.click(within(row).getByRole('button', { name: /restore/i }));
    const dialog = screen.getByTestId('restore-dialog');
    fireEvent.click(within(dialog).getByRole('button', { name: 'Restore here' }));
    await screen.findByTestId('restore-error');
    expect(useProjectStore.getState().project?.path).toBe(PROJECT_PATH);
  });

  it('a failed restore keeps the current project and shows the error', async () => {
    install({ restoreError: 'Checkpoint has no archive/ Author interchange' });
    render(<CheckpointHistory />);
    const row = (await screen.findByText(/first checkpoint/)).closest('li') as HTMLElement;
    fireEvent.click(within(row).getByRole('button', { name: /restore/i }));
    const dialog = screen.getByTestId('restore-dialog');
    fireEvent.change(within(dialog).getByLabelText(/destination folder/i), {
      target: { value: '/tmp/restored.byron' },
    });
    fireEvent.click(within(dialog).getByRole('button', { name: 'Restore here' }));
    const error = await screen.findByTestId('restore-error');
    expect(error).toHaveTextContent(/no archive/i);
    expect(useProjectStore.getState().project?.path).toBe(PROJECT_PATH);
    expect(useEditorStore.getState().activeSceneId).toBeNull();
  });

  it('an unsaved desk draft blocks the restore with the confirmed-save guard', async () => {
    const calls = install();
    render(<CheckpointHistory />);
    // Mark the desk dirty with a save that will fail: the guard must refuse.
    useEditorStore.getState().openScene({ id: 'S1', title: 'One', text: 'current prose' });
    useEditorStore.getState().edit('unsaved');
    const { fn } = fakeInvoke((cmd) => {
      if (cmd === 'checkpoint_log') return checkpointLog;
      if (cmd === 'save_scene') throw new Error('disk write failed');
      return emptySnapshot();
    });
    setApi(apiWith(fn));
    const row = (await screen.findByText(/first checkpoint/)).closest('li') as HTMLElement;
    fireEvent.click(within(row).getByRole('button', { name: /restore/i }));
    const dialog = screen.getByTestId('restore-dialog');
    fireEvent.change(within(dialog).getByLabelText(/destination folder/i), {
      target: { value: '/tmp/restored.byron' },
    });
    fireEvent.click(within(dialog).getByRole('button', { name: 'Restore here' }));
    const error = await screen.findByTestId('restore-error');
    expect(error).toHaveTextContent(/disk write failed|save/i);
    expect(calls.some((c) => c.cmd === 'restore_checkpoint')).toBe(false);
    expect(useProjectStore.getState().project?.path).toBe(PROJECT_PATH);
  });
});
