//! Uses Unix-domain-socket IPC test helpers; not applicable on Windows.
#![cfg(unix)]

mod common;

use openkb_kvm_daemon::input::translate::PeerOs;
use std::sync::Arc;
use std::time::Duration;

use futures::{SinkExt, StreamExt};
use tokio::net::TcpStream;
use tokio::sync::mpsc;
use tokio_rustls::TlsConnector;
use tokio_util::codec::Framed;

use openkb_kvm_daemon::net::codec::MessageCodec;
use openkb_kvm_daemon::net::connection::{PeerConnectionHandle, PeerEvent, PeerStream};
use openkb_kvm_daemon::net::protocol::WireMessage;
use openkb_kvm_daemon::net::server::PeerServer;

use common::{generate_test_certs, install_crypto};

/// Build a TLS client connector that presents a client certificate (the server
/// now requires one — TOFU identity is bound to the presented cert) and
/// TOFU-accepts the server's. Reuses the daemon's own client config.
fn make_tls_connector() -> TlsConnector {
    install_crypto();
    let (cert, key) = generate_test_certs();
    let config = openkb_kvm_daemon::net::client::build_client_config(&cert, &key).unwrap();
    TlsConnector::from(Arc::new(config))
}

/// Start a PeerServer on port 0 (random), return the actual bound port and event receiver.
async fn start_server(
    machine_id: &str,
) -> (u16, mpsc::Receiver<PeerEvent>, tokio::task::JoinHandle<()>) {
    install_crypto();
    let (cert, key) = generate_test_certs();
    let (tx, rx) = mpsc::channel(64);

    // Bind to port 0 to get a random available port.
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();

    let server = PeerServer::new(
        port,
        machine_id.to_string(),
        "test-server.local".to_string(),
        1920,
        1080,
        "AA:BB:CC".to_string(),
        cert,
        key,
    )
    .unwrap();

    // Drop the listener we used to discover the port — the server will re-bind.
    drop(listener);

    let handle = tokio::spawn(async move {
        let _ = server.run(tx).await;
    });

    // Give the server a moment to start listening.
    tokio::time::sleep(Duration::from_millis(100)).await;

    (port, rx, handle)
}

/// Perform a raw TLS connection to the server, returning a framed stream.
async fn raw_tls_connect(port: u16) -> Framed<PeerStream, MessageCodec> {
    let stream = TcpStream::connect(format!("127.0.0.1:{}", port))
        .await
        .unwrap();
    stream.set_nodelay(true).unwrap();
    let connector = make_tls_connector();
    let server_name = rustls::pki_types::ServerName::try_from("test.local").unwrap();
    let tls_stream = connector.connect(server_name, stream).await.unwrap();
    Framed::new(PeerStream::ClientTls(tls_stream), MessageCodec)
}

#[tokio::test]
async fn test_client_server_handshake() {
    let (port, mut rx, _handle) = start_server("server-1").await;

    let mut framed = raw_tls_connect(port).await;

    // Send Hello.
    framed
        .send(WireMessage::Hello {
            os: PeerOs::local(),
            machine_id: "client-1".into(),
            hostname: "client.local".into(),
            screen_width: 2560,
            screen_height: 1440,
            cert_fingerprint: String::new(),
            group_id: None,
        })
        .await
        .unwrap();

    // Receive HelloAck.
    let msg = framed.next().await.unwrap().unwrap();
    match msg {
        WireMessage::HelloAck {
            os: _,
            machine_id,
            hostname,
            ..
        } => {
            assert_eq!(machine_id, "server-1");
            assert_eq!(hostname, "test-server.local");
        }
        other => panic!("Expected HelloAck, got {:?}", other),
    }

    // Server should emit HandshakeComplete.
    let event = tokio::time::timeout(Duration::from_secs(2), rx.recv())
        .await
        .unwrap()
        .unwrap();
    match event {
        PeerEvent::HandshakeComplete {
            machine_id,
            hostname,
            is_initiator,
            ..
        } => {
            assert_eq!(machine_id, "client-1");
            assert_eq!(hostname, "client.local");
            assert!(!is_initiator); // server side
        }
        other => panic!("Expected HandshakeComplete, got {:?}", other),
    }
}

