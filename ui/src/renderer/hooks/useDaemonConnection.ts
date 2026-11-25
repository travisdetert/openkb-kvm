import { useEffect } from 'react';
import { useAppStore } from '../store';
import type { DaemonEvent } from '../types';

declare global {
  interface Window {
    daemon: {
      sendRequest: (request: any) => Promise<{ ok?: boolean; error?: string }>;
      getStatus: () => Promise<{ connected: boolean }>;
      onDaemonEvent: (callback: (event: DaemonEvent) => void) => () => void;
      onConnectionChange: (callback: (status: { connected: boolean }) => void) => () => void;
    };
  }
}

export function useDaemonConnection() {
  const store = useAppStore();
  const log = store.addLog;

  useEffect(() => {
    // Check initial connection status and request daemon info if already connected.
    window.daemon.getStatus().then(({ connected }) => {
      store.setDaemonConnected(connected);
      log(connected ? 'success' : 'warn', connected ? 'Daemon connected' : 'Daemon not connected');
      if (connected) {
        window.daemon.sendRequest({ type: 'GetStatus' });
        window.daemon.sendRequest({ type: 'GetDevices' });
        window.daemon.sendRequest({ type: 'GetNormalization' });
        window.daemon.sendRequest({ type: 'GetCaptureAccess' });
      }
    });

    // Listen for connection changes.
    const unsubConnection = window.daemon.onConnectionChange(({ connected }) => {
      store.setDaemonConnected(connected);
      log(connected ? 'success' : 'error', connected ? 'Daemon connection established' : 'Daemon connection lost');
      if (connected) {
        window.daemon.sendRequest({ type: 'GetStatus' });
        window.daemon.sendRequest({ type: 'GetDevices' });
        window.daemon.sendRequest({ type: 'GetNormalization' });
        window.daemon.sendRequest({ type: 'GetCaptureAccess' });
      }
    });

    // Listen for daemon events.
    const unsubEvents = window.daemon.onDaemonEvent((event: DaemonEvent) => {
      switch (event.type) {
        case 'Status':
          store.setStatus(event.payload);
          log('info', `Status: ${event.payload.hostname} (${event.payload.machine_id.slice(0, 8)}) ${event.payload.screen_width}x${event.payload.screen_height}`);
          break;
        case 'PeerDiscovered': {
          const p = event.payload;
          store.notePeerDiscovered(p);
          log('info', `Discovered: ${p.hostname} (${p.machine_id.slice(0, 8)}) at ${p.address || 'unknown'}`);
          break;
        }
        case 'PeerLost':
          store.updatePeer(event.payload.machine_id, { connected: false });
          log('warn', `Peer lost: ${event.payload.machine_id.slice(0, 8)}`);
          break;
        case 'PeerConnected': {
          const p = event.payload;
          store.addPeer({ ...p, connected: true });
          window.daemon.sendRequest({ type: 'GetNormalization' });
          log('success', `Peer connected: ${p.hostname} (${p.machine_id.slice(0, 8)}) at ${p.address} ${p.screen_width}x${p.screen_height}`);
          break;
        }
        case 'PeerDisconnected':
          store.updatePeer(event.payload.machine_id, { connected: false });
          log('error', `Peer disconnected: ${event.payload.machine_id.slice(0, 8)}`);
          break;
        case 'PeerAuthRequest':
          store.addAuthRequest(event.payload);
          log('warn', `Auth request from ${event.payload.hostname} (${event.payload.fingerprint.slice(0, 20)}...)`);
          break;
        case 'FileTransferProgress': {
          const existing = store.transfers.get(event.payload.transfer_id);
          if (!existing) {
            log('info', `Transfer started: ${event.payload.filename} (${formatBytes(event.payload.bytes_total)})`);
          }
          store.updateTransfer(event.payload);
          break;
        }
        case 'FileTransferComplete':
          store.removeTransfer(event.payload.transfer_id);
          log('success', `Transfer complete: ${event.payload.filename || event.payload.transfer_id}`);
          break;
        case 'Error':
          store.setError(event.payload.message);
          log('error', `Error: ${event.payload.message}`);
          break;
        case 'DeviceList': {
          const devs = event.payload.devices;
          store.setPeers(devs);
          const connected = devs.filter((d: any) => d.connected);
          log('info', `Device list: ${devs.length} peers (${connected.length} connected)`);
          break;
        }
        case 'ArrangementUpdated': {
          const screens = event.payload.screens;
          store.setScreens(screens);
          log('info', `Arrangement: ${screens.length} screens [${screens.map((s: any) => `${s.machine_id.slice(0, 8)}@(${s.x},${s.y})`).join(', ')}]`);
          break;
        }
        case 'FocusChanged':
          store.setFocusState(event.payload.focus);
          log('info', `Focus: ${event.payload.focus}`);
          break;
        case 'ShowDebugPanel':
          store.setSelectedDevice(store.status?.machine_id ?? null);
          break;
        case 'Normalization':
          store.setNormalization(event.payload);
          break;
        case 'CaptureAccess':
          store.setCaptureAccess(event.payload.state);
          break;
        case 'Pong':
          break;
      }
    });

    return () => {
      unsubConnection();
      unsubEvents();
    };
  }, []);

  return {
    connected: store.daemonConnected,
    sendRequest: window.daemon.sendRequest,
  };
}

function formatBytes(bytes: number): string {
  if (bytes < 1024) return `${bytes} B`;
  if (bytes < 1024 * 1024) return `${(bytes / 1024).toFixed(1)} KB`;
  if (bytes < 1024 * 1024 * 1024) return `${(bytes / (1024 * 1024)).toFixed(1)} MB`;
  return `${(bytes / (1024 * 1024 * 1024)).toFixed(1)} GB`;
}
