/**
 * Pure canon queries used by the Canon panel, including the reader-position
 * preview: the same reveal-gate rules the export applies, made visible.
 */
import type {
  Alias,
  Entity,
  EntityId,
  Fact,
  Position,
  ProjectSnapshot,
} from '@contract/snapshot';
import { comparePositions, positionLabel, positionWithin } from '@contract/snapshot';

/**
 * Facts visible at `upto`. At Author scope (`upto === null`) everything
 * shows; a reader-position preview applies the same gate the export does —
 * revealed by `upto` and never `Confidence::Proposed`, which non-Author
 * scopes never see (byron-core `Scope::where_for(Facts)`, TDD §6.2). True
 * windows are not reinterpreted here: historically revealed facts stay in
 * the reader's canon.
 */
export function factsAt(snapshot: ProjectSnapshot, upto: Position | null): Fact[] {
  if (!upto) return [...snapshot.facts];
  return snapshot.facts.filter(
    (f) => f.confidence !== 'proposed' && positionWithin(f.revealed_at, upto),
  );
}

/** Aliases the reader knows at `upto`, in reveal order. */
export function aliasesAt(snapshot: ProjectSnapshot, upto: Position): Alias[] {
  return snapshot.aliases
    .filter((a) => positionWithin(a.known_from, upto))
    .filter((a) => !a.known_until || comparePositions(a.known_until, upto) > 0)
    .sort((a, b) => comparePositions(a.known_from, b.known_from));
}

/** The alias in force at `upto`: greatest known_from that is not expired. */
export function aliasInForce(
  snapshot: ProjectSnapshot,
  entity: EntityId,
  upto: Position,
): Alias | null {
  const known = aliasesAt(snapshot, upto).filter((a) => a.entity === entity);
  if (known.length === 0) return null;
  return known[known.length - 1] ?? null;
}

/**
 * Reader-visible label for an entity at `upto`. When no alias is known yet
 * the entity genericises by kind, per the reveal gate ("a stranger").
 */
export function entityLabelAt(
  snapshot: ProjectSnapshot,
  entity: Entity,
  upto: Position | null,
): string {
  if (!upto) return entity.canonical;
  const alias = aliasInForce(snapshot, entity.id, upto);
  if (alias) return alias.name;
  return genericFor(entity.kind);
}

export function genericFor(kind: Entity['kind']): string {
  switch (kind) {
    case 'character':
      return 'a stranger';
    case 'place':
      return 'a place';
    case 'object':
      return 'an object';
    case 'faction':
      return 'a faction';
    case 'concept':
      return 'a notion';
    case 'rule':
      return 'a rule';
  }
}

/** Facts about `entity` revealed at or before `upto`. */
export function factsAbout(snapshot: ProjectSnapshot, entity: EntityId, upto: Position | null): Fact[] {
  return factsAt(snapshot, upto).filter((f) => f.subject === entity);
}

export function entityById(snapshot: ProjectSnapshot, id: EntityId): Entity | null {
  return snapshot.entities.find((e) => e.id === id) ?? null;
}

/** Human line for a fact, with reader-position semantics. */
export function factLine(snapshot: ProjectSnapshot, fact: Fact, upto: Position | null): string {
  const subject = entityById(snapshot, fact.subject);
  const subjectLabel = subject ? entityLabelAt(snapshot, subject, upto) : fact.subject;
  let objectLabel: string;
  if ('entity' in fact.object) {
    const object = entityById(snapshot, fact.object.entity);
    objectLabel = object ? entityLabelAt(snapshot, object, upto) : fact.object.entity;
  } else {
    objectLabel = fact.object.literal;
  }
  return `${subjectLabel} ${fact.predicate} ${objectLabel}`;
}

/** Human line for a fact's provenance, per the model shapes. */
export function provenanceLine(fact: Fact): string {
  if (fact.provenance === 'author') return 'authored';
  if ('extracted' in fact.provenance) {
    return `extracted by ${fact.provenance.extracted.model}`;
  }
  return `imported from ${fact.provenance.imported.source}`;
}

export function sortScenesByPosition(snapshot: ProjectSnapshot): ProjectSnapshot['scenes'] {
  return [...snapshot.scenes].sort((a, b) => comparePositions(a.position, b.position));
}

export function positionFromInput(book: string, chapter: string, scene: string): Position | null {
  const b = Number(book);
  const c = Number(chapter);
  const s = Number(scene);
  if (!Number.isInteger(b) || !Number.isInteger(c) || !Number.isInteger(s)) return null;
  if (b < 0 || c < 0 || s < 0) return null;
  return { book: b, chapter: c, scene: s };
}

/**
 * Like `positionFromInput`, but for writing scenes: the facade requires
 * positive book, chapter and scene numbers for scenes in the manuscript.
 * Canon-only positions (pre-story `0.0.0`, chapter starts with scene 0)
 * remain valid elsewhere — this gate is only for new writing scenes.
 */
export function writingPositionFromInput(
  book: string,
  chapter: string,
  scene: string,
): Position | null {
  const position = positionFromInput(book, chapter, scene);
  if (!position) return null;
  if (position.book < 1 || position.chapter < 1 || position.scene < 1) return null;
  return position;
}

/**
 * Parses a canon position typed as `b.c.s` (or a bare `c`, meaning the start
 * of that chapter in book 1, matching Position::parse's tolerant form).
 * Canon positions never carry `para`; pre-story `0.0.0` is valid.
 */
export function parsePositionInput(input: string): Position | null {
  const text = input.trim();
  if (!/^\d+(\.\d+){0,2}$/.test(text)) return null;
  const parts = text.split('.');
  if (parts.length === 1) {
    const chapter = Number(parts[0]);
    return Number.isInteger(chapter) ? { book: 1, chapter, scene: 0 } : null;
  }
  const numbers = parts.map(Number);
  const [b, c, s] = numbers;
  if (b === undefined || c === undefined || s === undefined) return null;
  if (!Number.isInteger(b) || !Number.isInteger(c) || !Number.isInteger(s)) return null;
  return { book: b, chapter: c, scene: s };
}

export function describePosition(p: Position): string {
  return positionLabel(p);
}
