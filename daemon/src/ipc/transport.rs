//! Platform-appropriate local IPC transport.
//!
//! macOS/Linux use a Unix domain socket at a filesystem path. Windows uses a
//! named pipe (`\\.\pipe\openkb-kvm`). Both ends speak the same newline-delimited
//! JSON protocol, so the only platform difference is how a listener is bound and
//! how connections are accepted — captured here behind [`IpcListener`] /
//! [`IpcStream`].

use anyhow::Result;
use std::pin::Pin;
use std::task::{Context, Poll};
use tokio::io::{AsyncRead, AsyncWrite, ReadBuf};

#[cfg(unix)]
use tokio::net::{UnixListener, UnixStream};

#[cfg(windows)]
use tokio::net::windows::named_pipe::{NamedPipeServer, ServerOptions};

/// A single accepted IPC connection. Implements [`AsyncRead`]/[`AsyncWrite`] so
/// the protocol loop can treat both backends identically.
pub enum IpcStream {
    #[cfg(unix)]
    Unix(UnixStream),
    #[cfg(windows)]
    Pipe(NamedPipeServer),
}

impl AsyncRead for IpcStream {
    fn poll_read(
        self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &mut ReadBuf<'_>,
    ) -> Poll<std::io::Result<()>> {
        match self.get_mut() {
            #[cfg(unix)]
            IpcStream::Unix(s) => Pin::new(s).poll_read(cx, buf),
            #[cfg(windows)]
            IpcStream::Pipe(s) => Pin::new(s).poll_read(cx, buf),
        }
    }
}

impl AsyncWrite for IpcStream {
    fn poll_write(
        self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &[u8],
    ) -> Poll<std::io::Result<usize>> {
        match self.get_mut() {
            #[cfg(unix)]
            IpcStream::Unix(s) => Pin::new(s).poll_write(cx, buf),
            #[cfg(windows)]
            IpcStream::Pipe(s) => Pin::new(s).poll_write(cx, buf),
        }
    }

    fn poll_flush(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<std::io::Result<()>> {
        match self.get_mut() {
            #[cfg(unix)]
            IpcStream::Unix(s) => Pin::new(s).poll_flush(cx),
            #[cfg(windows)]
            IpcStream::Pipe(s) => Pin::new(s).poll_flush(cx),
        }
    }

    fn poll_shutdown(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<std::io::Result<()>> {
        match self.get_mut() {
            #[cfg(unix)]
            IpcStream::Unix(s) => Pin::new(s).poll_shutdown(cx),
            #[cfg(windows)]
            IpcStream::Pipe(s) => Pin::new(s).poll_shutdown(cx),
        }
    }
}

/// A bound IPC endpoint that yields [`IpcStream`] connections via [`accept`](Self::accept).
pub enum IpcListener {
    #[cfg(unix)]
    Unix(UnixListener),
    #[cfg(windows)]
    Pipe {
        name: String,
        /// The pre-created server instance awaiting the next client. A fresh
        /// instance is created after each accept so concurrent clients connect.
        server: Option<NamedPipeServer>,
    },
}

impl IpcListener {
    /// Bind the endpoint. On Unix `endpoint` is a filesystem socket path; on
    /// Windows it is a named-pipe path such as `\\.\pipe\openkb-kvm`.
    pub fn bind(endpoint: &str) -> Result<Self> {
        #[cfg(unix)]
        {
            // Remove a stale socket file and ensure the parent directory exists.
            let _ = std::fs::remove_file(endpoint);
            if let Some(parent) = std::path::Path::new(endpoint).parent() {
                std::fs::create_dir_all(parent)?;
            }
            let listener = UnixListener::bind(endpoint)?;
            // Private to this user whatever directory it lands in; `accept`
            // also checks each client's uid (ADR 0025).
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(endpoint, std::fs::Permissions::from_mode(0o600))?;
            Ok(IpcListener::Unix(listener))
        }
        #[cfg(windows)]
        {
            let server = ServerOptions::new()
                .first_pipe_instance(true)
                .create(endpoint)?;
            Ok(IpcListener::Pipe {
                name: endpoint.to_string(),
                server: Some(server),
            })
        }
    }

    /// Accept the next client connection.
    pub async fn accept(&mut self) -> Result<IpcStream> {
        match self {
            #[cfg(unix)]
            IpcListener::Unix(listener) => loop {
                let (stream, _addr) = listener.accept().await?;
                // Another account's process never gets as far as authenticating.
                let ours = unsafe { libc::geteuid() };
                match stream.peer_cred() {
                    Ok(cred) if cred.uid() == ours => return Ok(IpcStream::Unix(stream)),
                    Ok(cred) => tracing::warn!("IPC client rejected: uid {} is not ours ({})", cred.uid(), ours),
                    Err(e) => tracing::warn!("IPC client rejected: no peer credentials ({})", e),
                }
            },
            #[cfg(windows)]
            IpcListener::Pipe { name, server } => {
                let connected = server
                    .take()
                    .expect("pipe server instance always present between accepts");
                connected.connect().await?;
                // Prepare the next instance so a subsequent client can connect
                // while this one is being serviced.
                *server = Some(ServerOptions::new().create(&*name)?);
                Ok(IpcStream::Pipe(connected))
            }
        }
    }
}
