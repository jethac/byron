/**
 * Canon: entities, facts and aliases with provenance, plus the
 * reader-position preview — the reveal-gate view of the store at any
 * position, the same rules a kit export applies.
 */
import { useState } from 'react';
import { Button, Input, Select, Textarea } from '@jethac/tools-frontend-stack/ui';
import { useProjectStore } from '../stores/projectStore';
import { getApi } from '../stores/apiHolder';
import { ulid } from '../lib/ulid';
import {
  aliasesAt,
  entityById,
  entityLabelAt,
  factLine,
  factsAbout,
  positionFromInput,
  provenanceLine,
} from '../lib/canon';
import type { Entity, EntityKind } from '@contract/snapshot';

const KIND_OPTIONS: { value: EntityKind; label: string }[] = [
  { value: 'character', label: 'Character' },
  { value: 'place', label: 'Place' },
  { value: 'object', label: 'Object' },
  { value: 'faction', label: 'Faction' },
  { value: 'concept', label: 'Concept' },
  { value: 'rule', label: 'Rule' },
];

export function CanonPanel() {
  const snapshot = useProjectStore((s) => s.snapshot);
  const mutating = useProjectStore((s) => s.mutating);
  const storeError = useProjectStore((s) => s.error);
  const apply = useProjectStore((s) => s.apply);

  const [selectedEntityId, setSelectedEntityId] = useState<string | null>(null);
  const [previewBook, setPreviewBook] = useState('');
  const [previewChapter, setPreviewChapter] = useState('');
  const [previewScene, setPreviewScene] = useState('');
  const [newName, setNewName] = useState('');
  const [newKind, setNewKind] = useState<EntityKind>('character');
  const [newNotes, setNewNotes] = useState('');
  const [aliasName, setAliasName] = useState('');
  const [aliasKnownFrom, setAliasKnownFrom] = useState('');
  const [aliasRegister, setAliasRegister] = useState('');
  const [factPredicate, setFactPredicate] = useState('');
  const [factObject, setFactObject] = useState('');
  const [factTrueFrom, setFactTrueFrom] = useState('');
  const [factRevealedAt, setFactRevealedAt] = useState('');
  const [factNote, setFactNote] = useState('');

  if (!snapshot) {
    return <p className="muted">Open a project to work with canon.</p>;
  }

  const preview = previewChapter.trim()
    ? positionFromInput(previewBook || '1', previewChapter, previewScene || '0')
    : null;
  // A reader preview at chapter N means "everything through chapter N",
  // matching byron-core's end-of-chapter bound.
  const upto = preview && previewChapter.trim()
    ? { book: preview.book, chapter: preview.chapter, scene: 65535, para: 4294967295 }
    : null;

  const selected = selectedEntityId ? entityById(snapshot, selectedEntityId) : null;
  const visibleAliases = upto ? aliasesAt(snapshot, upto) : snapshot.aliases;
  const visibleFacts = selected ? factsAbout(snapshot, selected.id, upto) : [];
  const readerLabel = selected ? entityLabelAt(snapshot, selected, upto) : null;

  const addEntity = async () => {
    if (!newName.trim()) return;
    const entity: Entity = { id: ulid(), kind: newKind, canonical: newName.trim(), notes: newNotes };
    const ok = await apply(() => getApi().upsertEntity(entity));
    if (ok) {
      setSelectedEntityId(entity.id);
      setNewName('');
      setNewNotes('');
    }
  };

  const addAlias = async () => {
    if (!selected || !aliasName.trim()) return;
    const knownFrom = positionFromInput('1', aliasKnownFrom, '0');
    if (!knownFrom) return;
    const ok = await apply(() =>
      getApi().upsertAlias({
        id: ulid(),
        entity: selected.id,
        name: aliasName.trim(),
        known_from: knownFrom,
        known_until: null,
        register: aliasRegister.trim() || null,
      }),
    );
    if (ok) {
      setAliasName('');
      setAliasKnownFrom('');
      setAliasRegister('');
    }
  };

  const addFact = async () => {
    if (!selected || !factPredicate.trim()) return;
    const revealedAt = positionFromInput('1', factRevealedAt, '0');
    if (!revealedAt) return;
    const trueFrom = factTrueFrom.trim()
      ? positionFromInput('1', factTrueFrom, '0') ?? revealedAt
      : revealedAt;
    const ok = await apply(() =>
      getApi().upsertFact({
        id: ulid(),
        subject: selected.id,
        predicate: factPredicate.trim(),
        object: { literal: factObject.trim() },
        true_from: trueFrom,
        true_until: null,
        revealed_at: revealedAt,
        known_by: [],
        provenance: 'author',
        confidence: 'asserted',
        note: factNote,
        when: null,
      }),
    );
    if (ok) {
      setFactPredicate('');
      setFactObject('');
      setFactTrueFrom('');
      setFactRevealedAt('');
      setFactNote('');
    }
  };

  return (
    <div className="canon">
      <section className="canon-entities" aria-label="Entities">
        <h3>Entities</h3>
        <ul>
          {snapshot.entities.map((entity) => (
            <li key={entity.id}>
              <button
                type="button"
                className={entity.id === selectedEntityId ? 'scene-link active' : 'scene-link'}
                onClick={() => setSelectedEntityId(entity.id)}
              >
                {entity.canonical}
              </button>
            </li>
          ))}
        </ul>
        <div className="stack">
          <Input label="Entity name" value={newName} onChange={(e) => setNewName(e.target.value)} />
          <Select
            label="Entity kind"
            options={KIND_OPTIONS}
            value={newKind}
            onChange={(value) => setNewKind(value as EntityKind)}
          />
          <Textarea
            label="Entity notes (author only)"
            value={newNotes}
            onChange={(e) => setNewNotes(e.target.value)}
            rows={2}
          />
          <Button type="button" onClick={() => void addEntity()} disabled={mutating}>
            Add entity
          </Button>
        </div>
      </section>

      <section className="canon-detail" aria-label="Entity detail">
        {selected ? (
          <>
            <h3>{selected.canonical}</h3>
            {selected.notes && <p className="muted">{selected.notes}</p>}
            {readerLabel && readerLabel !== selected.canonical && (
              <p className="muted">Reader sees: {readerLabel}</p>
            )}

            <fieldset className="scrubber">
              <legend>Reader-position preview</legend>
              <p className="muted">
                Leave the chapter empty for the author view. A chapter shows what the reader knows
                through that chapter.
              </p>
              <div className="row">
                <Input
                  label="Preview book"
                  type="number"
                  value={previewBook}
                  onChange={(e) => setPreviewBook(e.target.value)}
                  placeholder="1"
                />
                <Input
                  label="Preview chapter"
                  type="number"
                  value={previewChapter}
                  onChange={(e) => setPreviewChapter(e.target.value)}
                />
                <Input
                  label="Preview scene"
                  type="number"
                  value={previewScene}
                  onChange={(e) => setPreviewScene(e.target.value)}
                  placeholder="0"
                />
              </div>
            </fieldset>

            <h4>Aliases {upto ? 'known at preview' : ''}</h4>
            <ul>
              {visibleAliases
                .filter((a) => a.entity === selected.id)
                .map((alias) => (
                  <li key={alias.id}>
                    “{alias.name}” — known from {alias.known_from.book}.{alias.known_from.chapter}.
                    {alias.known_from.scene}
                    {alias.register ? ` · ${alias.register}` : ''}
                  </li>
                ))}
            </ul>
            <div className="stack">
              <Input label="Alias name" value={aliasName} onChange={(e) => setAliasName(e.target.value)} />
              <div className="row">
                <Input
                  label="Alias known from chapter"
                  type="number"
                  value={aliasKnownFrom}
                  onChange={(e) => setAliasKnownFrom(e.target.value)}
                />
                <Input
                  label="Alias register"
                  value={aliasRegister}
                  onChange={(e) => setAliasRegister(e.target.value)}
                  placeholder="formal, pet name…"
                />
              </div>
              <Button type="button" onClick={() => void addAlias()} disabled={mutating}>
                Add alias
              </Button>
            </div>

            <h4>Facts {upto ? 'revealed at preview' : ''}</h4>
            {visibleFacts.length === 0 && (
              <p className="muted">
                {upto ? 'Nothing about this entity is revealed at this position yet.' : 'No facts yet.'}
              </p>
            )}
            <ul>
              {visibleFacts.map((fact) => (
                <li key={fact.id}>
                  <span className="fact-line">{factLine(snapshot, fact, upto)}</span>
                  <span className="muted">
                    {' '}
                    · {provenanceLine(fact)} · revealed at {fact.revealed_at.book}.
                    {fact.revealed_at.chapter}.{fact.revealed_at.scene}
                  </span>
                  {fact.note && <span className="fact-note"> — {fact.note}</span>}
                </li>
              ))}
            </ul>
            <div className="stack">
              <Input
                label="Fact predicate"
                value={factPredicate}
                onChange={(e) => setFactPredicate(e.target.value)}
                placeholder="lovers_with, born_in…"
              />
              <Input
                label="Fact object"
                value={factObject}
                onChange={(e) => setFactObject(e.target.value)}
                placeholder="literal text"
              />
              <div className="row">
                <Input
                  label="Fact true from chapter"
                  type="number"
                  value={factTrueFrom}
                  onChange={(e) => setFactTrueFrom(e.target.value)}
                  placeholder="true from"
                />
                <Input
                  label="Fact revealed at chapter"
                  type="number"
                  value={factRevealedAt}
                  onChange={(e) => setFactRevealedAt(e.target.value)}
                />
              </div>
              <Input label="Fact note (source)" value={factNote} onChange={(e) => setFactNote(e.target.value)} />
              <Button type="button" onClick={() => void addFact()} disabled={mutating}>
                Add fact
              </Button>
            </div>
          </>
        ) : (
          <p className="muted">Select an entity to see its aliases and facts.</p>
        )}
        {storeError && <p role="alert" className="error-line">{storeError}</p>}
      </section>
    </div>
  );
}
