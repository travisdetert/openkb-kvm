import { create } from 'zustand';
import type { DaemonStatus, PeerInfo, GroupInfo, ScreenRect, FileTransferProgress } from '../types';

interface AppState {
  // Connection state.
  daemonConnected: boolean;
  setDaemonConnected: (connected: boolean) => void;

  // Daemon status.
  status: DaemonStatus | null;
  setStatus: (status: DaemonStatus) => void;

  // Discovered and connected peers.
  peers: Map<string, PeerInfo>;
  addPeer: (peer: PeerInfo) => void;
  removePeer: (machineId: string) => void;
  updatePeer: (machineId: string, update: Partial<PeerInfo>) => void;
  setPeers: (peers: PeerInfo[]) => void;

  // Groups.
  groups: GroupInfo[];
  updateGroup: (group: GroupInfo) => void;

  // Screen arrangement.
  screens: ScreenRect[];
  setScreens: (screens: ScreenRect[]) => void;

  // File transfers.
  transfers: Map<string, FileTransferProgress>;
  updateTransfer: (progress: FileTransferProgress) => void;
  removeTransfer: (transferId: string) => void;

  // Auth requests.
  authRequests: Array<{ machine_id: string; hostname: string; fingerprint: string }>;
  addAuthRequest: (req: { machine_id: string; hostname: string; fingerprint: string }) => void;
  removeAuthRequest: (machineId: string) => void;

  // Focus state from daemon.
  focusState: string;
  setFocusState: (focus: string) => void;

  // Selected device (for detail panel).
  selectedDevice: string | null;
  setSelectedDevice: (id: string | null) => void;

  // Errors.
  lastError: string | null;
  setError: (error: string | null) => void;
}

export const useAppStore = create<AppState>((set) => ({
  daemonConnected: false,
  setDaemonConnected: (connected) => set({ daemonConnected: connected }),

  status: null,
  setStatus: (status) => set({ status }),

  peers: new Map(),
  addPeer: (peer) =>
    set((state) => {
      const peers = new Map(state.peers);
      peers.set(peer.machine_id, peer);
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

  groups: [],
  updateGroup: (group) =>
    set((state) => {
      const idx = state.groups.findIndex((g) => g.id === group.id);
      const groups = [...state.groups];
      if (idx >= 0) {
        groups[idx] = group;
      } else {
        groups.push(group);
      }
      return { groups };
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
      authRequests: [...state.authRequests, req],
    })),
  removeAuthRequest: (machineId) =>
    set((state) => ({
      authRequests: state.authRequests.filter((r) => r.machine_id !== machineId),
    })),

  focusState: 'local',
  setFocusState: (focus) => set({ focusState: focus }),

  selectedDevice: null,
  setSelectedDevice: (id) => set({ selectedDevice: id }),

  lastError: null,
  setError: (error) => set({ lastError: error }),
}));
