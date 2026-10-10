/**
 * Queue: continuity findings waiting for a decision. Findings come from
 * check_series; nothing is auto-applied.
 */
import { Button } from '@jethac/tools-frontend-stack/ui';
import { useProjectStore } from '../stores/projectStore';
import type { Finding } from '@contract/snapshot';

function findingLine(finding: Finding): string {
  const at = finding.position
    ? ` (at ${finding.position.book}.${finding.position.chapter}.${finding.position.scene})`
    : '';
  return `${finding.message}${at}`;
}

export function QueuePanel() {
  const snapshot = useProjectStore((s) => s.snapshot);
  const mutating = useProjectStore((s) => s.mutating);
  const error = useProjectStore((s) => s.error);
  const checkSeries = useProjectStore((s) => s.checkSeries);

  if (!snapshot) {
    return <p className="muted">Open a project to see the queue.</p>;
  }

  const bySeverity = (severity: Finding['severity']) =>
    snapshot.findings.filter((f) => f.severity === severity);

  return (
    <div className="queue">
      <div className="row">
        <h3>Queue</h3>
        <Button type="button" onClick={() => void checkSeries()} disabled={mutating}>
          Run check
        </Button>
      </div>
      {error && <p role="alert" className="error-line">{error}</p>}
      {snapshot.findings.length === 0 && (
        <p className="muted">
          No findings yet — run the continuity check to see early reveals, contradictions and
          dropped threads here.
        </p>
      )}
      {(['error', 'warning', 'info'] as const).map((severity) => {
        const findings = bySeverity(severity);
        if (findings.length === 0) return null;
        return (
          <section key={severity} aria-label={`${severity} findings`}>
            <h4>{severity}</h4>
            <ul>
              {findings.map((finding) => (
                <li key={finding.id}>
                  <span data-severity={finding.severity} className={`severity-${finding.severity}`}>
                    {finding.severity}
                  </span>{' '}
                  {findingLine(finding)}
                  {finding.rule && <span className="muted"> · {finding.rule}</span>}
                  {finding.fix && <span className="fact-note"> — suggested fix: {finding.fix}</span>}
                </li>
              ))}
            </ul>
          </section>
        );
      })}
    </div>
  );
}
