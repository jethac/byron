/**
 * Translator-return review (#98), embedded in the Queue panel: file import
 * behind the confirmed-save guard, and the typed note list with derived
 * target statuses (verified / unverified / edited / missing) plus explicit
 * resolve/reject decisions. Notes are kept distinct from findings, marker
 * reanchors and divergence decisions; decided notes stay visible as
 * history. Imports/decisions never change the manuscript or canon, and a
 * failed operation keeps the author's typed path and draft untouched.
 */
import { useEffect, useMemo, useState } from "react";
import { Button, Input } from "@jethac/tools-frontend-stack/ui";
import { open as tauriOpen } from "@tauri-apps/plugin-dialog";
import { useProjectStore } from "../stores/projectStore";
import { useTranslatorReturnStore } from "../stores/translatorReturnStore";
import { isTauriAvailable } from "../lib/ipc";
import { ensureSaved, resyncEditorAfterImport } from "../lib/editorFlow";
import type {
  TranslatorNoteView,
  TranslatorTargetStatus,
} from "../lib/translatorReturnApi";

/** Native JSONL file picker; null outside a Tauri window (typed paths only). */
function tauriReturnsFilePicker(): (() => Promise<string | null>) | null {
  if (!isTauriAvailable()) return null;
  return async () => {
    const selection = await tauriOpen({
      directory: false,
      multiple: false,
      title: "Choose a translator-returns JSONL file",
      filters: [{ name: "Translator returns", extensions: ["jsonl"] }],
    });
    return typeof selection === "string" ? selection : null;
  };
}

const STATUS_LABELS: Record<TranslatorTargetStatus, string> = {
  verified: "target verified",
  unverified: "target unverified (no evidence supplied)",
  edited: "target edited since export",
  missing: "target missing — original target preserved",
};

const DECISION_LABELS: Record<string, string> = {
  accepted: "resolved",
  rejected: "rejected",
  edited: "edited",
  stale: "stale",
};

function statusBadge(status: TranslatorTargetStatus) {
  return (
    <span className="muted" data-target-status={status}>
      {STATUS_LABELS[status]}
    </span>
  );
}

function NoteRow({
  note,
  working,
  onDecide,
}: {
  note: TranslatorNoteView;
  working: boolean;
  onDecide: (id: string, decision: "resolve" | "reject") => void;
}) {
  const { record, decision, target_status: status } = note;
  const source =
    record.source && typeof record.source === "object" ? record.source : null;
  const sourceLine = source
    ? Object.entries(source)
        .filter(
          ([, value]) => typeof value === "string" || typeof value === "number",
        )
        .map(([key, value]) => `${key}: ${value}`)
        .join(" · ")
    : "";
  return (
    <li
      className="translator-note"
      data-note-id={record.note_id}
      data-decision={decision ?? "pending"}
    >
      <div>
        <p
          className="fact-note"
          style={{ whiteSpace: "pre-wrap", overflowWrap: "anywhere" }}
        >
          {record.note}
        </p>
        <span className="muted">
          — {record.target_kind} <code>{record.target_id}</code>
        </span>{" "}
        {statusBadge(status)}
        {decision && (
          <span className="muted">
            {" "}
            · decision: {DECISION_LABELS[decision] ?? decision}
          </span>
        )}
        {sourceLine && <p className="muted">{sourceLine}</p>}
      </div>
      {!decision && (
        <div className="row">
          <Button
            type="button"
            disabled={working}
            onClick={() => onDecide(note.proposal_id, "resolve")}
          >
            Resolve {record.note_id}
          </Button>
          <Button
            type="button"
            variant="ghost"
            disabled={working}
            onClick={() => onDecide(note.proposal_id, "reject")}
          >
            Reject {record.note_id}
          </Button>
        </div>
      )}
    </li>
  );
}

