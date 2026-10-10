/**
 * CheckpointHistory restore controls (#94): explicit restore of a selected
 * checkpoint into a NEW destination folder, naming checkpoint and
 * destination, with the confirmed-save guard and the backend now holding
 * the restored copy (hydrated exactly like a fork).
 */
import { act, fireEvent, render, screen, waitFor, within } from '@testing-library/react';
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


/** Switches the workspace to a different open project, like the App does on
 * open/fork/restore-elsewhere: hydrate the snapshot and reset the editor. */
function openDifferentProject(path: string, title: string, scene?: { id: string; text: string }) {
  useProjectStore.getState().hydrate(
    emptySnapshot({
      project: { path, title, kind: 'original', source_path: null },
      scenes: scene
        ? [makeScene({ id: scene.id, position: { book: 1, chapter: 1, scene: 1 }, title, text: scene.text })]
        : [],
    }),
  );
  useEditorStore.getState().reset();
  if (scene) {
    useEditorStore.getState().openScene({ id: scene.id, title, text: scene.text });
  }
}

describe('coordinator delayed restore response', () => {
  it('cannot replace a newly opened project or reset its draft after the backend finished restoring', async () => {
    install();
    let complete!: (value: ProjectSnapshot) => void;
    let invoked = false;
    const response = new Promise<ProjectSnapshot>((resolve) => { complete = resolve; });
    setRecoveryApi(recoveryWith((cmd) => {
      if (cmd === 'restore_checkpoint') { invoked = true; return response; }
      return Promise.resolve(null);
    }));
    render(<CheckpointHistory />);
    const row = (await screen.findByText(/first checkpoint/)).closest('li') as HTMLElement;
    fireEvent.click(within(row).getByRole('button', { name: /restore/i }));
    const dialog = screen.getByTestId('restore-dialog');
    fireEvent.change(within(dialog).getByLabelText(/destination folder/i), { target: { value: RESTORED_PATH } });
    fireEvent.click(within(dialog).getByRole('button', { name: 'Restore here' }));
    await waitFor(() => expect(invoked).toBe(true));
    act(() => {
      openDifferentProject('/tmp/newer.byron', 'Newer', { id: 'S1', text: 'new project saved text' });
      useEditorStore.getState().edit('new project unsaved author draft');
    });
    await act(async () => { complete(restoredSnapshot); await response; });
    expect(useProjectStore.getState().project?.path).toBe('/tmp/newer.byron');
    expect(useEditorStore.getState().draft).toBe('new project unsaved author draft');
    expect(screen.queryByTestId('restore-notice')).toBeNull();
  });

  it('drops a delayed restore response after the author returned to the original project (switch-back)', async () => {
    install();
    let complete!: (value: ProjectSnapshot) => void;
    let invoked = false;
    const response = new Promise<ProjectSnapshot>((resolve) => { complete = resolve; });
    setRecoveryApi(recoveryWith((cmd) => {
      if (cmd === 'restore_checkpoint') { invoked = true; return response; }
      return Promise.resolve(null);
    }));
    render(<CheckpointHistory />);
    const row = (await screen.findByText(/first checkpoint/)).closest('li') as HTMLElement;
    fireEvent.click(within(row).getByRole('button', { name: /restore/i }));
    const dialog = screen.getByTestId('restore-dialog');
    fireEvent.change(within(dialog).getByLabelText(/destination folder/i), { target: { value: RESTORED_PATH } });
    fireEvent.click(within(dialog).getByRole('button', { name: 'Restore here' }));
    await waitFor(() => expect(invoked).toBe(true));
    // Away to a newer project, then back to the original one, where the
    // author has since written a fresh unsaved draft. The response is
    // address-equal to the origin again — it must still be dropped.
    act(() => {
      openDifferentProject('/tmp/newer.byron', 'Newer', { id: 'B1', text: 'newer saved' });
    });
    act(() => {
      useProjectStore.getState().hydrate(
        emptySnapshot({
          project: { path: PROJECT_PATH, title: 'P1', kind: 'original', source_path: null },
          scenes: [makeScene({ id: 'S1', position: { book: 1, chapter: 1, scene: 1 }, title: 'One', text: 'current prose' })],
        }),
      );
      useEditorStore.getState().reset();
      useEditorStore.getState().openScene({ id: 'S1', title: 'One', text: 'current prose' });
      useEditorStore.getState().edit('fresh draft on the original project');
    });
    await act(async () => { complete(restoredSnapshot); await response; });
    expect(useProjectStore.getState().project?.path).toBe(PROJECT_PATH);
    expect(useEditorStore.getState().draft).toBe('fresh draft on the original project');
    expect(useEditorStore.getState().activeSceneId).toBe('S1');
    expect(screen.queryByTestId('restore-notice')).toBeNull();
  });

  it('drops a delayed restore response after batched away-and-back project transitions', async () => {
    install();
    let complete!: (value: ProjectSnapshot) => void;
    let invoked = false;
    const response = new Promise<ProjectSnapshot>((resolve) => { complete = resolve; });
    setRecoveryApi(recoveryWith((cmd) => {
      if (cmd === 'restore_checkpoint') { invoked = true; return response; }
      return Promise.resolve(null);
    }));
    render(<CheckpointHistory />);
    const row = (await screen.findByText(/first checkpoint/)).closest('li') as HTMLElement;
    fireEvent.click(within(row).getByRole('button', { name: /restore/i }));
    const dialog = screen.getByTestId('restore-dialog');
    fireEvent.change(within(dialog).getByLabelText(/destination folder/i), { target: { value: RESTORED_PATH } });
    fireEvent.click(within(dialog).getByRole('button', { name: 'Restore here' }));
    await waitFor(() => expect(invoked).toBe(true));
    // Away to a newer project, then back to the original one, where the
    // author has since written a fresh unsaved draft. The response is
    // address-equal to the origin again — it must still be dropped.
    act(() => {
      openDifferentProject('/tmp/newer.byron', 'Newer', { id: 'B1', text: 'newer saved' });
      useProjectStore.getState().hydrate(
        emptySnapshot({
          project: { path: PROJECT_PATH, title: 'P1', kind: 'original', source_path: null },
          scenes: [makeScene({ id: 'S1', position: { book: 1, chapter: 1, scene: 1 }, title: 'One', text: 'current prose' })],
        }),
      );
      useEditorStore.getState().reset();
      useEditorStore.getState().openScene({ id: 'S1', title: 'One', text: 'current prose' });
      useEditorStore.getState().edit('fresh draft on the original project');
    });
    await act(async () => { complete(restoredSnapshot); await response; });
    expect(useProjectStore.getState().project?.path).toBe(PROJECT_PATH);
    expect(useEditorStore.getState().draft).toBe('fresh draft on the original project');
    expect(useEditorStore.getState().activeSceneId).toBe('S1');
    expect(screen.queryByTestId('restore-notice')).toBeNull();
  });

  it('a project switch while the pre-restore save is in flight never initiates the restore IPC', async () => {
    const calls = install();
    render(<CheckpointHistory />);
    // The desk is dirty with a save that only completes after the switch.
    useEditorStore.getState().openScene({ id: 'S1', title: 'One', text: 'current prose' });
    useEditorStore.getState().edit('draft being saved');
    let resolveSave!: (value: unknown) => void;
    const { fn, calls: saveCalls } = fakeInvoke((cmd: string) => {
      if (cmd === 'checkpoint_log') return checkpointLog;
      if (cmd === 'save_scene') {
        return new Promise((resolve) => {
          resolveSave = resolve;
        });
      }
      return emptySnapshot();
    });
    setApi(apiWith(fn));
    const row = (await screen.findByText(/first checkpoint/)).closest('li') as HTMLElement;
    fireEvent.click(within(row).getByRole('button', { name: /restore/i }));
    const dialog = screen.getByTestId('restore-dialog');
    fireEvent.change(within(dialog).getByLabelText(/destination folder/i), { target: { value: RESTORED_PATH } });
    fireEvent.click(within(dialog).getByRole('button', { name: 'Restore here' }));
    await waitFor(() => expect(saveCalls.some((c) => c.cmd === 'save_scene')).toBe(true));
    act(() => {
      openDifferentProject('/tmp/newer.byron', 'Newer', { id: 'B1', text: 'newer saved' });
      useEditorStore.getState().edit('newer unsaved draft');
    });
    await act(async () => {
      resolveSave(
        emptySnapshot({
          project: { path: PROJECT_PATH, title: 'P1', kind: 'original', source_path: null },
          scenes: [makeScene({ id: 'S1', position: { book: 1, chapter: 1, scene: 1 }, title: 'One', text: 'draft being saved' })],
        }),
      );
    });
    expect(calls.some((c) => c.cmd === 'restore_checkpoint')).toBe(false);
    expect(useProjectStore.getState().project?.path).toBe('/tmp/newer.byron');
    expect(useEditorStore.getState().draft).toBe('newer unsaved draft');
    expect(screen.queryByTestId('restore-notice')).toBeNull();
  });

  it('a delayed restore rejection after a project switch surfaces nothing on the new project', async () => {
    install();
    let fail!: (error: Error) => void;
    let invoked = false;
    const response = new Promise<ProjectSnapshot>((_, reject) => { fail = reject; });
    setRecoveryApi(recoveryWith((cmd) => {
      if (cmd === 'restore_checkpoint') { invoked = true; return response; }
      return Promise.resolve(null);
    }));
    render(<CheckpointHistory />);
    const row = (await screen.findByText(/first checkpoint/)).closest('li') as HTMLElement;
    fireEvent.click(within(row).getByRole('button', { name: /restore/i }));
    const dialog = screen.getByTestId('restore-dialog');
    fireEvent.change(within(dialog).getByLabelText(/destination folder/i), { target: { value: RESTORED_PATH } });
    fireEvent.click(within(dialog).getByRole('button', { name: 'Restore here' }));
    await waitFor(() => expect(invoked).toBe(true));
    act(() => {
      openDifferentProject('/tmp/newer.byron', 'Newer', { id: 'B1', text: 'newer saved' });
    });
    await act(async () => {
      fail(new Error('restore backend failed'));
      try {
        await response;
      } catch {
        /* the rejection under test */
      }
    });
    expect(useProjectStore.getState().project?.path).toBe('/tmp/newer.byron');
    expect(useEditorStore.getState().draft).toBe('newer saved');
    expect(screen.queryByTestId('restore-error')).toBeNull();
    expect(screen.queryByRole('alert')).toBeNull();
  });
});

