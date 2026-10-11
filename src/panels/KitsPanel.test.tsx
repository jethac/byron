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
    if (cmd === 'publish_html') return { path: String(k.out ?? '/pub') };
    if (cmd === 'publish_docx') return { path: String(k.out ?? '/pub') };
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

  it('offers a publish format selection instead of a pending note', () => {
    setup();
    render(<KitsPanel />);
    expect(screen.getByLabelText(/publish format/i)).toBeTruthy();
    expect(screen.queryByText(/pending the formats backend/i)).toBeNull();
  });
});

describe('KitsPanel publish formats', () => {
  it('publishes markdown by default through publish_markdown', async () => {
    const { calls } = setup();
    render(<KitsPanel />);
    fireEvent.change(screen.getByLabelText(/publish format/i), { target: { value: 'markdown' } });
    fireEvent.change(screen.getByLabelText(/^publish destination$/i), { target: { value: '/pub' } });
    fireEvent.click(screen.getByRole('button', { name: /^publish$/i }));
    await waitFor(() => expect(calls.some((c) => c.cmd === 'publish_markdown')).toBe(true));
    expect(calls.find((c) => c.cmd === 'publish_markdown')?.args).toEqual({ out: '/pub' });
    await waitFor(() => expect(screen.getByText(/published markdown to \/pub/i)).toBeTruthy());
  });

  it('publishes HTML through the native publish_html command', async () => {
    const { calls } = setup();
    render(<KitsPanel />);
    fireEvent.change(screen.getByLabelText(/publish format/i), { target: { value: 'html' } });
    fireEvent.change(screen.getByLabelText(/^publish destination$/i), { target: { value: '/pub-html' } });
    fireEvent.click(screen.getByRole('button', { name: /^publish$/i }));
    await waitFor(() => expect(calls.some((c) => c.cmd === 'publish_html')).toBe(true));
    expect(calls.find((c) => c.cmd === 'publish_html')?.args).toEqual({ out: '/pub-html' });
    await waitFor(() => expect(screen.getByText(/published html to \/pub-html/i)).toBeTruthy());
  });

  it('publishes DOCX through the native publish_docx command', async () => {
    const { calls } = setup();
    render(<KitsPanel />);
    fireEvent.change(screen.getByLabelText(/publish format/i), { target: { value: 'docx' } });
    fireEvent.change(screen.getByLabelText(/^publish destination$/i), { target: { value: '/pub-docx' } });
    fireEvent.click(screen.getByRole('button', { name: /^publish$/i }));
    await waitFor(() => expect(calls.some((c) => c.cmd === 'publish_docx')).toBe(true));
    expect(calls.find((c) => c.cmd === 'publish_docx')?.args).toEqual({ out: '/pub-docx' });
    await waitFor(() => expect(screen.getByText(/published docx to \/pub-docx/i)).toBeTruthy());
  });

  it('surfaces HTML destination refusals verbatim', async () => {
    setup((cmd) => {
      if (cmd === 'publish_html') throw new Error('refusing to publish into non-empty directory /pub-html');
      return defaultResponder()(cmd, {});
    });
    render(<KitsPanel />);
    fireEvent.change(screen.getByLabelText(/publish format/i), { target: { value: 'html' } });
    fireEvent.click(screen.getByRole('button', { name: /^publish$/i }));
    await waitFor(() =>
      expect(screen.getByText(/refusing to publish into non-empty directory/i)).toBeTruthy(),
    );
  });
});

