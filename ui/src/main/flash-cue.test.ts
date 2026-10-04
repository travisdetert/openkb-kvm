import { describe, expect, it } from 'vitest';

import { cueFor, ordered, pointFor } from './flash-cue';

// A laptop at 1440x900 logical under Wayland; XWayland sees the same display
// scaled by 2 (2880x1800).
const wayland = [{ x: 0, y: 0, width: 1440, height: 900 }];
const xwayland = [{ x: 0, y: 0, width: 2880, height: 1800 }];

describe('cues handed to the X11 helper', () => {
  it('land on the same spot whatever each process calls coordinates', () => {
    const cue = cueFor('arrive', [400, 6], wayland);
    expect(pointFor(cue, xwayland)).toEqual([800, 12]);
    expect(pointFor(cue, wayland)).toEqual([400, 6]);
  });

  it('pick the display the point is on', () => {
    const two = [
      { x: 0, y: 0, width: 1920, height: 1080 },
      { x: 1920, y: 0, width: 1280, height: 1024 },
    ];
    const cue = cueFor('locate', [2560, 512], two);
    expect(cue).toEqual({ kind: 'locate', display: 1, fx: 0.5, fy: 0.5 });
    expect(pointFor(cue, two)).toEqual([2560, 512]);
  });

  it('without a position, ask for the whole-screen fallback', () => {
    const cue = cueFor('arrive', null, wayland);
    expect(pointFor(cue, xwayland)).toBeNull();
  });

  it('order displays the same way in both processes', () => {
    const a = { bounds: { x: 1920, y: 0, width: 10, height: 10 } };
    const b = { bounds: { x: 0, y: 0, width: 10, height: 10 } };
    expect(ordered([a, b])).toEqual([b, a]);
  });
});
