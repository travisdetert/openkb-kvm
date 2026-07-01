# 2. Bind peer identity to the TLS-presented certificate

Date: 2026-06-30

## Status

Accepted

## Context

Peers authenticate each other with a Trust-On-First-Use (TOFU) model: there is no
CA, so each daemon has a self-signed Ed25519 certificate, and the user approves a
peer's SHA-256 certificate fingerprint on first contact. Once approved, the
fingerprint is stored in `known_peers.toml` and every subsequent input injection,
focus hand-off, and edge crossing is gated on that trust.

The first implementation of this enforcement threaded a `cert_fingerprint` field
through the `Hello`/`HelloAck` wire messages and used that value for the trust
check. That value was **self-reported by the peer** and was never compared against
the certificate actually presented during the TLS handshake:

- the client's TLS verifier accepted any server certificate;
- the server used `with_no_client_auth()`, so an initiating peer presented no
  certificate at all;
- the fingerprint used for `is_trusted()` came straight off the wire.

Because a fingerprint is a hash of a *public* certificate — shown in the UI,
written to the log, and readable by simply connecting to a peer — it is not a
secret. An attacker on the LAN could therefore connect with a throwaway
certificate, claim a trusted peer's `machine_id` and fingerprint in the `Hello`
message, pass the trust check, and inject arbitrary keyboard/mouse input. The
authentication mechanism provided no actual authentication. (Found in the
pre-push security review of the TOFU enforcement work.)

## Decision

We will bind peer identity to the TLS session rather than to any self-reported
wire field.

- The identity of a peer is the SHA-256 fingerprint of the leaf certificate it
  **presents during the TLS handshake**, extracted via `peer_certificates()`
  after the handshake completes (`security::cert::fingerprint_presented`).
- Both directions must present a certificate: the client TLS config uses
  `with_client_auth_cert`, and the server requires one via a
  `ClientCertVerifier` (`with_client_cert_verifier`). A connection that presents
  no certificate is rejected.
- The `cert_fingerprint` field in `Hello`/`HelloAck` is ignored for trust
  decisions; the TLS-derived fingerprint is authoritative and is what the
  coordinator stores and checks against `known_peers`.
- Certificate fingerprints are computed over the certificate **DER** (the
  standard cert fingerprint, matching `openssl x509 -fingerprint -sha256`), so
  the value derived from the presented cert matches the value we advertise for
  our own cert.

We keep the TOFU model (accept any certificate at the TLS layer, then check its
fingerprint against user-approved trust) — the change is that the fingerprint is
now cryptographically tied to the key the peer proved possession of during the
handshake, so it cannot be spoofed by a peer that does not hold that key.

## Consequences

- Peer impersonation via a forged `Hello` fingerprint is closed: a peer must
  actually own the private key for the certificate whose fingerprint the user
  approved. A regression test
  (`tls_handshake::test_handshake_identity_is_tls_bound_not_self_reported`)
  pins this — a client claiming a bogus fingerprint is still identified by its
  real TLS cert.
- The fingerprint scheme changed from hashing the certificate PEM text to
  hashing the DER. Since the project is pre-release with no shipped installs,
  no migration is provided: any existing `known_peers.toml` entries and the
  displayed fingerprint values change, so peers must be re-approved once. This
  is acceptable now and would not be after v1 ships.
- Mutual client-certificate auth is now mandatory for peer connections; a client
  that presents no certificate can no longer connect. This is intended.
- Not addressed here (tracked as hardening, not a blocker): the Windows named-pipe
  IPC uses a default ACL. The exploitable write path (`AcceptPeer`) is limited to
  the pipe owner by the default DACL and remote clients are rejected by default,
  so an explicit owner-only security descriptor is deferred defense-in-depth.
</content>
</invoke>
