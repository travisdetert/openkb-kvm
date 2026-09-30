import fs from 'fs';
import os from 'os';
import path from 'path';
import type { WebContents } from 'electron';

/**
 * Unified logging: tee main-process stdout/stderr into a single tail-able file
 * and forward renderer console output into the same stream. Lets debugging happen
 * via `tail -f` instead of opening DevTools. See the global CLAUDE.md preference.
 */

const LOG_PATH = path.join(os.tmpdir(), 'openkb-kvm.log');

let initialized = false;

/** Tee main-process stdout/stderr into the log file (append). Idempotent. */
export function initFileLogging(): string {
  if (initialized) return LOG_PATH;
  initialized = true;

  const stream = fs.createWriteStream(LOG_PATH, { flags: 'a' });
  const origStdout = process.stdout.write.bind(process.stdout);
  const origStderr = process.stderr.write.bind(process.stderr);

  process.stdout.write = ((chunk: any, ...args: any[]) => {
    stream.write(chunk);
    return (origStdout as any)(chunk, ...args);
  }) as typeof process.stdout.write;

  process.stderr.write = ((chunk: any, ...args: any[]) => {
    stream.write(chunk);
    return (origStderr as any)(chunk, ...args);
  }) as typeof process.stderr.write;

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
