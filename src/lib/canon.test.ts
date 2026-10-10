import { describe, expect, it } from 'vitest';
import {
  aliasInForce,
  aliasesAt,
  entityLabelAt,
  factLine,
  factsAbout,
  factsAt,
  positionFromInput,
  provenanceLine,
} from './canon';
import { emptySnapshot, makeAlias, makeEntity, makeFact } from '../test/fixtures';
import type { ProjectSnapshot } from '../types/snapshot';

function canonSnapshot(): ProjectSnapshot {
  const mara = makeEntity({ id: 'E-mara', canonical: 'Mara Vey' });
  const idris = makeEntity({ id: 'E-idris', canonical: 'Idris' });
  const aliases = [
    makeAlias({ id: 'A-1', entity: 'E-mara', name: 'the stranger', known_from: { book: 1, chapter: 1, scene: 0 } }),
    makeAlias({ id: 'A-2', entity: 'E-mara', name: 'Mara', known_from: { book: 1, chapter: 4, scene: 0 } }),
    makeAlias({ id: 'A-3', entity: 'E-idris', name: 'the courier', known_from: { book: 1, chapter: 2, scene: 0 }, known_until: { book: 1, chapter: 9, scene: 0 } }),
  ];
  const facts = [
    makeFact({ id: 'F-1', subject: 'E-mara', predicate: 'travels_with', object: { entity: 'E-idris' }, true_from: { book: 1, chapter: 3, scene: 0 }, revealed_at: { book: 1, chapter: 5, scene: 0 } }),
    makeFact({ id: 'F-2', subject: 'E-mara', predicate: 'born_in', object: { literal: 'Cael Harbour' }, true_from: { book: 1, chapter: 1, scene: 0 }, revealed_at: { book: 1, chapter: 8, scene: 1 } }),
    makeFact({ id: 'F-3', subject: 'E-idris', predicate: 'carries', object: { literal: 'the letter' }, true_from: { book: 1, chapter: 2, scene: 0 }, revealed_at: { book: 1, chapter: 2, scene: 0 }, provenance: { extracted: { model: 'm1', chunk: null } } }),
  ];
  return emptySnapshot({ entities: [mara, idris], aliases, facts });
}

describe('factsAt (reader-position preview)', () => {
  it('shows everything at Author scope (no upto)', () => {
    expect(factsAt(canonSnapshot(), null)).toHaveLength(3);
  });

  it('hides facts revealed after the preview position', () => {
    const s = canonSnapshot();
    const early = factsAt(s, { book: 1, chapter: 4, scene: 0 });
    expect(early.map((f) => f.id)).toEqual(['F-3']);
    const mid = factsAt(s, { book: 1, chapter: 5, scene: 0 });
    expect(mid.map((f) => f.id)).toEqual(['F-1', 'F-3']);
  });

  it('excludes proposed facts from reader previews but shows them to the author', () => {
    // Mirrors byron-core Scope::where_for(Facts): non-Author scopes never
    // see Confidence::Proposed, revealed or not.
    const s = canonSnapshot();
    s.facts.push(
      makeFact({
        id: 'F-4',
        subject: 'E-idris',
        predicate: 'hides_in',
        object: { literal: 'the vaults' },
        true_from: { book: 1, chapter: 2, scene: 0 },
        revealed_at: { book: 1, chapter: 1, scene: 0 },
        confidence: 'proposed',
      }),
    );
    const reader = factsAt(s, { book: 1, chapter: 6, scene: 0 });
    expect(reader.map((f) => f.id)).not.toContain('F-4');
    expect(reader.map((f) => f.id)).toEqual(['F-1', 'F-3']);
    // Disputed and asserted stay visible once revealed — only proposed hides.
    s.facts.push(
      makeFact({
        id: 'F-5',
        subject: 'E-idris',
        predicate: 'doubts',
        object: { literal: 'the letter' },
        true_from: { book: 1, chapter: 2, scene: 0 },
        revealed_at: { book: 1, chapter: 2, scene: 0 },
        confidence: 'disputed',
      }),
    );
    expect(factsAt(s, { book: 1, chapter: 6, scene: 0 }).map((f) => f.id)).toContain('F-5');
    expect(factsAt(s, null).map((f) => f.id)).toContain('F-4');
  });

  it('factsAbout inherits the proposed exclusion in previews', () => {
    const s = canonSnapshot();
    s.facts.push(
      makeFact({
        id: 'F-4',
        subject: 'E-mara',
        predicate: 'hides_in',
        object: { literal: 'the vaults' },
        true_from: { book: 1, chapter: 1, scene: 0 },
        revealed_at: { book: 1, chapter: 1, scene: 0 },
        confidence: 'proposed',
      }),
    );
    expect(factsAbout(s, 'E-mara', { book: 1, chapter: 9, scene: 0 }).map((f) => f.id)).toEqual([
      'F-1',
      'F-2',
    ]);
    expect(factsAbout(s, 'E-mara', null)).toHaveLength(3);
  });
});

