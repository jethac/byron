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
  /**
   * Confirms a blocked navigation after the explicit discard decision.
   * Abandons only the origin scene's unsaved draft, then loads the target
   * scene's saved text/title from the authoritative snapshot as the new
   * confirmed base. A target no longer in the snapshot (deleted or
   * replaced) refuses safely: nothing is discarded and no empty scene is
   * manufactured. Returns false only on such a refusal.
   */
  confirmNavigation(): boolean;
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

/** The origin of a journal operation: every entry is per project + scene. */
interface JournalScope {
  path: string;
  sceneId: SceneId;
}

function scopeKey(scope: JournalScope): string {
  return `${scope.path}|${scope.sceneId}`;
}

/**
 * The generation of each (project, scene) journal entry the frontend last
 * saw (0 = known absent, null = unknown: read before writing). Tokens are
 * scoped per project+scene — a generation seen for one scene can never be
 * spent on another (the reported S1→S2 generation collision), and `reset()`
 * clears the map so a closed project's tokens never leak into a fresh
 * session.
 */
const journalGenerations = new Map<string, number | null>();

/**
 * Frontend completion ownership: each editor session has an epoch, bumped
 * whenever the session ends (`reset()`). Queued jobs capture the epoch at
 * enqueue; a late completion of a CLOSED session still performs its
 * durability write, but never touches the fresh session's tokens or visible
 * journal/recovery state (M-A/M-B) — the new session re-syncs its own truth
 * from disk on its first write.
 */
let journalEpoch = 0;

function scopedGeneration(scope: JournalScope): number | null {
  return journalGenerations.get(scopeKey(scope)) ?? null;
}

function setScopedGeneration(scope: JournalScope, generation: number | null): void {
  journalGenerations.set(scopeKey(scope), generation);
}

function journalPath(): string | null {
  return useProjectStore.getState().project?.path ?? null;
}

/** The scope the desk is currently showing. */
function scopeIsActive(scope: JournalScope): boolean {
  return (
    useEditorStore.getState().activeSceneId === scope.sceneId &&
    journalPath() === scope.path
  );
}

/**
 * Journal liveness belongs to the scene it is about: a late write for a
 * previous scene or project must never flip the current desk's status,
 * error or recovery display.
 */
function setScopedJournal(
  scope: JournalScope,
  state: { journalState: JournalState; journalError: string | null },
): void {
  if (scopeIsActive(scope)) useEditorStore.setState(state);
}

