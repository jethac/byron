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
 *
 * Draft journal (#94): every edit is journaled to the backend's durable,
 * app-private draft journal (debounced; newest draft wins), so unsaved
 * prose survives a crash. Confirmed saves clear only the exact confirmed
 * version; newer typing during an in-flight save is journaled immediately
 * after it; failed saves never clear anything; explicit discards remove
 * exactly the selected entry. Journal failures are surfaced and never
 * block editing — there is no temporary-storage fallback.
 */
import { create } from 'zustand';
import type { SceneId } from '@contract/snapshot';
import type { DraftRecord } from '@contract/recovery';
import { getApi } from './apiHolder';
import { getRecoveryApi } from './recoveryApiHolder';
import { useProjectStore } from './projectStore';

export type SaveState = 'clean' | 'dirty' | 'saving' | 'error';
/** Journal liveness: idle, a write in flight, or the last write failed. */
export type JournalState = 'idle' | 'pending' | 'failed';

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
  /** Recovered draft offered for the active scene (explicit restore/discard). */
  recovery: DraftRecord | null;
  /** Draft journal liveness for the visible pending/failure status. */
  journalState: JournalState;
  /** Last journal failure; editing continues, recovery is unavailable. */
  journalError: string | null;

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

  /** Offers a recovered draft for the active scene (or clears the offer). */
  setRecovery(record: DraftRecord | null): void;
  /** Surfaces a journal failure (e.g. from a failed read in the panel). */
  setJournalError(message: string | null): void;
  /** Applies the offered recovered draft; stays dirty until explicitly saved. */
  restoreRecovery(): void;
  /** Explicit discard of the offered recovered draft. */
  discardRecovery(): Promise<void>;
}

/** The in-flight save, if any. Requests made meanwhile coalesce behind it. */
let inFlight: Promise<boolean> | null = null;

// ---- draft journal (#94) -------------------------------------------------

/**
 * The journal write discipline (coordinator review): ALL journal writes,
 * confirms and discards run through one serial queue, and every backend
 * call carries the exact entry generation the decision was made against
 * (compare-and-swap). Text equality alone never clears anything, and no
 * clear happens before all earlier writes have settled — a newer unsaved
 * draft can never be erased by a delayed or stale journal operation.
 */
const JOURNAL_DEBOUNCE_MS = 300;
let journalTimer: ReturnType<typeof setTimeout> | null = null;
/** Serial journal queue: each job runs after the previous one settles. */
let journalQueue: Promise<void> = Promise.resolve();
/**
 * The generation of the active scene's journal entry the frontend last saw
 * (0 = known absent, null = unknown: read before writing).
 */
let journalGeneration: number | null = null;

function journalPath(): string | null {
  return useProjectStore.getState().project?.path ?? null;
}

function setJournal(state: { journalState: JournalState; journalError: string | null }): void {
  useEditorStore.setState(state);
}

function journalFailed(error: unknown): void {
  journalGeneration = null;
  setJournal({
    journalState: 'failed',
    journalError: error instanceof Error ? error.message : String(error),
  });
}

function enqueueJournal(job: () => Promise<void>): void {
  journalQueue = journalQueue.then(job).catch(() => {
    /* failures are surfaced inside the job; the queue itself continues */
  });
}

/**
 * Journals the current draft with CAS + one re-sync retry. The debounced
 * timer is only a trigger: durability comes from this write, so it always
 * carries the newest draft, base and generation.
 */
