/**
 * Desk plan context (#100): the Author's covering plan summary with its
 * linked threads and facts. Read-only context beside the editor; it never
 * writes or alters prose. Author scope only — the Desk is the author's view.
 */
import type { Position, ProjectSnapshot } from '@contract/snapshot';
import { coveringPlanNodes, planLinkSummary } from '../lib/planContext';

export function PlanContext({
  snapshot,
  position,
}: {
  snapshot: ProjectSnapshot;
  position: Position;
}) {
  const covering = coveringPlanNodes(snapshot.plans, position);
  if (covering.length === 0) {
    return (
      <section className="stack plan-context" aria-label="Plan context">
        <h4>Plan context</h4>
        <p className="muted">No plan node covers this scene yet.</p>
      </section>
    );
  }
  return (
    <section className="stack plan-context" aria-label="Plan context">
      <h4>Plan context</h4>
      <ul className="plan-context-list">
        {covering.map((node) => {
          const links = planLinkSummary(snapshot, node);
          return (
            <li key={node.id}>
              <strong>{node.label}</strong>{' '}
              <span className="muted">{node.status}</span>
              <p>{node.summary || <span className="muted">No summary yet.</span>}</p>
              {links.threads.length > 0 && (
                <p className="muted">Threads: {links.threads.join(', ')}</p>
              )}
              {links.factsToEstablish.length > 0 && (
                <p className="muted">Facts to establish: {links.factsToEstablish.join(', ')}</p>
              )}
              {links.factsToPlant.length > 0 && (
                <p className="muted">Facts to plant: {links.factsToPlant.join(', ')}</p>
              )}
            </li>
          );
        })}
      </ul>
    </section>
  );
}
