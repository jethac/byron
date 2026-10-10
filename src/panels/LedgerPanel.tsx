/**
 * Ledger: threads with their windows and gaps, and the bunny hutch. Bunnies
 * have no position — promotion to a thread is the only way they gain one.
 * Lifecycle rules are mirrored client-side from the authoritative backend
 * validation; failed forms keep their input and show the refusal.
 */
import { useEffect, useState } from 'react';
import { Button, Checkbox, Input, Textarea } from '@jethac/tools-frontend-stack/ui';
import { useProjectStore } from '../stores/projectStore';
import { getApi } from '../stores/apiHolder';
import { ulid } from '../lib/ulid';
import { parsePositionInput } from '../lib/canon';
import { promoteThread, settleThread, threadFindings, threadLifecycleErrors } from '../lib/threadLifecycle';
import type { Thread } from '@contract/snapshot';

interface ThreadDraft {
  title: string;
  openedAt: string;
  maxGap: string;
  loadBearing: boolean;
  notes: string;
  entities: string[];
}

const EMPTY_DRAFT: ThreadDraft = {
  title: '',
  openedAt: '',
  maxGap: '',
  loadBearing: false,
  notes: '',
  entities: [],
};

function positionInput(position: NonNullable<Thread['opened_at']>): string {
  return `${position.book}.${position.chapter}.${position.scene}`;
}

/** `''` means unset; anything else must be a nonnegative whole number. */
function maxGapFromInput(input: string): number | null | 'invalid' {
  const text = input.trim();
  if (text === '') return null;
  const value = Number(text);
  if (!Number.isInteger(value) || value < 0) return 'invalid';
  return value;
}

function toggle(list: string[], id: string, on: boolean): string[] {
  return on ? [...list, id] : list.filter((existing) => existing !== id);
}

