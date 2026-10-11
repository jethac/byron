/**
 * Queue reattach link controls (#100, narrow marker-link scope): existing
 * links are visible, kept by default, and only changed by explicit
 * replace/clear choices. Translator-return rows/panel are untouched.
 */
import { fireEvent, render, screen, waitFor } from '@testing-library/react';
import { beforeEach, describe, expect, it } from 'vitest';
import { QueuePanel, REMOVE_LINK, linkSelectValue } from './QueuePanel';
import { useProjectStore } from '../stores/projectStore';
import { setApi } from '../stores/apiHolder';
import { apiWith } from '../lib/ipc';
import { resetProjectStore, emptySnapshot, fakeInvoke, makeReanchorProposal, makeScene } from '../test/fixtures';
import type { ProjectSnapshot } from '@contract/snapshot';

function hydrate(overrides: Partial<ProjectSnapshot> = {}) {
  useProjectStore.getState().hydrate(
    emptySnapshot({
      entities: [{ id: 'E1', kind: 'character', canonical: 'Idris', notes: '' }],
      scenes: [
        makeScene({
          id: 'S1',
          position: { book: 1, chapter: 1, scene: 1 },
          title: 'One',
          text: 'Hangar prose with a secret.',
        }),
      ],
      threads: [
        { id: 'T1', title: 'Repair arc', status: 'open', load_bearing: false, entities: [], notes: '', opened_at: null, paid_at: null, max_gap: null },
        { id: 'T2', title: 'Fuel mystery', status: 'open', load_bearing: false, entities: [], notes: '', opened_at: null, paid_at: null, max_gap: null },
      ],
      facts: [
        {
          id: 'F1',
          subject: 'E1',
          predicate: 'status',
          object: { literal: 'grounded' },
          true_from: { book: 1, chapter: 1, scene: 0 },
          revealed_at: { book: 1, chapter: 1, scene: 0 },
          known_by: [],
          provenance: 'author',
          confidence: 'asserted',
          note: '',
          when: null,
        },
      ],
      ...overrides,
    }),
  );
}

function linkedProposal() {
  const proposal = makeReanchorProposal({ id: 'PR1', sceneId: 'S1', selectedText: 'the letter', note: 'the letter motif' });
  const marker = (proposal.payload as { marker: Record<string, unknown> }).marker;
  marker.thread = 'T1';
  marker.fact = 'F1';
  return proposal;
}

beforeEach(() => {
  resetProjectStore();
});

