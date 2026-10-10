/**
 * Optional provider assistance: typed bindings for the native provider
 * commands plus the pure preview builders that make every request visible
 * to the author before it is sent.
 *
 * This file is deliberately self-contained (it does not import from
 * `api.ts`, which another lane owns): it uses the same injectable-invoke
 * seam and the same Tauri-availability guard, so behavior tests run
 * without a backend and the default instance fails honestly outside
 * Tauri.
 */
import { invoke } from '@tauri-apps/api/core';
import type {
  Entity,
  Fact,
  Finding,
  Position,
  ProjectSnapshot,
  Scene,
} from '@contract/snapshot';
import { comparePositions, positionKey, positionWithin } from '@contract/snapshot';
import { factLine } from './canon';
import { isTauriAvailable } from './ipc';

// -------------------------------------------------------------- wire types

export type ProviderOperation = 'ask' | 'critique' | 'extract';

export type ProviderRoleName =
  | 'planner'
  | 'drafter'
  | 'critic'
  | 'checker'
  | 'extractor'
  | 'ask'
  | 'embedder';

export interface ProviderMessage {
  role: string;
  content: string;
}

export interface ProviderConfigWire {
  name: string;
  kind: 'open_ai_compatible' | 'ollama';
  base_url: string;
  model: string;
  /** Name of the OS-keychain entry; never a key value. */
  key_ref?: string | null;
}

export interface SamplingParamsWire {
  temperature?: number | null;
  top_p?: number | null;
}

export interface RoleBindingWire {
  role: ProviderRoleName;
  provider: string;
  model: string;
  budget_tokens: number;
  params: SamplingParamsWire;
}

export interface ProviderSettingsWire {
  providers: Record<string, ProviderConfigWire>;
  bindings: Partial<Record<ProviderRoleName, RoleBindingWire>>;
}

export interface ExecuteRequestWire {
  request_id: string;
  operation: ProviderOperation;
  provider: string;
  model: string;
  max_output_tokens: number;
  /** Opaque settings revision the request was prepared against. */
  revision: number;
  /** The project (and scene) the approved context was built from. */
  origin: RequestOriginWire;
  messages: ProviderMessage[];
}

/** Where a prepared request came from: canonical project path, and for
 * critique/extraction the exact saved scene text that was sent. */
export interface RequestOriginWire {
  project_path: string;
  scene_id?: string;
  scene_text?: string;
}

export interface ProviderResultWire {
  request_id: string;
  operation: ProviderOperation;
  origin: RequestOriginWire;
  provider: string;
  text: string;
  model: string;
  input_tokens: number | null;
  output_tokens: number | null;
}

/** Settings plus the opaque revision of the effective configuration. */
export interface SettingsViewWire {
  settings: ProviderSettingsWire;
  revision: number;
}

export interface CaptureResultWire {
  request_id: string;
  body: string;
  project_path: string;
}

export interface AcceptSuggestionWire {
  request_id: string;
  suggestion_index: number;
  suggestion: ExtractionSuggestion;
  project_path: string;
  scene_id: string;
  scene_text: string;
}

/** The operation each assistance flow binds to. */
export const OPERATION_ROLES: Record<ProviderOperation, ProviderRoleName> = {
  ask: 'ask',
  critique: 'critic',
  extract: 'extractor',
};

// ------------------------------------------------------ bounded context

/** Longest scene text sent in one request. */
export const MAX_SCENE_CHARS = 24_000;
/** Longest fact list sent in one request. */
export const MAX_FACTS = 200;
/** Longest entity list sent in one request. */
export const MAX_ENTITIES = 100;

const TRUNCATION_MARKER = '…[truncated for the request]';

function truncate(text: string, limit: number): { text: string; truncated: boolean } {
  if (text.length <= limit) return { text, truncated: false };
  return { text: text.slice(0, limit) + TRUNCATION_MARKER, truncated: true };
}

// -------------------------------------------------------------- previews

