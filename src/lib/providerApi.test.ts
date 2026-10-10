/**
 * Provider assistance API units: wire bindings, the pure preview builders
 * (exact approved context, bounded), and lenient extraction parsing. No
 * real provider is ever contacted; the invoke seam is a recording fake.
 */
import { describe, expect, it } from 'vitest';
import {
  buildAskPreview,
  buildCritiquePreview,
  buildExtractionPreview,
  bindingFor,
  MAX_ENTITIES,
  MAX_FACTS,
  MAX_SCENE_CHARS,
  parseExtraction,
  providerFor,
  providerApiWith,
  acceptanceRequest,
  type ProviderSettingsWire,
} from './providerApi';
import { emptySnapshot, makeAlias, makeEntity, makeFact, makeScene } from '../test/fixtures';
import type { ProjectSnapshot } from '@contract/snapshot';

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

function snapshotWithFacts(count: number, confidence: 'asserted' | 'proposed' = 'asserted', revealedChapter = 1): ProjectSnapshot {
  return emptySnapshot({
    entities: [makeEntity({ id: 'e1', canonical: 'Pilot' })],
    facts: Array.from({ length: count }, (_, index) =>
      makeFact({
        id: `F${index}`,
        subject: 'e1',
        predicate: 'flies',
        object: { literal: `jet ${index}` },
        true_from: { book: 1, chapter: 1, scene: 1 },
        revealed_at: { book: 1, chapter: revealedChapter, scene: 1 },
        confidence,
      }),
    ),
  });
}

describe('binding and provider lookup', () => {
  it('maps operations to their roles and resolves the bound provider', () => {
    expect(bindingFor(SETTINGS, 'ask')?.model).toBe('test-model');
    expect(bindingFor(SETTINGS, 'critique')?.model).toBe('critic-model');
    expect(bindingFor(SETTINGS, 'extract')?.model).toBe('extract-model');
    const binding = bindingFor(SETTINGS, 'ask');
    expect(providerFor(SETTINGS, binding!)?.name).toBe('local');
  });

  it('returns null when nothing is bound or the provider is gone', () => {
    expect(bindingFor({ providers: {}, bindings: {} }, 'ask')).toBeNull();
    const orphan = { providers: {}, bindings: SETTINGS.bindings };
    expect(providerFor(orphan, bindingFor(orphan, 'ask')!)).toBeNull();
  });
});

describe('ask previews', () => {
  it('sends only facts established at the position, excluding proposed ones', () => {
    const snapshot = snapshotWithFacts(3);
    const preview = buildAskPreview({
      question: 'Who flies the jets at this point?',
      position: { book: 1, chapter: 2, scene: 1 },
      snapshot,
      settings: SETTINGS,
      requestId: 'req-1',
      projectPath: '/projects/series.byron',
      revision: 7,
    });
    expect(preview.established).toBe(true);
    expect(preview.canSend).toBe(true);
    expect(preview.evidenceFactIds).toEqual(['F0', 'F1', 'F2']);
    const user = preview.messages.find((m) => m.role === 'user');
    expect(user?.content).toContain('Who flies the jets at this point?');
    expect(user?.content).toContain('jet 0');
    expect(preview.provider).toBe('local');
    expect(preview.model).toBe('test-model');
    expect(preview.budgetTokens).toBe(512);
    expect(preview.temperature).toBe(0.2);
    // The request is bound to the project and configuration it was
    // prepared against: origin identity and settings revision.
    expect(preview.origin).toEqual({ project_path: '/projects/series.byron' });
    expect(preview.revision).toBe(7);
    expect(preview.endpoint).toBe('http://127.0.0.1:11434/v1');
    // The provider, endpoint, model, budget and temperature are named in
    // the shown context so the author sees exactly who gets what.
    expect(preview.contextSummary).toContain('local');
    expect(preview.contextSummary).toContain('http://127.0.0.1:11434/v1');
    expect(preview.contextSummary).toMatch(/512/);
    expect(preview.contextSummary).toMatch(/0\.2/);
  });

  it('hides facts revealed after the position and all proposed facts', () => {
    const snapshot = snapshotWithFacts(2, 'asserted', 9);
    const proposed = snapshotWithFacts(2, 'proposed', 1);
    const later = buildAskPreview({
      question: 'q',
      position: { book: 1, chapter: 2, scene: 1 },
      snapshot,
      settings: SETTINGS,
      requestId: 'r',
      projectPath: '/projects/series.byron',
      revision: 1,
    });
    expect(later.established).toBe(false);
    expect(later.canSend).toBe(false);
    expect(later.sendBlockedReason).toBeTruthy();
    const unproven = buildAskPreview({
      question: 'q',
      position: { book: 1, chapter: 2, scene: 1 },
      snapshot: proposed,
      settings: SETTINGS,
      requestId: 'r',
      projectPath: '/projects/series.byron',
      revision: 1,
    });
    expect(unproven.established).toBe(false);
    expect(unproven.canSend).toBe(false);
  });

  it('cannot send without a binding for the ask role', () => {
    const preview = buildAskPreview({
      question: 'q',
      position: { book: 1, chapter: 1, scene: 1 },
      snapshot: snapshotWithFacts(1),
      settings: { providers: SETTINGS.providers, bindings: {} },
      requestId: 'r',
      projectPath: '/p',
      revision: 1,
    });
    expect(preview.canSend).toBe(false);
    expect(preview.sendBlockedReason).toMatch(/ask/i);
  });

  it('cannot send an empty question', () => {
    const preview = buildAskPreview({
      question: '   ',
      position: { book: 1, chapter: 1, scene: 1 },
      snapshot: snapshotWithFacts(1),
      settings: SETTINGS,
      requestId: 'r',
      projectPath: '/p',
      revision: 1,
    });
    expect(preview.canSend).toBe(false);
  });

  it('caps the number of included facts', () => {
    const snapshot = snapshotWithFacts(MAX_FACTS + 50);
    const preview = buildAskPreview({
      question: 'q',
      position: { book: 1, chapter: 2, scene: 1 },
      snapshot,
      settings: SETTINGS,
      requestId: 'r',
      projectPath: '/p',
      revision: 1,
    });
    expect(preview.evidenceFactIds.length).toBe(MAX_FACTS);
    expect(preview.contextSummary).toMatch(/limit|cap|only/i);
  });
});

