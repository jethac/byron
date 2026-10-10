/**
 * Explicit link choices for plan nodes (#100). Every thread and fact in the
 * project is offered as a checkbox; links that are not in the project stay
 * listed verbatim so an edit can never silently drop them.
 */
import type { FactId, ProjectSnapshot, ThreadId } from '@contract/snapshot';
import { factLabel, threadLabel } from '../lib/planContext';
import { Checkbox } from '@jethac/tools-frontend-stack/ui';

export interface PlanLinkSelection {
  threads: ThreadId[];
  factsToEstablish: FactId[];
  factsToPlant: FactId[];
}

export interface PlanLinkEditorProps {
  snapshot: ProjectSnapshot;
  selected: PlanLinkSelection;
  onChange(next: PlanLinkSelection): void;
}

function toggle<T>(list: T[], value: T, on: boolean): T[] {
  return on ? (list.includes(value) ? list : [...list, value]) : list.filter((v) => v !== value);
}

function LinkGroup({
  label,
  entries,
  selected,
  onToggle,
  missing,
}: {
  label: string;
  entries: { id: string; label: string }[];
  selected: string[];
  onToggle(id: string, on: boolean): void;
  missing: string[];
}) {
  return (
    <fieldset className="stack" aria-label={label}>
      <legend>{label}</legend>
      {entries.length === 0 && missing.length === 0 && (
        <p className="muted">Nothing to link yet.</p>
      )}
      {entries.map((entry) => (
        <Checkbox
          key={entry.id}
          label={entry.label}
          checked={selected.includes(entry.id)}
          onChange={(e) => onToggle(entry.id, e.target.checked)}
        />
      ))}
      {missing.map((id) => (
        <p key={id} className="muted">
          {id} (not in project)
        </p>
      ))}
    </fieldset>
  );
}

export function PlanLinkEditor({ snapshot, selected, onChange }: PlanLinkEditorProps) {
  const { threads, facts, entities } = snapshot;
  const factEntries = facts.map((f) => ({ id: f.id, label: factLabel(snapshot, f.id) }));
  const knownThreads = new Set(threads.map((t) => t.id));
  const knownFacts = new Set(facts.map((f) => f.id));
  return (
    <div className="row">
      <LinkGroup
        label="Plan threads"
        entries={threads.map((t) => ({ id: t.id, label: threadLabel(snapshot, t.id) }))}
        selected={selected.threads}
        missing={selected.threads.filter((id) => !knownThreads.has(id))}
        onToggle={(id, on) =>
          onChange({ ...selected, threads: toggle(selected.threads, id as ThreadId, on) })
        }
      />
      <LinkGroup
        label="Facts to establish"
        entries={factEntries}
        selected={selected.factsToEstablish}
        missing={selected.factsToEstablish.filter((id) => !knownFacts.has(id))}
        onToggle={(id, on) =>
          onChange({
            ...selected,
            factsToEstablish: toggle(selected.factsToEstablish, id as FactId, on),
          })
        }
      />
      <LinkGroup
        label="Facts to plant"
        entries={factEntries}
        selected={selected.factsToPlant}
        missing={selected.factsToPlant.filter((id) => !knownFacts.has(id))}
        onToggle={(id, on) =>
          onChange({ ...selected, factsToPlant: toggle(selected.factsToPlant, id as FactId, on) })
        }
      />
      {/* entities keep the resolver honest for entity-object facts */}
      {entities.length === 0 && facts.some((f) => 'entity' in f.object) && (
        <p className="muted">Linked entities are missing from this project.</p>
      )}
    </div>
  );
}