export interface RequestPreview {
  requestId: string;
  operation: ProviderOperation;
  provider: string;
  /** Effective endpoint the request would be sent to. */
  endpoint: string;
  model: string;
  budgetTokens: number;
  temperature: number | null;
  /** Opaque settings revision this request is valid against. */
  revision: number;
  /** Project (and scene) the approved context was built from. */
  origin: RequestOriginWire;
  /** Human-readable statement of exactly what will be sent, and to whom. */
  contextSummary: string;
  /** The full payload the author is approving. */
  messages: ProviderMessage[];
  /** Ask only: canon facts exist at the position. */
  established: boolean;
  /** Ask only: the fact ids used as evidence. */
  evidenceFactIds: string[];
  canSend: boolean;
  sendBlockedReason: string | null;
}

export function bindingFor(
  settings: ProviderSettingsWire,
  operation: ProviderOperation,
): RoleBindingWire | null {
  return settings.bindings[OPERATION_ROLES[operation]] ?? null;
}

export function providerFor(
  settings: ProviderSettingsWire,
  binding: RoleBindingWire | null,
): ProviderConfigWire | null {
  if (!binding) return null;
  return settings.providers[binding.provider] ?? null;
}

function noSend(
  binding: RoleBindingWire | null,
  provider: ProviderConfigWire | null,
  operation: ProviderOperation,
): { canSend: boolean; sendBlockedReason: string | null } {
  if (!binding) {
    const role = OPERATION_ROLES[operation];
    return {
      canSend: false,
      sendBlockedReason: `No provider binding is configured for the ${role} role. Set one under Bindings first — assistance stays off until then.`,
    };
  }
  if (!provider) {
    return {
      canSend: false,
      sendBlockedReason: `The ${OPERATION_ROLES[operation]} binding points at provider “${binding.provider}”, which no longer exists. Rebind the role first.`,
    };
  }
  return { canSend: true, sendBlockedReason: null };
}

/** Facts the author's question may rely on at `position` (author scope). */
export function establishedFacts(snapshot: ProjectSnapshot, position: Position, limit = MAX_FACTS): Fact[] {
  return snapshot.facts
    .filter((f) => f.confidence !== 'proposed' && positionWithin(f.revealed_at, position))
    .slice(0, limit);
}

function buildPreview(params: {
  requestId: string;
  operation: ProviderOperation;
  settings: ProviderSettingsWire;
  revision: number;
  origin: RequestOriginWire;
  system: string;
  user: string;
  contextSummary: string;
  established?: boolean;
  evidenceFactIds?: string[];
  blocked?: string | null;
}): RequestPreview {
  const binding = bindingFor(params.settings, params.operation);
  const provider = providerFor(params.settings, binding);
  const gate = noSend(binding, provider, params.operation);
  const blocked = params.blocked ?? (gate.canSend ? null : gate.sendBlockedReason);
  return {
    requestId: params.requestId,
    operation: params.operation,
    provider: provider?.name ?? binding?.provider ?? '',
    endpoint: provider?.base_url ?? '',
    model: binding?.model ?? '',
    budgetTokens: binding?.budget_tokens ?? 0,
    temperature: binding?.params.temperature ?? null,
    revision: params.revision,
    origin: params.origin,
    contextSummary: params.contextSummary,
    messages: [
      { role: 'system', content: params.system },
      { role: 'user', content: params.user },
    ],
    established: params.established ?? true,
    evidenceFactIds: params.evidenceFactIds ?? [],
    canSend: blocked === null,
    sendBlockedReason: blocked,
  };
}

/** The effective endpoint/temperature/budget line shown with every
 * preview, so the author approves a whole configuration, not just a
 * provider/model name. */
function configurationSummary(
  settings: ProviderSettingsWire,
  operation: ProviderOperation,
): string {
  const binding = bindingFor(settings, operation);
  const provider = providerFor(settings, binding);
  const parts = [
    `endpoint ${provider?.base_url ?? '—'}`,
    `model ${binding?.model ?? '—'}`,
    `budget ${binding?.budget_tokens ?? 0} tokens`,
    `temperature ${binding?.params.temperature ?? 'default'}`,
  ];
  return parts.join(', ');
}

