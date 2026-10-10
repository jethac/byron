/**
 * Translator-return store (issue #98): the typed note list with derived
 * target statuses, file imports and explicit decisions. Ownership is split
 * (#98 corrective ruling): reads own `status`/`notes`, mutations own
 * `working`, and a dropped response never writes a flag it does not own —
 * an interleaved read can never stick a mutation's `working`, a failed
 * mutation can never stick a read's `loading`, and a read that started
 * before a newer list write can never overwrite it. Every async response is
 * bound to the project it was started for, and that binding is enforced by
 * the store itself, not just React cleanup: a project switch, close or
 * same-path reopen invalidates every in-flight response and drops the
 * previous project's list.
 */
import { create } from "zustand";
import type {
  TranslatorImportReport,
  TranslatorImportResult,
  TranslatorNoteDecisionWire,
  TranslatorNoteView,
} from "../lib/translatorReturnApi";
import { getTranslatorApi } from "../lib/translatorReturnApi";
import { useProjectStore } from "./projectStore";

export type TranslatorListStatus = "idle" | "loading" | "ready" | "error";

export interface TranslatorReturnState {
  notes: TranslatorNoteView[] | null;
  status: TranslatorListStatus;
  error: string | null;
  /** True while an import or decision is in flight. */
  working: boolean;
  /** The report of the last successful import (duplicates included). */
  lastReport: TranslatorImportReport | null;

  /** Re-reads the typed list with freshly derived target statuses. */
  refresh(): Promise<boolean>;
  /** Imports a translator-returns JSONL file for the open project. */
  importNotes(path: string): Promise<TranslatorImportResult | null>;
  /** Resolves or rejects one pending note explicitly. */
  decide(id: string, decision: TranslatorNoteDecisionWire): Promise<boolean>;
  clear(): void;
}

export const useTranslatorReturnStore = create<TranslatorReturnState>(
  (set, get) => {
    // Separate read and mutation ownership (#98 corrective ruling I1):
    // reads (list refreshes) own `status`/`notes`; mutations (import/decide)
    // own `working`. A response dropped by its own generation check writes
    // nothing, so overlapping requests always converge.
    let readGeneration = 0;
    let mutationGeneration = 0;
    /** Which role produced the current `error`: a settling read only clears
     * its own failures, so a mutation error stays visible with a usable
     * retry even when an interrupted initial load lands later. */
    let errorOwner: "read" | "mutation" | null = null;

    const projectPath = () => useProjectStore.getState().project?.path ?? null;
    const isCurrentRead = (request: number, path: string): boolean =>
      request === readGeneration && projectPath() === path;
    const isCurrentMutation = (request: number, path: string): boolean =>
      request === mutationGeneration && projectPath() === path;

    const readFailed = (message: string) => {
      errorOwner = "read";
      set({ status: "error", error: message });
    };
    const readSettled = (notes: TranslatorNoteView[]) => {
      if (errorOwner === "read") {
        errorOwner = null;
        set({ notes, status: "ready", error: null });
        return;
      }
      set({ notes, status: "ready" });
    };
    const mutationFailed = (message: string) => {
      errorOwner = "mutation";
      set({ working: false, error: message });
    };

    // Project scope is enforced by the store itself (#98 corrective ruling:
    // the old list must never be displayed under a new path even without
    // React cleanup). Any project change — open, close, switch, same-path
    // close/reopen — invalidates every in-flight response and resets the
    // view before anything stale can be shown. A same-path snapshot hydrate
    // from a successful import/decision does not fire this (path unchanged).
    let boundPath = projectPath();
    useProjectStore.subscribe((state) => {
      const path = state.project?.path ?? null;
      if (path === boundPath) return;
      boundPath = path;
      get().clear();
    });

    return {
      notes: null,
      status: "idle",
      error: null,
      working: false,
      lastReport: null,

      async refresh() {
        const path = projectPath();
        if (!path) {
          readFailed("Open a project before reviewing translator notes.");
          return false;
        }
        const request = ++readGeneration;
        set({
          status: "loading",
          error: errorOwner === "read" ? null : get().error,
        });
        try {
          const notes = await getTranslatorApi().listNotes(path);
          if (!isCurrentRead(request, path)) return false;
          readSettled(notes);
          return true;
        } catch (error) {
          if (!isCurrentRead(request, path)) return false;
          readFailed(error instanceof Error ? error.message : String(error));
          return false;
        }
      },

      async importNotes(path) {
        const project = projectPath();
        if (!project) {
          errorOwner = "mutation";
          set({ error: "Open a project before importing translator notes." });
          return null;
        }
        const request = ++mutationGeneration;
        errorOwner = null;
        set({ working: true, error: null });
        try {
          const result = await getTranslatorApi().importNotes(path, project);
          if (!isCurrentMutation(request, project)) return null;
          if (result.snapshot.project.path !== project) {
            throw new Error(
              "Imported notes belong to a different project; refresh the queue.",
            );
          }
          useProjectStore.getState().hydrate(result.snapshot);
          errorOwner = null;
          set({ working: false, lastReport: result.report, error: null });
          // The typed list carries derived statuses; re-read it now. This
          // read supersedes any older in-flight read, so a pre-import list
          // can never overwrite the post-import queue.
          void get().refresh();
          return result;
        } catch (error) {
          if (!isCurrentMutation(request, project)) return null;
          mutationFailed(
            error instanceof Error ? error.message : String(error),
          );
          return null;
        }
      },

      async decide(id, decision) {
        const project = projectPath();
        if (!project) {
          errorOwner = "mutation";
          set({ error: "Open a project before deciding translator notes." });
          return false;
        }
        const request = ++mutationGeneration;
        errorOwner = null;
        set({ working: true, error: null });
        try {
          const snapshot = await getTranslatorApi().decideNote(
            id,
            decision,
            project,
          );
          if (!isCurrentMutation(request, project)) return false;
          if (snapshot.project.path !== project) {
            throw new Error(
              "The decision belongs to a different project; refresh the queue.",
            );
          }
          useProjectStore.getState().hydrate(snapshot);
          errorOwner = null;
          set({ working: false, error: null });
          // The typed list carries the recorded decision; re-read it now,
          // superseding any older in-flight read.
          void get().refresh();
          return true;
        } catch (error) {
          if (!isCurrentMutation(request, project)) return false;
          mutationFailed(
            error instanceof Error ? error.message : String(error),
          );
          return false;
        }
      },

      clear() {
        readGeneration += 1;
        mutationGeneration += 1;
        errorOwner = null;
        set({
          notes: null,
          status: "idle",
          error: null,
          working: false,
          lastReport: null,
        });
      },
    };
  },
);

/** Test seam: back to "nothing imported, nothing listed", in-flight responses invalidated. */
export function resetTranslatorReturnStore(): void {
  useTranslatorReturnStore.getState().clear();
}