#[tokio::test]
async fn test_handshake_machine_id_exchange() {
    let (port, mut rx, _handle) = start_server("server-exchange").await;
    let mut framed = raw_tls_connect(port).await;

    framed
        .send(WireMessage::Hello {
            os: PeerOs::local(),
            machine_id: "peer-xyz".into(),
            hostname: "my-macbook.local".into(),
            screen_width: 3840,
            screen_height: 2160,
            cert_fingerprint: "AA:BB:CC".into(),
            group_id: None,
        })
        .await
        .unwrap();

    let ack = framed.next().await.unwrap().unwrap();
    match ack {
        WireMessage::HelloAck {
            os: _,
            machine_id,
            screen_width,
            screen_height,
            ..
        } => {
            assert_eq!(machine_id, "server-exchange");
            assert_eq!(screen_width, 1920);
            assert_eq!(screen_height, 1080);
        }
        other => panic!("Expected HelloAck, got {:?}", other),
    }

    // Verify the server captured the client's screen dimensions.
    let event = tokio::time::timeout(Duration::from_secs(2), rx.recv())
        .await
        .unwrap()
        .unwrap();
    match event {
        PeerEvent::HandshakeComplete {
            screen_width,
            screen_height,
            ..
        } => {
            assert_eq!(screen_width, 3840);
            assert_eq!(screen_height, 2160);
        }
        other => panic!("Expected HandshakeComplete, got {:?}", other),
    }
}

#[tokio::test]
async fn test_server_rejects_non_hello_first_message() {
    let (port, mut rx, _handle) = start_server("server-reject").await;
    let mut framed = raw_tls_connect(port).await;

    // Send Ping instead of Hello.
    framed.send(WireMessage::Ping(42)).await.unwrap();

    // Server should emit HandshakeFailed.
    let event = tokio::time::timeout(Duration::from_secs(2), rx.recv())
        .await
        .unwrap()
        .unwrap();
    match event {
        PeerEvent::HandshakeFailed { .. } => {}
        other => panic!("Expected HandshakeFailed, got {:?}", other),
    }
}

#[tokio::test]
async fn test_client_connection_refused() {
    install_crypto();
    // Try to connect to a port where nothing is listening.
    let result = TcpStream::connect("127.0.0.1:1").await;
    assert!(result.is_err());
}

#[tokio::test]
async fn test_message_exchange_after_handshake() {
    let (port, mut rx, _handle) = start_server("server-msg").await;

    // Do handshake.
    let mut framed = raw_tls_connect(port).await;
    framed
        .send(WireMessage::Hello {
            os: PeerOs::local(),
            machine_id: "client-msg".into(),
            hostname: "client.local".into(),
            screen_width: 1920,
            screen_height: 1080,
            cert_fingerprint: String::new(),
            group_id: None,
        })
        .await
        .unwrap();
    let _ = framed.next().await.unwrap().unwrap(); // HelloAck

    // Get the HandshakeComplete and spawn the connection handle.
    let event = tokio::time::timeout(Duration::from_secs(2), rx.recv())
        .await
        .unwrap()
        .unwrap();
    let (coord_tx, mut coord_rx) = mpsc::channel(64);
    match event {
        PeerEvent::HandshakeComplete {
            machine_id,
            hostname,
            address,
            screen_width,
            screen_height,
            framed: server_framed,
            ..
        } => {
            let handle = PeerConnectionHandle::spawn(
                machine_id,
                hostname,
                address,
                screen_width,
                screen_height,
                PeerOs::local(),
                server_framed,
                coord_tx,
            );

            // Send Ping from client, server handle should relay it as PeerEvent::Message.
            framed.send(WireMessage::Ping(99)).await.unwrap();

            let msg_event =
                tokio::time::timeout(Duration::from_secs(2), coord_rx.recv())
                    .await
                    .unwrap()
                    .unwrap();
            match msg_event {
                PeerEvent::Message { message, .. } => match message {
                    WireMessage::Ping(ts) => assert_eq!(ts, 99),
                    other => panic!("Expected Ping, got {:?}", other),
                },
                other => panic!("Expected Message, got {:?}", other),
            }

            // Send Pong back through the handle, client should receive it.
            handle.send(WireMessage::Pong(99)).await.unwrap();
            let response = tokio::time::timeout(Duration::from_secs(2), framed.next())
                .await
                .unwrap()
                .unwrap()
                .unwrap();
            match response {
                WireMessage::Pong(ts) => assert_eq!(ts, 99),
                other => panic!("Expected Pong, got {:?}", other),
            }
        }
        other => panic!("Expected HandshakeComplete, got {:?}", other),
    }
}

