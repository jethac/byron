/**
 * ProvidersPanel behavior: optional assistance that never runs on its own.
 * The exact prepared context is shown before an explicit send; responses
 * land in a session-only scratch area (never the editor, never asserted
 * canon); extraction suggestions need individual acceptance; keys go to the
 * backend only and are never displayed again; keychain and request errors
 * surface in the panel.
 */
import { fireEvent, render, screen, waitFor } from '@testing-library/react';
import { beforeEach, describe, expect, it } from 'vitest';
import { ProvidersPanel } from './ProvidersPanel';
import { useProjectStore } from '../stores/projectStore';
import { useEditorStore } from '../stores/editorStore';
import { useProviderStore, resetProviderStore } from '../stores/providerStore';
import { providerApiWith, setProviderApi } from '../lib/providerApi';
import { setApi } from '../stores/apiHolder';
import { apiWith } from '../lib/ipc';
import { emptySnapshot, makeEntity, makeFact, makeScene, type FakeCall } from '../test/fixtures';
import type { ProviderSettingsWire } from '../lib/providerApi';

const SETTINGS: ProviderSettingsWire = {
  providers: {
    local: {
      name: 'local',
      kind: 'open_ai_compatible',
      base_url: 'http://127.0.0.1:11434/v1',
      model: 'test-model',
      key_ref: 'openai',
    },
  },
  bindings: {
    ask: { role: 'ask', provider: 'local', model: 'test-model', budget_tokens: 512, params: { temperature: 0.2 } },
    critic: { role: 'critic', provider: 'local', model: 'critic-model', budget_tokens: 256, params: {} },
    extractor: { role: 'extractor', provider: 'local', model: 'extract-model', budget_tokens: 1024, params: { temperature: 0 } },
  },
};

const SCENE = makeScene({
  id: 'S1',
  title: 'Scene One',
  position: { book: 1, chapter: 1, scene: 1 },
  text: 'The pilot lands hard on the runway.',
});

function projectSnapshot() {
  return emptySnapshot({
    scenes: [SCENE],
    entities: [makeEntity({ id: 'e1', canonical: 'Pilot', kind: 'character' })],
    facts: [
      makeFact({
        id: 'F1',
        subject: 'e1',
        predicate: 'flies',
        object: { literal: 'the jet' },
        true_from: { book: 1, chapter: 1, scene: 1 },
        revealed_at: { book: 1, chapter: 1, scene: 1 },
      }),
    ],
  });
}

interface Harness {
  calls: FakeCall[];
  respond?: (cmd: string, args: Record<string, unknown> | undefined) => unknown;
}

function install(harness: Harness) {
  const record = (cmd: string, args?: Record<string, unknown>): Promise<unknown> => {
    harness.calls.push({ cmd, args });
    if (harness.respond) return Promise.resolve(harness.respond(cmd, args));
    if (cmd === 'provider_settings') {
      return Promise.resolve({ settings: SETTINGS, revision: 7 });
    }
    if (cmd === 'provider_key_status') return Promise.resolve(false);
    if (cmd === 'get_snapshot' || cmd === 'upsert_fact' || cmd === 'capture_note') {
      return Promise.resolve(projectSnapshot());
    }
    if (cmd === 'provider_capture_result' || cmd === 'provider_accept_suggestion') {
      return Promise.resolve(projectSnapshot());
    }
    if (cmd.startsWith('provider_save_') || cmd.startsWith('provider_remove_')) {
      return Promise.resolve({ settings: SETTINGS, revision: 8 });
    }
    return Promise.resolve(null);
  };
  setApi(apiWith(record));
  setProviderApi(providerApiWith(record));
}

function seedStores(snapshot = projectSnapshot()) {
  useProjectStore.getState().hydrate(snapshot);
  resetProviderStore();
  useProviderStore.setState({ settings: SETTINGS, settingsRevision: 7 });
  useEditorStore.getState().openScene({ id: SCENE.id, title: SCENE.title, text: SCENE.text });
  useEditorStore.getState().markSaved(SCENE.text);
}

beforeEach(() => {
  useEditorStore.getState().reset();
  useProjectStore.setState({ project: null, snapshot: null, status: 'idle', error: null, mutating: false });
});

