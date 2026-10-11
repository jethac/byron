/**
 * F1 composition regressions (#93 audit 6103229897): "Discard and switch"
 * must abandon ONLY the origin scene's unsaved draft and then load the
 * target scene's exact saved text/title from the project snapshot as the
 * editor's confirmed base — the editor must never sit on a manufactured
 * empty scene whose next Save would replace real saved prose. A
 * missing/deleted target refuses safely instead. Tested through the real
 * Desk modal composition, not a helper.
 */
import { fireEvent, render, screen, waitFor } from '@testing-library/react';
import { afterEach, beforeEach, describe, expect, it } from 'vitest';
import { DeskPanel } from './DeskPanel';
import { useProjectStore } from '../stores/projectStore';
import { useEditorStore } from '../stores/editorStore';
import { setApi } from '../stores/apiHolder';
import { apiWith } from '../lib/ipc';
import {
  resetProjectStore,
  emptySnapshot,
  fakeInvoke,
  makeScene,
} from '../test/fixtures';
import {
  setRecoveryApi,
  resetRecoveryApi,
} from '../stores/recoveryApiHolder';
import { recoveryWith } from '../lib/recoverySingleton';

const S2_SAVED = 'Second scene saved prose.\r\n\r\n東京 continued.  ';

function snapshotWith(...scenes: ReturnType<typeof makeScene>[]) {
  return emptySnapshot({
    project: { path: '/tmp/nav-repro.byron', title: 'Nav repro', kind: 'original', source_path: null },
    scenes,
  });
}

function hydrate(snapshot: ReturnType<typeof snapshotWith>) {
  useProjectStore.getState().hydrate(snapshot);
}

beforeEach(() => {
  useEditorStore.getState().reset();
  resetProjectStore();
  setRecoveryApi(
    recoveryWith(() => Promise.resolve(null)),
  );
  hydrate(
    snapshotWith(
      makeScene({ id: 'S1', position: { book: 1, chapter: 1, scene: 1 }, title: 'One', text: 'First prose.' }),
      makeScene({ id: 'S2', position: { book: 1, chapter: 1, scene: 2 }, title: 'Two', text: S2_SAVED }),
    ),
  );
});

describe('Desk discard-and-switch loads the target saved scene (F1)', () => {
  it('after Discard-and-switch the target editor shows the exact saved text and title', async () => {
    render(<DeskPanel />);
    fireEvent.click(screen.getByRole('button', { name: /scene 1 .* One/i }));
    await waitFor(() => expect(useEditorStore.getState().activeSceneId).toBe('S1'));
    fireEvent.change(screen.getByRole('textbox', { name: /scene text/i }), {
      target: { value: 'unsaved words' },
    });
    fireEvent.click(screen.getByRole('button', { name: /scene 2 .* Two/i }));
    await screen.findByRole('dialog');
    fireEvent.click(screen.getByRole('button', { name: /discard and switch/i }));
    await waitFor(() => expect(useEditorStore.getState().activeSceneId).toBe('S2'));
    // The DOM textarea normalizes CRLF to LF in its value (HTML Standard
    // value sanitization, the coordinator's 11:37:22Z ruling); the store
    // keeps the exact saved bytes and is the save's base.
    const normalized = S2_SAVED.replace(/\r\n/g, '\n');
    expect(screen.getByRole('textbox', { name: /scene text/i })).toHaveValue(normalized);
    expect(useEditorStore.getState().activeSceneTitle).toBe('Two');
    expect(useEditorStore.getState().savedText).toBe(S2_SAVED);
    expect(useEditorStore.getState().draft).toBe(S2_SAVED);
    expect(useEditorStore.getState().saveState).toBe('clean');
  });

  it('typing after the discard switch saves the full target prose on the correct base', async () => {
    const { fn, calls } = fakeInvoke((cmd, args) => {
      if (cmd === 'save_scene') {
        return snapshotWith(
          makeScene({ id: 'S1', position: { book: 1, chapter: 1, scene: 1 }, title: 'One', text: 'First prose.' }),
          makeScene({ id: 'S2', position: { book: 1, chapter: 1, scene: 2 }, title: 'Two', text: String(args?.text ?? '') }),
        );
      }
      return snapshotWith();
    });
    setApi(apiWith(fn));
    render(<DeskPanel />);
    fireEvent.click(screen.getByRole('button', { name: /scene 1 .* One/i }));
    await waitFor(() => expect(useEditorStore.getState().activeSceneId).toBe('S1'));
    fireEvent.change(screen.getByRole('textbox', { name: /scene text/i }), {
      target: { value: 'unsaved words' },
    });
    fireEvent.click(screen.getByRole('button', { name: /scene 2 .* Two/i }));
    await screen.findByRole('dialog');
    fireEvent.click(screen.getByRole('button', { name: /discard and switch/i }));
    await waitFor(() => expect(useEditorStore.getState().activeSceneId).toBe('S2'));
    // The author continues the real saved prose; the editor already shows it.
    // The DOM textarea normalizes CRLF to LF on any edited value (HTML
    // Standard, textarea value sanitization — the same platform behavior the
    // coordinator's CRLF annotation ruling pins); the store base keeps the
    // exact saved bytes (test 1) and the save retains the full prose.
    const normalized = S2_SAVED.replace(/\r\n/g, '\n');
    fireEvent.change(screen.getByRole('textbox', { name: /scene text/i }), {
      target: { value: `${normalized}\nContinued typing.` },
    });
    fireEvent.click(screen.getByRole('button', { name: /^Save$/i }));
    await waitFor(() => expect(useEditorStore.getState().saveState).toBe('clean'));
    const saveCall = calls.find((c) => c.cmd === 'save_scene');
    expect(saveCall?.args).toEqual({ id: 'S2', text: `${normalized}\nContinued typing.` });
  });

  it('a target scene missing from the snapshot refuses the switch and keeps the origin draft', async () => {
    render(<DeskPanel />);
    fireEvent.click(screen.getByRole('button', { name: /scene 1 .* One/i }));
    await waitFor(() => expect(useEditorStore.getState().activeSceneId).toBe('S1'));
    fireEvent.change(screen.getByRole('textbox', { name: /scene text/i }), {
      target: { value: 'origin unsaved draft' },
    });
    fireEvent.click(screen.getByRole('button', { name: /scene 2 .* Two/i }));
    await screen.findByRole('dialog');
    // The snapshot refreshes without S2 before the author confirms.
    hydrate(snapshotWith(makeScene({ id: 'S1', position: { book: 1, chapter: 1, scene: 1 }, title: 'One', text: 'First prose.' })));
    fireEvent.click(screen.getByRole('button', { name: /discard and switch/i }));
    // The refusal is surfaced, the modal closes, and the origin editor is
    // untouched — nothing was discarded and no empty scene was installed.
    await waitFor(() => expect(screen.getByRole('alert')).toHaveTextContent(/no longer in the open project/i));
    expect(useEditorStore.getState().pendingNavigation).toBeNull();
    expect(useEditorStore.getState().activeSceneId).toBe('S1');
    expect(useEditorStore.getState().draft).toBe('origin unsaved draft');
    expect(useEditorStore.getState().saveState).toBe('dirty');
    expect(screen.getByRole('textbox', { name: /scene text/i })).toHaveValue('origin unsaved draft');
  });
});

afterEach(() => {
  resetRecoveryApi();
});
