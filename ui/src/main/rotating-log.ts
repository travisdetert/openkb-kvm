// Bounded unified log for an Electron main process — harness ADR-0009.
//
// Copy this file into the app (e.g. src/main/rotating-log.ts) and call
// `teeToRotatingLog(path)` once, first thing in the main process. Everything
// written to stdout/stderr — main-process logs, forwarded renderer console
// lines, a child process's piped output — also lands in `path`, which never
// grows past `maxBytes`: when the next write would cross it, the file moves to
// `<path>.1` (replacing the previous one) and a fresh file starts. At most
// about 2 × maxBytes on disk, and `tail -F <path>` follows across rotations.
//
// Rotation happens WHILE RUNNING, not only at startup. A tray utility runs for
// weeks between launches; rotating only at launch bounds nothing
// (openkb-kvm reached 22.5 MB in a day, 2026-10-01).
//
// Writes are synchronous (`fs.writeSync` to the page cache, microseconds), so
// the file holds lines in exactly the order they were written and nothing is
// lost if the process dies right after logging the reason.
//
// Vendored rather than imported: a packaged app cannot reach a sibling repo.
// Drift is caught by outcome — the doctor's `logs` check measures the file.

import fs from 'node:fs'

export const DEFAULT_MAX_BYTES = 5 * 1024 * 1024

export class RotatingLog {
  readonly path: string
  readonly maxBytes: number
  private fd: number | null = null
  private size = 0

  // Plain fields, not parameter properties: those are not erasable syntax, so
  // Node's type stripping and `erasableSyntaxOnly` projects reject them.
  constructor(path: string, maxBytes: number = DEFAULT_MAX_BYTES) {
    this.path = path
    this.maxBytes = maxBytes
    this.open()
    // A previous run left it over the cap: start this run on a fresh file.
    if (this.size >= this.maxBytes) this.rotate()
  }

  write(chunk: string | Uint8Array): void {
    if (this.fd === null) return
    const bytes = typeof chunk === 'string' ? Buffer.byteLength(chunk) : chunk.byteLength
    if (this.size > 0 && this.size + bytes > this.maxBytes) this.rotate()
    try {
      if (typeof chunk === 'string') fs.writeSync(this.fd, chunk)
      else fs.writeSync(this.fd, chunk)
      this.size += bytes
    } catch {
      // Disk full or file removed under us: logging must never take the app down.
    }
  }

  /** Move the current file to `<path>.1` and start a fresh one. */
  rotate(): void {
    this.close()
    try {
      fs.renameSync(this.path, `${this.path}.1`)
    } catch {
      // Nothing to move (deleted by hand) — still start fresh.
    }
    this.open()
  }

  close(): void {
    if (this.fd !== null) {
      try {
        fs.closeSync(this.fd)
      } catch {
        /* already closed */
      }
      this.fd = null
    }
  }

  private open(): void {
    try {
      // Private to the user: the log holds hostnames, peer ids and file names
      // (openkb-kvm security plan, L). 0600 on create, and tightened if an
      // older run left it world-readable.
      this.fd = fs.openSync(this.path, 'a', 0o600)
      try {
        fs.fchmodSync(this.fd, 0o600)
      } catch {
        /* not the owner, or no POSIX modes (Windows) */
      }
      this.size = fs.fstatSync(this.fd).size
    } catch {
      this.fd = null // unwritable path: the app keeps its console, just no file
      this.size = 0
    }
  }
}

let installed: RotatingLog | null = null

/**
 * Tee stdout and stderr into a size-capped log at `path`. Idempotent: a second
 * call returns the first log. The console keeps working either way.
 */
export function teeToRotatingLog(path: string, maxBytes: number = DEFAULT_MAX_BYTES): RotatingLog {
  if (installed) return installed
  const log = new RotatingLog(path, maxBytes)
  installed = log
  for (const stream of [process.stdout, process.stderr]) {
    const original = stream.write.bind(stream) as (...args: unknown[]) => boolean
    stream.write = ((chunk: string | Uint8Array, ...rest: unknown[]) => {
      log.write(chunk)
      return original(chunk, ...rest)
    }) as typeof stream.write
  }
  return log
}
