import { describe, expect, it } from 'vitest';
import { byronPanels } from './registry';

describe('panel registry', () => {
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
