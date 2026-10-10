/**
 * Checkpoints: local project history over byron-git. Each checkpoint
 * records the human-readable state (fresh Author archive + current
 * manuscript); databases and credentials are excluded by the git layer.
 * Restore (#94) copies one checkpoint into a NEW project directory — the
 * running project is never reset or checked out.
 */
import { useCallback, useEffect, useState } from 'react';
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

  const loadLog = useCallback(async () => {
    try {
      setEntries(await getApi().checkpointLog(50));
    } catch (e) {
      setError(e instanceof Error ? e.message : String(e));
    }
  }, []);

  useEffect(() => {
    void loadLog();
  }, [loadLog]);

  const checkpoint = async () => {
    const trimmed = message.trim();
    if (!trimmed) {
      setError('Checkpoint message is required.');
      return;
    }
    setBusy(true);
    setError(null);
    try {
      // The checkpoint records the backend-confirmed state; the guard
      // refuses (with a visible retry message and the draft intact) unless
      // the awaited save left this exact project/scene confirmed.
      const ensured = await ensureSaved();
      if (!ensured.ok) {
        setError(ensured.reason);
        return;
      }
      const result = await getApi().checkpointProject(trimmed);
      setReport(result);
      setMessage('');
      await loadLog();
    } catch (e) {
      setError(e instanceof Error ? e.message : String(e));
    } finally {
      setBusy(false);
    }
  };

  const showDiff = async () => {
    setBusy(true);
    setError(null);
    try {
      // The pending diff reflects the saved state (the backend refreshes
      // the derived exports before diffing), so an unsaved draft must be
      // confirmed first — the same guard as every file-producing operation.
      const ensured = await ensureSaved();
      if (!ensured.ok) {
        setError(ensured.reason);
        return;
      }
      setDiff(await getApi().checkpointDiff());
    } catch (e) {
      setError(e instanceof Error ? e.message : String(e));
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
   */
  const runRestore = async () => {
    if (!restoreTarget) return;
    const target = restoreTarget;
    const trimmed = destination.trim();
    if (!trimmed) {
      setRestoreError('Choose an empty destination folder for the restored copy.');
      return;
    }
    setBusy(true);
    setRestoreError(null);
    try {
      const ensured = await ensureSaved();
      if (!ensured.ok) {
        setRestoreError(ensured.reason);
        return;
      }
      const projectPath = useProjectStore.getState().project?.path;
      if (!projectPath) {
        setRestoreError('No project is open.');
        return;
      }
      const snapshot = await getRecoveryApi().restoreCheckpoint(projectPath, target.id, trimmed);
      useProjectStore.getState().hydrate(snapshot);
      useEditorStore.getState().reset();
      setRestoreNotice(
        `Restored "${target.message}" (${shortId(target.id)}) into ${snapshot.project.path}. ` +
          'The restored copy is now open; its journal starts fresh.',
      );
      setRestoreTarget(null);
      setDestination('');
      // The log above belongs to the previous project's history.
      setEntries([]);
      setReport(null);
      setDiff(null);
    } catch (e) {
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
