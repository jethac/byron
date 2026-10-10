import { fireEvent, render, screen, waitFor } from '@testing-library/react';
import { beforeEach, describe, expect, it } from 'vitest';
import { MapPanel } from './MapPanel';
import { useProjectStore } from '../stores/projectStore';
import { setApi } from '../stores/apiHolder';
import { apiWith } from '../lib/ipc';
import { resetProjectStore, emptySnapshot, fakeInvoke, makeThread, makeFact } from '../test/fixtures';
import type { Fact, PlanNode, Thread, VoicePhase } from '@contract/snapshot';

const ROOT: PlanNode = {
  id: 'P1',
  parent: null,
  order: 0,
  label: 'Book One',
  span: [{ book: 1, chapter: 0, scene: 0 }, null],
  summary: 'An exile returns.',
  synopsis: null,
  synopsis_provenance: null,
  threads: [],
  facts_to_establish: [],
  facts_to_plant: [],
  status: 'planned',
};

function hydrate(
  plans: PlanNode[] = [],
  phases: VoicePhase[] = [],
  extra: { threads?: Thread[]; facts?: Fact[] } = {},
) {
  useProjectStore.getState().hydrate(
    emptySnapshot({
      entities: [{ id: 'E1', kind: 'character', canonical: 'Idris', notes: '' }],
      plans,
      phases,
      threads: extra.threads ?? [],
      facts: extra.facts ?? [],
    }),
  );
}

beforeEach(() => {
  resetProjectStore();
});

