use std::net::{IpAddr, SocketAddr};

use anyhow::Result;
use mdns_sd::{ServiceDaemon, ServiceEvent, ServiceInfo};
use tokio::sync::mpsc;
use tracing::{debug, info};
use uuid::Uuid;

const SERVICE_TYPE: &str = "_openkb-kvm._tcp.local.";

/// Discovered peer information from mDNS.
#[derive(Debug, Clone)]
pub struct DiscoveredPeer {
    pub machine_id: String,
    pub hostname: String,
    /// Every usable `ip:port` the peer advertised, best first (see
    /// [`rank_addresses`]). Connecting tries them in order.
    pub addresses: Vec<String>,
    pub group_id: Option<Uuid>,
}

impl DiscoveredPeer {
    /// The preferred address, for display.
    pub fn address(&self) -> &str {
        self.addresses.first().map(String::as_str).unwrap_or("")
    }
}

/// Order a peer's advertised addresses by how likely they are to work, and drop
/// the ones that cannot.
///
/// mDNS hands over *every* address on every interface as an unordered set, and
/// some of them are dead: macOS keeps advertising a **deprecated** ULA prefix
/// (`fd..`) long after the router stopped routing it, and a link-local `fe80::`
/// address is useless without the scope id mDNS doesn't carry. Picking one at
/// random — which is what taking the set's first element did — meant a restart
/// could land on a dead address and hang there.
///
/// Order: private IPv4, other IPv4, global IPv6, ULA IPv6. Link-local and
/// loopback are dropped.
pub fn rank_addresses<'a>(addrs: impl IntoIterator<Item = &'a IpAddr>, port: u16) -> Vec<String> {
    let rank = |ip: &IpAddr| -> Option<u8> {
        match ip {
            IpAddr::V4(v4) if v4.is_loopback() || v4.is_link_local() || v4.is_unspecified() => None,
            IpAddr::V4(v4) if v4.is_private() => Some(0),
            IpAddr::V4(_) => Some(1),
            IpAddr::V6(v6) => {
                let seg0 = v6.segments()[0];
                if v6.is_loopback() || v6.is_unspecified() || (seg0 & 0xffc0) == 0xfe80 {
                    None
                } else if (seg0 & 0xfe00) == 0xfc00 {
                    Some(3)
                } else {
                    Some(2)
                }
            }
        }
    };
    let mut ranked: Vec<(u8, IpAddr)> = addrs
        .into_iter()
        .filter_map(|ip| rank(ip).map(|r| (r, *ip)))
        .collect();
    ranked.sort();
    ranked
        .into_iter()
        .map(|(_, ip)| SocketAddr::new(ip, port).to_string())
        .collect()
}

/// mDNS discovery service for finding peers on the LAN.
pub struct DiscoveryService {
    machine_id: String,
    hostname: String,
    port: u16,
    group_id: Option<Uuid>,
}

impl DiscoveryService {
    pub fn new(machine_id: String, hostname: String, port: u16, group_id: Option<Uuid>) -> Self {
        Self {
            machine_id,
            hostname,
            port,
            group_id,
        }
    }