export function TranslatorReturnPanel() {
  const snapshot = useProjectStore((s) => s.snapshot);
  const project = snapshot?.project ?? null;
  const notes = useTranslatorReturnStore((s) => s.notes);
  const status = useTranslatorReturnStore((s) => s.status);
  const storeError = useTranslatorReturnStore((s) => s.error);
  const working = useTranslatorReturnStore((s) => s.working);
  const lastReport = useTranslatorReturnStore((s) => s.lastReport);
  const refresh = useTranslatorReturnStore((s) => s.refresh);
  const importNotes = useTranslatorReturnStore((s) => s.importNotes);
  const decide = useTranslatorReturnStore((s) => s.decide);
  const clear = useTranslatorReturnStore((s) => s.clear);

  const picker = useMemo(() => tauriReturnsFilePicker(), []);
  const [filePath, setFilePath] = useState("");
  const [busy, setBusy] = useState(false);
  const [localError, setLocalError] = useState<string | null>(null);

  const projectPath = project?.path;
  // The typed list belongs to the open project: drop it when the project
  // changes or the panel unmounts, so a delayed response can never revive it.
  useEffect(() => {
    return () => clear();
  }, [projectPath, clear]);

  // Manual canon changes make the derived statuses outdated: re-read them
  // against the current facts (only from an already-ready state, so a
  // missing list never turns fact edits into repeated error alerts).
  const factsSignature = snapshot ? JSON.stringify(snapshot.facts) : "";
  useEffect(() => {
    if (projectPath && status === "ready" && !working) {
      void refresh();
    }
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [factsSignature]);

  // Initial load for a freshly opened project.
  useEffect(() => {
    if (projectPath) void refresh();
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [projectPath]);

  if (!project) {
    return <p className="muted">Open a project to see translator returns.</p>;
  }

  const pending = (notes ?? []).filter((n) => n.decision === null);
  const decided = (notes ?? []).filter((n) => n.decision !== null);

  const runImport = () => {
    setLocalError(null);
    // The origin is captured BEFORE the confirmed-save await; a project or
    // scene switch outliving the save aborts with the visible retry reason.
    const originPath = useProjectStore.getState().project?.path ?? null;
    if (!originPath) {
      setLocalError("Open a project before importing translator notes.");
      return;
    }
    const trimmed = filePath.trim();
    if (!trimmed) {
      setLocalError(
        "Choose or type the translator-returns JSONL file to import.",
      );
      return;
    }
    void (async () => {
      setBusy(true);
      try {
        const ensured = await ensureSaved();
        if (!ensured.ok) {
          setLocalError(ensured.reason);
          return;
        }
        if ((useProjectStore.getState().project?.path ?? null) !== originPath) {
          setLocalError(
            "The project changed while saving. Reopen the project, then retry the import.",
          );
          return;
        }
        const result = await importNotes(trimmed);
        if (result) {
          resyncEditorAfterImport();
          setFilePath("");
        }
      } catch (error) {
        setLocalError(error instanceof Error ? error.message : String(error));
      } finally {
        setBusy(false);
      }
    })();
  };

  const onDecide = (id: string, decision: "resolve" | "reject") => {
    // A successful decision is a completed review action: an older local
    // error (e.g. a failed import) must not keep alarming the author.
    void decide(id, decision).then((ok) => {
      if (ok) setLocalError(null);
    });
  };

  const errorText = localError ?? storeError;

  return (
    <section
      className="translator-returns stack"
      aria-label="Translator returns"
    >
      <h4>Translator returns</h4>
      <p className="muted">
        Import the notes a translator returned with their kit. Notes stay
        exactly as written, keep their original target, and are decided here —
        resolving or rejecting never changes the manuscript or canon.
      </p>
      {errorText && (
        <p role="alert" className="error-line">
          {errorText}
        </p>
      )}
      {lastReport && (
        <p className="notice-line">
          Imported {lastReport.imported} new note
          {lastReport.imported === 1 ? "" : "s"}; {lastReport.duplicates}{" "}
          duplicate{lastReport.duplicates === 1 ? "" : "s"} skipped of{" "}
          {lastReport.total} in the file.
        </p>
      )}

      <div className="stack">
        <Input
          label="Returns file"
          value={filePath}
          onChange={(e) => setFilePath(e.target.value)}
          placeholder="/home/writer/translator-returns.jsonl"
        />
        {picker && (
          <Button
            type="button"
            variant="ghost"
            disabled={busy || working}
            onClick={() => {
              void picker().then((file) => {
                if (file) setFilePath(file);
              });
            }}
          >
            Browse…
          </Button>
        )}
        <Button
          type="button"
          variant="primary"
          disabled={busy || working}
          onClick={runImport}
        >
          Import notes
        </Button>
        <Button
          type="button"
          variant="ghost"
          disabled={working || status === "loading"}
          onClick={() => void refresh()}
        >
          Refresh statuses
        </Button>
      </div>

      <div className="stack">
        <h5>Pending notes ({pending.length})</h5>
        {status === "loading" && notes === null && (
          <p className="muted">Loading notes…</p>
        )}
        {pending.length === 0 && status === "ready" && (
          <p className="muted">No translator notes waiting for review.</p>
        )}
        <ul className="translator-note-list">
          {pending.map((note) => (
            <NoteRow
              key={note.proposal_id}
              note={note}
              working={working}
              onDecide={onDecide}
            />
          ))}
        </ul>
      </div>

      {decided.length > 0 && (
        <div className="stack">
          <h5>Decided notes ({decided.length})</h5>
          <ul className="translator-note-list">
            {decided.map((note) => (
              <NoteRow
                key={note.proposal_id}
                note={note}
                working={working}
                onDecide={onDecide}
              />
            ))}
          </ul>
        </div>
      )}
    </section>
  );
}