describe('optional by design', () => {
  it('works and explains itself with no providers configured', () => {
    install({ calls: [] });
    seedStores();
    useProviderStore.setState({ settings: { providers: {}, bindings: {} } });
    render(<ProvidersPanel />);
    expect(screen.getByText(/no provider configured/i)).toBeTruthy();
    expect(screen.getAllByText(/optional/i).length).toBeGreaterThan(0);
    // The writing path is untouched: the editor draft is still there.
    expect(useEditorStore.getState().draft).toBe(SCENE.text);
  });

  it('surfaces a settings load error from the backend', () => {
    install({ calls: [] });
    seedStores();
    useProviderStore.setState({ loadError: 'The provider settings file could not be read (bad JSON); starting from defaults.' });
    render(<ProvidersPanel />);
    expect(screen.getByRole('alert')).toHaveTextContent(/could not be read/i);
  });
});

describe('configuration and keys', () => {
  it('adds a provider, sends the key to the keychain and never displays the value', async () => {
    const calls: FakeCall[] = [];
    install({ calls });
    seedStores();
    render(<ProvidersPanel />);

    fireEvent.change(screen.getByLabelText('Provider name'), { target: { value: 'ollama' } });
    fireEvent.change(screen.getByLabelText('Endpoint URL'), { target: { value: 'http://127.0.0.1:11434/v1' } });
    fireEvent.change(screen.getByLabelText('Model'), { target: { value: 'llama-local' } });
    fireEvent.change(screen.getByLabelText('Key name (optional)'), { target: { value: 'openai' } });
    fireEvent.change(screen.getByLabelText('Key value (optional)'), { target: { value: 'sk-super-secret-42' } });
    fireEvent.click(screen.getByRole('button', { name: /add provider/i }));

    await waitFor(() => expect(calls.some((c) => c.cmd === 'provider_save_config')).toBe(true));
    await waitFor(() => expect(calls.some((c) => c.cmd === 'provider_set_key')).toBe(true));
    const keyCall = calls.find((c) => c.cmd === 'provider_set_key')!;
    expect(keyCall.args).toMatchObject({ name: 'openai', value: 'sk-super-secret-42' });
    // The value is wiped from the form and never rendered anywhere.
    expect((screen.getByLabelText('Key value (optional)') as HTMLInputElement).value).toBe('');
    expect(document.body.textContent).not.toContain('sk-super-secret-42');
  });

  it('shows keychain errors clearly', async () => {
    const calls: FakeCall[] = [];
    install({
      calls,
      respond: (cmd) => {
        if (cmd === 'provider_set_key') throw new Error('keychain unavailable: no secret service');
        return SETTINGS;
      },
    });
    seedStores();
    render(<ProvidersPanel />);
    fireEvent.change(screen.getByLabelText('Key name (optional)'), { target: { value: 'openai' } });
    fireEvent.change(screen.getByLabelText('Key value (optional)'), { target: { value: 'sk-whatever' } });
    fireEvent.click(screen.getByRole('button', { name: /store key/i }));
    await waitFor(() => expect(screen.getAllByRole('alert').some((alert) => /keychain unavailable/i.test(alert.textContent ?? ''))).toBe(true));
  });

  it('binds an operation to provider, model and budget', async () => {
    const calls: FakeCall[] = [];
    install({ calls });
    seedStores();
    render(<ProvidersPanel />);
    fireEvent.change(screen.getByLabelText('Ask provider'), { target: { value: 'local' } });
    fireEvent.change(screen.getByLabelText('Ask model'), { target: { value: 'ask-model' } });
    fireEvent.change(screen.getByLabelText('Ask budget (tokens)'), { target: { value: '300' } });
    fireEvent.click(screen.getByRole('button', { name: /save ask binding/i }));
    await waitFor(() => expect(calls.some((c) => c.cmd === 'provider_save_binding')).toBe(true));
    expect(calls.find((c) => c.cmd === 'provider_save_binding')?.args).toMatchObject({
      binding: { role: 'ask', provider: 'local', model: 'ask-model', budget_tokens: 300 },
    });
  });
});