describe('critique previews', () => {
  it('uses the saved scene text and lists the scene findings', () => {
    const scene = makeScene({ id: 'S1', title: 'Scene', position: { book: 1, chapter: 1, scene: 1 }, text: 'The pilot lands hard.' });
    const snapshot = emptySnapshot({
      scenes: [scene],
      findings: [
        { id: 'FD1', rule: 'dropped_thread', severity: 'warning', span: null, position: { book: 1, chapter: 1, scene: 1 }, message: 'Thread not mentioned', evidence: [], fix: null, context_sent: null },
        { id: 'FD2', rule: 'early_reveal', severity: 'error', span: null, position: { book: 1, chapter: 5, scene: 1 }, message: 'Later problem', evidence: [], fix: null, context_sent: null },
      ],
    });
    const preview = buildCritiquePreview({
      scene,
      snapshot,
      settings: SETTINGS,
      requestId: 'r',
      projectPath: '/projects/series.byron',
      revision: 3,
    });
    expect(preview.canSend).toBe(true);
    const user = preview.messages.find((m) => m.role === 'user')!;
    expect(user.content).toContain('The pilot lands hard.');
    expect(user.content).toContain('Thread not mentioned');
    expect(user.content).not.toContain('Later problem');
    expect(preview.contextSummary).toContain('critic-model');
    expect(preview.origin).toEqual({
      project_path: '/projects/series.byron',
      scene_id: 'S1',
      scene_text: 'The pilot lands hard.',
    });
    expect(preview.revision).toBe(3);
  });

  it('truncates oversized scene text explicitly', () => {
    const scene = makeScene({ id: 'S1', title: 'S', position: { book: 1, chapter: 1, scene: 1 }, text: 'x'.repeat(MAX_SCENE_CHARS + 5000) });
    const preview = buildCritiquePreview({ scene, snapshot: emptySnapshot(), settings: SETTINGS, requestId: 'r', projectPath: '/p', revision: 1 });
    const user = preview.messages.find((m) => m.role === 'user')!;
    expect(user.content.length).toBeLessThan(MAX_SCENE_CHARS + 5000);
    expect(user.content).toMatch(/truncated/i);
    expect(preview.contextSummary).toMatch(/truncated/i);
  });

  it('cannot send an empty scene', () => {
    const scene = makeScene({ id: 'S1', title: 'S', position: { book: 1, chapter: 1, scene: 1 }, text: '  ' });
    const preview = buildCritiquePreview({ scene, snapshot: emptySnapshot(), settings: SETTINGS, requestId: 'r', projectPath: '/p', revision: 1 });
    expect(preview.canSend).toBe(false);
  });
});

