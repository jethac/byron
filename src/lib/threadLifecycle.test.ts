import { describe, expect, it } from 'vitest';
import type { Finding, Thread } from '@contract/snapshot';
import {
  promoteThread,
  settleThread,
  threadFindings,
  threadLifecycleErrors,
} from './threadLifecycle';

function thread(partial: Partial<Thread> & Pick<Thread, 'id' | 'title' | 'status'>): Thread {
  return {
    opened_at: null,
    paid_at: null,
    max_gap: null,
    load_bearing: false,
    entities: [],
    notes: '',
    ...partial,
  };
}

describe('threadLifecycleErrors', () => {
  it('refuses a bunny that gained a position', () => {
    expect(threadLifecycleErrors(thread({ id: 'T', title: 'Omen', status: 'bunny', opened_at: { book: 1, chapter: 1, scene: 0 } }))).toHaveLength(1);
    expect(threadLifecycleErrors(thread({ id: 'T', title: 'Omen', status: 'bunny', paid_at: { book: 1, chapter: 1, scene: 0 } }))).toHaveLength(1);
    expect(threadLifecycleErrors(thread({ id: 'T', title: 'Omen', status: 'bunny' }))).toHaveLength(0);
  });

  it('demands an opening for a non-bunny thread', () => {
    const errors = threadLifecycleErrors(thread({ id: 'T', title: 'Debt', status: 'open' }));
    expect(errors.join(' ')).toMatch(/opening position/i);
  });

  it('refuses a payoff before the opening', () => {
    const errors = threadLifecycleErrors(
      thread({
        id: 'T',
        title: 'Debt',
        status: 'paid',
        opened_at: { book: 1, chapter: 2, scene: 0 },
        paid_at: { book: 1, chapter: 1, scene: 0 },
      }),
    );
    expect(errors.join(' ')).toMatch(/payoff/i);
    expect(
      threadLifecycleErrors(
        thread({
          id: 'T',
          title: 'Debt',
          status: 'paid',
          opened_at: { book: 1, chapter: 2, scene: 0 },
          paid_at: { book: 1, chapter: 2, scene: 0 },
        }),
      ),
    ).toHaveLength(0);
    expect(
      threadLifecycleErrors(
        thread({
          id: 'T',
          title: 'Debt',
          status: 'paid',
          opened_at: { book: 1, chapter: 2, scene: 0 },
          paid_at: { book: 2, chapter: 0, scene: 0 },
        }),
      ),
    ).toHaveLength(0);
  });

  it('requires a title and keeps paid_at optional', () => {
    expect(threadLifecycleErrors(thread({ id: 'T', title: '  ', status: 'bunny' })).join(' ')).toMatch(/title/i);
    expect(
      threadLifecycleErrors(
        thread({ id: 'T', title: 'Debt', status: 'paid', opened_at: { book: 1, chapter: 1, scene: 0 } }),
      ),
    ).toHaveLength(0);
  });
});

describe('promoteThread', () => {
  it('promotes at the explicit position and preserves untouched metadata', () => {
    const bunny = thread({ id: 'T-b', title: 'Harbour lights', status: 'bunny', notes: 'maybe a motif', entities: ['pilot'] });
    const promoted = promoteThread(bunny, { book: 2, chapter: 7, scene: 1 });
    expect(promoted).toEqual({
      id: 'T-b',
      title: 'Harbour lights',
      status: 'open',
      opened_at: { book: 2, chapter: 7, scene: 1 },
      paid_at: null,
      max_gap: null,
      load_bearing: false,
      entities: ['pilot'],
      notes: 'maybe a motif',
    });
  });
});

describe('settleThread', () => {
  const open = thread({
    id: 'T-1',
    title: 'The letter',
    status: 'open',
    opened_at: { book: 1, chapter: 2, scene: 0 },
    max_gap: 3,
    load_bearing: true,
    entities: ['pilot'],
    notes: 'private',
  });

  it('marks paid with the supplied optional payoff and keeps everything else', () => {
    const paid = settleThread(open, 'paid', { book: 1, chapter: 9, scene: 0 });
    expect(paid).toEqual({ ...open, status: 'paid', paid_at: { book: 1, chapter: 9, scene: 0 } });
  });

  it('keeps the payoff optional when marking paid', () => {
    expect(settleThread(open, 'paid', null).paid_at).toBeNull();
  });

  it('marks dropped without discarding a recorded payoff', () => {
    const withPayoff = { ...open, paid_at: { book: 1, chapter: 5, scene: 0 } as Thread['paid_at'] };
    const dropped = settleThread(withPayoff, 'dropped', null);
    expect(dropped.status).toBe('dropped');
    expect(dropped.paid_at).toEqual({ book: 1, chapter: 5, scene: 0 });
  });
});

describe('threadFindings', () => {
  it('collects the findings that reference the thread', () => {
    const findings: Finding[] = [
      {
        id: 'F1',
        rule: 'dropped_thread',
        severity: 'warning',
        span: null,
        position: null,
        message: 'open thread has been quiet',
        evidence: [{ thread: 'T-1' }],
        fix: null,
        context_sent: null,
      },
      {
        id: 'F2',
        rule: 'overdue_payoff',
        severity: 'warning',
        span: null,
        position: null,
        message: 'load-bearing thread unpaid',
        evidence: [{ thread: 'T-2' }, { node: 'N-1' }],
        fix: null,
        context_sent: null,
      },
      {
        id: 'F3',
        rule: 'early_reveal',
        severity: 'error',
        span: null,
        position: null,
        message: 'unrelated',
        evidence: [{ fact: 'F-x' }],
        fix: null,
        context_sent: null,
      },
    ];
    const messages = threadFindings(findings, 'T-1').map((f) => f.id);
    expect(messages).toEqual(['F1']);
    expect(threadFindings(findings, 'T-2').map((f) => f.id)).toEqual(['F2']);
    expect(threadFindings(findings, 'T-none')).toEqual([]);
  });
});
