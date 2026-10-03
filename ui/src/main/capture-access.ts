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
  // macOS asks once per app; with a stale entry from an earlier signature it
  // does not ask at all. Only System Settings can grant it.
  if (platform === 'darwin') {
    return state === 'granted'
      ? null
      : {
          title: 'Allow OpenKB-KVM to use the keyboard and mouse',
          body: 'System Settings → Privacy & Security: turn it on under Accessibility and Input Monitoring. Already listed? Remove it with – and add it again.',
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
    return state === 'granted' ? null : { label: '⚠ Allow Accessibility & Input Monitoring…', action: 'ask' };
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

let current: CaptureAccess | null = null;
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

  const n = noticeFor(next);
  if (!n || !Notification.isSupported()) return;
  timer = setTimeout(() => {
    if (current !== next) return;
    notice = new Notification({ title: n.title, body: n.body, urgency: 'critical' });
    notice.on('click', () => (n.onClick === 'ask' ? actions.ask() : actions.show()));
    notice.show();
  }, next === 'waiting' && process.platform !== 'darwin' ? NOTIFY_AFTER_MS : 0);
}
