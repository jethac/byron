import { fireEvent, render, screen, waitFor } from '@testing-library/react';
import { beforeEach, describe, expect, it } from 'vitest';
import { DeskPanel } from './DeskPanel';
import { useProjectStore } from '../stores/projectStore';
import { useEditorStore } from '../stores/editorStore';
import { setApi } from '../stores/apiHolder';
import { apiWith } from '../lib/ipc';
import { emptySnapshot, fakeInvoke, makeScene } from '../test/fixtures';

function hydrate() {
  const snapshot = emptySnapshot({
    scenes: [
      makeScene({ id: 'S1', position: { book: 1, chapter: 1, scene: 0 }, title: 'One', text: 'Existing prose.' }),
      makeScene({ id: 'S2', position: { book: 1, chapter: 1, scene: 1 }, title: 'Two', text: 'Second scene.' }),
    ],
  });
  useProjectStore.getState().hydrate(snapshot);
}

beforeEach(() => {
  useEditorStore.getState().reset();
  useProjectStore.getState().close();
  hydrate();
});

describe('DeskPanel', () => {
  it('lists scenes in reading order and opens one on click', async () => {
    render(<DeskPanel />);
    fireEvent.click(screen.getByRole('button', { name: /chapter 1, scene 0 .* One/i }));
    await waitFor(() => expect(useEditorStore.getState().activeSceneId).toBe('S1'));
    expect(screen.getByRole('textbox', { name: /scene text/i })).toHaveValue('Existing prose.');
  });

  it('typing marks the draft dirty and updates the store', async () => {
    render(<DeskPanel />);
    fireEvent.click(screen.getByRole('button', { name: /One/i }));
    await waitFor(() => expect(useEditorStore.getState().activeSceneId).toBe('S1'));
    const editor = screen.getByRole('textbox', { name: /scene text/i });
    fireEvent.change(editor, { target: { value: 'Existing prose. New line.' } });
    expect(useEditorStore.getState().saveState).toBe('dirty');
  });

  it('Ctrl+S saves the scene explicitly', async () => {
    let saved = false;
    const { fn, calls } = fakeInvoke(() => {
      saved = true;
      return emptySnapshot({
        scenes: [makeScene({ id: 'S1', position: { book: 1, chapter: 1, scene: 0 }, title: 'One', text: 'Saved text.' })],
      });
    });
    setApi(apiWith(fn));
    render(<DeskPanel />);
    fireEvent.click(screen.getByRole('button', { name: /One/i }));
    await waitFor(() => expect(useEditorStore.getState().activeSceneId).toBe('S1'));
    fireEvent.change(screen.getByRole('textbox', { name: /scene text/i }), { target: { value: 'Saved text.' } });
    fireEvent.keyDown(window, { key: 's', ctrlKey: true });
    await waitFor(() => expect(saved).toBe(true));
    expect(calls[0]).toEqual({ cmd: 'save_scene', args: { id: 'S1', text: 'Saved text.' } });
    expect(useEditorStore.getState().saveState).toBe('clean');
  });

  it('a failed save shows an accessible error and keeps the text', async () => {
    const { fn } = fakeInvoke(() => {
      throw 'disk write failed';
    });
    setApi(apiWith(fn));
    render(<DeskPanel />);
    fireEvent.click(screen.getByRole('button', { name: /One/i }));
    await waitFor(() => expect(useEditorStore.getState().activeSceneId).toBe('S1'));
    const editor = screen.getByRole('textbox', { name: /scene text/i });
    fireEvent.change(editor, { target: { value: 'Must survive.' } });
    fireEvent.click(screen.getByRole('button', { name: /^Save$/i }));
    const alert = await screen.findByRole('alert');
    expect(alert).toHaveTextContent('disk write failed');
    expect(useEditorStore.getState().draft).toBe('Must survive.');
    expect(screen.getByRole('textbox', { name: /scene text/i })).toHaveValue('Must survive.');
  });

  it('switching scenes with unsaved work asks for confirmation and can keep the draft', async () => {
    render(<DeskPanel />);
    fireEvent.click(screen.getByRole('button', { name: /One/i }));
    await waitFor(() => expect(useEditorStore.getState().activeSceneId).toBe('S1'));
    fireEvent.change(screen.getByRole('textbox', { name: /scene text/i }), { target: { value: 'unsaved words' } });
    fireEvent.click(screen.getByRole('button', { name: /Two/i }));
    const dialog = await screen.findByRole('dialog');
    expect(dialog).toHaveTextContent(/unsaved changes/i);
    fireEvent.click(screen.getByRole('button', { name: /keep editing/i }));
    await waitFor(() => expect(useEditorStore.getState().pendingNavigation).toBeNull());
    expect(useEditorStore.getState().activeSceneId).toBe('S1');
    expect(useEditorStore.getState().draft).toBe('unsaved words');
  });

  it('confirming the navigation discards and switches', async () => {
    render(<DeskPanel />);
    fireEvent.click(screen.getByRole('button', { name: /One/i }));
    await waitFor(() => expect(useEditorStore.getState().activeSceneId).toBe('S1'));
    fireEvent.change(screen.getByRole('textbox', { name: /scene text/i }), { target: { value: 'unsaved words' } });
    fireEvent.click(screen.getByRole('button', { name: /Two/i }));
    await screen.findByRole('dialog');
    fireEvent.click(screen.getByRole('button', { name: /discard and switch/i }));
    await waitFor(() => expect(useEditorStore.getState().activeSceneId).toBe('S2'));
  });

  it('creates a scene through create_scene with a position', async () => {
    const created = emptySnapshot({
      scenes: [
        makeScene({ id: 'S1', position: { book: 1, chapter: 1, scene: 0 }, title: 'One' }),
        makeScene({ id: 'S9', position: { book: 1, chapter: 2, scene: 0 }, title: 'New scene' }),
      ],
    });
    const { fn, calls } = fakeInvoke(() => created);
    setApi(apiWith(fn));
    render(<DeskPanel />);
    fireEvent.change(screen.getByLabelText(/new scene title/i), { target: { value: 'New scene' } });
    fireEvent.change(screen.getByLabelText(/new scene chapter/i), { target: { value: '2' } });
    fireEvent.click(screen.getByRole('button', { name: /add scene/i }));
    await waitFor(() => expect(useProjectStore.getState().snapshot?.scenes).toHaveLength(2));
    expect(calls[0]).toEqual({
      cmd: 'create_scene',
      args: { title: 'New scene', position: { book: 1, chapter: 2, scene: 0 } },
    });
  });
});

