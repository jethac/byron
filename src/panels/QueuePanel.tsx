/**
 * Queue: continuity findings waiting for a decision, plus the pending
 * review proposals. Findings come from check_series; proposals are
 * author-only review items (marker reattachments, and translator-return
 * notes in their own dedicated section below). Nothing is auto-applied:
 * reattaching is an explicit mark_selection with the author's new
 * selection, rejecting archives the item without discarding its note, and
 * translator notes are resolved/rejected explicitly in their section.
 */
import { useRef, useState } from 'react';
import { Button, Select, Textarea } from '@jethac/tools-frontend-stack/ui';
import { useProjectStore } from '../stores/projectStore';
import { getApi } from '../stores/apiHolder';
import { sortScenesByPosition } from '../lib/canon';
import { factLabel, threadLabel } from '../lib/planContext';
import { TranslatorReturnPanel } from './TranslatorReturnPanel';
import type { Finding, MarkerKind, ReviewProposal } from '@contract/snapshot';

/**
 * Reattach link select values are tagged so no valid thread/fact id can
 * collide with a control (#100 review M3): '' keeps the original link,
 * REMOVE_LINK clears it, and `link:<id>` selects the link with that exact
 * id — an id itself is never a control value, and any unrecognised value
 * degrades to keep rather than accidentally clearing or replacing.
 */
export const REMOVE_LINK = 'clear';
const LINK_PREFIX = 'link:';

/** The select value that chooses the link with exactly `id`. */
export function linkSelectValue(id: string): string {
  return LINK_PREFIX + id;
}

function findingLine(finding: Finding): string {
  const at = finding.position
    ? ` (at ${finding.position.book}.${finding.position.chapter}.${finding.position.scene})`
    : '';
  return `${finding.message}${at}`;
}

interface ReanchorPayload {
  marker?: { kind?: MarkerKind; note?: string; thread?: string | null; fact?: string | null };
  selected_text?: string;
  scene_id?: string | null;
  reason?: string;
}

function readReanchor(proposal: ReviewProposal): ReanchorPayload {
  return proposal.payload as ReanchorPayload;
}

/**
 * Maps the reattach link select to the wire fields (#100): the empty value
 * keeps the original link, REMOVE_LINK clears it, and a tagged link value
 * replaces it with the exact decoded id.
 */
function linkFields(choice: string): { thread?: string | null; clear_thread?: boolean } {
  if (choice === REMOVE_LINK) return { thread: null, clear_thread: true };
  if (choice.startsWith(LINK_PREFIX)) return { thread: choice.slice(LINK_PREFIX.length) };
  return {};
}

function factLinkFields(choice: string): { fact?: string | null; clear_fact?: boolean } {
  if (choice === REMOVE_LINK) return { fact: null, clear_fact: true };
  if (choice.startsWith(LINK_PREFIX)) return { fact: choice.slice(LINK_PREFIX.length) };
  return {};
}

