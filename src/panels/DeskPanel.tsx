/**
 * Desk: the editor for one scene. Prose protection lives here: an explicit
 * Save (button or Ctrl+S), a visible save state, an accessible error line on
 * failed saves, and a confirmation guard before leaving a dirty scene.
 * Annotations capture the textarea's real selection offsets; a dirty draft
 * is saved first and a failed save blocks annotation — prose is never lost
 * and anchors are never guessed.
 */
import { useEffect, useRef, useState } from 'react';
import { Button, ConfirmModal, Input, Select, Textarea } from '@jethac/tools-frontend-stack/ui';
import { useEditorStore, editorIsDirty } from '../stores/editorStore';
import { useProjectStore } from '../stores/projectStore';
import { getApi } from '../stores/apiHolder';
import { writingPositionFromInput, sortScenesByPosition } from '../lib/canon';
import { positionLabel, type MarkerKind, type Scene } from '@contract/snapshot';
import { PlanContext } from './PlanContext';
import { MarkerLinkFields } from './MarkerLinkFields';

const MARKER_KIND_OPTIONS: { value: MarkerKind; label: string }[] = [
  { value: 'foreshadow', label: 'Foreshadow' },
  { value: 'payoff', label: 'Payoff' },
  { value: 'motif', label: 'Motif' },
  { value: 'wordplay', label: 'Wordplay' },
  { value: 'meaningful_name', label: 'Meaningful name' },
  { value: 'load_bearing', label: 'Load-bearing' },
  { value: 'note', label: 'Note' },
];

function sceneButtonLabel(scene: Scene): string {
  return `Chapter ${scene.position.chapter}, scene ${scene.position.scene} — ${scene.title}`;
}

function endBeforeStart(editor: HTMLTextAreaElement): boolean {
  return editor.selectionEnd <= editor.selectionStart;
}

