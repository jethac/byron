/**
 * DivergenceReview behavior (issue #95): Author-only reference/fix-it
 * comparison with explicit decision recording. Uses an injected divergence
 * API; every claim is about what the component sends and renders.
 */
import { fireEvent, render, screen, waitFor } from '@testing-library/react';
import { beforeEach, describe, expect, it } from 'vitest';
import { DivergenceReview } from './DivergenceReview';
import { useProjectStore } from '../stores/projectStore';
import { resetDivergenceStore } from '../stores/divergenceStore';
import { resetDivergenceApi, setDivergenceApi } from '../lib/divergenceApi';
import { DivergenceApi } from '../lib/divergenceApi';
import type { DivergenceReport, DivergenceRow } from '../lib/divergenceApi';
import type { Fact } from '@contract/snapshot';
import { emptySnapshot, fakeInvoke } from '../test/fixtures';

const WORKING_PATH = '/tmp/fixit.byron';
const SOURCE_PATH = '/tmp/reference.byron';

function row(overrides: Partial<DivergenceRow> & Pick<DivergenceRow, 'fact_id' | 'kind'>): DivergenceRow {
  return {
    source: null,
    working: null,
    source_version: null,
    working_version: null,
    decision: null,
    ...overrides,
  };
}

function report(rows: DivergenceRow[], overrides: Partial<DivergenceReport> = {}): DivergenceReport {
  return {
    working_path: WORKING_PATH,
    source_path: SOURCE_PATH,
    source_title: 'Reference Canon',
    compared_at: '2026-10-11 08:00:00',
    rows,
    ...overrides,
  };
}

function sideFact(literal: string): Fact {
  return {
    id: 'fact-status',
    subject: 'pilot',
    predicate: 'status',
    object: { literal },
    true_from: { book: 1, chapter: 1, scene: 0 },
    true_until: null,
    revealed_at: { book: 1, chapter: 1, scene: 0 },
    known_by: [],
    provenance: { imported: { source: 'Reference transcript' } },
    confidence: 'asserted',
    note: '',
    when: null,
  };
}

const changedRow = row({
  fact_id: 'fact-status',
  kind: 'changed',
  source: sideFact('missing'),
  working: sideFact('rescued'),
  source_version: { id: 'fact-status', note: '' },
  working_version: { id: 'fact-status', note: 'rescued' },
});

function hydrateFixit() {
  useProjectStore.getState().hydrate(
    emptySnapshot({
      project: {
        path: WORKING_PATH,
        title: 'Fix-it',
        kind: 'fix_it',
        source_path: SOURCE_PATH,
      },
    }),
  );
}

function hydrateOriginal() {
  useProjectStore.getState().hydrate(
    emptySnapshot({
      project: { path: '/tmp/original.byron', title: 'Original', kind: 'original', source_path: null },
    }),
  );
}

beforeEach(() => {
  resetDivergenceApi();
  resetDivergenceStore();
  useProjectStore.setState({
    project: null,
    snapshot: null,
    status: 'idle',
    error: null,
    mutating: false,
  });
});

