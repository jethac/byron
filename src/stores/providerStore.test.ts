/**
 * Provider store request identity (issue #2, review 21:37:42Z): every
 * explicit Send executes under a fresh request id while the approved
 * preview content stays exactly as prepared; scratch entries from repeated
 * sends are distinct and keep independent acceptance/capture state; only
 * one send runs at a time and cancellation targets the minted id.
 */
import { beforeEach, describe, expect, it } from 'vitest';
import {
  resetProviderStore,
  useProviderStore,
  type ScratchEntry,
} from './providerStore';
import {
  providerApiWith,
  setProviderApi,
  resetProviderApi,
  type RequestPreview,
} from '../lib/providerApi';
import { fakeInvoke, type FakeCall } from '../test/fixtures';
import { useProjectStore } from './projectStore';
import { emptySnapshot } from '../test/fixtures';

const ORIGIN = { project_path: '/tmp/identity-project' };

function preview(overrides: Partial<RequestPreview> = {}): RequestPreview {
  return {
    requestId: 'prepared-1',
    operation: 'ask',
    provider: 'local',
    endpoint: 'http://127.0.0.1:11434/v1',
    model: 'test-model',
    budgetTokens: 512,
    temperature: 0.2,
    revision: 7,
    origin: ORIGIN,
    contextSummary: 'Operation: ask · Provider: local',
    messages: [
      { role: 'system', content: 'Answer only from the provided canon facts.' },
      { role: 'user', content: 'Who flies the jet?' },
    ],
    established: true,
    evidenceFactIds: ['F1'],
    canSend: true,
    sendBlockedReason: null,
    ...overrides,
  };
}

function extractionPreview(): RequestPreview {
  return preview({
    requestId: 'prepared-extract',
    operation: 'extract',
    origin: { ...ORIGIN, scene_id: 'S1', scene_text: 'The pilot lands.' },
  });
}

function extractResponse(text: string) {
  return { request_id: '', operation: 'extract', origin: ORIGIN, provider: 'local', model: 'test-model', text, input_tokens: 1, output_tokens: 2 };
}

const EXTRACT_JSON = JSON.stringify({
  facts: [
    {
      subject: 'e1',
      predicate: 'lands',
      object: { literal: 'on the runway' },
      true_from: '1.1.1',
      revealed_at: '1.1.1',
    },
  ],
});

beforeEach(() => {
  resetProviderApi();
  resetProviderStore();
  useProjectStore.getState().hydrate(emptySnapshot({ project: { path: ORIGIN.project_path, title: 'Identity', kind: 'original' } }));
});

function sentRequests(calls: FakeCall[]) {
  return calls.filter((call) => call.cmd === 'provider_execute').map((call) => call.args?.request as Record<string, unknown>);
}

