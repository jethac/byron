import { describe, expect, it } from 'vitest';
import { closeGuardWith } from './closeGuard';

describe('closeGuard', () => {
  it('lets the window close when the editor is clean', () => {
    let handler: (() => boolean) | null = null;
    let blocked = false;
    const guard = closeGuardWith(
      (h) => {
        handler = h;
      },
      () => {
        throw new Error('forceClose must not run for a clean editor');
      },
    );
    guard.install(
      () => false,
      () => {
        blocked = true;
      },
    );
    expect(handler).not.toBeNull();
    expect(handler!()).toBe(true);
    expect(blocked).toBe(false);
  });

  it('blocks the close and reports it when the editor is dirty', () => {
    let handler: (() => boolean) | null = null;
    let blocked = false;
    let forced = 0;
    const guard = closeGuardWith(
      (h) => {
        handler = h;
      },
      () => {
        forced += 1;
      },
    );
    guard.install(
      () => true,
      () => {
        blocked = true;
      },
    );
    expect(handler).not.toBeNull();
    expect(handler!()).toBe(false);
    expect(blocked).toBe(true);
    // Blocking alone never closes; only an explicit author confirmation does.
    expect(forced).toBe(0);
    guard.forceClose();
    expect(forced).toBe(1);
  });
});
