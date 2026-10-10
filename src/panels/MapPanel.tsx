/**
 * Map: the plan tree, read-only for now. Plan editing operations
 * (expand/collapse/synopsise) are backend-pending; the tree renders from the
 * snapshot the moment plans exist.
 */
import { useProjectStore } from '../stores/projectStore';
import type { PlanNode } from '@contract/snapshot';

function PlanBranch({ node, nodes, depth }: { node: PlanNode; nodes: PlanNode[]; depth: number }) {
  const children = nodes
    .filter((n) => n.parent === node.id)
    .sort((a, b) => a.order - b.order);
  return (
    <li>
      <div>
        <strong>{node.label}</strong>{' '}
        <span className="muted">
          {node.status}
          {node.summary ? ` — ${node.summary}` : ' — no summary yet'}
        </span>
      </div>
      {children.length > 0 && (
        <ul>
          {children.map((child) => (
            <PlanBranch key={child.id} node={child} nodes={nodes} depth={depth + 1} />
          ))}
        </ul>
      )}
    </li>
  );
}

export function MapPanel() {
  const snapshot = useProjectStore((s) => s.snapshot);
  if (!snapshot) {
    return <p className="muted">Open a project to see the plan tree.</p>;
  }
  const roots = snapshot.plans.filter((n) => !n.parent).sort((a, b) => a.order - b.order);
  return (
    <div className="map">
      <h3>Plan</h3>
      {roots.length === 0 && <p className="muted">No plan nodes yet.</p>}
      <ul className="plan-tree">
        {roots.map((root) => (
          <PlanBranch key={root.id} node={root} nodes={snapshot.plans} depth={0} />
        ))}
      </ul>
      <p className="muted">
        Plan editing (expand, collapse, synopsise) is pending the plan backend operations; the tree
        is read-only until then.
      </p>
    </div>
  );
}
