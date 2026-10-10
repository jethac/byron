import { fireEvent, render, screen, waitFor } from '@testing-library/react';
import { beforeEach, describe, expect, it } from 'vitest';
import { QueuePanel } from './QueuePanel';
import { useProjectStore } from '../stores/projectStore';
import { setApi } from '../stores/apiHolder';
import { apiWith } from '../lib/ipc';
import { resetProjectStore, emptySnapshot, fakeInvoke, makeReanchorProposal, makeScene } from '../test/fixtures';

function hydrate(proposals = emptySnapshot().proposals) {
  useProjectStore.getState().hydrate(
    emptySnapshot({
      scenes: [
        makeScene({ id: 'S1', position: { book: 1, chapter: 1, scene: 0 }, title: 'One', text: 'The letter arrived unopened.' }),
        makeScene({ id: 'S2', position: { book: 1, chapter: 2, scene: 0 }, title: 'Two', text: 'She read it twice.' }),
      ],
      proposals,
      findings: proposals.length
        ? [
            {
              id: 'marker_reanchor:PR1',
              rule: 'marker_needs_review',
              severity: 'warning',
              span: null,
              position: { book: 1, chapter: 1, scene: 0 },
              message: 'A marker\'s prose changed. Its annotation is preserved in the review queue; reattach it to a new selection.',
              evidence: [],
              fix: null,
              context_sent: null,
            },
          ]
        : [],
    }),
  );
}

beforeEach(() => {
  resetProjectStore();
});

describe('QueuePanel pending proposals', () => {
  it('renders pending marker_reanchor items with their preserved selection and note', () => {
    hydrate([makeReanchorProposal({ id: 'PR1', sceneId: 'S1', selectedText: 'the letter', note: 'the letter motif' })]);
    render(<QueuePanel />);
    expect(screen.getByText(/the letter motif/)).toBeTruthy();
    expect(screen.getByText(/Marked prose changed/)).toBeTruthy();
    expect(screen.getByRole('button', { name: /reattach/i })).toBeTruthy();
    expect(screen.getByRole('button', { name: /reject/i })).toBeTruthy();
  });

  it('rejects a proposal explicitly and never reanchors by itself', async () => {
    const { fn, calls } = fakeInvoke(() => emptySnapshot());
    setApi(apiWith(fn));
    hydrate([makeReanchorProposal({ id: 'PR1', sceneId: 'S1', selectedText: 'the letter' })]);
    render(<QueuePanel />);
    fireEvent.click(screen.getByRole('button', { name: /reject/i }));
    await waitFor(() => expect(calls.length).toBe(1));
    expect(calls[0]).toEqual({ cmd: 'reject_proposal', args: { id: 'PR1' } });
    expect(calls.some((c) => c.cmd === 'mark_selection')).toBe(false);
  });

  it('reattaches with an explicit scene selection and the proposal id', async () => {
    const { fn, calls } = fakeInvoke(() =>
      emptySnapshot({ scenes: [
        makeScene({ id: 'S1', position: { book: 1, chapter: 1, scene: 0 }, title: 'One', text: 'The letter arrived unopened.' }),
      ] }),
    );
    setApi(apiWith(fn));
    hydrate([makeReanchorProposal({ id: 'PR1', sceneId: 'S1', selectedText: 'the letter', note: 'motif' })]);
    render(<QueuePanel />);
    // Choose the scene; its saved text loads into the reattach editor.
    fireEvent.change(screen.getByLabelText(/reattach in scene/i), { target: { value: 'S1' } });
    const editor = screen.getByRole('textbox', { name: /reattach selection/i }) as HTMLTextAreaElement;
    expect(editor.value).toBe('The letter arrived unopened.');
    editor.selectionStart = 4;
    editor.selectionEnd = 15;
    fireEvent.click(screen.getByRole('button', { name: /reattach/i }));
    await waitFor(() => expect(calls.some((c) => c.cmd === 'mark_selection')).toBe(true));
    const call = calls.find((c) => c.cmd === 'mark_selection');
    expect(call?.args).toEqual({
      selection: {
        scene_id: 'S1',
        start: 4,
        end: 15,
        kind: 'foreshadow',
        note: '',
        thread: null,
        fact: null,
        proposal_id: 'PR1',
      },
    });
  });

  it('surfaces a reattach error without losing the selection editor', async () => {
    const { fn } = fakeInvoke((cmd) => {
      if (cmd === 'mark_selection') throw 'Selection splits a Unicode character';
      return emptySnapshot({ scenes: [
        makeScene({ id: 'S1', position: { book: 1, chapter: 1, scene: 0 }, title: 'One', text: 'The letter arrived unopened.' }),
      ] });
    });
    setApi(apiWith(fn));
    hydrate([makeReanchorProposal({ id: 'PR1', sceneId: 'S1', selectedText: 'the letter' })]);
    render(<QueuePanel />);
    fireEvent.change(screen.getByLabelText(/reattach in scene/i), { target: { value: 'S1' } });
    const editor = screen.getByRole('textbox', { name: /reattach selection/i }) as HTMLTextAreaElement;
    editor.selectionStart = 4;
    editor.selectionEnd = 15;
    fireEvent.click(screen.getByRole('button', { name: /reattach/i }));
    const alert = await screen.findByRole('alert');
    expect(alert).toHaveTextContent('Selection splits a Unicode character');
    expect(screen.getByRole('textbox', { name: /reattach selection/i })).toBeTruthy();
  });

  it('lists proposals without reattach controls for unknown kinds', () => {
    hydrate([
      { id: 'PR2', kind: 'future_kind', payload: { detail: 'something else' }, rank: 1 },
    ]);
    render(<QueuePanel />);
    expect(screen.getByText(/future_kind/)).toBeTruthy();
    expect(screen.queryByRole('button', { name: /reattach/i })).toBeNull();
  });

  it('shows an empty state when nothing is pending', () => {
    hydrate();
    render(<QueuePanel />);
    expect(screen.getByText(/nothing pending/i)).toBeTruthy();
  });
});
