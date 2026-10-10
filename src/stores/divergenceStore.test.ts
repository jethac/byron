/**
 * Divergence review store (issue #95): comparison state machine. A failed
 * compare or record keeps the previous report and surfaces the error —
 * nothing about the working project is dropped silently.
 */
import { beforeEach, describe, expect, it } from 'vitest';
import {
  resetDivergenceStore,
  useDivergenceStore,
} from './divergenceStore';
import { resetDivergenceApi, setDivergenceApi } from '../lib/divergenceApi';
import { DivergenceApi } from '../lib/divergenceApi';
import { emptySnapshot, fakeInvoke } from '../test/fixtures';
import { useProjectStore } from './projectStore';
import type { DivergenceReport } from '../lib/divergenceApi';

function report(title: string): DivergenceReport {
  return {
    working_path: '/tmp/fixit.byron',
    source_path: '/tmp/reference.byron',
    source_title: title,
    compared_at: '2026-10-11 08:00:00',
    rows: [],
  };
}

const decision = {
  fact_id: 'fact-status',
  status: 'accepted' as const,
  reason: 'Intentional rescue arc.',
  source_version: { v: 1 },
  working_version: { v: 2 },
  source_path: '/tmp/reference.byron',
  working_path: '/tmp/fixit.byron',
};

beforeEach(() => {
  resetDivergenceApi();
  resetDivergenceStore();
  useProjectStore.getState().hydrate(emptySnapshot({project:{path:'/tmp/fixit.byron',title:'Fix-it',kind:'fix_it',source_path:'/tmp/reference.byron'}}));
});

describe('divergenceStore', () => {
  it('starts idle with no report', () => {
    expect(useDivergenceStore.getState().status).toBe('idle');
    expect(useDivergenceStore.getState().report).toBeNull();
  });

  it('compare moves idle→ready and stores the report', async () => {
    const { fn } = fakeInvoke(() => report('Reference Canon'));
    setDivergenceApi(new DivergenceApi(fn));
    const ok = await useDivergenceStore.getState().compare();
    expect(ok).toBe(true);
    const state = useDivergenceStore.getState();
    expect(state.status).toBe('ready');
    expect(state.report?.source_title).toBe('Reference Canon');
    expect(state.error).toBeNull();
  });

  it('a failed compare keeps the previous report and surfaces the error', async () => {
    const { fn } = fakeInvoke(() => report('Reference Canon'));
    setDivergenceApi(new DivergenceApi(fn));
    await useDivergenceStore.getState().compare();

    const failing = fakeInvoke(() => {
      throw 'Reference source /tmp/reference.byron is missing or moved.';
    });
    setDivergenceApi(new DivergenceApi(failing.fn));
    const ok = await useDivergenceStore.getState().compare();
    expect(ok).toBe(false);
    const state = useDivergenceStore.getState();
    expect(state.status).toBe('error');
    expect(state.error).toContain('missing or moved');
    expect(state.report?.source_title).toBe('Reference Canon');
  });

  it('record replaces the report with the fresh one and clears the busy flag', async () => {
    const responses = [report('Reference Canon'), report('Reference Canon (updated)')];
    let n = 0;
    const { fn } = fakeInvoke(() => responses[n++] ?? report('Reference Canon (updated)'));
    setDivergenceApi(new DivergenceApi(fn));
    await useDivergenceStore.getState().compare();
    const ok = await useDivergenceStore.getState().record(decision);
    expect(ok).toBe(true);
    const state = useDivergenceStore.getState();
    expect(state.working).toBe(false);
    expect(state.report?.source_title).toBe('Reference Canon (updated)');
  });

  it('a failed record keeps the report and sets the error', async () => {
    const { fn } = fakeInvoke(() => report('Reference Canon'));
    setDivergenceApi(new DivergenceApi(fn));
    await useDivergenceStore.getState().compare();

    const failing = fakeInvoke(() => {
      throw 'The compared source or working fact fact-status changed since the comparison was taken';
    });
    setDivergenceApi(new DivergenceApi(failing.fn));
    const ok = await useDivergenceStore.getState().record(decision);
    expect(ok).toBe(false);
    const state = useDivergenceStore.getState();
    expect(state.working).toBe(false);
    expect(state.error).toContain('changed since');
    expect(state.report?.source_title).toBe('Reference Canon');
  });

  it('clear resets the review state', async () => {
    const { fn } = fakeInvoke(() => report('Reference Canon'));
    setDivergenceApi(new DivergenceApi(fn));
    await useDivergenceStore.getState().compare();
    useDivergenceStore.getState().clear();
    const state = useDivergenceStore.getState();
    expect(state.status).toBe('idle');
    expect(state.report).toBeNull();
  });
});


