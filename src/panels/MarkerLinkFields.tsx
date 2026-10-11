/**
 * Explicit thread/fact choices for selection markers (#100). An empty
 * choice means "no link"; the backend refuses dangling ids either way.
 * Reusable by the Queue reattach flow after its ownership handoff.
 */
import type { ProjectSnapshot } from '@contract/snapshot';
import { factLabel, threadLabel } from '../lib/planContext';
import { Select } from '@jethac/tools-frontend-stack/ui';

export interface MarkerLinkValue {
  thread: string;
  fact: string;
}

export function MarkerLinkFields({
  snapshot,
  thread,
  fact,
  onChange,
}: {
  snapshot: ProjectSnapshot;
  thread: string;
  fact: string;
  onChange(next: MarkerLinkValue): void;
}) {
  return (
    <>
      <Select
        label="Marker thread"
        value={thread}
        placeholder="No thread link"
        onChange={(value) => onChange({ thread: String(value), fact })}
        options={snapshot.threads.map((t) => ({ value: t.id, label: threadLabel(snapshot, t.id) }))}
      />
      <Select
        label="Marker fact"
        value={fact}
        placeholder="No fact link"
        onChange={(value) => onChange({ thread, fact: String(value) })}
        options={snapshot.facts.map((f) => ({ value: f.id, label: factLabel(snapshot, f.id) }))}
      />
    </>
  );
}
