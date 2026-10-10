/**
 * Providers: optional model assistance. Writing never needs a provider, a
 * key or a network. Configuration (providers, role bindings) is persisted
 * separately from projects by the backend; keys live only in the OS
 * keychain and are never displayed again after being stored.
 *
 * Every request is prepared first: the exact context, provider and model
 * are shown, and nothing is sent until the author presses Send. Each Send
 * executes under its own fresh request id, so repeated sends produce
 * distinct scratch cards. Responses land in a session-only scratch area —
 * never the editor, never asserted canon. Ask responses can be captured to
 * the notebook explicitly; extraction suggestions require individual
 * acceptance before a canon fact is written (as `proposed`, with extracted
 * provenance).
 */
import { useEffect, useMemo, useState } from 'react';
import { Button, Input, Select, Textarea } from '@jethac/tools-frontend-stack/ui';
import { useProjectStore } from '../stores/projectStore';
import { useEditorStore } from '../stores/editorStore';
import { useProviderStore, type ScratchEntry } from '../stores/providerStore';
import { parsePositionInput, sortScenesByPosition } from '../lib/canon';
import {
  buildAskPreview,
  buildCritiquePreview,
  buildExtractionPreview,
  providerApiWith,
  setProviderApi,
  type ProviderConfigWire,
  type ProviderOperation,
  type ProviderSettingsWire,
  type RequestPreview,
} from '../lib/providerApi';
import { isTauriAvailable } from '../lib/ipc';
import type { ProviderRoleName } from '../lib/providerApi';
import { ulid } from '../lib/ulid';

const OPERATION_OPTIONS: { value: ProviderOperation; label: string }[] = [
  { value: 'ask', label: 'Ask the canon' },
  { value: 'critique', label: 'Critique a scene' },
  { value: 'extract', label: 'Extract facts' },
];

const KIND_OPTIONS: { value: ProviderConfigWire['kind']; label: string }[] = [
  { value: 'open_ai_compatible', label: 'OpenAI-compatible endpoint' },
  { value: 'ollama', label: 'Ollama (/v1)' },
];

const OLLAMA_BASE_URL = 'http://localhost:11434/v1';

const BINDING_OPERATIONS: { operation: ProviderOperation; role: ProviderRoleName; label: string }[] = [
  { operation: 'ask', role: 'ask', label: 'Ask' },
  { operation: 'critique', role: 'critic', label: 'Critique' },
  { operation: 'extract', role: 'extractor', label: 'Extraction' },
];

function BindingRow({ role, label, settings }: {
  role: ProviderRoleName;
  label: string;
  settings: ProviderSettingsWire;
}) {
  const saveBinding = useProviderStore((s) => s.saveBinding);
  const existing = settings.bindings[role] ?? null;
  const providerNames = Object.keys(settings.providers);
  const [provider, setProvider] = useState(existing?.provider ?? providerNames[0] ?? '');
  const [model, setModel] = useState(existing?.model ?? '');
  const [budget, setBudget] = useState(existing ? String(existing.budget_tokens) : '512');

  return (
    <div className="stack" data-role={role}>
      <div className="row">
        <Select
          label={`${label} provider`}
          value={provider}
          onChange={(value) => setProvider(String(value))}
          options={providerNames.map((name) => ({ value: name, label: name }))}
        />
        <Input label={`${label} model`} value={model} onChange={(e) => setModel(e.target.value)} />
        <Input
          label={`${label} budget (tokens)`}
          type="number"
          value={budget}
          onChange={(e) => setBudget(e.target.value)}
        />
      </div>
      <div className="row">
        <Button
          type="button"
          onClick={() =>
            void saveBinding({
              role,
              provider: provider.trim(),
              model: model.trim(),
              budget_tokens: Number(budget) || 0,
              params: existing?.params ?? {},
            })
          }
          disabled={useProviderStore.getState().busy}
        >
          Save {label.toLowerCase()} binding
        </Button>
        {existing && (
          <span className="muted">
            Bound to {existing.provider}/{existing.model}, budget {existing.budget_tokens}
          </span>
        )}
      </div>
    </div>
  );
}

