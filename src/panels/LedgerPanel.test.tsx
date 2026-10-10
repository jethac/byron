import { act, fireEvent, render, screen, waitFor, within } from '@testing-library/react';
import { beforeEach, describe, expect, it } from 'vitest';
import { LedgerPanel } from './LedgerPanel';
import { useProjectStore } from '../stores/projectStore';
import { setApi } from '../stores/apiHolder';
import { apiWith } from '../lib/ipc';
import { resetProjectStore, emptySnapshot, fakeInvoke, failingInvoke, makeThread } from '../test/fixtures';

function hydrate() {
  useProjectStore.getState().hydrate(
    emptySnapshot({
      threads: [
        makeThread({ id: 'T-1', title: 'The letter', status: 'open', opened_at: { book: 1, chapter: 2, scene: 0 }, max_gap: 3, load_bearing: true }),
        makeThread({ id: 'T-2', title: 'Harbour lights', status: 'bunny', notes: 'maybe a motif' }),
        makeThread({ id: 'T-3', title: 'Old debt', status: 'paid', opened_at: { book: 1, chapter: 2, scene: 0 }, paid_at: { book: 1, chapter: 9, scene: 0 } }),
      ],
      entities: [{ id: 'pilot', kind: 'character', canonical: 'Pilot', notes: '' }],
      findings: [
        {
          id: 'F-1',
          rule: 'dropped_thread',
          severity: 'warning',
          span: null,
          position: null,
          message: "open thread 'The letter' has had no tracked marker for 5 chapters",
          evidence: [{ thread: 'T-1' }],
          fix: null,
          context_sent: null,
        },
        {
          id: 'F-2',
          rule: 'early_reveal',
          severity: 'error',
          span: null,
          position: null,
          message: 'unrelated finding',
          evidence: [{ fact: 'F-x' }],
          fix: null,
          context_sent: null,
        },
      ],
    }),
  );
}

beforeEach(() => {
  resetProjectStore();
  hydrate();
});

