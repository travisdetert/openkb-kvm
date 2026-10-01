import { spawn, ChildProcess, execSync } from 'child_process';
import crypto from 'crypto';
import fs from 'fs';
import net from 'net';
import path from 'path';
import os from 'os';
import { app } from 'electron';

const DAEMON_BINARY = process.platform === 'win32'
  ? 'openkb-kvm-daemon.exe'
  : 'openkb-kvm-daemon';

const SOCKET_WAIT_MS = 5000;
const SOCKET_POLL_MS = 200;

let daemonProcess: ChildProcess | null = null;

/**
 * The control socket's secret for this launch (ADR 0025): handed to the daemon
 * over its stdin — never an argument, an environment variable or a file, which
 * another program running as this user could read — and presented first on
 * every connection.
 */
const ipcToken = crypto.randomBytes(32).toString('hex');

export function getIpcToken(): string {
  return ipcToken;
}

/**
 * Isolated mode: `OPENKB_KVM_ISOLATED=<dir>` runs this app beside an installed
 * copy without touching it — its own daemon on a private socket, config
 * directory and port, with discovery off, and no killing of other daemons.
 * Used by `npm run screenshots` (it shows the real app with no peers yet);
 * without it, a dev launch would stop the live KVM on this machine.
 */
export function isolatedDir(): string | undefined {
  return process.env.OPENKB_KVM_ISOLATED || undefined;
}

/** Listen port for an isolated daemon — clear of the default 29800. */
const ISOLATED_PORT = '29899';

/**
 * Resolve the daemon binary path.
 * - In dev: use the cargo build output in the workspace target/ directory
 * - In production: use the bundled binary in the app's resources
 */
function getDaemonPath(): string {
  if (!app.isPackaged) {
    // Dev mode: walk up from ui/ to project root, then into target/debug/
    const projectRoot = path.resolve(__dirname, '..', '..', '..');
    return path.join(projectRoot, 'target', 'debug', DAEMON_BINARY);
  }

  // Production: bundled in app resources/bin/
  const resourcesPath = process.resourcesPath;
  return path.join(resourcesPath, 'bin', DAEMON_BINARY);
}

/** Resolve the expected IPC endpoint (must match daemon's logic). */
export function getSocketPath(): string {
  const isolated = isolatedDir();
  if (isolated) {
    return process.platform === 'win32'
      ? '\\\\.\\pipe\\openkb-kvm-isolated'
      : path.join(isolated, 'daemon.sock');
  }
  // Windows: named pipe (matches daemon default_socket_path()).
  if (process.platform === 'win32') {
    return '\\\\.\\pipe\\openkb-kvm';
  }
  const runtimeDir = process.env.XDG_RUNTIME_DIR
    || (process.platform === 'linux' ? `/run/user/${process.getuid?.()}` : undefined);
  const dir = runtimeDir || os.tmpdir();
  return path.join(dir, 'openkb-kvm.sock');
}

/**
 * Wait for the daemon to be ready.
 * Unix: the socket file appears on disk. Windows: named pipes have no file, so
 * poll for connectability instead.
 */
function waitForSocket(socketPath: string): Promise<void> {
  return new Promise((resolve, reject) => {
    const deadline = Date.now() + SOCKET_WAIT_MS;

    const check = async () => {
      const ready = process.platform === 'win32'
        ? await isSocketAlive(socketPath)
        : fs.existsSync(socketPath);
      if (ready) {
        resolve();
        return;
      }
      if (Date.now() > deadline) {
        reject(new Error(`Daemon socket not found after ${SOCKET_WAIT_MS}ms`));
        return;
      }
      setTimeout(check, SOCKET_POLL_MS);
    };
    check();
  });
}

/**
 * Kill any stale daemon processes left over from a previous run.
 * The daemon's own kill_previous_instance() uses PID files, but those
 * can go stale. This is a belt-and-suspenders cleanup.
 */
function killStaleDaemons(): void {
  try {
    if (process.platform === 'win32') {
      execSync(`taskkill /F /IM ${DAEMON_BINARY} 2>nul`, { stdio: 'ignore' });
    } else {
      execSync('pkill -f openkb-kvm-daemon 2>/dev/null || true', { stdio: 'ignore' });
    }
  } catch {}
}

/**
 * Check if a socket file is actually connectable (not stale).
 */
