use std::collections::HashMap;
use std::sync::Arc;
use tokio::sync::{mpsc, Mutex};
use tracing::info;

use super::protocol::{DaemonEvent, DaemonStatus, PeerInfo, UiRequest};

/// Handles UI requests and produces daemon events.
pub struct RequestHandler {
    machine_id: String,
    hostname: String,
    broadcast_tx: mpsc::Sender<DaemonEvent>,
    /// Known peers (discovered + connected).
    peers: Arc<Mutex<HashMap<String, PeerInfo>>>,
}

impl RequestHandler {
    pub fn new(
        machine_id: String,
        hostname: String,
        broadcast_tx: mpsc::Sender<DaemonEvent>,
    ) -> Self {
        Self {
            machine_id,
            hostname,
            broadcast_tx,
            peers: Arc::new(Mutex::new(HashMap::new())),
        }
    }

    pub fn peers(&self) -> Arc<Mutex<HashMap<String, PeerInfo>>> {
        self.peers.clone()
    }

    pub async fn handle(&self, request: UiRequest) {
        info!("Handling UI request: {:?}", request);

        match request {
            UiRequest::Ping => {
                let _ = self.broadcast_tx.send(DaemonEvent::Pong).await;
            }
            UiRequest::GetStatus => {
                // Fallback: coordinator in main.rs handles this with real state,
                // but provide a basic response for standalone handler usage (tests).
                let peers = self.peers.lock().await;
                let connected_peers: Vec<PeerInfo> =
                    peers.values().filter(|p| p.connected).cloned().collect();
                let status = DaemonStatus {
                    running: true,
                    machine_id: self.machine_id.clone(),
                    hostname: self.hostname.clone(),
                    groups: vec![],
                    connected_peers,
                    screen_width: 0,
                    screen_height: 0,
                    focus_state: "local".to_string(),
                    uptime_secs: 0,
                };
                let _ = self.broadcast_tx.send(DaemonEvent::Status(status)).await;
            }
            UiRequest::GetDiagnostics => {
                // Handled by coordinator in main.rs where real state lives.
                info!("GetDiagnostics not available outside coordinator");
            }
            UiRequest::GetDevices => {
                let peers = self.peers.lock().await;
                let devices: Vec<PeerInfo> = peers.values().cloned().collect();
                let _ = self
                    .broadcast_tx
                    .send(DaemonEvent::DeviceList { devices })
                    .await;
            }
            UiRequest::CreateGroup { name } => {
                let group_id = uuid::Uuid::new_v4();
                let group_info = super::protocol::GroupInfo {
                    id: group_id,
                    name,
                    members: vec![self.machine_id.clone()],
                };
                let _ = self
                    .broadcast_tx
                    .send(DaemonEvent::GroupUpdated(group_info))
                    .await;
            }
            UiRequest::SimulatePeer {
                hostname,
                address,
                screen_width,
                screen_height,
            } => {
                let machine_id = uuid::Uuid::new_v4().to_string();
                let peer = PeerInfo {
                    machine_id: machine_id.clone(),
                    hostname: hostname.clone(),
                    address,
                    connected: true,
                    group_id: None,
                    screen_width,
                    screen_height,
                };
                self.peers.lock().await.insert(machine_id.clone(), peer.clone());
                info!("Simulated peer added: {} ({})", hostname, machine_id);

                // Broadcast discovery + connection events so the UI updates live.
                let _ = self
                    .broadcast_tx
                    .send(DaemonEvent::PeerDiscovered(peer.clone()))
                    .await;
                let _ = self
                    .broadcast_tx
                    .send(DaemonEvent::PeerConnected(peer))
                    .await;
            }
            UiRequest::SimulatePeerDisconnect { machine_id } => {
                if let Some(peer) = self.peers.lock().await.remove(&machine_id) {
                    info!("Simulated peer removed: {} ({})", peer.hostname, machine_id);
                    let _ = self
                        .broadcast_tx
                        .send(DaemonEvent::PeerDisconnected {
                            machine_id: machine_id.clone(),
                        })
                        .await;
                    let _ = self
                        .broadcast_tx
                        .send(DaemonEvent::PeerLost { machine_id })
                        .await;
                }
            }
            _ => {
                info!("Unhandled request (will be implemented in later phases): {:?}", request);
            }
        }
    }
}
