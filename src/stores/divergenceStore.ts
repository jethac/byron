/**
 * Divergence review store (issue #95): holds the latest comparison report
 * for the open fix-it project. Both a failed compare and a failed record
 * keep the previous report and surface the error — the review state is
 * never dropped silently.
 */
import { create } from 'zustand';
import type { DivergenceDecisionInput, DivergenceReport } from '../lib/divergenceApi';
import { getDivergenceApi } from '../lib/divergenceApi';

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

export const useDivergenceStore = create<DivergenceState>((set) => ({
  report: null,
  status: 'idle',
  error: null,
  working: false,

  async compare() {
    set({ status: 'loading', error: null });
    try {
      const report = await getDivergenceApi().compareDivergences();
      set({ report, status: 'ready', error: null });
      return true;
    } catch (error) {
      set({ status: 'error', error: error instanceof Error ? error.message : String(error) });
      return false;
    }
  },

  async record(decision) {
    set({ working: true, error: null });
    try {
      const report = await getDivergenceApi().recordDivergenceDecision(decision);
      set({ report, status: 'ready', error: null, working: false });
      return true;
    } catch (error) {
      set({ working: false, error: error instanceof Error ? error.message : String(error) });
      return false;
    }
  },

  clear() {
    set({ report: null, status: 'idle', error: null, working: false });
  },
}));

/** Test seam: back to "nothing compared". */
export function resetDivergenceStore(): void {
  useDivergenceStore.setState({ report: null, status: 'idle', error: null, working: false });
}
