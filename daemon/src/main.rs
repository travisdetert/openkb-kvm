mod config;
mod ipc;
mod input;
mod net;
mod discovery;
mod group;
mod screen;
mod transfer;
mod security;
mod clipboard;

use anyhow::Result;
use clap::Parser;
use tokio::sync::mpsc;
use tracing::{info, error};

use config::Config;
use ipc::handler::RequestHandler;
use ipc::IpcServer;

#[derive(Parser, Debug)]
#[command(name = "openkb-kvm", about = "Cross-platform keyboard/mouse sharing daemon")]
struct Args {
    /// Override the listen port
    #[arg(short, long)]
    port: Option<u16>,

    /// Override the IPC socket path
    #[arg(short, long)]
    socket: Option<String>,
}

#[tokio::main]
async fn main() -> Result<()> {
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| "openkb_kvm_daemon=debug,info".into()),
        )
        .init();

    let args = Args::parse();
    let mut config = Config::load()?;

    if let Some(port) = args.port {
        config.listen_port = port;
    }
    if let Some(socket) = args.socket {
        config.ipc_socket_path = socket;
    }

    let hostname = hostname::get()
        .map(|h| h.to_string_lossy().to_string())
        .unwrap_or_else(|_| "unknown".to_string());

    info!(
        "OpenKB-KVM daemon starting (machine_id={}, hostname={}, port={})",
        config.machine_id, hostname, config.listen_port
    );

    // Channel for UI requests → coordinator.
    let (ui_request_tx, mut ui_request_rx) = mpsc::channel(256);

    // Channel for coordinator → UI broadcast.
    let (broadcast_tx, broadcast_rx) = mpsc::channel(256);

    // Start IPC server.
    let ipc_server = IpcServer::new(config.ipc_socket_path.clone(), ui_request_tx);
    info!("IPC socket: {}", ipc_server.socket_path());

    tokio::spawn(async move {
        if let Err(e) = ipc_server.run(broadcast_rx).await {
            error!("IPC server error: {}", e);
        }
    });

    // Request handler (coordinator).
    let handler = RequestHandler::new(
        config.machine_id.clone(),
        hostname.clone(),
        broadcast_tx.clone(),
    );

    // Coordinator event loop.
    info!("Daemon ready, entering coordinator loop");
    loop {
        tokio::select! {
            Some(request) = ui_request_rx.recv() => {
                handler.handle(request).await;
            }
            _ = tokio::signal::ctrl_c() => {
                info!("Shutting down...");
                // Clean up socket file.
                let _ = std::fs::remove_file(&config.ipc_socket_path);
                break;
            }
        }
    }

    Ok(())
}