describe('providerStore request identity', () => {
  it('mints a fresh request id per send while retaining the approved preview content', async () => {
    const { fn, calls } = fakeInvoke(() => ({ text: 'Answer', model: 'test-model' }));
    setProviderApi(providerApiWith(fn));
    const approved = preview();

    await useProviderStore.getState().execute(approved);
    await useProviderStore.getState().execute(approved);

    const requests = sentRequests(calls);
    expect(requests.length).toBe(2);
    // Each execution carries its own fresh identity; the prepared
    // preview's id is never sent as a request id.
    const ids = requests.map((request) => request.request_id);
    expect(new Set(ids).size).toBe(2);
    expect(ids).not.toContain('prepared-1');
    // The approved content, revision, origin and echo are identical.
    for (const request of requests) {
      expect(request.messages).toEqual(approved.messages);
      expect(request.revision).toBe(7);
      expect(request.origin).toEqual(ORIGIN);
      expect(request).toMatchObject({ operation: 'ask', provider: 'local', model: 'test-model', max_output_tokens: 512 });
    }
    // Scratch entries are keyed by the minted ids (newest first) and
    // carry the response.
    const scratch = useProviderStore.getState().scratch;
    expect(scratch.map((entry) => entry.id)).toEqual([...ids].reverse());
    expect(useProviderStore.getState().inFlightRequestId).toBeNull();
  });

  it('refuses an overlapping send while a request is in flight and surfaces why', async () => {
    // Boxed so TypeScript's control flow cannot narrow the callback assignment.
    const releaseRef: { current: ((value: unknown) => void) | null } = { current: null };
    const { fn, calls } = fakeInvoke((cmd) => {
      if (cmd === 'provider_execute') {
        return new Promise((resolve) => {
          releaseRef.current = resolve;
        });
      }
      return null;
    });
    setProviderApi(providerApiWith(fn));

    const first = useProviderStore.getState().execute(preview());
    await Promise.resolve();
    const second = useProviderStore.getState().execute(preview());
    await Promise.resolve();

    // Exactly one send is on the wire; the refused one leaves no scratch
    // entry and explains itself.
    expect(sentRequests(calls).length).toBe(1);
    expect(useProviderStore.getState().error).toMatch(/in flight/i);
    await second;
    expect(useProviderStore.getState().scratch).toHaveLength(0);

    releaseRef.current?.({ text: 'Late', model: 'test-model' });
    await first;
    const scratch = useProviderStore.getState().scratch;
    expect(scratch).toHaveLength(1);
    expect(useProviderStore.getState().inFlightRequestId).toBeNull();
  });

  it('keeps repeated sends as distinct scratch entries with independent state', async () => {
    let send = 0;
    const { fn } = fakeInvoke((cmd) => {
      if (cmd === 'provider_execute') {
        send += 1;
        return extractResponse(send === 1 ? EXTRACT_JSON : JSON.stringify({ facts: [] }));
      }
      if (cmd === 'provider_accept_suggestion' || cmd === 'provider_capture_result') {
        return emptySnapshot({ project: { path: ORIGIN.project_path, title: 'Identity', kind: 'original' } });
      }
      return null;
    });
    setProviderApi(providerApiWith(fn));

    await useProviderStore.getState().execute(extractionPreview());
    await useProviderStore.getState().execute(extractionPreview());

    const scratch = useProviderStore.getState().scratch;
    expect(scratch).toHaveLength(2);
    expect(new Set(scratch.map((entry) => entry.id)).size).toBe(2);

    // Accepting a suggestion on the first response leaves the second
    // entry untouched, and capture state is per entry.
    const first = scratch[1]!;
    const second = scratch[0]!;
    expect(first.parse?.suggestions.length).toBe(1);
    const ok = await useProviderStore.getState().acceptSuggestion(first.id, 0);
    expect(ok).toBe(true);
    const after = useProviderStore.getState().scratch;
    expect(after.find((entry) => entry.id === first.id)?.accepted).toEqual([0]);
    expect(after.find((entry) => entry.id === second.id)?.accepted).toEqual([]);
    useProviderStore.getState().markCaptured(second.id);
    const final = useProviderStore.getState().scratch;
    expect(final.find((entry) => entry.id === first.id)?.captured).toBe(false);
    expect(final.find((entry) => entry.id === second.id)?.captured).toBe(true);
  });

  it('cancels the minted execution id, not the prepared preview id', async () => {
    // Boxed so TypeScript's control flow cannot narrow the callback assignment.
    const releaseRef: { current: (() => void) | null } = { current: null };
    const { fn, calls } = fakeInvoke((cmd) => {
      if (cmd === 'provider_execute') {
        return new Promise((_resolve, reject) => {
          releaseRef.current = () => reject(new Error('Provider request cancelled'));
        });
      }
      if (cmd === 'provider_cancel') return true;
      return null;
    });
    setProviderApi(providerApiWith(fn));

    const running = useProviderStore.getState().execute(preview());
    await Promise.resolve();
    await useProviderStore.getState().cancelActive();

    const wireId = sentRequests(calls)[0]!.request_id;
    const cancel = calls.find((call) => call.cmd === 'provider_cancel');
    expect(cancel?.args).toMatchObject({ id: wireId });
    expect(wireId).not.toBe('prepared-1');

    releaseRef.current?.();
    await running;
    const entry: ScratchEntry | undefined = useProviderStore.getState().scratch[0];
    expect(entry?.error).toMatch(/cancel/i);
  });
});
