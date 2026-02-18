use anyhow::Result;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::path::PathBuf;

/// Trust On First Use (TOFU) peer authentication.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct KnownPeers {
    pub peers: HashMap<String, KnownPeer>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct KnownPeer {
    pub machine_id: String,
    pub hostname: String,
    pub fingerprint: String,
    pub trusted: bool,
}

impl KnownPeers {
    pub fn load() -> Result<Self> {
        let path = known_peers_path();
        if path.exists() {
            let content = std::fs::read_to_string(&path)?;
            let peers: KnownPeers = toml::from_str(&content)?;
            Ok(peers)
        } else {
            Ok(KnownPeers {
                peers: HashMap::new(),
            })
        }
    }

    pub fn save(&self) -> Result<()> {
        let path = known_peers_path();
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        let content = toml::to_string_pretty(self)?;
        std::fs::write(&path, content)?;
        Ok(())
    }

    pub fn is_known(&self, machine_id: &str) -> bool {
        self.peers.contains_key(machine_id)
    }

    pub fn is_trusted(&self, machine_id: &str, fingerprint: &str) -> bool {
        self.peers
            .get(machine_id)
            .map(|p| p.trusted && p.fingerprint == fingerprint)
            .unwrap_or(false)
    }

    pub fn trust_peer(&mut self, peer: KnownPeer) -> Result<()> {
        self.peers.insert(peer.machine_id.clone(), peer);
        self.save()
    }

    pub fn remove_peer(&mut self, machine_id: &str) -> Result<()> {
        self.peers.remove(machine_id);
        self.save()
    }
}

fn known_peers_path() -> PathBuf {
    dirs::config_dir()
        .unwrap_or_else(|| PathBuf::from("~/.config"))
        .join("openkb-kvm")
        .join("known_peers.toml")
}