describe('DeskPanel annotation from selection', () => {
  function openEditorWithSelection(start: number, end: number, text?: string) {
    const editor = screen.getByRole('textbox', { name: /scene text/i }) as HTMLTextAreaElement;
    if (text !== undefined) fireEvent.change(editor, { target: { value: text } });
    editor.selectionStart = start;
    editor.selectionEnd = end;
    return editor;
  }

  beforeEach(async () => {
    useEditorStore.getState().reset();
    useProjectStore.getState().close();
    useProjectStore.getState().hydrate(
      emptySnapshot({
        scenes: [
          makeScene({ id: 'S1', position: { book: 1, chapter: 1, scene: 0 }, title: 'One', text: 'Existing prose.' }),
        ],
      }),
    );
  });

  it('annotates the real textarea selection as UTF-16 offsets', async () => {
    const { fn, calls } = fakeInvoke(() => emptySnapshot({
      scenes: [makeScene({ id: 'S1', position: { book: 1, chapter: 1, scene: 0 }, title: 'One', text: 'Existing prose.' })],
    }));
    setApi(apiWith(fn));
    render(<DeskPanel />);
    fireEvent.click(screen.getByRole('button', { name: /chapter 1, scene 0 .* One/i }));
    await waitFor(() => expect(useEditorStore.getState().activeSceneId).toBe('S1'));
    openEditorWithSelection(9, 14);
    fireEvent.change(screen.getByLabelText(/marker kind/i), { target: { value: 'payoff' } });
    fireEvent.click(screen.getByRole('button', { name: /add marker from selection/i }));
    await waitFor(() => expect(calls.some((c) => c.cmd === 'mark_selection')).toBe(true));
    expect(calls[0]).toEqual({
      cmd: 'mark_selection',
      args: {
        selection: {
          scene_id: 'S1',
          start: 9,
          end: 14,
          kind: 'payoff',
          note: '',
          thread: null,
          fact: null,
          proposal_id: null,
        },
      },
    });
  });

  it('sends emoji-range offsets untouched instead of matching text', async () => {
    const { fn, calls } = fakeInvoke(() => emptySnapshot({
      scenes: [makeScene({ id: 'S1', position: { book: 1, chapter: 1, scene: 0 }, title: 'One', text: 'a 🔥 b' })],
    }));
    setApi(apiWith(fn));
    render(<DeskPanel />);
    fireEvent.click(screen.getByRole('button', { name: /chapter 1, scene 0 .* One/i }));
    await waitFor(() => expect(useEditorStore.getState().activeSceneId).toBe('S1'));
    openEditorWithSelection(2, 4); // the surrogate pair plus trailing space, in UTF-16 units
    fireEvent.click(screen.getByRole('button', { name: /add marker from selection/i }));
    await waitFor(() => expect(calls.some((c) => c.cmd === 'mark_selection')).toBe(true));
    const selection = (calls[0]?.args as { selection: { start: number; end: number } }).selection;
    expect(selection.start).toBe(2);
    expect(selection.end).toBe(4);
  });

  it('saves dirty prose first, then annotates', async () => {
    const { fn, calls } = fakeInvoke(() => emptySnapshot({
      scenes: [makeScene({ id: 'S1', position: { book: 1, chapter: 1, scene: 0 }, title: 'One', text: 'Existing prose.' })],
    }));
    setApi(apiWith(fn));
    render(<DeskPanel />);
    fireEvent.click(screen.getByRole('button', { name: /chapter 1, scene 0 .* One/i }));
    await waitFor(() => expect(useEditorStore.getState().activeSceneId).toBe('S1'));
    openEditorWithSelection(9, 14, 'Existing prose, now edited.');
    fireEvent.click(screen.getByRole('button', { name: /add marker from selection/i }));
    await waitFor(() => expect(calls.some((c) => c.cmd === 'mark_selection')).toBe(true));
    expect(calls.map((c) => c.cmd)).toEqual(['save_scene', 'mark_selection']);
    expect(calls[0]?.args).toEqual({ id: 'S1', text: 'Existing prose, now edited.' });
    expect(useEditorStore.getState().saveState).toBe('clean');
  });

  it('never annotates when the save fails and keeps the prose', async () => {
    const { fn, calls } = fakeInvoke((cmd) => {
      if (cmd === 'save_scene') throw 'disk write failed';
      return emptySnapshot({
        scenes: [makeScene({ id: 'S1', position: { book: 1, chapter: 1, scene: 0 }, title: 'One', text: 'Existing prose.' })],
      });
    });
    setApi(apiWith(fn));
    render(<DeskPanel />);
    fireEvent.click(screen.getByRole('button', { name: /chapter 1, scene 0 .* One/i }));
    await waitFor(() => expect(useEditorStore.getState().activeSceneId).toBe('S1'));
    openEditorWithSelection(9, 14, 'Must survive.');
    fireEvent.click(screen.getByRole('button', { name: /add marker from selection/i }));
    await waitFor(() => expect(useProjectStore.getState().mutating).toBe(false));
    expect(calls.some((c) => c.cmd === 'mark_selection')).toBe(false);
    const alert = screen.getByRole('alert');
    expect(alert).toHaveTextContent('disk write failed');
    expect(useEditorStore.getState().draft).toBe('Must survive.');
    expect((screen.getByRole('textbox', { name: /scene text/i }) as HTMLTextAreaElement).value).toBe('Must survive.');
  });

  it('asks for a selection instead of guessing one', async () => {
    const { fn, calls } = fakeInvoke(() => emptySnapshot({
      scenes: [makeScene({ id: 'S1', position: { book: 1, chapter: 1, scene: 0 }, title: 'One', text: 'Existing prose.' })],
    }));
    setApi(apiWith(fn));
    render(<DeskPanel />);
    fireEvent.click(screen.getByRole('button', { name: /chapter 1, scene 0 .* One/i }));
    await waitFor(() => expect(useEditorStore.getState().activeSceneId).toBe('S1'));
    openEditorWithSelection(5, 5); // empty selection
    fireEvent.click(screen.getByRole('button', { name: /add marker from selection/i }));
    expect(await screen.findByText(/select some prose/i)).toBeTruthy();
    expect(calls.some((c) => c.cmd === 'mark_selection')).toBe(false);
  });
});
