/**
 * Module-level recovery API holder. Stores and panels call
 * `getRecoveryApi()`; behavior tests inject a fake with `setRecoveryApi()`.
 */
import type { RecoveryApi } from '../lib/recoveryApi';
import { recoveryApi as defaultRecoveryApi } from '../lib/recoverySingleton';

let current: RecoveryApi = defaultRecoveryApi;

export function getRecoveryApi(): RecoveryApi {
  return current;
}

export function setRecoveryApi(api: RecoveryApi): void {
  current = api;
}

/** Restore the default (real or unavailable) IPC recovery api. */
export function resetRecoveryApi(): void {
  current = defaultRecoveryApi;
}
