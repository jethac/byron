/**
 * Author-only review of intentional fix-it divergences (issue #95). Lives
 * inside the Canon panel: compares the open fix-it project against its
 * recorded reference source with clear REFERENCE / FIX-IT labels, and
 * records explicit decisions (an intentional or not-intentional verdict
 * with a required written reason) bound to the exact compared versions.
 * Recording never changes canon, and manual canon editing above stays
 * fully usable.
 */
import { useEffect, useState } from 'react';
import { Button, Input } from '@jethac/tools-frontend-stack/ui';
import { useProjectStore } from '../stores/projectStore';
import { useDivergenceStore } from '../stores/divergenceStore';
import { provenanceLine } from '../lib/canon';
import type { DivergenceKind, DivergenceRow } from '../lib/divergenceApi';

const GROUPS: { kind: DivergenceKind; title: string }[] = [
  { kind: 'changed', title: 'Changed vs reference' },
  { kind: 'added', title: 'Added in fix-it' },
  { kind: 'removed', title: 'Removed from reference' },
  { kind: 'unchanged', title: 'Unchanged' },
];

function factSummary(
  fact: NonNullable<DivergenceRow['source']>,
  labels?: DivergenceRow['source_labels'],
): string {
  const object =
    'entity' in fact.object ? labels?.object_entity ?? `entity ${fact.object.entity}` : fact.object.literal;
  return `${labels?.subject ?? fact.subject} — ${fact.predicate}: ${object}`;
}

function rowTitle(row: DivergenceRow): string {
  if (row.working) return factSummary(row.working, row.working_labels);
  if (row.source) return factSummary(row.source, row.source_labels);
  return `Fact ${row.fact_id}`;
}

function SideLine({
  label,
  fact,
  labels,
}: {
  label: string;
  fact: NonNullable<DivergenceRow['source']> | null | undefined;
  labels?: DivergenceRow['source_labels'];
}) {
  if (!fact) return null;
  return (
    <div className="divergence-side">
      <span className="divergence-side-label">{label}</span>{' '}
      <span className="divergence-side-fact">
        {factSummary(fact, labels)} · {provenanceLine(fact)} · revealed at{' '}
        {fact.revealed_at.book}.{fact.revealed_at.chapter}.{fact.revealed_at.scene}
      </span>
      {fact.note && (
        <details>
          <summary>{label} citation / note</summary>
          <div className="divergence-note" style={{ whiteSpace: 'pre-wrap', overflowWrap: 'anywhere' }}>
            {fact.note}
          </div>
        </details>
      )}
    </div>
  );
}

function DecisionBlock({ row, reportSourcePath, onRecord, disabled }: {
  row: DivergenceRow;
  reportSourcePath: string;
  onRecord: (row: DivergenceRow, status: 'accepted' | 'rejected', reason: string) => void;
  disabled: boolean;
}) {
  const [reason, setReason] = useState('');
  const decision = row.decision;
  const stale = decision?.stale === true;
  // A stale decision can mean version drift or a copied decision whose
  // recorded reference differs from the one now compared; both keep the
  // old reason visible and offer a re-record.
  const differentReference = stale && decision != null && decision.source_path !== reportSourcePath;
  return (
    <div className="divergence-decision">
      {decision && (
        <p>
          {stale ? (
            <span className="divergence-stale">Decision stale</span>
          ) : (
            <span>Decision: {decision.status === 'accepted' ? 'intentional' : 'not intentional'}</span>
          )}{' '}
          <span className="divergence-decision-reason">{decision.reason}</span>{' '}
          <span className="muted">(recorded {decision.recorded_at})</span>
          {stale && differentReference && (
            <span className="muted">
              {' '}
              — recorded against a different reference ({decision.source_path}); compare and
              re-record for this reference.
            </span>
          )}
          {stale && !differentReference && (
            <span className="muted">
              {' '}
              — the compared fact changed after this decision; compare again and re-record.
            </span>
          )}
        </p>
      )}
      <Input
        label={row.working_labels || row.source_labels
          ? `Decision reason for ${rowTitle(row)} (${row.fact_id})`
          : `Decision reason for ${row.fact_id}`}
        value={reason}
        onChange={(e) => setReason(e.target.value)}
        placeholder="why this difference is intentional…"
      />
      <div className="row">
        <Button
          type="button"
          disabled={disabled || !reason.trim()}
          onClick={() => onRecord(row, 'accepted', reason)}
        >
          Record as intentional
        </Button>
        <Button
          type="button"
          variant="ghost"
          disabled={disabled || !reason.trim()}
          onClick={() => onRecord(row, 'rejected', reason)}
        >
          Record as unintentional
        </Button>
      </div>
    </div>
  );
}

