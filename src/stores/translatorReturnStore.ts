/**
 * Translator-return store (issue #98): the typed note list with derived
 * target statuses, file imports and explicit decisions. Every async
 * response is bound to the project it was started for (the #95 async
 * generation ruling): a response that arrives after a project switch is
 * dropped, the project store is only hydrated by results that still belong
 * to the open project, and errors never leak across projects.
 */
import { create } from 'zustand';
import type {
  TranslatorImportReport,
  TranslatorImportResult,
  TranslatorNoteDecisionWire,
  TranslatorNoteView,
} from '../lib/translatorReturnApi';
import { getTranslatorApi } from '../lib/translatorReturnApi';
import { useProjectStore } from './projectStore';

export type TranslatorListStatus = 'idle' | 'loading' | 'ready' | 'error';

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

export const useTranslatorReturnStore = create<TranslatorReturnState>((set, get) => {
  let generation = 0;
  const projectPath = () => useProjectStore.getState().project?.path ?? null;
  const isCurrent = (request: number, path: string): boolean => {
    if (request !== generation) return false;
    if (projectPath() !== path) {
      get().clear();
      return false;
    }
    return true;
  };

  return {
    notes: null,
    status: 'idle',
    error: null,
    working: false,
    lastReport: null,

    async refresh() {
      const path = projectPath();
      if (!path) {
        set({ status: 'error', error: 'Open a project before reviewing translator notes.' });
        return false;
      }
      const request = ++generation;
      set({ status: 'loading', error: null });
      try {
        const notes = await getTranslatorApi().listNotes(path);
        if (!isCurrent(request, path)) return false;
        set({ notes, status: 'ready', error: null });
        return true;
      } catch (error) {
        if (!isCurrent(request, path)) return false;
        set({
          status: 'error',
          error: error instanceof Error ? error.message : String(error),
        });
        return false;
      }
    },

    async importNotes(path) {
      const project = projectPath();
      if (!project) {
        set({ error: 'Open a project before importing translator notes.' });
        return null;
      }
      const request = ++generation;
      set({ working: true, error: null });
      try {
        const result = await getTranslatorApi().importNotes(path, project);
        if (!isCurrent(request, project)) return null;
        if (result.snapshot.project.path !== project) {
          throw new Error('Imported notes belong to a different project; refresh the queue.');
        }
        useProjectStore.getState().hydrate(result.snapshot);
        set({ working: false, lastReport: result.report, error: null });
        // The typed list carries derived statuses; re-read it now.
        void get().refresh();
        return result;
      } catch (error) {
        if (!isCurrent(request, project)) return null;
        set({ working: false, error: error instanceof Error ? error.message : String(error) });
        return null;
      }
    },

    async decide(id, decision) {
      const project = projectPath();
      if (!project) {
        set({ error: 'Open a project before deciding translator notes.' });
        return false;
      }
      const request = ++generation;
      set({ working: true, error: null });
      try {
        const snapshot = await getTranslatorApi().decideNote(id, decision, project);
        if (!isCurrent(request, project)) return false;
        if (snapshot.project.path !== project) {
          throw new Error('The decision belongs to a different project; refresh the queue.');
        }
        useProjectStore.getState().hydrate(snapshot);
        set({ working: false, error: null });
        void get().refresh();
        return true;
      } catch (error) {
        if (!isCurrent(request, project)) return false;
        set({ working: false, error: error instanceof Error ? error.message : String(error) });
        return false;
      }
    },

    clear() {
      generation += 1;
      set({ notes: null, status: 'idle', error: null, working: false, lastReport: null });
    },
  };
});

/** Test seam: back to "nothing imported, nothing listed". */
export function resetTranslatorReturnStore(): void {
  useTranslatorReturnStore.setState({
    notes: null,
    status: 'idle',
    error: null,
    working: false,
    lastReport: null,
  });
}
