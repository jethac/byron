import { fireEvent, render, screen, waitFor } from '@testing-library/react';
import { beforeEach, describe, expect, it } from 'vitest';
import { LedgerPanel } from './LedgerPanel';
import { useProjectStore } from '../stores/projectStore';
import { setApi } from '../stores/apiHolder';
import { apiWith } from '../lib/ipc';
import { resetProjectStore, emptySnapshot, fakeInvoke, makeThread } from '../test/fixtures';

function hydrate() {
  useProjectStore.getState().hydrate(
    emptySnapshot({
      threads: [
        makeThread({ id: 'T-1', title: 'The letter', status: 'open', opened_at: { book: 1, chapter: 2, scene: 0 }, max_gap: 3, load_bearing: true }),
        makeThread({ id: 'T-2', title: 'Harbour lights', status: 'bunny', notes: 'maybe a motif' }),
        makeThread({ id: 'T-3', title: 'Old debt', status: 'paid', paid_at: { book: 1, chapter: 9, scene: 0 } }),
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
    expect(screen.getByText(/opened at 1\.2\.0/i)).toBeTruthy();
    expect(screen.getByText(/load-bearing/i)).toBeTruthy();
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

  it('promotes a bunny to an open thread at a position', async () => {
    const { fn, calls } = fakeInvoke(() => emptySnapshot());
    setApi(apiWith(fn));
    render(<LedgerPanel />);
    fireEvent.click(screen.getByText('Harbour lights'));
    fireEvent.change(screen.getByLabelText(/promote at chapter/i), { target: { value: '5' } });
    fireEvent.click(screen.getByRole('button', { name: /promote to thread/i }));
    await waitFor(() => expect(calls.length).toBeGreaterThan(0));
    expect(calls[0]?.cmd).toBe('upsert_thread');
    const thread = calls[0]?.args?.thread as { status: string; opened_at: { chapter: number } };
    expect(thread.status).toBe('open');
    expect(thread.opened_at).toEqual({ book: 1, chapter: 5, scene: 0 });
  });
});
