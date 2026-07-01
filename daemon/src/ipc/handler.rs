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
            UiRequest::JoinGroup { group_id } => {
                // Groups are a lightweight membership label (they do not gate
                // connections). Reflect the join back to the UI.
                let group_info = super::protocol::GroupInfo {
                    id: group_id,
                    name: format!("Group {}", &group_id.to_string()[..8]),
                    members: vec![self.machine_id.clone()],
                };
                let _ = self
                    .broadcast_tx
                    .send(DaemonEvent::GroupUpdated(group_info))
                    .await;
            }
            UiRequest::LeaveGroup { group_id } => {
                // Reflect the leave: broadcast the group with no local membership.
                let group_info = super::protocol::GroupInfo {
                    id: group_id,
                    name: String::new(),
                    members: vec![],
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

#[cfg(test)]
mod tests {
    use super::*;

    async fn setup() -> (RequestHandler, mpsc::Receiver<DaemonEvent>) {
        let (tx, rx) = mpsc::channel(32);
        let handler = RequestHandler::new("test-machine".into(), "test.local".into(), tx);
        (handler, rx)
    }

    #[tokio::test]
    async fn handle_ping_sends_pong() {
        let (handler, mut rx) = setup().await;
        handler.handle(UiRequest::Ping).await;
        let event = rx.recv().await.unwrap();
        assert!(matches!(event, DaemonEvent::Pong));
    }

    #[tokio::test]
    async fn handle_get_status_sends_status() {
        let (handler, mut rx) = setup().await;
        handler.handle(UiRequest::GetStatus).await;
        match rx.recv().await.unwrap() {
            DaemonEvent::Status(status) => {
                assert!(status.running);
                assert_eq!(status.machine_id, "test-machine");
                assert_eq!(status.hostname, "test.local");
                assert_eq!(status.focus_state, "local");
            }
            other => panic!("expected Status, got {:?}", other),
        }
    }

    #[tokio::test]
    async fn handle_get_devices_empty() {
        let (handler, mut rx) = setup().await;
        handler.handle(UiRequest::GetDevices).await;
        match rx.recv().await.unwrap() {
            DaemonEvent::DeviceList { devices } => {
                assert!(devices.is_empty());
            }
            other => panic!("expected DeviceList, got {:?}", other),
        }
    }

    #[tokio::test]
    async fn handle_simulate_peer_adds_to_devices() {
        let (handler, mut rx) = setup().await;
        handler.handle(UiRequest::SimulatePeer {
            hostname: "fake.local".into(),
            address: "192.168.1.100:29800".into(),
            screen_width: 2560,
            screen_height: 1440,
        }).await;

        // Should emit PeerDiscovered then PeerConnected
        let event1 = rx.recv().await.unwrap();
        assert!(matches!(event1, DaemonEvent::PeerDiscovered(_)));
        let event2 = rx.recv().await.unwrap();
        assert!(matches!(event2, DaemonEvent::PeerConnected(_)));

        // Peer should now appear in the peer map
        let binding = handler.peers();
        let peers = binding.lock().await;
        assert_eq!(peers.len(), 1);
        let peer = peers.values().next().unwrap();
        assert_eq!(peer.hostname, "fake.local");
        assert!(peer.connected);
    }

    #[tokio::test]
    async fn handle_simulate_peer_disconnect() {
        let (handler, mut rx) = setup().await;

        // First add a peer
        handler.handle(UiRequest::SimulatePeer {
            hostname: "fake.local".into(),
            address: "192.168.1.100:29800".into(),
            screen_width: 1920,
            screen_height: 1080,
        }).await;
        // Drain the discovery events
        let _ = rx.recv().await.unwrap();
        let _ = rx.recv().await.unwrap();

        // Get the machine_id
        let machine_id = {
            let binding = handler.peers();
            let peers = binding.lock().await;
            peers.keys().next().unwrap().clone()
        };

        // Disconnect
        handler.handle(UiRequest::SimulatePeerDisconnect { machine_id: machine_id.clone() }).await;

        let event1 = rx.recv().await.unwrap();
        assert!(matches!(event1, DaemonEvent::PeerDisconnected { .. }));
        let event2 = rx.recv().await.unwrap();
        assert!(matches!(event2, DaemonEvent::PeerLost { .. }));

        // Peer should be removed
        let binding = handler.peers();
        let peers = binding.lock().await;
        assert!(peers.is_empty());
    }

    #[tokio::test]
    async fn handle_create_group() {
        let (handler, mut rx) = setup().await;
        handler.handle(UiRequest::CreateGroup { name: "test-group".into() }).await;
        match rx.recv().await.unwrap() {
            DaemonEvent::GroupUpdated(info) => {
                assert_eq!(info.name, "test-group");
                assert_eq!(info.members.len(), 1);
                assert_eq!(info.members[0], "test-machine");
            }
            other => panic!("expected GroupUpdated, got {:?}", other),
        }
    }

    #[tokio::test]
    async fn handle_get_status_includes_connected_peers() {
        let (handler, mut rx) = setup().await;

        // Add a connected peer
        handler.handle(UiRequest::SimulatePeer {
            hostname: "peer.local".into(),
            address: "10.0.0.1:29800".into(),
            screen_width: 1920,
            screen_height: 1080,
        }).await;
        let _ = rx.recv().await;
        let _ = rx.recv().await;

        // Now check status
        handler.handle(UiRequest::GetStatus).await;
        match rx.recv().await.unwrap() {
            DaemonEvent::Status(status) => {
                assert_eq!(status.connected_peers.len(), 1);
                assert_eq!(status.connected_peers[0].hostname, "peer.local");
            }
            other => panic!("expected Status, got {:?}", other),
        }
    }

    #[tokio::test]
    async fn handle_disconnect_nonexistent_peer_is_noop() {
        let (handler, mut rx) = setup().await;
        handler.handle(UiRequest::SimulatePeerDisconnect {
            machine_id: "nonexistent".into(),
        }).await;
        // No events should be sent
        assert!(rx.try_recv().is_err());
    }
}
