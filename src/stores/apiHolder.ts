/**
 * Module-level API holder. Stores and panels call `getApi()`; behavior tests
 * inject a fake with `setApi()` before rendering.
 */
import type { ByronApi } from '../lib/api';
import { api as defaultApi } from '../lib/ipc';

let current: ByronApi = defaultApi;

export function getApi(): ByronApi {
  return current;
}

export function setApi(api: ByronApi): void {
  current = api;
}

/** Restore the default (real or unavailable) IPC api. */
export function resetApi(): void {
  current = defaultApi;
}