describe('LedgerPanel', () => {
  it('separates open threads from bunnies', () => {
    render(<LedgerPanel />);
    expect(screen.getByText('The letter')).toBeTruthy();
    expect(screen.getByText('Old debt')).toBeTruthy();
    expect(screen.getByText('Harbour lights')).toBeTruthy();
  });

  it('shows thread window details', () => {
    render(<LedgerPanel />);
    fireEvent.click(screen.getByText('The letter'));
    const detail = within(screen.getByLabelText('Thread detail'));
    expect(detail.getByText(/opened at 1\.2\.0/i)).toBeTruthy();
    expect(detail.getByText('Load-bearing')).toBeTruthy();
  });

  it('captures a bunny through upsert_thread', async () => {
    const { fn, calls } = fakeInvoke(() => emptySnapshot());
    setApi(apiWith(fn));
    render(<LedgerPanel />);
    fireEvent.change(screen.getByLabelText(/new bunny/i), { target: { value: 'Weather omen' } });
    fireEvent.click(screen.getByRole('button', { name: /capture bunny/i }));
    await waitFor(() => expect(calls.length).toBeGreaterThan(0));
    expect(calls[0]?.cmd).toBe('upsert_thread');
    const thread = calls[0]?.args?.thread as { status: string; title: string; opened_at: unknown };
    expect(thread.status).toBe('bunny');
    expect(thread.title).toBe('Weather omen');
    expect(thread.opened_at).toBeNull();
  });

  it('creates an open thread with a precise position and entities', async () => {
    const { fn, calls } = fakeInvoke(() => emptySnapshot());
    setApi(apiWith(fn));
    render(<LedgerPanel />);
    fireEvent.change(screen.getByLabelText(/thread title/i), { target: { value: 'The lost letter' } });
    fireEvent.change(screen.getByLabelText(/^opens at/i), { target: { value: '1.2.0' } });
    fireEvent.change(screen.getByLabelText(/^max gap/i), { target: { value: '4' } });
    fireEvent.click(screen.getByLabelText(/load-bearing/i));
    fireEvent.click(screen.getByLabelText(/new thread mentions/i));
    fireEvent.click(screen.getByRole('button', { name: /open thread/i }));
    await waitFor(() => expect(calls.length).toBeGreaterThan(0));
    expect(calls[0]?.cmd).toBe('upsert_thread');
    const thread = calls[0]?.args?.thread as {
      status: string;
      title: string;
      opened_at: { book: number; chapter: number; scene: number };
      max_gap: number | null;
      load_bearing: boolean;
      entities: string[];
    };
    expect(thread.status).toBe('open');
    expect(thread.title).toBe('The lost letter');
    expect(thread.opened_at).toEqual({ book: 1, chapter: 2, scene: 0 });
    expect(thread.max_gap).toBe(4);
    expect(thread.load_bearing).toBe(true);
    expect(thread.entities).toEqual(['pilot']);
  });

  it('promotes a bunny at an explicit book.chapter.scene', async () => {
    const { fn, calls } = fakeInvoke(() => emptySnapshot());
    setApi(apiWith(fn));
    render(<LedgerPanel />);
    fireEvent.click(screen.getByText('Harbour lights'));
    fireEvent.change(screen.getByLabelText(/promote at/i), { target: { value: '2.5.1' } });
    fireEvent.click(screen.getByRole('button', { name: /promote to thread/i }));
    await waitFor(() => expect(calls.length).toBeGreaterThan(0));
    expect(calls[0]?.cmd).toBe('upsert_thread');
    const thread = calls[0]?.args?.thread as { status: string; opened_at: { book: number; chapter: number; scene: number }; notes: string };
    expect(thread.status).toBe('open');
    expect(thread.opened_at).toEqual({ book: 2, chapter: 5, scene: 1 });
    expect(thread.notes).toBe('maybe a motif');
  });

  it('edits an open thread and preserves untouched metadata', async () => {
    const { fn, calls } = fakeInvoke(() => emptySnapshot());
    setApi(apiWith(fn));
    render(<LedgerPanel />);
    fireEvent.click(screen.getByText('The letter'));
    fireEvent.change(screen.getByLabelText(/edit title/i), { target: { value: 'The lost letter' } });
    fireEvent.click(screen.getByRole('button', { name: /save thread/i }));
    await waitFor(() => expect(calls.length).toBeGreaterThan(0));
    const thread = calls[0]?.args?.thread as {
      id: string;
      title: string;
      status: string;
      opened_at: unknown;
      max_gap: number | null;
      load_bearing: boolean;
      entities: string[];
      notes: string;
    };
    expect(thread.id).toBe('T-1');
    expect(thread.title).toBe('The lost letter');
    expect(thread.status).toBe('open');
    expect(thread.opened_at).toEqual({ book: 1, chapter: 2, scene: 0 });
    expect(thread.max_gap).toBe(3);
    expect(thread.load_bearing).toBe(true);
    expect(thread.notes).toBe('');
  });

  it('edits thread entities through the detail form', async () => {
    const { fn, calls } = fakeInvoke(() => emptySnapshot());
    setApi(apiWith(fn));
    render(<LedgerPanel />);
    fireEvent.click(screen.getByText('The letter'));
    fireEvent.click(screen.getByLabelText(/edit mentions/i));
    fireEvent.click(screen.getByRole('button', { name: /save thread/i }));
    await waitFor(() => expect(calls.length).toBeGreaterThan(0));
    const thread = calls[0]?.args?.thread as { entities: string[] };
    expect(thread.entities).toEqual(['pilot']);
  });

  it('edits a paid thread without losing its payoff', async () => {
    const { fn, calls } = fakeInvoke(() => emptySnapshot());
    setApi(apiWith(fn));
    render(<LedgerPanel />);
    fireEvent.click(screen.getByText('Old debt'));
    fireEvent.change(screen.getByLabelText(/edit title/i), { target: { value: 'Settled debt' } });
    fireEvent.click(screen.getByRole('button', { name: /save thread/i }));
    await waitFor(() => expect(calls.length).toBeGreaterThan(0));
    const thread = calls[0]?.args?.thread as {
      id: string;
      status: string;
      paid_at: { book: number; chapter: number; scene: number } | null;
      title: string;
    };
    expect(thread.id).toBe('T-3');
    expect(thread.status).toBe('paid');
    expect(thread.paid_at).toEqual({ book: 1, chapter: 9, scene: 0 });
    expect(thread.title).toBe('Settled debt');
  });

  it('settles an open thread as paid with an optional payoff', async () => {
    const { fn, calls } = fakeInvoke(() => emptySnapshot());
    setApi(apiWith(fn));
    render(<LedgerPanel />);
    fireEvent.click(screen.getByText('The letter'));
    fireEvent.change(screen.getByLabelText(/paid at/i), { target: { value: '1.9.0' } });
    fireEvent.click(screen.getByRole('button', { name: /mark paid/i }));
    await waitFor(() => expect(calls.length).toBeGreaterThan(0));
    const thread = calls[0]?.args?.thread as {
      id: string;
      status: string;
      paid_at: unknown;
      max_gap: number | null;
      notes: string;
    };
    expect(thread.id).toBe('T-1');
    expect(thread.status).toBe('paid');
    expect(thread.paid_at).toEqual({ book: 1, chapter: 9, scene: 0 });
    expect(thread.max_gap).toBe(3);
  });

  it('marks a thread dropped without a payoff field', async () => {
    const { fn, calls } = fakeInvoke(() => emptySnapshot());
    setApi(apiWith(fn));
    render(<LedgerPanel />);
    fireEvent.click(screen.getByText('The letter'));
    fireEvent.click(screen.getByRole('button', { name: /drop thread/i }));
    await waitFor(() => expect(calls.length).toBeGreaterThan(0));
    const thread = calls[0]?.args?.thread as { id: string; status: string; paid_at: unknown };
    expect(thread.id).toBe('T-1');
    expect(thread.status).toBe('dropped');
    expect(thread.paid_at).toBeNull();
  });

  it('refuses an invalid payoff locally and keeps the form input', () => {
    const { fn, calls } = fakeInvoke(() => emptySnapshot());
    setApi(apiWith(fn));
    render(<LedgerPanel />);
    fireEvent.click(screen.getByText('The letter'));
    fireEvent.change(screen.getByLabelText(/paid at/i), { target: { value: '1.1.0' } });
    fireEvent.click(screen.getByRole('button', { name: /mark paid/i }));
    expect(calls.length).toBe(0);
    expect(screen.getByRole('alert').textContent).toMatch(/payoff/i);
    expect((screen.getByLabelText(/paid at/i) as HTMLInputElement).value).toBe('1.1.0');
  });

  it('shows backend errors and keeps failed form input', async () => {
    const { fn, calls } = failingInvoke({ upsert_thread: 'Entity ghost does not exist' });
    setApi(apiWith(fn));
    render(<LedgerPanel />);
    fireEvent.click(screen.getByText('The letter'));
    fireEvent.change(screen.getByLabelText(/edit title/i), { target: { value: 'Renamed by a failing save' } });
    fireEvent.click(screen.getByRole('button', { name: /save thread/i }));
    await waitFor(() => expect(screen.getByRole('alert').textContent).toMatch(/ghost/i));
    expect(calls.length).toBe(1);
    expect((screen.getByLabelText(/edit title/i) as HTMLInputElement).value).toBe('Renamed by a failing save');
  });

  it('shows continuity findings for the selected thread', () => {
    render(<LedgerPanel />);
    fireEvent.click(screen.getByText('The letter'));
    expect(screen.getByText(/has had no tracked marker/i)).toBeTruthy();
    expect(screen.queryByText(/unrelated finding/)).toBeNull();
  });
});