export function buildAskPreview(params: {
  question: string;
  position: Position;
  snapshot: ProjectSnapshot;
  settings: ProviderSettingsWire;
  requestId: string;
  projectPath: string;
  revision: number;
}): RequestPreview {
  const question = params.question.trim();
  const facts = establishedFacts(params.snapshot, params.position);
  const established = facts.length > 0;

  const factLines = facts.map((fact, index) => `${index + 1}. [${fact.id}] ${factLine(params.snapshot, fact, null)}`);
  const aliasLines = namesInEffect(params.snapshot, params.position);
  const user = [
    `Established canon facts at position ${positionKey(params.position)}:`,
    factLines.length > 0 ? factLines.join('\n') : '(none)',
    aliasLines.length > 0 ? `\nNames in effect at this position: ${aliasLines.join('; ')}.` : '',
    `\nQuestion: ${question}`,
  ]
    .filter(Boolean)
    .join('\n');

  const summary = [
    'Operation: ask',
    `Provider: ${providerFor(params.settings, bindingFor(params.settings, 'ask'))?.name ?? '—'}`,
    `Configuration: ${configurationSummary(params.settings, 'ask')}`,
    `Project: ${params.projectPath}`,
    facts.length > 0
      ? `Includes ${facts.length} established canon fact${facts.length === 1 ? '' : 's'} (limit ${MAX_FACTS}).`
      : 'No canon facts at this position.',
  ].join(' · ');

  return buildPreview({
    requestId: params.requestId,
    operation: 'ask',
    settings: params.settings,
    revision: params.revision,
    origin: { project_path: params.projectPath },
    system:
      'You answer questions about the author’s series using only the canon facts provided. If the facts do not answer the question, say exactly that — never answer from your own knowledge.',
    user,
    contextSummary: summary,
    established,
    evidenceFactIds: facts.map((fact) => fact.id),
    blocked: !established
      ? 'No canon facts are established at this position, so a model could only answer from its own knowledge. Nothing is sent.'
      : question.length === 0
        ? 'Type a question first.'
        : null,
  });
}

function namesInEffect(snapshot: ProjectSnapshot, position: Position): string[] {
  return snapshot.aliases
    .filter((alias) => positionWithin(alias.known_from, position))
    .filter((alias) => !alias.known_until || comparePositions(alias.known_until, position) > 0)
    .sort((a, b) => comparePositions(a.known_from, b.known_from))
    .map((alias) => {
      const entity = snapshot.entities.find((e) => e.id === alias.entity);
      return entity ? `${entity.canonical} is known as “${alias.name}”` : `“${alias.name}”`;
    });
}

function findingsForScene(snapshot: ProjectSnapshot, scene: Scene, limit = 20): Finding[] {
  const sceneKey = positionKey(scene.position);
  return snapshot.findings
    .filter((finding) => finding.position && positionKey(finding.position) === sceneKey)
    .slice(0, limit);
}

export function buildCritiquePreview(params: {
  scene: Scene;
  snapshot: ProjectSnapshot;
  settings: ProviderSettingsWire;
  requestId: string;
  projectPath: string;
  revision: number;
}): RequestPreview {
  // Critique always reads the scene as saved in the project, never the
  // editor's live draft; the author's draft is never sent or altered.
  const sceneText = truncate(params.scene.text, MAX_SCENE_CHARS);
  const findings = findingsForScene(params.snapshot, params.scene);
  const findingLines = findings.map((finding) => `- [${finding.severity}] ${finding.message}`);

  const user = [
    `Scene “${params.scene.title}” at position ${positionKey(params.scene.position)} (the saved text):`,
    sceneText.text,
    findings.length > 0 ? `\nExisting continuity findings for this scene:\n${findingLines.join('\n')}` : '\nNo existing findings for this scene.',
    '\nCritique this scene: continuity with the established canon, pacing, clarity, and anything a reader would trip over. Be specific and concise.',
  ].join('\n');

  const summary = [
    'Operation: critique',
    `Provider: ${providerFor(params.settings, bindingFor(params.settings, 'critique'))?.name ?? '—'}`,
    `Configuration: ${configurationSummary(params.settings, 'critique')}`,
    `Project: ${params.projectPath}`,
    `Sends the saved text of scene “${params.scene.title}” (${sceneText.truncated ? 'truncated' : `${params.scene.text.length} characters`})`,
    findings.length > 0 ? `and ${findings.length} existing finding${findings.length === 1 ? '' : 's'}.` : '.',
    'Your unsaved draft is not sent.',
  ].join(' ');

  return buildPreview({
    requestId: params.requestId,
    operation: 'critique',
    settings: params.settings,
    revision: params.revision,
    origin: {
      project_path: params.projectPath,
      scene_id: params.scene.id,
      // The full saved text is the evidence the acceptance guard checks
      // later, even when the request itself was truncated for size.
      scene_text: params.scene.text,
    },
    system:
      'You are a candid fiction critique assistant. Comment only on the material provided; do not invent scenes or canon.',
    user,
    contextSummary: summary,
    blocked: params.scene.text.trim().length === 0 ? 'This scene has no saved text to critique yet.' : null,
  });
}

