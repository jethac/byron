/**
 * Provider assistance store: settings, key status, and the session-only
 * scratch pad where responses land. Nothing here ever writes to the editor
 * draft; canon writes happen only through an explicit per-suggestion
 * acceptance in the panel, via the project store's normal apply path.
 */
import { create } from 'zustand';
import { getApi } from './apiHolder';
import { useProjectStore } from './projectStore';
import {
  getProviderApi,
  parseExtraction,
  suggestionToFact,
  type ExtractionParse,
  type ProviderConfigWire,
  type ProviderOperation,
  type ProviderResultWire,
  type ProviderSettingsWire,
  type RequestPreview,
  type RoleBindingWire,
} from '../lib/providerApi';
import { ulid } from '../lib/ulid';

export interface ScratchEntry {
  /** Same id as the request that produced it. */
  id: string;
  operation: ProviderOperation;
  provider: string;
  model: string;
  preview: RequestPreview;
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
  /** Backend reported settings-file problem (corrupt/unreadable). */
  loadError: string | null;
  /** Last error from a settings or key operation. */
  error: string | null;
  busy: boolean;
  keyStatus: Record<string, boolean>;
  /** Session-only responses; dismissed entries are gone for good. */
  scratch: ScratchEntry[];
  inFlightRequestId: string | null;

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
  /** Writes one accepted suggestion as a proposed, extracted-provenance fact. */
  acceptSuggestion(id: string, index: number): Promise<boolean>;
  rejectSuggestion(id: string, index: number): void;
  clearError(): void;
}

function errorOf(error: unknown): string {
  return error instanceof Error ? error.message : String(error);
}

export const useProviderStore = create<ProviderState>((set, get) => ({
  settings: null,
  loadError: null,
  error: null,
  busy: false,
  keyStatus: {},
  scratch: [],
  inFlightRequestId: null,

  async load() {
    set({ busy: true, error: null });
    try {
      const settings = await getProviderApi().getSettings();
      set({ settings, busy: false, loadError: null });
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
      const settings = await getProviderApi().saveProvider(config);
      set({ settings, busy: false });
      return true;
    } catch (error) {
      set({ error: errorOf(error), busy: false });
      return false;
    }
  },

  async removeProvider(name) {
    set({ busy: true, error: null });
    try {
      const settings = await getProviderApi().removeProvider(name);
      set({ settings, busy: false });
      return true;
    } catch (error) {
      set({ error: errorOf(error), busy: false });
      return false;
    }
  },

  async saveBinding(binding) {
    set({ busy: true, error: null });
    try {
      const settings = await getProviderApi().saveBinding(binding);
      set({ settings, busy: false });
      return true;
    } catch (error) {
      set({ error: errorOf(error), busy: false });
      return false;
    }
  },

  async removeBinding(role) {
    set({ busy: true, error: null });
    try {
      const settings = await getProviderApi().removeBinding(role);
      set({ settings, busy: false });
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
    set({ inFlightRequestId: preview.requestId, error: null });
    let response: ProviderResultWire | null = null;
    let failure: string | null = null;
    let parse: ExtractionParse | null = null;
    try {
      response = await getProviderApi().execute({
        request_id: preview.requestId,
        operation: preview.operation,
        provider: preview.provider,
        model: preview.model,
        max_output_tokens: preview.budgetTokens,
        messages: preview.messages,
      });
      if (preview.operation === 'extract') parse = parseExtraction(response.text);
    } catch (error) {
      failure = errorOf(error);
    } finally {
      set((state) => ({
        inFlightRequestId: null,
        scratch: [
          {
            id: preview.requestId,
            operation: preview.operation,
            provider: preview.provider,
            model: preview.model,
            preview,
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

  async acceptSuggestion(id, index) {
    const entry = get().scratch.find((candidate) => candidate.id === id);
    const suggestion = entry?.parse?.suggestions[index];
    const model = entry?.response?.model ?? entry?.preview.model ?? '';
    if (!entry || !suggestion) return false;
    const fact = suggestionToFact(suggestion, { factId: ulid(), model });
    const ok = await useProjectStore.getState().apply(() => getApi().upsertFact(fact));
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
    loadError: null,
    error: null,
    busy: false,
    keyStatus: {},
    scratch: [],
    inFlightRequestId: null,
  });
}