export function LedgerPanel() {
  const snapshot = useProjectStore((s) => s.snapshot);
  const projectPath = snapshot?.project.path ?? null;
  const mutating = useProjectStore((s) => s.mutating);
  const apply = useProjectStore((s) => s.apply);
  const storeError = useProjectStore((s) => s.error);

  const [selectedThreadId, setSelectedThreadId] = useState<string | null>(null);
  const [bunnyTitle, setBunnyTitle] = useState('');
  const [bunnyNotes, setBunnyNotes] = useState('');
  const [promoteAt, setPromoteAt] = useState('');
  const [promoteError, setPromoteError] = useState<string | null>(null);
  const [newThread, setNewThread] = useState<ThreadDraft>(EMPTY_DRAFT);
  const [newThreadError, setNewThreadError] = useState<string | null>(null);
  const [editForm, setEditForm] = useState<ThreadDraft | null>(null);
  const [editError, setEditError] = useState<string | null>(null);
  const [settlePaidAt, setSettlePaidAt] = useState('');
  const [settleError, setSettleError] = useState<string | null>(null);

  const selected = snapshot?.threads.find((t) => t.id === selectedThreadId) ?? null;
  const selectedIsBunny = selected?.status === 'bunny';

  // Seed the detail form from the selected thread whenever the selection
  // changes or a selected bunny becomes a positioned thread. Failed saves
  // and unrelated snapshot updates retain the author's current form input.
  useEffect(() => {
    const thread = useProjectStore
      .getState()
      .snapshot?.threads.find((t) => t.id === selectedThreadId);
    setEditForm(
      thread && thread.status !== 'bunny'
        ? {
            title: thread.title,
            openedAt: thread.opened_at ? positionInput(thread.opened_at) : '',
            maxGap: thread.max_gap === null || thread.max_gap === undefined ? '' : String(thread.max_gap),
            loadBearing: thread.load_bearing,
            notes: thread.notes,
            entities: [...thread.entities],
          }
        : null,
    );
    setEditError(null);
    setSettleError(null);
    setSettlePaidAt(thread?.paid_at ? positionInput(thread.paid_at) : '');
  }, [selectedThreadId, projectPath, selectedIsBunny]);

  if (!snapshot) {
    return <p className="muted">Open a project to work with threads.</p>;
  }

  const open = snapshot.threads.filter((t) => t.status === 'open');
  const bunnies = snapshot.threads.filter((t) => t.status === 'bunny');
  const settled = snapshot.threads.filter((t) => t.status === 'paid' || t.status === 'dropped');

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

  const createOpenThread = async () => {
    const opened = parsePositionInput(newThread.openedAt);
    const maxGap = maxGapFromInput(newThread.maxGap);
    if (!newThread.title.trim() || !opened) {
      setNewThreadError('Enter a title and an opening position like 1.2.0');
      return;
    }
    if (maxGap === 'invalid') {
      setNewThreadError('Max gap must be a whole number of chapters');
      return;
    }
    const thread: Thread = {
      id: ulid(),
      title: newThread.title.trim(),
      status: 'open',
      opened_at: opened,
      paid_at: null,
      max_gap: maxGap,
      load_bearing: newThread.loadBearing,
      entities: newThread.entities,
      notes: newThread.notes,
    };
    const problems = threadLifecycleErrors(thread);
    if (problems.length > 0) {
      setNewThreadError(problems.join(' '));
      return;
    }
    const ok = await apply(() => getApi().upsertThread(thread));
    if (ok) {
      setNewThread(EMPTY_DRAFT);
      setNewThreadError(null);
      setSelectedThreadId(thread.id);
    }
  };

  const promote = async () => {
    if (!selected || selected.status !== 'bunny') return;
    const at = parsePositionInput(promoteAt);
    if (!at) {
      setPromoteError('Enter the landing position as book.chapter.scene');
      return;
    }
    const promoted = promoteThread(selected, at);
    const problems = threadLifecycleErrors(promoted);
    if (problems.length > 0) {
      setPromoteError(problems.join(' '));
      return;
    }
    const ok = await apply(() => getApi().upsertThread(promoted));
    if (ok) {
      setPromoteAt('');
      setPromoteError(null);
    }
  };

  const saveEdit = async () => {
    if (!selected || !editForm) return;
    const opened = parsePositionInput(editForm.openedAt);
    const maxGap = maxGapFromInput(editForm.maxGap);
    if (!opened) {
      setEditError('Enter the opening position as book.chapter.scene');
      return;
    }
    if (maxGap === 'invalid') {
      setEditError('Max gap must be a whole number of chapters');
      return;
    }
    const thread: Thread = {
      ...selected,
      title: editForm.title.trim(),
      opened_at: opened,
      max_gap: maxGap,
      load_bearing: editForm.loadBearing,
      entities: editForm.entities,
      notes: editForm.notes,
    };
    const problems = threadLifecycleErrors(thread);
    if (problems.length > 0) {
      setEditError(problems.join(' '));
      return;
    }
    // Untouched fields (id, status, paid_at) travel from the selected
    // thread; a failed save keeps every input exactly as typed.
    await apply(() => getApi().upsertThread(thread));
  };

  const settleAs = async (status: 'paid' | 'dropped') => {
    if (!selected || selected.status !== 'open') return;
    const paidAt = status === 'paid' && settlePaidAt.trim() ? parsePositionInput(settlePaidAt) : null;
    if (status === 'paid' && settlePaidAt.trim() && !paidAt) {
      setSettleError('Enter the payoff as book.chapter.scene, or leave it empty');
      return;
    }
    const settled = settleThread(selected, status, paidAt);
    const problems = threadLifecycleErrors(settled);
    if (problems.length > 0) {
      setSettleError(problems.join(' '));
      return;
    }
    const ok = await apply(() => getApi().upsertThread(settled));
    if (ok) {
      setSettlePaidAt('');
      setSettleError(null);
    }
  };

  const entityCheckboxes = (prefix: string, draft: ThreadDraft, setDraft: (next: ThreadDraft) => void) =>
    snapshot.entities.map((entity) => (
      <Checkbox
        key={entity.id}
        label={`${prefix} ${entity.canonical}`}
        checked={draft.entities.includes(entity.id)}
        onChange={(e) => setDraft({ ...draft, entities: toggle(draft.entities, entity.id, e.target.checked) })}
      />
    ));

  const editing = selected && editForm ? { thread: selected, form: editForm } : null;

  return (
    <div className="ledger">
      {storeError && (
        <p role="alert" className="error-line">
          {storeError}
        </p>
      )}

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

      <section aria-label="New open thread">
        <h3>New open thread</h3>
        <div className="stack">
          <Input
            label="Thread title"
            value={newThread.title}
            onChange={(e) => setNewThread({ ...newThread, title: e.target.value })}
          />
          <Input
            label="Opens at (book.chapter.scene)"
            value={newThread.openedAt}
            onChange={(e) => setNewThread({ ...newThread, openedAt: e.target.value })}
            placeholder="1.2.0"
          />
          <Input
            label="Max gap (chapters, optional)"
            type="number"
            value={newThread.maxGap}
            onChange={(e) => setNewThread({ ...newThread, maxGap: e.target.value })}
          />
          <Checkbox
            label="Load-bearing"
            checked={newThread.loadBearing}
            onChange={(e) => setNewThread({ ...newThread, loadBearing: e.target.checked })}
          />
          <Textarea
            label="Thread notes"
            value={newThread.notes}
            onChange={(e) => setNewThread({ ...newThread, notes: e.target.value })}
            rows={2}
          />
          {entityCheckboxes('New thread mentions', newThread, setNewThread)}
          {newThreadError && (
            <p role="alert" className="error-line">
              {newThreadError}
            </p>
          )}
          <Button type="button" onClick={() => void createOpenThread()} disabled={mutating}>
            Open thread
          </Button>
        </div>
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
        {selected && (selected.status === 'bunny' || editing) && (
          <>
            <h3>{selected.title}</h3>
            {selected.opened_at && <p>Opened at {positionInput(selected.opened_at)}</p>}
            {selected.paid_at && <p>Paid at {positionInput(selected.paid_at)}</p>}
            {selected.max_gap !== null && selected.max_gap !== undefined && (
              <p>Max gap: {selected.max_gap} chapters</p>
            )}
            {selected.load_bearing && <p>Load-bearing</p>}
            {selected.notes && <p className="muted">{selected.notes}</p>}
            {threadFindings(snapshot.findings, selected.id).map((finding) => (
              <p key={finding.id} className="error-line">
                {finding.message}
              </p>
            ))}
            {selected.status === 'bunny' ? (
              <div className="stack">
                <Input
                  label="Promote at (book.chapter.scene)"
                  value={promoteAt}
                  onChange={(e) => setPromoteAt(e.target.value)}
                  placeholder="2.5.1"
                />
                {promoteError && (
                  <p role="alert" className="error-line">
                    {promoteError}
                  </p>
                )}
                <Button type="button" onClick={() => void promote()} disabled={mutating}>
                  Promote to thread
                </Button>
              </div>
            ) : editing ? (
              <>
                <div className="stack">
                  <h4>Edit thread</h4>
                  <Input
                    label="Edit title"
                    value={editing.form.title}
                    onChange={(e) => setEditForm({ ...editing.form, title: e.target.value })}
                  />
                  <Input
                    label="Edit opened at"
                    value={editing.form.openedAt}
                    onChange={(e) => setEditForm({ ...editing.form, openedAt: e.target.value })}
                  />
                  <Input
                    label="Edit max gap"
                    type="number"
                    value={editing.form.maxGap}
                    onChange={(e) => setEditForm({ ...editing.form, maxGap: e.target.value })}
                  />
                  <Checkbox
                    label="Edit load-bearing"
                    checked={editing.form.loadBearing}
                    onChange={(e) => setEditForm({ ...editing.form, loadBearing: e.target.checked })}
                  />
                  <Textarea
                    label="Edit notes"
                    value={editing.form.notes}
                    onChange={(e) => setEditForm({ ...editing.form, notes: e.target.value })}
                    rows={2}
                  />
                  {entityCheckboxes('Edit mentions', editing.form, (next) => setEditForm(next))}
                  {editError && (
                    <p role="alert" className="error-line">
                      {editError}
                    </p>
                  )}
                  <Button type="button" onClick={() => void saveEdit()} disabled={mutating}>
                    Save thread
                  </Button>
                </div>
                {editing.thread.status === 'open' && (
                  <div className="stack">
                    <h4>Settle thread</h4>
                    <Input
                      label="Paid at (book.chapter.scene, optional)"
                      value={settlePaidAt}
                      onChange={(e) => setSettlePaidAt(e.target.value)}
                      placeholder="1.9.0"
                    />
                    {settleError && (
                      <p role="alert" className="error-line">
                        {settleError}
                      </p>
                    )}
                    <div>
                      <Button type="button" onClick={() => void settleAs('paid')} disabled={mutating}>
                        Mark paid
                      </Button>{' '}
                      <Button
                        type="button"
                        variant="outline"
                        onClick={() => void settleAs('dropped')}
                        disabled={mutating}
                      >
                        Drop thread
                      </Button>
                    </div>
                  </div>
                )}
              </>
            ) : null}
          </>
        )}
      </section>
    </div>
  );
}
