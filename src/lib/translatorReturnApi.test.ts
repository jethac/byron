/**
 * Translator-return API wire contract (#98): the typed IPC bindings send
 * exactly the registered commands with `project_path` bindings and validate
 * response shapes like the generic api layer does.
 */
import { describe, expect, it } from 'vitest';
import { TranslatorReturnApi, type TranslatorNoteView } from './translatorReturnApi';
import { emptySnapshot, makeScene, fakeInvoke } from '../test/fixtures';
import type { ProjectSnapshot } from '@contract/snapshot';

function view(partial: Partial<TranslatorNoteView> = {}): TranslatorNoteView {
  return {
    proposal_id: 'translator_note:tn-1',
    record: {
      note_id: 'tn-1',
      target_kind: 'fact',
      target_id: 'fact-status',
      note: 'Exact note.',
      source: null,
      expect: null,
      format_version: 1,
    },
    decision: null,
    target_status: 'verified',
    ...partial,
  };
}

function snapshot(): ProjectSnapshot {
  return emptySnapshot({ scenes: [makeScene({ id: 'S1', position: { book: 1, chapter: 1, scene: 1 }, title: 'One' })] });
}

describe('TranslatorReturnApi wire contract', () => {
  it('imports with the file path and the canonical project binding', async () => {
    const { fn, calls } = fakeInvoke(() => ({
      report: { total: 1, imported: 1, duplicates: 0 },
      snapshot: snapshot(),
    }));
    const api = new TranslatorReturnApi(fn);
    const result = await api.importNotes('/returns.jsonl', '/tmp/series.byron');
    expect(result.report.imported).toBe(1);
    expect(result.snapshot.project.title).toBe('Test Series');
    expect(calls[0]).toEqual({
      cmd: 'import_translator_notes',
      args: { path: '/returns.jsonl', project_path: '/tmp/series.byron' },
    });
  });

  it('lists notes with the project binding and passes typed views through', async () => {
    const { fn, calls } = fakeInvoke(() => [view()]);
    const api = new TranslatorReturnApi(fn);
    const notes = await api.listNotes('/tmp/series.byron');
    expect(notes).toHaveLength(1);
    expect(notes[0]?.proposal_id).toBe('translator_note:tn-1');
    expect(notes[0]?.target_status).toBe('verified');
    expect(calls[0]).toEqual({
      cmd: 'list_translator_notes',
      args: { project_path: '/tmp/series.byron' },
    });
  });

  it('decides with the bound project path and validates the snapshot', async () => {
    const { fn, calls } = fakeInvoke(() => snapshot());
    const api = new TranslatorReturnApi(fn);
    const decided = await api.decideNote('translator_note:tn-1', 'resolve', '/tmp/series.byron');
    expect(decided.project.title).toBe('Test Series');
    expect(calls[0]).toEqual({
      cmd: 'decide_translator_note',
      args: { id: 'translator_note:tn-1', decision: 'resolve', project_path: '/tmp/series.byron' },
    });
  });

  it('rejects malformed reports, lists and snapshots with clear errors', async () => {
    const api = new TranslatorReturnApi(fakeInvoke(() => ({ unexpected: true })).fn);
    await expect(api.importNotes('/r', '/p')).rejects.toThrow(/Malformed snapshot/);
    const badList = new TranslatorReturnApi(fakeInvoke(() => [{ proposal_id: 'x' }]).fn);
    await expect(badList.listNotes('/p')).rejects.toThrow(/Malformed translator note list/);
    const badDecide = new TranslatorReturnApi(fakeInvoke(() => ({ nope: 1 })).fn);
    await expect(badDecide.decideNote('x', 'reject', '/p')).rejects.toThrow(/Malformed snapshot/);
  });

  it('normalizes backend string errors into Error objects', async () => {
    const api = new TranslatorReturnApi(
      fakeInvoke(() => ({})).fn,
    );
    const failing = new TranslatorReturnApi(() =>
      Promise.reject('project binding mismatch'),
    );
    await expect(failing.listNotes('/p')).rejects.toThrow(/project binding mismatch/);
    await expect(api.listNotes('/p')).rejects.toThrow(/Malformed translator note list/);
  });
});
