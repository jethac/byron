/**
 * Test-only synthetic snapshots. Deliberately minimal and generic; these are
 * unit fixtures, never production or sample manuscripts.
 */
import type {
  Alias,
  Entity,
  Fact,
  ProjectSnapshot,
  ReviewProposal,
  Scene,
  Thread,
} from '@contract/snapshot';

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
    proposals: [],
    ...overrides,
  };
}

export function makeProposal(
  partial: Partial<ReviewProposal> & Pick<ReviewProposal, 'id' | 'kind' | 'payload'>,
): ReviewProposal {
  return { rank: 1, ...partial };
}

/** A pending marker_reanchor review item shaped like byron-core's payload. */
export function makeReanchorProposal(partial: { id: string; sceneId: string; selectedText: string; note?: string }) {
  return makeProposal({
    id: partial.id,
    kind: 'marker_reanchor',
    payload: {
      marker: {
        id: `M-${partial.id}`,
        span: { chunk: `C-${partial.id}`, byte_start: 0, byte_end: partial.selectedText.length },
        position: { book: 1, chapter: 1, scene: 0, para: 0 },
        kind: 'foreshadow',
        thread: null,
        fact: null,
        note: partial.note ?? '',
        note_visibility: 'author',
      },
      selected_text: partial.selectedText,
      scene_id: partial.sceneId,
      reason: 'Marked prose changed; choose a new selection to reattach this annotation',
    },
  });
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

/** The project kinds byron-studio's facade accepts, per validate_kind. */
export const ACCEPTED_PROJECT_KINDS = ['original', 'reference', 'fix_it'] as const;

export interface ContractInvoke {
  fn: (cmd: string, args?: Record<string, unknown>) => Promise<unknown>;
  calls: FakeCall[];
}

/**
 * An invoke double that enforces the same input contract as the byron-studio
 * facade where a plain fake would accept anything: create_series kinds must
 * be one of the accepted values and required strings must be non-empty.
 */
export function contractInvoke(responder: FakeResponder): ContractInvoke {
  const inner = fakeInvoke(responder);
  const fn = (cmd: string, args?: Record<string, unknown>) => {
    if (cmd === 'create_series') {
      const a = (args ?? {}) as { path?: string; title?: string; kind?: string };
      if (!a.path?.trim() || !a.title?.trim()) {
        return Promise.reject(new Error('Project title is required'));
      }
      if (!ACCEPTED_PROJECT_KINDS.includes(a.kind as (typeof ACCEPTED_PROJECT_KINDS)[number])) {
        return Promise.reject(
          new Error('Choose original, reference, or fix_it as the project kind'),
        );
      }
    }
    return inner.fn(cmd, args);
  };
  return { fn, calls: inner.calls };
}
