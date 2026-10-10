/**
 * Typed Tauri IPC bindings for the divergence lane (issue #95). Kept
 * separate from the coordinator-owned generic api.ts: same invoke seam and
 * error normalization, own holder so behavior tests inject without shared
 * file edits. The backend returns the fresh report from both commands.
 */
import { invoke } from '@tauri-apps/api/core';
import { toError } from './api';
import { isTauriAvailable } from './ipc';
import type { Fact } from '@contract/snapshot';

export type DivergenceInvokeFn = (cmd: string, args?: Record<string, unknown>) => Promise<unknown>;

export type DivergenceKind = 'unchanged' | 'added' | 'removed' | 'changed';

/** A recorded author decision attached to a comparison row. */
export interface DivergenceDecisionState {
  id: string;
  status: string;
  stale: boolean;
  reason: string;
  recorded_at: string;
  /** Reference identity the decision was recorded against. */
  source_path: string;
  /** Originating working project (history only; never gates staleness). */
  working_path: string;
  source_version: unknown | null;
  working_version: unknown | null;
}

export interface DivergenceRow {
  fact_id: string;
  kind: DivergenceKind;
  source?: Fact | null;
  working?: Fact | null;
  /** Canonical names resolved independently from each read-only side. */
  source_labels?: { subject: string; object_entity: string | null } | null;
  working_labels?: { subject: string; object_entity: string | null } | null;
  source_version: unknown | null;
  working_version: unknown | null;
  decision?: DivergenceDecisionState | null;
}

export interface DivergenceReport {
  working_path: string;
  source_path: string;
  source_title: string;
  compared_at: string;
  rows: DivergenceRow[];
}

export interface DivergenceDecisionInput {
  fact_id: string;
  status: 'accepted' | 'rejected';
  reason: string;
  source_version: unknown | null;
  working_version: unknown | null;
  /** Canonical reference path the comparison was taken against. */
  source_path: string;
  working_path: string;
}

export const DIVERGENCE_COMMAND_NAMES = [
  'compare_divergences',
  'record_divergence_decision',
] as const;

function isReport(value: unknown): value is DivergenceReport {
  if (typeof value !== 'object' || value === null) return false;
  const record = value as Record<string, unknown>;
  return typeof record['working_path'] === 'string' && Array.isArray(record['rows']);
}

export class DivergenceApi {
  constructor(private readonly invokeFn: DivergenceInvokeFn) {}

  async compareDivergences(): Promise<DivergenceReport> {
    try {
      const report = await this.invokeFn('compare_divergences', {});
      if (!isReport(report)) {
        throw new Error('Malformed divergence report from compare_divergences');
      }
      return report;
    } catch (error) {
      throw toError(error);
    }
  }

  async recordDivergenceDecision(decision: DivergenceDecisionInput): Promise<DivergenceReport> {
    try {
      const report = await this.invokeFn('record_divergence_decision', { decision });
      if (!isReport(report)) {
        throw new Error('Malformed divergence report from record_divergence_decision');
      }
      return report;
    } catch (error) {
      throw toError(error);
    }
  }
}

const unavailableInvoke: DivergenceInvokeFn = (cmd) =>
  Promise.reject(new Error(`Tauri backend unavailable: cannot run "${cmd}" outside the desktop app.`));

const defaultApi = new DivergenceApi(
  isTauriAvailable() ? (cmd, args) => invoke(cmd, args) : unavailableInvoke,
);

let current: DivergenceApi = defaultApi;

export function getDivergenceApi(): DivergenceApi {
  return current;
}

export function setDivergenceApi(api: DivergenceApi): void {
  current = api;
}

/** Restore the default (real or unavailable) divergence IPC api. */
export function resetDivergenceApi(): void {
  current = defaultApi;
}