it('shows and preserves an existing payoff when settling an open imported thread without editing the date', async () => {
  const thread = makeThread({ id: 'T-imported', title: 'Imported open thread', status: 'open',
    opened_at: { book: 1, chapter: 2, scene: 0 }, paid_at: { book: 1, chapter: 9, scene: 0 }, notes: 'Keep metadata' });
  useProjectStore.getState().hydrate(emptySnapshot({ threads: [thread] }));
  const { fn, calls } = fakeInvoke(() => emptySnapshot({ threads: [{ ...thread, status: 'paid' }] }));
  setApi(apiWith(fn));
  render(<LedgerPanel />);
  fireEvent.click(screen.getByText('Imported open thread'));
  const displayed = (screen.getByLabelText(/paid at/i) as HTMLInputElement).value;
  fireEvent.click(screen.getByRole('button', { name: /mark paid/i }));
  await waitFor(() => expect(calls).toHaveLength(1));
  expect(calls[0]?.args?.thread).toMatchObject({ id: thread.id, status: 'paid', paid_at: thread.paid_at, notes: thread.notes });
  expect(displayed).toBe('1.9.0');
});


it('reloads a fork-shared thread form when the canonical project changes', () => {
  render(<LedgerPanel />);
  fireEvent.click(screen.getByText('The letter'));
  fireEvent.change(screen.getByLabelText('Edit notes'), { target: { value: 'Old project unsaved form' } });
  const next = emptySnapshot({ threads: [makeThread({ id: 'T-1', title: 'Fork letter', status: 'open',
    opened_at: { book: 2, chapter: 3, scene: 0 }, notes: 'Fork notes', paid_at: { book: 2, chapter: 8, scene: 0 } })] });
  next.project = { ...next.project, path: '/fork-project' };
  act(() => { useProjectStore.getState().hydrate(next); });
  expect((screen.getByLabelText('Edit title') as HTMLInputElement).value).toBe('Fork letter');
  expect((screen.getByLabelText('Edit notes') as HTMLTextAreaElement).value).toBe('Fork notes');
  expect((screen.getByLabelText(/paid at/i) as HTMLInputElement).value).toBe('2.8.0');
});


describe('Ledger promotion form transition', () => {
  it('keeps the promoted selection editable and settleable without selecting another thread', async () => {
    const { fn } = fakeInvoke((_cmd, args) => {
      const current = useProjectStore.getState().snapshot!;
      const thread = args?.thread;
      return { ...current, threads: current.threads.map((old) => old.id === 'T-2' ? thread : old) };
    });
    setApi(apiWith(fn));
    render(<LedgerPanel />);
    fireEvent.click(screen.getByText('Harbour lights'));
    fireEvent.change(screen.getByLabelText(/promote at/i), { target: { value: '2.5.1' } });
    fireEvent.click(screen.getByRole('button', { name: /promote to thread/i }));
    await waitFor(() => expect(screen.getByLabelText(/edit title/i)).toHaveValue('Harbour lights'));
    expect(screen.getByLabelText(/edit opened at/i)).toHaveValue('2.5.1');
    expect(screen.getByLabelText(/edit notes/i)).toHaveValue('maybe a motif');
    expect(screen.getByRole('button', { name: /mark paid/i })).toBeEnabled();
    expect(screen.getByRole('button', { name: /drop thread/i })).toBeEnabled();
  });
});