export function buildExtractionPreview(params: {
  scene: Scene;
  snapshot: ProjectSnapshot;
  settings: ProviderSettingsWire;
  requestId: string;
  projectPath: string;
  revision: number;
}): RequestPreview {
  const sceneText = truncate(params.scene.text, MAX_SCENE_CHARS);
  const entities: Entity[] = params.snapshot.entities.slice(0, MAX_ENTITIES);
  const entityLines = entities.map((entity) => `- id: ${entity.id} · kind: ${entity.kind} · name: ${entity.canonical}`);

  const user = [
    `Scene “${params.scene.title}” at position ${positionKey(params.scene.position)} (the saved text):`,
    sceneText.text,
    '\nKnown entities:',
    entityLines.length > 0 ? entityLines.join('\n') : '(none registered yet)',
    '\nExtract canon facts asserted by this scene. Respond with JSON only:',
    '{"facts": [{"subject": "<entity id>", "predicate": "<present-tense verb phrase>", "object": {"literal": "<text>"} | {"entity": "<entity id>"}, "true_from": "<book.chapter.scene>", "revealed_at": "<book.chapter.scene>"}]}',
    'Use only entity ids from the list for subjects and entity objects. Omit facts that are not clearly asserted by the scene.',
  ].join('\n');

  const summary = [
    'Operation: extraction',
    `Provider: ${providerFor(params.settings, bindingFor(params.settings, 'extract'))?.name ?? '—'}`,
    `Configuration: ${configurationSummary(params.settings, 'extract')}`,
    `Project: ${params.projectPath}`,
    `Sends the saved text of scene “${params.scene.title}” (${sceneText.truncated ? 'truncated' : `${params.scene.text.length} characters`})`,
    entities.length > 0 ? `and ${entities.length} registered entities (limit ${MAX_ENTITIES}).` : '.',
    'Suggestions stay in review until you accept each one; nothing is written to canon automatically.',
  ].join(' ');

  return buildPreview({
    requestId: params.requestId,
    operation: 'extract',
    settings: params.settings,
    revision: params.revision,
    origin: {
      project_path: params.projectPath,
      scene_id: params.scene.id,
      scene_text: params.scene.text,
    },
    system:
      'You extract structured canon facts from fiction prose. Respond with the requested JSON and nothing else.',
    user,
    contextSummary: summary,
    blocked: params.scene.text.trim().length === 0 ? 'This scene has no saved text to extract from yet.' : null,
  });
}

// -------------------------------------------------- extraction responses

export interface ExtractionSuggestion {
  subject: string;
  predicate: string;
  object: { entity?: string; literal?: string };
  true_from: Position;
  revealed_at: Position;
}

export interface ExtractionParse {
  suggestions: ExtractionSuggestion[];
  invalidCount: number;
  parseError: string | null;
}

