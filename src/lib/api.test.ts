import { describe, expect, it } from 'vitest';
import { ByronApi, toError } from './api';
import { ACCEPTED_PROJECT_KINDS, contractInvoke, emptySnapshot, fakeInvoke } from '../test/fixtures';
import type { ProjectKind } from '@contract/snapshot';

const snapshot = emptySnapshot();

describe('ByronApi', () => {
  it('invokes create_series with path, title and kind', async () => {
    const { fn, calls } = fakeInvoke(() => snapshot);
    const api = new ByronApi(fn);
    await api.createSeries({ path: '/tmp/s.byron', title: 'T', kind: 'original' });
    expect(calls).toEqual([
      { cmd: 'create_series', args: { path: '/tmp/s.byron', title: 'T', kind: 'original' } },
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

  it('invokes close_series with empty args and resolves without a snapshot', async () => {
    const { fn, calls } = fakeInvoke(() => null);
    const api = new ByronApi(fn);
    await expect(api.closeSeries()).resolves.toBeUndefined();
    expect(calls).toEqual([{ cmd: 'close_series', args: {} }]);
  });

  it('close_series rejects with the backend error, normalised', async () => {
    const { fn } = fakeInvoke(() => {
      throw 'studio state poisoned';
    });
    const api = new ByronApi(fn);
    await expect(api.closeSeries()).rejects.toThrow('studio state poisoned');
  });
});

describe('facade contract for project kinds', () => {
  it('sends every accepted kind verbatim', async () => {
    for (const kind of ACCEPTED_PROJECT_KINDS) {
      const { fn, calls } = contractInvoke(() => snapshot);
      const api = new ByronApi(fn);
      await api.createSeries({ path: '/tmp/s.byron', title: 'T', kind });
      expect(calls[0]?.args).toEqual({ path: '/tmp/s.byron', title: 'T', kind });
    }
  });

  it('rejects a kind the facade does not accept', async () => {
    const { fn } = contractInvoke(() => snapshot);
    const api = new ByronApi(fn);
    // Deliberately invalid: the facade accepts only original/reference/fix_it.
    const rejectedKind = 'source' as unknown as ProjectKind;
    await expect(
      api.createSeries({ path: '/tmp/s.byron', title: 'T', kind: rejectedKind }),
    ).rejects.toThrow(/Choose original, reference, or fix_it/);
  });
});

describe('selection annotation commands', () => {
  it('invokes mark_selection with the UTF-16 selection payload', async () => {
    const { fn, calls } = fakeInvoke(() => snapshot);
    const api = new ByronApi(fn);
    await api.markSelection({
      scene_id: 'S1',
      start: 9,
      end: 14,
      kind: 'foreshadow',
      note: 'the letter motif',
      thread: null,
      fact: null,
      proposal_id: null,
    });
    expect(calls).toEqual([
      {
        cmd: 'mark_selection',
        args: {
          selection: {
            scene_id: 'S1',
            start: 9,
            end: 14,
            kind: 'foreshadow',
            note: 'the letter motif',
            thread: null,
            fact: null,
            proposal_id: null,
          },
        },
      },
    ]);
  });

  it('invokes mark_selection for a reattachment carrying the proposal id', async () => {
    const { fn, calls } = fakeInvoke(() => snapshot);
    const api = new ByronApi(fn);
    await api.markSelection({
      scene_id: 'S2',
      start: 0,
      end: 10,
      kind: 'foreshadow',
      note: '',
      thread: null,
      fact: null,
      proposal_id: 'PR1',
    });
    const selection = (calls[0]?.args as { selection: { proposal_id: string | null } }).selection;
    expect(selection.proposal_id).toBe('PR1');
  });

  it('invokes reject_proposal with the proposal id', async () => {
    const { fn, calls } = fakeInvoke(() => snapshot);
    const api = new ByronApi(fn);
    await api.rejectProposal('PR1');
    expect(calls).toEqual([{ cmd: 'reject_proposal', args: { id: 'PR1' } }]);
  });
});

describe('plan and voice phase commands', () => {
  it('invokes upsert_plan with the plan payload', async () => {
    const { fn, calls } = fakeInvoke(() => snapshot);
    const api = new ByronApi(fn);
    await api.upsertPlan({
      id: 'P9',
      parent: null,
      order: 1,
      label: 'Arc One',
      span: [{ book: 1, chapter: 1, scene: 0 }, { book: 1, chapter: 5, scene: 0 }],
      summary: 'Setup and departure.',
      synopsis: null,
      synopsis_provenance: null,
      threads: [],
      facts_to_establish: [],
      facts_to_plant: [],
      status: 'planned',
    });
    expect(calls).toEqual([
      {
        cmd: 'upsert_plan',
        args: {
          plan: {
            id: 'P9',
            parent: null,
            order: 1,
            label: 'Arc One',
            span: [{ book: 1, chapter: 1, scene: 0 }, { book: 1, chapter: 5, scene: 0 }],
            summary: 'Setup and departure.',
            synopsis: null,
            synopsis_provenance: null,
            threads: [],
            facts_to_establish: [],
            facts_to_plant: [],
            status: 'planned',
          },
        },
      },
    ]);
  });

  it('invokes upsert_phase with the phase payload', async () => {
    const { fn, calls } = fakeInvoke(() => snapshot);
    const api = new ByronApi(fn);
    await api.upsertPhase({
      id: 'PH1',
      entity: 'E1',
      label: 'as Duke',
      from: { book: 1, chapter: 2, scene: 0 },
      until: { book: 1, chapter: 9, scene: 0 },
      card: { style: 'cold, formal' },
      examples_from_prose: false,
    });
    expect(calls).toEqual([
      {
        cmd: 'upsert_phase',
        args: {
          phase: {
            id: 'PH1',
            entity: 'E1',
            label: 'as Duke',
            from: { book: 1, chapter: 2, scene: 0 },
            until: { book: 1, chapter: 9, scene: 0 },
            card: { style: 'cold, formal' },
            examples_from_prose: false,
          },
        },
      },
    ]);
  });
  it('invokes export_kit with scope, upto and out', async () => {
    const { fn, calls } = fakeInvoke(() => ({ path: '/out', scope: 'author' }));
    const api = new ByronApi(fn);
    await api.exportKit('author', null, '/out');
    await api.exportKit('reader', '1', '/out-reader');
    expect(calls).toEqual([
      { cmd: 'export_kit', args: { scope: 'author', upto: null, out: '/out' } },
      { cmd: 'export_kit', args: { scope: 'reader', upto: '1', out: '/out-reader' } },
    ]);
  });

  it('invokes import_kit and returns the import result with its snapshot', async () => {
    const result = {
      report: { entities: 1, aliases: 0, facts: 0, threads: 0, markers: 0, scenes: 0, nodes: 0, phases: 0, notebook: 0, proposals: 0 },
      snapshot,
    };
    const { fn, calls } = fakeInvoke(() => result);
    const api = new ByronApi(fn);
    await expect(api.importKit('/kit')).resolves.toEqual(result);
    expect(calls).toEqual([{ cmd: 'import_kit', args: { path: '/kit' } }]);
  });

  it('invokes import_manuscript with a path', async () => {
    const result = { report: { entities: 0, aliases: 0, facts: 0, threads: 0, markers: 0, scenes: 2, nodes: 0, phases: 0, notebook: 0, proposals: 0 }, snapshot };
    const { fn, calls } = fakeInvoke(() => result);
    const api = new ByronApi(fn);
    await expect(api.importManuscript('/md')).resolves.toBe(result);
    expect(calls).toEqual([{ cmd: 'import_manuscript', args: { path: '/md' } }]);
  });

  it('invokes publish_markdown with an out path', async () => {
    const { fn, calls } = fakeInvoke(() => ({ path: '/pub' }));
    const api = new ByronApi(fn);
    await expect(api.publishMarkdown('/pub')).resolves.toEqual({ path: '/pub' });
    expect(calls).toEqual([{ cmd: 'publish_markdown', args: { out: '/pub' } }]);
  });

  it('invokes publish_html and publish_docx with an out path', async () => {
    const { fn, calls } = fakeInvoke(() => ({ path: '/pub' }));
    const api = new ByronApi(fn);
    await expect(api.publishHtml('/pub-html')).resolves.toEqual({ path: '/pub' });
    await expect(api.publishDocx('/pub-docx')).resolves.toEqual({ path: '/pub' });
    expect(calls).toEqual([
      { cmd: 'publish_html', args: { out: '/pub-html' } },
      { cmd: 'publish_docx', args: { out: '/pub-docx' } },
    ]);
  });

  it('publish_html/publish_docx reject with the backend error, normalised', async () => {
    const api = new ByronApi(() => Promise.reject('refusing to publish into non-empty directory /pub'));
    await expect(api.publishHtml('/pub')).rejects.toThrow(
      'refusing to publish into non-empty directory /pub',
    );
    await expect(api.publishDocx('/pub')).rejects.toThrow(
      'refusing to publish into non-empty directory /pub',
    );
  });

  it('invokes diff_kits with both paths and returns entries', async () => {
    const entries = [{ table: 'prose', id: 'prose/book-01/ch-000001/scene-0001.md', change: '~' }];
    const { fn, calls } = fakeInvoke(() => entries);
    const api = new ByronApi(fn);
    await expect(api.diffKits('/a', '/b')).resolves.toEqual(entries);
    expect(calls).toEqual([{ cmd: 'diff_kits', args: { a: '/a', b: '/b' } }]);
  });

  it('invokes checkpoint_project with a message', async () => {
    const { fn, calls } = fakeInvoke(() => ({ id: 'abc', archive_path: '/a', manuscript_path: '/m' }));
    const api = new ByronApi(fn);
    await api.checkpointProject('before the merge');
    expect(calls).toEqual([{ cmd: 'checkpoint_project', args: { message: 'before the merge' } }]);
  });

  it('invokes checkpoint_log and checkpoint_diff', async () => {
    const { fn, calls } = fakeInvoke(() => []);
    const api = new ByronApi(fn);
    await api.checkpointLog(10);
    expect(calls).toEqual([{ cmd: 'checkpoint_log', args: { limit: 10 } }]);
    await api.checkpointDiff();
    expect(calls[1]).toEqual({ cmd: 'checkpoint_diff', args: {} });
  });
});

describe('kit and checkpoint api errors', () => {
  it('export_kit rejects with the backend error, normalised', async () => {
    const api = new ByronApi(() => Promise.reject(new Error('refusing to export into non-empty directory /out')));
    await expect(api.exportKit('author', null, '/out')).rejects.toThrow(
      'refusing to export into non-empty directory /out',
    );
  });

  it('checkpoint_project rejects with the backend error, normalised', async () => {
    const api = new ByronApi(() => Promise.reject('checkpoint message must be non-empty'));
    await expect(api.checkpointProject('')).rejects.toThrow('checkpoint message must be non-empty');
  });

  it('checkpoint_diff rejects with the backend error, normalised', async () => {
    const api = new ByronApi(() => Promise.reject(new Error('no repository at /p; run init or checkpoint first')));
    await expect(api.checkpointDiff()).rejects.toThrow('no repository at /p; run init or checkpoint first');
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
