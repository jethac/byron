/**
 * Scene editor store: holds the desk draft and the explicit-save state
 * machine. The draft is authoritative in the client until a save succeeds;
 * failed saves keep the text, surface an accessible error, and allow retry.
 * Navigation away from a dirty scene is blocked pending explicit
 * confirmation, so no path can silently drop prose.
 */
import { create } from 'zustand';
import type { SceneId } from '@contract/snapshot';
import { getApi } from './apiHolder';

export type SaveState = 'clean' | 'dirty' | 'saving' | 'error';

/** True while the editor holds prose the backend has not confirmed. */
export function editorIsDirty(state: { saveState: SaveState }): boolean {
  return state.saveState === 'dirty' || state.saveState === 'error';
}

export interface EditorState {
  activeSceneId: SceneId | null;
  activeSceneTitle: string;
  /** Text the backend last confirmed. */
  savedText: string;
  /** Text currently in the editor. */
  draft: string;
  saveState: SaveState;
  saveError: string | null;
  /** Set when a navigation was attempted with unsaved changes. */
  pendingNavigation: SceneId | null;

  /** Opens a scene from the store snapshot; refuses to clobber unsaved work. */
  openScene(scene: { id: SceneId; title: string; text: string }): boolean;
  edit(text: string): void;
  /** Explicit save. Returns success; keeps text on failure. */
  save(): Promise<boolean>;
  /** Attempts a navigation; blocks when dirty and records the intent. */
  tryNavigate(sceneId: SceneId): boolean;
  confirmNavigation(): void;
  cancelNavigation(): void;
  clearError(): void;
  /** Marks the active draft as saved without a round trip (e.g. hydrate). */
  markSaved(text: string): void;
  reset(): void;
}

export const useEditorStore = create<EditorState>((set, get) => ({
  activeSceneId: null,
  activeSceneTitle: '',
  savedText: '',
  draft: '',
  saveState: 'clean',
  saveError: null,
  pendingNavigation: null,

  openScene(scene) {
    const { saveState } = get();
    if (saveState === 'dirty' || saveState === 'error') {
      // Never clobber unsaved work; the caller decides via tryNavigate.
      set({ pendingNavigation: scene.id });
      return false;
    }
    set({
      activeSceneId: scene.id,
      activeSceneTitle: scene.title,
      savedText: scene.text,
      draft: scene.text,
      saveState: 'clean',
      saveError: null,
      pendingNavigation: null,
    });
    return true;
  },

  edit(text) {
    const { saveState } = get();
    set({ draft: text, saveState: saveState === 'saving' ? 'saving' : 'dirty' });
  },

  async save() {
    const { activeSceneId, draft } = get();
    if (!activeSceneId) return false;
    set({ saveState: 'saving', saveError: null });
    try {
      await getApi().saveScene(activeSceneId, draft);
      set({ savedText: draft, saveState: 'clean', saveError: null });
      return true;
    } catch (error) {
      // Failed save: keep the draft exactly as the author left it.
      set({
        saveState: 'error',
        saveError: error instanceof Error ? error.message : String(error),
      });
      return false;
    }
  },

  tryNavigate(sceneId) {
    const { saveState } = get();
    if (saveState === 'dirty' || saveState === 'error') {
      set({ pendingNavigation: sceneId });
      return false;
    }
    return true;
  },

  confirmNavigation() {
    const { pendingNavigation } = get();
    if (!pendingNavigation) return;
    set({
      activeSceneId: pendingNavigation,
      activeSceneTitle: '',
      savedText: '',
      draft: '',
      saveState: 'clean',
      saveError: null,
      pendingNavigation: null,
    });
  },

  cancelNavigation() {
    set({ pendingNavigation: null });
  },

  clearError() {
    const { saveState } = get();
    if (saveState === 'error') set({ saveState: 'dirty', saveError: null });
  },

  markSaved(text) {
    set({ savedText: text, draft: text, saveState: 'clean', saveError: null });
  },

  reset() {
    set({
      activeSceneId: null,
      activeSceneTitle: '',
      savedText: '',
      draft: '',
      saveState: 'clean',
      saveError: null,
      pendingNavigation: null,
    });
  },
}));