describe('checkpoint/diff project-origin boundary and no-repository diff (#94 I-R/M-C)', () => {
  it('a stale checkpoint failure after a project switch shows no error on the new project', async () => {
    let rejectCheckpoint!: (error: Error) => void;
    setApi(
      apiWith((cmd: string) => {
        if (cmd === 'checkpoint_log') return Promise.resolve([]);
        if (cmd === 'checkpoint_project') {
          return new Promise((_, reject) => {
            rejectCheckpoint = reject;
          });
        }
        return Promise.resolve(emptySnapshot());
      }),
    );
    render(<CheckpointHistory />);
    fireEvent.change(screen.getByLabelText(/checkpoint message/i), { target: { value: 'cp' } });
    fireEvent.click(screen.getByRole('button', { name: 'Checkpoint' }));
    await waitFor(() => expect(rejectCheckpoint).toBeTruthy());
    act(() => {
      openDifferentProject('/tmp/newer.byron', 'Newer', { id: 'B1', text: 'newer saved' });
    });
    await act(async () => { rejectCheckpoint(new Error('checkpoint backend failed')); });
    expect(screen.queryByRole('alert')).toBeNull();
    // Busy ownership: the new project's panel is usable again.
    expect(screen.getByRole('button', { name: 'Checkpoint' })).not.toBeDisabled();
  });

  it('a stale checkpoint success after a project switch records nothing on the new project', async () => {
    let completeCheckpoint!: (value: unknown) => void;
    setApi(
      apiWith((cmd: string) => {
        if (cmd === 'checkpoint_log') return Promise.resolve([]);
        if (cmd === 'checkpoint_project') {
          return new Promise((resolve) => {
            completeCheckpoint = resolve;
          });
        }
        return Promise.resolve(emptySnapshot());
      }),
    );
    render(<CheckpointHistory />);
    fireEvent.change(screen.getByLabelText(/checkpoint message/i), { target: { value: 'cp' } });
    fireEvent.click(screen.getByRole('button', { name: 'Checkpoint' }));
    await waitFor(() => expect(completeCheckpoint).toBeTruthy());
    act(() => {
      openDifferentProject('/tmp/newer.byron', 'Newer', { id: 'B1', text: 'newer saved' });
    });
    await act(async () => {
      completeCheckpoint({ id: 'aaaaaaaaaabbbbbbbbbbccccccccccdddddddddd', archive_path: '/a', manuscript_path: '/m' });
    });
    expect(screen.queryByText(/checkpoint aaaaaaaaaa recorded/i)).toBeNull();
    expect(useProjectStore.getState().project?.path).toBe('/tmp/newer.byron');
  });

  it('a stale pending-changes failure after a project switch shows no error on the new project', async () => {
    let rejectDiff!: (error: Error) => void;
    setApi(
      apiWith((cmd: string) => {
        if (cmd === 'checkpoint_log') return Promise.resolve([]);
        if (cmd === 'checkpoint_diff') {
          return new Promise((_, reject) => {
            rejectDiff = reject;
          });
        }
        return Promise.resolve(emptySnapshot());
      }),
    );
    render(<CheckpointHistory />);
    fireEvent.click(screen.getByRole('button', { name: /show pending changes/i }));
    await waitFor(() => expect(rejectDiff).toBeTruthy());
    act(() => {
      openDifferentProject('/tmp/newer.byron', 'Newer', { id: 'B1', text: 'newer saved' });
    });
    await act(async () => { rejectDiff(new Error('diff backend failed')); });
    expect(screen.queryByRole('alert')).toBeNull();
  });

  it('pending changes on a project without a first checkpoint is an ordinary empty state (M-C)', async () => {
    setApi(
      apiWith((cmd: string) => {
        if (cmd === 'checkpoint_log') return Promise.resolve([]);
        if (cmd === 'checkpoint_diff') {
          return Promise.reject(new Error(`no repository at ${PROJECT_PATH}; run init or checkpoint first`));
        }
        return Promise.resolve(emptySnapshot());
      }),
    );
    render(<CheckpointHistory />);
    fireEvent.click(screen.getByRole('button', { name: /show pending changes/i }));
    const empty = await screen.findByTestId('history-empty');
    expect(empty).toHaveTextContent(/no checkpoints yet/i);
    expect(screen.queryByRole('alert')).toBeNull();
  });
});
