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
    pub address: String,
    pub port: u16,
    pub group_id: Option<Uuid>,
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

        // mDNS requires the hostname to end with ".local."
        let mdns_hostname = if self.hostname.ends_with(".local.") {
            self.hostname.clone()
        } else {
            let base = self.hostname.split('.').next().unwrap_or(&self.hostname);
            format!("{}.local.", base)
        };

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

                        let addresses = info.get_addresses();
                        let addr = addresses.iter().next().map(|a| a.to_string()).unwrap_or_default();

                        let peer_hostname = info
                            .get_properties()
                            .get("hostname")
                            .map(|v| v.val_str().to_string())
                            .unwrap_or_else(|| info.get_hostname().trim_end_matches('.').to_string());

                        let peer = DiscoveredPeer {
                            machine_id: peer_machine_id,
                            hostname: peer_hostname,
                            address: addr,
                            port: info.get_port(),
                            group_id,
                        };

                        info!("Discovered peer: {} at {}:{}", peer.hostname, peer.address, peer.port);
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
