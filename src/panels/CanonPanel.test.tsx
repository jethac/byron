import { fireEvent, render, screen, waitFor } from '@testing-library/react';
import { beforeEach, describe, expect, it } from 'vitest';
import { CanonPanel } from './CanonPanel';
import { useProjectStore } from '../stores/projectStore';
import { setApi } from '../stores/apiHolder';
import { apiWith } from '../lib/ipc';
import { resetProjectStore, emptySnapshot, fakeInvoke, makeAlias, makeEntity, makeFact } from '../test/fixtures';

function factLineText(pattern: RegExp): HTMLElement {
  return screen.getByText(
    (_, element) =>
      element?.classList.contains('fact-line') === true && pattern.test(element.textContent ?? ''),
  );
}

function hydrate() {
  useProjectStore.getState().hydrate(
    emptySnapshot({
      entities: [
        makeEntity({ id: 'E-mara', canonical: 'Mara Vey', notes: 'protagonist' }),
        makeEntity({ id: 'E-harbour', kind: 'place', canonical: 'Cael Harbour' }),
      ],
      aliases: [
        makeAlias({ id: 'A-1', entity: 'E-mara', name: 'the stranger', known_from: { book: 1, chapter: 1, scene: 0 } }),
        makeAlias({ id: 'A-2', entity: 'E-mara', name: 'Mara', known_from: { book: 1, chapter: 4, scene: 0 } }),
      ],
      facts: [
        makeFact({ id: 'F-1', subject: 'E-mara', predicate: 'born_in', object: { literal: 'Cael Harbour' }, true_from: { book: 1, chapter: 1, scene: 0 }, revealed_at: { book: 1, chapter: 8, scene: 1 }, note: 'stated in ch8' }),
        makeFact({ id: 'F-2', subject: 'E-mara', predicate: 'travels_with', object: { entity: 'E-harbour' }, true_from: { book: 1, chapter: 3, scene: 0 }, revealed_at: { book: 1, chapter: 5, scene: 0 }, provenance: { extracted: { model: 'local', chunk: null } } }),
      ],
    }),
  );
}

beforeEach(() => {
  resetProjectStore();
  hydrate();
});

