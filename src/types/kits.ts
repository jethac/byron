/**
 * Wire contract for the desktop kit/export/checkpoint commands (Tauri thin
 * wrappers over byron-formats and byron-git; interface agreed in
 * coordination issue #21). These commands return reports rather than the
 * #92 project snapshot; import operations carry both.
 */

export type KitScope = 'author' | 'reader' | 'translator';

/** `export_kit` result: where the kit was written and for which scope. */
export interface ExportReport {
  path: string;
  scope: string;
}

/** Row counts applied by an import; mirrors byron_formats::ImportReport. */
export interface ImportReportWire {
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
}

/** `import_kit` / `import_manuscript` result with the fresh snapshot. */
export interface ImportResult {
  report: ImportReportWire;
  snapshot: import('./snapshot').ProjectSnapshot;
}

/** `publish_markdown` result. */
export interface PublishReport {
  path: string;
}

/** One by-id kit difference; `change` is `+`, `-` or `~` (format_diff). */
export interface KitDiffEntry {
  table: string;
  id: string;
  change: '+' | '-' | '~';
}

/** `checkpoint_project` result. */
export interface CheckpointReport {
  id: string;
  archive_path: string;
  manuscript_path: string;
}

/** One recorded checkpoint (byron_git::Checkpoint). */
export interface Checkpoint {
  id: string;
  message: string;
  timestamp: number;
}