describe('extraction previews', () => {
  it('lists entity ids, canonical names and the scene text', () => {
    const scene = makeScene({ id: 'S1', title: 'S', position: { book: 1, chapter: 1, scene: 1 }, text: 'Maverick lands the jet.' });
    const snapshot = emptySnapshot({
      scenes: [scene],
      entities: [makeEntity({ id: 'e1', canonical: 'Pilot', kind: 'character' })],
      aliases: [makeAlias({ id: 'a1', entity: 'e1', name: 'Callsign', known_from: { book: 1, chapter: 1, scene: 1 } })],
    });
    const preview = buildExtractionPreview({ scene, snapshot, settings: SETTINGS, requestId: 'r', projectPath: '/projects/series.byron', revision: 2 });
    expect(preview.canSend).toBe(true);
    expect(preview.origin).toEqual({
      project_path: '/projects/series.byron',
      scene_id: 'S1',
      scene_text: 'Maverick lands the jet.',
    });
    expect(preview.revision).toBe(2);
    const user = preview.messages.find((m) => m.role === 'user')!;
    expect(user.content).toContain('e1');
    expect(user.content).toContain('Pilot');
    expect(user.content).toContain('Maverick lands the jet.');
    const system = preview.messages.find((m) => m.role === 'system')!;
    expect(system.content).toMatch(/json/i);
  });

  it('caps the entity list', () => {
    const scene = makeScene({ id: 'S1', title: 'S', position: { book: 1, chapter: 1, scene: 1 }, text: 'text' });
    const snapshot = emptySnapshot({
      entities: Array.from({ length: MAX_ENTITIES + 10 }, (_, i) => makeEntity({ id: `e${i}`, canonical: `Entity ${i}` })),
    });
    const preview = buildExtractionPreview({ scene, snapshot, settings: SETTINGS, requestId: 'r', projectPath: '/p', revision: 1 });
    expect(preview.contextSummary).toMatch(/limit|cap|only/i);
  });
});

describe('extraction response parsing', () => {
  it('parses a well-formed facts payload', () => {
    const parsed = parseExtraction(
      JSON.stringify({
        facts: [
          { subject: 'e1', predicate: 'flies', object: { literal: 'F-14' }, true_from: '1.1.1', revealed_at: '1.1.1' },
          { subject: 'e1', predicate: 'trusts', object: { entity: 'e2' }, true_from: { book: 1, chapter: 1, scene: 2 }, revealed_at: { book: 1, chapter: 1, scene: 2 } },
        ],
      }),
    );
    expect(parsed.parseError).toBeNull();
    expect(parsed.suggestions.length).toBe(2);
    expect(parsed.suggestions[0]?.true_from).toEqual({ book: 1, chapter: 1, scene: 1 });
    expect(parsed.suggestions[1]?.object).toEqual({ entity: 'e2' });
  });

  it('accepts fenced JSON and bare arrays', () => {
    const fenced = parseExtraction('```json\n[{"subject":"e1","predicate":"flies","object":{"literal":"x"},"true_from":"1.1.1","revealed_at":"1.1.1"}]\n```');
    expect(fenced.suggestions.length).toBe(1);
    const bare = parseExtraction('[{"subject":"e1","predicate":"flies","object":{"literal":"x"},"true_from":"1.1.1","revealed_at":"1.1.1"}]');
    expect(bare.suggestions.length).toBe(1);
  });

  it('drops invalid suggestions and reports how many', () => {
    const parsed = parseExtraction(
      JSON.stringify({
        facts: [
          { subject: 'e1', predicate: 'ok', object: { literal: 'x' }, true_from: '1.1.1', revealed_at: '1.1.1' },
          { subject: '', predicate: 'no subject', object: { literal: 'x' }, true_from: '1.1.1', revealed_at: '1.1.1' },
          { subject: 'e1', predicate: 'no object', object: {}, true_from: '1.1.1', revealed_at: '1.1.1' },
          { subject: 'e1', predicate: 'bad position', object: { literal: 'x' }, true_from: 'yesterday', revealed_at: '1.1.1' },
        ],
      }),
    );
    expect(parsed.suggestions.length).toBe(1);
    expect(parsed.invalidCount).toBe(3);
  });

  it('reports a parse error for garbage without echoing it', () => {
    const parsed = parseExtraction('I cannot do that.');
    expect(parsed.parseError).toBeTruthy();
    expect(parsed.suggestions.length).toBe(0);
  });

  it('shapes an acceptance request around the executed request identity, not model claims', () => {
    const parsed = parseExtraction('[{"subject":"e1","predicate":"flies","object":{"literal":"F-14"},"true_from":"1.1.1","revealed_at":"1.1.1"}]');
    const request = acceptanceRequest(parsed.suggestions[0]!, {
      requestId: 'req-9',
      suggestionIndex: 0,
      origin: { project_path: '/p', scene_id: 'S1', scene_text: 'saved text' },
    });
    expect(request).toEqual({
      request_id: 'req-9',
      suggestion_index: 0,
      suggestion: {
        subject: 'e1',
        predicate: 'flies',
        object: { literal: 'F-14' },
        true_from: { book: 1, chapter: 1, scene: 1 },
        revealed_at: { book: 1, chapter: 1, scene: 1 },
      },
      project_path: '/p',
      scene_id: 'S1',
      scene_text: 'saved text',
    });
  });
});

