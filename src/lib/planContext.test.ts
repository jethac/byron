/**
 * Pure plan-context queries (#100): which plan nodes cover a scene
 * position, and how linked threads/facts read back to the author.
 */
import { describe, expect, it } from 'vitest';
import type { PlanNode, Position, ProjectSnapshot } from '@contract/snapshot';
import {
  coveringPlanNodes,
  factLabel,
  planLinkSummary,
  threadLabel,
} from './planContext';
import { emptySnapshot, makeFact, makeThread } from '../test/fixtures';

function pos(book: number, chapter: number, scene: number): Position {
  return { book, chapter, scene };
}

function node(partial: Partial<PlanNode> & Pick<PlanNode, 'id' | 'span'>): PlanNode {
  return {
    parent: null,
    order: 0,
    label: partial.id,
    summary: '',
    synopsis: null,
    synopsis_provenance: null,
    threads: [],
    facts_to_establish: [],
    facts_to_plant: [],
    status: 'planned',
    ...partial,
  };
}

const ARC = node({
  id: 'ARC',
  label: 'Book One',
  span: [pos(1, 1, 0), pos(1, 3, 0)],
  summary: 'Setup and departure.',
  threads: ['T1'],
  facts_to_plant: ['F1'],
});

const SCENE_NODE = node({
  id: 'BEAT',
  label: 'The hangar beat',
  span: [pos(1, 1, 1), pos(1, 1, 3)],
  summary: 'Reveal the sabotage here.',
  threads: ['T1'],
  facts_to_establish: ['F1'],
  facts_to_plant: ['F2'],
});

describe('coveringPlanNodes', () => {
  it('returns nodes whose span covers the scene position, innermost first', () => {
    const covered = coveringPlanNodes([ARC, SCENE_NODE], pos(1, 1, 2));
    expect(covered.map((n) => n.id)).toEqual(['BEAT', 'ARC']);
  });

  it('excludes nodes that start after or end at the position', () => {
    expect(coveringPlanNodes([SCENE_NODE], pos(1, 1, 1)).map((n) => n.id)).toEqual(['BEAT']);
    expect(coveringPlanNodes([SCENE_NODE], pos(1, 1, 3))).toEqual([]);
    expect(coveringPlanNodes([SCENE_NODE], pos(1, 1, 0))).toEqual([]);
  });

  it('treats an open-ended span as covering everything after its start', () => {
    const open = node({ id: 'ROOT', label: 'Root', span: [pos(1, 0, 0), null] });
    expect(coveringPlanNodes([open], pos(9, 9, 9)).map((n) => n.id)).toEqual(['ROOT']);
  });

  it('breaks equal-span ties by greatest id first, matching the checker', () => {
    const a = node({ id: 'A', label: 'Tie A', span: [pos(1, 1, 1), pos(1, 1, 3)] });
    const b = node({ id: 'B', label: 'Tie B', span: [pos(1, 1, 1), pos(1, 1, 3)] });
    expect(coveringPlanNodes([a, b], pos(1, 1, 2)).map((n) => n.id)).toEqual(['B', 'A']);
  });
});

describe('link labels', () => {
  const snapshot: ProjectSnapshot = emptySnapshot({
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
  });

  it('resolves thread titles and flags missing choices', () => {
    expect(threadLabel(snapshot, 'T1')).toBe('Repair arc');
    expect(threadLabel(snapshot, 'GONE')).toBe('GONE (not in project)');
  });

  it('renders facts as predicate plus object', () => {
    expect(factLabel(snapshot, 'F1')).toBe('status: grounded');
    expect(factLabel(snapshot, 'F2')).toBe('flies with: Idris');
    expect(factLabel(snapshot, 'GONE')).toBe('GONE (not in project)');
  });

  it('summarises the links of a plan node', () => {
    const summary = planLinkSummary(snapshot, SCENE_NODE);
    expect(summary.threads).toEqual(['Repair arc']);
    expect(summary.factsToEstablish).toEqual(['status: grounded']);
    expect(summary.factsToPlant).toEqual(['flies with: Idris']);
  });
});