describe('MapPanel plan editing', () => {
  it('renders the plan tree with spans', () => {
    hydrate([ROOT]);
    render(<MapPanel />);
    // The label appears in the tree and as a parent-picker option.
    expect(screen.getAllByText('Book One').length).toBeGreaterThan(0);
    expect(screen.getByText(/An exile returns\./)).toBeTruthy();
    expect(screen.getByText(/open-ended/i)).toBeTruthy();
  });

  it('adds a plan node through upsert_plan with parent and span', async () => {
    const { fn, calls } = fakeInvoke(() => emptySnapshot());
    setApi(apiWith(fn));
    hydrate([ROOT]);
    render(<MapPanel />);
    fireEvent.change(screen.getByLabelText(/plan label/i), { target: { value: 'Arc One' } });
    fireEvent.change(screen.getByLabelText(/plan parent/i), { target: { value: 'P1' } });
    fireEvent.change(screen.getByLabelText(/plan order/i), { target: { value: '1' } });
    fireEvent.change(screen.getByLabelText(/^plan span from/i), { target: { value: '1.1.0' } });
    fireEvent.change(screen.getByLabelText(/plan span until/i), { target: { value: '1.5.0' } });
    fireEvent.change(screen.getByLabelText(/plan summary/i), { target: { value: 'Setup and departure.' } });
    fireEvent.click(screen.getByRole('button', { name: /add plan node/i }));
    await waitFor(() => expect(calls.length).toBe(1));
    expect(calls[0]?.cmd).toBe('upsert_plan');
    const plan = calls[0]?.args?.plan as PlanNode;
    expect(plan.label).toBe('Arc One');
    expect(plan.parent).toBe('P1');
    expect(plan.order).toBe(1);
    expect(plan.span[0]).toEqual({ book: 1, chapter: 1, scene: 0 });
    expect(plan.span[1]).toEqual({ book: 1, chapter: 5, scene: 0 });
    expect(plan.summary).toBe('Setup and departure.');
    expect(plan.status).toBe('planned');
    expect(plan.id).toMatch(/^[0-9ABCDEFGHJKMNPQRSTVWXYZ]{26}$/);
  });

  it('leaves the span open-ended when until is blank', async () => {
    const { fn, calls } = fakeInvoke(() => emptySnapshot());
    setApi(apiWith(fn));
    hydrate();
    render(<MapPanel />);
    fireEvent.change(screen.getByLabelText(/plan label/i), { target: { value: 'Series root' } });
    fireEvent.change(screen.getByLabelText(/^plan span from/i), { target: { value: '1.0.0' } });
    fireEvent.click(screen.getByRole('button', { name: /add plan node/i }));
    await waitFor(() => expect(calls.length).toBe(1));
    const plan = calls[0]?.args?.plan as PlanNode;
    expect(plan.span[1]).toBeNull();
    expect(plan.parent).toBeNull();
  });

  it('edits an existing node keeping its retained id', async () => {
    const { fn, calls } = fakeInvoke(() => emptySnapshot());
    setApi(apiWith(fn));
    hydrate([ROOT]);
    render(<MapPanel />);
    fireEvent.click(screen.getByRole('button', { name: /edit Book One/i }));
    expect((screen.getByLabelText(/plan label/i) as HTMLInputElement).value).toBe('Book One');
    fireEvent.change(screen.getByLabelText(/plan summary/i), { target: { value: 'Revised summary.' } });
    fireEvent.change(screen.getByLabelText(/plan status/i), { target: { value: 'written' } });
    fireEvent.click(screen.getByRole('button', { name: /save plan node/i }));
    await waitFor(() => expect(calls.length).toBe(1));
    const plan = calls[0]?.args?.plan as PlanNode;
    expect(plan.id).toBe('P1');
    expect(plan.summary).toBe('Revised summary.');
    expect(plan.status).toBe('written');
  });

  it('surfaces backend span validation errors verbatim', async () => {
    const { fn } = fakeInvoke(() => {
      throw 'Plan span end must follow its start';
    });
    setApi(apiWith(fn));
    hydrate();
    render(<MapPanel />);
    fireEvent.change(screen.getByLabelText(/plan label/i), { target: { value: 'Bad' } });
    fireEvent.change(screen.getByLabelText(/^plan span from/i), { target: { value: '1.5.0' } });
    fireEvent.change(screen.getByLabelText(/plan span until/i), { target: { value: '1.2.0' } });
    fireEvent.click(screen.getByRole('button', { name: /add plan node/i }));
    const alert = await screen.findByRole('alert');
    expect(alert).toHaveTextContent('Plan span end must follow its start');
  });

  it('keeps synopsis, provenance, thread and fact links when editing a node', async () => {
    const linked: PlanNode = {
      ...ROOT,
      id: 'P2',
      label: 'Arrival',
      span: [{ book: 1, chapter: 2, scene: 0 }, { book: 1, chapter: 6, scene: 0 }],
      synopsis: 'Generated: the exile reaches the harbour.',
      synopsis_provenance: { extracted: { model: 'local-model', chunk: 'C-3' } },
      threads: ['T1', 'T2'],
      facts_to_establish: ['F1'],
      facts_to_plant: ['F2', 'F3'],
    };
    const { fn, calls } = fakeInvoke(() => emptySnapshot());
    setApi(apiWith(fn));
    hydrate([linked]);
    render(<MapPanel />);
    fireEvent.click(screen.getByRole('button', { name: /edit Arrival/i }));
    fireEvent.change(screen.getByLabelText(/plan label/i), { target: { value: 'Arrival at Cael' } });
    fireEvent.click(screen.getByRole('button', { name: /save plan node/i }));
    await waitFor(() => expect(calls.length).toBe(1));
    expect(calls[0]?.cmd).toBe('upsert_plan');
    const plan = calls[0]?.args?.plan as PlanNode;
    // The edited field changed; every unedited field is the original record.
    expect(plan.id).toBe('P2');
    expect(plan.label).toBe('Arrival at Cael');
    expect(plan.summary).toBe('An exile returns.');
    expect(plan.span).toEqual([{ book: 1, chapter: 2, scene: 0 }, { book: 1, chapter: 6, scene: 0 }]);
    expect(plan.synopsis).toBe('Generated: the exile reaches the harbour.');
    expect(plan.synopsis_provenance).toEqual({ extracted: { model: 'local-model', chunk: 'C-3' } });
    expect(plan.threads).toEqual(['T1', 'T2']);
    expect(plan.facts_to_establish).toEqual(['F1']);
    expect(plan.facts_to_plant).toEqual(['F2', 'F3']);
    expect(plan.status).toBe('planned');
  });
});

