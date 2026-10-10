/**
 * Test-only synthetic snapshots. Deliberately minimal and generic; these are
 * unit fixtures, never production or sample manuscripts.
 */
import type { Alias, Entity, Fact, ProjectSnapshot, Scene, Thread } from '@contract/snapshot';

export function emptySnapshot(overrides: Partial<ProjectSnapshot> = {}): ProjectSnapshot {
  return {
    project: { path: '/tmp/test-series.byron', title: 'Test Series', kind: 'source', source_path: null },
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
    ...overrides,
  };
}

export function makeEntity(partial: Partial<Entity> & Pick<Entity, 'id' | 'canonical'>): Entity {
  return { kind: 'character', notes: '', ...partial };
}

export function makeAlias(partial: Partial<Alias> & Pick<Alias, 'id' | 'entity' | 'name' | 'known_from'>): Alias {
  return { known_until: null, register: null, ...partial };
}

export function makeFact(partial: Partial<Fact> & Pick<Fact, 'id' | 'subject' | 'predicate' | 'object' | 'true_from' | 'revealed_at'>): Fact {
  return {
    true_until: null,
    known_by: [],
    provenance: 'author',
    confidence: 'asserted',
    note: '',
    when: null,
    ...partial,
  };
}

export function makeScene(partial: Partial<Scene> & Pick<Scene, 'id' | 'position' | 'title'>): Scene {
  return { text: '', status: 'planned', ...partial };
}

export function makeThread(partial: Partial<Thread> & Pick<Thread, 'id' | 'title' | 'status'>): Thread {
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

export interface FakeCall {
  cmd: string;
  args: Record<string, unknown> | undefined;
}

export type FakeResponder = (cmd: string, args: Record<string, unknown> | undefined) => unknown;

/** An invoke double that records calls and answers from a responder. */
export function fakeInvoke(responder: FakeResponder) {
  const calls: FakeCall[] = [];
  const fn = (cmd: string, args?: Record<string, unknown>) => {
    calls.push({ cmd, args });
    return Promise.resolve(responder(cmd, args ?? {}));
  };
  return { fn, calls };
}

/** Same, but rejects with the given error for matching commands. */
export function failingInvoke(cmdToError: Record<string, string>, responder: FakeResponder = () => ({})) {
  const inner = fakeInvoke(responder);
  const fn = (cmd: string, args?: Record<string, unknown>) => {
    inner.calls.push({ cmd, args });
    const message = cmdToError[cmd];
    if (message !== undefined) return Promise.reject(new Error(message));
    return Promise.resolve(responder(cmd, args ?? {}));
  };
  return { fn, calls: inner.calls };
}
