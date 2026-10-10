/**
 * Window-close protection: a Tauri close request must not silently discard
 * unsaved prose. The guard consults the app; when blocked, the app shows its
 * own confirm dialog and can later force the close explicitly.
 */
import { getCurrentWindow } from '@tauri-apps/api/window';
import { isTauriAvailable } from './ipc';

/** Registers the handler consulted on close; returning false blocks it. */
export type CloseRequestRegistrar = (handler: () => boolean) => void;

export interface CloseGuard {
  install(isBlocked: () => boolean, onBlocked: () => void): void;
  forceClose(): void;
}

/** Builds a guard from injectable parts; used directly by behavior tests. */
export function closeGuardWith(registrar: CloseRequestRegistrar, force: () => void): CloseGuard {
  return {
    install(isBlocked, onBlocked) {
      registrar(() => {
        if (isBlocked()) {
          onBlocked();
          return false;
        }
        return true;
      });
    },
    forceClose: force,
  };
}

/** The real Tauri guard; null outside a Tauri window (tests, plain browser). */
export function tauriCloseGuard(): CloseGuard | null {
  if (!isTauriAvailable()) return null;
  const win = getCurrentWindow();
  return closeGuardWith(
    (handler) => {
      void win.onCloseRequested((event) => {
        if (!handler()) event.preventDefault();
      });
    },
    () => void win.destroy(),
  );
}