function journalWriteJob(): () => Promise<void> {
  return async () => {
    const state = useEditorStore.getState();
    const path = journalPath();
    if (!state.activeSceneId || !path) return;
    const { activeSceneId, draft, savedText } = state;
    setJournal({ journalState: 'pending', journalError: null });
    try {
      let expected = journalGeneration;
      if (expected === null) {
        const current = await getRecoveryApi().journalRead(path, activeSceneId);
        expected = current ? current.generation : 0;
        journalGeneration = expected;
      }
      const written = await getRecoveryApi().journalRecord(
        path,
        activeSceneId,
        draft,
        savedText,
        expected,
      );
      journalGeneration = written.generation;
      setJournal({ journalState: 'idle', journalError: null });
    } catch {
      // CAS conflict or IO failure: re-sync once so the newest draft still
      // lands; a conflict means a newer entry exists — never blind-overwrite.
      try {
        const current = await getRecoveryApi().journalRead(path, activeSceneId);
        const expected = current ? current.generation : 0;
        if (current && current.draft === draft) {
          journalGeneration = current.generation;
          setJournal({ journalState: 'idle', journalError: null });
          return;
        }
        const written = await getRecoveryApi().journalRecord(
          path,
          activeSceneId,
          draft,
          savedText,
          expected,
        );
        journalGeneration = written.generation;
        setJournal({ journalState: 'idle', journalError: null });
      } catch (retryError) {
        journalFailed(retryError);
      }
    }
  };
}

/**
 * Cleanup after a confirmed clean save: after every earlier journal write
 * has settled, read the entry and drop it only when its content is the
 * confirmed text — via its exact generation, never equality alone.
 */
function journalCleanupJob(sceneId: SceneId, projectPath: string, savedText: string): () => Promise<void> {
  return async () => {
    setJournal({ journalState: 'pending', journalError: null });
    try {
      const current = await getRecoveryApi().journalRead(projectPath, sceneId);
      if (current && current.draft === savedText) {
        const removed = await getRecoveryApi().journalDiscard(projectPath, sceneId, current.generation);
        if (!removed) {
          // The entry was replaced meanwhile; its content differs from the
          // saved text, so it stays journaled.
          setJournal({ journalState: 'idle', journalError: null });
          return;
        }
      }
      journalGeneration = current ? journalGeneration : 0;
      setJournal({ journalState: 'idle', journalError: null });
    } catch (error) {
      journalFailed(error);
    }
  };
}

function journalDiscardJob(
  sceneId: SceneId,
  projectPath: string,
  expectedGeneration: number | null,
): () => Promise<void> {
  return async () => {
    setJournal({ journalState: 'pending', journalError: null });
    try {
      let expected = expectedGeneration;
      if (expected === null) {
        // The decision is happening now, but the entry's generation is
        // unknown (e.g. after a failed write): sync first, then discard
        // with the current generation. A replacement written between the
        // read and the discard is protected by the backend's CAS.
        const current = await getRecoveryApi().journalRead(projectPath, sceneId);
        expected = current ? current.generation : 0;
        journalGeneration = expected;
      }
      const removed = await getRecoveryApi().journalDiscard(projectPath, sceneId, expected);
      if (removed) journalGeneration = 0;
      setJournal({ journalState: 'idle', journalError: null });
    } catch (error) {
      journalFailed(error);
    }
  };
}

function scheduleJournal(): void {
  if (journalTimer) clearTimeout(journalTimer);
  journalTimer = setTimeout(() => {
    journalTimer = null;
    enqueueJournal(journalWriteJob());
  }, JOURNAL_DEBOUNCE_MS);
}

function cancelScheduledJournal(): void {
  if (journalTimer) {
    clearTimeout(journalTimer);
    journalTimer = null;
  }
}

