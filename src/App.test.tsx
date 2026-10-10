import { fireEvent, render, screen, waitFor, within } from '@testing-library/react';
import { afterEach, beforeEach, describe, expect, it } from 'vitest';
import { App } from './App';
import { useProjectStore } from './stores/projectStore';
import { useEditorStore } from './stores/editorStore';
import { setApi, resetApi } from './stores/apiHolder';
import { apiWith } from './lib/ipc';
import { contractInvoke, emptySnapshot, fakeInvoke, liveStudioInvoke, makeScene, resetProjectStore } from './test/fixtures';

beforeEach(() => {
  // Test-seam reset (no backend involved): the close/backend lifecycle is
  // covered by projectStore tests; here every test starts from "nothing open".
  resetProjectStore();
  useEditorStore.getState().reset();
});

afterEach(() => {
  resetApi();
});

describe('App launcher', () => {
  it('creates an original series with the facade-accepted kind', async () => {
    const created = emptySnapshot({
      project: { path: '/tmp/new.byron', title: 'New Series', kind: 'original', source_path: null },
    });
    const { fn, calls } = contractInvoke((cmd) => {
      if (cmd === 'get_snapshot') throw 'no project open';
      if (cmd === 'create_series') return created;
      return emptySnapshot();
    });
    setApi(apiWith(fn));
    render(<App />);
    expect(await screen.findByText(/no project open/i)).toBeTruthy();
    fireEvent.change(screen.getByLabelText(/series path/i), { target: { value: '/tmp/new.byron' } });
    fireEvent.change(screen.getByLabelText(/series title/i), { target: { value: 'New Series' } });
    fireEvent.click(screen.getByRole('button', { name: /^create$/i }));
    await waitFor(() => expect(useProjectStore.getState().status).toBe('ready'));
    const create = calls.find((c) => c.cmd === 'create_series');
    expect(create).toEqual({
      cmd: 'create_series',
      args: { path: '/tmp/new.byron', title: 'New Series', kind: 'original' },
    });
    expect(screen.getAllByText(/New Series/).length).toBeGreaterThan(0);
  });

  it('creates a reference-canon series with kind reference', async () => {
    const created = emptySnapshot({
      project: { path: '/tmp/ref.byron', title: 'Reference', kind: 'reference', source_path: null },
    });
    const { fn, calls } = contractInvoke((cmd) => {
      if (cmd === 'get_snapshot') throw 'no project open';
      if (cmd === 'create_series') return created;
      return emptySnapshot();
    });
    setApi(apiWith(fn));
    render(<App />);
    await screen.findByText(/no project open/i);
    fireEvent.change(screen.getByLabelText(/series path/i), { target: { value: '/tmp/ref.byron' } });
    fireEvent.change(screen.getByLabelText(/series title/i), { target: { value: 'Reference' } });
    fireEvent.change(screen.getByLabelText(/series kind/i), { target: { value: 'reference' } });
    fireEvent.click(screen.getByRole('button', { name: /^create$/i }));
    await waitFor(() => expect(useProjectStore.getState().project?.kind).toBe('reference'));
    const create = calls.find((c) => c.cmd === 'create_series');
    expect(create?.args).toMatchObject({ kind: 'reference' });
  });

  it('offers exactly the kinds the facade accepts', () => {
    setApi(apiWith(fakeInvoke((cmd) => {
      if (cmd === 'get_snapshot') throw 'no project open';
      return emptySnapshot();
    }).fn));
    render(<App />);
    const select = screen.getByLabelText(/series kind/i) as HTMLSelectElement;
    // The stack Select renders one extra disabled placeholder option.
    const kinds = Array.from(select.options)
      .map((o) => o.value)
      .filter((v) => v !== '');
    expect(kinds).toEqual(['original', 'reference', 'fix_it']);
    expect(kinds).not.toContain('source');
  });

  it('opens an existing series and reports open errors', async () => {
    const { fn } = fakeInvoke((cmd) => {
      if (cmd === 'get_snapshot') throw 'no project open';
      throw 'not a byron series';
    });
    setApi(apiWith(fn));
    render(<App />);
    fireEvent.change(screen.getByLabelText(/series path/i), { target: { value: '/bad/path' } });
    fireEvent.click(screen.getByRole('button', { name: /^open$/i }));
    const alert = await screen.findByRole('alert');
    expect(alert).toHaveTextContent('not a byron series');
  });

  it('forks the open project to a fix_it series', async () => {
    const forked = emptySnapshot({
      project: { path: '/tmp/fix.byron', title: 'Fix It', kind: 'fix_it', source_path: '/tmp/s.byron' },
    });
    const { fn, calls } = fakeInvoke((cmd) => {
      if (cmd === 'get_snapshot') throw 'no project open';
      if (cmd === 'fork_series') return forked;
      return emptySnapshot();
    });
    setApi(apiWith(fn));
    useProjectStore.getState().hydrate(emptySnapshot());
    render(<App />);
    fireEvent.click(screen.getByRole('button', { name: /fork to fix_it/i }));
    const dialog = await screen.findByRole('dialog');
    fireEvent.change(screen.getByLabelText(/fork path/i), { target: { value: '/tmp/fix.byron' } });
    fireEvent.change(screen.getByLabelText(/fork title/i), { target: { value: 'Fix It' } });
    fireEvent.click(within(dialog).getByRole('button', { name: /^fork$/i }));
    await waitFor(() => expect(useProjectStore.getState().project?.kind).toBe('fix_it'));
    const fork = calls.find((c) => c.cmd === 'fork_series');
    expect(fork?.args).toEqual({ path: '/tmp/fix.byron', title: 'Fix It' });
  });

  it('asks before forking while the editor holds unsaved prose', async () => {
    const forked = emptySnapshot({
      project: { path: '/tmp/fix.byron', title: 'Fix It', kind: 'fix_it', source_path: '/tmp/s.byron' },
    });
    const { fn, calls } = fakeInvoke((cmd) => {
      if (cmd === 'get_snapshot') throw 'no project open';
      if (cmd === 'fork_series') return forked;
      return emptySnapshot();
    });
    setApi(apiWith(fn));
    useProjectStore.getState().hydrate(
      emptySnapshot({
        scenes: [makeScene({ id: 'S1', position: { book: 1, chapter: 1, scene: 0 }, title: 'One', text: 'prose' })],
      }),
    );
    useEditorStore.getState().openScene({ id: 'S1', title: 'One', text: 'prose' });
    useEditorStore.getState().edit('prose, unsaved');
    render(<App />);
    fireEvent.click(screen.getByRole('button', { name: /fork to fix_it/i }));
    // The unsaved-prose confirmation comes first; no fork dialog yet.
    const dialog = await screen.findByRole('dialog');
    expect(dialog).toHaveTextContent(/unsaved/i);
    expect(screen.queryByLabelText(/fork path/i)).toBeNull();
    fireEvent.click(within(dialog).getByRole('button', { name: /discard and continue/i }));
    const forkDialog = await screen.findByLabelText(/fork path/i);
    expect(forkDialog).toBeTruthy();
    fireEvent.change(forkDialog, { target: { value: '/tmp/fix.byron' } });
    fireEvent.change(screen.getByLabelText(/fork title/i), { target: { value: 'Fix It' } });
    fireEvent.click(screen.getByRole('button', { name: /^fork$/i }));
    await waitFor(() => expect(calls.some((c) => c.cmd === 'fork_series')).toBe(true));
    // Confirming the fork discards the abandoned draft.
    expect(useEditorStore.getState().saveState).toBe('clean');
  });

  it('asks before closing the project while the editor is dirty', async () => {
    const { fn, calls } = fakeInvoke((cmd) => {
      if (cmd === 'get_snapshot') throw 'no project open';
      return emptySnapshot();
    });
    setApi(apiWith(fn));
    useProjectStore.getState().hydrate(
      emptySnapshot({
        scenes: [makeScene({ id: 'S1', position: { book: 1, chapter: 1, scene: 0 }, title: 'One', text: 'prose' })],
      }),
    );
    useEditorStore.getState().openScene({ id: 'S1', title: 'One', text: 'prose' });
    useEditorStore.getState().edit('prose, unsaved');
    render(<App />);
    fireEvent.click(screen.getByRole('button', { name: /close project/i }));
    const dialog = await screen.findByRole('dialog');
    expect(dialog).toHaveTextContent(/unsaved/i);
    fireEvent.click(within(dialog).getByRole('button', { name: /discard and close/i }));
    await waitFor(() => expect(useProjectStore.getState().project).toBeNull());
    expect(calls.some((c) => c.cmd === 'save_scene')).toBe(false);
  });

  it('closing the project clears the backend live state and stays closed', async () => {
    const live = liveStudioInvoke();
    setApi(apiWith(live.fn));
    render(<App />);
    await screen.findByText(/no project open/i);
    fireEvent.change(screen.getByLabelText(/series path/i), { target: { value: '/tmp/open.byron' } });
    fireEvent.click(screen.getByRole('button', { name: /^open$/i }));
    await waitFor(() => expect(useProjectStore.getState().project).not.toBeNull());
    expect(live.openSnapshot()).not.toBeNull();
    fireEvent.click(screen.getByRole('button', { name: /close project/i }));
    const dialog = await screen.findByRole('dialog');
    fireEvent.click(within(dialog).getByRole('button', { name: /close project/i }));
    // Back at the launcher, and the backend really closed.
    await waitFor(() => expect(live.openSnapshot()).toBeNull());
    await waitFor(() => expect(screen.getByText(/no project open/i)).toBeTruthy());
    expect(useProjectStore.getState().project).toBeNull();
    // The boot-restore read can no longer resurrect the closed project.
    await expect(live.fn('get_snapshot', {})).rejects.toThrow('No project open');
  });

  it('restores the backend-open project on boot without opening anything new', async () => {
    const live = liveStudioInvoke();
    live.openWith(
      emptySnapshot({
        project: { path: '/tmp/restored.byron', title: 'Restored', kind: 'original', source_path: null },
        scenes: [makeScene({ id: 'S1', position: { book: 1, chapter: 1, scene: 0 }, title: 'One', text: 'prose' })],
      }),
    );
    setApi(apiWith(live.fn));
    render(<App />);
    await waitFor(() => expect(screen.getAllByText(/Restored/).length).toBeGreaterThan(0));
    expect(live.calls.filter((c) => c.cmd === 'open_series')).toHaveLength(0);
  });

  it('shows the close error and keeps the project when the backend refuses to close', async () => {
    const live = liveStudioInvoke();
    setApi(apiWith(live.fn));
    render(<App />);
    await screen.findByText(/no project open/i);
    fireEvent.change(screen.getByLabelText(/series path/i), { target: { value: '/tmp/stuck.byron' } });
    fireEvent.click(screen.getByRole('button', { name: /^open$/i }));
    await waitFor(() => expect(useProjectStore.getState().project).not.toBeNull());
    // Poison the backend: close_series now rejects.
    const poisoned = fakeInvoke((cmd) => {
      if (cmd === 'close_series') throw 'studio state poisoned';
      return emptySnapshot();
    });
    setApi(apiWith(poisoned.fn));
    fireEvent.click(screen.getByRole('button', { name: /close project/i }));
    const dialog = await screen.findByRole('dialog');
    fireEvent.click(within(dialog).getByRole('button', { name: /close project/i }));
    await waitFor(() => {
      const alerts = screen.getAllByRole('alert');
      expect(alerts.some((a) => a.textContent?.includes('studio state poisoned'))).toBe(true);
    });
    // The project is still open and editable — nothing was dropped silently.
    expect(useProjectStore.getState().project).not.toBeNull();
  });
});

