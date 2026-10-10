import { fireEvent, render, screen, waitFor } from '@testing-library/react';
import { beforeEach, describe, expect, it } from 'vitest';
import { QueuePanel } from './QueuePanel';
import { MapPanel } from './MapPanel';
import { KitsPanel } from './KitsPanel';
import { ProvidersPanel } from './ProvidersPanel';
import { useProjectStore } from '../stores/projectStore';
import { setApi } from '../stores/apiHolder';
import { apiWith } from '../lib/ipc';
import { resetProjectStore, emptySnapshot, fakeInvoke } from '../test/fixtures';

describe('QueuePanel', () => {
  beforeEach(() => {
    resetProjectStore();
  });

  it('lists findings with severity', () => {
    useProjectStore.getState().hydrate(
      emptySnapshot({
        findings: [
          { id: 'FD1', rule: 'early_reveal', severity: 'error', span: null, position: { book: 1, chapter: 3, scene: 0 }, message: 'Name used before the reader learns it', evidence: [], fix: null, context_sent: null },
          { id: 'FD2', rule: 'dropped_thread', severity: 'warning', span: null, position: { book: 1, chapter: 4, scene: 0 }, message: 'Thread not mentioned for 5 chapters', evidence: [], fix: null, context_sent: null },
        ],
      }),
    );
    render(<QueuePanel />);
    expect(screen.getByText(/Name used before the reader learns it/)).toBeTruthy();
    expect(screen.getByText(/Thread not mentioned for 5 chapters/)).toBeTruthy();
    expect(screen.getByText('error', { selector: '[data-severity]' })).toBeTruthy();
    expect(screen.getByText('warning', { selector: '[data-severity]' })).toBeTruthy();
  });

  it('runs the continuity check on demand', async () => {
    const { fn, calls } = fakeInvoke(() => emptySnapshot());
    setApi(apiWith(fn));
    useProjectStore.getState().hydrate(emptySnapshot());
    render(<QueuePanel />);
    fireEvent.click(screen.getByRole('button', { name: /run check/i }));
    await waitFor(() => expect(calls.length).toBe(1));
    expect(calls[0]?.cmd).toBe('check_series');
  });

  it('explains itself when the store has no findings yet', () => {
    useProjectStore.getState().hydrate(emptySnapshot());
    render(<QueuePanel />);
    expect(screen.getByText(/no findings yet/i)).toBeTruthy();
  });
});

describe('panels with backend-pending operations', () => {
  it('Map renders the plan tree and explains what is pending', () => {
    useProjectStore.getState().hydrate(
      emptySnapshot({
        plans: [
          { id: 'P1', parent: null, order: 0, label: 'Book One', span: [{ book: 1, chapter: 0, scene: 0 }, null], summary: 'An exile returns.', synopsis: null, synopsis_provenance: null, threads: [], facts_to_establish: [], facts_to_plant: [], status: 'planned' },
        ],
      }),
    );
    render(<MapPanel />);
    expect(screen.getAllByText('Book One').length).toBeGreaterThan(0);
    expect(screen.getByText(/An exile returns\./)).toBeTruthy();
    expect(screen.getByText(/manual planning/i)).toBeTruthy();
  });

  it('Kits offers real export and publish format controls', () => {
    useProjectStore.getState().hydrate(emptySnapshot());
    render(<KitsPanel />);
    expect(screen.getByRole('button', { name: /^export kit$/i })).toBeTruthy();
    expect(screen.getByLabelText(/publish format/i)).toBeTruthy();
    expect(screen.queryByText(/pending the formats backend/i)).toBeNull();
  });

  it('Providers explains that assistance is optional and needs configuration', () => {
    useProjectStore.getState().hydrate(emptySnapshot());
    render(<ProvidersPanel />);
    expect(screen.getByText(/no provider configured/i)).toBeTruthy();
    expect(screen.getAllByText(/optional/i).length).toBeGreaterThan(0);
  });
});
