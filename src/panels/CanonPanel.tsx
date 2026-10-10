/**
 * Canon: entities, facts and aliases with provenance, plus the
 * reader-position preview — the reveal-gate view of the store at any
 * position, the same rules a kit export applies. Editing keeps the
 * retained ULIDs: forms load the selected item and save under the same id.
 * Provenance supports manual reference recording (imported from a named
 * source) without any model involvement.
 */
import { useEffect, useState } from 'react';
import { Button, Checkbox, Input, Select, Textarea } from '@jethac/tools-frontend-stack/ui';
import { useProjectStore } from '../stores/projectStore';
import { getApi } from '../stores/apiHolder';
import { ulid } from '../lib/ulid';
import { DivergenceReview } from './DivergenceReview';
import {
  aliasesAt,
  entityById,
  entityLabelAt,
  factLine,
  factsAbout,
  parsePositionInput,
  positionFromInput,
  provenanceLine,
} from '../lib/canon';
import type {
  Alias,
  Confidence,
  Entity,
  EntityId,
  EntityKind,
  Fact,
  FactObject,
  Provenance,
} from '@contract/snapshot';

const KIND_OPTIONS: { value: EntityKind; label: string }[] = [
  { value: 'character', label: 'Character' },
  { value: 'place', label: 'Place' },
  { value: 'object', label: 'Object' },
  { value: 'faction', label: 'Faction' },
  { value: 'concept', label: 'Concept' },
  { value: 'rule', label: 'Rule' },
];

const PROVENANCE_OPTIONS: { value: 'author' | 'imported'; label: string }[] = [
  { value: 'author', label: 'Authored (my own claim)' },
  { value: 'imported', label: 'Imported from a source' },
];

interface AliasFormState {
  id: string | null;
  name: string;
  knownFrom: string;
  knownUntil: string;
  register: string;
}

const EMPTY_ALIAS: AliasFormState = { id: null, name: '', knownFrom: '', knownUntil: '', register: '' };

interface FactFormState {
  id: string | null;
  predicate: string;
  objectKind: 'literal' | 'entity';
  objectEntity: string;
  objectLiteral: string;
  trueFrom: string;
  trueUntil: string;
  revealedAt: string;
  /**
   * `extracted` means "keep the loaded extracted provenance verbatim" — an
   * edit never silently reclassifies where a fact came from; switching to
   * `author`/`imported` is an explicit author decision.
   */
  provenance: 'author' | 'imported' | 'extracted';
  source: string;
  note: string;
  /** Free-text in-world date; blank saves as null. */
  when: string;
  confidence: Confidence;
  /** In-world knowers, loaded from the record and kept verbatim if untouched. */
  knownBy: EntityId[];
  /** The provenance exactly as loaded; re-emitted while `extracted`. */
  originalProvenance: Provenance | null;
}

const EMPTY_FACT: FactFormState = {
  id: null,
  predicate: '',
  objectKind: 'literal',
  objectEntity: '',
  objectLiteral: '',
  trueFrom: '',
  trueUntil: '',
  revealedAt: '',
  provenance: 'author',
  source: '',
  note: '',
  when: '',
  confidence: 'asserted',
  knownBy: [],
  originalProvenance: null,
};

function aliasToForm(alias: Alias): AliasFormState {
  return {
    id: alias.id,
    name: alias.name,
    knownFrom: `${alias.known_from.book}.${alias.known_from.chapter}.${alias.known_from.scene}`,
    knownUntil: alias.known_until
      ? `${alias.known_until.book}.${alias.known_until.chapter}.${alias.known_until.scene}`
      : '',
    register: alias.register ?? '',
  };
}

function factToForm(fact: Fact): FactFormState {
  const provenance: FactFormState['provenance'] =
    fact.provenance === 'author' ? 'author' : 'extracted' in fact.provenance ? 'extracted' : 'imported';
  return {
    id: fact.id,
    predicate: fact.predicate,
    objectKind: 'entity' in fact.object ? 'entity' : 'literal',
    objectEntity: 'entity' in fact.object ? fact.object.entity : '',
    objectLiteral: 'literal' in fact.object ? fact.object.literal : '',
    trueFrom: `${fact.true_from.book}.${fact.true_from.chapter}.${fact.true_from.scene}`,
    trueUntil: fact.true_until
      ? `${fact.true_until.book}.${fact.true_until.chapter}.${fact.true_until.scene}`
      : '',
    revealedAt: `${fact.revealed_at.book}.${fact.revealed_at.chapter}.${fact.revealed_at.scene}`,
    provenance,
    source:
      typeof fact.provenance === 'object' && 'imported' in fact.provenance
        ? fact.provenance.imported.source
        : '',
    note: fact.note,
    when: fact.when ?? '',
    confidence: fact.confidence,
    knownBy: [...fact.known_by],
    originalProvenance: fact.provenance,
  };
}

