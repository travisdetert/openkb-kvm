import { describe, expect, it, vi } from 'vitest';

vi.mock('electron', () => ({ Notification: class {} }));

import { noticeFor, trayLineFor } from './capture-access';

describe('input-capture access cues', () => {
  it('says nothing once access is granted', () => {
    expect(noticeFor('granted')).toBeNull();
    expect(trayLineFor('granted')).toBeNull();
  });

  it('while waiting, points at the hidden dialog and offers no button', () => {
    expect(noticeFor('waiting')?.body).toMatch(/behind other windows/);
    expect(noticeFor('waiting')?.onClick).toBe('show');
    expect(trayLineFor('waiting')).toEqual({ label: expect.stringMatching(/Allow/), action: null });
  });

  it('after a dismissal, every cue asks again', () => {
    expect(noticeFor('declined')?.onClick).toBe('ask');
    expect(trayLineFor('declined')?.action).toBe('ask');
    expect(trayLineFor('unavailable')?.action).toBe('ask');
  });

  it('does not notify for an unavailable portal (no desktop to ask)', () => {
    expect(noticeFor('unavailable')).toBeNull();
  });
});
