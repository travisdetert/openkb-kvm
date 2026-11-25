import { describe, expect, it, vi } from 'vitest';

vi.mock('electron', () => ({ Notification: class {} }));

import { noticeFor, notifyDelayFor, trayLineFor } from './capture-access';

describe('input-capture access cues', () => {
  it('says nothing once access is granted', () => {
    expect(noticeFor('granted', 'linux')).toBeNull();
    expect(trayLineFor('granted', 'linux')).toBeNull();
  });

  it('while waiting, points at the hidden dialog and offers no button', () => {
    expect(noticeFor('waiting', 'linux')?.body).toMatch(/behind other windows/);
    expect(noticeFor('waiting', 'linux')?.onClick).toBe('show');
    expect(trayLineFor('waiting', 'linux')).toEqual({ label: expect.stringMatching(/Allow/), action: null });
  });

  it('after a dismissal, every cue asks again', () => {
    expect(noticeFor('declined', 'linux')?.onClick).toBe('ask');
    expect(trayLineFor('declined', 'linux')?.action).toBe('ask');
    expect(trayLineFor('unavailable', 'linux')?.action).toBe('ask');
  });

  it('does not notify for an unavailable portal that never worked (no desktop to ask)', () => {
    expect(notifyDelayFor('unavailable', false, 'linux')).toBeNull();
  });

  it('notifies when lost access stays lost, and offers to try now (ADR 0053)', () => {
    expect(notifyDelayFor('unavailable', true, 'linux')).toBe(30_000);
    expect(noticeFor('unavailable', 'linux')?.title).toMatch(/stopped/);
    expect(noticeFor('unavailable', 'linux')?.onClick).toBe('ask');
  });

  it('keeps the quick cue for a dialog waiting to be answered', () => {
    expect(notifyDelayFor('waiting', false, 'linux')).toBe(1500);
    expect(notifyDelayFor('declined', false, 'linux')).toBe(0);
    expect(notifyDelayFor('granted', true, 'linux')).toBeNull();
  });

  it('on macOS, every missing-access state points at System Settings', () => {
    expect(noticeFor('waiting', 'darwin')?.body).toMatch(/under Accessibility/);
    expect(noticeFor('waiting', 'darwin')?.onClick).toBe('ask');
    expect(trayLineFor('waiting', 'darwin')?.action).toBe('ask');
    expect(noticeFor('granted', 'darwin')).toBeNull();
    // GNOME keeps its own wording.
    expect(noticeFor('waiting', 'linux')?.body).toMatch(/behind other windows/);
  });
});
