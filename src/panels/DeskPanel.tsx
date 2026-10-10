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
import { getRecoveryApi } from '../stores/recoveryApiHolder';
import { writingPositionFromInput, sortScenesByPosition } from '../lib/canon';
import { positionLabel, type MarkerKind, type Scene, type SceneId } from '@contract/snapshot';
import type { DraftSummary } from '@contract/recovery';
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

function journalDate(updatedAt: number): string {
  return new Date(updatedAt * 1000).toISOString().slice(0, 10);
}

export function DeskPanel() {
  const snapshot = useProjectStore((s) => s.snapshot);
  const mutating = useProjectStore((s) => s.mutating);
  const projectError = useProjectStore((s) => s.error);
  const captureNote = useProjectStore((s) => s.captureNote);
  const activeSceneId = useEditorStore((s) => s.activeSceneId);
  const draft = useEditorStore((s) => s.draft);
  const savedText = useEditorStore((s) => s.savedText);
  const saveState = useEditorStore((s) => s.saveState);
  const saveError = useEditorStore((s) => s.saveError);
  const pendingNavigation = useEditorStore((s) => s.pendingNavigation);
  const recovery = useEditorStore((s) => s.recovery);
  const journalState = useEditorStore((s) => s.journalState);
  const journalError = useEditorStore((s) => s.journalError);
  const openScene = useEditorStore((s) => s.openScene);
  const edit = useEditorStore((s) => s.edit);
  const save = useEditorStore((s) => s.save);
  const confirmNavigation = useEditorStore((s) => s.confirmNavigation);
  const cancelNavigation = useEditorStore((s) => s.cancelNavigation);
  const setRecovery = useEditorStore((s) => s.setRecovery);
  const setJournalError = useEditorStore((s) => s.setJournalError);
  const restoreRecovery = useEditorStore((s) => s.restoreRecovery);
  const discardRecovery = useEditorStore((s) => s.discardRecovery);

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
  const [pendingDrafts, setPendingDrafts] = useState<DraftSummary[]>([]);
  const [listError, setListError] = useState<string | null>(null);
  /** Set when a confirmed navigation was refused (target no longer present). */
  const [switchError, setSwitchError] = useState<string | null>(null);
  const editorRef = useRef<HTMLTextAreaElement | null>(null);

  const scenes = snapshot ? sortScenesByPosition(snapshot) : [];
  const active = scenes.find((s) => s.id === activeSceneId) ?? null;
  const projectPath = useProjectStore((s) => s.project?.path ?? null);

  // Recovery offers (#94): the active scene's journaled draft (crash
  // recovery) and the project's other pending drafts. A journal read
  // failure is surfaced as the explicit unavailability warning; editing
  // never depends on it.
  useEffect(() => {
    if (!activeSceneId || !projectPath) {
      setRecovery(null);
      setPendingDrafts([]);
      return;
    }
    let cancelled = false;
    getRecoveryApi()
      .journalRead(projectPath, activeSceneId)
      .then((record) => {
        if (cancelled) return;
        const saved = useEditorStore.getState().savedText;
        setRecovery(record && record.draft !== saved ? record : null);
      })
      .catch((error: unknown) => {
        if (cancelled) return;
        setJournalError(error instanceof Error ? error.message : String(error));
      });
    getRecoveryApi()
      .journalList(projectPath)
      .then((list) => {
        if (!cancelled) setPendingDrafts(list.filter((d) => d.scene_id !== activeSceneId));
      })
      .catch(() => {
        // Surfaced through the journal warning; the list stays empty.
      });
    return () => {
      cancelled = true;
    };
  }, [activeSceneId, projectPath, setRecovery, setJournalError]);

  const refreshPendingDrafts = async () => {
    if (!projectPath) return;
    try {
      const list = await getRecoveryApi().journalList(projectPath);
      const activeId = useEditorStore.getState().activeSceneId;
      setPendingDrafts(list.filter((d) => d.scene_id !== activeId));
    } catch (error) {
      setListError(error instanceof Error ? error.message : String(error));
    }
  };

  /** Applies a recovered draft from the project's pending list. */
  const restoreFromList = async (sceneId: SceneId) => {
    setListError(null);
    if (!projectPath) return;
    const editor = useEditorStore.getState();
    if (editor.activeSceneId !== sceneId && editorIsDirty(editor)) {
      setListError('Save or discard your current draft before restoring another scene.');
      return;
    }
    try {
      const record = await getRecoveryApi().journalRead(projectPath, sceneId);
      if (!record) {
        await refreshPendingDrafts();
        return;
      }
      if (useEditorStore.getState().activeSceneId !== sceneId) {
        const scene = scenes.find((s) => s.id === sceneId);
        if (!scene) {
          setListError('That scene is not in the open project.');
          return;
        }
        openScene({ id: scene.id, title: scene.title, text: scene.text });
      }
      useEditorStore.getState().setRecovery(record);
      useEditorStore.getState().restoreRecovery();
      await refreshPendingDrafts();
    } catch (error) {
      setListError(error instanceof Error ? error.message : String(error));
    }
  };

  /**
   * Explicit discard of one pending draft from the list. The decision is
   * executed against the entry's CURRENT generation (read immediately
   * before the discard), so a stale list view can never erase a newer
   * replacement — the backend refuses a mismatched generation.
   */
  const discardFromList = async (sceneId: SceneId) => {
    setListError(null);
    if (!projectPath) return;
    try {
      const current = await getRecoveryApi().journalRead(projectPath, sceneId);
      if (!current) {
        await refreshPendingDrafts();
        return;
      }
      await getRecoveryApi().journalDiscard(projectPath, sceneId, current.generation);
      await refreshPendingDrafts();
    } catch (error) {
      setListError(error instanceof Error ? error.message : String(error));
    }
  };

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

  /**
   * Confirmed discard-and-switch. A refusal (the target scene is no longer
   * in the open project) keeps the origin draft untouched and is surfaced;
   * nothing is auto-saved or auto-discarded either way.
   */
  const handleConfirmNavigation = () => {
    if (confirmNavigation()) {
      setSwitchError(null);
    } else {
      setSwitchError('That scene is no longer in the open project. Your unsaved draft is kept.');
    }
  };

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
                  setSwitchError(null);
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
        {listError && (
          <p role="alert" className="error-line" data-testid="recovered-list-error">{listError}</p>
        )}
        {switchError && (
          <p role="alert" className="error-line" data-testid="switch-refused">{switchError}</p>
        )}
        {pendingDrafts.length > 0 && (
          <div className="stack" data-testid="recovered-drafts">
            <h4>Recovered drafts</h4>
            <p className="muted">
              Unsaved drafts this project kept from an earlier session. Restoring puts the text
              back as an unsaved draft; nothing is saved automatically.
            </p>
            <ul className="recovered-draft-list">
              {pendingDrafts.map((entry) => {
                const scene = scenes.find((s) => s.id === entry.scene_id);
                return (
                  <li key={entry.scene_id} className="row">
                    <span className="muted">
                      {scene ? scene.title : entry.scene_id} — unsaved draft from{' '}
                      {journalDate(entry.updated_at)} ({entry.draft_bytes} characters)
                    </span>
                    <Button type="button" onClick={() => void restoreFromList(entry.scene_id)}>
                      Restore
                    </Button>
                    <Button
                      type="button"
                      variant="ghost"
                      onClick={() => void discardFromList(entry.scene_id)}
                    >
                      Discard
                    </Button>
                  </li>
                );
              })}
            </ul>
          </div>
        )}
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
            {recovery && recovery.scene_id === active.id && (
              <div className="stack recovery-banner" role="alert" data-testid="recovery-banner">
                <strong>Unsaved draft recovered</strong>
                <span className="muted" data-testid="recovery-time">
                  Typed {journalDate(recovery.updated_at)} · {recovery.draft.length} characters.
                </span>
                {recovery.base_text !== savedText && (
                  <span data-testid="recovery-conflict">
                    The saved scene changed since this draft was written. Restoring replaces the
                    editor draft only — review it before saving.
                  </span>
                )}
                <div className="row">
                  <Button type="button" variant="primary" onClick={restoreRecovery}>
                    Restore draft
                  </Button>
                  <Button type="button" variant="ghost" onClick={() => void discardRecovery()}>
                    Discard draft
                  </Button>
                </div>
              </div>
            )}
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
            {journalState === 'failed' && journalError && (
              <p role="status" className="error-line" data-testid="journal-warning">
                Draft journal unavailable: {journalError}. Drafts will not survive a crash until
                this is fixed; editing continues.
              </p>
            )}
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
        onClose={() => {
          setSwitchError(null);
          cancelNavigation();
        }}
        onConfirm={handleConfirmNavigation}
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