#[tokio::test]
async fn test_peer_disconnect_sends_event() {
    let (port, mut rx, _handle) = start_server("server-disc").await;

    let mut framed = raw_tls_connect(port).await;
    framed
        .send(WireMessage::Hello {
            os: PeerOs::local(),
            machine_id: "client-disc".into(),
            hostname: "client.local".into(),
            screen_width: 1920,
            screen_height: 1080,
            cert_fingerprint: String::new(),
            group_id: None,
        })
        .await
        .unwrap();
    let _ = framed.next().await.unwrap().unwrap();

    let event = tokio::time::timeout(Duration::from_secs(2), rx.recv())
        .await
        .unwrap()
        .unwrap();
    let (coord_tx, mut coord_rx) = mpsc::channel(64);
    match event {
        PeerEvent::HandshakeComplete {
            machine_id,
            hostname,
            address,
            screen_width,
            screen_height,
            framed: server_framed,
            ..
        } => {
            let _conn = PeerConnectionHandle::spawn(
                machine_id,
                hostname,
                address,
                screen_width,
                screen_height,
                PeerOs::local(),
                server_framed,
                coord_tx,
            );

            // Drop the client-side framed stream to simulate disconnect.
            drop(framed);

            // Should receive Disconnected event.
            let disc_event =
                tokio::time::timeout(Duration::from_secs(2), coord_rx.recv())
                    .await
                    .unwrap()
                    .unwrap();
            match disc_event {
                PeerEvent::Disconnected { machine_id } => {
                    assert_eq!(machine_id, "client-disc");
                }
                other => panic!("Expected Disconnected, got {:?}", other),
            }
        }
        other => panic!("Expected HandshakeComplete, got {:?}", other),
    }
}

#[tokio::test]
async fn test_heartbeat_tracking() {
    install_crypto();
    let (cert, key) = generate_test_certs();
    let (coord_tx, _coord_rx) = mpsc::channel(64);

    // We need a real framed stream, so set up a minimal TLS server/client pair.
    let server_config = {
        let certs = openkb_kvm_daemon::net::server::parse_certs(&cert).unwrap();
        let pkey = openkb_kvm_daemon::net::server::parse_key(&key).unwrap();
        let sc = rustls::ServerConfig::builder()
            .with_no_client_auth()
            .with_single_cert(certs, pkey)
            .unwrap();
        Arc::new(sc)
    };

    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();

    let acceptor = tokio_rustls::TlsAcceptor::from(server_config);

    // Spawn accept task.
    let accept_task = tokio::spawn(async move {
        let (stream, _) = listener.accept().await.unwrap();
        let tls = acceptor.accept(stream).await.unwrap();
        PeerStream::ServerTls(tls)
    });

    // Client connects.
    let tcp = TcpStream::connect(format!("127.0.0.1:{}", port))
        .await
        .unwrap();
    let connector = make_tls_connector();
    let server_name = rustls::pki_types::ServerName::try_from("test.local").unwrap();
    let _client_tls = connector.connect(server_name, tcp).await.unwrap();

    let server_stream = accept_task.await.unwrap();
    let framed = Framed::new(server_stream, MessageCodec);

    let mut handle = PeerConnectionHandle::spawn(
        "peer-hb".into(),
        "peer.local".into(),
        "127.0.0.1:0".into(),
        1920,
        1080,
        PeerOs::local(),
        framed,
        coord_tx,
    );

    assert!(handle.is_alive());

    // Simulate time passing by checking update_heartbeat resets.
    handle.update_heartbeat();
    assert!(handle.is_alive());
}

