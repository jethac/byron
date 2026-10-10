/**
 * DeskPanel recovery UI (#94): the recovered-draft banner with explicit
 * Restore/Discard, the changed-base conflict review, the project-scoped
 * recovered-drafts list, and the journal-unavailable warning.
 */
import { fireEvent, render, screen, waitFor, within } from '@testing-library/react';
import { afterEach, beforeEach, describe, expect, it } from 'vitest';
import { DeskPanel } from './DeskPanel';
import { useProjectStore } from '../stores/projectStore';
import { useEditorStore } from '../stores/editorStore';
import { setApi } from '../stores/apiHolder';
import { apiWith } from '../lib/ipc';
import { setRecoveryApi, resetRecoveryApi } from '../stores/recoveryApiHolder';
import { recoveryWith } from '../lib/recoverySingleton';
import { resetProjectStore, emptySnapshot, makeScene } from '../test/fixtures';
import type { RecoveryCall } from '../test/recoveryFixtures';

const PROJECT_PATH = '/tmp/p1.byron';

function hydrate() {
  useProjectStore.getState().hydrate(
    emptySnapshot({
      project: { path: PROJECT_PATH, title: 'P1', kind: 'original', source_path: null },
      scenes: [
        makeScene({ id: 'S1', position: { book: 1, chapter: 1, scene: 1 }, title: 'One', text: 'Existing prose.' }),
        makeScene({ id: 'S2', position: { book: 1, chapter: 1, scene: 2 }, title: 'Two', text: 'Second scene.' }),
      ],
    }),
  );
}

function recoveryRecord(overrides: Partial<Parameters<typeof makeRecord>[0]> = {}) {
  return makeRecord(overrides);
}

function makeRecord(overrides: { sceneId?: string; draft?: string; baseText?: string } = {}) {
  return {
    version: 1,
    project_path: PROJECT_PATH,
    scene_id: overrides.sceneId ?? 'S1',
    draft: overrides.draft ?? 'recovered 東京 draft',
    base_text: overrides.baseText ?? 'Existing prose.',
    updated_at: 1700000000,
    generation: 1,
  };
}

/** Recovery API double with configurable journal_read/journal_list answers. */
function installRecoveryApi(answers: {
  read?: Record<string, unknown | null>;
  list?: unknown[];
  failRecord?: string;
}) {
  const calls: RecoveryCall[] = [];
  setRecoveryApi(
    recoveryWith((cmd: string, args?: Record<string, unknown>) => {
      calls.push({ cmd, args: args ?? {} });
      if (cmd === 'journal_record' && answers.failRecord) {
        return Promise.reject(new Error(answers.failRecord));
      }
      if (cmd === 'journal_read') {
        const key = `${(args as { project_path: string }).project_path}|${(args as { scene_id: string }).scene_id}`;
        return Promise.resolve(answers.read?.[key] ?? null);
      }
      if (cmd === 'journal_list') return Promise.resolve(answers.list ?? []);
      if (cmd === 'journal_discard' || cmd === 'journal_confirm') return Promise.resolve(true);
      return Promise.resolve(null);
    }),
  );
  return calls;
}

beforeEach(() => {
  useEditorStore.getState().reset();
  resetProjectStore();
  hydrate();
  setApi(apiWith(() => Promise.resolve(emptySnapshot())));
});

afterEach(() => {
  resetRecoveryApi();
});