describe('aliasesAt / aliasInForce', () => {
  it('keeps only aliases known by the preview position', () => {
    const s = canonSnapshot();
    expect(aliasesAt(s, { book: 1, chapter: 3, scene: 0 }).map((a) => a.name)).toEqual([
      'the stranger',
      'the courier',
    ]);
  });

  it('drops expired aliases', () => {
    const s = canonSnapshot();
    expect(aliasesAt(s, { book: 1, chapter: 10, scene: 0 }).map((a) => a.name)).toEqual([
      'the stranger',
      'Mara',
    ]);
  });

  it('picks the greatest non-expired alias as in force', () => {
    const s = canonSnapshot();
    expect(aliasInForce(s, 'E-mara', { book: 1, chapter: 3, scene: 0 })?.name).toBe('the stranger');
    expect(aliasInForce(s, 'E-mara', { book: 1, chapter: 4, scene: 0 })?.name).toBe('Mara');
    expect(aliasInForce(s, 'E-idris', { book: 1, chapter: 10, scene: 0 })).toBeNull();
  });
});

describe('entityLabelAt (reveal gate)', () => {
  it('uses the canonical name at Author scope', () => {
    const s = canonSnapshot();
    const mara = s.entities[0]!;
    expect(entityLabelAt(s, mara, null)).toBe('Mara Vey');
  });

  it('uses the in-force alias at reader scope', () => {
    const s = canonSnapshot();
    const mara = s.entities[0]!;
    expect(entityLabelAt(s, mara, { book: 1, chapter: 4, scene: 0 })).toBe('Mara');
  });

  it('genericises by kind when no alias is known', () => {
    const s = canonSnapshot();
    const idris = s.entities[1]!;
    expect(entityLabelAt(s, idris, { book: 1, chapter: 1, scene: 0 })).toBe('a stranger');
  });
});

describe('factLine', () => {
  it('renders reader-gated labels', () => {
    const s = canonSnapshot();
    const f1 = s.facts.find((f) => f.id === 'F-1')!;
    // At 1.1.0 the reader knows Mara as "the stranger" and has no name yet
    // for Idris, who genericises.
    expect(factLine(s, f1, { book: 1, chapter: 1, scene: 0 })).toBe(
      'the stranger travels_with a stranger',
    );
    // At 1.2.0 the courier's name is known; at Author scope everything shows.
    expect(factLine(s, f1, { book: 1, chapter: 2, scene: 0 })).toBe(
      'the stranger travels_with the courier',
    );
    expect(factLine(s, f1, null)).toBe('Mara Vey travels_with Idris');
  });
});

describe('factsAbout', () => {
  it('filters by subject and position', () => {
    const s = canonSnapshot();
    expect(factsAbout(s, 'E-mara', { book: 1, chapter: 8, scene: 1 })).toHaveLength(2);
    expect(factsAbout(s, 'E-mara', { book: 1, chapter: 4, scene: 0 })).toHaveLength(0);
  });
});

describe('provenanceLine', () => {
  it('describes each provenance shape', () => {
    expect(provenanceLine(makeFact({ id: 'F', subject: 'S', predicate: 'p', object: { literal: 'x' }, true_from: { book: 1, chapter: 1, scene: 0 }, revealed_at: { book: 1, chapter: 1, scene: 0 }, provenance: 'author' }))).toBe('authored');
    expect(provenanceLine(makeFact({ id: 'F', subject: 'S', predicate: 'p', object: { literal: 'x' }, true_from: { book: 1, chapter: 1, scene: 0 }, revealed_at: { book: 1, chapter: 1, scene: 0 }, provenance: { extracted: { model: 'llama', chunk: null } } }))).toBe('extracted by llama');
    expect(provenanceLine(makeFact({ id: 'F', subject: 'S', predicate: 'p', object: { literal: 'x' }, true_from: { book: 1, chapter: 1, scene: 0 }, revealed_at: { book: 1, chapter: 1, scene: 0 }, provenance: { imported: { source: 'lorebook.json' } } }))).toBe('imported from lorebook.json');
  });
});

describe('positionFromInput', () => {
  it('parses integer triples', () => {
    expect(positionFromInput('1', '40', '2')).toEqual({ book: 1, chapter: 40, scene: 2 });
  });
  it('rejects non-integers and negatives', () => {
    expect(positionFromInput('a', '1', '2')).toBeNull();
    expect(positionFromInput('-1', '1', '2')).toBeNull();
    expect(positionFromInput('1.5', '1', '2')).toBeNull();
  });
});
