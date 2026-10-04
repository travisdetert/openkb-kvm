// The arrival/locate cue on GNOME under Wayland, drawn from an X11 helper (ADR 0030).
//
// A native Wayland client cannot keep a window above others: there is no
// always-on-top, and a window shown without focus is stacked *below* the
// focused one. So on a GNOME laptop the overlay played every arrival — the log said
// so — underneath whatever window the user was in, and nothing was seen.
// GNOME does honour "keep above" (and placement) for X11 windows. The helper is
// this same app binary, started a second time with `--okb-flash-helper
// --ozone-platform=x11`: it runs under XWayland, holds only the overlay windows,
// and plays cues the main app sends it on stdin. Positions travel as a display
// index plus fractions of that display, so the two processes need not agree on
// coordinates (XWayland's are the logical ones scaled up).
import { spawn, type ChildProcess } from 'node:child_process';
import path from 'node:path';
import readline from 'node:readline';
import { app, screen } from 'electron';
import { flash, initFlashOverlay, type FlashKind } from './flash-overlay';
import { cueFor, ordered, pointFor, type Cue } from './flash-cue';

export const HELPER_FLAG = '--okb-flash-helper';

// ---- main-app side ------------------------------------------------------------

let helper: ChildProcess | null = null;

/** Start the helper (GNOME/Wayland only). Returns false where it is not needed. */
export function startFlashHelper(): boolean {
  if (process.platform !== 'linux' || process.env.XDG_SESSION_TYPE !== 'wayland') return false;
  const args = [HELPER_FLAG, '--ozone-platform=x11', '--no-sandbox'];
  // From source, the Electron binary needs the app's path; packaged, it is the app.
  if (!app.isPackaged) args.unshift(app.getAppPath());
  helper = spawn(process.execPath, args, { stdio: ['pipe', 'pipe', 'pipe'] });
  const tag = (line: string) => console.log(`[flash-helper] ${line}`);
  for (const stream of [helper.stdout, helper.stderr]) {
    if (stream) readline.createInterface({ input: stream }).on('line', tag);
  }
  helper.on('exit', (code, signal) => {
    console.log(`[flash-helper] exited (code=${code}, signal=${signal}); cues fall back to this process`);
    helper = null;
  });
  console.log('[main] Wayland: arrival cues drawn by an X11 helper (ADR 0030)');
  return true;
}

/** Hand a cue to the helper. False if there is none running. */
export function sendToHelper(kind: FlashKind, at: [number, number] | null): boolean {
  if (!helper?.stdin?.writable) return false;
  const displays = ordered(screen.getAllDisplays()).map((d) => d.bounds);
  helper.stdin.write(JSON.stringify(cueFor(kind, at, displays)) + '\n');
  return true;
}

export function stopFlashHelper(): void {
  helper?.stdin?.end();
  helper = null;
}

// ---- helper side ----------------------------------------------------------------

/** Run as the helper: the overlay windows, driven by cues on stdin. */
export function runFlashHelper(): void {
  // Its own profile directory: two Chromium processes must not share one.
  app.setPath('userData', path.join(app.getPath('temp'), 'openkb-kvm-flash-helper'));
  app.on('window-all-closed', () => {
    /* the overlays come and go; only stdin closing ends the helper */
  });
  app.whenReady().then(() => {
    initFlashOverlay();
    const lines = readline.createInterface({ input: process.stdin });
    lines.on('line', (line) => {
      try {
        const cue = JSON.parse(line) as Cue;
        const point = pointFor(cue, ordered(screen.getAllDisplays()).map((d) => d.bounds));
        flash(cue.kind === 'locate' ? 'locate' : 'arrive', point);
      } catch (e) {
        console.error(`bad cue: ${String(e)}`);
      }
    });
    lines.on('close', () => app.quit());
    console.log('ready (X11)');
  });
}
