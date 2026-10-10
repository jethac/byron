/**
 * Typed divergence IPC bindings (issue #95): command names, payload shapes,
 * report validation and error normalization are contract-level behavior.
 */
import { describe, expect, it, beforeEach, afterEach } from 'vitest';
import {
  DivergenceApi,
  getDivergenceApi,
  resetDivergenceApi,
  setDivergenceApi,
  DIVERGENCE_COMMAND_NAMES,
} from './divergenceApi';
import type { DivergenceReport } from './divergenceApi';
import { fakeInvoke } from '../test/fixtures';

function report(overrides: Partial<DivergenceReport> = {}): DivergenceReport {
  return {
    working_path: '/tmp/fixit.byron',
    source_path: '/tmp/reference.byron',
    source_title: 'Reference Canon',
    compared_at: '2026-10-11 08:00:00',
    rows: [
      {
        fact_id: 'fact-status',
        kind: 'changed',
        source: null,
        working: null,
        source_version: { id: 'fact-status' },
        working_version: { id: 'fact-status', note: 'changed' },
        decision: null,
      },
    ],
    ...overrides,
  };
}

beforeEach(() => {
  resetDivergenceApi();
});

afterEach(() => {
  resetDivergenceApi();
});

describe('DivergenceApi', () => {
  it('exposes exactly the agreed divergence command names', () => {
    expect([...DIVERGENCE_COMMAND_NAMES].sort()).toEqual([
      'compare_divergences',
      'record_divergence_decision',
    ]);
  });

  it('compares through compare_divergences with an empty argument bag', async () => {
    const { fn, calls } = fakeInvoke(() => report());
    const api = new DivergenceApi(fn);
    const result = await api.compareDivergences();
    expect(calls.length).toBe(1);
    expect(calls[0]?.cmd).toBe('compare_divergences');
    expect(calls[0]?.args).toEqual({});
    expect(result.source_title).toBe('Reference Canon');
    expect(result.rows[0]?.kind).toBe('changed');
  });

  it('records decisions through record_divergence_decision with the decision payload', async () => {
    const { fn, calls } = fakeInvoke(() => report());
    const api = new DivergenceApi(fn);
    const decision = {
      fact_id: 'fact-status',
      status: 'accepted' as const,
      reason: 'Intentional rescue arc.',
      source_version: { id: 'fact-status' },
      working_version: { id: 'fact-status', note: 'changed' },
      source_path: '/tmp/reference.byron',
      working_path: '/tmp/fixit.byron',
    };
    await api.recordDivergenceDecision(decision);
    expect(calls.length).toBe(1);
    expect(calls[0]?.cmd).toBe('record_divergence_decision');
    expect(calls[0]?.args).toEqual({ decision });
  });

  it('rejects malformed reports instead of passing them through', async () => {
    const { fn } = fakeInvoke(() => ({ rows: 'not-a-list' }));
    const api = new DivergenceApi(fn);
    await expect(api.compareDivergences()).rejects.toThrow(/malformed divergence report/i);
    await expect(
      api.recordDivergenceDecision({
        fact_id: 'f',
        status: 'accepted',
        reason: 'r',
        source_version: null,
        working_version: null,
        source_path: '/tmp/reference.byron',
        working_path: '/tmp/fixit.byron',
      }),
    ).rejects.toThrow(/malformed divergence report/i);
  });

  it('normalizes string rejections into Errors', async () => {
    const { fn } = fakeInvoke(() => {
      throw 'canon store locked';
    });
    const api = new DivergenceApi(fn);
    await expect(api.compareDivergences()).rejects.toThrow('canon store locked');
  });

  it('offers a default api that fails honestly outside Tauri', async () => {
    const api = getDivergenceApi();
    await expect(api.compareDivergences()).rejects.toThrow(/tauri backend unavailable/i);
  });

  it('lets behavior tests inject and reset the divergence api', async () => {
    const { fn, calls } = fakeInvoke(() => report());
    setDivergenceApi(new DivergenceApi(fn));
    await getDivergenceApi().compareDivergences();
    expect(calls[0]?.cmd).toBe('compare_divergences');
    resetDivergenceApi();
    await expect(getDivergenceApi().compareDivergences()).rejects.toThrow(
      /tauri backend unavailable/i,
    );
  });
});
