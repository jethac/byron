/**
 * Ledger: threads with their windows and gaps, and the bunny hutch. Bunnies
 * have no position — promotion to a thread is the only way they gain one.
 */
import { useState } from 'react';
import { Button, Input, Textarea } from '@jethac/tools-frontend-stack/ui';
import { useProjectStore } from '../stores/projectStore';
import { getApi } from '../stores/apiHolder';
import { ulid } from '../lib/ulid';
import type { Thread } from '@contract/snapshot';

export function LedgerPanel() {
  const snapshot = useProjectStore((s) => s.snapshot);
  const mutating = useProjectStore((s) => s.mutating);
  const apply = useProjectStore((s) => s.apply);

  const [selectedThreadId, setSelectedThreadId] = useState<string | null>(null);
  const [bunnyTitle, setBunnyTitle] = useState('');
  const [bunnyNotes, setBunnyNotes] = useState('');
  const [promoteAt, setPromoteAt] = useState('');

  if (!snapshot) {
    return <p className="muted">Open a project to work with threads.</p>;
  }

  const open = snapshot.threads.filter((t) => t.status === 'open');
  const bunnies = snapshot.threads.filter((t) => t.status === 'bunny');
  const settled = snapshot.threads.filter((t) => t.status === 'paid' || t.status === 'dropped');
  const selected = snapshot.threads.find((t) => t.id === selectedThreadId) ?? null;

  const captureBunny = async () => {
    if (!bunnyTitle.trim()) return;
    const thread: Thread = {
      id: ulid(),
      title: bunnyTitle.trim(),
      status: 'bunny',
      opened_at: null,
      paid_at: null,
      max_gap: null,
      load_bearing: false,
      entities: [],
      notes: bunnyNotes,
    };
    const ok = await apply(() => getApi().upsertThread(thread));
    if (ok) {
      setBunnyTitle('');
      setBunnyNotes('');
      setSelectedThreadId(thread.id);
    }
  };

  const promote = async () => {
    if (!selected || selected.status !== 'bunny') return;
    const at = Number(promoteAt);
    if (!Number.isInteger(at) || at < 0) return;
    const promoted: Thread = { ...selected, status: 'open', opened_at: { book: 1, chapter: at, scene: 0 } };
    const ok = await apply(() => getApi().upsertThread(promoted));
    if (ok) setPromoteAt('');
  };

  return (
    <div className="ledger">
      <section aria-label="Open threads">
        <h3>Open threads</h3>
        <ul>
          {open.map((thread) => (
            <li key={thread.id}>
              <button
                type="button"
                className={thread.id === selectedThreadId ? 'scene-link active' : 'scene-link'}
                onClick={() => setSelectedThreadId(thread.id)}
              >
                {thread.title}
              </button>
            </li>
          ))}
          {open.length === 0 && <li className="muted">No open threads.</li>}
        </ul>
      </section>

      <section aria-label="Bunnies">
        <h3>Bunnies</h3>
        <p className="muted">Ideas without a position. Promote one when you know where it lands.</p>
        <ul>
          {bunnies.map((bunny) => (
            <li key={bunny.id}>
              <button
                type="button"
                className={bunny.id === selectedThreadId ? 'scene-link active' : 'scene-link'}
                onClick={() => setSelectedThreadId(bunny.id)}
              >
                {bunny.title}
              </button>
            </li>
          ))}
          {bunnies.length === 0 && <li className="muted">The hutch is empty.</li>}
        </ul>
        <div className="stack">
          <Input label="New bunny" value={bunnyTitle} onChange={(e) => setBunnyTitle(e.target.value)} />
          <Textarea
            label="Bunny notes"
            value={bunnyNotes}
            onChange={(e) => setBunnyNotes(e.target.value)}
            rows={2}
          />
          <Button type="button" onClick={() => void captureBunny()} disabled={mutating}>
            Capture bunny
          </Button>
        </div>
      </section>

      <section aria-label="Settled threads">
        <h3>Paid and dropped</h3>
        <ul>
          {settled.map((thread) => (
            <li key={thread.id}>
              <button
                type="button"
                className={thread.id === selectedThreadId ? 'scene-link active' : 'scene-link'}
                onClick={() => setSelectedThreadId(thread.id)}
              >
                {thread.title}
              </button>
            </li>
          ))}
          {settled.length === 0 && <li className="muted">Nothing settled yet.</li>}
        </ul>
      </section>

      <section aria-label="Thread detail">
        {selected && (
          <>
            <h3>{selected.title}</h3>
            {selected.opened_at && (
              <p>
                Opened at {selected.opened_at.book}.{selected.opened_at.chapter}.
                {selected.opened_at.scene}
              </p>
            )}
            {selected.paid_at && (
              <p>
                Paid at {selected.paid_at.book}.{selected.paid_at.chapter}.{selected.paid_at.scene}
              </p>
            )}
            {selected.max_gap !== null && selected.max_gap !== undefined && (
              <p>Max gap: {selected.max_gap} chapters</p>
            )}
            {selected.load_bearing && <p>Load-bearing</p>}
            {selected.notes && <p className="muted">{selected.notes}</p>}
            {selected.status === 'bunny' && (
              <div className="stack">
                <Input
                  label="Promote at chapter"
                  type="number"
                  value={promoteAt}
                  onChange={(e) => setPromoteAt(e.target.value)}
                />
                <Button type="button" onClick={() => void promote()} disabled={mutating}>
                  Promote to thread
                </Button>
              </div>
            )}
          </>
        )}
      </section>
    </div>
  );
}
