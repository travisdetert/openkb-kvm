import os from 'os';
import path from 'path';
import type { WebContents } from 'electron';
import { teeToRotatingLog } from './rotating-log';

/**
 * Unified logging: tee main-process stdout/stderr into a single tail-able file
 * and forward renderer console output into the same stream. Lets debugging happen
 * via `tail -f` instead of opening DevTools. See the global CLAUDE.md preference.
 */

// Linux: the per-user runtime directory (0700, cleared at logout) rather than
// /tmp, which every local user can read. macOS's tmpdir is already per-user.
const LOG_PATH = path.join(
  (process.platform === 'linux' && process.env.XDG_RUNTIME_DIR) || os.tmpdir(),
  'openkb-kvm.log',
);

let initialized = false;

/**
 * Tee main-process stdout/stderr — and the daemon's output, which the app pipes
 * through them — into the log file, rotated at 5 MB while running (harness
 * ADR-0009; `rotating-log.ts` is the harness template, vendored). Idempotent.
 */
export function initFileLogging(): string {
  if (initialized) return LOG_PATH;
  initialized = true;

  teeToRotatingLog(LOG_PATH);

  console.log(`[main] Unified log: ${LOG_PATH}`);
  return LOG_PATH;
}

/**
 * Forward a renderer's console output into the main process log, tagged by level.
 * Electron 35+ passes one details object (`level` is 'debug' | 'info' |
 * 'warning' | 'error'); the old positional arguments are deprecated.
 */
export function attachRendererConsole(webContents: WebContents): void {
  webContents.on('console-message', (details) => {
    const { level, message, lineNumber, sourceId } = details;
    const tag =
      level === 'error' ? '[renderer error]' : level === 'warning' ? '[renderer warn]' : '[renderer]';
    const where = sourceId ? ` (${sourceId}:${lineNumber})` : '';
    console.log(`${tag} ${message}${where}`);
  });
}

export function logPath(): string {
  return LOG_PATH;
}