describe('provider api over the invoke seam', () => {
  it('executes with the exact approved request and validates the result shape', async () => {
    const calls: { cmd: string; args: unknown }[] = [];
    const api = providerApiWith(async (cmd, args) => {
      calls.push({ cmd, args });
      if (cmd === 'provider_execute') {
        return { text: 'Answer', model: 'test-model', input_tokens: 3, output_tokens: 5 };
      }
      throw new Error(`unexpected ${cmd}`);
    });
    const result = await api.execute({
      request_id: 'r1',
      operation: 'ask',
      provider: 'local',
      model: 'test-model',
      max_output_tokens: 512,
      revision: 7,
      origin: { project_path: '/p' },
      messages: [{ role: 'user', content: 'q' }],
    });
    expect(result.text).toBe('Answer');
    expect(result.request_id).toBe('r1');
    expect(result.origin).toEqual({ project_path: '/p' });
    expect(calls[0]?.cmd).toBe('provider_execute');
    expect(calls[0]?.args).toMatchObject({
      request: { request_id: 'r1', max_output_tokens: 512, revision: 7, origin: { project_path: '/p' } },
    });
  });

  it('sends guarded capture and acceptance through the project-bound commands', async () => {
    const calls: { cmd: string; args: unknown }[] = [];
    const api = providerApiWith(async (cmd, args) => {
      calls.push({ cmd, args });
      if (cmd === 'provider_capture_result' || cmd === 'provider_accept_suggestion') {
        return { project: { path: '/p' }, notebook: [], facts: [] };
      }
      throw new Error(`unexpected ${cmd}`);
    });
    await api.captureResult({ request_id: 'r1', body: 'Keep this', project_path: '/p' });
    await api.acceptSuggestion({
      request_id: 'r1',
      suggestion_index: 2,
      suggestion: {
        subject: 'e1',
        predicate: 'flies',
        object: { literal: 'F-14' },
        true_from: { book: 1, chapter: 1, scene: 1 },
        revealed_at: { book: 1, chapter: 1, scene: 1 },
      },
      project_path: '/p',
      scene_id: 'S1',
      scene_text: 'saved',
    });
    expect(calls.map((c) => c.cmd)).toEqual(['provider_capture_result', 'provider_accept_suggestion']);
    expect(calls[0]?.args).toEqual({ capture: { request_id: 'r1', body: 'Keep this', project_path: '/p' } });
    expect(calls[1]?.args).toMatchObject({
      accept: { request_id: 'r1', suggestion_index: 2, project_path: '/p', scene_id: 'S1', scene_text: 'saved' },
    });
  });

  it('rejects malformed execute results instead of inventing text', async () => {
    const api = providerApiWith(async () => ({ nope: true }));
    await expect(
      api.execute({ request_id: 'r', operation: 'ask', provider: 'p', model: 'm', max_output_tokens: 1, revision: 0, origin: { project_path: '/p' }, messages: [] }),
    ).rejects.toThrow(/malformed/i);
  });

  it('passes settings, key and cancel commands through untouched', async () => {
    const calls: { cmd: string; args: unknown }[] = [];
    const api = providerApiWith(async (cmd, args) => {
      calls.push({ cmd, args });
      if (cmd === 'provider_settings') return { settings: { providers: {}, bindings: {} }, revision: 4 };
      if (cmd === 'provider_key_status') return true;
      if (cmd === 'provider_cancel') return true;
      return null;
    });
    const view = await api.getSettings();
    expect(view.revision).toBe(4);
    expect(view.settings.providers).toEqual({});
    await api.saveProvider(SETTINGS.providers.local!);
    await api.removeProvider('local');
    await api.saveBinding(SETTINGS.bindings.ask!);
    await api.removeBinding('ask');
    await api.setKey('openai', 'sk-value');
    expect(await api.keyStatus('openai')).toBe(true);
    await api.deleteKey('openai');
    expect(await api.cancel('r1')).toBe(true);
    expect(calls.map((c) => c.cmd)).toEqual([
      'provider_settings',
      'provider_save_config',
      'provider_remove_config',
      'provider_save_binding',
      'provider_remove_binding',
      'provider_set_key',
      'provider_key_status',
      'provider_delete_key',
      'provider_cancel',
    ]);
    expect(calls.find((c) => c.cmd === 'provider_set_key')?.args).toEqual({ name: 'openai', value: 'sk-value' });
    expect(calls.find((c) => c.cmd === 'provider_cancel')?.args).toEqual({ id: 'r1' });
  });
});