function buildProvenance(form: FactFormState): Provenance {
  if (form.provenance === 'extracted') {
    // Preserve the recorded extraction (model + chunk) verbatim.
    return form.originalProvenance && form.originalProvenance !== 'author'
      ? form.originalProvenance
      : 'author';
  }
  if (form.provenance === 'author') return 'author';
  return { imported: { source: form.source.trim() || 'unnamed source' } };
}

/**
 * Merges the known-by set: kept ids stay in the recorded order (verbatim
 * when untouched), newly ticked entities append in list order.
 */
function buildKnownBy(form: FactFormState, entities: Entity[]): EntityId[] {
  const selected = new Set(form.knownBy);
  const kept = form.knownBy.filter((id) => selected.has(id));
  const added = entities
    .filter((e) => selected.has(e.id) && !form.knownBy.includes(e.id))
    .map((e) => e.id);
  return [...kept, ...added];
}

function buildObject(form: FactFormState): FactObject | null {
  if (form.objectKind === 'entity') {
    return form.objectEntity ? { entity: form.objectEntity } : null;
  }
  return form.objectLiteral.trim() ? { literal: form.objectLiteral.trim() } : null;
}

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
  const [editName, setEditName] = useState('');
  const [editKind, setEditKind] = useState<EntityKind>('character');
  const [editNotes, setEditNotes] = useState('');
  const [aliasForm, setAliasForm] = useState<AliasFormState>(EMPTY_ALIAS);
  const [factForm, setFactForm] = useState<FactFormState>(EMPTY_FACT);

  const selected = snapshot && selectedEntityId ? entityById(snapshot, selectedEntityId) : null;

  // The edit form mirrors the selected entity; switching selection reloads it.
  useEffect(() => {
    if (selected) {
      setEditName(selected.canonical);
      setEditKind(selected.kind);
      setEditNotes(selected.notes);
    }
  }, [selected?.id, snapshot]); // eslint-disable-line react-hooks/exhaustive-deps

  if (!snapshot) {
    return <p className="muted">Open a project to work with canon.</p>;
  }

  const preview = previewChapter.trim()
    ? positionFromInput(previewBook || '1', previewChapter, previewScene || '0')
    : null;
  // A reader preview at chapter N means "everything through chapter N",
  // matching byron-core's end-of-chapter bound.
  const upto =
    preview && previewChapter.trim()
      ? { book: preview.book, chapter: preview.chapter, scene: 65535, para: 4294967295 }
      : null;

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

  const saveEntity = async () => {
    if (!selected || !editName.trim()) return;
    const entity: Entity = { ...selected, kind: editKind, canonical: editName.trim(), notes: editNotes };
    await apply(() => getApi().upsertEntity(entity));
  };

  const saveAlias = async () => {
    if (!selected) return;
    const knownFrom = parsePositionInput(aliasForm.knownFrom);
    if (!aliasForm.name.trim() || !knownFrom) return;
    const alias: Alias = {
      id: aliasForm.id ?? ulid(),
      entity: selected.id,
      name: aliasForm.name.trim(),
      known_from: knownFrom,
      known_until: aliasForm.knownUntil.trim() ? parsePositionInput(aliasForm.knownUntil) : null,
      register: aliasForm.register.trim() || null,
    };
    const ok = await apply(() => getApi().upsertAlias(alias));
    if (ok) setAliasForm(EMPTY_ALIAS);
  };

  const saveFact = async () => {
    if (!selected) return;
    const revealedAt = parsePositionInput(factForm.revealedAt);
    const object = buildObject(factForm);
    if (!factForm.predicate.trim() || !revealedAt || !object) return;
    const trueFrom = factForm.trueFrom.trim()
      ? parsePositionInput(factForm.trueFrom) ?? revealedAt
      : revealedAt;
    const fact: Fact = {
      id: factForm.id ?? ulid(),
      subject: selected.id,
      predicate: factForm.predicate.trim(),
      object,
      true_from: trueFrom,
      true_until: factForm.trueUntil.trim() ? parsePositionInput(factForm.trueUntil) : null,
      revealed_at: revealedAt,
      known_by: buildKnownBy(factForm, snapshot?.entities ?? []),
      provenance: buildProvenance(factForm),
      confidence: factForm.confidence,
      note: factForm.note,
      // Whitespace-only clears the in-world date; an untouched value is
      // re-emitted verbatim.
      when: factForm.when.trim() ? factForm.when : null,
    };
    const ok = await apply(() => getApi().upsertFact(fact));
    if (ok) setFactForm(EMPTY_FACT);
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
            {readerLabel && readerLabel !== selected.canonical && (
              <p className="muted">Reader sees: {readerLabel}</p>
            )}

            <div className="stack">
              <h4>Edit entity</h4>
              <Input
                label="Edit entity name"
                value={editName}
                onChange={(e) => setEditName(e.target.value)}
              />
              <Select
                label="Edit entity kind"
                options={KIND_OPTIONS}
                value={editKind}
                onChange={(value) => setEditKind(value as EntityKind)}
              />
              <Textarea
                label="Edit entity notes"
                value={editNotes}
                onChange={(e) => setEditNotes(e.target.value)}
                rows={2}
              />
              {editNotes && <p className="muted">{editNotes}</p>}
              <Button type="button" onClick={() => void saveEntity()} disabled={mutating}>
                Save entity
              </Button>
            </div>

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
                    <button
                      type="button"
                      className="scene-link"
                      onClick={() => setAliasForm(aliasToForm(alias))}
                    >
                      edit alias “{alias.name}”
                    </button>{' '}
                    “{alias.name}” — known from {alias.known_from.book}.{alias.known_from.chapter}.
                    {alias.known_from.scene}
                    {alias.known_until && (
                      <span>
                        {' '}
                        until {alias.known_until.book}.{alias.known_until.chapter}.
                        {alias.known_until.scene}
                      </span>
                    )}
                    {alias.register ? ` · ${alias.register}` : ''}
                  </li>
                ))}
            </ul>
            <div className="stack">
              <h5>{aliasForm.id ? `Edit alias ${aliasForm.name}` : 'New alias'}</h5>
              <Input
                label="Alias name"
                value={aliasForm.name}
                onChange={(e) => setAliasForm({ ...aliasForm, name: e.target.value })}
              />
              <div className="row">
                <Input
                  label="Alias known from"
                  value={aliasForm.knownFrom}
                  onChange={(e) => setAliasForm({ ...aliasForm, knownFrom: e.target.value })}
                  placeholder="1.1.0"
                />
                <Input
                  label="Alias known until"
                  value={aliasForm.knownUntil}
                  onChange={(e) => setAliasForm({ ...aliasForm, knownUntil: e.target.value })}
                  placeholder="blank = always"
                />
                <Input
                  label="Alias register"
                  value={aliasForm.register}
                  onChange={(e) => setAliasForm({ ...aliasForm, register: e.target.value })}
                  placeholder="formal, pet name…"
                />
              </div>
              <div className="row">
                <Button type="button" onClick={() => void saveAlias()} disabled={mutating}>
                  {aliasForm.id ? 'Save alias' : 'Add alias'}
                </Button>
                {aliasForm.id && (
                  <Button type="button" variant="ghost" onClick={() => setAliasForm(EMPTY_ALIAS)}>
                    New alias
                  </Button>
                )}
              </div>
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
                  <button
                    type="button"
                    className="scene-link"
                    onClick={() => setFactForm(factToForm(fact))}
                  >
                    edit fact {fact.predicate}
                  </button>{' '}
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
              <h5>{factForm.id ? `Edit fact ${factForm.predicate}` : 'New fact'}</h5>
              <Input
                label="Fact predicate"
                value={factForm.predicate}
                onChange={(e) => setFactForm({ ...factForm, predicate: e.target.value })}
                placeholder="lovers_with, born_in…"
              />
              <div className="row">
                <Select
                  label="Fact object kind"
                  value={factForm.objectKind}
                  onChange={(value) =>
                    setFactForm({ ...factForm, objectKind: value as 'literal' | 'entity' })
                  }
                  options={[
                    { value: 'literal', label: 'Literal text' },
                    { value: 'entity', label: 'Another entity' },
                  ]}
                />
                {factForm.objectKind === 'entity' ? (
                  <Select
                    label="Fact object entity"
                    value={factForm.objectEntity}
                    onChange={(value) => setFactForm({ ...factForm, objectEntity: String(value) })}
                    placeholder="Choose an entity"
                    options={snapshot.entities
                      .filter((e) => e.id !== selected.id)
                      .map((e) => ({ value: e.id, label: e.canonical }))}
                  />
                ) : (
                  <Input
                    label="Fact object"
                    value={factForm.objectLiteral}
                    onChange={(e) => setFactForm({ ...factForm, objectLiteral: e.target.value })}
                    placeholder="literal text"
                  />
                )}
              </div>
              <div className="row">
                <Input
                  label="Fact true from"
                  value={factForm.trueFrom}
                  onChange={(e) => setFactForm({ ...factForm, trueFrom: e.target.value })}
                  placeholder="b.c.s, blank = revealed at"
                />
                <Input
                  label="Fact true until"
                  value={factForm.trueUntil}
                  onChange={(e) => setFactForm({ ...factForm, trueUntil: e.target.value })}
                  placeholder="blank = still true"
                />
                <Input
                  label="Fact revealed at"
                  value={factForm.revealedAt}
                  onChange={(e) => setFactForm({ ...factForm, revealedAt: e.target.value })}
                  placeholder="b.c.s"
                />
              </div>
              <div className="row">
                <Select
                  label="Fact provenance"
                  options={
                    factForm.provenance === 'extracted' ||
                    (factForm.originalProvenance !== null &&
                      typeof factForm.originalProvenance === 'object' &&
                      'extracted' in factForm.originalProvenance)
                      ? [
                          {
                            value: 'extracted',
                            label: `Extracted by ${
                              factForm.originalProvenance &&
                              typeof factForm.originalProvenance === 'object' &&
                              'extracted' in factForm.originalProvenance
                                ? factForm.originalProvenance.extracted.model
                                : ''
                            } (preserved)`,
                          },
                          ...PROVENANCE_OPTIONS,
                        ]
                      : PROVENANCE_OPTIONS
                  }
                  value={factForm.provenance}
                  onChange={(value) =>
                    setFactForm({ ...factForm, provenance: value as FactFormState['provenance'] })
                  }
                />
                {factForm.provenance === 'imported' && (
                  <Input
                    label="Fact source"
                    value={factForm.source}
                    onChange={(e) => setFactForm({ ...factForm, source: e.target.value })}
                    placeholder="book, episode, document…"
                  />
                )}
              </div>
              <div className="row">
                <Input
                  label="Fact when (in-world)"
                  value={factForm.when}
                  onChange={(e) => setFactForm({ ...factForm, when: e.target.value })}
                  placeholder="blank = unknown"
                />
                <Select
                  label="Fact confidence"
                  options={[
                    { value: 'asserted', label: 'Asserted' },
                    { value: 'proposed', label: 'Proposed' },
                    { value: 'disputed', label: 'Disputed' },
                  ]}
                  value={factForm.confidence}
                  onChange={(value) => setFactForm({ ...factForm, confidence: value as Confidence })}
                />
              </div>
              <fieldset className="scrubber">
                <legend>Known by (in-world)</legend>
                {(snapshot?.entities ?? []).map((entity) => (
                  <Checkbox
                    key={entity.id}
                    label={`Known by ${entity.canonical}`}
                    checked={factForm.knownBy.includes(entity.id)}
                    onChange={(e) =>
                      setFactForm({
                        ...factForm,
                        knownBy: e.target.checked
                          ? [...factForm.knownBy, entity.id]
                          : factForm.knownBy.filter((id) => id !== entity.id),
                      })
                    }
                  />
                ))}
              </fieldset>
              <Input
                label="Fact note (source)"
                value={factForm.note}
                onChange={(e) => setFactForm({ ...factForm, note: e.target.value })}
              />
              <div className="row">
                <Button type="button" onClick={() => void saveFact()} disabled={mutating}>
                  {factForm.id ? 'Save fact' : 'Add fact'}
                </Button>
                {factForm.id && (
                  <Button type="button" variant="ghost" onClick={() => setFactForm(EMPTY_FACT)}>
                    New fact
                  </Button>
                )}
              </div>
            </div>
          </>
        ) : (
          <p className="muted">Select an entity to see its aliases and facts.</p>
        )}
        {storeError && <p role="alert" className="error-line">{storeError}</p>}
      </section>

      <section className="canon-divergence" aria-label="Divergences from reference">
        <DivergenceReview />
      </section>
    </div>
  );
}
