/**
 * Pure plan-link queries (#100): which plan nodes cover a scene position
 * (same window semantics as the checker's beat rule: from inclusive, until
 * exclusive) and how linked threads/facts read back to the author. Missing
 * link targets stay visible with an explicit "(not in project)" marker
 * instead of being silently dropped.
 */
import type { EntityId, FactId, PlanNode, Position, ProjectSnapshot, ThreadId } from '@contract/snapshot';
import { comparePositions } from '@contract/snapshot';

/** True when `p` is inside `span`: from inclusive, until exclusive. */
export function inPlanSpan(p: Position, span: [Position, Position | null]): boolean {
  const [from, until] = span;
  if (comparePositions(p, from) < 0) return false;
  return until === null || comparePositions(p, until) < 0;
}

/**
 * Plan nodes covering `position`, innermost first: latest span start, then
 * earliest span end, then GREATEST id first — exactly the tiebreak the
 * checker's beat rule applies when choosing the reporting node.
 */
export function coveringPlanNodes(plans: PlanNode[], position: Position): PlanNode[] {
  return plans
    .filter((n) => inPlanSpan(position, n.span))
    .sort((a, b) => {
      const from = comparePositions(b.span[0], a.span[0]);
      if (from !== 0) return from;
      const aEnd = a.span[1];
      const bEnd = b.span[1];
      const until =
        aEnd === null && bEnd === null
          ? 0
          : aEnd === null
            ? 1
            : bEnd === null
              ? -1
              : comparePositions(aEnd, bEnd);
      if (until !== 0) return until;
      return b.id < a.id ? -1 : b.id > a.id ? 1 : 0;
    });
}

/** Thread title, or the raw id when the thread is not in the project. */
export function threadLabel(snapshot: ProjectSnapshot, id: ThreadId): string {
  return snapshot.threads.find((t) => t.id === id)?.title ?? `${id} (not in project)`;
}

/** Author-readable fact rendering: "predicate: object". */
export function factLabel(snapshot: ProjectSnapshot, id: FactId): string {
  const fact = snapshot.facts.find((f) => f.id === id);
  if (!fact) return `${id} (not in project)`;
  const object =
    'entity' in fact.object
      ? (snapshot.entities.find((e) => e.id === (fact.object as { entity: EntityId }).entity)
          ?.canonical ?? 'entity')
      : fact.object.literal;
  return `${fact.predicate}: ${object}`;
}

export interface PlanLinkSummary {
  threads: string[];
  factsToEstablish: string[];
  factsToPlant: string[];
}

/** Resolved link labels of one plan node, in stored order. */
export function planLinkSummary(snapshot: ProjectSnapshot, node: PlanNode): PlanLinkSummary {
  return {
    threads: node.threads.map((t) => threadLabel(snapshot, t)),
    factsToEstablish: node.facts_to_establish.map((f) => factLabel(snapshot, f)),
    factsToPlant: node.facts_to_plant.map((f) => factLabel(snapshot, f)),
  };
}