describe('DivergenceReview', () => {
  it('explains that only fix-it forks track a reference source', () => {
    hydrateOriginal();
    render(<DivergenceReview />);
    expect(screen.getByText(/only fix-it forks track a reference source/i)).toBeTruthy();
    expect(screen.queryByRole('button', { name: /compare with reference/i })).toBeNull();
  });

  it('compares through compare_divergences and labels reference vs fix-it sides', async () => {
    const { fn, calls } = fakeInvoke(() =>
      report([
        row({
          fact_id: 'fact-status',
          kind: 'changed',
          source: sideFact('missing'),
          working: sideFact('rescued'),
          source_version: { id: 'fact-status' },
          working_version: { id: 'fact-status', note: 'rescued' },
        }),
        row({ fact_id: 'fact-ship', kind: 'unchanged' }),
      ]),
    );
    setDivergenceApi(new DivergenceApi(fn));
    hydrateFixit();
    render(<DivergenceReview />);
    fireEvent.click(screen.getByRole('button', { name: /compare with reference/i }));
    await waitFor(() => expect(calls[0]?.cmd).toBe('compare_divergences'));
    // Header labels: reference source and working fix-it project.
    expect(screen.getByText('Reference (source)')).toBeTruthy();
    expect(screen.getByText('Fix-it (working)')).toBeTruthy();
    // The compared fact id is listed; sides are labeled.
    expect(screen.getAllByText(/fact-status/).length).toBeGreaterThan(0);
    expect(screen.getAllByText('Reference').length).toBeGreaterThan(0);
    expect(screen.getAllByText('Fix-it').length).toBeGreaterThan(0);
  });

  it('records an intentional decision with the exact row versions and working path', async () => {
    const recorded = report([
      row({
        fact_id: 'fact-status',
        kind: 'changed',
        source_version: { id: 'fact-status' },
        working_version: { id: 'fact-status', note: 'rescued' },
        decision: {
          id: 'divergence:fact-status',
          status: 'accepted',
          stale: false,
          reason: 'Intentional rescue arc.',
          recorded_at: '2026-10-11 08:05:00',
          source_version: { id: 'fact-status' },
          working_version: { id: 'fact-status', note: 'rescued' },
        },
      }),
    ]);
    const responses: unknown[] = [report([changedRow]), recorded];
    let n = 0;
    const { fn, calls } = fakeInvoke(() => responses[n++] ?? recorded);
    setDivergenceApi(new DivergenceApi(fn));
    hydrateFixit();
    render(<DivergenceReview />);
    fireEvent.click(screen.getByRole('button', { name: /compare with reference/i }));
    await screen.findAllByText(/fact-status/);
    fireEvent.change(screen.getByLabelText(/decision reason for fact-status/i), {
      target: { value: 'Intentional rescue arc.' },
    });
    fireEvent.click(screen.getByRole('button', { name: /record as intentional/i }));
    await waitFor(() => expect(calls[1]?.cmd).toBe('record_divergence_decision'));
    const args = calls[1]?.args as { decision: Record<string, unknown> };
    expect(args.decision).toEqual({
      fact_id: 'fact-status',
      status: 'accepted',
      reason: 'Intentional rescue arc.',
      source_version: { id: 'fact-status', note: '' },
      working_version: { id: 'fact-status', note: 'rescued' },
      working_path: WORKING_PATH,
    });
    // The fresh report shows the decision with its reason.
    await screen.findByText('Decision: intentional');
    expect(screen.getAllByText(/Intentional rescue arc\./).length).toBeGreaterThan(0);
  });

  it('shows a recorded decision as stale when the compared versions drifted', async () => {
    const { fn } = fakeInvoke(() =>
      report([
        row({
          fact_id: 'fact-status',
          kind: 'changed',
          source_version: { id: 'fact-status', note: 'moved on' },
          working_version: { id: 'fact-status', note: 'rescued' },
          decision: {
            id: 'divergence:fact-status',
            status: 'accepted',
            stale: true,
            reason: 'Old reason.',
            recorded_at: '2026-10-11 08:05:00',
            source_version: { id: 'fact-status' },
            working_version: { id: 'fact-status', note: 'rescued' },
          },
        }),
      ]),
    );
    setDivergenceApi(new DivergenceApi(fn));
    hydrateFixit();
    render(<DivergenceReview />);
    fireEvent.click(screen.getByRole('button', { name: /compare with reference/i }));
    await screen.findByText(/stale/i);
    expect(screen.getByText(/old reason\./i)).toBeTruthy();
  });

  it('surfaces a failed comparison as an alert and keeps any earlier report', async () => {
    let fail = false;
    const { fn } = fakeInvoke(() => {
      if (fail) throw 'Reference source /tmp/reference.byron is missing or moved.';
      return report([changedRow]);
    });
    setDivergenceApi(new DivergenceApi(fn));
    hydrateFixit();
    render(<DivergenceReview />);
    fireEvent.click(screen.getByRole('button', { name: /compare with reference/i }));
    await screen.findAllByText(/fact-status/);

    fail = true;
    fireEvent.click(screen.getByRole('button', { name: /compare with reference/i }));
    const alert = await screen.findByRole('alert');
    expect(alert).toHaveTextContent(/missing or moved/);
    // The earlier report stays visible.
    expect(screen.getAllByText(/fact-status/).length).toBeGreaterThan(0);
  });

  it('refuses to record without a written reason', async () => {
    const { fn, calls } = fakeInvoke(() => report([changedRow]));
    setDivergenceApi(new DivergenceApi(fn));
    hydrateFixit();
    render(<DivergenceReview />);
    fireEvent.click(screen.getByRole('button', { name: /compare with reference/i }));
    await screen.findAllByText(/fact-status/);
    const button = screen.getByRole('button', {
      name: /record as intentional/i,
    }) as HTMLButtonElement;
    expect(button.disabled).toBe(true);
    fireEvent.click(button);
    await waitFor(() => expect(calls.length).toBe(1)); // only compare ran
  });
});
