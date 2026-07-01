import { EventEmitter } from 'events';
import net from 'net';
import os from 'os';
import path from 'path';

/**
 * IPC bridge connecting Electron main process to the Rust daemon
 * via a Unix domain socket with newline-delimited JSON.
 */
export class IpcBridge extends EventEmitter {
  private socket: net.Socket | null = null;
  private connected = false;
  private buffer = '';
  private reconnectTimer: NodeJS.Timeout | null = null;
  private reconnectAttempts = 0;
  private static readonly RECONNECT_BASE_MS = 1000;
  private static readonly RECONNECT_MAX_MS = 30000;

  getSocketPath(): string {
    // Windows: named pipe (must match the daemon's default_socket_path()).
    if (process.platform === 'win32') {
      return '\\\\.\\pipe\\openkb-kvm';
    }
    // Unix: match the daemon's socket path logic — XDG_RUNTIME_DIR > /run/user/<uid> > tmpdir.
    const runtimeDir = process.env.XDG_RUNTIME_DIR
      || (process.platform === 'linux' ? `/run/user/${process.getuid?.()}` : undefined);
    const dir = runtimeDir || os.tmpdir();
    return path.join(dir, 'openkb-kvm.sock');
  }

  async connect(): Promise<void> {
    const socketPath = this.getSocketPath();
    console.log(`Connecting to daemon at ${socketPath}`);

    return new Promise((resolve, reject) => {
      this.socket = net.createConnection(socketPath);

      this.socket.on('connect', () => {
        console.log('Connected to daemon');
        this.connected = true;
        this.emit('connected');
        this.stopReconnect();
        resolve();

        // Request initial status.
        this.send({ type: 'GetStatus' });
      });

      this.socket.on('data', (data) => {
        this.buffer += data.toString();
        const lines = this.buffer.split('\n');
        this.buffer = lines.pop() || '';

        for (const line of lines) {
          if (line.trim()) {
            try {
              const event = JSON.parse(line);
              this.emit('event', event);
            } catch (err) {
              console.error('Failed to parse daemon event:', err);
            }
          }
        }
      });

      this.socket.on('error', (err) => {
        console.error('Daemon connection error:', err.message);
        if (!this.connected) {
          reject(err);
        }
        this.handleDisconnect();
      });

      this.socket.on('close', () => {
        this.handleDisconnect();
      });
    });
  }

  send(request: any): void {
    if (!this.socket || !this.connected) {
      throw new Error('Not connected to daemon');
    }
    const json = JSON.stringify(request) + '\n';
    this.socket.write(json);
  }

  isConnected(): boolean {
    return this.connected;
  }

  disconnect(): void {
    this.stopReconnect();
    this.socket?.destroy();
    this.socket = null;
    this.connected = false;
  }

  private handleDisconnect(): void {
    if (this.connected) {
      this.connected = false;
      this.emit('disconnected');
    }
    this.scheduleReconnect();
  }

  private scheduleReconnect(): void {
    if (this.reconnectTimer) return;
    // Capped exponential backoff: 1s, 2s, 4s … up to 30s.
    const delay = Math.min(
      IpcBridge.RECONNECT_BASE_MS * 2 ** this.reconnectAttempts,
      IpcBridge.RECONNECT_MAX_MS,
    );
    this.reconnectAttempts++;
    this.reconnectTimer = setTimeout(() => {
      this.reconnectTimer = null;
      console.log(`Attempting to reconnect to daemon (delay was ${delay}ms)...`);
      this.connect().catch(() => {
        // Will auto-retry via handleDisconnect.
      });
    }, delay);
  }

  private stopReconnect(): void {
    this.reconnectAttempts = 0;
    if (this.reconnectTimer) {
      clearTimeout(this.reconnectTimer);
      this.reconnectTimer = null;
    }
  }
}