export function DeskPanel() {
  const snapshot = useProjectStore((s) => s.snapshot);
  const mutating = useProjectStore((s) => s.mutating);
  const projectError = useProjectStore((s) => s.error);
  const captureNote = useProjectStore((s) => s.captureNote);
  const activeSceneId = useEditorStore((s) => s.activeSceneId);
  const draft = useEditorStore((s) => s.draft);
  const saveState = useEditorStore((s) => s.saveState);
  const saveError = useEditorStore((s) => s.saveError);
  const pendingNavigation = useEditorStore((s) => s.pendingNavigation);
  const openScene = useEditorStore((s) => s.openScene);
  const edit = useEditorStore((s) => s.edit);
  const save = useEditorStore((s) => s.save);
  const confirmNavigation = useEditorStore((s) => s.confirmNavigation);
  const cancelNavigation = useEditorStore((s) => s.cancelNavigation);

  const [newTitle, setNewTitle] = useState('');
  const [newBook, setNewBook] = useState('1');
  const [newChapter, setNewChapter] = useState('1');
  const [newSceneNo, setNewSceneNo] = useState('1');
  const [sceneError, setSceneError] = useState<string | null>(null);
  const [noteBody, setNoteBody] = useState('');
  const [markerKind, setMarkerKind] = useState<MarkerKind>('note');
  const [markerNote, setMarkerNote] = useState('');
  const [markerThread, setMarkerThread] = useState('');
  const [markerFact, setMarkerFact] = useState('');
  const [markerError, setMarkerError] = useState<string | null>(null);
  const editorRef = useRef<HTMLTextAreaElement | null>(null);

  const scenes = snapshot ? sortScenesByPosition(snapshot) : [];
  const active = scenes.find((s) => s.id === activeSceneId) ?? null;

  // Ctrl+S saves the active scene from anywhere in the app.
  useEffect(() => {
    const onKeyDown = (event: KeyboardEvent) => {
      if ((event.ctrlKey || event.metaKey) && event.key.toLowerCase() === 's') {
        event.preventDefault();
        void save();
      }
    };
    window.addEventListener('keydown', onKeyDown);
    return () => window.removeEventListener('keydown', onKeyDown);
  }, [save]);

  const createScene = async () => {
    setSceneError(null);
    // Writing scenes need positive numbers; canon-only positions (such as
    // pre-story 0.0.0) are entered in the Canon panel, not here.
    const position = writingPositionFromInput(newBook, newChapter, newSceneNo);
    if (!newTitle.trim() || !position) {
      setSceneError('A scene needs a title and positive book, chapter and scene numbers.');
      return;
    }
    const ok = await useProjectStore
      .getState()
      .apply(() => getApi().createScene(newTitle.trim(), position));
    if (ok) {
      setNewTitle('');
      setNewChapter('1');
      setNewSceneNo('1');
    } else {
      setSceneError(useProjectStore.getState().error);
    }
  };

  const addSceneDisabled = mutating;
  const notebook = snapshot?.notebook ?? [];

  /**
   * Annotate the current textarea selection. The offsets are the DOM's own
   * UTF-16 units, sent untouched; repeated phrases and astral characters are
   * resolved by the backend from offsets, never by text matching. A dirty
   * draft is saved first and must succeed; after the save the draft must
   * still be exactly the version that was persisted and the scene must be
   * unchanged — otherwise the selection is refused instead of anchoring
   * offsets into an older draft. Prose is never changed by a failed or
   * refused annotation.
   */
  const addMarkerFromSelection = async () => {
    setMarkerError(null);
    const editor = editorRef.current;
    if (!editor || !active) return;
    if (endBeforeStart(editor)) {
      setMarkerError('Select some prose before adding a marker.');
      return;
    }
    if (editorIsDirty(useEditorStore.getState())) {
      const saved = await save();
      if (!saved) return; // the save error is already surfaced
    }
    // Re-check after the save: the author may have edited or moved on while
    // the round trip was in flight. Never annotate a stale draft or scene.
    const after = useEditorStore.getState();
    if (after.activeSceneId !== active.id) {
      setMarkerError('The scene changed while saving. Reopen it, select the prose and try again.');
      return;
    }
    if (after.draft !== after.savedText) {
      setMarkerError('The text changed while saving. Select the prose again, then add the marker.');
      return;
    }
    const current = editorRef.current;
    if (!current || endBeforeStart(current)) {
      setMarkerError('Select some prose before adding a marker.');
      return;
    }
    await useProjectStore.getState().apply(() =>
      getApi().markSelection({
        scene_id: active.id,
        start: current.selectionStart,
        end: current.selectionEnd,
        kind: markerKind,
        note: markerNote,
        // Explicit author link choices (#100); the backend refuses
        // dangling ids either way.
        thread: markerThread || null,
        fact: markerFact || null,
        proposal_id: null,
      }),
    ).then((ok) => {
      if (ok) {
        setMarkerNote('');
        setMarkerThread('');
        setMarkerFact('');
      }
    });
  };

  return (
    <div className="desk-frame">
    <div className="desk">
      <section className="desk-scenes" aria-label="Scenes">
        <h3>Scenes</h3>
        {scenes.length === 0 && <p className="muted">No scenes yet. Add the first one below.</p>}
        <ul className="scene-list">
          {scenes.map((scene) => (
            <li key={scene.id}>
              <button
                type="button"
                className={scene.id === activeSceneId ? 'scene-link active' : 'scene-link'}
                onClick={() => {
                  const target = scene;
                  if (!useEditorStore.getState().tryNavigate(scene.id)) return;
                  openScene({ id: target.id, title: target.title, text: target.text });
                }}
              >
                {sceneButtonLabel(scene)}
              </button>
            </li>
          ))}
        </ul>
        <div className="stack">
          <Input
            label="New scene title"
            value={newTitle}
            onChange={(e) => setNewTitle(e.target.value)}
          />
          <div className="row">
            <Input
              label="New scene book"
              type="number"
              value={newBook}
              onChange={(e) => setNewBook(e.target.value)}
            />
            <Input
              label="New scene chapter"
              type="number"
              value={newChapter}
              onChange={(e) => setNewChapter(e.target.value)}
            />
            <Input
              label="New scene scene number"
              type="number"
              value={newSceneNo}
              onChange={(e) => setNewSceneNo(e.target.value)}
            />
          </div>
          {sceneError && (
            <p role="alert" className="error-line">{sceneError}</p>
          )}
          <Button type="button" onClick={() => void createScene()} disabled={addSceneDisabled}>
            Add scene
          </Button>
        </div>
      </section>

      <section className="desk-editor" aria-label="Editor">
        {active ? (
          <>
            <div className="row editor-header">
              <h3>{active.title}</h3>
              <span className="muted">{positionLabel(active.position)}</span>
              <Button type="button" variant="primary" onClick={() => void save()} disabled={saveState === 'saving'}>
                Save
              </Button>
              <span data-save-state={saveState} className="save-state">
                {saveState === 'clean' && 'Saved'}
                {saveState === 'dirty' && 'Unsaved changes'}
                {saveState === 'saving' && 'Saving…'}
                {saveState === 'error' && 'Save failed'}
              </span>
            </div>
            <Textarea
              aria-label="Scene text"
              ref={editorRef}
              value={draft}
              onChange={(e) => edit(e.target.value)}
              rows={16}
              fullWidth
            />
            {saveError && (
              <p role="alert" className="error-line">
                Save failed: {saveError}. Your text is kept — try saving again.
              </p>
            )}
            {snapshot && <PlanContext snapshot={snapshot} position={active.position} />}
            <div className="stack annotate">
              <h4>Mark a selection</h4>
              <div className="row">
                <Select
                  label="Marker kind"
                  options={MARKER_KIND_OPTIONS}
                  value={markerKind}
                  onChange={(value) => setMarkerKind(value as MarkerKind)}
                />
                <Input
                  label="Marker note"
                  value={markerNote}
                  onChange={(e) => setMarkerNote(e.target.value)}
                  placeholder="why this matters"
                />
              </div>
              {snapshot && (
                <MarkerLinkFields
                  snapshot={snapshot}
                  thread={markerThread}
                  fact={markerFact}
                  onChange={(next) => {
                    setMarkerThread(next.thread);
                    setMarkerFact(next.fact);
                  }}
                />
              )}
              {markerError && <p role="alert" className="error-line">{markerError}</p>}
              <Button
                type="button"
                onClick={() => void addMarkerFromSelection()}
                disabled={saveState === 'saving' || mutating}
              >
                Add marker from selection
              </Button>
              <p className="muted">
                Selects exactly what is highlighted in the editor above. Unsaved changes are saved
                first; a failed save blocks the marker so prose and anchors always agree. The
                thread/fact choices are explicit and validated by the backend.
              </p>
            </div>
          </>
        ) : (
          <p className="muted">Open a scene from the list to write.</p>
        )}
      </section>

      <section className="desk-notebook" aria-label="Notebook">
        <h3>Notebook</h3>
        <div className="row">
          <Input
            label="Notebook quick note"
            value={noteBody}
            onChange={(e) => setNoteBody(e.target.value)}
          />
          <Button
            type="button"
            onClick={() => {
              if (!noteBody.trim()) return;
              void captureNote(noteBody.trim()).then((ok) => {
                if (ok) setNoteBody('');
              });
            }}
          >
            To notebook
          </Button>
        </div>
        <ul className="notebook-list">
          {notebook.map((entry) => (
            <li key={entry.id}>{entry.body}</li>
          ))}
        </ul>
        {projectError && <p className="muted">{projectError}</p>}
      </section>

      <ConfirmModal
        isOpen={pendingNavigation !== null}
        onClose={cancelNavigation}
        onConfirm={confirmNavigation}
        title="Unsaved changes"
        message="This scene has unsaved changes or a save in flight. Discard them and switch scenes, or keep editing and save first?"
        confirmText="Discard and switch"
        cancelText="Keep editing"
        variant="danger"
      />
    </div>
    </div>
  );
}
