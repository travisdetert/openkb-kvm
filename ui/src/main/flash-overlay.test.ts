import { describe, expect, it, vi } from 'vitest';

vi.mock('electron', () => ({ BrowserWindow: class {}, screen: {} }));

import { GLOW, glowKeyframes, keyframes } from './flash-overlay';

describe('flash keyframes', () => {
  it('arrive fallback (pointer unknown) is one soft pulse over 250 ms', () => {
    const { frames, duration } = keyframes('arrive');
    expect(duration).toBe(250);
    expect(frames).toEqual([
      { offset: 0, opacity: 0 },
      { offset: 0.4, opacity: 0.15 },
      { offset: 1, opacity: 0 },
    ]);
  });

  it('locate (Wayland fallback) is two softer pulses with a gap, ending dark', () => {
    const { frames, duration } = keyframes('locate');
    expect(duration).toBe(60 + 120 + 90 + 60 + 120);
    expect(frames.map((f) => f.opacity)).toEqual([0, 0.3, 0, 0, 0.3, 0]);
    expect(frames[0].offset).toBe(0);
    expect(frames[frames.length - 1].offset).toBe(1);
    // Offsets never go backwards (Web Animations would reject them).
    for (let i = 1; i < frames.length; i++) expect(frames[i].offset).toBeGreaterThanOrEqual(frames[i - 1].offset);
  });

  it('the arrival glow closes in on the pointer, peaks, and ends invisible', () => {
    const frames = glowKeyframes();
    expect(frames[0]).toEqual({ transform: `scale(${GLOW.start})`, opacity: 0 });
    expect(Math.max(...frames.map((f) => f.opacity))).toBe(GLOW.peak);
    expect(frames[frames.length - 1].opacity).toBe(0);
    // It shrinks toward the pointer, like the ring, never grows away from it.
    const scales = frames.map((f) => Number(/scale\(([\d.]+)\)/.exec(f.transform)![1]));
    for (let i = 1; i < scales.length; i++) expect(scales[i]).toBeLessThan(scales[i - 1]);
  });
});
