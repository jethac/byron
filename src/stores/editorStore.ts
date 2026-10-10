/**
 * Scene editor store: holds the desk draft and the explicit-save state
 * machine. The draft is authoritative in the client until a save succeeds;
 * failed saves keep the text, surface an accessible error, and allow retry.
 * Navigation away from unsaved prose is blocked pending explicit
 * confirmation, and a save in flight counts as pending work too.
 *
 * Saves are serialized: a request made while one is on the wire coalesces
 * and persists the newest draft once the first completes, so replies can
 * never arrive out of order or clobber each other. A successful save
 * hydrates the authoritative snapshot into the project store, but never
 * claims prose the author typed during the round trip and never crosses
 * into a different open project.
 */
import { create } from 'zustand';
import type { SceneId } from '@contract/snapshot';
import { getApi } from './apiHolder';
import { useProjectStore } from './projectStore';

export type SaveState = 'clean' | 'dirty' | 'saving' | 'error';

/**
 * True while the editor holds prose the backend has not confirmed — an
 * unsaved draft, a failed save, or a save still in flight. Guards for
 * navigation, fork, project close and window close all consult this, so no
 * transition can silently drop prose.
 */
export function editorIsDirty(state: { saveState: SaveState }): boolean {
  return state.saveState !== 'clean';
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
  /** Attempts a navigation; blocks when prose is unconfirmed. */
  tryNavigate(sceneId: SceneId): boolean;
  confirmNavigation(): void;
  cancelNavigation(): void;
  clearError(): void;
  /** Marks the active draft as saved without a round trip (e.g. hydrate). */
  markSaved(text: string): void;
  reset(): void;
}

/** The in-flight save, if any. Requests made meanwhile coalesce behind it. */
let inFlight: Promise<boolean> | null = null;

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
    if (editorIsDirty({ saveState })) {
      // Never clobber unconfirmed work; the caller decides via tryNavigate.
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

  save() {
    if (inFlight) {
      // Coalesce: once the first save settles, persist the newest draft if
      // the author typed on; otherwise the in-flight save already covers
      // this request.
      return inFlight.then((first) => {
        const s = get();
        if (s.activeSceneId && s.draft !== s.savedText) return get().save();
        return first;
      });
    }
    const run = persist(set, get).finally(() => {
      inFlight = null;
    });
    inFlight = run;
    return run;
  },

  tryNavigate(sceneId) {
    const { saveState } = get();
    if (editorIsDirty({ saveState })) {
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

/**
 * One serialized save round trip. On success the returned snapshot is
 * hydrated into the project store (the same mechanism every mutation uses),
 * and the editor adopts the backend's authoritative text — unless the author
 * typed a newer draft during the await, which stays verbatim and dirty.
 * Results are dropped when the open project changed meanwhile, and prose is
 * always kept.
 */
async function persist(
  set: (partial: Partial<EditorState>) => void,
  get: () => EditorState,
): Promise<boolean> {
  const { activeSceneId, draft } = get();
  if (!activeSceneId) return false;
  const projectPath = useProjectStore.getState().project?.path ?? null;
  set({ saveState: 'saving', saveError: null });
  try {
    const snapshot = await getApi().saveScene(activeSceneId, draft);
    const currentPath = useProjectStore.getState().project?.path ?? null;
    if (projectPath !== null && currentPath === projectPath) {
      // Authoritative snapshot: scene lists, canon and findings read this.
      useProjectStore.getState().hydrate(snapshot);
    }
    const s = get();
    if (s.activeSceneId === activeSceneId) {
      if (currentPath !== null && currentPath !== projectPath) {
        // The save belonged to a project that is no longer open. Never
        // claim its result: keep the prose and treat it as unsaved.
        set({ saveState: 'dirty' });
      } else {
        const savedScene = snapshot.scenes.find((sc) => sc.id === activeSceneId);
        const savedText = savedScene ? savedScene.text : draft;
        set({
          savedText,
          // A newer local draft stays verbatim and dirty.
          saveState: s.draft !== savedText ? 'dirty' : 'clean',
          saveError: null,
        });
      }
    }
    return true;
  } catch (error) {
    // Failed save: keep the draft exactly as the author left it.
    set({
      saveState: 'error',
      saveError: error instanceof Error ? error.message : String(error),
    });
    return false;
  }
}
