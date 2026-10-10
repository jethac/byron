/**
 * Editor coordination for file-producing operations (kits, checkpoints):
 * unsaved prose is saved before anything reads or changes project context,
 * and the clean editor re-syncs from the authoritative snapshot after an
 * import so a later save can never silently revert imported text.
 */
import { useProjectStore } from '../stores/projectStore';
import { useEditorStore, editorIsDirty } from '../stores/editorStore';

/**
 * Save when the editor holds unconfirmed prose (draft, failed save or a
 * save still in flight — coalescing is the editor store's job). A failed
 * save aborts the caller: prose stays verbatim and editable.
 */
export async function ensureSaved(): Promise<boolean> {
  if (!editorIsDirty(useEditorStore.getState())) return true;
  return useEditorStore.getState().save();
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
