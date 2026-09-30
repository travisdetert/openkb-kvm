// The arrival and locate flashes, drawn by this app (ADR 0020).
//
// The daemon used to draw them itself, per OS — CGDisplayFade on macOS (which
// macOS 26 rejects with error 1006, so studio never flashed), an X11 window on
// Linux (nothing on Wayland), a layered window on Windows — plus a private
// macOS call to enlarge the cursor. Each broke differently, and one attempt
// (gamma tables) left a display black. Now the daemon only sends
// `{ type: "Flash", payload: { kind } }` and this module plays it: one
// transparent, click-through, always-on-top window per display, shown just for
// the pulse. Nothing here changes display state; if anything goes wrong the
// windows simply go away with the app.
import { BrowserWindow, screen } from 'electron';

export type FlashKind = 'arrive' | 'locate';

/** A pulse: ms to rise, peak opacity, ms to fall. */
type Pulse = [rise: number, peak: number, fall: number];

const PATTERNS: Record<FlashKind, { pulses: Pulse[]; gap: number }> = {
  // Confirms a handover the user just made: soft.
  arrive: { pulses: [[100, 0.15, 150]], gap: 0 },
  // "Where is my cursor?": two strong pulses, to catch a scanning eye.
  locate: { pulses: [[60, 0.6, 120], [60, 0.6, 120]], gap: 90 },
};

/** Web Animations keyframes and total duration for a pattern. Pure; tested. */
export function keyframes(kind: FlashKind): { frames: { offset: number; opacity: number }[]; duration: number } {
  const { pulses, gap } = PATTERNS[kind];
  const points: [number, number][] = [];
  let t = 0;
  pulses.forEach(([rise, peak, fall], i) => {
    if (i > 0) t += gap;
    points.push([t, 0], [t + rise, peak], [t + rise + fall, 0]);
    t += rise + fall;
  });
  return { frames: points.map(([at, opacity]) => ({ offset: at / t, opacity })), duration: t };
}

// A white layer whose opacity the animation drives. The flash is white in both
// themes on purpose: it is a light cue over whatever is on screen, not UI.
const PAGE =
  'data:text/html;charset=utf-8,' +
  encodeURIComponent(
    '<!doctype html><meta charset="utf-8"><style>html,body{margin:0;height:100%;overflow:hidden;background:transparent}' +
      '#f{position:fixed;inset:0;background:#fff;opacity:0}</style><div id="f"></div>' +
      '<script>window.flash=(frames,duration)=>{const f=document.getElementById("f");' +
      'f.getAnimations().forEach(a=>a.cancel());f.animate(frames,{duration,easing:"linear"});}</script>',
  );

let windows: BrowserWindow[] = [];
let hideTimer: NodeJS.Timeout | undefined;

function makeWindow(bounds: Electron.Rectangle): BrowserWindow {
  const win = new BrowserWindow({
    ...bounds,
    frame: false,
    transparent: true,
    backgroundColor: '#00000000',
    hasShadow: false,
    resizable: false,
    movable: false,
    focusable: false,
    skipTaskbar: true,
    alwaysOnTop: true,
    enableLargerThanScreen: true,
    show: false,
    webPreferences: { sandbox: true, contextIsolation: true, nodeIntegration: false, backgroundThrottling: false },
  });
  win.setIgnoreMouseEvents(true);
  win.setAlwaysOnTop(true, 'screen-saver');
  win.setVisibleOnAllWorkspaces(true, { visibleOnFullScreen: true });
  win.loadURL(PAGE);
  return win;
}

/** (Re)create one overlay per display. Called at startup and when displays change. */
function rebuild(): void {
  for (const w of windows) if (!w.isDestroyed()) w.destroy();
  windows = screen.getAllDisplays().map((d) => makeWindow(d.bounds));
}

let initialised = false;

export function initFlashOverlay(): void {
  if (initialised) return;
  initialised = true;
  rebuild();
  screen.on('display-added', rebuild);
  screen.on('display-removed', rebuild);
  screen.on('display-metrics-changed', rebuild);
}

/** Play a flash on every display. Returns immediately. */
export function flash(kind: FlashKind): void {
  const { frames, duration } = keyframes(kind);
  const tUs = Math.round((performance.timeOrigin + performance.now()) * 1000);
  console.log(`t_us=${tUs} stage=flash_start overlay kind=${kind} displays=${windows.length}`);
  const script = `window.flash && window.flash(${JSON.stringify(frames)}, ${duration})`;
  for (const w of windows) {
    if (w.isDestroyed()) continue;
    w.showInactive();
    w.webContents.executeJavaScript(script).catch(() => {});
  }
  if (hideTimer) clearTimeout(hideTimer);
  hideTimer = setTimeout(() => {
    for (const w of windows) if (!w.isDestroyed()) w.hide();
  }, duration + 50);
}
