/**
 * Kits: exports at a Translator scope. Export operations are
 * backend-pending in byron-formats; nothing here is fabricated.
 */
import { useProjectStore } from '../stores/projectStore';

export function KitsPanel() {
  const snapshot = useProjectStore((s) => s.snapshot);
  return (
    <div className="kits">
      <h3>Kits</h3>
      {snapshot?.project.kind === 'fix_it' && (
        <p className="muted">
          This is a fix_it fork of {snapshot.project.source_path ?? 'a source project'}; kits export
          from the source series.
        </p>
      )}
      <p className="muted">
        Kit exports are pending the formats backend (Translator-scope export with redaction). Once
        it lands, exports, their scopes and diffs between them will appear here.
      </p>
    </div>
  );
}
