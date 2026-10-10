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
