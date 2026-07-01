import { app, BrowserWindow, ipcMain } from 'electron';
import path from 'path';
import { IpcBridge } from './ipc-bridge';
import { startDaemon, stopDaemon, stopDaemonSync } from './daemon-lifecycle';
import { createTray, destroyTray } from './tray';
import { initFileLogging, attachRendererConsole } from './logger';

// Tee all main/daemon/renderer logs to a single tail-able file as early as possible.
initFileLogging();

let mainWindow: BrowserWindow | null = null;
let ipcBridge: IpcBridge | null = null;
let tray: any = null;
let isQuitting = false;

function createWindow() {
  mainWindow = new BrowserWindow({
    width: 1024,
    height: 768,
    minWidth: 800,
    minHeight: 600,
    title: 'OpenKB-KVM',
    webPreferences: {
      preload: path.join(__dirname, '../preload/index.js'),
      contextIsolation: true,
      nodeIntegration: false,
    },
  });

  // Forward renderer console into the unified main-process log.
  attachRendererConsole(mainWindow.webContents);

  if (process.env.VITE_DEV_SERVER_URL) {
    mainWindow.loadURL(process.env.VITE_DEV_SERVER_URL);
    mainWindow.webContents.openDevTools();
  } else {
    mainWindow.loadFile(path.join(__dirname, '../../index.html'));
  }

  mainWindow.on('closed', () => {
    mainWindow = null;
  });

  // On macOS, minimize to tray instead of closing (unless actually quitting).
  mainWindow.on('close', (event) => {
    if (process.platform === 'darwin' && !isQuitting) {
      event.preventDefault();
      mainWindow?.hide();
    }
  });

  // Set up IPC bridge to daemon.
  ipcBridge = new IpcBridge();
  ipcBridge.connect().catch(err => {
    console.error('Failed to connect to daemon:', err);
  });

  // Forward daemon events to renderer.
  ipcBridge.on('event', (event) => {
    mainWindow?.webContents.send('daemon-event', event);
  });

  ipcBridge.on('connected', () => {
    mainWindow?.webContents.send('daemon-connection', { connected: true });
  });

  ipcBridge.on('disconnected', () => {
    mainWindow?.webContents.send('daemon-connection', { connected: false });
  });

  // Create system tray.
  tray = createTray(mainWindow);
}

// Handle IPC from renderer to daemon.
ipcMain.handle('daemon-request', async (_event, request) => {
  if (!ipcBridge) return { error: 'Not connected to daemon' };
  try {
    ipcBridge.send(request);
    return { ok: true };
  } catch (err: any) {
    return { error: err.message };
  }
});

ipcMain.handle('daemon-status', () => {
  return { connected: ipcBridge?.isConnected() ?? false };
});

app.whenReady().then(async () => {
  try {
    await startDaemon();
  } catch (err) {
    console.error('Failed to start daemon:', err);
    // Continue anyway — the IPC bridge will retry connecting.
  }
  createWindow();
});

app.on('window-all-closed', () => {
  if (process.platform !== 'darwin') {
    ipcBridge?.disconnect();
    stopDaemon().finally(() => app.quit());
  } else {
    // On macOS, hide window but keep app running in tray
    mainWindow?.hide();
  }
});

app.on('before-quit', async () => {
  isQuitting = true;
  destroyTray();
  ipcBridge?.disconnect();
  await stopDaemon();
});

// Ensure daemon cleanup on unexpected process termination
process.on('SIGINT', () => {
  console.log('Received SIGINT, cleaning up...');
  ipcBridge?.disconnect();
  stopDaemonSync();
  process.exit(0);
});

process.on('SIGTERM', () => {
  console.log('Received SIGTERM, cleaning up...');
  ipcBridge?.disconnect();
  stopDaemonSync();
  process.exit(0);
});

process.on('SIGHUP', () => {
  console.log('Received SIGHUP, cleaning up...');
  ipcBridge?.disconnect();
  stopDaemonSync();
  process.exit(0);
});

process.on('uncaughtException', (err) => {
  console.error('Uncaught exception, cleaning up...', err);
  ipcBridge?.disconnect();
  stopDaemonSync();
  process.exit(1);
});

process.on('unhandledRejection', (reason, promise) => {
  console.error('Unhandled rejection, cleaning up...', reason);
  ipcBridge?.disconnect();
  stopDaemonSync();
  process.exit(1);
});

app.on('activate', () => {
  if (BrowserWindow.getAllWindows().length === 0) {
    createWindow();
  }
});
