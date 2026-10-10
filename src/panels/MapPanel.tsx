/**
 * Map: the plan tree plus manual plan editing (upsert_plan) and voice
 * phases (upsert_phase). Thread and fact links are explicit author choices
 * made here (issue #100); synopsising stays backend-pending. Authoritative
 * span/cycle/link validation stays in the facade and its errors are
 * surfaced verbatim.
 */
import { useState } from 'react';
import { Button, Checkbox, Input, Select, Textarea } from '@jethac/tools-frontend-stack/ui';
import { useProjectStore } from '../stores/projectStore';
import { getApi } from '../stores/apiHolder';
import { ulid } from '../lib/ulid';
import { parsePositionInput } from '../lib/canon';
import { planLinkSummary } from '../lib/planContext';
import { PlanLinkEditor, type PlanLinkSelection } from './PlanLinkEditor';
import type { NodeStatus, PlanNode, VoicePhase } from '@contract/snapshot';

const NODE_STATUS_OPTIONS: { value: NodeStatus; label: string }[] = [
  { value: 'planned', label: 'Planned' },
  { value: 'drafted', label: 'Drafted' },
  { value: 'written', label: 'Written' },
  { value: 'cut', label: 'Cut' },
];

function spanLabel(node: PlanNode): string {
  const [from, until] = node.span;
  const fromKey = `${from.book}.${from.chapter}.${from.scene}`;
  return until ? `${fromKey} → ${until.book}.${until.chapter}.${until.scene}` : `${fromKey} → open-ended`;
}

function PlanBranch({
  node,
  snapshot,
  onEdit,
}: {
  node: PlanNode;
  snapshot: NonNullable<ReturnType<typeof useProjectStore.getState>['snapshot']>;
  onEdit: (node: PlanNode) => void;
}) {
  const children = snapshot.plans
    .filter((n) => n.parent === node.id)
    .sort((a, b) => a.order - b.order);
  const links = planLinkSummary(snapshot, node);
  return (
    <li>
      <div>
        <button type="button" className="scene-link" onClick={() => onEdit(node)}>
          edit {node.label}
        </button>{' '}
        <strong>{node.label}</strong>{' '}
        <span className="muted">
          {node.status} · {spanLabel(node)}
          {node.summary ? ` — ${node.summary}` : ' — no summary yet'}
        </span>
        {links.threads.length > 0 && (
          <span className="muted"> · threads: {links.threads.join(', ')}</span>
        )}
        {links.factsToEstablish.length > 0 && (
          <span className="muted"> · establish: {links.factsToEstablish.join(', ')}</span>
        )}
        {links.factsToPlant.length > 0 && (
          <span className="muted"> · plant: {links.factsToPlant.join(', ')}</span>
        )}
      </div>
      {children.length > 0 && (
        <ul>
          {children.map((child) => (
            <PlanBranch key={child.id} node={child} snapshot={snapshot} onEdit={onEdit} />
          ))}
        </ul>
      )}
    </li>
  );
}

interface PlanFormState {
  id: string | null;
  label: string;
  parent: string;
  order: string;
  from: string;
  until: string;
  summary: string;
  status: NodeStatus;
  /** Explicit author link choices (issue #100). */
  links: PlanLinkSelection;
  /**
   * The record as loaded for editing. Fields the form does not expose
   * (synopsis, synopsis provenance) re-emit from here verbatim so an edit
   * can never erase them.
   */
  original: PlanNode | null;
}

const EMPTY_PLAN: PlanFormState = {
  id: null,
  label: '',
  parent: '',
  order: '0',
  from: '',
  until: '',
  summary: '',
  status: 'planned',
  links: { threads: [], factsToEstablish: [], factsToPlant: [] },
  original: null,
};

function planToForm(node: PlanNode): PlanFormState {
  const [from, until] = node.span;
  return {
    id: node.id,
    label: node.label,
    parent: node.parent ?? '',
    order: String(node.order),
    from: `${from.book}.${from.chapter}.${from.scene}`,
    until: until ? `${until.book}.${until.chapter}.${until.scene}` : '',
    summary: node.summary,
    status: node.status,
    links: {
      threads: [...node.threads],
      factsToEstablish: [...node.facts_to_establish],
      factsToPlant: [...node.facts_to_plant],
    },
    original: node,
  };
}

