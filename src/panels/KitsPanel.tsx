/**
 * Kits: durable interchange workbench. Scoped export (Author archive,
 * Reader, Translator) via byron-formats, atomic kit/manuscript import with
 * snapshot refresh, Markdown/HTML/DOCX publish, by-id kit diff, and local
 * checkpoints (CheckpointHistory).
 *
 * Every file-producing operation runs behind the confirmed-save guard
 * (ensureSaved): the backend-confirmed project/scene context must match the
 * one the guard was entered with and the draft must equal the saved text,
 * so exports, publishes and checkpoints never silently capture stale or
 * newer-than-saved prose; imports hydrate the authoritative snapshot and
 * re-sync the clean editor so a later save can never revert imported prose.
 */
import { useMemo, useState } from 'react';
import { Button, Input, Select } from '@jethac/tools-frontend-stack/ui';
import { useProjectStore } from '../stores/projectStore';
import { getApi } from '../stores/apiHolder';
import { tauriFolderPicker, type FolderPicker } from '../lib/dialogs';
import { ensureSaved, resyncEditorAfterImport } from '../lib/editorFlow';
import { CheckpointHistory } from './CheckpointHistory';
import type { KitScope } from '@contract/kits';

const SCOPE_OPTIONS: { value: KitScope; label: string }[] = [
  { value: 'author', label: 'Author archive' },
  { value: 'reader', label: 'Reader kit' },
  { value: 'translator', label: 'Translator kit' },
];

/** Comma-separated summary of an import report; empty reports say so. */
function importSummary(report: ImportSummaryReport): string {
  const parts = [
    ['entities', report.entities],
    ['aliases', report.aliases],
    ['facts', report.facts],
    ['threads', report.threads],
    ['markers', report.markers],
    ['scenes', report.scenes],
    ['plan nodes', report.nodes],
    ['voice phases', report.phases],
    ['notebook entries', report.notebook],
    ['review proposals', report.proposals],
  ] as const;
  const applied = parts.filter(([, n]) => n > 0).map(([name, n]) => `${n} ${name}`);
  return applied.length > 0 ? `Imported ${applied.join(', ')}.` : 'Imported nothing new.';
}

type ImportSummaryReport = {
  entities: number;
  aliases: number;
  facts: number;
  threads: number;
  markers: number;
  scenes: number;
  nodes: number;
  phases: number;
  notebook: number;
  proposals: number;
};

function PathField({
  label,
  value,
  onChange,
  placeholder,
  picker,
}: {
  label: string;
  value: string;
  onChange: (value: string) => void;
  placeholder?: string;
  picker: FolderPicker | null;
}) {
  return (
    <div className="stack">
      <Input label={label} value={value} onChange={(e) => onChange(e.target.value)} placeholder={placeholder} />
      {picker && (
        <Button
          type="button"
          variant="ghost"
          onClick={() => {
            void picker().then((folder) => {
              if (folder) onChange(folder);
            });
          }}
        >
          Browse…
        </Button>
      )}
    </div>
  );
}