function journalFailed(scope: JournalScope, error: unknown): void {
  setScopedGeneration(scope, null);
  setScopedJournal(scope, {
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
 * Journals one captured draft with CAS + one re-sync retry. Every queued
 * write captures its origin scope, draft and confirmed base at ENQUEUE
 * time, so a job queued for one scene can never re-read another scene when
 * it executes (the reported post-save/navigation erasure). The debounced
 * timer is only a trigger: durability comes from this write, so it always
 * carries the newest draft, base and generation captured for its scene.
 */
function journalWriteJob(scope: JournalScope, draft: string, baseText: string): () => Promise<void> {
  const epoch = journalEpoch;
  const ownsSession = (): boolean => epoch === journalEpoch;
  return async () => {
    if (ownsSession()) setScopedJournal(scope, { journalState: 'pending', journalError: null });
    try {
      let expected = scopedGeneration(scope);
      if (expected === null) {
        const current = await getRecoveryApi().journalRead(scope.path, scope.sceneId);
        expected = current ? current.generation : 0;
        if (ownsSession()) setScopedGeneration(scope, expected);
      }
      const written = await getRecoveryApi().journalRecord(
        scope.path,
        scope.sceneId,
        draft,
        baseText,
        expected,
      );
      if (ownsSession()) {
        setScopedGeneration(scope, written.generation);
        setScopedJournal(scope, { journalState: 'idle', journalError: null });
      }
    } catch {
      // CAS conflict or IO failure: re-sync once so the newest draft still
      // lands; a conflict means a newer entry exists — never blind-overwrite.
      try {
        const current = await getRecoveryApi().journalRead(scope.path, scope.sceneId);
        const expected = current ? current.generation : 0;
        // Adopt the stored entry only when it IS this draft AND it was
        // typed on the same confirmed base; a same-text entry over a moved
        // base is re-recorded so the journal keeps the true base (M2).
        if (current && current.draft === draft && current.base_text === baseText) {
          if (ownsSession()) {
            setScopedGeneration(scope, current.generation);
            setScopedJournal(scope, { journalState: 'idle', journalError: null });
          }
          return;
        }
        const written = await getRecoveryApi().journalRecord(
          scope.path,
          scope.sceneId,
          draft,
          baseText,
          expected,
        );
        if (ownsSession()) {
          setScopedGeneration(scope, written.generation);
          setScopedJournal(scope, { journalState: 'idle', journalError: null });
        }
      } catch (retryError) {
        if (ownsSession()) journalFailed(scope, retryError);
      }
    }
  };
}

/**
 * Cleanup after a confirmed clean save: after every earlier journal write
 * has settled, read the entry and drop it only when its content is the
 * confirmed text — via its exact generation, never equality alone. The
 * scoped token reflects the outcome: absent (0) after a successful removal
 * (M1), the entry's current generation otherwise.
 */
function journalCleanupJob(scope: JournalScope, savedText: string): () => Promise<void> {
  const epoch = journalEpoch;
  const ownsSession = (): boolean => epoch === journalEpoch;
  return async () => {
    if (ownsSession()) setScopedJournal(scope, { journalState: 'pending', journalError: null });
    try {
      const current = await getRecoveryApi().journalRead(scope.path, scope.sceneId);
      if (current && current.draft === savedText) {
        const removed = await getRecoveryApi().journalDiscard(scope.path, scope.sceneId, current.generation);
        if (ownsSession()) setScopedGeneration(scope, removed ? 0 : current.generation);
      } else {
        if (ownsSession()) setScopedGeneration(scope, current ? current.generation : 0);
      }
      if (ownsSession()) setScopedJournal(scope, { journalState: 'idle', journalError: null });
    } catch (error) {
      if (ownsSession()) journalFailed(scope, error);
    }
  };
}

function journalDiscardJob(
  scope: JournalScope,
  expectedGeneration: number | null,
): () => Promise<void> {
  const epoch = journalEpoch;
  const ownsSession = (): boolean => epoch === journalEpoch;
  return async () => {
    if (ownsSession()) setScopedJournal(scope, { journalState: 'pending', journalError: null });
    try {
      let expected = expectedGeneration;
      if (expected === null) {
        // Explicit author decisions (navigation/markSaved discards) run
        // after earlier journal writes have settled and re-sync the entry's
        // then-current generation, so a preceding write's generation bump
        // can never refuse the author's decision.
        const current = await getRecoveryApi().journalRead(scope.path, scope.sceneId);
        expected = current ? current.generation : 0;
        if (ownsSession()) setScopedGeneration(scope, expected);
      }
      const removed = await getRecoveryApi().journalDiscard(scope.path, scope.sceneId, expected);
      if (ownsSession()) {
        if (removed) setScopedGeneration(scope, 0);
        setScopedJournal(scope, { journalState: 'idle', journalError: null });
      }
    } catch (error) {
      if (ownsSession()) journalFailed(scope, error);
    }
  };
}

function scheduleJournal(): void {
  if (journalTimer) clearTimeout(journalTimer);
  journalTimer = setTimeout(() => {
    journalTimer = null;
    // Capture origin, draft and base NOW: the queued write journals exactly
    // this scene's draft even if the desk moves before the job executes.
    const path = useProjectStore.getState().project?.path;
    const state = useEditorStore.getState();
    if (!path || !state.activeSceneId) return;
    // An editor back at its confirmed base has no unsaved text to journal.
    // A draft==base record would be a clear-capable CAS write spent at the
    // offered entry's generation and could erase an undecided crash draft
    // with no author decision (I-K, same class as I-J). Legitimate clearing
    // stays with the confirmed-save cleanup's read-then-content-compare and
    // the explicit author discard; dirty newest-wins writes are unchanged.
    if (state.draft === state.savedText) return;
    enqueueJournal(
      journalWriteJob({ path, sceneId: state.activeSceneId }, state.draft, state.savedText),
    );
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
    // A pending debounced write belongs to the previous scene's typing.
    cancelScheduledJournal();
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
    const { pendingNavigation, activeSceneId } = get();
    if (!pendingNavigation) return true;
    const projectPath = journalPath();
    // Resolve the target from the authoritative snapshot: the switch must
    // land on the scene's real saved text and title (whitespace/Unicode
    // included), never on a manufactured empty editor whose next save
    // would replace real saved prose.
    const target = useProjectStore
      .getState()
      .snapshot?.scenes.find((scene) => scene.id === pendingNavigation);
    if (!target) {
      // Missing/deleted target: refuse safely. The origin draft is kept,
      // the modal closes, and the caller surfaces the refusal.
      set({ pendingNavigation: null });
      return false;
    }
    if (activeSceneId && projectPath) {
      // The author explicitly abandoned this scene's unsaved work. The
      // discard runs after all earlier journal writes have settled and
      // re-syncs the entry's then-current generation, so an earlier write
      // can never resurrect the abandoned draft.
      cancelScheduledJournal();
      enqueueJournal(journalDiscardJob({ path: projectPath, sceneId: activeSceneId }, null));
    }
    set({
      activeSceneId: target.id,
      activeSceneTitle: target.title,
      savedText: target.text,
      draft: target.text,
      saveState: 'clean',
      saveError: null,
      pendingNavigation: null,
      recovery: null,
    });
    return true;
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
    // nothing of this scene stays pending for recovery. Sequenced after
    // earlier journal writes and re-synced, and the abandoned typing's
    // debounce is cancelled so it can never re-journal afterwards.
    const { activeSceneId } = get();
    const projectPath = journalPath();
    if (activeSceneId && projectPath) {
      cancelScheduledJournal();
      enqueueJournal(journalDiscardJob({ path: projectPath, sceneId: activeSceneId }, null));
    }
    set({ savedText: text, draft: text, saveState: 'clean', saveError: null, recovery: null });
  },

  reset() {
    // Journal entries are durable app data keyed by project+scene: closing
    // or switching projects never discards them, so a later open can still
    // offer an explicit Restore/Discard. The scoped tokens are dropped with
    // the session, and the session epoch advances: a late completion can
    // land its write, but it can never spend a closed session's generation
    // — or flip the status/error/recovery — of a fresh one, even when the
    // SAME project/scene reopens (M-A/M-B).
    cancelScheduledJournal();
    journalEpoch += 1;
    journalGenerations.clear();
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
    // Track the offered entry's generation — scoped to the project+scene
    // the offer belongs to; restores and discards use it as their
    // compare-and-swap token.
    const path = useProjectStore.getState().project?.path;
    const sceneId = record ? record.scene_id : get().activeSceneId;
    if (path && sceneId) {
      setScopedGeneration({ path, sceneId }, record ? record.generation : 0);
    }
    set({ recovery: record, journalError: null });
  },

  setJournalError(message) {
    if (message) {
      const path = useProjectStore.getState().project?.path;
      const sceneId = get().activeSceneId;
      if (path && sceneId) setScopedGeneration({ path, sceneId }, null);
      set({ journalState: 'failed', journalError: message });
    } else {
      set({ journalError: null });
    }
  },

  restoreRecovery() {
    const { recovery, activeSceneId } = get();
    const projectPath = journalPath();
    if (!recovery || !activeSceneId || !projectPath) return;
    // Defensive identity match: a record for another scene must never be
    // restorable into the current editor, even if a stale reference reaches
    // a store consumer. The banner is already scene-gated in the panel.
    if (recovery.scene_id !== activeSceneId) return;
    set({ draft: recovery.draft, saveState: 'dirty', saveError: null, recovery: null });
    // Keep the journal current with the restored draft right away: the
    // queued CAS write captures the restored draft and its base at enqueue
    // and carries the offered entry's generation.
    enqueueJournal(
      journalWriteJob(
        { path: projectPath, sceneId: activeSceneId },
        recovery.draft,
        recovery.base_text,
      ),
    );
  },

  async discardRecovery() {
    const { recovery, activeSceneId } = get();
    const projectPath = journalPath();
    if (!recovery || !activeSceneId || !projectPath) return;
    const scope = { path: projectPath, sceneId: activeSceneId };
    const epoch = journalEpoch;
    try {
      const removed = await getRecoveryApi().journalDiscard(
        projectPath,
        activeSceneId,
        recovery.generation,
      );
      // Session-scoped completion: the explicit removal still happened (the
      // author's decision stands), but a closed session's completion never
      // hides or replaces a newer session's/scene's recovery offer.
      if (epoch !== journalEpoch) return;
      if (removed) {
        setScopedGeneration(scope, 0);
        if (scopeIsActive(scope)) {
          set({ recovery: null, journalState: 'idle', journalError: null });
        }
      } else {
        // The entry was replaced meanwhile: refresh the offer from disk.
        const current = await getRecoveryApi().journalRead(projectPath, activeSceneId);
        if (epoch !== journalEpoch) return;
        setScopedGeneration(scope, current ? current.generation : 0);
        if (scopeIsActive(scope)) {
          set({ recovery: current, journalState: 'idle', journalError: null });
        }
      }
    } catch (error) {
      // The entry survived; keep offering it and surface the failure — but
      // only to a session that is still the one that decided it.
      if (epoch !== journalEpoch) return;
      setScopedGeneration(scope, null);
      if (scopeIsActive(scope)) {
        set({
          journalState: 'failed',
          journalError: error instanceof Error ? error.message : String(error),
        });
      }
    }
  },
}));

/**
 * One serialized save round trip. The save captures its origin — scene,
 * project path and editor session epoch — before the request, and both
 * completions re-verify it: a success or failure that lands after the
 * author navigated to another scene, switched/closed the project (the
 * project store swaps or clears its path synchronously before the outer
 * awaited App call resets the editor, so the path is verified here, not
 * inferred from the eventual reset), or closed-and-reopened the same scope
 * claims nothing (no flags, no journal work, no snapshot adoption) from
 * whatever the editor shows now. A save started with no open project is
 * refused: there is no origin identity a completion could verify.
 *
 * On a same-origin success the returned snapshot is hydrated into the
 * project store (the same mechanism every mutation uses), and the editor
 * adopts the backend's authoritative text — unless the author typed a
 * newer draft during the await, which stays verbatim and dirty. On a
 * same-origin failure the draft is kept, the error is surfaced, and the
 * newest same-origin draft is re-journaled; a failed save never clears
 * anything. Prose is always kept.
 */
async function persist(
  set: (partial: Partial<EditorState>) => void,
  get: () => EditorState,
): Promise<boolean> {
  const { activeSceneId, draft } = get();
  if (!activeSceneId) return false;
  const projectPath = useProjectStore.getState().project?.path ?? null;
  // A scene editor exists only inside an open project: without an origin
  // project path there is nothing to save into and no identity a completion
  // could verify. Refuse before flagging anything.
  if (projectPath === null) return false;
  const originSceneId = activeSceneId;
  const originEpoch = journalEpoch;
  set({ saveState: 'saving', saveError: null });
  try {
    const snapshot = await getApi().saveScene(originSceneId, draft);
    const currentPath = useProjectStore.getState().project?.path ?? null;
    const sameSession = journalEpoch === originEpoch;
    const sameProject = currentPath === projectPath;
    if (sameSession && sameProject) {
      // Authoritative snapshot: scene lists, canon and findings read this.
      useProjectStore.getState().hydrate(snapshot);
    }
    const s = get();
    if (sameSession && sameProject && s.activeSceneId === originSceneId) {
      const savedScene = snapshot.scenes.find((sc) => sc.id === originSceneId);
      const savedText = savedScene ? savedScene.text : draft;
      set({
        savedText,
        // A newer local draft stays verbatim and dirty.
        saveState: s.draft !== savedText ? 'dirty' : 'clean',
        saveError: null,
      });
      // Journal upkeep, ordered so newer typing can never be erased: a
      // still-dirty editor is journaled immediately with the draft and
      // origin captured AT THIS POINT (the debounce is never treated as
      // already durable), and a clean save's cleanup runs after every
      // earlier write has settled, only via the entry's exact generation.
      // A failed save never reaches either branch. Capturing here — not
      // at job execution — means a scene or project switch can never
      // retarget these jobs at another scene's entry.
      cancelScheduledJournal();
      if (s.draft !== savedText) {
        enqueueJournal(
          journalWriteJob({ path: projectPath, sceneId: originSceneId }, s.draft, savedText),
        );
      } else {
        enqueueJournal(journalCleanupJob({ path: projectPath, sceneId: originSceneId }, savedText));
      }
    }
    return true;
  } catch (error) {
    // A stale failure — the editor moved to another scene, another
    // project, a closed project, or a fresh session since this save
    // started — owns nothing: it must not flag the scene now on the desk,
    // must not cancel the new scene's pending journal write, and must not
    // file the current draft under the origin scene's journal scope (the
    // abandoned draft's entry was already handled by the explicit discard
    // decision).
    const s = get();
    const currentPath = useProjectStore.getState().project?.path ?? null;
    if (
      journalEpoch !== originEpoch ||
      s.activeSceneId !== originSceneId ||
      currentPath !== projectPath
    ) {
      return false;
    }
    // Same-origin failed save: keep the draft exactly as the author left
    // it (newer typing included), and keep the journal current so a crash
    // cannot lose it either.
    set({
      saveState: 'error',
      saveError: error instanceof Error ? error.message : String(error),
    });
    cancelScheduledJournal();
    // A failed save on a CLEAN editor has nothing unsaved to protect: it
    // must never issue a clear-capable write (draft == base), which at the
    // offered entry's generation would erase an undecided crash draft with
    // no author decision (I-J). Ctrl+S is reachable when clean.
    if (s.draft !== s.savedText) {
      enqueueJournal(
        journalWriteJob({ path: projectPath, sceneId: originSceneId }, s.draft, s.savedText),
      );
    }
    return false;
  }
}
