use anyhow::Result;
use tokio::net::TcpListener;
use tracing::info;

/// P2P server that listens for incoming peer connections.
pub struct PeerServer {
    port: u16,
}

impl PeerServer {
    pub fn new(port: u16) -> Self {
        Self { port }
    }

    pub async fn run(&self) -> Result<()> {
        let listener = TcpListener::bind(format!("0.0.0.0:{}", self.port)).await?;
        info!("Peer server listening on port {}", self.port);

        loop {
            let (stream, addr) = listener.accept().await?;
            stream.set_nodelay(true)?;
            info!("Incoming peer connection from {}", addr);

            tokio::spawn(async move {
                // TLS handshake + Hello exchange will be implemented in Phase 3.
                info!("Peer connection handler stub for {}", addr);
            });
        }
    }
}
