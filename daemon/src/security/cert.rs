use anyhow::Result;
use rcgen::{CertificateParams, KeyPair};
use sha2::{Digest, Sha256};
use std::path::PathBuf;
use tracing::info;

/// Manages TLS certificates for peer connections.
pub struct CertManager {
    cert_path: PathBuf,
    key_path: PathBuf,
}

impl CertManager {
    pub fn new() -> Result<Self> {
        let config_dir = dirs::config_dir()
            .unwrap_or_else(|| PathBuf::from("~/.config"))
            .join("openkb-kvm");
        std::fs::create_dir_all(&config_dir)?;

        Ok(Self {
            cert_path: config_dir.join("cert.pem"),
            key_path: config_dir.join("key.pem"),
        })
    }

    /// Load existing cert/key or generate new self-signed Ed25519 cert.
    pub fn ensure_cert(&self) -> Result<(String, String, String)> {
        if self.cert_path.exists() && self.key_path.exists() {
            let cert_pem = std::fs::read_to_string(&self.cert_path)?;
            let key_pem = std::fs::read_to_string(&self.key_path)?;
            let fingerprint = compute_fingerprint(&cert_pem);
            info!("Loaded existing certificate (fingerprint: {})", fingerprint);
            return Ok((cert_pem, key_pem, fingerprint));
        }

        info!("Generating new self-signed Ed25519 certificate");
        let key_pair = KeyPair::generate_for(&rcgen::PKCS_ED25519)?;
        let mut params = CertificateParams::new(vec!["openkb-kvm.local".to_string()])?;
        params.distinguished_name.push(
            rcgen::DnType::CommonName,
            rcgen::DnValue::Utf8String("OpenKB-KVM".to_string()),
        );

        let cert = params.self_signed(&key_pair)?;
        let cert_pem = cert.pem();
        let key_pem = key_pair.serialize_pem();

        std::fs::write(&self.cert_path, &cert_pem)?;
        std::fs::write(&self.key_path, &key_pem)?;

        let fingerprint = compute_fingerprint(&cert_pem);
        info!("Generated certificate (fingerprint: {})", fingerprint);

        Ok((cert_pem, key_pem, fingerprint))
    }
}

fn compute_fingerprint(cert_pem: &str) -> String {
    let hash = Sha256::digest(cert_pem.as_bytes());
    hash.iter()
        .map(|b| format!("{:02X}", b))
        .collect::<Vec<_>>()
        .join(":")
}