describe('explicit ask flow', () => {
  it('shows the exact context before sending and never calls without send', () => {
    const calls: FakeCall[] = [];
    install({ calls });
    seedStores();
    render(<ProvidersPanel />);

    fireEvent.change(screen.getByLabelText('Question'), { target: { value: 'Who flies the jet?' } });
    fireEvent.click(screen.getByRole('button', { name: /prepare request/i }));
    const context = screen.getByLabelText('Prepared context') as HTMLTextAreaElement;
    expect(context.value).toContain('Who flies the jet?');
    expect(context.value).toContain('Pilot flies the jet');
    expect(context.value).toContain('[system]');
    expect(context.value).toContain('[user]');
    expect(screen.getByTestId('context-summary').textContent).toContain('local');
    expect(calls.some((c) => c.cmd === 'provider_execute')).toBe(false);
  });

  it('sends only on the explicit send action and puts the response in scratch', async () => {
    const calls: FakeCall[] = [];
    install({
      calls,
      respond: (cmd) => {
        if (cmd === 'provider_execute') {
          return { text: 'The pilot flies the jet.', model: 'test-model', input_tokens: 3, output_tokens: 4 };
        }
        return undefined;
      },
    });
    seedStores();
    render(<ProvidersPanel />);

    fireEvent.change(screen.getByLabelText('Question'), { target: { value: 'Who flies the jet?' } });
    fireEvent.click(screen.getByRole('button', { name: /prepare request/i }));
    fireEvent.click(screen.getByRole('button', { name: /send to local/i }));

    await waitFor(() => expect(calls.some((c) => c.cmd === 'provider_execute')).toBe(true));
    const executeCall = calls.find((c) => c.cmd === 'provider_execute')!;
    expect(executeCall.args).toMatchObject({
      request: {
        operation: 'ask',
        provider: 'local',
        model: 'test-model',
        revision: 7,
        origin: { project_path: useProjectStore.getState().project?.path },
      },
    });
    await waitFor(() => expect(screen.getAllByText('The pilot flies the jet.').length).toBeGreaterThan(0));
    // The response never enters the editor draft.
    expect(useEditorStore.getState().draft).toBe(SCENE.text);
    // And it is not captured into the notebook without an explicit action.
    expect(calls.some((c) => c.cmd === 'capture_note')).toBe(false);
  });

  it('refuses to send an ask when nothing is established at the position', () => {
    const calls: FakeCall[] = [];
    install({ calls });
    seedStores();
    render(<ProvidersPanel />);

    fireEvent.change(screen.getByLabelText('Position'), { target: { value: '1.0.1' } });
    fireEvent.click(screen.getByRole('button', { name: /prepare request/i }));
    const send = screen.getByRole('button', { name: /send to local/i }) as HTMLButtonElement;
    expect(send.disabled).toBe(true);
    expect(screen.getAllByText(/no canon facts/i).length).toBeGreaterThan(0);
  });

  it('captures a response only when asked, through the project-bound command', async () => {
    const calls: FakeCall[] = [];
    install({
      calls,
      respond: (cmd) => {
        if (cmd === 'provider_execute') {
          return { text: 'Useful answer', model: 'test-model', input_tokens: 1, output_tokens: 1 };
        }
        if (cmd === 'provider_capture_result') return projectSnapshot();
        return undefined;
      },
    });
    seedStores();
    render(<ProvidersPanel />);

    fireEvent.change(screen.getByLabelText('Question'), { target: { value: 'Who flies the jet?' } });
    fireEvent.click(screen.getByRole('button', { name: /prepare request/i }));
    fireEvent.click(screen.getByRole('button', { name: /send to local/i }));
    await waitFor(() => expect(screen.getAllByText('Useful answer').length).toBeGreaterThan(0));

    // The scratch card states which project the result belongs to.
    expect(screen.getByTestId('scratch-origin').textContent).toContain('project');
    // And that saving captures the author's (editable) note, not an
    // automatic verbatim copy of the response.
    expect(screen.getByText(/yours to edit/i)).toBeTruthy();

    fireEvent.change(screen.getByLabelText('Capture to notebook'), {
      target: { value: 'My own edited summary' },
    });
    fireEvent.click(screen.getByRole('button', { name: /save note to notebook/i }));
    await waitFor(() => expect(calls.some((c) => c.cmd === 'provider_capture_result')).toBe(true));
    const capture = calls.find((c) => c.cmd === 'provider_capture_result')!;
    expect(capture.args).toMatchObject({
      capture: {
        request_id: expect.any(String),
        body: 'My own edited summary',
        project_path: useProjectStore.getState().project?.path,
      },
    });
    expect(calls.some((c) => c.cmd === 'capture_note')).toBe(false);
  });

  it('cancels an in-flight request', async () => {
    const calls: FakeCall[] = [];
    // Boxed so TypeScript's control flow cannot narrow the callback assignment.
    const releaseRef: { current: ((value: unknown) => void) | null } = { current: null };
    install({
      calls,
      respond: (cmd) => {
        if (cmd === 'provider_execute') {
          return new Promise((resolve) => {
            releaseRef.current = resolve;
          });
        }
        if (cmd === 'provider_cancel') return true;
        return undefined;
      },
    });
    seedStores();
    render(<ProvidersPanel />);

    fireEvent.change(screen.getByLabelText('Question'), { target: { value: 'Who flies the jet?' } });
    fireEvent.click(screen.getByRole('button', { name: /prepare request/i }));
    fireEvent.click(screen.getByRole('button', { name: /send to local/i }));
    await waitFor(() => expect(calls.some((c) => c.cmd === 'provider_execute')).toBe(true));

    fireEvent.click(screen.getByRole('button', { name: /cancel/i }));
    await waitFor(() => expect(calls.some((c) => c.cmd === 'provider_cancel')).toBe(true));
    expect(calls.find((c) => c.cmd === 'provider_cancel')?.args).toMatchObject({ id: expect.any(String) });
    releaseRef.current?.(new Error('Provider request cancelled'));
  });
});

