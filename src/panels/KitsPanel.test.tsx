/**
 * KitsPanel behavior: scoped kit export/import, manuscript import, Markdown
 * publish, kit diff and local checkpoints. The dirty/saving guard is
 * exercised end to end: file-producing operations save unsaved prose first
 * and a failed save aborts them with the draft intact; a successful import
 * re-syncs the clean editor so a later save can never silently revert
 * imported text.
 */
import { fireEvent, render, screen, waitFor } from '@testing-library/react';
import { beforeEach, describe, expect, it } from 'vitest';
import { KitsPanel } from './KitsPanel';
import { useProjectStore } from '../stores/projectStore';
import { useEditorStore } from '../stores/editorStore';
import { setApi } from '../stores/apiHolder';
import { apiWith } from '../lib/ipc';
import { resetProjectStore, emptySnapshot, fakeInvoke, makeScene, type FakeResponder } from '../test/fixtures';
import type { ImportResult } from '@contract/kits';
import type { ProjectSnapshot as Snapshot } from '@contract/snapshot';

const SCENE = makeScene({
  id: 'S1',
  position: { book: 1, chapter: 1, scene: 1 },
  title: 'One',
  text: 'Saved prose.',
});

function withScene(text: string): Snapshot {
  return emptySnapshot({ scenes: [makeScene({ ...SCENE, text })] });
}

 function importResult(snapshot: Snapshot, report: Partial<ImportResult['report']> = {}): ImportResult {
  return {
    report: {
      entities: 0, aliases: 0, facts: 0, threads: 0, markers: 0,
      scenes: 0, nodes: 0, phases: 0, notebook: 0, proposals: 0,
      ...report,
    },
    snapshot,
  };
}

/** Default answers so panel mounts (checkpoint_log) and flows have honest data. */
function defaultResponder(): FakeResponder {
  const a = () => ({}) as Record<string, unknown>;
  return (cmd, args) => {
    const k = args ?? a();
    if (cmd === 'checkpoint_log') return [];
    if (cmd === 'checkpoint_diff') return '';
    if (cmd === 'diff_kits') return [];
    if (cmd === 'export_kit') {
      return { path: String(k.out ?? '/out'), scope: String(k.scope ?? 'author') };
    }
    if (cmd === 'publish_markdown') return { path: String(k.out ?? '/pub') };
    if (cmd === 'checkpoint_project') {
      return { id: 'ckpt-1', archive_path: '/p/archive', manuscript_path: '/p/manuscript' };
    }
    // The persisted save echoes the submitted text, like the real backend.
    if (cmd === 'save_scene') return withScene(String(k.text ?? ''));
    if (cmd === 'import_kit' || cmd === 'import_manuscript') {
      return importResult(withScene('Imported prose.'), { scenes: 2 });
    }
    return withScene('Saved prose.');
  };
}

function setup(responder: FakeResponder = defaultResponder()) {
  const { fn, calls } = fakeInvoke(responder);
  setApi(apiWith(fn));
  useProjectStore.getState().hydrate(withScene('Saved prose.'));
  return { calls };
}

beforeEach(() => {
  useEditorStore.getState().reset();
  resetProjectStore();
});

describe('KitsPanel export', () => {
  it('exports a kit with the chosen scope, bound and destination', async () => {
    const { calls } = setup();
    render(<KitsPanel />);
    fireEvent.change(screen.getByLabelText(/kit scope/i), { target: { value: 'reader' } });
    fireEvent.change(screen.getByLabelText(/kit bound/i), { target: { value: '1' } });
    fireEvent.change(screen.getByLabelText(/^export destination$/i), { target: { value: '/out/reader-kit' } });
    fireEvent.click(screen.getByRole('button', { name: /^export kit$/i }));
    await waitFor(() =>
      expect(calls.some((c) => c.cmd === 'export_kit')).toBe(true),
    );
    expect(calls.find((c) => c.cmd === 'export_kit')).toEqual({
      cmd: 'export_kit',
      args: { scope: 'reader', upto: '1', out: '/out/reader-kit' },
    });
    await waitFor(() => expect(screen.getByText(/exported reader kit to/i)).toBeTruthy());
  });

  it('sends no bound for the author archive', async () => {
    const { calls } = setup();
    render(<KitsPanel />);
    fireEvent.click(screen.getByRole('button', { name: /^export kit$/i }));
    await waitFor(() => expect(calls.some((c) => c.cmd === 'export_kit')).toBe(true));
    expect(calls.find((c) => c.cmd === 'export_kit')?.args).toEqual({
      scope: 'author', upto: null, out: '',
    });
  });

  it('shows backend export failures verbatim', async () => {
    setup((cmd) => {
      if (cmd === 'export_kit') throw new Error('refusing to export into non-empty directory /out');
      return defaultResponder()(cmd, {});
    });
    render(<KitsPanel />);
    fireEvent.click(screen.getByRole('button', { name: /^export kit$/i }));
    await waitFor(() =>
      expect(screen.getByText(/refusing to export into non-empty directory/i)).toBeTruthy(),
    );
  });

  it('notes that HTML/DOCX publishing is pending the formats backend', () => {
    setup();
    render(<KitsPanel />);
    expect(screen.getByText(/html\/docx publishing is pending/i)).toBeTruthy();
  });
});