describe('QueuePanel reattach link controls (#100)', () => {
  it('shows the marker’s existing thread and fact links before reattachment', () => {
    hydrate({ proposals: [linkedProposal()] });
    render(<QueuePanel />);
    expect(screen.getByText(/Linked to thread: Repair arc/)).toBeTruthy();
    expect(screen.getByText(/Linked to fact: status: grounded/)).toBeTruthy();
  });

  it('keeps existing links by default and replaces only an explicitly changed link', async () => {
    const { fn, calls } = fakeInvoke(() => emptySnapshot());
    setApi(apiWith(fn));
    hydrate({ proposals: [linkedProposal()] });
    render(<QueuePanel />);
    fireEvent.change(screen.getByLabelText(/reattach in scene/i), { target: { value: 'S1' } });
    const editor = screen.getByRole('textbox', { name: /reattach selection/i }) as HTMLTextAreaElement;
    editor.setSelectionRange(0, 6);
    fireEvent.click(screen.getByRole('button', { name: /reattach to selection/i }));
    await waitFor(() => expect(calls.some((c) => c.cmd === 'mark_selection')).toBe(true));
    const selection = calls.find((c) => c.cmd === 'mark_selection')?.args?.selection as Record<string, unknown>;
    // Default keep: no replacement, no clear flags.
    expect(selection.thread).toBeNull();
    expect(selection.fact).toBeNull();
    expect(selection.clear_thread).toBeUndefined();
    expect(selection.clear_fact).toBeUndefined();
  });

  it('sends an explicit replacement for a chosen link', async () => {
    const { fn, calls } = fakeInvoke(() => emptySnapshot());
    setApi(apiWith(fn));
    hydrate({ proposals: [linkedProposal()] });
    render(<QueuePanel />);
    fireEvent.change(screen.getByLabelText(/reattach thread link/i), {
      target: { value: linkSelectValue('T2') },
    });
    const editor = screen.getByRole('textbox', { name: /reattach selection/i }) as HTMLTextAreaElement;
    editor.setSelectionRange(0, 6);
    fireEvent.click(screen.getByRole('button', { name: /reattach to selection/i }));
    await waitFor(() => expect(calls.some((c) => c.cmd === 'mark_selection')).toBe(true));
    const selection = calls.find((c) => c.cmd === 'mark_selection')?.args?.selection as Record<string, unknown>;
    expect(selection.thread).toBe('T2');
    expect(selection.fact).toBeNull();
  });

  it('sends an explicit clear for the remove choice and keeps the other link', async () => {
    const { fn, calls } = fakeInvoke(() => emptySnapshot());
    setApi(apiWith(fn));
    hydrate({ proposals: [linkedProposal()] });
    render(<QueuePanel />);
    fireEvent.change(screen.getByLabelText(/reattach fact link/i), {
      target: { value: REMOVE_LINK },
    });
    const editor = screen.getByRole('textbox', { name: /reattach selection/i }) as HTMLTextAreaElement;
    editor.setSelectionRange(0, 6);
    fireEvent.click(screen.getByRole('button', { name: /reattach to selection/i }));
    await waitFor(() => expect(calls.some((c) => c.cmd === 'mark_selection')).toBe(true));
    const selection = calls.find((c) => c.cmd === 'mark_selection')?.args?.selection as Record<string, unknown>;
    expect(selection.fact).toBeNull();
    expect(selection.clear_fact).toBe(true);
    expect(selection.clear_thread).toBeUndefined();
  });

  it('sends a link whose id collides with the old remove sentinel verbatim, never as a clear', async () => {
    const { fn, calls } = fakeInvoke(() => emptySnapshot());
    setApi(apiWith(fn));
    // A validly imported thread/fact id that equals the legacy sentinel:
    // selecting it must replace the link with that exact id.
    hydrate({
      proposals: [linkedProposal()],
      threads: [
        { id: '__clear__', title: 'Colliding thread', status: 'open', load_bearing: false, entities: [], notes: '', opened_at: null, paid_at: null, max_gap: null },
      ],
      facts: [
        {
          id: '__clear__',
          subject: 'E1',
          predicate: 'status',
          object: { literal: 'grounded' },
          true_from: { book: 1, chapter: 1, scene: 0 },
          revealed_at: { book: 1, chapter: 1, scene: 0 },
          known_by: [],
          provenance: 'author',
          confidence: 'asserted',
          note: '',
          when: null,
        },
      ],
    });
    render(<QueuePanel />);
    fireEvent.change(screen.getByLabelText(/reattach thread link/i), { target: { value: 'link:__clear__' } });
    fireEvent.change(screen.getByLabelText(/reattach fact link/i), { target: { value: 'link:__clear__' } });
    const editor = screen.getByRole('textbox', { name: /reattach selection/i }) as HTMLTextAreaElement;
    editor.setSelectionRange(0, 6);
    fireEvent.click(screen.getByRole('button', { name: /reattach to selection/i }));
    await waitFor(() => expect(calls.some((c) => c.cmd === 'mark_selection')).toBe(true));
    const selection = calls.find((c) => c.cmd === 'mark_selection')?.args?.selection as Record<string, unknown>;
    expect(selection.thread).toBe('__clear__');
    expect(selection.fact).toBe('__clear__');
    expect(selection.clear_thread).toBeUndefined();
    expect(selection.clear_fact).toBeUndefined();
  });
});
