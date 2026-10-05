export interface PeerInfo {
  machine_id: string;
  hostname: string;
  address: string;
  connected: boolean;
  screen_width: number;
  screen_height: number;
}

export interface ScreenRect {
  machine_id: string;
  x: number;
  y: number;
  width: number;
  height: number;
  /** Its monitors, relative to this rect (ADR 0043). */
  monitors?: MonitorRect[];
}

/** A monitor within its machine's screen. */
export interface MonitorRect {
  x: number;
  y: number;
  width: number;
  height: number;
}

export interface DaemonStatus {
  running: boolean;
  machine_id: string;
  hostname: string;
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
  | { type: 'PeerAuthRequest'; payload: AuthRequest }
  | { type: 'FileTransferProgress'; payload: FileTransferProgress }
  | { type: 'FileTransferComplete'; payload: { transfer_id: string; filename: string } }
  | { type: 'Error'; payload: { message: string } }
  | { type: 'InputEvent'; payload: InputEventInfo }
  | { type: 'Pong' }
  | { type: 'DeviceList'; payload: { devices: PeerInfo[] } }
  | { type: 'ArrangementUpdated'; payload: { screens: ScreenRect[] } }
  | { type: 'ControlledBy'; payload: { machine_id: string | null; hostname: string | null } }
  | { type: 'FocusChanged'; payload: { focus: string } }
  | { type: 'ShowDebugPanel' }
  | { type: 'Normalization'; payload: NormalizationInfo }
  | { type: 'CaptureAccess'; payload: { state: CaptureAccess } };

/** Whether this machine may capture its own input (GNOME portal, ADR 0027). */
export type CaptureAccess = 'granted' | 'waiting' | 'declined' | 'unavailable';

// Normalization settings and measurements (ADR 0023).
export interface PeerNormalization {
  machine_id: string;
  pointer_speed: number;
  points_per_mm: number | null;
  cursor_mm: number | null;
  /** What motion to this peer is multiplied by, all settings applied. */
  motion_factor: number;
}

export interface NormalizationInfo {
  match_physical_size: boolean;
  match_cursor_size: boolean;
  points_per_mm: number | null;
  cursor_mm: number | null;
  peers: PeerNormalization[];
}

// UI request types (matching Rust UiRequest enum).
export type UiRequest =
  | { type: 'GetStatus' }
  | { type: 'Ping' }
  | { type: 'GetDevices' }
  | { type: 'ConnectPeer'; payload: { address: string } }
  | { type: 'DisconnectPeer'; payload: { machine_id: string } }
  | { type: 'AcceptPeer'; payload: { machine_id: string; fingerprint: string } }
  | { type: 'RejectPeer'; payload: { machine_id: string } }
  | { type: 'ForgetPeer'; payload: { machine_id: string } }
  | { type: 'UpdateArrangement'; payload: { screens: ScreenRect[] } }
  | { type: 'SendFile'; payload: { peer_id: string; path: string } }
  | { type: 'BroadcastShowDebugPanel' }
  | { type: 'GetNormalization' }
  | { type: 'SetPointerSpeed'; payload: { machine_id: string; speed: number } }
  | { type: 'SetNormalization'; payload: { match_physical_size: boolean; match_cursor_size: boolean } }
  | { type: 'GetCaptureAccess' }
  | { type: 'RequestCaptureAccess' };

/** A pairing question from the daemon (security plan H3). */
export interface AuthRequest {
  machine_id: string;
  hostname: string;
  fingerprint: string;
  /** Six digits both machines show; they must match. */
  pairing_code?: string;
  /** A machine trusted before presented a different key. */
  key_changed?: boolean;
}