describe('KitsPanel dirty guard', () => {
  it('saves unsaved prose before importing, then imports', async () => {
    const { calls } = setup();
    useEditorStore.getState().openScene({ id: 'S1', title: 'One', text: 'Saved prose.' });
    useEditorStore.getState().edit('Saved prose. New ending.');
    render(<KitsPanel />);
    fireEvent.change(screen.getByLabelText(/kit folder/i), { target: { value: '/kits/archive' } });
    fireEvent.click(screen.getByRole('button', { name: /^import kit$/i }));
    await waitFor(() => expect(calls.some((c) => c.cmd === 'import_kit')).toBe(true));
    // checkpoint_log on panel mount is not part of the guard sequence.
    const guarded = calls.filter((c) => c.cmd !== 'checkpoint_log');
    expect(guarded.map((c) => c.cmd)).toEqual(['save_scene', 'import_kit']);
    expect(guarded[0]).toEqual({ cmd: 'save_scene', args: { id: 'S1', text: 'Saved prose. New ending.' } });
    expect(useEditorStore.getState().saveState).toBe('clean');
  });

  it('aborts the import when the save fails and keeps the draft', async () => {
    const { calls } = setup((cmd) => {
      if (cmd === 'save_scene') throw new Error('database is locked');
      return defaultResponder()(cmd, {});
    });
    useEditorStore.getState().openScene({ id: 'S1', title: 'One', text: 'Saved prose.' });
    useEditorStore.getState().edit('Unsaved draft.');
    render(<KitsPanel />);
    fireEvent.click(screen.getByRole('button', { name: /^import kit$/i }));
    await waitFor(() => expect(useEditorStore.getState().saveState).toBe('error'));
    expect(calls.some((c) => c.cmd === 'import_kit')).toBe(false);
    expect(useEditorStore.getState().draft).toBe('Unsaved draft.');
    expect(screen.getByText(/database is locked/i)).toBeTruthy();
  });

  it('re-syncs the clean editor after an import changed the active scene', async () => {
    const { calls } = setup();
    useEditorStore.getState().openScene({ id: 'S1', title: 'One', text: 'Saved prose.' });
    render(<KitsPanel />);
    fireEvent.click(screen.getByRole('button', { name: /^import kit$/i }));
    await waitFor(() => expect(calls.some((c) => c.cmd === 'import_kit')).toBe(true));
    await waitFor(() => expect(useEditorStore.getState().savedText).toBe('Imported prose.'));
    expect(useEditorStore.getState().draft).toBe('Imported prose.');
    expect(useEditorStore.getState().saveState).toBe('clean');
  });

  it('never reverts edited imported text with a later save', async () => {
    const { calls } = setup();
    useEditorStore.getState().openScene({ id: 'S1', title: 'One', text: 'Saved prose.' });
    render(<KitsPanel />);
    fireEvent.click(screen.getByRole('button', { name: /^import kit$/i }));
    await waitFor(() => expect(useEditorStore.getState().savedText).toBe('Imported prose.'));
    useEditorStore.getState().edit('Imported prose. Tweaked.');
    await useEditorStore.getState().save();
    const save = calls.filter((c) => c.cmd === 'save_scene').at(-1);
    expect(save?.args).toEqual({ id: 'S1', text: 'Imported prose. Tweaked.' });
  });
});

describe('KitsPanel import and publish', () => {
  it('imports a manuscript and hydrates the fresh snapshot', async () => {
    const { calls } = setup();
    render(<KitsPanel />);
    fireEvent.change(screen.getByLabelText(/manuscript folder/i), { target: { value: '/md/manuscript' } });
    fireEvent.click(screen.getByRole('button', { name: /^import manuscript$/i }));
    await waitFor(() => expect(calls.some((c) => c.cmd === 'import_manuscript')).toBe(true));
    expect(calls.find((c) => c.cmd === 'import_manuscript')?.args).toEqual({ path: '/md/manuscript' });
    await waitFor(() => expect(useProjectStore.getState().snapshot?.scenes[0]?.text).toBe('Imported prose.'));
    expect(screen.getByText(/imported 2 scenes/i)).toBeTruthy();
  });

  it('publishes markdown to a fresh destination', async () => {
    const { calls } = setup();
    render(<KitsPanel />);
    fireEvent.change(screen.getByLabelText(/^publish destination$/i), { target: { value: '/pub' } });
    fireEvent.click(screen.getByRole('button', { name: /^publish markdown$/i }));
    await waitFor(() => expect(calls.some((c) => c.cmd === 'publish_markdown')).toBe(true));
    await waitFor(() => expect(screen.getByText(/published markdown to \/pub/i)).toBeTruthy());
  });

  it('surfaces import failures verbatim without changing the snapshot', async () => {
    const { calls } = setup((cmd) => {
      if (cmd === 'import_manuscript') throw new Error('scene position 1.1.1 is already occupied by scene S1');
      return defaultResponder()(cmd, {});
    });
    render(<KitsPanel />);
    fireEvent.click(screen.getByRole('button', { name: /^import manuscript$/i }));
    await waitFor(() =>
      expect(screen.getByText(/already occupied by scene/i)).toBeTruthy(),
    );
    expect(useProjectStore.getState().snapshot?.scenes[0]?.text).toBe('Saved prose.');
    expect(calls.filter((c) => c.cmd === 'import_manuscript')).toHaveLength(1);
  });
});