function ProviderForm() {
  const saveProvider = useProviderStore((s) => s.saveProvider);
  const setKey = useProviderStore((s) => s.setKey);
  const busy = useProviderStore((s) => s.busy);
  const [name, setName] = useState('');
  const [kind, setKind] = useState<ProviderConfigWire['kind']>('open_ai_compatible');
  const [baseUrl, setBaseUrl] = useState('');
  const [model, setModel] = useState('');
  const [keyName, setKeyName] = useState('');
  const [keyValue, setKeyValue] = useState('');
  const [formError, setFormError] = useState<string | null>(null);

  const addProvider = async () => {
    setFormError(null);
    const trimmed = name.trim();
    if (!trimmed || !baseUrl.trim() || !model.trim()) {
      setFormError('A provider needs a name, an endpoint URL and a model.');
      return;
    }
    const config: ProviderConfigWire = {
      name: trimmed,
      kind,
      base_url: baseUrl.trim(),
      model: model.trim(),
      key_ref: keyName.trim() ? keyName.trim() : null,
    };
    const ok = await saveProvider(config);
    if (!ok) return;
    if (keyName.trim() && keyValue) {
      await setKey(keyName.trim(), keyValue);
    }
    setName('');
    setBaseUrl('');
    setModel('');
    setKeyName('');
    setKeyValue('');
  };

  return (
    <div className="stack">
      <div className="row">
        <Input label="Provider name" value={name} onChange={(e) => setName(e.target.value)} placeholder="local-ollama" />
        <Select label="Kind" value={kind} onChange={(value) => setKind(value as ProviderConfigWire['kind'])} options={KIND_OPTIONS} />
      </div>
      <div className="row">
        <Input
          label="Endpoint URL"
          value={baseUrl}
          onChange={(e) => setBaseUrl(e.target.value)}
          placeholder={kind === 'ollama' ? OLLAMA_BASE_URL : 'https://api.example.com/v1'}
        />
        <Input label="Model" value={model} onChange={(e) => setModel(e.target.value)} placeholder="model-name" />
      </div>
      <div className="row">
        <Input
          label="Key name (optional)"
          value={keyName}
          onChange={(e) => setKeyName(e.target.value)}
          placeholder="openai"
        />
        <Input
          label="Key value (optional)"
          type="password"
          value={keyValue}
          onChange={(e) => setKeyValue(e.target.value)}
          placeholder="stored in the OS keychain, never shown again"
        />
      </div>
      {formError && <p role="alert" className="error-line">{formError}</p>}
      <div className="row">
        <Button type="button" onClick={() => void addProvider()} disabled={busy}>
          Add provider
        </Button>
        <Button
          type="button"
          variant="ghost"
          disabled={busy || !keyName.trim()}
          onClick={() => {
            void setKey(keyName.trim(), keyValue);
            setKeyValue('');
          }}
        >
          Store key
        </Button>
      </div>
    </div>
  );
}

function PreviewCard({ preview }: { preview: RequestPreview }) {
  // The in-flight UI identity is the prepared preview; the cancellation
  // identity is the fresh id the store minted for this execution.
  const inFlightPreviewId = useProviderStore((s) => s.inFlightPreviewId);
  const execute = useProviderStore((s) => s.execute);
  const cancelActive = useProviderStore((s) => s.cancelActive);
  const sending = inFlightPreviewId === preview.requestId;

  return (
    <div className="stack preview" data-request-id={preview.requestId}>
      <p className="muted" data-testid="context-summary">{preview.contextSummary}</p>
      <Textarea
        aria-label="Prepared context"
        value={preview.messages.map((message) => `[${message.role}]\n${message.content}`).join('\n\n')}
        readOnly
        rows={10}
        fullWidth
      />
      {preview.evidenceFactIds.length > 0 && (
        <p className="muted">Evidence facts: {preview.evidenceFactIds.join(', ')}</p>
      )}
      {!preview.canSend && preview.sendBlockedReason && (
        <p role="alert" className="error-line">{preview.sendBlockedReason}</p>
      )}
      {sending ? (
        <Button type="button" variant="danger" onClick={() => void cancelActive()}>
          Cancel request
        </Button>
      ) : (
        <Button
          type="button"
          variant="primary"
          disabled={!preview.canSend}
          title={preview.sendBlockedReason ?? undefined}
          onClick={() => void execute(preview)}
        >
          Send to {preview.provider}
        </Button>
      )}
      <p className="muted">
        Only this exact context is sent, to {preview.provider} ({preview.model}). Nothing runs on its own.
      </p>
    </div>
  );
}

