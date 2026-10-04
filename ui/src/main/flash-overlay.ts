// The arrival and locate flashes, drawn by this app (ADR 0020).
//
// The daemon used to draw them itself, per OS — CGDisplayFade on macOS (which
// macOS 26 rejects with error 1006, so a Mac never flashed), an X11 window on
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

// The whole-screen flash. Only a last resort now: where the pointer position
// is unknown to both this app and the daemon. Wherever it is known, the cue is
// drawn at the pointer instead (GLOW + RINGS).
const PATTERNS: Record<FlashKind, { pulses: Pulse[]; gap: number }> = {
  // Confirms a handover the user just made: soft.
  arrive: { pulses: [[100, 0.15, 150]], gap: 0 },
  // "Where is my cursor?" — only used where the pointer position is unknown
  // (Wayland); elsewhere a locate is rings at the pointer, not a screen blast.
  locate: { pulses: [[60, 0.3, 120], [60, 0.3, 120]], gap: 90 },
};

/**
 * Rings that close in on the pointer: where the cursor is, not just which
 * screen. White with a dark outline, so they read on any background.
 * `count` rings, `duration` ms each, starting `start` times its size.
 */
const RINGS: Record<FlashKind, { count: number; duration: number; start: number }> = {
  // 650 ms: at 420 it was over before it registered — "it flashes pretty fast
  // and hard to see" (GNOME/Wayland laptop, 2026-10-02).
  arrive: { count: 1, duration: 650, start: 4 },
  locate: { count: 2, duration: 650, start: 7 },
};

/**
 * The arrival glow: a soft light that closes in on the pointer with the ring,
 * on the pointer's display only. It replaced a flash of every display, which
 * the owner found distracting next to the ring ("attentive enough but not too
 * annoying" — 2026-10-01). `size` px across at rest, starting `start` times
 * that, peaking at `peak` opacity.
 */
export const GLOW = { size: 360, duration: 750, start: 1.8, peak: 0.9 };

/** Keyframes for the glow: it closes in, brightens, then fades as it settles. Pure; tested. */
export function glowKeyframes(): { transform: string; opacity: number; offset?: number }[] {
  return [
    { transform: `scale(${GLOW.start})`, opacity: 0 },
    { transform: 'scale(1.15)', opacity: GLOW.peak, offset: 0.45 },
    { transform: 'scale(0.9)', opacity: 0 },
  ];
}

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
      '#f{position:fixed;inset:0;background:#fff;opacity:0}' +
      '.ring{position:fixed;width:44px;height:44px;margin:-22px 0 0 -22px;border-radius:50%;' +
      'border:4px solid #fff;box-shadow:0 0 0 3px rgba(0,0,0,.55),inset 0 0 0 3px rgba(0,0,0,.55);pointer-events:none}' +
      // White light with a faint dark rim, so it also reads on a white page.
      '.glow{position:fixed;border-radius:50%;pointer-events:none;opacity:0;background:radial-gradient(circle,' +
      'rgba(255,255,255,.5) 0,rgba(255,255,255,.2) 32%,rgba(255,255,255,0) 56%,rgba(0,0,0,.12) 63%,rgba(0,0,0,0) 71%)}' +
      '</style><div id="f"></div>' +
      '<script>window.flash=(frames,duration)=>{const f=document.getElementById("f");' +
      'f.getAnimations().forEach(a=>a.cancel());f.animate(frames,{duration,easing:"linear"});};' +
      'window.ring=(x,y,count,duration,start)=>{for(let i=0;i<count;i++){const r=document.createElement("div");' +
      'r.className="ring";r.style.left=x+"px";r.style.top=y+"px";r.style.opacity="0";document.body.appendChild(r);' +
      'r.animate([{transform:"scale("+start+")",opacity:0},{transform:"scale(1.5)",opacity:1,offset:.65},' +
      '{transform:"scale(1)",opacity:0}],{duration,delay:i*duration*.6,easing:"ease-out"}).onfinish=()=>r.remove();}};' +
      'window.glow=(x,y,size,frames,duration)=>{const g=document.createElement("div");g.className="glow";' +
      'g.style.cssText="left:"+(x-size/2)+"px;top:"+(y-size/2)+"px;width:"+size+"px;height:"+size+"px";' +
      'document.body.appendChild(g);g.animate(frames,{duration,easing:"ease-out"}).onfinish=()=>g.remove();};</script>',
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

/** Electron cannot read the pointer position on Wayland. */
function pointerUnknown(): boolean {
  return process.platform === 'linux' && process.env.XDG_SESSION_TYPE === 'wayland';
}

/**
 * Show an overlay and play `script` once it is actually on screen: two
 * animation frames after showing, since a frame is only produced for a visible
 * window. Played at once, the start of the cue ran before the window appeared —
 * on a GNOME laptop's X11 helper the first frames of a 480 ms cue were never seen.
 */
function show(win: BrowserWindow, script: string): void {
  if (win.isDestroyed()) return;
  win.showInactive();
  win.webContents
    .executeJavaScript(`requestAnimationFrame(() => requestAnimationFrame(() => { ${script} }))`)
    .catch(() => {});
}

/**
 * Play a cue, drawn at the pointer on its display only. Arrival: a glow that
 * closes in with a ring. Locate: rings. The pointer comes from Electron, or —
 * where Electron cannot read it (Wayland) — from `at`, where the daemon just
 * placed it. Only when neither knows does it fall back to a soft flash of
 * every display. Returns immediately.
 */
export function flash(kind: FlashKind, at?: [number, number] | null): void {
  const rings = RINGS[kind];
  const tUs = Math.round((performance.timeOrigin + performance.now()) * 1000);
  const displays = screen.getAllDisplays();
  const p = pointerUnknown() ? (at ? { x: at[0], y: at[1] } : null) : screen.getCursorScreenPoint();
  console.log(
    `t_us=${tUs} stage=flash_start overlay kind=${kind} displays=${windows.length} at=${p ? `${p.x},${p.y}` : 'unknown'}`,
  );

  let longest = 0;
  const d = p ? screen.getDisplayNearestPoint(p) : null;
  const win = d ? windows[displays.findIndex((x) => x.id === d.id)] : undefined;
  if (p && d && win) {
    const x = p.x - d.bounds.x;
    const y = p.y - d.bounds.y;
    let script = `window.ring && window.ring(${x}, ${y}, ${rings.count}, ${rings.duration}, ${rings.start});`;
    longest = rings.duration * (1 + 0.6 * (rings.count - 1));
    if (kind === 'arrive') {
      script += `window.glow && window.glow(${x}, ${y}, ${GLOW.size}, ${JSON.stringify(glowKeyframes())}, ${GLOW.duration});`;
      longest = Math.max(longest, GLOW.duration);
    }
    show(win, script);
  } else {
    const { frames, duration } = keyframes(kind);
    const script = `window.flash && window.flash(${JSON.stringify(frames)}, ${duration})`;
    for (const w of windows) show(w, script);
    longest = duration;
  }
  if (hideTimer) clearTimeout(hideTimer);
  hideTimer = setTimeout(() => {
    for (const w of windows) if (!w.isDestroyed()) w.hide();
  }, longest + 150); // + the two frames waited for in show()
}