describe('KitsPanel confirmed-save guard', () => {
  interface Deferred<T> {
    promise: Promise<T>;
    resolve: (value: T) => void;
  }

  function deferred<T>(): Deferred<T> {
    let resolve!: (value: T) => void;
    const promise = new Promise<T>((res) => {
      resolve = res;
    });
    return { promise, resolve };
  }

  it('does not run the operation when a newer draft outlives the awaited save', async () => {
    const first = deferred<Snapshot>();
    const second = deferred<Snapshot>();
    const gates = [first, second];
    const { calls } = setup((cmd, args) => {
      if (cmd === 'save_scene') return (gates.shift() ?? second).promise;
      return defaultResponder()(cmd, args ?? {});
    });
    useEditorStore.getState().openScene({ id: 'S1', title: 'One', text: 'Saved prose.' });
    useEditorStore.getState().edit('Draft two.');
    const inFlight = useEditorStore.getState().save();
    useEditorStore.getState().edit('Draft three.');
    render(<KitsPanel />);
    fireEvent.click(screen.getByRole('button', { name: /^export kit$/i }));
    first.resolve(withScene('Draft two.'));
    // The coalesced store chain starts a second save for the newer draft.
    await waitFor(() => expect(calls.filter((c) => c.cmd === 'save_scene')).toHaveLength(2));
    // The author keeps typing during that chained save; it resolves stale.
    useEditorStore.getState().edit('Draft four.');
    second.resolve(withScene('Draft three.'));
    await inFlight;
    await waitFor(() => expect(screen.getByText(/save again, then retry/i)).toBeTruthy());
    expect(calls.some((c) => c.cmd === 'export_kit')).toBe(false);
    expect(useEditorStore.getState().draft).toBe('Draft four.');
    expect(useEditorStore.getState().saveState).toBe('dirty');
  });

  it('aborts the operation when the project switches during the save', async () => {
    const gate = deferred<Snapshot>();
    const { calls } = setup((cmd, args) => {
      if (cmd === 'save_scene') return gate.promise;
      return defaultResponder()(cmd, args ?? {});
    });
    useEditorStore.getState().openScene({ id: 'S1', title: 'One', text: 'Saved prose.' });
    useEditorStore.getState().edit('Draft for the old project.');
    render(<KitsPanel />);
    fireEvent.click(screen.getByRole('button', { name: /^export kit$/i }));
    // A different project is opened while the save is on the wire.
    useProjectStore
      .getState()
      .hydrate(
        emptySnapshot({
          project: { path: '/tmp/other-series.byron', title: 'Other', kind: 'source', source_path: null },
        }),
      );
    gate.resolve(withScene('Draft for the old project.'));
    await waitFor(() => expect(screen.getByText(/save again, then retry/i)).toBeTruthy());
    expect(calls.some((c) => c.cmd === 'export_kit')).toBe(false);
    expect(useEditorStore.getState().draft).toBe('Draft for the old project.');
  });

  it('aborts the operation when the scene switches during the save', async () => {
    const gate = deferred<Snapshot>();
    const { calls } = setup((cmd, args) => {
      if (cmd === 'save_scene') return gate.promise;
      return defaultResponder()(cmd, args ?? {});
    });
    // The desk lists both scenes, so the authoritative snapshot (what the
    // real backend returns for every read/save) holds both.
    const bothScenes: Snapshot = emptySnapshot({
      scenes: [
        SCENE,
        makeScene({ id: 'S2', position: { book: 1, chapter: 1, scene: 2 }, title: 'Two', text: 'Second prose.' }),
      ],
    });
    useProjectStore.getState().hydrate(bothScenes);
    useEditorStore.getState().openScene({ id: 'S1', title: 'One', text: 'Saved prose.' });
    useEditorStore.getState().edit('Draft for scene one.');
    render(<KitsPanel />);
    fireEvent.click(screen.getByRole('button', { name: /^export kit$/i }));
    // The author confirms a navigation to another scene while saving.
    expect(useEditorStore.getState().tryNavigate('S2')).toBe(false);
    useEditorStore.getState().confirmNavigation();
    gate.resolve(withScene('Draft for scene one.'));
    await waitFor(() => expect(screen.getByText(/save again, then retry/i)).toBeTruthy());
    expect(calls.some((c) => c.cmd === 'export_kit')).toBe(false);
    expect(useEditorStore.getState().activeSceneId).toBe('S2');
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
    fireEvent.click(screen.getByRole('button', { name: /^publish$/i }));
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

  it('saves unsaved prose before showing pending changes', async () => {
    const { calls } = setup();
    useEditorStore.getState().openScene({ id: 'S1', title: 'One', text: 'Saved prose.' });
    useEditorStore.getState().edit('Unsaved before the diff.');
    render(<KitsPanel />);
    fireEvent.click(screen.getByRole('button', { name: /show pending changes/i }));
    await waitFor(() => expect(calls.some((c) => c.cmd === 'checkpoint_diff')).toBe(true));
    const guarded = calls.filter((c) => c.cmd !== 'checkpoint_log');
    expect(guarded.map((c) => c.cmd)).toEqual(['save_scene', 'checkpoint_diff']);
    expect(guarded[0]).toEqual({ cmd: 'save_scene', args: { id: 'S1', text: 'Unsaved before the diff.' } });
  });

  it('aborts the pending-changes view when the save fails, draft intact', async () => {
    const { calls } = setup((cmd) => {
      if (cmd === 'save_scene') throw new Error('database is locked');
      return defaultResponder()(cmd, {});
    });
    useEditorStore.getState().openScene({ id: 'S1', title: 'One', text: 'Saved prose.' });
    useEditorStore.getState().edit('Unsaved draft.');
    render(<KitsPanel />);
    fireEvent.click(screen.getByRole('button', { name: /show pending changes/i }));
    await waitFor(() => expect(useEditorStore.getState().saveState).toBe('error'));
    expect(calls.some((c) => c.cmd === 'checkpoint_diff')).toBe(false);
    expect(useEditorStore.getState().draft).toBe('Unsaved draft.');
    expect(screen.getByText(/database is locked/i)).toBeTruthy();
  });
});
