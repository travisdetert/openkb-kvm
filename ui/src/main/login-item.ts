import { app } from 'electron';
import fs from 'fs';
import os from 'os';
import path from 'path';

/**
 * Start at login — an OS-owned, opt-in setting (ADR 0012).
 *
 * The truth always lives in the OS: macOS/Windows Login Items via Electron, and
 * an XDG autostart entry on Linux. Nothing here keeps its own copy, so the tray
 * checkbox can never disagree with System Settings.
 *
 * A login launch passes HIDDEN_ARG (Linux/Windows) or reports wasOpenedAtLogin
 * (macOS), and the app then starts in the tray without a window.
 */
export const HIDDEN_ARG = '--hidden';

const AUTOSTART_FILE = path.join(os.homedir(), '.config', 'autostart', 'openkb-kvm.desktop');

/** Registering from a dev build would register the Electron binary, not the app. */
export function loginItemSupported(): boolean {
  return app.isPackaged;
}

export function isLoginItemEnabled(): boolean {
  if (process.platform === 'linux') {
    return fs.existsSync(AUTOSTART_FILE);
  }
  return app.getLoginItemSettings({ args: [HIDDEN_ARG] }).openAtLogin;
}

export function setLoginItemEnabled(enabled: boolean): void {
  if (!loginItemSupported()) return;
  if (process.platform === 'linux') {
    if (enabled) {
      fs.mkdirSync(path.dirname(AUTOSTART_FILE), { recursive: true });
      // An AppImage runs from a temporary mount; APPIMAGE is the real file.
      const exe = process.env.APPIMAGE || process.execPath;
      fs.writeFileSync(
        AUTOSTART_FILE,
        [
          '[Desktop Entry]',
          'Type=Application',
          'Name=OpenKB-KVM',
          'Comment=Share one keyboard and mouse across machines',
          // --no-sandbox: see ADR 0012 (Chromium's sandbox needs root on Ubuntu).
          `Exec="${exe}" --no-sandbox ${HIDDEN_ARG}`,
          'X-GNOME-Autostart-enabled=true',
          'Terminal=false',
          '',
        ].join('\n'),
      );
    } else {
      fs.rmSync(AUTOSTART_FILE, { force: true });
    }
    return;
  }
  // No `openAsHidden`: Electron 44 removed it (macOS 13+ ignored it anyway). A
  // login launch starts hidden because launchedAtLogin() says so.
  app.setLoginItemSettings({ openAtLogin: enabled, args: [HIDDEN_ARG] });
}

/** Was this launch started by the OS at login (so: tray only, no window)? */
export function launchedAtLogin(): boolean {
  if (process.argv.includes(HIDDEN_ARG)) return true;
  if (process.platform === 'darwin') {
    return app.getLoginItemSettings().wasOpenedAtLogin;
  }
  return false;
}
