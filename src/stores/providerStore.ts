/**
 * Provider assistance store: settings, key status, and the session-only
 * scratch pad where responses land. Nothing here ever writes to the editor
 * draft; canon writes happen only through an explicit per-suggestion
 * acceptance in the panel, with delayed mutation results bound to their
 * originating project.
 *
 * Request identity: the prepared preview is the approved artifact and its
 * id is a display identity only. Every explicit Send mints a fresh request
 * id, so repeated sends of the same preview produce distinct scratch
 * entries with independently cached responses and acceptance state, and a
 * duplicate id can never alias a previous execution (the backend refuses
 * active/completed duplicates outright). Only one send runs at a time.
 */
import { create } from 'zustand';
import type { ProjectSnapshot } from '@contract/snapshot';
import { useProjectStore } from './projectStore';
import { ulid } from '../lib/ulid';
import {
  acceptanceRequest,
  getProviderApi,
  parseExtraction,
  type ExtractionParse,
  type ProviderConfigWire,
  type ProviderOperation,
  type ProviderResultWire,
  type ProviderSettingsWire,
  type RequestOriginWire,
  type RequestPreview,
  type RoleBindingWire,
} from '../lib/providerApi';

export interface ScratchEntry {
  /** Same id as the request that produced it. */
  id: string;
  operation: ProviderOperation;
  provider: string;
  model: string;
  preview: RequestPreview;
  /** The project (and scene) this result belongs to. */
  origin: RequestOriginWire;
  response: ProviderResultWire | null;
  /** Redacted backend error; the response was discarded. */
  error: string | null;
  captured: boolean;
  /** Extraction only. */
  parse: ExtractionParse | null;
  accepted: number[];
  rejected: number[];
}

export interface ProviderState {
  settings: ProviderSettingsWire | null;
  /** Opaque revision of the settings the current previews prepare against. */
  settingsRevision: number | null;
  /** Backend reported settings-file problem (corrupt/unreadable). */
  loadError: string | null;
  /** Last error from a settings or key operation. */
  error: string | null;
  busy: boolean;
  keyStatus: Record<string, boolean>;
  /** Session-only responses; dismissed entries are gone for good. */
  scratch: ScratchEntry[];
  /** The request id of the one in-flight execution (its cancel identity). */
  inFlightRequestId: string | null;
  /** The prepared preview whose send is in flight (Cancel-button identity). */
  inFlightPreviewId: string | null;

  load(): Promise<void>;
  refreshKeyStatus(name: string): Promise<void>;
  saveProvider(config: ProviderConfigWire): Promise<boolean>;
  removeProvider(name: string): Promise<boolean>;
  saveBinding(binding: RoleBindingWire): Promise<boolean>;
  removeBinding(role: keyof ProviderSettingsWire['bindings']): Promise<boolean>;
  setKey(name: string, value: string): Promise<boolean>;
  deleteKey(name: string): Promise<boolean>;
  /** Sends the exact approved preview; the response lands in scratch. */
  execute(preview: RequestPreview): Promise<void>;
  cancelActive(): Promise<void>;
  dismissScratch(id: string): void;
  markCaptured(id: string): void;
  /** Captures a completed response into its own project's notebook via
   * the project-bound backend command (wrong-project writes are refused
   * by the backend under the studio lock). */
  captureResult(id: string, body: string): Promise<boolean>;
  /** Accepts one extraction suggestion through the project-bound backend
   * command; the backend builds the fact with trusted provenance. */
  acceptSuggestion(id: string, index: number): Promise<boolean>;
  rejectSuggestion(id: string, index: number): void;
  clearError(): void;
}

function errorOf(error: unknown): string {
  return error instanceof Error ? error.message : String(error);
}

/** Backend guards writes; this guard prevents a delayed response from
 * replacing the frontend's newly opened project (including switch-back). */
async function applyToOrigin(
  path: string,
  operation: () => Promise<ProjectSnapshot>,
): Promise<boolean> {
  if (useProjectStore.getState().project?.path !== path) return false;
  let current = true;
  const unsubscribe = useProjectStore.subscribe((state, previous) => {
    if (state.project?.path !== previous.project?.path) current = false;
  });
  useProjectStore.setState({ mutating: true, error: null });
  try {
    const snapshot = await operation();
    if (!current || useProjectStore.getState().project?.path !== path) return false;
    if (snapshot.project.path !== path) {
      throw new Error('Assistance result belongs to a different project; reopen its source project first.');
    }
    useProjectStore.getState().hydrate(snapshot);
    return true;
  } catch (error) {
    if (current) useProjectStore.setState({ error: errorOf(error) });
    return false;
  } finally {
    unsubscribe();
    if (current) useProjectStore.setState({ mutating: false });
  }
}

