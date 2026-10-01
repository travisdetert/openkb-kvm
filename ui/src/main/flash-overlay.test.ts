import { describe, expect, it, vi } from 'vitest';

vi.mock('electron', () => ({ BrowserWindow: class {}, screen: {} }));

import { keyframes } from './flash-overlay';

describe('flash keyframes', () => {
  it('arrive is one soft pulse over 250 ms', () => {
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
});