describe('CanonPanel', () => {
  it('lists entities with their canonical names', () => {
    render(<CanonPanel />);
    expect(screen.getByText('Mara Vey')).toBeTruthy();
    expect(screen.getByText('Cael Harbour')).toBeTruthy();
  });

  it('shows entity facts with provenance and source notes', () => {
    render(<CanonPanel />);
    fireEvent.click(screen.getByText('Mara Vey'));
    expect(factLineText(/born_in/)).toBeTruthy();
    expect(screen.getByText(/stated in ch8/)).toBeTruthy();
    expect(screen.getByText(/extracted by local/)).toBeTruthy();
  });

  it('reader-position preview hides facts revealed after the scrubber', () => {
    render(<CanonPanel />);
    fireEvent.click(screen.getByText('Mara Vey'));
    fireEvent.change(screen.getByLabelText(/preview chapter/i), { target: { value: '6' } });
    // born_in is revealed at 1.8.1 — after the preview; travels_with at 1.5.0 is known.
    expect(screen.queryByText((_, el) => el?.classList.contains('fact-line') === true && /born_in/.test(el.textContent ?? ''))).toBeNull();
    expect(factLineText(/travels_with/)).toBeTruthy();
    // Alias preview: both names are known by chapter 6.
    expect(screen.getAllByText(/the stranger/).length).toBeGreaterThan(0);
    expect(screen.getAllByText(/“Mara”/).length).toBeGreaterThan(0);
  });

  it('preview before any reveal genericises the entity and hides facts', () => {
    render(<CanonPanel />);
    fireEvent.click(screen.getByText('Mara Vey'));
    fireEvent.change(screen.getByLabelText(/preview chapter/i), { target: { value: '0' } });
    // No alias is known at chapter 0, so the reader sees a genericised label.
    expect(screen.getByText(/reader sees: a stranger/i)).toBeTruthy();
    expect(screen.queryByText((_, el) => el?.classList.contains('fact-line') === true && /born_in/.test(el.textContent ?? ''))).toBeNull();
    expect(screen.queryByText((_, el) => el?.classList.contains('fact-line') === true && /travels_with/.test(el.textContent ?? ''))).toBeNull();
  });

  it('adding an entity calls upsert_entity with a generated ULID', async () => {
    const { fn, calls } = fakeInvoke(() => emptySnapshot());
    setApi(apiWith(fn));
    render(<CanonPanel />);
    fireEvent.change(screen.getByLabelText(/entity name/i), { target: { value: 'Idris' } });
    fireEvent.click(screen.getByRole('button', { name: /add entity/i }));
    await waitFor(() => expect(calls.length).toBeGreaterThan(0));
    expect(calls[0]?.cmd).toBe('upsert_entity');
    const entity = calls[0]?.args?.entity as { id: string; canonical: string };
    expect(entity.id).toMatch(/^[0-9ABCDEFGHJKMNPQRSTVWXYZ]{26}$/);
    expect(entity.canonical).toBe('Idris');
  });

  it('adding an alias requires known_from and calls upsert_alias', async () => {
    const { fn, calls } = fakeInvoke(() => emptySnapshot());
    setApi(apiWith(fn));
    render(<CanonPanel />);
    fireEvent.click(screen.getByText('Mara Vey'));
    fireEvent.change(screen.getByLabelText(/alias name/i), { target: { value: 'Vey' } });
    fireEvent.change(screen.getByLabelText(/alias known from/i), { target: { value: '1.12.0' } });
    fireEvent.click(screen.getByRole('button', { name: /add alias/i }));
    await waitFor(() => expect(calls.length).toBeGreaterThan(0));
    expect(calls[0]?.cmd).toBe('upsert_alias');
    const alias = calls[0]?.args?.alias as { name: string; known_from: { book: number; chapter: number; scene: number } };
    expect(alias.name).toBe('Vey');
    expect(alias.known_from).toEqual({ book: 1, chapter: 12, scene: 0 });
  });

  it('adding a fact calls upsert_fact with position windows and note', async () => {
    const { fn, calls } = fakeInvoke(() => emptySnapshot());
    setApi(apiWith(fn));
    render(<CanonPanel />);
    fireEvent.click(screen.getByText('Mara Vey'));
    fireEvent.change(screen.getByLabelText(/fact predicate/i), { target: { value: 'carries' } });
    fireEvent.change(screen.getByLabelText(/^fact object$/i), { target: { value: 'the letter' } });
    fireEvent.change(screen.getByLabelText(/fact revealed at/i), { target: { value: '1.9.1' } });
    fireEvent.change(screen.getByLabelText(/fact note/i), { target: { value: 'seen on the dock' } });
    fireEvent.click(screen.getByRole('button', { name: /add fact/i }));
    await waitFor(() => expect(calls.length).toBeGreaterThan(0));
    expect(calls[0]?.cmd).toBe('upsert_fact');
    const fact = calls[0]?.args?.fact as {
      subject: string;
      predicate: string;
      object: { literal: string };
      revealed_at: { book: number; chapter: number; scene: number };
      true_from: { book: number; chapter: number; scene: number };
      note: string;
    };
    expect(fact.subject).toBe('E-mara');
    expect(fact.predicate).toBe('carries');
    expect(fact.object).toEqual({ literal: 'the letter' });
    expect(fact.revealed_at).toEqual({ book: 1, chapter: 9, scene: 1 });
    expect(fact.true_from).toEqual({ book: 1, chapter: 9, scene: 1 });
    expect(fact.note).toBe('seen on the dock');
  });

  it('parses full b.c.s canon positions including pre-story', async () => {
    const { fn, calls } = fakeInvoke(() => emptySnapshot());
    setApi(apiWith(fn));
    render(<CanonPanel />);
    fireEvent.click(screen.getByText('Mara Vey'));
    fireEvent.change(screen.getByLabelText(/fact predicate/i), { target: { value: 'exiled_from' } });
    fireEvent.change(screen.getByLabelText(/^fact object$/i), { target: { value: 'the capital' } });
    fireEvent.change(screen.getByLabelText(/fact true from/i), { target: { value: '0.0.0' } });
    fireEvent.change(screen.getByLabelText(/fact revealed at/i), { target: { value: '2.3.4' } });
    fireEvent.click(screen.getByRole('button', { name: /add fact/i }));
    await waitFor(() => expect(calls.length).toBe(1));
    const fact = calls[0]?.args?.fact as { true_from: unknown; revealed_at: unknown };
    expect(fact.true_from).toEqual({ book: 0, chapter: 0, scene: 0 });
    expect(fact.revealed_at).toEqual({ book: 2, chapter: 3, scene: 4 });
  });

  it('records a fact whose object is another entity', async () => {
    const { fn, calls } = fakeInvoke(() => emptySnapshot());
    setApi(apiWith(fn));
    render(<CanonPanel />);
    fireEvent.click(screen.getByText('Mara Vey'));
    fireEvent.change(screen.getByLabelText(/fact predicate/i), { target: { value: 'travels_with' } });
    fireEvent.change(screen.getByLabelText(/^fact object kind$/i), { target: { value: 'entity' } });
    fireEvent.change(screen.getByLabelText(/^fact object entity$/i), { target: { value: 'E-harbour' } });
    fireEvent.change(screen.getByLabelText(/fact revealed at/i), { target: { value: '1.5.0' } });
    fireEvent.click(screen.getByRole('button', { name: /add fact/i }));
    await waitFor(() => expect(calls.length).toBe(1));
    const fact = calls[0]?.args?.fact as { object: { entity: string } };
    expect(fact.object).toEqual({ entity: 'E-harbour' });
  });

  it('records imported provenance with a manual source citation', async () => {
    const { fn, calls } = fakeInvoke(() => emptySnapshot());
    setApi(apiWith(fn));
    render(<CanonPanel />);
    fireEvent.click(screen.getByText('Mara Vey'));
    fireEvent.change(screen.getByLabelText(/fact predicate/i), { target: { value: 'sailed_from' } });
    fireEvent.change(screen.getByLabelText(/^fact object$/i), { target: { value: 'Cael Harbour' } });
    fireEvent.change(screen.getByLabelText(/fact revealed at/i), { target: { value: '1.1.0' } });
    fireEvent.change(screen.getByLabelText(/fact provenance/i), { target: { value: 'imported' } });
    fireEvent.change(screen.getByLabelText(/fact source/i), { target: { value: 'The Meridian Chronicle' } });
    fireEvent.click(screen.getByRole('button', { name: /add fact/i }));
    await waitFor(() => expect(calls.length).toBe(1));
    const fact = calls[0]?.args?.fact as { provenance: unknown };
    expect(fact.provenance).toEqual({ imported: { source: 'The Meridian Chronicle' } });
  });

  it('defaults to authored provenance', async () => {
    const { fn, calls } = fakeInvoke(() => emptySnapshot());
    setApi(apiWith(fn));
    render(<CanonPanel />);
    fireEvent.click(screen.getByText('Mara Vey'));
    fireEvent.change(screen.getByLabelText(/fact predicate/i), { target: { value: 'carries' } });
    fireEvent.change(screen.getByLabelText(/^fact object$/i), { target: { value: 'the letter' } });
    fireEvent.change(screen.getByLabelText(/fact revealed at/i), { target: { value: '1.9.0' } });
    fireEvent.click(screen.getByRole('button', { name: /add fact/i }));
    await waitFor(() => expect(calls.length).toBe(1));
    const fact = calls[0]?.args?.fact as { provenance: unknown };
    expect(fact.provenance).toBe('author');
  });

  it('records an alias window with known_until', async () => {
    const { fn, calls } = fakeInvoke(() => emptySnapshot());
    setApi(apiWith(fn));
    render(<CanonPanel />);
    fireEvent.click(screen.getByText('Mara Vey'));
    fireEvent.change(screen.getByLabelText(/alias name/i), { target: { value: 'the stranger' } });
    fireEvent.change(screen.getByLabelText(/alias known from/i), { target: { value: '1.1.0' } });
    fireEvent.change(screen.getByLabelText(/alias known until/i), { target: { value: '1.4.0' } });
    fireEvent.click(screen.getByRole('button', { name: /add alias/i }));
    await waitFor(() => expect(calls.length).toBe(1));
    const alias = calls[0]?.args?.alias as { known_until: unknown };
    expect(alias.known_until).toEqual({ book: 1, chapter: 4, scene: 0 });
  });

  it('records a fact window with true_until', async () => {
    const { fn, calls } = fakeInvoke(() => emptySnapshot());
    setApi(apiWith(fn));
    render(<CanonPanel />);
    fireEvent.click(screen.getByText('Mara Vey'));
    fireEvent.change(screen.getByLabelText(/fact predicate/i), { target: { value: 'hides_in' } });
    fireEvent.change(screen.getByLabelText(/^fact object$/i), { target: { value: 'the vaults' } });
    fireEvent.change(screen.getByLabelText(/fact true from/i), { target: { value: '1.2.0' } });
    fireEvent.change(screen.getByLabelText(/fact true until/i), { target: { value: '1.8.0' } });
    fireEvent.change(screen.getByLabelText(/fact revealed at/i), { target: { value: '1.2.0' } });
    fireEvent.click(screen.getByRole('button', { name: /add fact/i }));
    await waitFor(() => expect(calls.length).toBe(1));
    const fact = calls[0]?.args?.fact as { true_until: unknown };
    expect(fact.true_until).toEqual({ book: 1, chapter: 8, scene: 0 });
  });

  it('edits the selected entity with its retained id', async () => {
    const { fn, calls } = fakeInvoke(() => emptySnapshot());
    setApi(apiWith(fn));
    render(<CanonPanel />);
    fireEvent.click(screen.getByText('Mara Vey'));
    const nameInput = screen.getByLabelText(/edit entity name/i) as HTMLInputElement;
    expect(nameInput.value).toBe('Mara Vey');
    fireEvent.change(nameInput, { target: { value: 'Mara Vey-Renn' } });
    fireEvent.change(screen.getByLabelText(/edit entity notes/i), { target: { value: 'protagonist; lost the ring' } });
    fireEvent.click(screen.getByRole('button', { name: /save entity/i }));
    await waitFor(() => expect(calls.length).toBe(1));
    expect(calls[0]?.cmd).toBe('upsert_entity');
    const entity = calls[0]?.args?.entity as { id: string; canonical: string; notes: string };
    expect(entity.id).toBe('E-mara');
    expect(entity.canonical).toBe('Mara Vey-Renn');
    expect(entity.notes).toBe('protagonist; lost the ring');
  });

  it('edits an existing alias with its retained id', async () => {
    const { fn, calls } = fakeInvoke(() => emptySnapshot());
    setApi(apiWith(fn));
    render(<CanonPanel />);
    fireEvent.click(screen.getByText('Mara Vey'));
    fireEvent.click(screen.getByRole('button', { name: /edit alias “the stranger”/i }));
    const nameInput = screen.getByLabelText(/alias name/i) as HTMLInputElement;
    expect(nameInput.value).toBe('the stranger');
    fireEvent.change(nameInput, { target: { value: 'a stranger' } });
    fireEvent.click(screen.getByRole('button', { name: /save alias/i }));
    await waitFor(() => expect(calls.length).toBe(1));
    const alias = calls[0]?.args?.alias as { id: string; name: string };
    expect(alias.id).toBe('A-1');
    expect(alias.name).toBe('a stranger');
  });

  it('edits an existing fact with its retained id and object entity', async () => {
    const { fn, calls } = fakeInvoke(() => emptySnapshot());
    setApi(apiWith(fn));
    render(<CanonPanel />);
    fireEvent.click(screen.getByText('Mara Vey'));
    fireEvent.click(screen.getByRole('button', { name: /edit fact travels_with/i }));
    const predicateInput = screen.getByLabelText(/fact predicate/i) as HTMLInputElement;
    expect(predicateInput.value).toBe('travels_with');
    const objectKind = screen.getByLabelText(/^fact object kind$/i) as HTMLSelectElement;
    expect(objectKind.value).toBe('entity');
    expect((screen.getByLabelText(/^fact object entity$/i) as HTMLSelectElement).value).toBe('E-harbour');
    fireEvent.change(screen.getByLabelText(/fact revealed at/i), { target: { value: '1.6.0' } });
    fireEvent.click(screen.getByRole('button', { name: /save fact/i }));
    await waitFor(() => expect(calls.length).toBe(1));
    const fact = calls[0]?.args?.fact as { id: string; revealed_at: unknown };
    expect(fact.id).toBe('F-2');
    expect(fact.revealed_at).toEqual({ book: 1, chapter: 6, scene: 0 });
  });

  it('returns the alias form to a new-object state after editing', async () => {
    const { fn, calls } = fakeInvoke(() => emptySnapshot());
    setApi(apiWith(fn));
    render(<CanonPanel />);
    fireEvent.click(screen.getByText('Mara Vey'));
    fireEvent.click(screen.getByRole('button', { name: /edit alias “the stranger”/i }));
    fireEvent.click(screen.getByRole('button', { name: /new alias/i }));
    fireEvent.change(screen.getByLabelText(/alias name/i), { target: { value: 'Vey' } });
    fireEvent.change(screen.getByLabelText(/alias known from/i), { target: { value: '1.12.0' } });
    fireEvent.click(screen.getByRole('button', { name: /add alias/i }));
    await waitFor(() => expect(calls.length).toBe(1));
    const alias = calls[0]?.args?.alias as { id: string };
    expect(alias.id).not.toBe('A-1');
    expect(alias.id).toMatch(/^[0-9ABCDEFGHJKMNPQRSTVWXYZ]{26}$/);
  });

  it('reports a failed upsert without dropping the form input', async () => {
    const { fn } = fakeInvoke(() => {
      throw 'canon store locked';
    });
    setApi(apiWith(fn));
    render(<CanonPanel />);
    fireEvent.change(screen.getByLabelText(/entity name/i), { target: { value: 'Idris' } });
    fireEvent.click(screen.getByRole('button', { name: /add entity/i }));
    const alert = await screen.findByRole('alert');
    expect(alert).toHaveTextContent('canon store locked');
    expect((screen.getByLabelText(/entity name/i) as HTMLInputElement).value).toBe('Idris');
  });

  it('keeps manual canon editing usable alongside the divergence review', async () => {
    const { fn, calls } = fakeInvoke(() => emptySnapshot());
    setApi(apiWith(fn));
    useProjectStore.getState().hydrate(
      emptySnapshot({
        project: {
          path: '/tmp/fixit.byron',
          title: 'Fix-it',
          kind: 'fix_it',
          source_path: '/tmp/reference.byron',
        },
      }),
    );
    render(<CanonPanel />);
    // The divergence review is present for a fix-it project…
    expect(screen.getByRole('region', { name: /divergences from reference/i })).toBeTruthy();
    expect(screen.getByRole('button', { name: /compare with reference/i })).toBeTruthy();
    // …and manual canon editing still works in the same panel.
    fireEvent.change(screen.getByLabelText(/entity name/i), { target: { value: 'Idris' } });
    fireEvent.click(screen.getByRole('button', { name: /add entity/i }));
    await waitFor(() => expect(calls[0]?.cmd).toBe('upsert_entity'));
  });
});

