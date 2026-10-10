/**
 * Divergence review store (issue #95): holds the latest comparison report
 * for the open fix-it project. Both a failed compare and a failed record
 * keep the previous report and surface the error — the review state is
 * never dropped silently.
 */
import { create } from 'zustand';
import type { DivergenceDecisionInput, DivergenceReport } from '../lib/divergenceApi';
import { getDivergenceApi } from '../lib/divergenceApi';
import { useProjectStore } from './projectStore';

export type DivergenceStatus = 'idle' | 'loading' | 'ready' | 'error';

export interface DivergenceState {
  report: DivergenceReport | null;
  status: DivergenceStatus;
  error: string | null;
  /** True while a decision record is in flight. */
  working: boolean;

  compare(): Promise<boolean>;
  record(decision: DivergenceDecisionInput): Promise<boolean>;
  clear(): void;
}

export const useDivergenceStore = create<DivergenceState>((set, get) => {
  let generation = 0;
  const projectPath = () => useProjectStore.getState().snapshot?.project.path ?? null;
  const isCurrent = (request: number, path: string): boolean => {
    if (request !== generation) return false;
    if (projectPath() !== path) {
      get().clear();
      return false;
    }
    return true;
  };
  return {
    report: null,
    status: 'idle',
    error: null,
    working: false,

    async compare() {
      const path = projectPath();
      if (!path) {
        set({ status: 'error', error: 'Open a project before comparing its reference.' });
        return false;
      }
      const request = ++generation;
      set({ status: 'loading', error: null });
      try {
        const report = await getDivergenceApi().compareDivergences();
        if (!isCurrent(request, path)) return false;
        if (report.working_path !== path) throw new Error('Comparison belongs to a different project; compare again.');
        set({ report, status: 'ready', error: null });
        return true;
      } catch (error) {
        if (!isCurrent(request, path)) return false;
        set({ status: 'error', error: error instanceof Error ? error.message : String(error) });
        return false;
      }
    },

    async record(decision) {
      const path = projectPath();
      if (!path || path !== decision.working_path) {
        set({ error: 'This decision belongs to a different project; compare the current project first.' });
        return false;
      }
      const request = ++generation;
      set({ working: true, error: null });
      try {
        const report = await getDivergenceApi().recordDivergenceDecision(decision);
        if (!isCurrent(request, path)) return false;
        if (report.working_path !== path) throw new Error('Recorded decision belongs to a different project; compare again.');
        set({ report, status: 'ready', error: null, working: false });
        return true;
      } catch (error) {
        if (!isCurrent(request, path)) return false;
        set({ working: false, error: error instanceof Error ? error.message : String(error) });
        return false;
      }
    },

    clear() {
      generation += 1;
      set({ report: null, status: 'idle', error: null, working: false });
    },
  };
});

/** Test seam: back to "nothing compared". */
export function resetDivergenceStore(): void {
  useDivergenceStore.getState().clear();
}