describe('KitsPanel diff', () => {
  it('shows by-id diff entries with change symbols', async () => {
    const { calls } = setup((cmd) => {
      if (cmd === 'diff_kits') {
        return [
          { table: 'prose', id: 'prose/book-01/ch-000001/scene-0001.md', change: '~' },
          { table: 'entities', id: 'pilot', change: '+' },
        ];
      }
      return defaultResponder()(cmd, {});
    });
    render(<KitsPanel />);
    fireEvent.change(screen.getByLabelText(/kit a/i), { target: { value: '/kits/a' } });
    fireEvent.change(screen.getByLabelText(/kit b/i), { target: { value: '/kits/b' } });
    fireEvent.click(screen.getByRole('button', { name: /^diff kits$/i }));
    await waitFor(() => expect(calls.some((c) => c.cmd === 'diff_kits')).toBe(true));
    expect(screen.getByText(/~ prose/)).toBeTruthy();
    expect(screen.getByText(/\+ entities/)).toBeTruthy();
  });

  it('reports identical kits', async () => {
    setup();
    render(<KitsPanel />);
    fireEvent.click(screen.getByRole('button', { name: /^diff kits$/i }));
    await waitFor(() => expect(screen.getByText(/no differences/i)).toBeTruthy());
  });
});

describe('KitsPanel checkpoints', () => {
  it('loads the checkpoint history on mount', async () => {
    const { calls } = setup((cmd) => {
      if (cmd === 'checkpoint_log') {
        return [{ id: 'a1b2c3', message: 'first checkpoint', timestamp: 1760000000 }];
      }
      return defaultResponder()(cmd, {});
    });
    render(<KitsPanel />);
    await waitFor(() => expect(calls.some((c) => c.cmd === 'checkpoint_log')).toBe(true));
    expect(screen.getByText(/first checkpoint/)).toBeTruthy();
  });

  it('records a checkpoint and refreshes the history', async () => {
    const { calls } = setup((cmd) => {
      if (cmd === 'checkpoint_log') {
        return calls.filter((c) => c.cmd === 'checkpoint_project').length > 0
          ? [{ id: 'ckpt-1', message: 'before the merge', timestamp: 1760000000 }]
          : [];
      }
      return defaultResponder()(cmd, {});
    });
    render(<KitsPanel />);
    fireEvent.change(screen.getByLabelText(/checkpoint message/i), { target: { value: 'before the merge' } });
    fireEvent.click(screen.getByRole('button', { name: /^checkpoint$/i }));
    await waitFor(() => expect(calls.some((c) => c.cmd === 'checkpoint_project')).toBe(true));
    expect(calls.find((c) => c.cmd === 'checkpoint_project')?.args).toEqual({ message: 'before the merge' });
    await waitFor(() => expect(screen.getByText(/checkpoint ckpt-1 recorded/i)).toBeTruthy());
    await waitFor(() => expect(screen.getByText(/before the merge/)).toBeTruthy());
  });

  it('refuses an empty checkpoint message without invoking', async () => {
    const { calls } = setup();
    render(<KitsPanel />);
    fireEvent.click(screen.getByRole('button', { name: /^checkpoint$/i }));
    await waitFor(() => expect(screen.getByText(/checkpoint message is required/i)).toBeTruthy());
    expect(calls.some((c) => c.cmd === 'checkpoint_project')).toBe(false);
  });

  it('surfaces checkpoint failures verbatim', async () => {
    setup((cmd) => {
      if (cmd === 'checkpoint_project') throw new Error('checkpoint message must be non-empty');
      return defaultResponder()(cmd, {});
    });
    render(<KitsPanel />);
    fireEvent.change(screen.getByLabelText(/checkpoint message/i), { target: { value: 'x' } });
    fireEvent.click(screen.getByRole('button', { name: /^checkpoint$/i }));
    await waitFor(() => expect(screen.getByText(/checkpoint message must be non-empty/i)).toBeTruthy());
  });

  it('shows pending human-readable changes and the clean state', async () => {
    const { calls } = setup((cmd) => {
      if (cmd === 'checkpoint_diff') return 'diff --git a/byron.json b/byron.json\n';
      return defaultResponder()(cmd, {});
    });
    render(<KitsPanel />);
    fireEvent.click(screen.getByRole('button', { name: /show pending changes/i }));
    await waitFor(() => expect(calls.some((c) => c.cmd === 'checkpoint_diff')).toBe(true));
    await waitFor(() => expect(screen.getByText(/diff --git/i)).toBeTruthy());
  });
});
