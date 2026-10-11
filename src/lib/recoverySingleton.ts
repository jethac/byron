/**
 * The recovery API singleton. Mirrors ipc.ts: the real `invoke` inside a
 * Tauri window, a clear unavailability failure otherwise.
 */
import { invoke } from '@tauri-apps/api/core';
import { RecoveryApi } from './recoveryApi';
import type { InvokeFn } from './api';
import { isTauriAvailable } from './ipc';

const unavailableInvoke: InvokeFn = (cmd: string) =>
  Promise.reject(new Error(`Tauri backend unavailable: cannot run "${cmd}" outside the desktop app.`));

export const recoveryApi: RecoveryApi = new RecoveryApi(
  isTauriAvailable() ? invoke : unavailableInvoke,
);

/** Test seam: build a recovery API bound to a custom invoke. */
export function recoveryWith(invokeFn: InvokeFn): RecoveryApi {
  return new RecoveryApi(invokeFn);
}