describe('CanonPanel fact metadata preservation', () => {
  function hydrateRich() {
    useProjectStore.getState().hydrate(
      emptySnapshot({
        entities: [
          makeEntity({ id: 'E-mara', canonical: 'Mara Vey', notes: 'protagonist' }),
          makeEntity({ id: 'E-harbour', kind: 'place', canonical: 'Cael Harbour' }),
          makeEntity({ id: 'E-idris', canonical: 'Idris' }),
        ],
        facts: [
          makeFact({
            id: 'F-rich',
            subject: 'E-mara',
            predicate: 'born_in',
            object: { literal: 'Cael Harbour' },
            true_from: { book: 0, chapter: 0, scene: 0 },
            true_until: { book: 1, chapter: 9, scene: 0 },
            revealed_at: { book: 1, chapter: 8, scene: 1 },
            known_by: ['E-idris', 'E-harbour'],
            provenance: { extracted: { model: 'llama/llama3.3:70b', chunk: 'C-9' } },
            confidence: 'disputed',
            note: 'stated in ch8',
            when: 'Year 5 of the Regency',
          }),
        ],
      }),
    );
  }

  beforeEach(() => {
    resetProjectStore();
    hydrateRich();
  });

  it('keeps every unedited field verbatim when only the note changes', async () => {
    const { fn, calls } = fakeInvoke(() => emptySnapshot());
    setApi(apiWith(fn));
    render(<CanonPanel />);
    fireEvent.click(screen.getByText('Mara Vey'));
    fireEvent.click(screen.getByRole('button', { name: /edit fact born_in/i }));
    fireEvent.change(screen.getByLabelText(/fact note/i), { target: { value: 'corrected wording' } });
    fireEvent.click(screen.getByRole('button', { name: /save fact/i }));
    await waitFor(() => expect(calls.length).toBe(1));
    expect(calls[0]?.cmd).toBe('upsert_fact');
    const fact = calls[0]?.args?.fact as Record<string, unknown>;
    expect(fact.id).toBe('F-rich');
    expect(fact.subject).toBe('E-mara');
    expect(fact.predicate).toBe('born_in');
    expect(fact.object).toEqual({ literal: 'Cael Harbour' });
    expect(fact.true_from).toEqual({ book: 0, chapter: 0, scene: 0 });
    expect(fact.true_until).toEqual({ book: 1, chapter: 9, scene: 0 });
    expect(fact.revealed_at).toEqual({ book: 1, chapter: 8, scene: 1 });
    expect(fact.known_by).toEqual(['E-idris', 'E-harbour']);
    expect(fact.provenance).toEqual({ extracted: { model: 'llama/llama3.3:70b', chunk: 'C-9' } });
    expect(fact.confidence).toBe('disputed');
    expect(fact.when).toBe('Year 5 of the Regency');
    expect(fact.note).toBe('corrected wording');
  });

  it('shows extracted provenance as preserved and keeps it unless explicitly changed', async () => {
    const { fn, calls } = fakeInvoke(() => emptySnapshot());
    setApi(apiWith(fn));
    render(<CanonPanel />);
    fireEvent.click(screen.getByText('Mara Vey'));
    fireEvent.click(screen.getByRole('button', { name: /edit fact born_in/i }));
    const provenance = screen.getByLabelText(/fact provenance/i) as HTMLSelectElement;
    expect(provenance.value).toBe('extracted');
    fireEvent.click(screen.getByRole('button', { name: /save fact/i }));
    await waitFor(() => expect(calls.length).toBe(1));
    expect((calls[0]?.args?.fact as Record<string, unknown>).provenance).toEqual({
      extracted: { model: 'llama/llama3.3:70b', chunk: 'C-9' },
    });
  });

  it('reclassifies provenance only on an explicit author change', async () => {
    const { fn, calls } = fakeInvoke(() => emptySnapshot());
    setApi(apiWith(fn));
    render(<CanonPanel />);
    fireEvent.click(screen.getByText('Mara Vey'));
    fireEvent.click(screen.getByRole('button', { name: /edit fact born_in/i }));
    fireEvent.change(screen.getByLabelText(/fact provenance/i), { target: { value: 'author' } });
    fireEvent.click(screen.getByRole('button', { name: /save fact/i }));
    await waitFor(() => expect(calls.length).toBe(1));
    expect((calls[0]?.args?.fact as Record<string, unknown>).provenance).toBe('author');
  });

  it('allows editing in-world date, confidence and known-by', async () => {
    const { fn, calls } = fakeInvoke(() => emptySnapshot());
    setApi(apiWith(fn));
    render(<CanonPanel />);
    fireEvent.click(screen.getByText('Mara Vey'));
    fireEvent.click(screen.getByRole('button', { name: /edit fact born_in/i }));
    fireEvent.change(screen.getByLabelText(/fact when \(in-world\)/i), { target: { value: 'Year 6' } });
    fireEvent.change(screen.getByLabelText(/fact confidence/i), { target: { value: 'proposed' } });
    // Idris no longer knows; Mara now does. Kept ids keep their order and
    // newly added ids are appended.
    fireEvent.click(screen.getByLabelText(/known by Idris/i));
    fireEvent.click(screen.getByLabelText(/known by Mara Vey/i));
    fireEvent.click(screen.getByRole('button', { name: /save fact/i }));
    await waitFor(() => expect(calls.length).toBe(1));
    const fact = calls[0]?.args?.fact as Record<string, unknown>;
    expect(fact.when).toBe('Year 6');
    expect(fact.confidence).toBe('proposed');
    expect(fact.known_by).toEqual(['E-harbour', 'E-mara']);
  });

  it('accepts duplicate canonical names as valid author data', async () => {
    const { fn, calls } = fakeInvoke(() => emptySnapshot());
    setApi(apiWith(fn));
    render(<CanonPanel />);
    fireEvent.change(screen.getByLabelText(/entity name/i), { target: { value: 'Rin' } });
    fireEvent.click(screen.getByRole('button', { name: /add entity/i }));
    await waitFor(() => expect(calls.length).toBe(1));
    const first = (calls[0]?.args?.entity as Record<string, unknown>).id;
    fireEvent.change(screen.getByLabelText(/entity name/i), { target: { value: 'Rin' } });
    fireEvent.click(screen.getByRole('button', { name: /add entity/i }));
    await waitFor(() => expect(calls.length).toBe(2));
    const second = (calls[1]?.args?.entity as Record<string, unknown>).id;
    // Reused names stay valid: both records are sent with distinct ULIDs and
    // no client-side uniqueness gate interferes (D4 dedups findings in the
    // coordinator-owned checker, it never blocks author data).
    expect(first).not.toBe(second);
    expect((calls[0]?.args?.entity as Record<string, unknown>).canonical).toBe('Rin');
    expect((calls[1]?.args?.entity as Record<string, unknown>).canonical).toBe('Rin');
    expect(useProjectStore.getState().error).toBeNull();
  });
});
