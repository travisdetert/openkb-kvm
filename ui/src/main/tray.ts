import { Tray, Menu, nativeImage, app, BrowserWindow } from 'electron';
import { isLoginItemEnabled, loginItemSupported, setLoginItemEnabled } from './login-item';
import { controlIndicator, type ControlIndicator } from './control-indicator';

let tray: Tray | null = null;

function createTrayIcon(): Electron.NativeImage {
  // 36x36 @2x for crisp macOS menu bar rendering (18pt logical).
  const size = 36;
  const canvas = Buffer.alloc(size * size * 4);

  function setPixel(x: number, y: number, alpha = 255) {
    if (x < 0 || x >= size || y < 0 || y >= size) return;
    const idx = (y * size + x) * 4;
    canvas[idx] = 255;
    canvas[idx + 1] = 255;
    canvas[idx + 2] = 255;
    canvas[idx + 3] = alpha;
  }

  function rect(x1: number, y1: number, x2: number, y2: number) {
    for (let x = x1; x <= x2; x++) { setPixel(x, y1); setPixel(x, y2); }
    for (let y = y1; y <= y2; y++) { setPixel(x1, y); setPixel(x2, y); }
  }

  function fillRect(x1: number, y1: number, x2: number, y2: number, alpha = 255) {
    for (let y = y1; y <= y2; y++)
      for (let x = x1; x <= x2; x++) setPixel(x, y, alpha);
  }

  function hLine(x1: number, x2: number, y: number) {
    for (let x = x1; x <= x2; x++) setPixel(x, y);
  }

  function vLine(x: number, y1: number, y2: number) {
    for (let y = y1; y <= y2; y++) setPixel(x, y);
  }

  // Two monitors side by side with a cursor arrow between them.
  // Left monitor: body outline with filled screen
  rect(1, 6, 14, 20);            // monitor bezel
  fillRect(3, 8, 12, 18, 90);    // screen fill (dim)
  vLine(7, 21, 23);              // stand neck
  hLine(5, 10, 24);              // stand base

  // Right monitor
  rect(21, 6, 34, 20);
  fillRect(23, 8, 32, 18, 90);
  vLine(27, 21, 23);
  hLine(25, 30, 24);

  // Cursor arrow in the center, pointing right — represents focus moving between screens
  // Arrow shaft
  hLine(16, 20, 13);
  // Arrowhead
  setPixel(20, 11);
  setPixel(20, 12);
  setPixel(20, 14);
  setPixel(20, 15);
  setPixel(21, 12);
  setPixel(21, 14);
  setPixel(22, 13);

  // Small left-pointing arrow below (bidirectional)
  hLine(15, 19, 17);
  setPixel(15, 15);
  setPixel(15, 16);
  setPixel(15, 18);
  setPixel(15, 19);
  setPixel(14, 16);
  setPixel(14, 18);
  setPixel(13, 17);

  const img = nativeImage.createFromBuffer(canvas, {
    width: size,
    height: size,
    scaleFactor: 2.0,
  });
  img.setTemplateImage(true);
  return img;
}

/** Show the config window (and, on macOS, the Dock icon while it is up). */
export function showWindow(mainWindow: BrowserWindow): void {
  app.dock?.show();
  mainWindow.show();
  mainWindow.focus();
}

/**
 * The tray menu. Rebuilt whenever the login-item setting changes, reading the
 * state back from the OS each time (ADR 0012) so it cannot drift.
 */
let statusItem: Electron.MenuItemConstructorOptions | null = null;
let control: ControlIndicator = controlIndicator(null);

/** Show who is driving this machine (security plan 1.4): menu-bar text on
 *  macOS, the tooltip, and the top line of the menu. */
export function setTrayControl(indicator: ControlIndicator): void {
  if (indicator.menuLabel !== control.menuLabel) {
    console.log(`[main] control indicator: ${indicator.menuLabel ?? 'nobody is driving this machine'}`);
  }
  control = indicator;
  if (tray) {
    tray.setToolTip(control.tooltip);
    if (process.platform === 'darwin') tray.setTitle(control.title);
  }
  refreshTrayMenu();
}

/** A status line at the top of the menu (input-capture access, ADR 0027), or none. */
export function setTrayStatus(item: Electron.MenuItemConstructorOptions | null): void {
  statusItem = item;
  refreshTrayMenu();
}

function buildMenu(mainWindow: BrowserWindow): Menu {
  const supported = loginItemSupported();
  const status: Electron.MenuItemConstructorOptions[] = statusItem ? [statusItem, { type: 'separator' }] : [];
  const controlled: Electron.MenuItemConstructorOptions[] = control.menuLabel
    ? [{ label: control.menuLabel, enabled: false }, { type: 'separator' }]
    : [];
  return Menu.buildFromTemplate([
    ...controlled,
    ...status,
    { label: 'Show Config', click: () => showWindow(mainWindow) },
    { type: 'separator' },
    {
      label: supported ? 'Start at Login' : 'Start at Login (installed app only)',
      type: 'checkbox',
      enabled: supported,
      checked: supported && isLoginItemEnabled(),
      click: () => {
        setLoginItemEnabled(!isLoginItemEnabled());
        tray?.setContextMenu(buildMenu(mainWindow));
      },
    },
    { type: 'separator' },
    { label: 'Quit', click: () => app.quit() },
  ]);
}

let trayWindow: BrowserWindow | null = null;

/** Re-read the login-item state from the OS into the tray menu. */
export function refreshTrayMenu(): void {
  if (tray && trayWindow) tray.setContextMenu(buildMenu(trayWindow));
}

export function createTray(mainWindow: BrowserWindow): Tray {
  trayWindow = mainWindow;
  const icon = createTrayIcon();
  tray = new Tray(icon);
  tray.setToolTip('OpenKB-KVM');
  tray.setContextMenu(buildMenu(mainWindow));
  tray.on('click', () => showWindow(mainWindow));
  return tray;
}

export function destroyTray(): void {
  if (tray) {
    tray.destroy();
    tray = null;
  }
}