describe('App workspace', () => {
  it('renders the shell with all seven panels registered', async () => {
    setApi(apiWith(fakeInvoke(() => emptySnapshot()).fn));
    useProjectStore.getState().hydrate(
      emptySnapshot({
        scenes: [makeScene({ id: 'S1', position: { book: 1, chapter: 1, scene: 0 }, title: 'One', text: 'prose' })],
      }),
    );
    render(<App />);
    // Panel tabs are rendered by the dock for registered panels.
    await waitFor(() => expect(screen.getAllByText(/Desk/).length).toBeGreaterThan(0));
    for (const label of ['Map', 'Canon', 'Ledger', 'Queue', 'Kits', 'Providers']) {
      expect(screen.getAllByText(new RegExp(`^${label}$`)).length).toBeGreaterThan(0);
    }
  });

  it('captures notebook notes from the desk without leaving the editor', async () => {
    let captured = false;
    const { fn, calls } = fakeInvoke((cmd) => {
      // The Kits panel's checkpoint history polls its log on mount.
      if (cmd === 'checkpoint_log') return [];
      if (captured) {
        return emptySnapshot({
          scenes: [makeScene({ id: 'S1', position: { book: 1, chapter: 1, scene: 0 }, title: 'One', text: 'prose' })],
          notebook: [{ id: 'N1', body: 'bunny thought', created_at: '2026-10-10T00:00:00Z' }],
        });
      }
      return emptySnapshot({
        scenes: [makeScene({ id: 'S1', position: { book: 1, chapter: 1, scene: 0 }, title: 'One', text: 'prose' })],
      });
    });
    setApi(apiWith(fn));
    useProjectStore.getState().hydrate(
      emptySnapshot({
        scenes: [makeScene({ id: 'S1', position: { book: 1, chapter: 1, scene: 0 }, title: 'One', text: 'prose' })],
      }),
    );
    render(<App />);
    fireEvent.change(screen.getByLabelText(/notebook quick note/i), { target: { value: 'bunny thought' } });
    captured = true;
    fireEvent.click(screen.getByRole('button', { name: /to notebook/i }));
    await waitFor(() => expect(calls.some((c) => c.cmd === 'capture_note')).toBe(true));
    expect(await screen.findByText('bunny thought')).toBeTruthy();
  });

  it('shows the project status line with save state', () => {    setApi(apiWith(fakeInvoke(() => emptySnapshot()).fn));
    useProjectStore.getState().hydrate(
      emptySnapshot({
        scenes: [makeScene({ id: 'S1', position: { book: 1, chapter: 1, scene: 0 }, title: 'One', text: 'prose' })],
      }),
    );
    render(<App />);
    expect(screen.getAllByText(/Test Series/).length).toBeGreaterThan(0);
    expect(screen.getByText(/Saved/)).toBeTruthy();
  });
});
