/**
 * The seven stable jethaForge panel registrations. Panel IDs are part of the
 * app contract: saved layouts and native-window detach reference them, so
 * they never change.
 */
import type { DockLayout, DockPanel } from '@jethac/tools-frontend-stack/ui';
import { DeskPanel } from './DeskPanel';
import { MapPanel } from './MapPanel';
import { CanonPanel } from './CanonPanel';
import { LedgerPanel } from './LedgerPanel';
import { QueuePanel } from './QueuePanel';
import { KitsPanel } from './KitsPanel';
import { ProvidersPanel } from './ProvidersPanel';

export const PANEL_IDS = {
  desk: 'byron.desk',
  map: 'byron.map',
  canon: 'byron.canon',
  ledger: 'byron.ledger',
  queue: 'byron.queue',
  kits: 'byron.kits',
  providers: 'byron.providers',
} as const;

export function byronPanels(): DockPanel[] {
  return [
    { id: PANEL_IDS.desk, title: 'Desk', minWidth: 380, content: <DeskPanel /> },
    { id: PANEL_IDS.map, title: 'Map', minWidth: 280, content: <MapPanel /> },
    { id: PANEL_IDS.canon, title: 'Canon', minWidth: 320, content: <CanonPanel /> },
    { id: PANEL_IDS.ledger, title: 'Ledger', minWidth: 280, content: <LedgerPanel /> },
    { id: PANEL_IDS.queue, title: 'Queue', minWidth: 280, content: <QueuePanel /> },
    { id: PANEL_IDS.kits, title: 'Kits', minWidth: 240, content: <KitsPanel /> },
    { id: PANEL_IDS.providers, title: 'Providers', minWidth: 240, content: <ProvidersPanel /> },
  ];
}

export const defaultDockLayout: DockLayout = {
  version: 1,
  root: {
    kind: 'split',
    id: 'byron-main-split',
    axis: 'horizontal',
    ratio: 0.22,
    first: {
      kind: 'split',
      id: 'byron-left-split',
      axis: 'vertical',
      ratio: 0.6,
      first: { kind: 'tabs', id: 'byron-desk-tabs', panels: [PANEL_IDS.desk], active: PANEL_IDS.desk },
      second: { kind: 'tabs', id: 'byron-ledger-tabs', panels: [PANEL_IDS.ledger], active: PANEL_IDS.ledger },
    },
    second: {
      kind: 'tabs',
      id: 'byron-work-tabs',
      panels: [PANEL_IDS.canon, PANEL_IDS.map, PANEL_IDS.queue, PANEL_IDS.kits, PANEL_IDS.providers],
      active: PANEL_IDS.canon,
    },
  },
  floating: [],
};
