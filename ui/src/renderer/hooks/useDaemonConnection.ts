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

  useEffect(() => {
    // Check initial connection status and request daemon info if already connected.
    window.daemon.getStatus().then(({ connected }) => {
      store.setDaemonConnected(connected);
      if (connected) {
        window.daemon.sendRequest({ type: 'GetStatus' });
        window.daemon.sendRequest({ type: 'GetDevices' });
      }
    });

    // Listen for connection changes.
    const unsubConnection = window.daemon.onConnectionChange(({ connected }) => {
      store.setDaemonConnected(connected);
      if (connected) {
        window.daemon.sendRequest({ type: 'GetStatus' });
      }
    });

    // Listen for daemon events.
    const unsubEvents = window.daemon.onDaemonEvent((event: DaemonEvent) => {
      switch (event.type) {
        case 'Status':
          store.setStatus(event.payload);
          break;
        case 'PeerDiscovered':
          store.addPeer(event.payload);
          break;
        case 'PeerLost':
          store.updatePeer(event.payload.machine_id, { connected: false });
          break;
        case 'PeerConnected':
          store.addPeer({ ...event.payload, connected: true });
          break;
        case 'PeerDisconnected':
          store.updatePeer(event.payload.machine_id, { connected: false });
          break;
        case 'PeerAuthRequest':
          store.addAuthRequest(event.payload);
          break;
        case 'GroupUpdated':
          store.updateGroup(event.payload);
          break;
        case 'FileTransferProgress':
          store.updateTransfer(event.payload);
          break;
        case 'FileTransferComplete':
          store.removeTransfer(event.payload.transfer_id);
          break;
        case 'Error':
          store.setError(event.payload.message);
          break;
        case 'DeviceList':
          store.setPeers(event.payload.devices);
          break;
        case 'ArrangementUpdated':
          store.setScreens(event.payload.screens);
          break;
        case 'FocusChanged':
          store.setFocusState(event.payload.focus);
          break;
        case 'ShowDebugPanel':
          store.setSelectedDevice(store.status?.machine_id ?? null);
          break;
        case 'Pong':
          // Connection alive.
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