describe('divergence request identity', () => {
  it('ignores a pending comparison after switching project', async () => {
    let resolve!: (value: DivergenceReport) => void;
    const pending = new Promise<DivergenceReport>((done) => { resolve = done; });
    setDivergenceApi(new DivergenceApi(fakeInvoke(() => pending).fn));
    const operation = useDivergenceStore.getState().compare();
    useProjectStore.getState().hydrate(emptySnapshot({project:{path:'/tmp/other.byron',title:'Other',kind:'fix_it',source_path:'/tmp/other-reference.byron'}}));
    resolve(report('Old reference'));
    expect(await operation).toBe(false);
    expect(useDivergenceStore.getState().report).toBeNull();
    expect(useDivergenceStore.getState().status).toBe('idle');
  });

  it('does not revive a cleared report from an old response', async () => {
    let resolve!: (value: DivergenceReport) => void;
    setDivergenceApi(new DivergenceApi(fakeInvoke(() => new Promise<DivergenceReport>((done) => {resolve = done;})).fn));
    const operation = useDivergenceStore.getState().compare();
    useDivergenceStore.getState().clear();
    resolve(report('Old reference'));
    expect(await operation).toBe(false);
    expect(useDivergenceStore.getState().report).toBeNull();
  });

  it('keeps the latest comparison when responses arrive out of order', async () => {
    let resolve!: (value: DivergenceReport) => void;
    setDivergenceApi(new DivergenceApi(fakeInvoke(() => new Promise<DivergenceReport>((done) => {resolve = done;})).fn));
    const old = useDivergenceStore.getState().compare();
    setDivergenceApi(new DivergenceApi(fakeInvoke(() => report('Latest reference')).fn));
    expect(await useDivergenceStore.getState().compare()).toBe(true);
    resolve(report('Older reference'));
    expect(await old).toBe(false);
    expect(useDivergenceStore.getState().report?.source_title).toBe('Latest reference');
  });

  it('refuses recording rows belonging to a different project before IPC', async () => {
    const {fn,calls} = fakeInvoke(() => report('Wrong reference'));
    setDivergenceApi(new DivergenceApi(fn));
    useProjectStore.getState().hydrate(emptySnapshot({project:{path:'/tmp/other.byron',title:'Other',kind:'fix_it',source_path:'/tmp/other-reference.byron'}}));
    expect(await useDivergenceStore.getState().record(decision)).toBe(false);
    expect(calls).toHaveLength(0);
    expect(useDivergenceStore.getState().error).toMatch(/project/i);
  });
});

