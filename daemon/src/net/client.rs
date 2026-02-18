use anyhow::Result;
use tokio::net::TcpStream;
use tracing::info;

/// Connect to a peer.
pub async fn connect_to_peer(address: &str) -> Result<TcpStream> {
    info!("Connecting to peer at {}", address);
    let stream = TcpStream::connect(address).await?;
    stream.set_nodelay(true)?;
    info!("Connected to peer at {}", address);
    Ok(stream)
}