#[tokio::test]
async fn test_connect_to_peer_function() {
    let (port, mut rx, _handle) = start_server("server-ctpf").await;
    let (coord_tx, mut coord_rx) = mpsc::channel(64);

    // Use the actual connect_to_peer function.
    let (cert, key) = generate_test_certs();
    let client_config =
        Arc::new(openkb_kvm_daemon::net::client::build_client_config(&cert, &key).unwrap());
    openkb_kvm_daemon::net::client::connect_to_peer(
        client_config,
        &[format!("127.0.0.1:{}", port)],
        "client-ctpf",
        "client-host.local",
        2560,
        1440,
        "AA:BB:CC",
        coord_tx,
    )
    .await
    .unwrap();

    // Server side: HandshakeComplete.
    let server_event = tokio::time::timeout(Duration::from_secs(2), rx.recv())
        .await
        .unwrap()
        .unwrap();
    match server_event {
        PeerEvent::HandshakeComplete {
            machine_id,
            is_initiator,
            ..
        } => {
            assert_eq!(machine_id, "client-ctpf");
            assert!(!is_initiator);
        }
        other => panic!("Expected server HandshakeComplete, got {:?}", other),
    }

    // Client side: HandshakeComplete.
    let client_event = tokio::time::timeout(Duration::from_secs(2), coord_rx.recv())
        .await
        .unwrap()
        .unwrap();
    match client_event {
        PeerEvent::HandshakeComplete {
            machine_id,
            hostname,
            is_initiator,
            ..
        } => {
            assert_eq!(machine_id, "server-ctpf");
            assert_eq!(hostname, "test-server.local");
            assert!(is_initiator);
        }
        other => panic!("Expected client HandshakeComplete, got {:?}", other),
    }
}

/// mDNS advertises every address a peer has, and some are dead (a deprecated
/// ULA prefix, a refused port). Dialling must fall through to the next address
/// instead of failing — or hanging — on the first.
#[tokio::test]
async fn test_connect_falls_through_dead_addresses() {
    let (port, _rx, _handle) = start_server("server-fallthrough").await;
    let (coord_tx, mut coord_rx) = mpsc::channel(64);

    // A port nothing listens on: bind, note the port, drop the listener.
    let dead = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let dead_addr = dead.local_addr().unwrap().to_string();
    drop(dead);
    let good_addr = format!("127.0.0.1:{}", port);

    let (cert, key) = generate_test_certs();
    let client_config =
        Arc::new(openkb_kvm_daemon::net::client::build_client_config(&cert, &key).unwrap());
    openkb_kvm_daemon::net::client::connect_to_peer(
        client_config,
        &[dead_addr, good_addr.clone()],
        "client-fallthrough",
        "client-host.local",
        2560,
        1440,
        "AA:BB:CC",
        coord_tx,
    )
    .await
    .expect("should connect via the second address");

    match tokio::time::timeout(Duration::from_secs(2), coord_rx.recv()).await.unwrap().unwrap() {
        PeerEvent::HandshakeComplete { address, .. } => assert_eq!(address, good_addr),
        other => panic!("Expected HandshakeComplete, got {:?}", other),
    }
}