interface PhaseFormState {
  entity: string;
  label: string;
  from: string;
  until: string;
  style: string;
  examplesFromProse: boolean;
}

const EMPTY_PHASE: PhaseFormState = {
  entity: '',
  label: '',
  from: '',
  until: '',
  style: '',
  examplesFromProse: false,
};

export function MapPanel() {
  const snapshot = useProjectStore((s) => s.snapshot);
  const mutating = useProjectStore((s) => s.mutating);
  const apply = useProjectStore((s) => s.apply);
  const storeError = useProjectStore((s) => s.error);
  const [planForm, setPlanForm] = useState<PlanFormState>(EMPTY_PLAN);
  const [planError, setPlanError] = useState<string | null>(null);
  const [phaseForm, setPhaseForm] = useState<PhaseFormState>(EMPTY_PHASE);
  const [phaseError, setPhaseError] = useState<string | null>(null);

  if (!snapshot) {
    return <p className="muted">Open a project to see the plan tree.</p>;
  }

  const roots = snapshot.plans.filter((n) => !n.parent).sort((a, b) => a.order - b.order);
  const entities = snapshot.entities;

  const savePlan = async () => {
    setPlanError(null);
    const from = parsePositionInput(planForm.from);
    if (!from) {
      setPlanError('A plan node needs a span start as book.chapter.scene.');
      return;
    }
    const until = planForm.until.trim() ? parsePositionInput(planForm.until) : null;
    if (planForm.until.trim() && !until) {
      setPlanError('The span until must be book.chapter.scene or blank.');
      return;
    }
    const node: PlanNode = {
      id: planForm.id ?? ulid(),
      parent: planForm.parent || null,
      order: Number(planForm.order) || 0,
      label: planForm.label.trim(),
      span: [from, until],
      summary: planForm.summary,
      // Fields without form controls keep the loaded record verbatim.
      synopsis: planForm.original?.synopsis ?? null,
      synopsis_provenance: planForm.original?.synopsis_provenance ?? null,
      // Links are explicit author choices made in the editor (issue #100).
      threads: planForm.links.threads,
      facts_to_establish: planForm.links.factsToEstablish,
      facts_to_plant: planForm.links.factsToPlant,
      status: planForm.status,
    };
    const ok = await apply(() => getApi().upsertPlan(node));
    if (ok) {
      setPlanForm(EMPTY_PLAN);
    } else {
      setPlanError(useProjectStore.getState().error);
    }
  };

  const savePhase = async () => {
    setPhaseError(null);
    const from = parsePositionInput(phaseForm.from);
    if (!phaseForm.entity || !from) {
      setPhaseError('A voice phase needs an entity and a from position (book.chapter.scene).');
      return;
    }
    const until = phaseForm.until.trim() ? parsePositionInput(phaseForm.until) : null;
    if (phaseForm.until.trim() && !until) {
      setPhaseError('The until position must be book.chapter.scene or blank.');
      return;
    }
    const phase: VoicePhase = {
      id: ulid(),
      entity: phaseForm.entity,
      label: phaseForm.label.trim(),
      from,
      until,
      card: phaseForm.style.trim() ? { style: phaseForm.style.trim() } : {},
      examples_from_prose: phaseForm.examplesFromProse,
    };
    const ok = await apply(() => getApi().upsertPhase(phase));
    if (ok) {
      setPhaseForm(EMPTY_PHASE);
    } else {
      setPhaseError(useProjectStore.getState().error);
    }
  };

  return (
    <div className="map">
      <h3>Plan</h3>
      {roots.length === 0 && <p className="muted">No plan nodes yet.</p>}
      <ul className="plan-tree">
        {roots.map((root) => (
          <PlanBranch
            key={root.id}
            node={root}
            snapshot={snapshot}
            onEdit={(node) => setPlanForm(planToForm(node))}
          />
        ))}
      </ul>

      <section className="stack" aria-label="Plan node editor">
        <h4>{planForm.id ? `Edit ${planForm.label}` : 'Add plan node'}</h4>
        <Input
          label="Plan label"
          value={planForm.label}
          onChange={(e) => setPlanForm({ ...planForm, label: e.target.value })}
        />
        <div className="row">
          <Select
            label="Plan parent"
            value={planForm.parent}
            onChange={(value) => setPlanForm({ ...planForm, parent: String(value) })}
            placeholder="Series root (no parent)"
            options={snapshot.plans
              .filter((n) => n.id !== planForm.id)
              .map((n) => ({ value: n.id, label: n.label }))}
          />
          <Input
            label="Plan order"
            type="number"
            value={planForm.order}
            onChange={(e) => setPlanForm({ ...planForm, order: e.target.value })}
          />
          <Select
            label="Plan status"
            options={NODE_STATUS_OPTIONS}
            value={planForm.status}
            onChange={(value) => setPlanForm({ ...planForm, status: value as NodeStatus })}
          />
        </div>
        <div className="row">
          <Input
            label="Plan span from"
            value={planForm.from}
            onChange={(e) => setPlanForm({ ...planForm, from: e.target.value })}
            placeholder="1.1.0"
          />
          <Input
            label="Plan span until"
            value={planForm.until}
            onChange={(e) => setPlanForm({ ...planForm, until: e.target.value })}
            placeholder="blank = open-ended"
          />
        </div>
        <Textarea
          label="Plan summary"
          value={planForm.summary}
          onChange={(e) => setPlanForm({ ...planForm, summary: e.target.value })}
          rows={2}
        />
        <PlanLinkEditor
          snapshot={snapshot}
          selected={planForm.links}
          onChange={(links) => setPlanForm({ ...planForm, links })}
        />
        {planError && <p role="alert" className="error-line">{planError}</p>}
        <div className="row">
          <Button type="button" onClick={() => void savePlan()} disabled={mutating}>
            {planForm.id ? 'Save plan node' : 'Add plan node'}
          </Button>
          {planForm.id && (
            <Button type="button" variant="ghost" onClick={() => setPlanForm(EMPTY_PLAN)}>
              New plan node
            </Button>
          )}
        </div>
        <p className="muted">
          Manual planning first: nodes, parents, spans, summaries and explicit thread/fact links.
          Synopsising arrives with later services; validation stays in the backend.
        </p>
      </section>

      <section aria-label="Voice phases">
        <h4>Voice phases</h4>
        <ul className="phase-list">
          {snapshot.phases.map((phase) => {
            const entity = entities.find((e) => e.id === phase.entity);
            const range = phase.until
              ? `${phase.from.book}.${phase.from.chapter}.${phase.from.scene} → ${phase.until.book}.${phase.until.chapter}.${phase.until.scene}`
              : `${phase.from.book}.${phase.from.chapter}.${phase.from.scene} → current`;
            return (
              <li key={phase.id}>
                <strong>{phase.label}</strong>{' '}
                <span className="muted">
                  {entity ? entity.canonical : phase.entity} · {range}
                </span>
              </li>
            );
          })}
          {snapshot.phases.length === 0 && <li className="muted">No voice phases yet.</li>}
        </ul>
        <div className="stack">
          <Select
            label="Voice entity"
            value={phaseForm.entity}
            onChange={(value) => setPhaseForm({ ...phaseForm, entity: String(value) })}
            placeholder="Choose an entity"
            options={entities.map((e) => ({ value: e.id, label: e.canonical }))}
          />
          <Input
            label="Voice label"
            value={phaseForm.label}
            onChange={(e) => setPhaseForm({ ...phaseForm, label: e.target.value })}
            placeholder="as Duke"
          />
          <div className="row">
            <Input
              label="Voice from"
              value={phaseForm.from}
              onChange={(e) => setPhaseForm({ ...phaseForm, from: e.target.value })}
              placeholder="1.2.0"
            />
            <Input
              label="Voice until"
              value={phaseForm.until}
              onChange={(e) => setPhaseForm({ ...phaseForm, until: e.target.value })}
              placeholder="blank = current"
            />
          </div>
          <Input
            label="Voice style notes"
            value={phaseForm.style}
            onChange={(e) => setPhaseForm({ ...phaseForm, style: e.target.value })}
            placeholder="cold, formal"
          />
          <Checkbox
            label="Fill dialogue examples from prose later"
            checked={phaseForm.examplesFromProse}
            onChange={(e) => setPhaseForm({ ...phaseForm, examplesFromProse: e.target.checked })}
          />
          {phaseError && <p role="alert" className="error-line">{phaseError}</p>}
          <Button type="button" onClick={() => void savePhase()} disabled={mutating}>
            Add voice phase
          </Button>
        </div>
      </section>
      {storeError && <p role="alert" className="error-line">{storeError}</p>}
    </div>
  );
}