describe('divergence transient ownership (record/compare races)', () => {
  it('a failed record during a pending compare settles the loading state and allows a fresh retry', async () => {
    const { fn: readyFn } = fakeInvoke(() => report('Earlier compare'));
    setDivergenceApi(new DivergenceApi(readyFn));
    await useDivergenceStore.getState().compare();
    expect(useDivergenceStore.getState().status).toBe('ready');

    let resolveCompare!: (value: DivergenceReport) => void;
    const pendingCompare = new Promise<DivergenceReport>((done) => { resolveCompare = done; });
    const { fn } = fakeInvoke((cmd) => {
      if (cmd === 'compare_divergences') return pendingCompare;
      throw 'The compared source or working fact fact-status changed since the comparison was taken';
    });
    setDivergenceApi(new DivergenceApi(fn));

    // Auto-refresh style compare in flight while the old report is shown…
    const compareOp = useDivergenceStore.getState().compare();
    expect(useDivergenceStore.getState().status).toBe('loading');
    // …and the author records on the visible rows; the record fails.
    const recordOp = useDivergenceStore.getState().record(decision);
    // The superseded compare response arrives late and must be dropped.
    resolveCompare(report('Late superseded compare'));
    expect(await recordOp).toBe(false);
    expect(await compareOp).toBe(false);

    const state = useDivergenceStore.getState();
    expect(state.status).not.toBe('loading');
    expect(state.status).toBe('ready');
    expect(state.working).toBe(false);
    expect(state.error).toContain('changed since');
    expect(state.report?.source_title).toBe('Earlier compare');

    // A fresh compare retry after the failed record succeeds and becomes current.
    const { fn: retryFn } = fakeInvoke(() => report('Fresh retry'));
    setDivergenceApi(new DivergenceApi(retryFn));
    expect(await useDivergenceStore.getState().compare()).toBe(true);
    expect(useDivergenceStore.getState().report?.source_title).toBe('Fresh retry');
  });

  it('a delayed record response dropped by a newer compare settles the busy flag and yields to the compare', async () => {
    let resolveRecord!: (value: DivergenceReport) => void;
    let resolveCompare!: (value: DivergenceReport) => void;
    const pendingRecord = new Promise<DivergenceReport>((done) => { resolveRecord = done; });
    const pendingCompare = new Promise<DivergenceReport>((done) => { resolveCompare = done; });
    setDivergenceApi(new DivergenceApi(fakeInvoke((cmd) => (
      cmd === 'record_divergence_decision' ? pendingRecord : pendingCompare
    )).fn));

    const recordOp = useDivergenceStore.getState().record(decision);
    expect(useDivergenceStore.getState().working).toBe(true);
    const compareOp = useDivergenceStore.getState().compare();
    expect(useDivergenceStore.getState().status).toBe('loading');

    resolveRecord(report('Late record result'));
    expect(await recordOp).toBe(false);
    expect(useDivergenceStore.getState().working).toBe(false);
    expect(useDivergenceStore.getState().status).toBe('loading');
    resolveCompare(report('Newer compare'));
    expect(await compareOp).toBe(true);
    const state = useDivergenceStore.getState();
    expect(state.status).toBe('ready');
    expect(state.report?.source_title).toBe('Newer compare');
    expect(state.working).toBe(false);
  });

  it('an old record response never clears a newer record in flight', async () => {
    let resolveFirst!: (value: DivergenceReport) => void;
    let resolveSecond!: (value: DivergenceReport) => void;
    const pendingFirst = new Promise<DivergenceReport>((done) => { resolveFirst = done; });
    const pendingSecond = new Promise<DivergenceReport>((done) => { resolveSecond = done; });
    let n = 0;
    const { fn } = fakeInvoke(() => (n++ === 0 ? pendingFirst : pendingSecond));
    setDivergenceApi(new DivergenceApi(fn));

    const first = useDivergenceStore.getState().record(decision);
    const second = useDivergenceStore.getState().record(decision);
    resolveFirst(report('First record result'));
    expect(await first).toBe(false);
    expect(useDivergenceStore.getState().working).toBe(true);
    resolveSecond(report('Second record'));
    expect(await second).toBe(true);
    expect(useDivergenceStore.getState().working).toBe(false);
    expect(useDivergenceStore.getState().report?.source_title).toBe('Second record');
  });

  it('a dropped record response for a switched project never resurrects the old project', async () => {
    let resolveRecord!: (value: DivergenceReport) => void;
    const pendingRecord = new Promise<DivergenceReport>((done) => { resolveRecord = done; });
    setDivergenceApi(new DivergenceApi(fakeInvoke(() => pendingRecord).fn));
    const operation = useDivergenceStore.getState().record(decision);
    useProjectStore.getState().hydrate(emptySnapshot({project:{path:'/tmp/other.byron',title:'Other',kind:'fix_it',source_path:'/tmp/other-reference.byron'}}));
    resolveRecord(report('Old project record'));
    expect(await operation).toBe(false);
    const state = useDivergenceStore.getState();
    expect(state.report).toBeNull();
    expect(state.status).toBe('idle');
    expect(state.working).toBe(false);
    expect(state.error).toBeNull();
  });
});
