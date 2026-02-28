export interface PeerInfo {
  machine_id: string;
  hostname: string;
  address: string;
  connected: boolean;
  group_id?: string;
  screen_width: number;
  screen_height: number;
}

export interface GroupInfo {
  id: string;
  name: string;
  members: string[];
}

export interface ScreenRect {
  machine_id: string;
  x: number;
  y: number;
  width: number;
  height: number;
}

export interface DaemonStatus {
  running: boolean;
  machine_id: string;
  hostname: string;
  groups: GroupInfo[];
  connected_peers: PeerInfo[];
  screen_width: number;
  screen_height: number;
}

export interface FileTransferProgress {
  transfer_id: string;
  filename: string;
  bytes_sent: number;
  bytes_total: number;
}

export interface InputEventInfo {
  event_type: string;
  detail: string;
}

// Daemon event types (matching Rust DaemonEvent enum).
export type DaemonEvent =
  | { type: 'Status'; payload: DaemonStatus }
  | { type: 'PeerDiscovered'; payload: PeerInfo }
  | { type: 'PeerLost'; payload: { machine_id: string } }
  | { type: 'PeerConnected'; payload: PeerInfo }
  | { type: 'PeerDisconnected'; payload: { machine_id: string } }
  | { type: 'PeerAuthRequest'; payload: { machine_id: string; hostname: string; fingerprint: string } }
  | { type: 'GroupUpdated'; payload: GroupInfo }
  | { type: 'FileTransferProgress'; payload: FileTransferProgress }
  | { type: 'FileTransferComplete'; payload: { transfer_id: string; filename: string } }
  | { type: 'Error'; payload: { message: string } }
  | { type: 'InputEvent'; payload: InputEventInfo }
  | { type: 'Pong' }
  | { type: 'DeviceList'; payload: { devices: PeerInfo[] } }
  | { type: 'ArrangementUpdated'; payload: { screens: ScreenRect[] } }
  | { type: 'FocusChanged'; payload: { focus: string } }
  | { type: 'ShowDebugPanel' };

// UI request types (matching Rust UiRequest enum).
export type UiRequest =
  | { type: 'GetStatus' }
  | { type: 'Ping' }
  | { type: 'GetDevices' }
  | { type: 'CreateGroup'; payload: { name: string } }
  | { type: 'JoinGroup'; payload: { group_id: string } }
  | { type: 'LeaveGroup'; payload: { group_id: string } }
  | { type: 'ConnectPeer'; payload: { address: string } }
  | { type: 'DisconnectPeer'; payload: { machine_id: string } }
  | { type: 'AcceptPeer'; payload: { machine_id: string; fingerprint: string } }
  | { type: 'RejectPeer'; payload: { machine_id: string } }
  | { type: 'UpdateArrangement'; payload: { screens: ScreenRect[] } }
  | { type: 'SendFile'; payload: { peer_id: string; path: string } }
  | { type: 'BroadcastShowDebugPanel' };