function ExtractionCard({ entry }: { entry: ScratchEntry }) {
  const acceptSuggestion = useProviderStore((s) => s.acceptSuggestion);
  const rejectSuggestion = useProviderStore((s) => s.rejectSuggestion);
  const projectError = useProjectStore((s) => s.error);
  const parse = entry.parse;
  if (!parse) return null;

  return (
    <div className="stack suggestions">
      {parse.parseError && <p role="alert" className="error-line">{parse.parseError}</p>}
      {parse.invalidCount > 0 && (
        <p className="muted">{parse.invalidCount} unusable suggestion{parse.invalidCount === 1 ? '' : 's'} were discarded.</p>
      )}
      {parse.suggestions.map((suggestion, index) => {
        if (entry.accepted.includes(index)) {
          return <p key={index} className="muted">✓ Added to canon as a proposed fact (subject {suggestion.subject}).</p>;
        }
        if (entry.rejected.includes(index)) return null;
        const objectText = suggestion.object.entity
          ? `entity ${suggestion.object.entity}`
          : `“${suggestion.object.literal}”`;
        return (
          <div key={index} className="row suggestion" data-index={index}>
            <span>
              <code>{suggestion.subject}</code> {suggestion.predicate} {objectText}{' '}
              <span className="muted">from {suggestion.true_from.book}.{suggestion.true_from.chapter}.{suggestion.true_from.scene}</span>
            </span>
            <span className="row">
              <Button type="button" onClick={() => void acceptSuggestion(entry.id, index)}>
                Accept
              </Button>
              <Button type="button" variant="ghost" onClick={() => rejectSuggestion(entry.id, index)}>
                Reject
              </Button>
            </span>
          </div>
        );
      })}
      {projectError && <p role="alert" className="error-line">{projectError}</p>}
      <p className="muted">Accepted facts are stored as proposed with extracted provenance — review them in Canon before asserting.</p>
    </div>
  );
}

function ScratchCard({ entry }: { entry: ScratchEntry }) {
  const dismiss = useProviderStore((s) => s.dismissScratch);
  const captureResult = useProviderStore((s) => s.captureResult);
  const projectError = useProjectStore((s) => s.error);
  const [captureBody, setCaptureBody] = useState(entry.response?.text ?? '');

  const responseText = entry.response?.text ?? null;
  const originLabel = [
    entry.origin.project_path,
    entry.origin.scene_id ? `scene ${entry.origin.scene_id}` : null,
  ]
    .filter(Boolean)
    .join(' · ');

  return (
    <div className="stack scratch-card" data-request-id={entry.id}>
      <div className="row">
        <strong>{entry.operation}</strong>
        <span className="muted">{entry.provider} · {entry.model}</span>
        {entry.captured && <span className="muted">Saved to notebook.</span>}
      </div>
      <p className="muted" data-testid="scratch-origin">Belongs to project {originLabel}. It cannot be captured or accepted into a different project.</p>
      {entry.error && <p role="alert" className="error-line">{entry.error}</p>}
      {entry.operation !== 'extract' && projectError && <p role="alert" className="error-line">{projectError}</p>}
      {responseText !== null && (
        <>
          {entry.operation === 'extract' ? (
            <>
              <ExtractionCard entry={entry} />
              <details>
                <summary className="muted">Raw model response</summary>
                <pre className="scratch-raw" style={{ whiteSpace: 'pre-wrap', overflowWrap: 'anywhere' }}>{responseText}</pre>
              </details>
            </>
          ) : (
            <pre className="scratch-raw" style={{ whiteSpace: 'pre-wrap', overflowWrap: 'anywhere' }}>{responseText}</pre>
          )}
          {entry.operation !== 'extract' && !entry.captured && (
            <div className="stack">
              <Textarea
                aria-label="Capture to notebook"
                value={captureBody}
                onChange={(e) => setCaptureBody(e.target.value)}
                rows={3}
                fullWidth
              />
              <p className="muted">
                The text above is yours to edit — what you save is your own note,
                not automatically the model's verbatim response.
              </p>
              <Button
                type="button"
                disabled={!captureBody.trim()}
                onClick={() => void captureResult(entry.id, captureBody.trim())}
              >
                Save note to notebook
              </Button>
            </div>
          )}
        </>
      )}
      <Button type="button" variant="ghost" onClick={() => dismiss(entry.id)}>
        Dismiss
      </Button>
    </div>
  );
}

