/**
 * Typed Tauri IPC bindings for the translator-return lane (issue #98).
 * Kept separate from the coordinator-owned generic api.ts: same invoke seam
 * and error normalization, own holder so behavior tests inject without
 * shared file edits. Import/list/decide are all bound to the open project
 * by canonical path; the backend re-verifies that binding under the studio
 * lock.
 */
import { invoke } from '@tauri-apps/api/core';
import { toError } from './api';
import { isTauriAvailable } from './ipc';
import type { ProjectSnapshot } from '@contract/snapshot';

export type TranslatorReturnInvokeFn = (
  cmd: string,
  args?: Record<string, unknown>,
) => Promise<unknown>;

export interface TranslatorImportReport {
  total: number;
  imported: number;
  duplicates: number;
}

/** Optional expected target evidence carried with the note. */
export interface TranslatorExpect {
  fact_fingerprint?: string | null;
}

/** The immutable typed payload — exactly what the return file carried. */
export interface TranslatorNoteRecord {
  note_id: string;
  target_kind: 'fact' | 'chunk';
  target_id: string;
  note: string;
  source?: Record<string, unknown> | null;
  expect?: TranslatorExpect | null;
  format_version: number;
}

/** Derived on every read by the backend; never stored with the note. */
export type TranslatorTargetStatus = 'verified' | 'unverified' | 'edited' | 'missing';

export interface TranslatorNoteView {
  proposal_id: string;
  record: TranslatorNoteRecord;
  /** null while pending; otherwise the recorded decision. */
  decision: 'accepted' | 'rejected' | 'edited' | 'stale' | null;
  target_status: TranslatorTargetStatus;
}

export interface TranslatorImportResult {
  report: TranslatorImportReport;
  snapshot: ProjectSnapshot;
}

export type TranslatorNoteDecisionWire = 'resolve' | 'reject';

export const TRANSLATOR_COMMAND_NAMES = [
  'import_translator_notes',
  'list_translator_notes',
  'decide_translator_note',
] as const;

const TARGET_STATUSES: ReadonlySet<string> = new Set([
  'verified',
  'unverified',
  'edited',
  'missing',
]);

function isRecord(value: unknown): value is Record<string, unknown> {
  return typeof value === 'object' && value !== null;
}

function isSnapshot(value: unknown): value is ProjectSnapshot {
  return isRecord(value) && isRecord(value['project']);
}

function isReport(value: unknown): value is TranslatorImportReport {
  return (
    isRecord(value) &&
    typeof value['total'] === 'number' &&
    typeof value['imported'] === 'number' &&
    typeof value['duplicates'] === 'number'
  );
}

function isView(value: unknown): value is TranslatorNoteView {
  if (!isRecord(value)) return false;
  const record = value['record'];
  return (
    typeof value['proposal_id'] === 'string' &&
    isRecord(record) &&
    typeof record['note_id'] === 'string' &&
    typeof record['target_kind'] === 'string' &&
    typeof record['target_id'] === 'string' &&
    typeof record['note'] === 'string' &&
    (value['decision'] === null || typeof value['decision'] === 'string') &&
    typeof value['target_status'] === 'string' &&
    TARGET_STATUSES.has(String(value['target_status']))
  );
}

export class TranslatorReturnApi {
  constructor(private readonly invokeFn: TranslatorReturnInvokeFn) {}

  async importNotes(path: string, projectPath: string): Promise<TranslatorImportResult> {
    try {
      const result = await this.invokeFn('import_translator_notes', {
        path,
        project_path: projectPath,
      });
      if (!isRecord(result) || !isReport(result['report']) || !isSnapshot(result['snapshot'])) {
        throw new Error('Malformed snapshot from import_translator_notes');
      }
      return result as unknown as TranslatorImportResult;
    } catch (error) {
      throw toError(error);
    }
  }

  async listNotes(projectPath: string): Promise<TranslatorNoteView[]> {
    try {
      const notes = await this.invokeFn('list_translator_notes', { project_path: projectPath });
      if (!Array.isArray(notes) || !notes.every(isView)) {
        throw new Error('Malformed translator note list from list_translator_notes');
      }
      return notes as TranslatorNoteView[];
    } catch (error) {
      throw toError(error);
    }
  }

  async decideNote(
    id: string,
    decision: TranslatorNoteDecisionWire,
    projectPath: string,
  ): Promise<ProjectSnapshot> {
    try {
      const snapshot = await this.invokeFn('decide_translator_note', {
        id,
        decision,
        project_path: projectPath,
      });
      if (!isSnapshot(snapshot)) {
        throw new Error('Malformed snapshot from decide_translator_note');
      }
      return snapshot;
    } catch (error) {
      throw toError(error);
    }
  }
}

const unavailableInvoke: TranslatorReturnInvokeFn = (cmd) =>
  Promise.reject(
    new Error(`Tauri backend unavailable: cannot run "${cmd}" outside the desktop app.`),
  );

const defaultApi = new TranslatorReturnApi(
  isTauriAvailable() ? (cmd, args) => invoke(cmd, args) : unavailableInvoke,
);

let current: TranslatorReturnApi = defaultApi;

export function getTranslatorApi(): TranslatorReturnApi {
  return current;
}

export function setTranslatorApi(api: TranslatorReturnApi): void {
  current = api;
}

/** Restore the default (real or unavailable) translator-return IPC api. */
export function resetTranslatorApi(): void {
  current = defaultApi;
}