describe('DeskPanel recovery', () => {
  it('offers explicit restore and discard for a recovered draft on the active scene', async () => {
    const calls = installRecoveryApi({ read: { [`${PROJECT_PATH}|S1`]: recoveryRecord() } });
    render(<DeskPanel />);
    fireEvent.click(screen.getByRole('button', { name: /One/i }));
    const banner = await screen.findByTestId('recovery-banner');
    expect(banner).toHaveTextContent('Unsaved draft recovered');
    expect(screen.getByTestId('recovery-time')).toHaveTextContent(new Date(1700000000 * 1000).toISOString().slice(0, 10));

    fireEvent.click(screen.getByRole('button', { name: 'Restore draft' }));
    await waitFor(() => expect(useEditorStore.getState().draft).toBe('recovered 東京 draft'));
    expect(useEditorStore.getState().saveState).toBe('dirty');
    expect(useEditorStore.getState().recovery).toBeNull();
    expect(calls.some((c) => c.cmd === 'journal_discard')).toBe(false);
  });

  it('requires conflict review when the saved scene changed since the draft', async () => {
    installRecoveryApi({
      read: { [`${PROJECT_PATH}|S1`]: recoveryRecord({ baseText: 'an older saved base' }) },
    });
    render(<DeskPanel />);
    fireEvent.click(screen.getByRole('button', { name: /One/i }));
    const banner = await screen.findByTestId('recovery-conflict');
    expect(banner).toHaveTextContent(/saved scene changed/i);
    // Restore stays available: the explicit choice belongs to the author.
    expect(screen.getByRole('button', { name: 'Restore draft' })).toBeEnabled();
  });

  it('discarding from the banner removes exactly that entry', async () => {
    const calls = installRecoveryApi({ read: { [`${PROJECT_PATH}|S1`]: recoveryRecord() } });
    render(<DeskPanel />);
    fireEvent.click(screen.getByRole('button', { name: /One/i }));
    await screen.findByTestId('recovery-banner');
    fireEvent.click(screen.getByRole('button', { name: 'Discard draft' }));
    await waitFor(() => expect(useEditorStore.getState().recovery).toBeNull());
    expect(calls.filter((c) => c.cmd === 'journal_discard')).toEqual([
      { cmd: 'journal_discard', args: { project_path: PROJECT_PATH, scene_id: 'S1', expected_generation: 1 } },
    ]);
    await waitFor(() => expect(screen.queryByTestId('recovery-banner')).toBeNull());
  });

  it('lists recovered drafts for other scenes and discards only the selected one', async () => {
    // The decision-time generation (5) comes from the entry on disk, not
    // from the stale list summary.
    const s2 = recoveryRecord({ sceneId: 'S2', draft: 'pending scene two', baseText: 'Second scene.' });
    s2.generation = 5;
    const calls = installRecoveryApi({
      list: [{ scene_id: 'S2', updated_at: 1700000100, draft_bytes: 9 }],
      read: { [`${PROJECT_PATH}|S2`]: s2 },
    });
    render(<DeskPanel />);
    fireEvent.click(screen.getByRole('button', { name: /One/i }));
    const list = await screen.findByTestId('recovered-drafts');
    expect(list).toHaveTextContent('Two');
    fireEvent.click(within(list).getByRole('button', { name: /discard/i }));
    await waitFor(() =>
      expect(calls.filter((c) => c.cmd === 'journal_discard')).toEqual([
        { cmd: 'journal_discard', args: { project_path: PROJECT_PATH, scene_id: 'S2', expected_generation: 5 } },
      ]),
    );
  });

  it('restores another scene’s recovered draft when the editor is clean', async () => {
    installRecoveryApi({
      list: [{ scene_id: 'S2', updated_at: 1700000100, draft_bytes: 9 }],
      read: { [`${PROJECT_PATH}|S2`]: recoveryRecord({ sceneId: 'S2', draft: 'scene two recovery', baseText: 'Second scene.' }) },
    });
    render(<DeskPanel />);
    fireEvent.click(screen.getByRole('button', { name: /One/i }));
    const list = await screen.findByTestId('recovered-drafts');
    fireEvent.click(within(list).getByRole('button', { name: /restore/i }));
    await waitFor(() => expect(useEditorStore.getState().activeSceneId).toBe('S2'));
    await waitFor(() => expect(useEditorStore.getState().draft).toBe('scene two recovery'));
    expect(useEditorStore.getState().saveState).toBe('dirty');
  });

  it('refuses cross-scene restore while another scene has unsaved work', async () => {
    installRecoveryApi({
      list: [{ scene_id: 'S2', updated_at: 1700000100, draft_bytes: 9 }],
      read: { [`${PROJECT_PATH}|S2`]: recoveryRecord({ sceneId: 'S2' }) },
    });
    render(<DeskPanel />);
    fireEvent.click(screen.getByRole('button', { name: /One/i }));
    useEditorStore.getState().edit('dirty on scene one');
    const list = await screen.findByTestId('recovered-drafts');
    fireEvent.click(within(list).getByRole('button', { name: /restore/i }));
    await screen.findByTestId('recovered-list-error');
    expect(useEditorStore.getState().activeSceneId).toBe('S1');
  });

  it('shows a persistent warning when the journal is unavailable and keeps editing', async () => {
    installRecoveryApi({ failRecord: 'storage unavailable' });
    render(<DeskPanel />);
    fireEvent.click(screen.getByRole('button', { name: /One/i }));
    const editor = screen.getByRole('textbox', { name: /scene text/i });
    fireEvent.change(editor, { target: { value: 'typed anyway' } });
    const warning = await screen.findByTestId('journal-warning');
    expect(warning).toHaveTextContent(/draft journal unavailable/i);
    expect(warning).toHaveTextContent('storage unavailable');
    expect(screen.getByRole('textbox', { name: /scene text/i })).toHaveValue('typed anyway');
  });
});