describe('critique flow', () => {
  it('prepares from the saved scene text, never the live draft', () => {
    const calls: FakeCall[] = [];
    install({ calls });
    seedStores();
    render(<ProvidersPanel />);

    fireEvent.change(screen.getByLabelText('Operation'), { target: { value: 'critique' } });
    // The author has typed beyond what is saved.
    useEditorStore.getState().edit('The pilot lands hard. NEW UNSAVED TEXT.');
    fireEvent.click(screen.getByRole('button', { name: /prepare request/i }));
    const context = screen.getByLabelText('Prepared context') as HTMLTextAreaElement;
    expect(context.value).toContain('The pilot lands hard on the runway.');
    expect(context.value).not.toContain('NEW UNSAVED TEXT');
    // The draft is untouched by the whole flow.
    expect(useEditorStore.getState().draft).toContain('NEW UNSAVED TEXT');
  });
});

describe('extraction flow', () => {
  const extractionResponse = JSON.stringify({
    facts: [
      { subject: 'e1', predicate: 'lands', object: { literal: 'on the runway' }, true_from: '1.1.1', revealed_at: '1.1.1' },
      { subject: 'e1', predicate: 'trusts', object: { entity: 'e1' }, true_from: '1.1.1', revealed_at: '1.1.1' },
    ],
  });

  it('writes a fact only on individual acceptance, through the guarded command', async () => {
    const calls: FakeCall[] = [];
    install({
      calls,
      respond: (cmd) => {
        if (cmd === 'provider_execute') {
          return { text: extractionResponse, model: 'extract-model', input_tokens: 10, output_tokens: 20 };
        }
        if (cmd === 'provider_accept_suggestion') return projectSnapshot();
        return undefined;
      },
    });
    seedStores();
    render(<ProvidersPanel />);

    fireEvent.change(screen.getByLabelText('Operation'), { target: { value: 'extract' } });
    fireEvent.click(screen.getByRole('button', { name: /prepare request/i }));
    fireEvent.click(screen.getByRole('button', { name: /send to local/i }));
    await waitFor(() => expect(screen.getAllByText(/e1 flies|e1 trusts|lands|trusts/i).length).toBeGreaterThan(0));

    // Accept the first suggestion only.
    fireEvent.click(screen.getAllByRole('button', { name: /accept/i })[0]!);
    await waitFor(() => expect(calls.some((c) => c.cmd === 'provider_accept_suggestion')).toBe(true));
    const acceptCall = calls.find((c) => c.cmd === 'provider_accept_suggestion')!;
    const accept = (acceptCall.args as { accept: Record<string, unknown> }).accept;
    // The request identity and originating scene travel with the
    // suggestion; the backend builds the fact itself, so no fact payload
    // is invented here.
    expect(typeof accept['request_id']).toBe('string');
    expect(accept['suggestion_index']).toBe(0);
    expect(accept['project_path']).toBe(useProjectStore.getState().project?.path);
    expect(accept['scene_id']).toBe(SCENE.id);
    expect(accept['scene_text']).toBe(SCENE.text);
    expect((accept['suggestion'] as Record<string, unknown>)['subject']).toBe('e1');
    expect(calls.some((c) => c.cmd === 'upsert_fact')).toBe(false);
    // Only one acceptance happened; the other suggestion still waits.
    expect(calls.filter((c) => c.cmd === 'provider_accept_suggestion').length).toBe(1);
    expect(screen.getAllByRole('button', { name: /accept/i }).length).toBe(1);
  });

  it('rejecting a suggestion writes nothing', async () => {
    const calls: FakeCall[] = [];
    install({
      calls,
      respond: (cmd) => {
        if (cmd === 'provider_execute') {
          return { text: extractionResponse, model: 'extract-model', input_tokens: 10, output_tokens: 20 };
        }
        return undefined;
      },
    });
    seedStores();
    render(<ProvidersPanel />);

    fireEvent.change(screen.getByLabelText('Operation'), { target: { value: 'extract' } });
    fireEvent.click(screen.getByRole('button', { name: /prepare request/i }));
    fireEvent.click(screen.getByRole('button', { name: /send to local/i }));
    await waitFor(() => expect(screen.getAllByRole('button', { name: /reject/i }).length).toBe(2));
    fireEvent.click(screen.getAllByRole('button', { name: /reject/i })[0]!);
    expect(calls.some((c) => c.cmd === 'upsert_fact')).toBe(false);
    expect(calls.some((c) => c.cmd === 'provider_accept_suggestion')).toBe(false);
    expect(screen.getAllByRole('button', { name: /reject/i }).length).toBe(1);
  });

  it('surfaces backend acceptance rejections and keeps the suggestion pending', async () => {
    const calls: FakeCall[] = [];
    install({
      calls,
      respond: (cmd) => {
        if (cmd === 'provider_execute') {
          return { text: extractionResponse, model: 'extract-model', input_tokens: 10, output_tokens: 20 };
        }
        if (cmd === 'provider_accept_suggestion') {
          throw new Error('The scene was edited since this request was prepared');
        }
        return undefined;
      },
    });
    seedStores();
    render(<ProvidersPanel />);

    fireEvent.change(screen.getByLabelText('Operation'), { target: { value: 'extract' } });
    fireEvent.click(screen.getByRole('button', { name: /prepare request/i }));
    fireEvent.click(screen.getByRole('button', { name: /send to local/i }));
    await waitFor(() => expect(screen.getAllByRole('button', { name: /accept/i }).length).toBe(2));

    fireEvent.click(screen.getAllByRole('button', { name: /accept/i })[0]!);
    await waitFor(() =>
      expect(screen.getAllByRole('alert').some((alert) => /scene was edited/i.test(alert.textContent ?? ''))).toBe(true),
    );
    // The suggestion stays pending for a fresh extraction.
    expect(screen.getAllByRole('button', { name: /accept/i }).length).toBe(2);
    expect(calls.filter((c) => c.cmd === 'provider_accept_suggestion').length).toBe(1);
  });

  it('shows a parse error and the raw response when extraction output is unusable', async () => {
    const calls: FakeCall[] = [];
    install({
      calls,
      respond: (cmd) => {
        if (cmd === 'provider_execute') {
          return { text: 'I cannot answer that.', model: 'extract-model', input_tokens: 1, output_tokens: 1 };
        }
        return undefined;
      },
    });
    seedStores();
    render(<ProvidersPanel />);

    fireEvent.change(screen.getByLabelText('Operation'), { target: { value: 'extract' } });
    fireEvent.click(screen.getByRole('button', { name: /prepare request/i }));
    fireEvent.click(screen.getByRole('button', { name: /send to local/i }));
    await waitFor(() => expect(screen.getAllByRole('alert').some((alert) => /could not be parsed/i.test(alert.textContent ?? ''))).toBe(true));
    expect(calls.some((c) => c.cmd === 'upsert_fact')).toBe(false);
    expect(screen.getByText(/I cannot answer that\./)).toBeTruthy();
  });
});

