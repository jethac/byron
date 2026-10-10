/**
 * Divergence review store (issue #95): holds the latest comparison report
 * for the open fix-it project. Both a failed compare and a failed record
 * keep the previous report and surface the error — the review state is
 * never dropped silently. Overlapping compare/record operations own their
 * transient flags by request generation: a superseded response can never
 * clear a newer operation's loading/working state or resurrect an old
 * project, and a record supersededing a compare settles its status so no
 * 'loading' can outlive the compare that set it.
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
  /** Request id of the latest record(); it owns the `working` flag. */
  let recordRequest = 0;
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
      recordRequest = request;
      // This record supersedes any in-flight compare, whose response will be
      // dropped: settle the compare-owned status right away so 'loading'
      // cannot outlive the compare that set it (the review report stays).
      const patch: Partial<DivergenceState> = { working: true, error: null };
      if (get().status === 'loading') {
        patch.status = get().report ? 'ready' : 'idle';
      }
      set(patch);
      try {
        const report = await getDivergenceApi().recordDivergenceDecision(decision);
        if (!isCurrent(request, path)) {
          // Dropped by a newer compare (or clear): if no newer record owns
          // `working`, this dead response must still settle it.
          if (recordRequest === request) set({ working: false });
          return false;
        }
        if (report.working_path !== path) throw new Error('Recorded decision belongs to a different project; compare again.');
        set({ report, status: 'ready', error: null, working: false });
        return true;
      } catch (error) {
        if (!isCurrent(request, path)) {
          if (recordRequest === request) set({ working: false });
          return false;
        }
        set({ working: false, error: error instanceof Error ? error.message : String(error) });
        return false;
      }
    },

    clear() {
      generation += 1;
      recordRequest = 0;
      set({ report: null, status: 'idle', error: null, working: false });
    },
  };
});

/** Test seam: back to "nothing compared". */
export function resetDivergenceStore(): void {
  useDivergenceStore.getState().clear();
}
