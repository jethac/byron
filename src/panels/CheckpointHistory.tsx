/**
 * Checkpoints: local project history over byron-git. Each checkpoint
 * records the human-readable state (fresh Author archive + current
 * manuscript); databases and credentials are excluded by the git layer.
 * Read-only history here — no reset, no restore, no push.
 */
import { useCallback, useEffect, useState } from 'react';
import { Button, Input } from '@jethac/tools-frontend-stack/ui';
import { getApi } from '../stores/apiHolder';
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

  return (
    <section className="stack" aria-label="Checkpoints">
      <h4>Checkpoints</h4>
      <p className="muted">
        Records the human-readable state (Author archive + current manuscript) in local
        project history. Databases and credentials never enter history; nothing is pushed,
        reset or restored.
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
            </li>
          ))}
        </ul>
      )}
    </section>
  );
}