function ReattachControl({ proposal }: { proposal: ReviewProposal }) {
  const snapshot = useProjectStore((s) => s.snapshot);
  const apply = useProjectStore((s) => s.apply);
  const scenes = snapshot ? sortScenesByPosition(snapshot) : [];
  const payload = readReanchor(proposal);
  const fallbackScene = payload.scene_id && scenes.some((s) => s.id === payload.scene_id)
    ? payload.scene_id
    : (scenes[0]?.id ?? '');
  const [sceneId, setSceneId] = useState(fallbackScene);
  const [threadChoice, setThreadChoice] = useState('');
  const [factChoice, setFactChoice] = useState('');
  const [error, setError] = useState<string | null>(null);
  const editorRef = useRef<HTMLTextAreaElement | null>(null);
  const scene = scenes.find((s) => s.id === sceneId) ?? null;
  const originalThread = payload.marker?.thread ?? null;
  const originalFact = payload.marker?.fact ?? null;

  const reattach = async () => {
    setError(null);
    const editor = editorRef.current;
    if (!scene || !editor) return;
    const start = editor.selectionStart;
    const end = editor.selectionEnd;
    if (end <= start) {
      setError('Select the new prose for this marker first.');
      return;
    }
    const ok = await apply(() =>
      getApi().markSelection({
        scene_id: scene.id,
        start,
        end,
        kind: payload.marker?.kind ?? 'note',
        note: '',
        thread: null,
        fact: null,
        proposal_id: proposal.id,
        ...linkFields(threadChoice),
        ...factLinkFields(factChoice),
      }),
    );
    if (!ok) setError(useProjectStore.getState().error);
  };

  return (
    <div className="stack reattach">
      <Select
        label="Reattach in scene"
        value={sceneId}
        onChange={(value) => setSceneId(String(value))}
        options={scenes.map((s) => ({
          value: s.id,
          label: `Chapter ${s.position.chapter}, scene ${s.position.scene} — ${s.title}`,
        }))}
      />
      {scene && (
        <Textarea
          aria-label="Reattach selection"
          ref={editorRef}
          value={scene.text}
          readOnly
          rows={4}
          fullWidth
        />
      )}
      {error && <p role="alert" className="error-line">{error}</p>}
      <Button type="button" onClick={() => void reattach()}>
        Reattach to selection
      </Button>
      {snapshot && (
        <div className="stack">
          <p className="muted" data-testid="reattach-links">
            {originalThread && <span>Linked to thread: {threadLabel(snapshot, originalThread)}. </span>}
            {originalFact && <span>Linked to fact: {factLabel(snapshot, originalFact)}.</span>}
            {!originalThread && !originalFact && <span>This marker has no links.</span>}
          </p>
          <Select
            label="Reattach thread link"
            value={threadChoice}
            onChange={(value) => setThreadChoice(String(value))}
            options={[
              {
                value: '',
                label: originalThread
                  ? `Keep original link: ${threadLabel(snapshot, originalThread)}`
                  : 'No thread link',
              },
              ...snapshot.threads.map((t) => ({
                value: linkSelectValue(t.id),
                label: threadLabel(snapshot, t.id),
              })),
              ...(originalThread ? [{ value: REMOVE_LINK, label: 'Remove link' }] : []),
            ]}
          />
          <Select
            label="Reattach fact link"
            value={factChoice}
            onChange={(value) => setFactChoice(String(value))}
            options={[
              {
                value: '',
                label: originalFact
                  ? `Keep original link: ${factLabel(snapshot, originalFact)}`
                  : 'No fact link',
              },
              ...snapshot.facts.map((f) => ({
                value: linkSelectValue(f.id),
                label: factLabel(snapshot, f.id),
              })),
              ...(originalFact ? [{ value: REMOVE_LINK, label: 'Remove link' }] : []),
            ]}
          />
          <p className="muted">
            Links are kept unless you explicitly choose another thread/fact or remove a link.
          </p>
        </div>
      )}
      <p className="muted">
        Select prose in the scene text above, then reattach. The marker's note is preserved; the
        new selection is exactly what you highlight.
      </p>
    </div>
  );
}

function ProposalRow({ proposal }: { proposal: ReviewProposal }) {
  const apply = useProjectStore((s) => s.apply);
  const [error, setError] = useState<string | null>(null);

  if (proposal.kind !== 'marker_reanchor') {
    return (
      <li>
        <span className="muted">{proposal.kind}</span>{' '}
        <code>{JSON.stringify(proposal.payload)}</code>
      </li>
    );
  }
  const payload = readReanchor(proposal);
  const selected = payload.selected_text ?? '';
  const note = payload.marker?.note ?? '';

  const reject = async () => {
    setError(null);
    const ok = await apply(() => getApi().rejectProposal(proposal.id));
    if (!ok) setError(useProjectStore.getState().error);
  };

  return (
    <li className="proposal">
      <div>
        <span className="fact-note">“{selected}”</span>
        {note && <span className="muted"> — note: {note}</span>}
        {payload.reason && <p className="muted">{payload.reason}</p>}
        {error && <p role="alert" className="error-line">{error}</p>}
      </div>
      <div className="row">
        <Button type="button" onClick={() => void reject()}>
          Reject
        </Button>
      </div>
      <ReattachControl proposal={proposal} />
    </li>
  );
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

      <section aria-label="Pending review">
        <h4>Pending review</h4>
        {snapshot.proposals.length === 0 && <p className="muted">Nothing pending review.</p>}
        <ul className="proposal-list">
          {snapshot.proposals
            .filter((proposal) => proposal.kind !== 'translator_note')
            .map((proposal) => (
              <ProposalRow key={proposal.id} proposal={proposal} />
            ))}
        </ul>
      </section>

      <TranslatorReturnPanel />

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
