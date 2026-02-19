use anyhow::Result;
use futures::{SinkExt, StreamExt};
use tokio::net::TcpListener;
use tokio::sync::mpsc;
use tokio_util::codec::Framed;
use tracing::{error, info, warn};

use super::codec::MessageCodec;
use super::connection::PeerEvent;
use super::protocol::WireMessage;

/// P2P server that listens for incoming peer connections.
pub struct PeerServer {
    port: u16,
    local_machine_id: String,
    local_hostname: String,
    local_screen_width: u32,
    local_screen_height: u32,
}

impl PeerServer {
    pub fn new(
        port: u16,
        local_machine_id: String,
        local_hostname: String,
        local_screen_width: u32,
        local_screen_height: u32,
    ) -> Self {
        Self {
            port,
            local_machine_id,
            local_hostname,
            local_screen_width,
            local_screen_height,
        }
    }

    /// Run the TCP listener. Accepted connections perform Hello/HelloAck handshake,
    /// then send a HandshakeComplete event to the coordinator with the framed stream.
    pub async fn run(self, coordinator_tx: mpsc::Sender<PeerEvent>) -> Result<()> {
        let listener = TcpListener::bind(format!("0.0.0.0:{}", self.port)).await?;
        info!("Peer server listening on port {}", self.port);

        loop {
            let (stream, addr) = listener.accept().await?;
            stream.set_nodelay(true)?;
            info!("Incoming peer connection from {}", addr);

            let coord_tx = coordinator_tx.clone();
            let local_machine_id = self.local_machine_id.clone();
            let local_hostname = self.local_hostname.clone();
            let local_sw = self.local_screen_width;
            let local_sh = self.local_screen_height;

            tokio::spawn(async move {
                if let Err(e) = handle_inbound(
                    stream,
                    addr.to_string(),
                    local_machine_id,
                    local_hostname,
                    local_sw,
                    local_sh,
                    coord_tx,
                )
                .await
                {
                    error!("Inbound connection from {} failed: {}", addr, e);
                }
            });
        }
    }
}

async fn handle_inbound(
    stream: tokio::net::TcpStream,
    addr: String,
    local_machine_id: String,
    local_hostname: String,
    local_screen_width: u32,
    local_screen_height: u32,
    coordinator_tx: mpsc::Sender<PeerEvent>,
) -> Result<()> {
    let mut framed = Framed::new(stream, MessageCodec);

    // Wait for Hello from the connecting peer.
    let first_msg = framed
        .next()
        .await
        .ok_or_else(|| anyhow::anyhow!("Connection closed before Hello"))??;

    let (peer_machine_id, peer_hostname, peer_sw, peer_sh) = match first_msg {
        WireMessage::Hello {
            machine_id,
            hostname,
            screen_width,
            screen_height,
            ..
        } => {
            info!(
                "Received Hello from {} ({}) - {}x{}",
                hostname, machine_id, screen_width, screen_height
            );
            (machine_id, hostname, screen_width, screen_height)
        }
        other => {
            warn!("Expected Hello, got {:?}", other);
            return Err(anyhow::anyhow!("Expected Hello message"));
        }
    };

    // Send HelloAck.
    framed
        .send(WireMessage::HelloAck {
            machine_id: local_machine_id,
            hostname: local_hostname,
            screen_width: local_screen_width,
            screen_height: local_screen_height,
            cert_fingerprint: String::new(),
        })
        .await?;

    info!("Sent HelloAck to {} ({})", peer_hostname, peer_machine_id);

    // Send the completed handshake to the coordinator so it can spawn
    // the connection handler and store it.
    let _ = coordinator_tx
        .send(PeerEvent::HandshakeComplete {
            machine_id: peer_machine_id,
            hostname: peer_hostname,
            address: addr,
            screen_width: peer_sw,
            screen_height: peer_sh,
            framed,
        })
        .await;

    Ok(())
}
