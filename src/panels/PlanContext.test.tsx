/**
 * Desk plan context (#100): the covering Author plan summary and its linked
 * threads/facts, read-only — the component never alters prose.
 */
import { render, screen } from '@testing-library/react';
import { describe, expect, it } from 'vitest';
import { PlanContext } from './PlanContext';
import { emptySnapshot, makeFact, makeThread } from '../test/fixtures';
import type { PlanNode, Position } from '@contract/snapshot';

function pos(book: number, chapter: number, scene: number): Position {
  return { book, chapter, scene };
}

const NODE: PlanNode = {
  id: 'BEAT',
  parent: null,
  order: 0,
  label: 'The hangar beat',
  span: [pos(1, 1, 0), pos(1, 1, 3)],
  summary: 'Reveal the sabotage here.',
  synopsis: null,
  synopsis_provenance: null,
  threads: ['T1'],
  facts_to_establish: ['F1'],
  facts_to_plant: ['F2'],
  status: 'planned',
};

const SNAPSHOT = emptySnapshot({
  entities: [{ id: 'E1', kind: 'character', canonical: 'Idris', notes: '' }],
  threads: [makeThread({ id: 'T1', title: 'Repair arc', status: 'open' })],
  facts: [
    makeFact({
      id: 'F1',
      subject: 'E1',
      predicate: 'status',
      object: { literal: 'grounded' },
      true_from: pos(1, 1, 0),
      revealed_at: pos(1, 1, 0),
    }),
    makeFact({
      id: 'F2',
      subject: 'E1',
      predicate: 'flies with',
      object: { entity: 'E1' },
      true_from: pos(1, 1, 0),
      revealed_at: pos(1, 1, 0),
    }),
  ],
  plans: [NODE],
});

describe('PlanContext', () => {
  it('shows the covering node summary and linked threads/facts at Author scope', () => {
    render(<PlanContext snapshot={SNAPSHOT} position={pos(1, 1, 1)} />);
    expect(screen.getByText(/The hangar beat/)).toBeTruthy();
    expect(screen.getByText(/Reveal the sabotage here\./)).toBeTruthy();
    expect(screen.getByText(/Repair arc/)).toBeTruthy();
    expect(screen.getByText(/status: grounded/)).toBeTruthy();
    expect(screen.getByText(/flies with: Idris/)).toBeTruthy();
  });

  it('explains when no plan node covers the scene', () => {
    render(<PlanContext snapshot={SNAPSHOT} position={pos(4, 4, 4)} />);
    expect(screen.getByText(/no plan node covers this scene/i)).toBeTruthy();
  });
});
