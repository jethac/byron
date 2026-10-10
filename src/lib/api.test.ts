import { describe, expect, it } from 'vitest';
import { ByronApi, toError } from './api';
import { emptySnapshot, fakeInvoke } from '../test/fixtures';

const snapshot = emptySnapshot();

describe('ByronApi', () => {
  it('invokes create_series with path, title and kind', async () => {
    const { fn, calls } = fakeInvoke(() => snapshot);
    const api = new ByronApi(fn);
    await api.createSeries({ path: '/tmp/s.byron', title: 'T', kind: 'source' });
    expect(calls).toEqual([
      { cmd: 'create_series', args: { path: '/tmp/s.byron', title: 'T', kind: 'source' } },
    ]);
  });

  it('invokes open_series with a path', async () => {
    const { fn, calls } = fakeInvoke(() => snapshot);
    const api = new ByronApi(fn);
    await api.openSeries('/tmp/s.byron');
    expect(calls).toEqual([{ cmd: 'open_series', args: { path: '/tmp/s.byron' } }]);
  });

  it('invokes get_snapshot and check_series with empty args', async () => {
    const { fn, calls } = fakeInvoke(() => snapshot);
    const api = new ByronApi(fn);
    await api.getSnapshot();
    await api.checkSeries();
    expect(calls.map((c) => c.cmd)).toEqual(['get_snapshot', 'check_series']);
    expect(calls[0]?.args).toEqual({});
    expect(calls[1]?.args).toEqual({});
  });

  it('invokes create_scene with title and position object', async () => {
    const { fn, calls } = fakeInvoke(() => snapshot);
    const api = new ByronApi(fn);
    await api.createScene('Cold open', { book: 1, chapter: 2, scene: 3 });
    expect(calls).toEqual([
      { cmd: 'create_scene', args: { title: 'Cold open', position: { book: 1, chapter: 2, scene: 3 } } },
    ]);
  });

  it('invokes save_scene with id and text', async () => {
    const { fn, calls } = fakeInvoke(() => snapshot);
    const api = new ByronApi(fn);
    await api.saveScene('scene-1', 'The text.');
    expect(calls).toEqual([{ cmd: 'save_scene', args: { id: 'scene-1', text: 'The text.' } }]);
  });

  it('invokes upsert_entity with an entity payload', async () => {
    const { fn, calls } = fakeInvoke(() => snapshot);
    const api = new ByronApi(fn);
    await api.upsertEntity({ id: 'E1', kind: 'character', canonical: 'Mara', notes: '' });
    expect(calls).toEqual([
      { cmd: 'upsert_entity', args: { entity: { id: 'E1', kind: 'character', canonical: 'Mara', notes: '' } } },
    ]);
  });

  it('invokes upsert_alias, upsert_fact, upsert_thread, capture_note, fork_series by name', async () => {
    const { fn, calls } = fakeInvoke(() => snapshot);
    const api = new ByronApi(fn);
    await api.upsertAlias({ id: 'A1', entity: 'E1', name: 'Mara', known_from: { book: 1, chapter: 1, scene: 0 }, known_until: null, register: null });
    await api.upsertFact({ id: 'F1', subject: 'E1', predicate: 'lovers_with', object: { entity: 'E2' }, true_from: { book: 1, chapter: 31, scene: 0 }, true_until: null, revealed_at: { book: 1, chapter: 34, scene: 2 }, known_by: [], provenance: 'author', confidence: 'asserted', note: '', when: null });
    await api.upsertThread({ id: 'T1', title: 'The letter', status: 'bunny', opened_at: null, paid_at: null, max_gap: null, load_bearing: false, entities: [], notes: '' });
    await api.captureNote('a thought');
    await api.forkSeries('/tmp/fork.byron', 'Fork');
    expect(calls.map((c) => c.cmd)).toEqual([
      'upsert_alias',
      'upsert_fact',
      'upsert_thread',
      'capture_note',
      'fork_series',
    ]);
    expect(calls[3]?.args).toEqual({ body: 'a thought' });
    expect(calls[4]?.args).toEqual({ path: '/tmp/fork.byron', title: 'Fork' });
  });

  it('rejects with an Error carrying the backend string', async () => {
    const { fn } = fakeInvoke(() => {
      throw 'disk full';
    });
    const api = new ByronApi(fn);
    await expect(api.openSeries('/tmp/s.byron')).rejects.toThrow('disk full');
  });

  it('rejects when the payload is not a snapshot', async () => {
    const { fn } = fakeInvoke(() => ({ unexpected: true }));
    const api = new ByronApi(fn);
    await expect(api.openSeries('/tmp/s.byron')).rejects.toThrow(/Malformed snapshot/);
  });
});

describe('toError', () => {
  it('passes Errors through', () => {
    expect(toError(new Error('boom')).message).toBe('boom');
  });
  it('wraps strings', () => {
    expect(toError('nope').message).toBe('nope');
  });
  it('wraps objects with message', () => {
    expect(toError({ message: 'obj' }).message).toBe('obj');
  });
  it('stringifies anything else', () => {
    expect(toError(42).message).toBe('42');
  });
});
