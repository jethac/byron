/**
 * Editor coordination for file-producing operations (kits, checkpoints):
 * unsaved prose is saved before anything reads or changes project context,
 * and the clean editor re-syncs from the authoritative snapshot after an
 * import so a later save can never silently revert imported text.
 */
import { useProjectStore } from '../stores/projectStore';
import { useEditorStore, editorIsDirty } from '../stores/editorStore';

export type EnsureSavedResult = { ok: true } | { ok: false; reason: string };

/**
 * Shown when the guard cannot confirm the saved context after the awaited
 * save: the author typed a newer draft, or the project/scene moved while
 * the round trip was on the wire. The operation is aborted; the draft is
 * preserved and the caller surfaces this as the visible retry message.
 */
export const SAVE_AGAIN_MESSAGE =
  'The draft changed or the project context moved while saving. Save again, then retry the operation.';

/**
 * Guard for file-producing operations: the operation may only read a
 * context the backend has actually confirmed.
 *
 * Captures the project path and active scene id up front. When the editor
 * holds unconfirmed prose (dirty, failed save or a save in flight) it makes
 * exactly one save() call — coalescing an existing in-flight save is the
 * editor store's job, and this never loops saves while the author keeps
 * typing. After the await it re-verifies the identity and confirmed state:
 * same project, same scene, editor clean, and draft === savedText. Anything
 * else refuses with a retry reason and preserves the newer draft, because
 * save() deliberately returns true while a newer draft stays dirty.
 */
export async function ensureSaved(): Promise<EnsureSavedResult> {
  const projectPath = useProjectStore.getState().project?.path ?? null;
  const sceneId = useEditorStore.getState().activeSceneId;

  if (editorIsDirty(useEditorStore.getState())) {
    const saved = await useEditorStore.getState().save();
    if (!saved) {
      return {
        ok: false,
        reason:
          useEditorStore.getState().saveError ??
          'Save failed; retry the operation.',
      };
    }
  }

  const editor = useEditorStore.getState();
  const sameProject = (useProjectStore.getState().project?.path ?? null) === projectPath;
  const sameScene = editor.activeSceneId === sceneId;
  const confirmed = sameProject && sameScene && !editorIsDirty(editor) && editor.draft === editor.savedText;
  return confirmed ? { ok: true } : { ok: false, reason: SAVE_AGAIN_MESSAGE };
}

/**
 * After a successful import the fresh snapshot is authoritative. When the
 * editor is clean, reload the active scene's text so savedText matches the
 * store — otherwise a later save would write pre-import text back over the
 * imported scene (the same failure class as a stale snapshot after save).
 * A dirty editor is never touched; the guard above keeps that state away
 * from imports anyway.
 */
export function resyncEditorAfterImport(): void {
  const editor = useEditorStore.getState();
  if (!editor.activeSceneId || editor.saveState !== 'clean') return;
  const scene = useProjectStore
    .getState()
    .snapshot?.scenes.find((s) => s.id === editor.activeSceneId);
  if (scene && scene.text !== editor.savedText) {
    useEditorStore.getState().openScene({ id: scene.id, title: scene.title, text: scene.text });
  }
}
