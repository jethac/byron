/**
 * Checkpoints: local project history over byron-git. Each checkpoint
 * records the human-readable state (fresh Author archive + current
 * manuscript); databases and credentials are excluded by the git layer.
 * Restore (#94) copies one checkpoint into a NEW project directory — the
 * running project is never reset or checked out.
 */
import { useCallback, useEffect, useRef, useState } from 'react';
import { Button, Input } from '@jethac/tools-frontend-stack/ui';
import { getApi } from '../stores/apiHolder';
import { getRecoveryApi } from '../stores/recoveryApiHolder';
import { useProjectStore } from '../stores/projectStore';
import { useEditorStore } from '../stores/editorStore';
import { ensureSaved } from '../lib/editorFlow';
import type { Checkpoint, CheckpointReport } from '@contract/kits';

function shortId(id: string): string {
  return id.length > 10 ? id.slice(0, 10) : id;
}

function checkpointDate(timestamp: number): string {
  return new Date(timestamp * 1000).toISOString().slice(0, 10);
}

/** The byron-git "project has no history yet" failure (fresh or restored
 * project without a first checkpoint): an ordinary empty state, not an
 * internal error. */
const NO_REPOSITORY_PATTERN = /no repository at .+; run init or checkpoint first/;

export function CheckpointHistory() {
  const [message, setMessage] = useState('');
  const [entries, setEntries] = useState<Checkpoint[]>([]);
  const [diff, setDiff] = useState<string | null>(null);
  const [report, setReport] = useState<CheckpointReport | null>(null);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [restoreTarget, setRestoreTarget] = useState<Checkpoint | null>(null);
  const [destination, setDestination] = useState('');
  const [restoreNotice, setRestoreNotice] = useState<string | null>(null);
  const [restoreError, setRestoreError] = useState<string | null>(null);
  const [emptyHistory, setEmptyHistory] = useState(false);
  // Panels stay mounted across forks/restores, so history is keyed to the
  // canonical active project identity and reloaded on change.
  const projectPath = useProjectStore((s) => s.project?.path ?? null);
  const loadGeneration = useRef(0);
  // Operation origin: any project transition — open, fork, restore, close,
  // or away-and-back — advances this epoch, so an in-flight checkpoint,
  // diff or restore can never surface into a project it did not belong to,
  // even when the path matches again (switch-back). The epoch advances at
  // the store transition itself (synchronous subscription below), not at
  // effect-flush time: React coalesces a batched away-and-back into one
  // commit whose path ends where it started, which the passive identity
  // effect can never re-run on.
  const projectEpoch = useRef(0);

  useEffect(() => {
    // Synchronous transition ownership (#94 batched-transition ruling): the
    // store notifies on EVERY project-path change — including transitions
    // React batches away so the committed path never differs — advancing the
    // operation epoch and invalidating stale log reads before any response
    // can resolve. Unsubscribes cleanly on unmount. The identity effect
    // keeps its UI reset/reload duty; operation identity never waits on it.
    return useProjectStore.subscribe((state, previous) => {
      if ((state.project?.path ?? null) === (previous.project?.path ?? null)) return;
      loadGeneration.current += 1;
      projectEpoch.current += 1;
    });
  }, []);

  const loadLog = useCallback(async () => {
    const generation = ++loadGeneration.current;
    try {
      const log = await getApi().checkpointLog(50);
      if (generation !== loadGeneration.current) return; // stale response
      setEntries(log);
      setEmptyHistory(log.length === 0);
      setError(null);
    } catch (e) {
      if (generation !== loadGeneration.current) return; // stale response
      const messageText = e instanceof Error ? e.message : String(e);
      if (NO_REPOSITORY_PATTERN.test(messageText)) {
        // No first checkpoint yet: an ordinary empty-history state.
        setEntries([]);
        setEmptyHistory(true);
        setError(null);
      } else {
        setError(messageText);
      }
    }
  }, []);

  useEffect(() => {
    // Project identity changed (open, fork, restore into a copy): drop
    // everything the previous project showed and load this project's own
    // history. In-flight loads of the previous project are invalidated.
    loadGeneration.current += 1;
    projectEpoch.current += 1;
    setEntries([]);
    setReport(null);
    setDiff(null);
    setError(null);
    setRestoreTarget(null);
    setRestoreError(null);
    setEmptyHistory(false);
    void loadLog();
    return () => {
      loadGeneration.current += 1;
      projectEpoch.current += 1;
    };
  }, [projectPath, loadLog]);

  const checkpoint = async () => {
    const trimmed = message.trim();
    if (!trimmed) {
      setError('Checkpoint message is required.');
      return;
    }
    // Origin is captured BEFORE ensureSaved; every later stage rechecks it
    // before touching state or initiating IPC, so a project switch during
    // the awaited save (including away-and-back) drops the whole operation.
    const epochAtStart = projectEpoch.current;
    const originPath = useProjectStore.getState().project?.path ?? null;
    const originCurrent = (): boolean =>
      projectEpoch.current === epochAtStart &&
      (useProjectStore.getState().project?.path ?? null) === originPath;
    setBusy(true);
    setError(null);
    try {
      // The checkpoint records the backend-confirmed state; the guard
      // refuses (with a visible retry message and the draft intact) unless
      // the awaited save left this exact project/scene confirmed.
      const ensured = await ensureSaved();
      if (!originCurrent()) return; // the project moved mid-save
      if (!ensured.ok) {
        setError(ensured.reason);
        return;
      }
      const result = await getApi().checkpointProject(trimmed);
      if (!originCurrent()) return; // stale response
      setReport(result);
      setMessage('');
      await loadLog();
    } catch (e) {
      if (!originCurrent()) return; // never surface a stale failure
      setError(e instanceof Error ? e.message : String(e));
    } finally {
      setBusy(false);
    }
  };

  const showDiff = async () => {
    setBusy(true);
    setError(null);
    const epochAtStart = projectEpoch.current;
    const originPath = useProjectStore.getState().project?.path ?? null;
    const originCurrent = (): boolean =>
      projectEpoch.current === epochAtStart &&
      (useProjectStore.getState().project?.path ?? null) === originPath;
    try {
      // The pending diff reflects the saved state (the backend refreshes
      // the derived exports before diffing), so an unsaved draft must be
      // confirmed first — the same guard as every file-producing operation.
      const ensured = await ensureSaved();
      if (!originCurrent()) return; // the project moved mid-save
      if (!ensured.ok) {
        setError(ensured.reason);
        return;
      }
      const nextDiff = await getApi().checkpointDiff();
      if (!originCurrent()) return; // stale response
      setDiff(nextDiff);
    } catch (e) {
      if (!originCurrent()) return; // never surface a stale failure
      const messageText = e instanceof Error ? e.message : String(e);
      if (NO_REPOSITORY_PATTERN.test(messageText)) {
        // No first checkpoint yet: an ordinary empty state, not an error.
        setDiff(null);
        setEmptyHistory(true);
      } else {
        setError(messageText);
      }
    } finally {
      setBusy(false);
    }
  };

  const startRestore = (checkpoint: Checkpoint) => {
    setRestoreTarget(checkpoint);
    setDestination('');
    setRestoreNotice(null);
    setRestoreError(null);
  };

  /**
   * Restores the chosen checkpoint into a NEW project directory. The
   * confirmed-save guard protects the desk draft; the backend verifies the
   * open project under its own lock before switching. On success the
   * backend context IS the restored copy, so the workspace adopts the
   * returned snapshot exactly like a fork does. A failure changes nothing.
   *
   * The origin (captured BEFORE ensureSaved) must stay current through the
   * whole operation: a delayed response after the author opened another
   * project — or left and came back — is discarded without hydrating,
   * resetting or reverting anything (the backend may already have committed
   * the restored copy; dropping the response is always safe).
   */
  const runRestore = async () => {
    if (!restoreTarget) return;
    const target = restoreTarget;
    const trimmed = destination.trim();
    if (!trimmed) {
      setRestoreError('Choose an empty destination folder for the restored copy.');
      return;
    }
    const epochAtStart = projectEpoch.current;
    const originPath = useProjectStore.getState().project?.path ?? null;
    const originCurrent = (): boolean =>
      projectEpoch.current === epochAtStart &&
      (useProjectStore.getState().project?.path ?? null) === originPath;
    setBusy(true);
    setRestoreError(null);
    try {
      const ensured = await ensureSaved();
      if (!originCurrent()) return; // the project moved mid-save
      if (!ensured.ok) {
        setRestoreError(ensured.reason);
        return;
      }
      if (!originPath) {
        setRestoreError('No project is open.');
        return;
      }
      const snapshot = await getRecoveryApi().restoreCheckpoint(originPath, target.id, trimmed);
      if (!originCurrent()) return; // stale response: adopt nothing
      useProjectStore.getState().hydrate(snapshot);
      useEditorStore.getState().reset();
      setRestoreNotice(
        `Restored "${target.message}" (${shortId(target.id)}) into ${snapshot.project.path}. ` +
          'The restored copy is now open; its journal starts fresh.',
      );
      setRestoreTarget(null);
      setDestination('');
      // History/result state for the previous project is cleared and the
      // restored copy's own history loads via the project-identity effect.
    } catch (e) {
      if (!originCurrent()) return; // never surface a stale failure
      setRestoreError(e instanceof Error ? e.message : String(e));
    } finally {
      setBusy(false);
    }
  };

  return (
    <section className="stack" aria-label="Checkpoints">
      <h4>Checkpoints</h4>
      <p className="muted">
        Records the human-readable state (Author archive + current manuscript) in local project
        history. Databases and credentials never enter history; nothing is pushed or reset.
        Restoring copies one checkpoint into a new project folder.
      </p>
      {error && (
        <p role="alert" className="error-line">
          {error}
        </p>
      )}
      {report && (
        <p className="muted">
          Checkpoint {shortId(report.id)} recorded · archive: {report.archive_path} ·
          manuscript: {report.manuscript_path}
        </p>
      )}
      <div className="stack">
        <Input
          label="Checkpoint message"
          value={message}
          onChange={(e) => setMessage(e.target.value)}
          placeholder="e.g. before the merge"
        />
        <div className="row">
          <Button type="button" variant="primary" disabled={busy} onClick={() => void checkpoint()}>
            Checkpoint
          </Button>
          <Button type="button" variant="ghost" disabled={busy} onClick={() => void showDiff()}>
            Show pending changes
          </Button>
        </div>
      </div>
      {diff !== null &&
        (diff.trim() === '' ? (
          <p className="muted">No pending changes.</p>
        ) : (
          <pre className="diff-view">{diff}</pre>
        ))}
      {emptyHistory && entries.length === 0 && !error && (
        <p className="muted" data-testid="history-empty">
          No checkpoints yet. Create a checkpoint to start this project's history.
        </p>
      )}
      {entries.length > 0 && (
        <ul className="checkpoint-log">
          {entries.map((c) => (
            <li key={c.id}>
              {c.message} — {shortId(c.id)} — {checkpointDate(c.timestamp)}
              <Button
                type="button"
                variant="ghost"
                disabled={busy}
                onClick={() => startRestore(c)}
              >
                Restore to new folder…
              </Button>
            </li>
          ))}
        </ul>
      )}
      {restoreTarget && (
        <div className="stack" data-testid="restore-dialog" role="dialog" aria-label="Restore checkpoint">
          <h4>
            Restore checkpoint “{restoreTarget.message}” ({shortId(restoreTarget.id)},{' '}
            {checkpointDate(restoreTarget.timestamp)})
          </h4>
          <p className="muted">
            Creates a NEW project folder from this checkpoint. The current project, its database,
            prose, source references and history are never modified, and nothing is reset or
            checked out.
          </p>
          <Input
            label="Destination folder (must be empty or new)"
            value={destination}
            onChange={(e) => setDestination(e.target.value)}
            placeholder="e.g. /home/author/stories/restored-series.byron"
          />
          {restoreError && (
            <p role="alert" className="error-line" data-testid="restore-error">
              {restoreError}
            </p>
          )}
          <div className="row">
            <Button type="button" variant="primary" disabled={busy} onClick={() => void runRestore()}>
              Restore here
            </Button>
            <Button
              type="button"
              variant="ghost"
              disabled={busy}
              onClick={() => setRestoreTarget(null)}
            >
              Cancel
            </Button>
          </div>
        </div>
      )}
      {restoreNotice && (
        <p className="muted" data-testid="restore-notice">
          {restoreNotice}
        </p>
      )}
    </section>
  );
}