export function ProvidersPanel() {
  const settings = useProviderStore((s) => s.settings);
  const loadError = useProviderStore((s) => s.loadError);
  const error = useProviderStore((s) => s.error);
  const scratch = useProviderStore((s) => s.scratch);
  const load = useProviderStore((s) => s.load);
  const removeProvider = useProviderStore((s) => s.removeProvider);
  const snapshot = useProjectStore((s) => s.snapshot);
  const settingsRevision = useProviderStore((s) => s.settingsRevision);
  const editorSceneId = useEditorStore((s) => s.activeSceneId);

  const [operation, setOperation] = useState<ProviderOperation>('ask');
  const [question, setQuestion] = useState('');
  const [positionInput, setPositionInput] = useState('1.1.1');
  const [sceneId, setSceneId] = useState('');
  const [preview, setPreview] = useState<RequestPreview | null>(null);

  // Hydrate settings on mount (no-op in tests that inject them first).
  useEffect(() => {
    if (!settings) void load();
  }, [settings, load]);

  useEffect(() => {
    if (snapshot) {
      setSceneId((current) => current || editorSceneId || sortScenesByPosition(snapshot)[0]?.id || '');
    }
  }, [snapshot, editorSceneId]);

  const scenes = snapshot ? sortScenesByPosition(snapshot) : [];
  const activeScene = scenes.find((scene) => scene.id === sceneId) ?? scenes[0] ?? null;
  const providerNames = useMemo(() => Object.keys(settings?.providers ?? {}), [settings]);

  const prepare = () => {
    if (!settings || !snapshot || settingsRevision === null) return;
    const requestId = ulid();
    if (operation === 'ask') {
      const position = parsePositionInput(positionInput) ?? { book: 1, chapter: 1, scene: 1 };
      setPreview(
        buildAskPreview({
          question,
          position,
          snapshot,
          settings,
          requestId,
          projectPath: snapshot.project.path,
          revision: settingsRevision,
        }),
      );
      return;
    }
    if (!activeScene) return;
    if (operation === 'critique') {
      setPreview(
        buildCritiquePreview({
          scene: activeScene,
          snapshot,
          settings,
          requestId,
          projectPath: snapshot.project.path,
          revision: settingsRevision,
        }),
      );
    } else {
      setPreview(
        buildExtractionPreview({
          scene: activeScene,
          snapshot,
          settings,
          requestId,
          projectPath: snapshot.project.path,
          revision: settingsRevision,
        }),
      );
    }
  };

  return (
    <div className="providers">
      <h3>Providers</h3>
      <p className="muted">
        Model assistance is optional. Writing works fully without a provider, a key or a network, and
        nothing is ever sent until you prepare and approve it.
      </p>
      {!isTauriAvailable() && (
        <p className="muted">Tauri backend unavailable — provider settings cannot be changed here.</p>
      )}
      {loadError && <p role="alert" className="error-line">{loadError}</p>}
      {error && <p role="alert" className="error-line">{error}</p>}

      <section aria-label="Configured providers">
        <h4>Configured providers</h4>
        {providerNames.length === 0 && <p className="muted">No provider configured. Assistance stays off until you add one.</p>}
        <ul className="provider-list">
          {(settings?.providers ? Object.values(settings.providers) : []).map((provider) => (
            <li key={provider.name}>
              <strong>{provider.name}</strong> — {provider.base_url} · model {provider.model}
              {provider.key_ref ? ' · key: stored in the OS keychain' : ' · no key (local)'}
              <Button type="button" variant="ghost" onClick={() => void removeProvider(provider.name)}>
                Remove {provider.name}
              </Button>
            </li>
          ))}
        </ul>
        <ProviderForm />
      </section>

      <section aria-label="Role bindings">
        <h4>Bindings</h4>
        {settings && BINDING_OPERATIONS.map(({ role, label }) => (
          <BindingRow key={role} role={role} label={label} settings={settings} />
        ))}
      </section>

      <section aria-label="Assistance">
        <h4>Assistance</h4>
        {!snapshot && <p className="muted">Open a project to use assistance.</p>}
        {snapshot && (
          <div className="stack">
            <Select
              label="Operation"
              value={operation}
              onChange={(value) => {
                setOperation(value as ProviderOperation);
                setPreview(null);
              }}
              options={OPERATION_OPTIONS}
            />
            {operation === 'ask' && (
              <div className="stack">
                <Textarea label="Question" aria-label="Question" value={question} onChange={(e) => setQuestion(e.target.value)} rows={2} fullWidth />
                <Input
                  label="Position"
                  value={positionInput}
                  onChange={(e) => setPositionInput(e.target.value)}
                  placeholder="book.chapter.scene"
                />
              </div>
            )}
            {operation !== 'ask' && (
              <Select
                label="Scene"
                value={activeScene?.id ?? ''}
                onChange={(value) => setSceneId(String(value))}
                options={scenes.map((scene) => ({
                  value: scene.id,
                  label: `Chapter ${scene.position.chapter}, scene ${scene.position.scene} — ${scene.title}`,
                }))}
              />
            )}
            <Button type="button" onClick={prepare} disabled={!settings}>
              Prepare request
            </Button>
            {preview && <PreviewCard preview={preview} />}
          </div>
        )}
      </section>

      <section aria-label="Assistant scratch">
        <h4>Scratch</h4>
        {scratch.length === 0 && <p className="muted">No responses yet. Responses appear here and never enter your prose on their own.</p>}
        {scratch.map((entry) => (
          <ScratchCard key={entry.id} entry={entry} />
        ))}
      </section>
    </div>
  );
}

// Re-exports keep the panel's test surface honest about what it binds to.
export { providerApiWith, setProviderApi };