/** Accepts `{book,chapter,scene}` objects or tolerant `b.c.s` strings. */
function parseSuggestionPosition(value: unknown): Position | null {
  if (typeof value === 'object' && value !== null) {
    const record = value as Record<string, unknown>;
    const book = Number(record['book']);
    const chapter = Number(record['chapter']);
    const scene = Number(record['scene']);
    if ([book, chapter, scene].every((n) => Number.isInteger(n) && n >= 0)) {
      return { book, chapter, scene };
    }
    return null;
  }
  if (typeof value !== 'string') return null;
  const text = value.trim();
  if (!/^\d+(\.\d+){0,2}$/.test(text)) return null;
  const parts = text.split('.').map(Number);
  const [book = 1, chapter = 0, scene = 0] = parts;
  return { book, chapter, scene };
}

function parseSuggestion(entry: unknown): ExtractionSuggestion | null {
  if (typeof entry !== 'object' || entry === null) return null;
  const record = entry as Record<string, unknown>;
  const subject = typeof record['subject'] === 'string' ? record['subject'].trim() : '';
  const predicate = typeof record['predicate'] === 'string' ? record['predicate'].trim() : '';
  if (!subject || !predicate) return null;
  const rawObject = record['object'];
  if (typeof rawObject !== 'object' || rawObject === null) return null;
  const objectRecord = rawObject as Record<string, unknown>;
  const entity = typeof objectRecord['entity'] === 'string' ? objectRecord['entity'].trim() : '';
  const literal = typeof objectRecord['literal'] === 'string' ? objectRecord['literal'].trim() : '';
  const object: ExtractionSuggestion['object'] = entity ? { entity } : literal ? { literal } : null as never;
  if (!object) return null;
  const trueFrom = parseSuggestionPosition(record['true_from']);
  const revealedAt = parseSuggestionPosition(record['revealed_at']);
  if (!trueFrom || !revealedAt) return null;
  return { subject, predicate, object, true_from: trueFrom, revealed_at: revealedAt };
}

/**
 * Leniently parses an extraction response. Unusable output yields a
 * `parseError` and never echoes the raw text — the panel shows the raw
 * response separately, in scratch.
 */
export function parseExtraction(text: string): ExtractionParse {
  const stripped = text
    .replace(/^\s*```(?:json)?\s*/i, '')
    .replace(/\s*```\s*$/i, '')
    .trim();
  let data: unknown;
  try {
    data = JSON.parse(stripped);
  } catch {
    return { suggestions: [], invalidCount: 0, parseError: 'The response could not be parsed as extraction suggestions.' };
  }
  const list = Array.isArray(data)
    ? data
    : typeof data === 'object' && data !== null && Array.isArray((data as Record<string, unknown>)['facts'])
      ? ((data as Record<string, unknown>)['facts'] as unknown[])
      : null;
  if (!list) {
    return { suggestions: [], invalidCount: 0, parseError: 'The response could not be parsed as extraction suggestions.' };
  }
  const suggestions: ExtractionSuggestion[] = [];
  let invalidCount = 0;
  for (const entry of list) {
    const suggestion = parseSuggestion(entry);
    if (suggestion) suggestions.push(suggestion);
    else invalidCount += 1;
  }
  return { suggestions, invalidCount, parseError: null };
}

/** Shapes an accepted suggestion into the project-bound acceptance
 * request. The backend — never this frontend, never the model — decides
 * the fact id, provenance and confidence. */
export function acceptanceRequest(
  suggestion: ExtractionSuggestion,
  identity: {
    requestId: string;
    suggestionIndex: number;
    origin: RequestOriginWire;
  },
): AcceptSuggestionWire {
  if (!identity.origin.scene_id || identity.origin.scene_text === undefined) {
    throw new Error('Extraction acceptance needs the originating scene identity');
  }
  return {
    request_id: identity.requestId,
    suggestion_index: identity.suggestionIndex,
    suggestion: {
      subject: suggestion.subject,
      predicate: suggestion.predicate,
      object: suggestion.object,
      true_from: suggestion.true_from,
      revealed_at: suggestion.revealed_at,
    },
    project_path: identity.origin.project_path,
    scene_id: identity.origin.scene_id,
    scene_text: identity.origin.scene_text,
  };
}

// ------------------------------------------------------------------- api

export type ProviderInvokeFn = (cmd: string, args?: Record<string, unknown>) => Promise<unknown>;