export function DivergenceReview() {
  const snapshot = useProjectStore((s) => s.snapshot);
  const report = useDivergenceStore((s) => s.report);
  const status = useDivergenceStore((s) => s.status);
  const error = useDivergenceStore((s) => s.error);
  const working = useDivergenceStore((s) => s.working);
  const compare = useDivergenceStore((s) => s.compare);
  const record = useDivergenceStore((s) => s.record);
  const clear = useDivergenceStore((s) => s.clear);

  const project = snapshot?.project ?? null;
  const isFork = project?.kind === 'fix_it' && !!project?.source_path;

  // A report belongs to the project it was compared against; drop it when a
  // different project is opened.
  const workingPath = project?.path;
  useEffect(() => {
    const current = useDivergenceStore.getState().report;
    if (current && current.working_path !== workingPath) clear();
    // Invalidate pending comparisons/records even when no report has arrived.
    return () => clear();
  }, [workingPath, clear]);

  // Manual canon changes make a loaded comparison outdated: refresh it
  // against the current facts. Only a previously successful comparison is
  // refreshed automatically, so a missing/moved source never turns fact
  // edits into repeated error alerts; a failed state waits for the button.
  const factsSignature = snapshot ? JSON.stringify(snapshot.facts) : '';
  useEffect(() => {
    if (report && status === 'ready' && !working) {
      void compare();
    }
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [factsSignature]);

  if (!project) return null;

  if (!isFork) {
    return (
      <p className="muted">
        Only fix-it forks track a reference source; fork a fix-it from a reference project
        to review divergences.
      </p>
    );
  }

  const activeReport = report?.working_path === project.path ? report : null;
  const rows = activeReport?.rows ?? [];
  const onRecord = (row: DivergenceRow, decisionStatus: 'accepted' | 'rejected', reason: string) => {
    if (!activeReport) return;
    void record({
      fact_id: row.fact_id,
      status: decisionStatus,
      reason: reason.trim(),
      source_version: row.source_version,
      working_version: row.working_version,
      source_path: activeReport.source_path,
      working_path: activeReport.working_path,
    });
  };

  return (
    <div className="divergence-review">
      <h4>Divergences from reference</h4>
      <p className="muted">
        Compare this fix-it against the reference it forked from and record why each
        difference is intentional. Recording never changes canon.
      </p>
      <Button
        type="button"
        onClick={() => void compare()}
        disabled={working || status === 'loading'}
      >
        Compare with reference
      </Button>
      {error && (
        <p role="alert" className="error-line">
          {error}
        </p>
      )}
      {activeReport && (
        <>
          <p className="muted">
            <span>Reference (source)</span> {activeReport.source_title} — {activeReport.source_path}
          </p>
          <p className="muted">
            <span>Fix-it (working)</span> {project.title} — {activeReport.working_path}
          </p>
          <p className="muted">Compared {activeReport.compared_at}.</p>
          {GROUPS.map(({ kind, title }) => {
            const group = rows.filter((r) => r.kind === kind);
            if (group.length === 0) return null;
            return (
              <div key={kind} className="divergence-group">
                <h5>
                  {title} ({group.length})
                </h5>
                <ul>
                  {group.map((row) => (
                    <li key={row.fact_id} className="divergence-row" data-kind={row.kind}>
                      <strong>{rowTitle(row)}</strong>{' '}
                      <small className="divergence-fact-id muted">{row.fact_id}</small>
                      <SideLine label="Reference" fact={row.source} labels={row.source_labels} />
                      <SideLine label="Fix-it" fact={row.working} labels={row.working_labels} />
                      {kind !== 'unchanged' && (
                        <DecisionBlock
                          row={row}
                          reportSourcePath={activeReport.source_path}
                          onRecord={onRecord}
                          disabled={working}
                        />
                      )}
                    </li>
                  ))}
                </ul>
              </div>
            );
          })}
        </>
      )}
    </div>
  );
}
