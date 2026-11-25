// Input-capture access on GNOME (ADR 0027).
//
// Under Wayland the daemon can hand the cursor to a peer only after the user
// clicks Allow in GNOME's portal dialog — at every start, since GNOME 50 cannot
// remember the grant. That dialog opens without a parent window (the daemon
// has none, and Electron on Wayland cannot lend one), so it tends to sit behind
// other windows: the machine looked connected and simply never crossed. This
// module makes the wait visible — a desktop notification (always on top), a
// tray line, and a banner in the window — and offers to ask again after a
// dismissal, without restarting anything.
import { Notification } from 'electron';

export type CaptureAccess = 'granted' | 'waiting' | 'declined' | 'unavailable';

/** What to tell the user about a state. Pure; tested. */
export function noticeFor(
  state: CaptureAccess,
  platform: NodeJS.Platform = process.platform,
): { title: string; body: string; onClick: 'show' | 'ask' } | null {
  // The daemon clears any stale entry and asks macOS to prompt (ADR 0036);
  // this points at the one switch left to flip.
  if (platform === 'darwin') {
    return state === 'granted'
      ? null
      : {
          title: 'Allow OpenKB-KVM to use the keyboard and mouse',
          body: 'Turn OpenKB-KVM on under Accessibility in System Settings. Click to open it.',
          onClick: 'ask',
        };
  }
  switch (state) {
    case 'waiting':
      return {
        title: 'Click Allow to share this keyboard and mouse',
        body: 'GNOME is asking whether OpenKB-KVM may use them. The dialog may be behind other windows.',
        onClick: 'show',
      };
    case 'declined':
      return {
        title: 'Input sharing is off on this machine',
        body: 'It can still be controlled, but cannot hand the cursor to another. Click to ask again.',
        onClick: 'ask',
      };
    // Sent only after a loss that lasted (see setCaptureAccess): the daemon
    // keeps retrying on its own (ADR 0053).
    case 'unavailable':
      return {
        title: 'Input sharing stopped on this machine',
        body: 'It can still be controlled, but cannot hand the cursor to another. It keeps trying — click to try now.',
        onClick: 'ask',
      };
    default:
      return null;
  }
}

/**
 * How long a state must last before its notification goes up, or null for
 * never. `wasGranted`: access was granted at some point since the last
 * "stopped" notice. Pure; tested.
 */
export function notifyDelayFor(
  state: CaptureAccess,
  wasGranted: boolean,
  platform: NodeJS.Platform = process.platform,
): number | null {
  if (platform === 'darwin') return 0;
  switch (state) {
    case 'waiting':
      return NOTIFY_AFTER_MS;
    case 'declined':
      return 0;
    case 'unavailable':
      // Never granted is a desktop without the portal: nothing to restore.
      // A short gap is a retry already under way.
      return wasGranted ? LOST_NOTIFY_AFTER_MS : null;
    default:
      return null;
  }
}

/** The tray line for a state, or null when there is nothing to say. Pure; tested. */
export function trayLineFor(
  state: CaptureAccess,
  platform: NodeJS.Platform = process.platform,
): { label: string; action: 'ask' | null } | null {
  if (platform === 'darwin') {
    return state === 'granted' ? null : { label: '⚠ Allow Accessibility…', action: 'ask' };
  }
  switch (state) {
    case 'waiting':
      return { label: '⚠ Waiting for you to click Allow', action: null };
    case 'declined':
    case 'unavailable':
      return { label: 'Allow Input Sharing…', action: 'ask' };
    default:
      return null;
  }
}

/** A wait this short is someone already clicking Allow: no notification. */
const NOTIFY_AFTER_MS = 1500;

/** Lost access this briefly is the daemon's retry already healing it. */
const LOST_NOTIFY_AFTER_MS = 30_000;

let current: CaptureAccess | null = null;
/** Granted since the last "stopped" notice: one notice per loss, not per retry. */
let wasGranted = false;
let notice: Notification | null = null;
let timer: NodeJS.Timeout | undefined;

export function captureAccess(): CaptureAccess | null {
  return current;
}

export function setCaptureAccess(
  next: CaptureAccess,
  actions: { show: () => void; ask: () => void; changed: () => void },
): void {
  if (next === current) return;
  current = next;
  console.log(`[main] input-capture access: ${next}`);
  if (timer) clearTimeout(timer);
  notice?.close();
  notice = null;
  actions.changed();
  if (next === 'granted') wasGranted = true;

  const n = noticeFor(next);
  const delay = notifyDelayFor(next, wasGranted);
  if (!n || delay === null || !Notification.isSupported()) return;
  timer = setTimeout(() => {
    if (current !== next) return;
    if (next === 'unavailable') wasGranted = false;
    notice = new Notification({ title: n.title, body: n.body, urgency: 'critical' });
    notice.on('click', () => (n.onClick === 'ask' ? actions.ask() : actions.show()));
    notice.show();
  }, delay);
}
