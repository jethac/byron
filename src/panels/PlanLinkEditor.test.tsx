/**
 * Explicit link choices for plan nodes (#100): toggling a thread or fact
 * checkbox is the only way links change, and untouched links survive.
 */
import { fireEvent, render, screen } from '@testing-library/react';
import { describe, expect, it } from 'vitest';
import { PlanLinkEditor } from './PlanLinkEditor';
import { emptySnapshot, makeFact, makeThread } from '../test/fixtures';
import type { FactId, ThreadId } from '@contract/snapshot';

const SNAPSHOT = emptySnapshot({
  entities: [{ id: 'E1', kind: 'character', canonical: 'Idris', notes: '' }],
  threads: [
    makeThread({ id: 'T1', title: 'Repair arc', status: 'open' }),
    makeThread({ id: 'T2', title: 'Fuel mystery', status: 'bunny' }),
  ],
  facts: [
    makeFact({
      id: 'F1',
      subject: 'E1',
      predicate: 'status',
      object: { literal: 'grounded' },
      true_from: { book: 1, chapter: 1, scene: 0 },
      revealed_at: { book: 1, chapter: 1, scene: 0 },
    }),
    makeFact({
      id: 'F2',
      subject: 'E1',
      predicate: 'flies with',
      object: { entity: 'E1' },
      true_from: { book: 1, chapter: 1, scene: 0 },
      revealed_at: { book: 1, chapter: 1, scene: 0 },
    }),
  ],
});

describe('PlanLinkEditor', () => {
  it('offers explicit checkboxes for threads, facts to establish and facts to plant', () => {
    const changes: { threads: ThreadId[]; factsToEstablish: FactId[]; factsToPlant: FactId[] }[] = [];
    render(
      <PlanLinkEditor
        snapshot={SNAPSHOT}
        selected={{ threads: [], factsToEstablish: [], factsToPlant: [] }}
        onChange={(next) => changes.push(next)}
      />,
    );
    expect(screen.getAllByRole('checkbox', { name: /repair arc/i }).length).toBe(1);
    expect(screen.getAllByRole('checkbox', { name: /fuel mystery/i }).length).toBe(1);
    // Both fact groups offer the same explicit choices.
    expect(screen.getAllByRole('checkbox', { name: /status: grounded/i }).length).toBe(2);
    expect(screen.getAllByRole('checkbox', { name: /flies with: Idris/i }).length).toBe(2);

    fireEvent.click(screen.getByRole('checkbox', { name: /repair arc/i }));
    expect(changes[0]).toEqual({ threads: ['T1'], factsToEstablish: [], factsToPlant: [] });
  });

  it('reflects current links as checked and untoggles them', () => {
    const changes: { threads: ThreadId[]; factsToEstablish: FactId[]; factsToPlant: FactId[] }[] = [];
    render(
      <PlanLinkEditor
        snapshot={SNAPSHOT}
        selected={{ threads: ['T2'], factsToEstablish: ['F1'], factsToPlant: [] }}
        onChange={(next) => changes.push(next)}
      />,
    );
    expect(
      (screen.getByRole('checkbox', { name: /fuel mystery/i }) as HTMLInputElement).checked,
    ).toBe(true);
    expect(
      (screen.getAllByRole('checkbox', { name: /status: grounded/i })[0] as HTMLInputElement)
        .checked,
    ).toBe(true);
    const boxes = screen.getAllByRole('checkbox', { name: /status: grounded/i });
    fireEvent.click(boxes[0]!);
    expect(changes[0]).toEqual({ threads: ['T2'], factsToEstablish: [], factsToPlant: [] });
  });

  it('keeps links that are not present in the project verbatim', () => {
    render(
      <PlanLinkEditor
        snapshot={SNAPSHOT}
        selected={{ threads: ['T-ARCHIVED'], factsToEstablish: ['F-GONE'], factsToPlant: [] }}
        onChange={() => undefined}
      />,
    );
    expect(screen.getByText(/T-ARCHIVED/i)).toBeTruthy();
    expect(screen.getByText(/F-GONE/i)).toBeTruthy();
  });
});