export function KitsPanel() {
  const snapshot = useProjectStore((s) => s.snapshot);
  const storeError = useProjectStore((s) => s.error);
  const importKit = useProjectStore((s) => s.importKit);
  const importManuscript = useProjectStore((s) => s.importManuscript);
  const picker = useMemo(() => tauriFolderPicker(), []);

  const [scope, setScope] = useState<KitScope>('author');
  const [exportUpto, setExportUpto] = useState('');
  const [exportOut, setExportOut] = useState('');
  const [kitFolder, setKitFolder] = useState('');
  const [manuscriptFolder, setManuscriptFolder] = useState('');
  const [publishOut, setPublishOut] = useState('');
  const [publishFormat, setPublishFormat] = useState<'markdown' | 'html' | 'docx'>('markdown');
  const [diffA, setDiffA] = useState('');
  const [diffB, setDiffB] = useState('');
  const [busy, setBusy] = useState(false);
  const [notice, setNotice] = useState<string | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [diffEntries, setDiffEntries] = useState<{ table: string; id: string; change: string }[] | null>(null);

  /** File-producing operations work on the saved state; never stale prose. */
  const withSavedProse = async (run: () => Promise<void>) => {
    setBusy(true);
    setError(null);
    setNotice(null);
    try {
      const ensured = await ensureSaved();
      if (!ensured.ok) {
        // The save failed, or a newer draft / a project or scene switch
        // outlived the awaited save: abort with the guard's visible retry
        // message and keep the draft exactly as the author left it.
        setError(ensured.reason);
        return;
      }
      await run();
    } catch (e) {
      setError(e instanceof Error ? e.message : String(e));
    } finally {
      setBusy(false);
    }
  };

  const runExport = () =>
    void withSavedProse(async () => {
      const report = await getApi().exportKit(scope, exportUpto.trim() || null, exportOut);
      setNotice(`Exported ${report.scope} kit to ${report.path}.`);
    });

  const runImportKit = () =>
    void withSavedProse(async () => {
      const result = await importKit(kitFolder);
      if (!result) {
        setError(useProjectStore.getState().error ?? 'Import failed.');
        return;
      }
      resyncEditorAfterImport();
      setNotice(importSummary(result.report));
    });

  const runImportManuscript = () =>
    void withSavedProse(async () => {
      const result = await importManuscript(manuscriptFolder);
      if (!result) {
        setError(useProjectStore.getState().error ?? 'Import failed.');
        return;
      }
      resyncEditorAfterImport();
      setNotice(importSummary(result.report));
    });

  const runPublish = () =>
    void withSavedProse(async () => {
      const api = getApi();
      const report =
        publishFormat === 'markdown'
          ? await api.publishMarkdown(publishOut)
          : publishFormat === 'html'
            ? await api.publishHtml(publishOut)
            : await api.publishDocx(publishOut);
      const label =
        publishFormat === 'markdown' ? 'Markdown' : publishFormat === 'html' ? 'HTML' : 'DOCX';
      setNotice(`Published ${label} to ${report.path}.`);
    });

  const runDiff = () =>
    void withSavedProse(async () => {
      const entries = await getApi().diffKits(diffA, diffB);
      setDiffEntries(entries);
    });

  const errorText = error ?? storeError;

  return (
    <div className="kits stack">
      <h3>Kits</h3>
      {snapshot?.project.kind === 'fix_it' && (
        <p className="muted">
          This is a fix_it fork of {snapshot.project.source_path ?? 'a source project'}; kits export
          from this fork.
        </p>
      )}
      {errorText && (
        <p role="alert" className="error-line">
          {errorText}
        </p>
      )}
      {notice && <p className="notice-line">{notice}</p>}

      <section className="stack" aria-label="Export">
        <h4>Export kit</h4>
        <Select
          label="Kit scope"
          options={SCOPE_OPTIONS}
          value={scope}
          onChange={(value) => setScope(value as KitScope)}
        />
        {scope !== 'author' && (
          <Input
            label="Kit bound (b.c.s[.p])"
            value={exportUpto}
            onChange={(e) => setExportUpto(e.target.value)}
            placeholder="2 = whole chapter 2 · 1.2.3 = before scene · 1.2.3.4 = through paragraph"
          />
        )}
        <PathField
          label="Export destination"
          value={exportOut}
          onChange={setExportOut}
          placeholder="/home/writer/kits/reader"
          picker={picker}
        />
        <Button type="button" variant="primary" disabled={busy} onClick={runExport}>
          Export kit
        </Button>
      </section>

      <section className="stack" aria-label="Import">
        <h4>Import</h4>
        <PathField
          label="Kit folder"
          value={kitFolder}
          onChange={setKitFolder}
          placeholder="/home/writer/kits/author-archive"
          picker={picker}
        />
        <Button type="button" variant="primary" disabled={busy} onClick={runImportKit}>
          Import kit
        </Button>
        <PathField
          label="Manuscript folder"
          value={manuscriptFolder}
          onChange={setManuscriptFolder}
          placeholder="/home/writer/manuscript"
          picker={picker}
        />
        <Button type="button" variant="primary" disabled={busy} onClick={runImportManuscript}>
          Import manuscript
        </Button>
        <p className="muted">
          Imports apply atomically: a rejected import leaves the project verbatim. Existing
          scenes at the same position are only updated by the same scene id.
        </p>
      </section>

      <section className="stack" aria-label="Publish">
        <h4>Publish</h4>
        <Select
          label="Publish format"
          options={[
            { value: 'markdown', label: 'Markdown (lossless manuscript folder)' },
            { value: 'html', label: 'HTML (manuscript.html)' },
            { value: 'docx', label: 'DOCX (manuscript.docx)' },
          ]}
          value={publishFormat}
          onChange={(value) => setPublishFormat(value as 'markdown' | 'html' | 'docx')}
        />
        <PathField
          label="Publish destination"
          value={publishOut}
          onChange={setPublishOut}
          placeholder="/home/writer/published"
          picker={picker}
        />
        <Button type="button" variant="primary" disabled={busy} onClick={runPublish}>
          Publish
        </Button>
        <p className="muted">
          Publishes the Author-scope manuscript into a fresh directory; existing non-empty
          directories are never overwritten. Markdown stays byte-exact; HTML/DOCX render
          paragraphs and line breaks without interpreting markup.
        </p>
      </section>

      <section className="stack" aria-label="Kit diff">
        <h4>Kit diff</h4>
        <PathField label="Kit A" value={diffA} onChange={setDiffA} picker={picker} />
        <PathField label="Kit B" value={diffB} onChange={setDiffB} picker={picker} />
        <Button type="button" variant="primary" disabled={busy} onClick={runDiff}>
          Diff kits
        </Button>
        {diffEntries !== null &&
          (diffEntries.length === 0 ? (
            <p className="muted">No differences.</p>
          ) : (
            <pre className="diff-view">
              {diffEntries.map((e) => `${e.change} ${e.table} ${e.id}`).join('\n')}
            </pre>
          ))}
      </section>

      <CheckpointHistory />
    </div>
  );
}