const unavailableInvoke: ProviderInvokeFn = (cmd) =>
  Promise.reject(new Error(`Tauri backend unavailable: cannot run "${cmd}" outside the desktop app.`));

function isRecord(value: unknown): value is Record<string, unknown> {
  return typeof value === 'object' && value !== null;
}

export class ProviderApi {
  constructor(private readonly invokeFn: ProviderInvokeFn) {}

  private async call<T>(cmd: string, args?: Record<string, unknown>): Promise<T> {
    try {
      return (await this.invokeFn(cmd, args)) as T;
    } catch (error) {
      if (error instanceof Error) throw error;
      if (typeof error === 'string') throw new Error(error);
      if (isRecord(error) && typeof error['message'] === 'string') throw new Error(error['message']);
      throw new Error(String(error));
    }
  }

  getSettings(): Promise<SettingsViewWire> {
    return this.call('provider_settings');
  }

  saveProvider(config: ProviderConfigWire): Promise<SettingsViewWire> {
    return this.call('provider_save_config', { config });
  }

  removeProvider(name: string): Promise<SettingsViewWire> {
    return this.call('provider_remove_config', { name });
  }

  saveBinding(binding: RoleBindingWire): Promise<SettingsViewWire> {
    return this.call('provider_save_binding', { binding });
  }

  removeBinding(role: ProviderRoleName): Promise<SettingsViewWire> {
    return this.call('provider_remove_binding', { role });
  }

  setKey(name: string, value: string): Promise<void> {
    return this.call('provider_set_key', { name, value });
  }

  async keyStatus(name: string): Promise<boolean> {
    return (await this.call('provider_key_status', { name })) === true;
  }

  deleteKey(name: string): Promise<void> {
    return this.call('provider_delete_key', { name });
  }

  async execute(request: ExecuteRequestWire): Promise<ProviderResultWire> {
    const raw = await this.call<unknown>('provider_execute', { request });
    if (!isRecord(raw) || typeof raw['text'] !== 'string' || typeof raw['model'] !== 'string') {
      throw new Error('Malformed provider response');
    }
    return {
      request_id: typeof raw['request_id'] === 'string' ? raw['request_id'] : request.request_id,
      operation: request.operation,
      origin:
        isRecord(raw['origin']) ? (raw['origin'] as unknown as RequestOriginWire) : request.origin,
      provider: typeof raw['provider'] === 'string' ? raw['provider'] : request.provider,
      text: raw['text'],
      model: raw['model'],
      input_tokens: typeof raw['input_tokens'] === 'number' ? raw['input_tokens'] : null,
      output_tokens: typeof raw['output_tokens'] === 'number' ? raw['output_tokens'] : null,
    };
  }

  cancel(requestId: string): Promise<boolean> {
    return this.call('provider_cancel', { id: requestId });
  }

  /** Captures a completed response into the notebook of the project it
   * belongs to; the backend verifies the project under its lock. */
  captureResult(capture: CaptureResultWire): Promise<ProjectSnapshot> {
    return this.call('provider_capture_result', { capture });
  }

  /** Accepts one extraction suggestion; the backend verifies the project,
   * scene and request identity and builds the fact itself. */
  acceptSuggestion(accept: AcceptSuggestionWire): Promise<ProjectSnapshot> {
    return this.call('provider_accept_suggestion', { accept });
  }
}

/** The real API inside Tauri; an honest failure outside one. */
export const providerApi: ProviderApi = new ProviderApi(isTauriAvailable() ? invoke : unavailableInvoke);

let current: ProviderApi = providerApi;

/** Test/panel seam: bind the app to a custom provider invoke. */
export function setProviderApi(api: ProviderApi): void {
  current = api;
}

export function getProviderApi(): ProviderApi {
  return current;
}

/** Restore the default (real or unavailable) provider api. */
export function resetProviderApi(): void {
  current = providerApi;
}

/** Test seam: build a provider API bound to a custom invoke. */
export function providerApiWith(invokeFn: ProviderInvokeFn): ProviderApi {
  return new ProviderApi(invokeFn);
}
