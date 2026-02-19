use anyhow::Result;
use futures::{SinkExt, StreamExt};
use tokio::net::TcpStream;
use tokio::sync::mpsc;
use tokio_util::codec::Framed;
use tracing::{info, warn};

use super::codec::MessageCodec;
use super::connection::PeerEvent;
use super::protocol::WireMessage;

/// Connect to a peer, perform Hello/HelloAck handshake, and send
/// a HandshakeComplete event to the coordinator.
pub async fn connect_to_peer(
    address: &str,
    local_machine_id: &str,
    local_hostname: &str,
    local_screen_width: u32,
    local_screen_height: u32,
    coordinator_tx: mpsc::Sender<PeerEvent>,
) -> Result<()> {
    info!("Connecting to peer at {}", address);
    let stream = TcpStream::connect(address).await?;
    stream.set_nodelay(true)?;
    info!("TCP connected to peer at {}", address);

    let mut framed = Framed::new(stream, MessageCodec);

    // Send Hello.
    framed
        .send(WireMessage::Hello {
            machine_id: local_machine_id.to_string(),
            hostname: local_hostname.to_string(),
            screen_width: local_screen_width,
            screen_height: local_screen_height,
            cert_fingerprint: String::new(),
            group_id: None,
        })
        .await?;

    info!("Sent Hello to {}", address);

    // Wait for HelloAck.
    let response = framed
        .next()
        .await
        .ok_or_else(|| anyhow::anyhow!("Connection closed before HelloAck"))??;

    let (peer_machine_id, peer_hostname, peer_sw, peer_sh) = match response {
        WireMessage::HelloAck {
            machine_id,
            hostname,
            screen_width,
            screen_height,
            ..
        } => {
            info!(
                "Received HelloAck from {} ({}) - {}x{}",
                hostname, machine_id, screen_width, screen_height
            );
            (machine_id, hostname, screen_width, screen_height)
        }
        other => {
            warn!("Expected HelloAck, got {:?}", other);
            return Err(anyhow::anyhow!("Expected HelloAck message"));
        }
    };

    // Send the completed handshake to the coordinator.
    let _ = coordinator_tx
        .send(PeerEvent::HandshakeComplete {
            machine_id: peer_machine_id,
            hostname: peer_hostname,
            address: address.to_string(),
            screen_width: peer_sw,
            screen_height: peer_sh,
            framed,
        })
        .await;

    Ok(())
}
