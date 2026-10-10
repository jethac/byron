/**
 * CheckpointHistory project-identity corrections (#94 review 6102363987
 * I1, ruling 19:47:16): the panel observes the canonical active project
 * path, clears and reloads its history/result state on change, rejects
 * stale asynchronous responses from a previous project, and presents
 * no-checkpoint-yet (a fresh or restored project without a git repository)
 * as an ordinary empty state instead of an internal error alert.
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
import { resetProjectStore, emptySnapshot, makeScene } from '../test/fixtures';
import type { ProjectSnapshot } from '@contract/snapshot';

const PROJECT_PATH = '/tmp/p1.byron';
const FORKED_PATH = '/tmp/p1-fork.byron';

const firstProjectLog = [
  { id: 'aaaaaaaaaabbbbbbbbbbccccccccccdddddddddd', message: 'first project checkpoint', timestamp: 1700000000 },
];
const forkedProjectLog = [
  { id: 'eeeeeeeeeeffffffffffgggggggggghhhhhhhhhh', message: 'fork checkpoint 東京', timestamp: 1700000900 },
];

const forkedSnapshot: ProjectSnapshot = emptySnapshot({
  project: { path: FORKED_PATH, title: 'Fork', kind: 'fix_it', source_path: PROJECT_PATH },
  scenes: [
    makeScene({ id: 'F1', position: { book: 1, chapter: 1, scene: 1 }, title: 'One', text: 'forked prose' }),
  ],
});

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
  setRecoveryApi(
    recoveryWith(() => Promise.resolve(null)),
  );
});

afterEach(() => {
  resetRecoveryApi();
});

describe('CheckpointHistory project identity', () => {
  it('reloads history when the open project changes and rejects the previous project stale response', async () => {
    let logCalls = 0;
    let resolveFirstLog: (value: unknown) => void = () => {};
    setApi(
      apiWith((cmd: string) => {
        if (cmd === 'checkpoint_log') {
          logCalls += 1;
          if (logCalls === 1) {
            return new Promise((resolve) => {
              resolveFirstLog = resolve;
            });
          }
          return Promise.resolve(forkedProjectLog);
        }
        return Promise.resolve(emptySnapshot());
      }),
    );
    render(<CheckpointHistory />);
    await waitFor(() => expect(logCalls).toBe(1));
    // The project context changes (e.g. an in-place fork adopted elsewhere).
    act(() => {
      useProjectStore.getState().hydrate(forkedSnapshot);
    });
    // The previous project's entries are cleared immediately…
    await waitFor(() => expect(logCalls).toBe(2));
    // …and the previous project's late-arriving log is rejected.
    resolveFirstLog(firstProjectLog);
    await waitFor(() => expect(screen.getByText(/fork checkpoint/i)).toBeTruthy());
    expect(screen.queryByText(/first project checkpoint/)).toBeNull();
  });

  it('clears the recorded report, diff and error state when the project changes', async () => {
    let logCalls = 0;
    setApi(
      apiWith((cmd: string) => {
        if (cmd === 'checkpoint_log') {
          logCalls += 1;
          return Promise.resolve(logCalls === 1 ? firstProjectLog : []);
        }
        if (cmd === 'checkpoint_project') {
          return Promise.resolve({ id: 'aaaaaaaaaabbbbbbbbbbccccccccccdddddddddd', archive_path: '/a', manuscript_path: '/m' });
        }
        if (cmd === 'checkpoint_diff') return Promise.resolve('diff line');
        return Promise.resolve(emptySnapshot());
      }),
    );
    render(<CheckpointHistory />);
    await screen.findByText(/first project checkpoint/);
    fireEvent.change(screen.getByLabelText(/checkpoint message/i), { target: { value: 'cp' } });
    fireEvent.click(screen.getByRole('button', { name: 'Checkpoint' }));
    await screen.findByText(/checkpoint aaaaaaaaaa recorded/i);
    fireEvent.click(screen.getByRole('button', { name: /show pending changes/i }));
    await screen.findByText('diff line');
    act(() => {
      useProjectStore.getState().hydrate(forkedSnapshot);
    });
    // Initial load + post-checkpoint reload + reload for the new project.
    await waitFor(() => expect(logCalls).toBe(3));
    expect(screen.queryByText(/first project checkpoint/)).toBeNull();
    expect(screen.queryByText(/checkpoint aaaaaaaaaa recorded/i)).toBeNull();
    expect(screen.queryByText('diff line')).toBeNull();
  });

  it('presents no-checkpoint-yet (no git repository) as an ordinary empty state', async () => {
    setApi(
      apiWith((cmd: string) => {
        if (cmd === 'checkpoint_log') {
          return Promise.reject(
            new Error(`no repository at ${PROJECT_PATH}; run init or checkpoint first`),
          );
        }
        return Promise.resolve(emptySnapshot());
      }),
    );
    render(<CheckpointHistory />);
    const empty = await screen.findByTestId('history-empty');
    expect(empty).toHaveTextContent(/no checkpoints yet/i);
    expect(screen.queryByRole('alert')).toBeNull();
  });

  it('still surfaces a real history backend failure as an error alert', async () => {
    setApi(
      apiWith((cmd: string) => {
        if (cmd === 'checkpoint_log') return Promise.reject(new Error('git backend exploded'));
        return Promise.resolve(emptySnapshot());
      }),
    );
    render(<CheckpointHistory />);
    const alert = await screen.findByRole('alert');
    expect(alert).toHaveTextContent(/git backend exploded/);
    expect(screen.queryByTestId('history-empty')).toBeNull();
  });

  it('reloads the restored copy own history after a successful restore', async () => {
    const RESTORED_PATH = '/tmp/restored.byron';
    const restoredSnapshot: ProjectSnapshot = emptySnapshot({
      project: { path: RESTORED_PATH, title: 'Restored', kind: 'original', source_path: null },
      scenes: [
        makeScene({ id: 'R1', position: { book: 1, chapter: 1, scene: 1 }, title: 'Old', text: 'earlier prose' }),
      ],
    });
    const logByPath: Record<string, unknown> = {
      [PROJECT_PATH]: firstProjectLog,
      [RESTORED_PATH]: [],
    };
    let logCalls = 0;
    setApi(
      apiWith((cmd: string) => {
        if (cmd === 'checkpoint_log') {
          logCalls += 1;
          return Promise.resolve(logByPath[useProjectStore.getState().project?.path ?? ''] ?? []);
        }
        return Promise.resolve(emptySnapshot());
      }),
    );
    setRecoveryApi(
      recoveryWith((cmd: string) => {
        if (cmd === 'restore_checkpoint') return Promise.resolve(restoredSnapshot);
        return Promise.resolve(null);
      }),
    );
    render(<CheckpointHistory />);
    const row = (await screen.findByText(/first project checkpoint/)).closest('li') as HTMLElement;
    fireEvent.click(within(row).getByRole('button', { name: /restore/i }));
    const dialog = screen.getByTestId('restore-dialog');
    fireEvent.change(within(dialog).getByLabelText(/destination folder/i), {
      target: { value: RESTORED_PATH },
    });
    fireEvent.click(within(dialog).getByRole('button', { name: 'Restore here' }));
    await waitFor(() => expect(useProjectStore.getState().project?.path).toBe(RESTORED_PATH));
    await waitFor(() => expect(logCalls).toBe(2));
    expect(useProjectStore.getState().project?.path).toBe(RESTORED_PATH);
  });
});
