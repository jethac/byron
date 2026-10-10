/**
 * The single IPC entry point used by stores. In a Tauri window this is the
 * real `invoke`; outside one (plain browser dev, tests) every command fails
 * with a clear unavailability error rather than fabricating data.
 */
import { invoke } from '@tauri-apps/api/core';
import { ByronApi, type InvokeFn } from './api';

export function isTauriAvailable(): boolean {
  return typeof window !== 'undefined' && '__TAURI_INTERNALS__' in window;
}

const unavailableInvoke: InvokeFn = (cmd) =>
  Promise.reject(new Error(`Tauri backend unavailable: cannot run "${cmd}" outside the desktop app.`));

/** The real API when running inside Tauri; a failing stub otherwise. */
export const api: ByronApi = new ByronApi(isTauriAvailable() ? invoke : unavailableInvoke);

/** Test seam: build an API bound to a custom invoke. */
export function apiWith(invokeFn: InvokeFn): ByronApi {
  return new ByronApi(invokeFn);
}

export type { ByronApi, InvokeFn } from './api';