function isSocketAlive(socketPath: string): Promise<boolean> {
  return new Promise((resolve) => {
    const conn = net.createConnection({ path: socketPath }, () => {
      conn.end();
      resolve(true);
    });
    conn.on('error', () => resolve(false));
    conn.setTimeout(500, () => { conn.destroy(); resolve(false); });
  });
}

/**
 * Start the daemon process and wait for it to be ready.
 * Kills stale daemons and cleans up stale sockets before spawning.
 */
export async function startDaemon(): Promise<void> {
  const socketPath = getSocketPath();
  const isWindows = process.platform === 'win32';

  // A daemon already listening is never adopted: it holds a token this launch
  // does not know (ADR 0025). The new daemon stops the previous instance itself
  // (its PID file), so starting ours is enough.

  // Kill any leftover daemon processes from previous runs — never in isolated
  // mode, where the "leftover" would be the live KVM.
  const isolated = isolatedDir();
  if (!isolated) killStaleDaemons();
  // Brief pause to let processes exit.
  await new Promise(r => setTimeout(r, 300));

  const daemonPath = getDaemonPath();

  if (!fs.existsSync(daemonPath)) {
    throw new Error(
      `Daemon binary not found at ${daemonPath}. ` +
      (app.isPackaged
        ? 'The application may not have been packaged correctly.'
        : 'Run "cargo build --manifest-path daemon/Cargo.toml" first.')
    );
  }

  console.log(`Starting daemon: ${daemonPath}`);

  // Clean stale socket file (Unix only; named pipes have no filesystem entry).
  if (!isWindows) {
    try { fs.unlinkSync(socketPath); } catch {}
  }

  // Pass the exact endpoint the UI will connect to, so the daemon binds there
  // regardless of how Node's os.tmpdir() and Rust's $TMPDIR/runtime_dir resolve.
  const args = ['--socket', socketPath, '--ipc-token-stdin'];
  if (isolated) {
    fs.mkdirSync(path.join(isolated, 'config'), { recursive: true });
    args.push('--config-dir', path.join(isolated, 'config'), '--port', ISOLATED_PORT, '--no-discovery');
  }
  daemonProcess = spawn(daemonPath, args, {
    stdio: ['pipe', 'pipe', 'pipe'],
    env: {
      ...process.env,
      RUST_LOG: process.env.RUST_LOG || 'openkb_kvm_daemon=info',
    },
  });

  daemonProcess.stdin?.end(`${ipcToken}\n`);

  daemonProcess.stdout?.on('data', (data) => {
    console.log(`[daemon] ${data.toString().trimEnd()}`);
  });

  daemonProcess.stderr?.on('data', (data) => {
    console.error(`[daemon] ${data.toString().trimEnd()}`);
  });

  daemonProcess.on('exit', (code, signal) => {
    console.log(`Daemon exited (code=${code}, signal=${signal})`);
    daemonProcess = null;
  });

  await waitForSocket(socketPath);
  console.log('Daemon is ready');
}

/** Stop the daemon process if we spawned it. */
export function stopDaemon(): Promise<void> {
  return new Promise((resolve) => {
    if (!daemonProcess) {
      resolve();
      return;
    }

    console.log('Stopping daemon...');
    
    // Set up exit handler first
    const onExit = () => {
      clearTimeout(forceKillTimer);
      daemonProcess = null;
      console.log('Daemon stopped successfully');
      resolve();
    };

    // Force-kill after 3s if it hasn't exited.
    const forceKillTimer = setTimeout(() => {
      if (daemonProcess) {
        console.log('Force-killing daemon');
        daemonProcess.kill('SIGKILL');
        // Give it a moment to die
        setTimeout(() => {
          daemonProcess = null;
          resolve();
        }, 500);
      }
    }, 3000);

    daemonProcess.once('exit', onExit);
    daemonProcess.kill('SIGTERM');
  });
}

/** Synchronous version for use in signal handlers where async is not possible. */
export function stopDaemonSync(): void {
  if (!daemonProcess) return;

  console.log('Stopping daemon (sync)...');
  daemonProcess.kill('SIGTERM');
  
  // Brief wait for graceful shutdown
  const start = Date.now();
  while (daemonProcess && !daemonProcess.killed && Date.now() - start < 2000) {
    // Busy wait for up to 2 seconds
  }
  
  // Force kill if still running
  if (daemonProcess && !daemonProcess.killed) {
    console.log('Force-killing daemon');
    daemonProcess.kill('SIGKILL');
  }
  
  daemonProcess = null;
}
