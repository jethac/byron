/**
 * Desk integration of plan context and marker links (#100). Kept separate
 * from DeskPanel.test.tsx so the #94 recovery lane's files stay untouched;
 * these cover only the narrow #100 integration.
 */
import { fireEvent, render, screen, waitFor } from '@testing-library/react';
import { beforeEach, describe, expect, it } from 'vitest';
import { DeskPanel } from './DeskPanel';
import { useProjectStore } from '../stores/projectStore';
import { useEditorStore } from '../stores/editorStore';
import { setApi } from '../stores/apiHolder';
import { apiWith } from '../lib/ipc';
import { resetProjectStore, emptySnapshot, fakeInvoke, makeScene, makeFact, makeThread } from '../test/fixtures';
import type { PlanNode, ProjectSnapshot } from '@contract/snapshot';

function staticApi() {
  return apiWith(() => Promise.resolve(emptySnapshot()));
}

function coveringNode(): PlanNode {
  return {
    id: 'BEAT',
    parent: null,
    order: 0,
    label: 'The hangar beat',
    span: [{ book: 1, chapter: 1, scene: 0 }, { book: 1, chapter: 1, scene: 2 }],
    summary: 'Reveal the sabotage here.',
    synopsis: null,
    synopsis_provenance: null,
    threads: ['T1'],
    facts_to_establish: ['F1'],
    facts_to_plant: [],
    status: 'planned',
  };
}

function hydrate(overrides: Partial<ProjectSnapshot> = {}) {
  useProjectStore.getState().hydrate(
    emptySnapshot({
      entities: [{ id: 'E1', kind: 'character', canonical: 'Idris', notes: '' }],
      scenes: [
        makeScene({
          id: 'S1',
          position: { book: 1, chapter: 1, scene: 1 },
          title: 'One',
          text: 'Hangar prose with a secret.',
        }),
      ],
      threads: [makeThread({ id: 'T1', title: 'Repair arc', status: 'open' })],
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
      plans: [coveringNode()],
      ...overrides,
    }),
  );
}

beforeEach(() => {
  useEditorStore.getState().reset();
  resetProjectStore();
});

describe('DeskPanel plan context (#100)', () => {
  it('shows the covering plan summary and linked facts beside the editor without touching prose', async () => {
    setApi(staticApi());
    hydrate();
    render(<DeskPanel />);
    fireEvent.click(screen.getByRole('button', { name: /chapter 1, scene 1 .* One/i }));
    await waitFor(() => expect(useEditorStore.getState().activeSceneId).toBe('S1'));
    expect(screen.getByText(/Plan context/)).toBeTruthy();
    expect(screen.getByText(/The hangar beat/)).toBeTruthy();
    expect(screen.getByText(/Reveal the sabotage here\./)).toBeTruthy();
    // The thread title appears in the plan context (and as a marker choice).
    expect(screen.getAllByText(/Repair arc/).length).toBeGreaterThan(0);
    expect(screen.getAllByText(/status: grounded/).length).toBeGreaterThan(0);
    // The prose is exactly what it was; context is read-only.
    expect(screen.getByRole('textbox', { name: /scene text/i })).toHaveValue(
      'Hangar prose with a secret.',
    );
  });

  it('explains when no plan node covers the scene', async () => {
    setApi(staticApi());
    hydrate({ plans: [] });
    render(<DeskPanel />);
    fireEvent.click(screen.getByRole('button', { name: /chapter 1, scene 1 .* One/i }));
    await waitFor(() => expect(useEditorStore.getState().activeSceneId).toBe('S1'));
    expect(screen.getByText(/no plan node covers this scene/i)).toBeTruthy();
  });
});

describe('DeskPanel marker links (#100)', () => {
  it('sends the explicitly chosen thread and fact with the selection', async () => {
    const { fn, calls } = fakeInvoke(() => emptySnapshot());
    setApi(apiWith(fn));
    hydrate();
    render(<DeskPanel />);
    fireEvent.click(screen.getByRole('button', { name: /chapter 1, scene 1 .* One/i }));
    await waitFor(() => expect(useEditorStore.getState().activeSceneId).toBe('S1'));
    const editor = screen.getByRole('textbox', { name: /scene text/i }) as HTMLTextAreaElement;
    editor.setSelectionRange(0, 6);
    fireEvent.change(screen.getByLabelText(/marker thread/i), { target: { value: 'T1' } });
    fireEvent.change(screen.getByLabelText(/marker fact/i), { target: { value: 'F1' } });
    fireEvent.click(screen.getByRole('button', { name: /add marker from selection/i }));
    await waitFor(() => expect(calls.some((c) => c.cmd === 'mark_selection')).toBe(true));
    const call = calls.find((c) => c.cmd === 'mark_selection');
    const selection = call?.args?.selection as Record<string, unknown>;
    expect(selection.thread).toBe('T1');
    expect(selection.fact).toBe('F1');
    expect(selection.start).toBe(0);
    expect(selection.end).toBe(6);
  });

  it('sends no link when the author leaves the choices empty', async () => {
    const { fn, calls } = fakeInvoke(() => emptySnapshot());
    setApi(apiWith(fn));
    hydrate();
    render(<DeskPanel />);
    fireEvent.click(screen.getByRole('button', { name: /chapter 1, scene 1 .* One/i }));
    await waitFor(() => expect(useEditorStore.getState().activeSceneId).toBe('S1'));
    const editor = screen.getByRole('textbox', { name: /scene text/i }) as HTMLTextAreaElement;
    editor.setSelectionRange(0, 6);
    fireEvent.click(screen.getByRole('button', { name: /add marker from selection/i }));
    await waitFor(() => expect(calls.some((c) => c.cmd === 'mark_selection')).toBe(true));
    const call = calls.find((c) => c.cmd === 'mark_selection');
    const selection = call?.args?.selection as Record<string, unknown>;
    expect(selection.thread).toBeNull();
    expect(selection.fact).toBeNull();
  });
});
