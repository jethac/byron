/**
 * Recovery API tests: command mapping, argument shapes, null handling and
 * error normalisation for the journal/restore commands (#94).
 */
import { describe, expect, it } from 'vitest';
import { RecoveryApi } from './recoveryApi';
import type { InvokeFn } from './api';

const SNAPSHOT = {
  project: { path: '/tmp/restored.byron', title: 'R', kind: 'original', source_path: null },
  scenes: [],
  entities: [],
  aliases: [],
  facts: [],
  threads: [],
  notebook: [],
  findings: [],
  plans: [],
  markers: [],
  phases: [],
  proposals: [],
};

function recording(responder: (cmd: string, args: Record<string, unknown>) => unknown) {
  const calls: { cmd: string; args: Record<string, unknown> }[] = [];
  const fn: InvokeFn = (cmd, args) => {
    calls.push({ cmd, args: args ?? {} });
    return Promise.resolve(responder(cmd, args ?? {}));
  };
  return { api: new RecoveryApi(fn), calls };
}

describe('RecoveryApi', () => {
  it('journals drafts with snake_case command names and arguments', async () => {
    const { api, calls } = recording(() => ({
      version: 1, project_path: '/tmp/p.byron', scene_id: 'S1', draft: '東京 \t\n', base_text: 'base', updated_at: 1, generation: 1,
    }));
    const written = await api.journalRecord('/tmp/p.byron', 'S1', '東京 \t\n', 'base', 0);
    expect(written.generation).toBe(1);
    expect(calls).toEqual([
      {
        cmd: 'journal_record',
        args: { project_path: '/tmp/p.byron', scene_id: 'S1', draft: '東京 \t\n', base_text: 'base', expected_generation: 0 },
      },
    ]);
  });

  it('normalises a missing journal entry to null and a record to its shape', async () => {
    const recordShape = { version: 1, project_path: '/p', scene_id: 'S1', draft: 'x', base_text: 'y', updated_at: 5 };
    const { api, calls } = recording((_cmd, args) =>
      (args as { scene_id: string }).scene_id === 'S2' ? recordShape : null,
    );
    expect(await api.journalRead('/tmp/p.byron', 'S1')).toBeNull();
    expect(calls[0]).toEqual({ cmd: 'journal_read', args: { project_path: '/tmp/p.byron', scene_id: 'S1' } });
    const record = await api.journalRead('/tmp/p.byron', 'S2');
    expect(record).not.toBeNull();
    expect(record?.draft).toBe('x');
    expect(record?.base_text).toBe('y');
  });

  it('lists summaries, confirms exactly and discards explicitly', async () => {
    const { api, calls } = recording((cmd) => {
      if (cmd === 'journal_list') return [{ scene_id: 'S9', updated_at: 7, draft_bytes: 3 }];
      if (cmd === 'journal_confirm' || cmd === 'journal_discard') return true;
      return null;
    });
    expect(await api.journalList('/p')).toEqual([{ scene_id: 'S9', updated_at: 7, draft_bytes: 3 }]);
    expect(await api.journalConfirm('/p', 'S1', 'saved', 4)).toBe(true);
    expect(await api.journalDiscard('/p', 'S1', 4)).toBe(true);
    expect(calls.map((c) => c.cmd)).toEqual(['journal_list', 'journal_confirm', 'journal_discard']);
    expect(calls[1]?.args).toEqual({ project_path: '/p', scene_id: 'S1', saved_text: 'saved', expected_generation: 4 });
    expect(calls[2]?.args).toEqual({ project_path: '/p', scene_id: 'S1', expected_generation: 4 });
  });

  it('restore_checkpoint sends the project path, commit and destination', async () => {
    const { api, calls } = recording(() => SNAPSHOT);
    const snapshot = await api.restoreCheckpoint('/p', 'abc123', '/dest.byron');
    expect(snapshot.project.path).toBe('/tmp/restored.byron');
    expect(calls[0]).toEqual({
      cmd: 'restore_checkpoint',
      args: { project_path: '/p', commit_id: 'abc123', destination: '/dest.byron' },
    });
  });

  it('normalises string and object rejections into Errors', async () => {
    const stringError: InvokeFn = () => Promise.reject('plain string');
    await expect(new RecoveryApi(stringError).journalList('/p')).rejects.toThrow('plain string');
    const objError: InvokeFn = () => Promise.reject({ message: 'storage unavailable' });
    await expect(new RecoveryApi(objError).journalDiscard('/p', 'S1', 1)).rejects.toThrow(
      'storage unavailable',
    );
  });
});
