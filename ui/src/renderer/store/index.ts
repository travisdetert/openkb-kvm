import { create } from 'zustand';
import type { DaemonStatus, PeerInfo, ScreenRect, FileTransferProgress, NormalizationInfo, CaptureAccess, AuthRequest } from '../types';

export interface LogEntry {
  id: number;
  time: string;
  level: 'info' | 'warn' | 'error' | 'success';
  message: string;
}

let logId = 0;

interface AppState {
  // Event log.
  eventLog: LogEntry[];
  addLog: (level: LogEntry['level'], message: string) => void;
  clearLog: () => void;

  // Connection state.
  daemonConnected: boolean;
  setDaemonConnected: (connected: boolean) => void;

  // Daemon status.
  status: DaemonStatus | null;
  setStatus: (status: DaemonStatus) => void;

  // Discovered and connected peers.
  peers: Map<string, PeerInfo>;
  addPeer: (peer: PeerInfo) => void;
  /** A peer seen by discovery: updates where it is reachable, never downgrades
   *  what the connection established (connected, screen size, name). */
  notePeerDiscovered: (peer: PeerInfo) => void;
  removePeer: (machineId: string) => void;
  updatePeer: (machineId: string, update: Partial<PeerInfo>) => void;
  setPeers: (peers: PeerInfo[]) => void;

  // Screen arrangement.
  screens: ScreenRect[];
  setScreens: (screens: ScreenRect[]) => void;

  // File transfers.
  transfers: Map<string, FileTransferProgress>;
  updateTransfer: (progress: FileTransferProgress) => void;
  removeTransfer: (transferId: string) => void;

  // Auth requests.
  authRequests: AuthRequest[];
  addAuthRequest: (req: AuthRequest) => void;
  removeAuthRequest: (machineId: string) => void;

  // Focus state from daemon.
  focusState: string;
  setFocusState: (focus: string) => void;

  // Pointer speed, physical-size and cursor-size matching (ADR 0023).
  normalization: NormalizationInfo | null;
  setNormalization: (info: NormalizationInfo) => void;

  // Input-capture access on this machine (ADR 0027); null until reported.
  captureAccess: CaptureAccess | null;
  setCaptureAccess: (state: CaptureAccess) => void;

  // Selected device (for detail panel).
  selectedDevice: string | null;
  setSelectedDevice: (id: string | null) => void;

  // Errors.
  lastError: string | null;
  setError: (error: string | null) => void;
}

export const useAppStore = create<AppState>((set) => ({
  eventLog: [],
  addLog: (level, message) =>
    set((state) => {
      const entry: LogEntry = {
        id: ++logId,
        time: new Date().toLocaleTimeString('en-US', { hour12: false, hour: '2-digit', minute: '2-digit', second: '2-digit' }),
        level,
        message,
      };
      // Keep last 200 entries.
      const log = [...state.eventLog, entry];
      if (log.length > 200) log.splice(0, log.length - 200);
      return { eventLog: log };
    }),
  clearLog: () => set({ eventLog: [] }),

  daemonConnected: false,
  setDaemonConnected: (connected) => set({ daemonConnected: connected }),

  status: null,
  // The status names every connected machine, including ones that connected
  // before this window was listening (and so never sent it PeerConnected).
  setStatus: (status) =>
    set((state) => {
      const peers = new Map(state.peers);
      (status.connected_peers ?? []).forEach((p) =>
        peers.set(p.machine_id, { ...peers.get(p.machine_id), ...p, connected: true }),
      );
      return { status, peers };
    }),

  peers: new Map(),
  addPeer: (peer) =>
    set((state) => {
      const peers = new Map(state.peers);
      peers.set(peer.machine_id, peer);
      return { peers };
    }),
  notePeerDiscovered: (peer) =>
    set((state) => {
      const peers = new Map(state.peers);
      const known = peers.get(peer.machine_id);
      peers.set(
        peer.machine_id,
        known
          ? {
              ...known,
              address: peer.address || known.address,
              hostname: peer.hostname || known.hostname,
              connected: known.connected || peer.connected,
              screen_width: peer.screen_width || known.screen_width,
              screen_height: peer.screen_height || known.screen_height,
            }
          : peer,
      );
      return { peers };
    }),
  removePeer: (machineId) =>
    set((state) => {
      const peers = new Map(state.peers);
      peers.delete(machineId);
      return { peers };
    }),
  updatePeer: (machineId, update) =>
    set((state) => {
      const peers = new Map(state.peers);
      const existing = peers.get(machineId);
      if (existing) {
        peers.set(machineId, { ...existing, ...update });
      }
      return { peers };
    }),
  setPeers: (peerList) =>
    set((state) => {
      const peers = new Map(state.peers);
      // Update existing and add new peers from the device list.
      peerList.forEach((p) => peers.set(p.machine_id, p));
      return { peers };
    }),

  screens: [],
  setScreens: (screens) => set({ screens }),

  transfers: new Map(),
  updateTransfer: (progress) =>
    set((state) => {
      const transfers = new Map(state.transfers);
      transfers.set(progress.transfer_id, progress);
      return { transfers };
    }),
  removeTransfer: (transferId) =>
    set((state) => {
      const transfers = new Map(state.transfers);
      transfers.delete(transferId);
      return { transfers };
    }),

  authRequests: [],
  addAuthRequest: (req) =>
    set((state) => ({
      // Dedupe by machine_id so a re-emitted request doesn't stack dialogs.
      authRequests: [
        ...state.authRequests.filter((r) => r.machine_id !== req.machine_id),
        req,
      ],
    })),
  removeAuthRequest: (machineId) =>
    set((state) => ({
      authRequests: state.authRequests.filter((r) => r.machine_id !== machineId),
    })),

  focusState: 'local',
  setFocusState: (focus) => set({ focusState: focus }),

  normalization: null,
  setNormalization: (info) => set({ normalization: info }),

  captureAccess: null,
  setCaptureAccess: (state) => set({ captureAccess: state }),

  selectedDevice: null,
  setSelectedDevice: (id) => set({ selectedDevice: id }),

  lastError: null,
  setError: (error) => set({ lastError: error }),
}));