/// Security regression: the peer identity fingerprint reported to the coordinator
/// must be derived from the certificate presented during the TLS handshake — NOT
/// from the self-reported `cert_fingerprint` field in the Hello message (which a
/// malicious peer can set to a trusted peer's value to impersonate it). See the
/// TOFU-bypass finding fixed in ADR 0002.
#[tokio::test]
async fn test_handshake_identity_is_tls_bound_not_self_reported() {
    let (port, mut rx, _handle) = start_server("server-bind").await;
    let (coord_tx, _coord_rx) = mpsc::channel(64);

    // The client presents this certificate over TLS...
    let (cert, key) = generate_test_certs();
    let der = openkb_kvm_daemon::net::server::parse_certs(&cert).unwrap();
    let expected_fp = openkb_kvm_daemon::security::cert::fingerprint_cert(&der[0]);
    let client_config =
        Arc::new(openkb_kvm_daemon::net::client::build_client_config(&cert, &key).unwrap());

    // ...but claims a completely different fingerprint in its Hello.
    let bogus_claim = "AA:BB:CC:DD:EE:FF:00:11:22:33:44:55:66:77:88:99";
    openkb_kvm_daemon::net::client::connect_to_peer(
        client_config,
        &[format!("127.0.0.1:{}", port)],
        "impersonator",
        "impersonator.local",
        2560,
        1440,
        bogus_claim,
        coord_tx,
    )
    .await
    .unwrap();

    let event = tokio::time::timeout(Duration::from_secs(2), rx.recv())
        .await
        .unwrap()
        .unwrap();
    match event {
        PeerEvent::HandshakeComplete { cert_fingerprint, .. } => {
            // The coordinator sees the TLS-presented cert's fingerprint, and the
            // self-reported claim is ignored — so it cannot be spoofed.
            assert_eq!(
                cert_fingerprint, expected_fp,
                "identity must be the TLS-presented cert fingerprint"
            );
            assert_ne!(
                cert_fingerprint, bogus_claim,
                "self-reported Hello fingerprint must not be trusted"
            );
        }
        other => panic!("Expected HandshakeComplete, got {:?}", other),
    }
}

/// A peer reaching this machine over IPv6 must complete the full handshake.
///
/// This is a regression test for a bug that silently prevented pairing on any
/// IPv6-enabled LAN: mDNS advertises the interface's IPv6 addresses, peers dial
/// those first, and the listener was bound to `0.0.0.0`, so every attempt was
/// refused. It looked exactly like a firewall problem. TCP reachability alone
/// isn't enough to assert here — the whole TLS + Hello/HelloAck exchange has to
/// survive the address family.
#[tokio::test]
async fn handshake_completes_over_ipv6() {
    let (port, mut rx, _server) = start_server("ipv6-server").await;

    // Establish whether this host does IPv6 at all, *independently* of our
    // server. Without this split, the old IPv4-only bind would simply make the
    // connection fail and the test would skip — passing green on exactly the
    // bug it exists to catch.
    if std::net::TcpListener::bind("[::1]:0").is_err() {
        eprintln!("skipping: IPv6 loopback is unavailable on this host");
        return;
    }

    // From here a failure is ours, not the machine's.
    let stream = TcpStream::connect(format!("[::1]:{}", port))
        .await
        .expect("the peer listener must accept IPv6 — mDNS advertises IPv6 addresses");
    stream.set_nodelay(true).unwrap();

    let connector = make_tls_connector();
    let server_name = rustls::pki_types::ServerName::try_from("test.local").unwrap();
    let tls_stream = connector.connect(server_name, stream).await.unwrap();
    let mut framed = Framed::new(PeerStream::ClientTls(tls_stream), MessageCodec);

    framed
        .send(WireMessage::Hello {
            os: PeerOs::local(),
            machine_id: "ipv6-client".into(),
            hostname: "client.local".into(),
            screen_width: 1920,
            screen_height: 1080,
            cert_fingerprint: "DD:EE:FF".into(),
            group_id: None,
        })
        .await
        .unwrap();

    let event = tokio::time::timeout(Duration::from_secs(5), rx.recv())
        .await
        .expect("handshake over IPv6 timed out")
        .expect("channel closed");

    match event {
        PeerEvent::HandshakeComplete { machine_id, address, .. } => {
            assert_eq!(machine_id, "ipv6-client");
            assert!(
                address.contains("::1") || address.contains("127.0.0.1"),
                "unexpected peer address: {}",
                address
            );
        }
        other => panic!("expected HandshakeComplete over IPv6, got {:?}", other),
    }
}
