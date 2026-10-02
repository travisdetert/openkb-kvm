// Where a cue lands, as handed from the main app to the X11 overlay helper
// (ADR 0030). Pure — no Electron, no Node — so it is tested on its own.

export type CueKind = 'arrive' | 'locate';

/** One cue, as sent to the helper. Pure data; tested. */
export interface Cue {
  kind: CueKind;
  /** Index into the displays ordered by position, and where on it (0..1). */
  display: number;
  fx: number | null;
  fy: number | null;
}

type Rect = { x: number; y: number; width: number; height: number };

/** Displays in a stable order both processes agree on: by x, then y. */
export function ordered<T extends { bounds: Rect }>(displays: T[]): T[] {
  return [...displays].sort((a, b) => a.bounds.x - b.bounds.x || a.bounds.y - b.bounds.y);
}

/** A point in this process's coordinates → a cue the helper can place. Pure; tested. */
export function cueFor(kind: CueKind, at: [number, number] | null, displays: Rect[]): Cue {
  if (!at || displays.length === 0) return { kind, display: 0, fx: null, fy: null };
  const [x, y] = at;
  let index = displays.findIndex((d) => x >= d.x && x < d.x + d.width && y >= d.y && y < d.y + d.height);
  if (index < 0) index = 0;
  const d = displays[index];
  return { kind, display: index, fx: (x - d.x) / d.width, fy: (y - d.y) / d.height };
}

/** The point a cue means in the helper's own coordinates. Pure; tested. */
export function pointFor(cue: Cue, displays: Rect[]): [number, number] | null {
  if (cue.fx === null || cue.fy === null || displays.length === 0) return null;
  const d = displays[Math.min(Math.max(cue.display, 0), displays.length - 1)];
  const clamp = (v: number) => Math.min(Math.max(v, 0), 1);
  return [Math.round(d.x + clamp(cue.fx) * d.width), Math.round(d.y + clamp(cue.fy) * d.height)];
}

