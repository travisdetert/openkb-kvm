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

#[cfg(test)]
mod tests {
    use super::*;

    fn make_peer(id: &str, trusted: bool) -> KnownPeer {
        KnownPeer {
            machine_id: id.to_string(),
            hostname: format!("{}.local", id),
            fingerprint: format!("AA:BB:CC:{}", id),
            trusted,
        }
    }

    fn make_known_peers(peers: Vec<KnownPeer>) -> KnownPeers {
        let mut map = HashMap::new();
        for p in peers {
            map.insert(p.machine_id.clone(), p);
        }
        KnownPeers { peers: map }
    }

    #[test]
    fn test_is_known_returns_true_for_existing_peer() {
        let kp = make_known_peers(vec![make_peer("abc", true)]);
        assert!(kp.is_known("abc"));
    }

    #[test]
    fn test_is_known_returns_false_for_unknown_peer() {
        let kp = make_known_peers(vec![make_peer("abc", true)]);
        assert!(!kp.is_known("xyz"));
    }

    #[test]
    fn test_is_known_empty() {
        let kp = KnownPeers { peers: HashMap::new() };
        assert!(!kp.is_known("abc"));
    }

    #[test]
    fn test_is_trusted_true_when_trusted_and_fingerprint_matches() {
        let kp = make_known_peers(vec![make_peer("abc", true)]);
        assert!(kp.is_trusted("abc", "AA:BB:CC:abc"));
    }

    #[test]
    fn test_is_trusted_false_when_not_trusted() {
        let kp = make_known_peers(vec![make_peer("abc", false)]);
        assert!(!kp.is_trusted("abc", "AA:BB:CC:abc"));
    }

    #[test]
    fn test_is_trusted_false_when_fingerprint_mismatch() {
        let kp = make_known_peers(vec![make_peer("abc", true)]);
        assert!(!kp.is_trusted("abc", "WRONG:FINGERPRINT"));
    }

    #[test]
    fn test_is_trusted_false_for_unknown_peer() {
        let kp = make_known_peers(vec![make_peer("abc", true)]);
        assert!(!kp.is_trusted("xyz", "AA:BB:CC:abc"));
    }

    #[test]
    fn test_insert_peer_in_memory() {
        let mut kp = KnownPeers { peers: HashMap::new() };
        let peer = make_peer("new-peer", true);
        kp.peers.insert(peer.machine_id.clone(), peer);
        assert!(kp.is_known("new-peer"));
        assert!(kp.is_trusted("new-peer", "AA:BB:CC:new-peer"));
    }

    #[test]
    fn test_remove_peer_in_memory() {
        let mut kp = make_known_peers(vec![make_peer("abc", true), make_peer("def", true)]);
        kp.peers.remove("abc");
        assert!(!kp.is_known("abc"));
        assert!(kp.is_known("def"));
    }

    #[test]
    fn test_known_peers_serde_roundtrip() {
        let kp = make_known_peers(vec![make_peer("abc", true), make_peer("def", false)]);
        let toml_str = toml::to_string_pretty(&kp).unwrap();
        let deserialized: KnownPeers = toml::from_str(&toml_str).unwrap();
        assert_eq!(deserialized.peers.len(), 2);
        assert!(deserialized.is_trusted("abc", "AA:BB:CC:abc"));
        assert!(!deserialized.is_trusted("def", "AA:BB:CC:def")); // not trusted
    }
}
