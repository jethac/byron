import { describe, expect, it } from 'vitest';
import { byronPanels, defaultDockLayout, PANEL_IDS } from './registry';

describe('panel registry', () => {
  it('opens with a full-height writing desk in the main area and all panels reachable', () => {
    const root = defaultDockLayout.root;
    expect(root?.kind).toBe('split');
    if (!root || root.kind !== 'split') throw new Error('Missing main split');
    expect(root.axis).toBe('horizontal');
    expect(root.ratio).toBeGreaterThanOrEqual(0.65);
    expect(root.first.kind).toBe('tabs');
    if (root.first.kind !== 'tabs') throw new Error('Desk must use full height');
    expect(root.first.active).toBe(PANEL_IDS.desk);
    expect(root.first.panels).toContain(PANEL_IDS.desk);
    expect(root.second.kind).toBe('tabs');
    if (root.second.kind !== 'tabs') throw new Error('Missing reference tabs');
    expect([...root.first.panels, ...root.second.panels].sort()).toEqual(
      Object.values(PANEL_IDS).sort(),
    );
  });
  it('registers the seven stable jethaForge panel IDs', () => {
    expect(byronPanels().map((p) => p.id)).toEqual([
      'byron.desk',
      'byron.map',
      'byron.canon',
      'byron.ledger',
      'byron.queue',
      'byron.kits',
      'byron.providers',
    ]);
  });

  it('gives every panel a human title', () => {
    for (const panel of byronPanels()) {
      expect(panel.title.length).toBeGreaterThan(0);
    }
  });
});
