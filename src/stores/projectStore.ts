/**
 * Project lifecycle store: create/open/fork/check plus snapshot hydration.
 * Every mutation returns a full snapshot; the store replaces its state with
 * whatever the backend reports.
 */
import { create } from 'zustand';
import type { ProjectKind, ProjectSnapshot } from '@contract/snapshot';
import { getApi } from './apiHolder';

export type ProjectStatus = 'idle' | 'loading' | 'ready' | 'error';

export interface ProjectState {
  project: ProjectSnapshot['project'] | null;
  snapshot: ProjectSnapshot | null;
  status: ProjectStatus;
  error: string | null;
  /** True while a mutation (save/upsers/fork/check) is in flight. */
  mutating: boolean;

  hydrate(snapshot: ProjectSnapshot): void;
  createSeries(params: { path: string; title: string; kind: ProjectKind }): Promise<boolean>;
  openSeries(path: string): Promise<boolean>;
  forkSeries(path: string, title: string): Promise<boolean>;
  checkSeries(): Promise<boolean>;
  captureNote(body: string): Promise<boolean>;
  /** Applies any snapshot-returning operation; returns success. */
  apply(operation: () => Promise<ProjectSnapshot>): Promise<boolean>;
  clearError(): void;
  close(): void;
}

export const useProjectStore = create<ProjectState>((set, get) => ({
  project: null,
  snapshot: null,
  status: 'idle',
  error: null,
  mutating: false,

  hydrate(snapshot) {
    set({ project: snapshot.project, snapshot, status: 'ready', error: null });
  },

  async apply(operation) {
    set({ mutating: true, error: null });
    try {
      const snapshot = await operation();
      get().hydrate(snapshot);
      return true;
    } catch (error) {
      set({ error: error instanceof Error ? error.message : String(error) });
      return false;
    } finally {
      set({ mutating: false });
    }
  },

  async createSeries(params) {
    set({ status: 'loading', error: null });
    const ok = await get().apply(() => getApi().createSeries(params));
    if (!ok) set({ status: 'error' });
    return ok;
  },

  async openSeries(path) {
    set({ status: 'loading', error: null });
    const ok = await get().apply(() => getApi().openSeries(path));
    if (!ok) set({ status: 'error' });
    return ok;
  },

  async forkSeries(path, title) {
    return get().apply(() => getApi().forkSeries(path, title));
  },

  async checkSeries() {
    return get().apply(() => getApi().checkSeries());
  },

  async captureNote(body) {
    return get().apply(() => getApi().captureNote(body));
  },

  clearError() {
    set({ error: null });
  },

  close() {
    set({ project: null, snapshot: null, status: 'idle', error: null, mutating: false });
  },
}));
