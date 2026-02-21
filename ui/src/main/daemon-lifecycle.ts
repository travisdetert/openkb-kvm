import { spawn, ChildProcess, execSync } from 'child_process';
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

/** Resolve the expected socket path (must match daemon's logic). */
function getSocketPath(): string {
  const runtimeDir = process.env.XDG_RUNTIME_DIR
    || (process.platform === 'linux' ? `/run/user/${process.getuid?.()}` : undefined);
  const dir = runtimeDir || os.tmpdir();
  return path.join(dir, 'openkb-kvm.sock');
}

/** Wait for the Unix socket file to appear on disk. */
function waitForSocket(socketPath: string): Promise<void> {
  return new Promise((resolve, reject) => {
    const deadline = Date.now() + SOCKET_WAIT_MS;

    const check = () => {
      if (fs.existsSync(socketPath)) {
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
  if (process.platform === 'win32') return;
  try {
    execSync('pkill -f openkb-kvm-daemon 2>/dev/null || true', { stdio: 'ignore' });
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

  // If socket exists, check if it's actually alive.
  if (fs.existsSync(socketPath)) {
    if (await isSocketAlive(socketPath)) {
      console.log('Daemon socket is alive, skipping spawn');
      return;
    }
    console.log('Stale socket found, cleaning up...');
  }

  // Kill any leftover daemon processes from previous runs.
  killStaleDaemons();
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

  // Clean stale socket.
  try { fs.unlinkSync(socketPath); } catch {}

  daemonProcess = spawn(daemonPath, [], {
    stdio: ['ignore', 'pipe', 'pipe'],
    env: {
      ...process.env,
      RUST_LOG: process.env.RUST_LOG || 'openkb_kvm_daemon=info',
    },
  });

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