describe('errors', () => {
  it('shows execute failures without touching the editor', async () => {
    const calls: FakeCall[] = [];
    install({
      calls,
      respond: (cmd) => {
        if (cmd === 'provider_execute') throw new Error('provider request failed with HTTP status 500 Internal Server Error');
        return undefined;
      },
    });
    seedStores();
    render(<ProvidersPanel />);

    fireEvent.change(screen.getByLabelText('Question'), { target: { value: 'Who flies the jet?' } });
    fireEvent.click(screen.getByRole('button', { name: /prepare request/i }));
    fireEvent.click(screen.getByRole('button', { name: /send to local/i }));
    await waitFor(() => expect(screen.getAllByRole('alert').some((alert) => /HTTP status 500/i.test(alert.textContent ?? ''))).toBe(true));
    expect(useEditorStore.getState().draft).toBe(SCENE.text);
  });
});

describe('repeated sends on one prepared preview', () => {
  const respond = (text: string) => (cmd: string) => {
    if (cmd === 'provider_execute') return { text, model: 'test-model', input_tokens: 1, output_tokens: 1 };
    return undefined;
  };

  function executeCalls(calls: FakeCall[]) {
    return calls.filter((call) => call.cmd === 'provider_execute').map((call) => call.args?.request as Record<string, unknown>);
  }

  it('mints a fresh request id per send with identical approved content and distinct scratch cards', async () => {
    const calls: FakeCall[] = [];
    install({ calls, respond: respond('Answer') });
    seedStores();
    render(<ProvidersPanel />);

    fireEvent.change(screen.getByLabelText('Question'), { target: { value: 'Who flies the jet?' } });
    fireEvent.click(screen.getByRole('button', { name: /prepare request/i }));
    const previewId = document.querySelector('.preview')?.getAttribute('data-request-id');
    expect(previewId).toBeTruthy();

    fireEvent.click(screen.getByRole('button', { name: /send to local/i }));
    await waitFor(() => expect(executeCalls(calls).length).toBe(1));
    // Send is available again after a response.
    await waitFor(() => expect(screen.getByRole('button', { name: /send to local/i })).toBeTruthy());
    fireEvent.click(screen.getByRole('button', { name: /send to local/i }));
    await waitFor(() => expect(executeCalls(calls).length).toBe(2));

    const requests = executeCalls(calls);
    const ids = requests.map((request) => request.request_id);
    expect(new Set(ids).size).toBe(2);
    // The prepared preview's id is never used as an execution id.
    expect(ids).not.toContain(previewId);
    // The approved context is exactly the same in both executions.
    for (const request of requests) {
      expect(request.messages).toEqual(requests[0]!.messages);
      expect(request.revision).toBe(requests[0]!.revision);
      expect(request.origin).toEqual(requests[0]!.origin);
      expect(request).toMatchObject({ operation: 'ask', provider: 'local', model: 'test-model' });
    }
    // Each execution has its own scratch card, keyed by its own id.
    const scratchIds = Array.from(document.querySelectorAll('.scratch-card')).map((card) => card.getAttribute('data-request-id'));
    expect(new Set(scratchIds).size).toBe(2);
    expect(scratchIds).toEqual(ids.slice().reverse());
    expect(scratchIds).not.toContain(previewId);
  });

  it('starts a fresh note for a new response instead of reusing the previous card edits', async () => {
    const calls: FakeCall[] = [];
    let send = 0;
    install({
      calls,
      respond: (cmd) => {
        if (cmd === 'provider_execute') {
          send += 1;
          return { text: send === 1 ? 'First answer' : 'Second answer', model: 'test-model' };
        }
        return undefined;
      },
    });
    seedStores();
    render(<ProvidersPanel />);

    fireEvent.change(screen.getByLabelText('Question'), { target: { value: 'Who flies the jet?' } });
    fireEvent.click(screen.getByRole('button', { name: /prepare request/i }));
    fireEvent.click(screen.getByRole('button', { name: /send to local/i }));
    await waitFor(() => expect(screen.getAllByText('First answer').length).toBeGreaterThan(0));

    // The author edits the note on the first card before sending again.
    fireEvent.change(screen.getAllByLabelText('Capture to notebook')[0]!, { target: { value: 'My edited note' } });
    fireEvent.click(screen.getByRole('button', { name: /send to local/i }));
    await waitFor(() => expect(screen.getAllByText('Second answer').length).toBeGreaterThan(0));

    // The newest card's note starts from its own response, never from the
    // previous card's edited text.
    const noteAreas = screen.getAllByLabelText('Capture to notebook') as HTMLTextAreaElement[];
    expect(noteAreas.length).toBe(2);
    expect(noteAreas[0]!.value).toBe('Second answer');
    expect(noteAreas[1]!.value).toBe('My edited note');
  });

  it('cancels the in-flight execution id minted for this send', async () => {
    const calls: FakeCall[] = [];
    const releaseRef: { current: ((value: unknown) => void) | null } = { current: null };
    install({
      calls,
      respond: (cmd) => {
        if (cmd === 'provider_execute') {
          return new Promise((resolve) => {
            releaseRef.current = resolve;
          });
        }
        if (cmd === 'provider_cancel') return true;
        return undefined;
      },
    });
    seedStores();
    render(<ProvidersPanel />);

    fireEvent.change(screen.getByLabelText('Question'), { target: { value: 'Who flies the jet?' } });
    fireEvent.click(screen.getByRole('button', { name: /prepare request/i }));
    fireEvent.click(screen.getByRole('button', { name: /send to local/i }));
    await waitFor(() => expect(executeCalls(calls).length).toBe(1));

    // The in-flight UI identity is the prepared preview, and cancelling
    // targets the minted execution id.
    const previewId = document.querySelector('.preview')?.getAttribute('data-request-id');
    expect(screen.getByRole('button', { name: /cancel request/i })).toBeTruthy();
    fireEvent.click(screen.getByRole('button', { name: /cancel request/i }));
    await waitFor(() => expect(calls.some((call) => call.cmd === 'provider_cancel')).toBe(true));
    const cancelCall = calls.find((call) => call.cmd === 'provider_cancel')!;
    expect(cancelCall.args).toMatchObject({ id: executeCalls(calls)[0]!.request_id });
    expect(cancelCall.args?.id).not.toBe(previewId);
    releaseRef.current?.(new Error('Provider request cancelled'));
  });
});


