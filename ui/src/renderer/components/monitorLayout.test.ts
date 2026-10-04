import { describe, expect, it } from 'vitest';
import { labelCentre, monitorPanels, PANEL_INSET } from './monitorLayout';

// A 2560×1440 main display, 1920×1080 to its right; block 4480×1440 at (100, 50).
const mainPlusSide = [
  { x: 0, y: 0, width: 2560, height: 1440 },
  { x: 2560, y: 0, width: 1920, height: 1080 },
];

describe('monitor panels (ADR 0043)', () => {
  it('draws one panel per monitor, placed within the block', () => {
    const panels = monitorPanels(100, 50, 4480, 1440, mainPlusSide);
    expect(panels).toHaveLength(2);
    expect(panels[1]).toMatchObject({ x: 100 + 2560 + PANEL_INSET / 2, y: 50 + PANEL_INSET / 2, label: '1920×1080' });
    // The corner below the shorter monitor stays uncovered.
    expect(panels[1].y + panels[1].height).toBeLessThan(50 + 1440 - PANEL_INSET);
  });

  it('a single monitor needs no panels', () => {
    expect(monitorPanels(0, 0, 1440, 900, [{ x: 0, y: 0, width: 1440, height: 900 }])).toEqual([]);
    expect(monitorPanels(0, 0, 1440, 900, [])).toEqual([]);
  });

  it('monitors that do not fit the block are not drawn', () => {
    expect(monitorPanels(0, 0, 3000, 1440, mainPlusSide)).toEqual([]);
  });

  it('the name goes on the largest monitor', () => {
    const panels = monitorPanels(0, 0, 4480, 1440, mainPlusSide);
    expect(labelCentre(0, 0, 4480, 1440, panels)).toEqual({ cx: 1280, cy: 720 });
    expect(labelCentre(0, 0, 100, 50, [])).toEqual({ cx: 50, cy: 25 });
  });
});