export const useEditorStore = create<EditorState>((set, get) => ({
  activeSceneId: null,
  activeSceneTitle: '',
  savedText: '',
  draft: '',
  saveState: 'clean',
  saveError: null,
  pendingNavigation: null,
  recovery: null,
  journalState: 'idle',
  journalError: null,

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
      // The offered recovery belongs to the previous scene; the panel
      // fetches this scene's journal state.
      recovery: null,
    });
    return true;
  },

  edit(text) {
    const { saveState } = get();
    set({ draft: text, saveState: saveState === 'saving' ? 'saving' : 'dirty' });
    scheduleJournal();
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
    const { pendingNavigation, activeSceneId, recovery } = get();
    if (!pendingNavigation) return;
    // The author explicitly abandoned this scene's unsaved work. The
    // discard carries the exact generation the offer was read against and
    // runs after all earlier journal writes have settled.
    const projectPath = journalPath();
    if (activeSceneId && projectPath) {
      const expected =
        recovery?.scene_id === activeSceneId ? recovery.generation : journalGeneration;
      enqueueJournal(journalDiscardJob(activeSceneId, projectPath, expected));
    }
    set({
      activeSceneId: pendingNavigation,
      activeSceneTitle: '',
      savedText: '',
      draft: '',
      saveState: 'clean',
      saveError: null,
      pendingNavigation: null,
      recovery: null,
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
    // Explicit adoption (e.g. the fork "discard and continue" choice):
    // nothing of this scene stays pending for recovery. Generation-guarded
    // and sequenced after earlier journal writes.
    const { activeSceneId, recovery } = get();
    const projectPath = journalPath();
    if (activeSceneId && projectPath) {
      const expected =
        recovery?.scene_id === activeSceneId ? recovery.generation : journalGeneration;
      enqueueJournal(journalDiscardJob(activeSceneId, projectPath, expected));
    }
    set({ savedText: text, draft: text, saveState: 'clean', saveError: null, recovery: null });
  },

  reset() {
    // Journal entries are durable app data keyed by project+scene: closing
    // or switching projects never discards them, so a later open can still
    // offer an explicit Restore/Discard.
    cancelScheduledJournal();
    journalGeneration = null;
    set({
      activeSceneId: null,
      activeSceneTitle: '',
      savedText: '',
      draft: '',
      saveState: 'clean',
      saveError: null,
      pendingNavigation: null,
      recovery: null,
      journalState: 'idle',
      journalError: null,
    });
  },

  setRecovery(record) {
    // Track the offered entry's generation: restores and discards use it
    // as their compare-and-swap token.
    journalGeneration = record ? record.generation : 0;
    set({ recovery: record, journalError: null });
  },

  setJournalError(message) {
    if (message) {
      journalGeneration = null;
      set({ journalState: 'failed', journalError: message });
    } else {
      set({ journalError: null });
    }
  },

  restoreRecovery() {
    const { recovery } = get();
    if (!recovery) return;
    set({ draft: recovery.draft, saveState: 'dirty', saveError: null, recovery: null });
    // Keep the journal current with the restored draft right away: the
    // queued CAS write carries the offered entry's generation.
    enqueueJournal(journalWriteJob());
  },

  async discardRecovery() {
    const { recovery, activeSceneId } = get();
    const projectPath = journalPath();
    if (!recovery || !activeSceneId || !projectPath) return;
    try {
      const removed = await getRecoveryApi().journalDiscard(
        projectPath,
        activeSceneId,
        recovery.generation,
      );
      if (removed) {
        journalGeneration = 0;
        set({ recovery: null, journalState: 'idle', journalError: null });
      } else {
        // The entry was replaced meanwhile: refresh the offer from disk.
        const current = await getRecoveryApi().journalRead(projectPath, activeSceneId);
        journalGeneration = current ? current.generation : 0;
        set({ recovery: current, journalState: 'idle', journalError: null });
      }
    } catch (error) {
      // The entry survived; keep offering it and surface the failure.
      journalGeneration = null;
      set({
        journalState: 'failed',
        journalError: error instanceof Error ? error.message : String(error),
      });
    }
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
        // Journal upkeep, ordered so newer typing can never be erased: a
        // still-dirty editor is journaled immediately (the debounce is
        // never treated as already durable), and a clean save's cleanup
        // runs after every earlier write has settled, only via the entry's
        // exact generation. A failed save never reaches either branch.
        cancelScheduledJournal();
        if (s.draft !== savedText) {
          enqueueJournal(journalWriteJob());
        } else if (projectPath !== null) {
          enqueueJournal(journalCleanupJob(activeSceneId, projectPath, savedText));
        }
      }
    }
    return true;
  } catch (error) {
    // Failed save: keep the draft exactly as the author left it, and keep
    // the journal current so a crash cannot lose it either.
    set({
      saveState: 'error',
      saveError: error instanceof Error ? error.message : String(error),
    });
    cancelScheduledJournal();
    enqueueJournal(journalWriteJob());
    return false;
  }
}