describe('delayed project-bound mutations', () => {
  const extractionResponse = JSON.stringify({ facts: [
    { subject: 'e1', predicate: 'lands', object: { literal: 'on the runway' }, true_from: '1.1.1', revealed_at: '1.1.1' },
  ] });
  it.each(['capture', 'accept'] as const)('drops a delayed %s snapshot after switching project', async (operation) => {
    let finish!: (value: ReturnType<typeof projectSnapshot>) => void;
    const pending = new Promise<ReturnType<typeof projectSnapshot>>((resolve) => { finish = resolve; });
    install({ calls: [], respond: (cmd) => {
      if (cmd === 'provider_execute') return { text: extractionResponse, model: 'extract-model' };
      if (cmd === 'provider_capture_result' || cmd === 'provider_accept_suggestion') return pending;
      return undefined;
    }});
    seedStores();
    render(<ProvidersPanel />);
    fireEvent.change(screen.getByLabelText('Operation'), { target: { value: 'extract' } });
    fireEvent.click(screen.getByRole('button', { name: /prepare request/i }));
    fireEvent.click(screen.getByRole('button', { name: /send to local/i }));
    await waitFor(() => expect(useProviderStore.getState().scratch.length).toBe(1));
    expect(useProviderStore.getState().scratch[0]!.parse?.suggestions).toHaveLength(1);
    const id = useProviderStore.getState().scratch[0]!.id;
    const action = operation === 'capture'
      ? useProviderStore.getState().captureResult(id, 'Synthetic note')
      : useProviderStore.getState().acceptSuggestion(id, 0);
    const newer = projectSnapshot();
    newer.project = { ...newer.project, path: '/different-project', title: 'Different project' };
    useProjectStore.getState().hydrate(newer);
    finish(projectSnapshot());
    expect(await action).toBe(false);
    expect(useProjectStore.getState().project?.path).toBe('/different-project');
    expect(useProjectStore.getState().snapshot).toBe(newer);
    const entry = useProviderStore.getState().scratch[0]!;
    expect(entry.captured).toBe(false);
    expect(entry.accepted).toEqual([]);
  });
});