    /// Register this machine and browse for peers.
    pub async fn run(
        &self,
        discovered_tx: mpsc::Sender<DiscoveryEvent>,
    ) -> Result<()> {
        let mdns = ServiceDaemon::new()?;

        // Register our service.
        let instance_name = format!("openkb-{}", &self.machine_id[..8]);
        let mut properties = vec![
            ("machine_id".to_string(), self.machine_id.clone()),
            ("hostname".to_string(), self.hostname.clone()),
        ];
        if let Some(ref gid) = self.group_id {
            properties.push(("group_id".to_string(), gid.to_string()));
        }

        let mdns_hostname = service_host_name(&self.machine_id);

        let service_info = ServiceInfo::new(
            SERVICE_TYPE,
            &instance_name,
            &mdns_hostname,
            "",
            self.port,
            properties.as_slice(),
        )?
        .enable_addr_auto();

        mdns.register(service_info)?;
        info!("Registered mDNS service: {}", instance_name);

        // Browse for peers.
        let receiver = mdns.browse(SERVICE_TYPE)?;
        info!("Browsing for peers via mDNS");

        let machine_id = self.machine_id.clone();
        tokio::task::spawn_blocking(move || {
            while let Ok(event) = receiver.recv() {
                match event {
                    ServiceEvent::ServiceResolved(info) => {
                        let peer_machine_id = info
                            .get_properties()
                            .get("machine_id")
                            .map(|v| v.val_str().to_string())
                            .unwrap_or_default();

                        if peer_machine_id == machine_id {
                            continue; // Skip ourselves.
                        }

                        let group_id = info
                            .get_properties()
                            .get("group_id")
                            .and_then(|v| Uuid::parse_str(v.val_str()).ok());

                        let addresses = rank_addresses(info.get_addresses(), info.get_port());
                        if addresses.is_empty() {
                            debug!("Peer {} advertised no usable address", peer_machine_id);
                            continue;
                        }

                        let peer_hostname = info
                            .get_properties()
                            .get("hostname")
                            .map(|v| v.val_str().to_string())
                            .unwrap_or_else(|| info.get_hostname().trim_end_matches('.').to_string());

                        let peer = DiscoveredPeer {
                            machine_id: peer_machine_id,
                            hostname: peer_hostname,
                            addresses,
                            group_id,
                        };

                        info!("Discovered peer: {} at {}", peer.hostname, peer.addresses.join(", "));
                        let _ = discovered_tx.blocking_send(DiscoveryEvent::Found(peer));
                    }
                    ServiceEvent::ServiceRemoved(_type, fullname) => {
                        debug!("Peer removed: {}", fullname);
                        let _ = discovered_tx.blocking_send(DiscoveryEvent::Lost(fullname));
                    }
                    ServiceEvent::SearchStarted(ty) => {
                        info!("mDNS search started for: {}", ty);
                    }
                    ServiceEvent::ServiceFound(ty, fullname) => {
                        info!("mDNS service found: {} (type: {})", fullname, ty);
                    }
                    other => {
                        debug!("mDNS event: {:?}", other);
                    }
                }
            }
        });

        Ok(())
    }
}

#[derive(Debug)]
pub enum DiscoveryEvent {
    Found(DiscoveredPeer),
    Lost(String),
}

/// The mDNS host name our service record points at: `openkb-<machine id>.local.`
///
/// It must not be the machine's own name. This used to be the first label of
/// the hostname — `framework.local.` — which is exactly the name avahi (and
/// Bonjour) already publish for the machine. Two responders claiming one name
/// is a conflict: on framework avahi gave way the moment the app started at
/// login and renamed the machine `framework-2.local`, so `framework.local`
/// stopped resolving; on studio it put an invented `studio.local` on the
/// network. Peers connect by the record's addresses and show the `hostname`
/// TXT property, so nothing depends on this name being friendly.
pub fn service_host_name(machine_id: &str) -> String {
    let id: String = machine_id
        .chars()
        .filter(|c| c.is_ascii_alphanumeric())
        .take(12)
        .collect::<String>()
        .to_ascii_lowercase();
    format!("openkb-{}.local.", if id.is_empty() { "peer" } else { id.as_str() })
}

#[cfg(test)]
mod host_name_tests {
    use super::*;

    #[test]
    fn the_service_never_claims_the_machines_own_mdns_name() {
        let name = service_host_name("89836dfa-d051-4f8d-97f9-048b26350ec2");
        assert_eq!(name, "openkb-89836dfad051.local.");
        // What avahi/Bonjour publish for the machine itself:
        assert_ne!(name, "framework.local.");
    }

    #[test]
    fn an_empty_id_still_gives_a_valid_name() {
        assert_eq!(service_host_name(""), "openkb-peer.local.");
    }
}

#[cfg(test)]
mod rank_tests {
    use super::*;

    fn ip(s: &str) -> IpAddr {
        s.parse().unwrap()
    }

    #[test]
    fn prefers_ipv4_then_global_v6_then_ula_and_drops_link_local() {
        let addrs = [
            ip("fd62:2f29:9d85:42ad:4a9:6290:2518:f7d9"),
            ip("fe80::8650:84e3:34b7:cc38"),
            ip("2600:1700:dbd4:10:4d9:669:30e:70d7"),
            ip("192.168.1.64"),
        ];
        assert_eq!(
            rank_addresses(&addrs, 29800),
            vec![
                "192.168.1.64:29800".to_string(),
                "[2600:1700:dbd4:10:4d9:669:30e:70d7]:29800".to_string(),
                "[fd62:2f29:9d85:42ad:4a9:6290:2518:f7d9]:29800".to_string(),
            ]
        );
    }

    #[test]
    fn nothing_usable_yields_empty() {
        let addrs = [ip("fe80::1"), ip("127.0.0.1"), ip("::1")];
        assert!(rank_addresses(&addrs, 1).is_empty());
    }
}
