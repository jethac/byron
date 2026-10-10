/**
 * Thread lifecycle helpers behind the Ledger panel (issue #99). These mirror
 * the authoritative validation in `StudioProject::upsert_thread` so the UI
 * can refuse clearly-broken lifecycle input before it travels, while the
 * backend stays the final gate.
 */
import type { Finding, Position, Thread, ThreadStatus } from '@contract/snapshot';
import { comparePositions } from '@contract/snapshot';

/**
 * Client-side mirror of the backend lifecycle rules: bunnies carry no
 * position, every other status needs an opening, and a supplied payoff must
 * not precede the opening. `paid_at` itself stays optional (TDD 3.4).
 */
export function threadLifecycleErrors(thread: Thread): string[] {
  const errors: string[] = [];
  if (!thread.title.trim()) {
    errors.push('Thread title is required');
  }
  if (thread.status === 'bunny') {
    if (thread.opened_at || thread.paid_at) {
      errors.push('Plot bunnies have no story position');
    }
  } else if (!thread.opened_at) {
    errors.push('An active thread needs an opening position');
  }
  if (thread.paid_at && thread.opened_at && comparePositions(thread.paid_at, thread.opened_at) < 0) {
    errors.push('The payoff position must not precede the opening position');
  }
  return errors;
}

/**
 * Promotes a bunny to an open thread at an explicit book.chapter.scene
 * position. Identity, notes, entities and flags travel untouched; bunnies
 * have no payoff to preserve.
 */
export function promoteThread(bunny: Thread, at: Position): Thread {
  return { ...bunny, status: 'open', opened_at: at, paid_at: null };
}

/**
 * Settles a thread as paid or dropped. Everything except the lifecycle
 * fields is preserved; a payoff may be supplied when marking paid and stays
 * optional, and an already-recorded payoff is never discarded.
 */
export function settleThread(
  thread: Thread,
  status: Extract<ThreadStatus, 'paid' | 'dropped'>,
  paidAt?: Position | null,
): Thread {
  const paid_at = status === 'paid' && paidAt !== undefined ? paidAt : (thread.paid_at ?? null);
  return { ...thread, status, paid_at };
}

/**
 * The continuity findings that reference this thread through their evidence
 * (`EvidenceRef::Thread`), so the author sees why a thread needs attention.
 */
export function threadFindings(findings: Finding[], threadId: string): Finding[] {
  return findings.filter((f) => f.evidence.some((ref) => 'thread' in ref && ref.thread === threadId));
}
