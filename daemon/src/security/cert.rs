use anyhow::Result;
use rcgen::{CertificateParams, KeyPair};
use rustls::pki_types::CertificateDer;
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
        let config_dir = crate::config::config_dir();
        // Tighten the directory and anything already in it (key.pem was
        // written world-readable before 2026-10-03).
        match crate::config::secure_dir(&config_dir)? {
            0 => {}
            n => info!("Made {} file(s) in {} private to this user", n, config_dir.display()),
        }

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

        crate::config::write_private(&self.cert_path, cert_pem.as_bytes())?;
        crate::config::write_private(&self.key_path, key_pem.as_bytes())?;

        let fingerprint = compute_fingerprint(&cert_pem);
        info!("Generated certificate (fingerprint: {})", fingerprint);

        Ok((cert_pem, key_pem, fingerprint))
    }
}

/// Fingerprint a certificate from its PEM text by hashing the DER bytes of the
/// leaf certificate. Using the DER (not the PEM text) makes this value identical
/// to one derived independently from the certificate a peer presents during the
/// TLS handshake — the binding that makes TOFU meaningful. Falls back to hashing
/// the raw input when it is not parseable as PEM (keeps test vectors well-defined).
fn compute_fingerprint(cert_pem: &str) -> String {
    match first_cert_der(cert_pem) {
        Some(der) => fingerprint_bytes(&der),
        None => fingerprint_bytes(cert_pem.as_bytes()),
    }
}

/// SHA-256 fingerprint (uppercase, colon-separated hex) of a DER-encoded
/// certificate — the standard cert fingerprint, matching
/// `openssl x509 -fingerprint -sha256`.
pub fn fingerprint_cert(cert: &CertificateDer<'_>) -> String {
    fingerprint_bytes(cert.as_ref())
}

/// Check the handshake signature (TLS 1.3 CertificateVerify) that proves the
/// peer holds the private key for the certificate it presented.
///
/// A certificate is public — every daemon hands its own to anyone who connects
/// — so the fingerprint identifies a peer only once this has passed. Until
/// 2026-10-03 both verifiers returned "valid" here unconditionally, and any LAN
/// host could replay a paired peer's certificate and be treated as that peer
/// (docs/security/pre-production-plan.md, C1; tests/attack_cert_replay.rs).
pub fn verify_possession(
    message: &[u8],
    cert: &CertificateDer<'_>,
    dss: &rustls::DigitallySignedStruct,
) -> Result<rustls::client::danger::HandshakeSignatureValid, rustls::Error> {
    rustls::crypto::verify_tls13_signature(
        message,
        cert,
        dss,
        &rustls::crypto::ring::default_provider().signature_verification_algorithms,
    )
}

/// TLS 1.2 is not offered (the configs pin TLS 1.3); refuse it outright
/// rather than leave a path whose signatures nobody checks.
pub fn refuse_tls12() -> rustls::Error {
    rustls::Error::General("TLS 1.2 is not supported".into())
}

/// Fingerprint of the leaf certificate a peer presented over TLS, or `None` if
/// the peer presented no certificate. This is the authoritative TOFU identity:
/// it is bound to the TLS session, unlike any self-reported wire field.
pub fn fingerprint_presented(certs: Option<&[CertificateDer<'_>]>) -> Option<String> {
    certs.and_then(|chain| chain.first()).map(fingerprint_cert)
}

fn first_cert_der(cert_pem: &str) -> Option<Vec<u8>> {
    let mut reader = std::io::Cursor::new(cert_pem.as_bytes());
    let der = rustls_pemfile::certs(&mut reader)
        .filter_map(|r| r.ok())
        .next()
        .map(|der| der.as_ref().to_vec());
    der
}

fn fingerprint_bytes(bytes: &[u8]) -> String {
    let hash = Sha256::digest(bytes);
    hash.iter()
        .map(|b| format!("{:02X}", b))
        .collect::<Vec<_>>()
        .join(":")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_fingerprint_format_colon_separated_hex() {
        let fp = compute_fingerprint("test cert content");
        // SHA-256 produces 32 bytes → 32 hex pairs joined by colons
        let parts: Vec<&str> = fp.split(':').collect();
        assert_eq!(parts.len(), 32);
        for part in &parts {
            assert_eq!(part.len(), 2);
            assert!(part.chars().all(|c| c.is_ascii_hexdigit()));
        }
    }

    #[test]
    fn test_fingerprint_uppercase_hex() {
        let fp = compute_fingerprint("hello");
        // All hex chars should be uppercase
        assert!(fp.chars().all(|c| c == ':' || c.is_ascii_uppercase() || c.is_ascii_digit()));
    }

    #[test]
    fn test_fingerprint_deterministic() {
        let fp1 = compute_fingerprint("same input");
        let fp2 = compute_fingerprint("same input");
        assert_eq!(fp1, fp2);
    }

    #[test]
    fn test_fingerprint_different_inputs_differ() {
        let fp1 = compute_fingerprint("input A");
        let fp2 = compute_fingerprint("input B");
        assert_ne!(fp1, fp2);
    }

    #[test]
    fn test_fingerprint_empty_input() {
        let fp = compute_fingerprint("");
        // SHA-256 of empty string is well-known
        assert!(fp.starts_with("E3:B0:C4:42:98:FC"));
    }

    #[test]
    fn test_fingerprint_known_value() {
        // SHA-256("abc") = ba7816bf 8f01cfea 414140de 5dae2223 b00361a3 96177a9c b410ff61 f20015ad
        let fp = compute_fingerprint("abc");
        assert!(fp.starts_with("BA:78:16:BF"));
    }
}
