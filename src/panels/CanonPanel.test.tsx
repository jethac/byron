import { fireEvent, render, screen, waitFor } from '@testing-library/react';
import { beforeEach, describe, expect, it } from 'vitest';
import { CanonPanel } from './CanonPanel';
import { useProjectStore } from '../stores/projectStore';
import { setApi } from '../stores/apiHolder';
import { apiWith } from '../lib/ipc';
import { emptySnapshot, fakeInvoke, makeAlias, makeEntity, makeFact } from '../test/fixtures';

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
  useProjectStore.getState().close();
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
    expect(screen.getByText(/born_in/)).toBeTruthy();
    expect(screen.getByText(/stated in ch8/)).toBeTruthy();
    expect(screen.getByText(/extracted by local/)).toBeTruthy();
  });

  it('reader-position preview hides facts revealed after the scrubber', () => {
    render(<CanonPanel />);
    fireEvent.click(screen.getByText('Mara Vey'));
    fireEvent.change(screen.getByLabelText(/preview chapter/i), { target: { value: '6' } });
    // born_in is revealed at 1.8.1 — after the preview; travels_with at 1.5.0 is known.
    expect(screen.queryByText(/born_in/)).toBeNull();
    expect(screen.getByText(/travels_with/)).toBeTruthy();
    // Alias preview: both names are known by chapter 6.
    expect(screen.getByText(/the stranger/)).toBeTruthy();
    expect(screen.getByText(/“Mara”/)).toBeTruthy();
  });

  it('preview before any reveal genericises the entity and hides facts', () => {
    render(<CanonPanel />);
    fireEvent.click(screen.getByText('Mara Vey'));
    fireEvent.change(screen.getByLabelText(/preview chapter/i), { target: { value: '0' } });
    // No alias is known at chapter 0, so the reader sees a genericised label.
    expect(screen.getByText(/reader sees: a stranger/i)).toBeTruthy();
    expect(screen.queryByText(/born_in/)).toBeNull();
    expect(screen.queryByText(/travels_with/)).toBeNull();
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
    fireEvent.change(screen.getByLabelText(/alias known from chapter/i), { target: { value: '12' } });
    fireEvent.click(screen.getByRole('button', { name: /add alias/i }));
    await waitFor(() => expect(calls.length).toBeGreaterThan(0));
    expect(calls[0]?.cmd).toBe('upsert_alias');
    const alias = calls[0]?.args?.alias as { name: string; known_from: { chapter: number } };
    expect(alias.name).toBe('Vey');
    expect(alias.known_from).toEqual({ book: 1, chapter: 12, scene: 0 });
  });

  it('adding a fact calls upsert_fact with position windows and note', async () => {
    const { fn, calls } = fakeInvoke(() => emptySnapshot());
    setApi(apiWith(fn));
    render(<CanonPanel />);
    fireEvent.click(screen.getByText('Mara Vey'));
    fireEvent.change(screen.getByLabelText(/fact predicate/i), { target: { value: 'carries' } });
    fireEvent.change(screen.getByLabelText(/fact object/i), { target: { value: 'the letter' } });
    fireEvent.change(screen.getByLabelText(/fact revealed at chapter/i), { target: { value: '9' } });
    fireEvent.change(screen.getByLabelText(/fact note/i), { target: { value: 'seen on the dock' } });
    fireEvent.click(screen.getByRole('button', { name: /add fact/i }));
    await waitFor(() => expect(calls.length).toBeGreaterThan(0));
    expect(calls[0]?.cmd).toBe('upsert_fact');
    const fact = calls[0]?.args?.fact as {
      subject: string;
      predicate: string;
      object: { literal: string };
      revealed_at: { chapter: number };
      true_from: { chapter: number };
      note: string;
    };
    expect(fact.subject).toBe('E-mara');
    expect(fact.predicate).toBe('carries');
    expect(fact.object).toEqual({ literal: 'the letter' });
    expect(fact.revealed_at).toEqual({ book: 1, chapter: 9, scene: 0 });
    expect(fact.true_from).toEqual({ book: 1, chapter: 9, scene: 0 });
    expect(fact.note).toBe('seen on the dock');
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
});
