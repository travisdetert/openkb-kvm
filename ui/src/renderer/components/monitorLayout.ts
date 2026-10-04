// Where to draw a machine's monitors inside its screen block (ADR 0043). Pure; tested.
import type { MonitorRect } from '../types';

export interface MonitorPanel {
  x: number;
  y: number;
  width: number;
  height: number;
  label: string;
}

/** Gap between a panel and the block's edge / its neighbour, in screen points. */
export const PANEL_INSET = 28;

/**
 * Panels for a block at (x, y) of size w×h whose machine reports `monitors`
 * (relative to the block). Nothing for a single monitor — the block already is
 * the monitor — or for monitors that do not fit the block.
 */
export function monitorPanels(x: number, y: number, w: number, h: number, monitors: MonitorRect[]): MonitorPanel[] {
  if (monitors.length < 2) return [];
  const fits = monitors.every((m) => m.x >= 0 && m.y >= 0 && m.x + m.width <= w && m.y + m.height <= h);
  if (!fits) return [];
  return monitors.map((m) => ({
    x: x + m.x + PANEL_INSET / 2,
    y: y + m.y + PANEL_INSET / 2,
    width: Math.max(0, m.width - PANEL_INSET),
    height: Math.max(0, m.height - PANEL_INSET),
    label: `${m.width}×${m.height}`,
  }));
}

/** Where the block's name goes: the centre of its largest panel, or the block's centre. */
export function labelCentre(x: number, y: number, w: number, h: number, panels: MonitorPanel[]): { cx: number; cy: number } {
  if (panels.length === 0) return { cx: x + w / 2, cy: y + h / 2 };
  const largest = panels.reduce((a, b) => (b.width * b.height > a.width * a.height ? b : a));
  return { cx: largest.x + largest.width / 2, cy: largest.y + largest.height / 2 };
}