export const useProviderStore = create<ProviderState>((set, get) => ({
  settings: null,
  settingsRevision: null,
  loadError: null,
  error: null,
  busy: false,
  keyStatus: {},
  scratch: [],
  inFlightRequestId: null,
  inFlightPreviewId: null,

  async load() {
    set({ busy: true, error: null });
    try {
      const view = await getProviderApi().getSettings();
      set({ settings: view.settings, settingsRevision: view.revision, busy: false, loadError: null });
    } catch (error) {
      set({ error: errorOf(error), busy: false });
    }
  },

  async refreshKeyStatus(name) {
    if (!name.trim()) return;
    try {
      const stored = await getProviderApi().keyStatus(name);
      set((state) => ({ keyStatus: { ...state.keyStatus, [name]: stored } }));
    } catch (error) {
      set({ error: errorOf(error) });
    }
  },

  async saveProvider(config) {
    set({ busy: true, error: null });
    try {
      const view = await getProviderApi().saveProvider(config);
      set({ settings: view.settings, settingsRevision: view.revision, busy: false });
      return true;
    } catch (error) {
      set({ error: errorOf(error), busy: false });
      return false;
    }
  },

  async removeProvider(name) {
    set({ busy: true, error: null });
    try {
      const view = await getProviderApi().removeProvider(name);
      set({ settings: view.settings, settingsRevision: view.revision, busy: false });
      return true;
    } catch (error) {
      set({ error: errorOf(error), busy: false });
      return false;
    }
  },

  async saveBinding(binding) {
    set({ busy: true, error: null });
    try {
      const view = await getProviderApi().saveBinding(binding);
      set({ settings: view.settings, settingsRevision: view.revision, busy: false });
      return true;
    } catch (error) {
      set({ error: errorOf(error), busy: false });
      return false;
    }
  },

  async removeBinding(role) {
    set({ busy: true, error: null });
    try {
      const view = await getProviderApi().removeBinding(role);
      set({ settings: view.settings, settingsRevision: view.revision, busy: false });
      return true;
    } catch (error) {
      set({ error: errorOf(error), busy: false });
      return false;
    }
  },

  async setKey(name, value) {
    set({ busy: true, error: null });
    try {
      await getProviderApi().setKey(name, value);
      const stored = await getProviderApi().keyStatus(name);
      set((state) => ({ busy: false, keyStatus: { ...state.keyStatus, [name]: stored } }));
      return true;
    } catch (error) {
      set({ error: errorOf(error), busy: false });
      return false;
    }
  },

  async deleteKey(name) {
    set({ busy: true, error: null });
    try {
      await getProviderApi().deleteKey(name);
      set((state) => ({ busy: false, keyStatus: { ...state.keyStatus, [name]: false } }));
      return true;
    } catch (error) {
      set({ error: errorOf(error), busy: false });
      return false;
    }
  },

  async execute(preview) {
    // One send at a time: a second send while one is in flight is refused
    // visibly, before any IPC call, and leaves no scratch entry.
    if (get().inFlightRequestId !== null) {
      set({
        error:
          'A provider request is already in flight — wait for it to finish or cancel it before sending again.',
      });
      return;
    }
    // Fresh identity per execution: the approved preview stays untouched,
    // each Send travels under its own request id.
    const requestId = ulid();
    set({ inFlightRequestId: requestId, inFlightPreviewId: preview.requestId, error: null });
    let response: ProviderResultWire | null = null;
    let failure: string | null = null;
    let parse: ExtractionParse | null = null;
    try {
      response = await getProviderApi().execute({
        request_id: requestId,
        operation: preview.operation,
        provider: preview.provider,
        model: preview.model,
        max_output_tokens: preview.budgetTokens,
        revision: preview.revision,
        origin: preview.origin,
        messages: preview.messages,
      });
      if (preview.operation === 'extract') parse = parseExtraction(response.text);
    } catch (error) {
      failure = errorOf(error);
    } finally {
      set((state) => ({
        inFlightRequestId: null,
        inFlightPreviewId: null,
        scratch: [
          {
            id: requestId,
            operation: preview.operation,
            provider: preview.provider,
            model: preview.model,
            preview,
            origin: preview.origin,
            response,
            error: failure,
            captured: false,
            parse,
            accepted: [],
            rejected: [],
          },
          ...state.scratch,
        ],
      }));
    }
  },

  async cancelActive() {
    const id = get().inFlightRequestId;
    if (!id) return;
    try {
      await getProviderApi().cancel(id);
    } catch (error) {
      set({ error: errorOf(error) });
    }
  },

  dismissScratch(id) {
    set((state) => ({ scratch: state.scratch.filter((entry) => entry.id !== id) }));
  },

  markCaptured(id) {
    set((state) => ({
      scratch: state.scratch.map((entry) => (entry.id === id ? { ...entry, captured: true } : entry)),
    }));
  },

  async captureResult(id, body) {
    const entry = get().scratch.find((candidate) => candidate.id === id);
    if (!entry) return false;
    const ok = await applyToOrigin(entry.origin.project_path, () =>
        getProviderApi().captureResult({
          request_id: entry.id,
          body,
          project_path: entry.origin.project_path,
        }),
      );
    if (ok) get().markCaptured(id);
    return ok;
  },

  async acceptSuggestion(id, index) {
    const entry = get().scratch.find((candidate) => candidate.id === id);
    const suggestion = entry?.parse?.suggestions[index];
    if (!entry || !suggestion) return false;
    const request = acceptanceRequest(suggestion, {
      requestId: entry.id,
      suggestionIndex: index,
      origin: entry.origin,
    });
    const ok = await applyToOrigin(entry.origin.project_path, () => getProviderApi().acceptSuggestion(request));
    if (ok) {
      set((state) => ({
        scratch: state.scratch.map((candidate) =>
          candidate.id === id ? { ...candidate, accepted: [...candidate.accepted, index] } : candidate,
        ),
      }));
    }
    return ok;
  },

  rejectSuggestion(id, index) {
    set((state) => ({
      scratch: state.scratch.map((candidate) =>
        candidate.id === id ? { ...candidate, rejected: [...candidate.rejected, index] } : candidate,
      ),
    }));
  },

  clearError() {
    set({ error: null });
  },
}));

/** Test seam: reset to the pristine store state. */
export function resetProviderStore(): void {
  useProviderStore.setState({
    settings: null,
    settingsRevision: null,
    loadError: null,
    error: null,
    busy: false,
    keyStatus: {},
    scratch: [],
    inFlightRequestId: null,
    inFlightPreviewId: null,
  });
}