describe('MapPanel plan links', () => {
  it('attaches explicit thread and fact links through the plan editor', async () => {
    const { fn, calls } = fakeInvoke(() => emptySnapshot());
    setApi(apiWith(fn));
    hydrate(
      [],
      [],
      {
        threads: [makeThread({ id: 'T1', title: 'Repair arc', status: 'bunny' })],
        facts: [
          makeFact({
            id: 'F1',
            subject: 'E1',
            predicate: 'status',
            object: { literal: 'grounded' },
            true_from: { book: 1, chapter: 1, scene: 0 },
            revealed_at: { book: 1, chapter: 1, scene: 0 },
          }),
        ],
      },
    );
    render(<MapPanel />);
    fireEvent.change(screen.getByLabelText(/plan label/i), { target: { value: 'Arc One' } });
    fireEvent.change(screen.getByLabelText(/^plan span from/i), { target: { value: '1.1.0' } });
    fireEvent.click(screen.getByRole('checkbox', { name: /repair arc/i }));
    const factBoxes = screen.getAllByRole('checkbox', { name: /status: grounded/i });
    fireEvent.click(factBoxes[0]!);
    fireEvent.click(factBoxes[1]!);
    fireEvent.click(screen.getByRole('button', { name: /add plan node/i }));
    await waitFor(() => expect(calls.length).toBe(1));
    expect(calls[0]?.cmd).toBe('upsert_plan');
    const plan = calls[0]?.args?.plan as PlanNode;
    expect(plan.threads).toEqual(['T1']);
    expect(plan.facts_to_establish).toEqual(['F1']);
    expect(plan.facts_to_plant).toEqual(['F1']);
  });

  it('shows linked threads and facts in the plan tree', () => {
    hydrate(
      [
        {
          ...ROOT,
          threads: ['T1'],
          facts_to_establish: ['F1'],
        },
      ],
      [],
      {
        threads: [makeThread({ id: 'T1', title: 'Repair arc', status: 'bunny' })],
        facts: [
          makeFact({
            id: 'F1',
            subject: 'E1',
            predicate: 'status',
            object: { literal: 'grounded' },
            true_from: { book: 1, chapter: 1, scene: 0 },
            revealed_at: { book: 1, chapter: 1, scene: 0 },
          }),
        ],
      },
    );
    render(<MapPanel />);
    // Links appear in the tree (and as editor choices).
    expect(screen.getAllByText(/Repair arc/).length).toBeGreaterThan(0);
    expect(screen.getAllByText(/status: grounded/).length).toBeGreaterThan(0);
  });
});

describe('MapPanel voice phases', () => {
  it('adds a voice phase with an explicit range', async () => {
    const { fn, calls } = fakeInvoke(() => emptySnapshot());
    setApi(apiWith(fn));
    hydrate();
    render(<MapPanel />);
    fireEvent.change(screen.getByLabelText(/voice entity/i), { target: { value: 'E1' } });
    fireEvent.change(screen.getByLabelText(/voice label/i), { target: { value: 'as Duke' } });
    fireEvent.change(screen.getByLabelText(/voice from/i), { target: { value: '1.2.0' } });
    fireEvent.change(screen.getByLabelText(/voice until/i), { target: { value: '1.9.0' } });
    fireEvent.change(screen.getByLabelText(/voice style notes/i), { target: { value: 'cold, formal' } });
    fireEvent.click(screen.getByRole('button', { name: /add voice phase/i }));
    await waitFor(() => expect(calls.length).toBe(1));
    expect(calls[0]?.cmd).toBe('upsert_phase');
    const phase = calls[0]?.args?.phase as VoicePhase;
    expect(phase.entity).toBe('E1');
    expect(phase.label).toBe('as Duke');
    expect(phase.from).toEqual({ book: 1, chapter: 2, scene: 0 });
    expect(phase.until).toEqual({ book: 1, chapter: 9, scene: 0 });
    expect(phase.card).toEqual({ style: 'cold, formal' });
    expect(phase.examples_from_prose).toBe(false);
    expect(phase.id).toMatch(/^[0-9ABCDEFGHJKMNPQRSTVWXYZ]{26}$/);
  });

  it('lists existing phases with their ranges', () => {
    hydrate([], [
      { id: 'PH1', entity: 'E1', label: 'as Duke', from: { book: 1, chapter: 2, scene: 0 }, until: { book: 1, chapter: 9, scene: 0 }, card: {}, examples_from_prose: false },
    ]);
    render(<MapPanel />);
    expect(screen.getByText(/as Duke/)).toBeTruthy();
    expect(screen.getByText(/1\.2\.0 → 1\.9\.0/)).toBeTruthy();
  });

  it('reports a failed phase upsert without clearing the form', async () => {
    const { fn } = fakeInvoke(() => {
      throw 'Voice phase end must follow its start';
    });
    setApi(apiWith(fn));
    hydrate();
    render(<MapPanel />);
    fireEvent.change(screen.getByLabelText(/voice entity/i), { target: { value: 'E1' } });
    fireEvent.change(screen.getByLabelText(/voice label/i), { target: { value: 'backwards' } });
    fireEvent.change(screen.getByLabelText(/voice from/i), { target: { value: '1.9.0' } });
    fireEvent.change(screen.getByLabelText(/voice until/i), { target: { value: '1.2.0' } });
    fireEvent.click(screen.getByRole('button', { name: /add voice phase/i }));
    const alert = await screen.findByRole('alert');
    expect(alert).toHaveTextContent('Voice phase end must follow its start');
    expect((screen.getByLabelText(/voice label/i) as HTMLInputElement).value).toBe('backwards');
  });
});
