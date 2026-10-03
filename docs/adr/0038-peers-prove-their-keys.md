# 38. Peers prove they hold their keys; TLS 1.3 only

Date: 2026-10-03

## Status

Accepted — **Implemented 2026-10-03**. Makes good on ADR 0002, whose
session-bound identity this restores.

## Context

ADR 0002 identifies a peer by the fingerprint of the certificate it presents
in a mutually authenticated TLS handshake. The pre-production security review
(docs/security/pre-production-plan.md, **C1, Critical**) found that both
custom verifiers, `AcceptAnyCertVerifier` (client) and `AcceptAnyClientCert`
(server), returned "valid" from `verify_tls12_signature` and
`verify_tls13_signature` without checking anything.

So presenting a certificate proved nothing. A certificate is public: every
daemon hands its own to anyone who connects. Any LAN host could connect to
peer B, keep B's certificate, then present it to A with B's `machine_id`, and
be **treated as trusted B**. From there it could inject input, read and write
the clipboard, and send files. As a server, it would receive A's live
keystrokes when the cursor crossed to it. No pairing and no user action were
needed.

## Decision

- Both verifiers keep accepting any **issuer**, since there is no CA (TOFU).
  But they **verify the handshake signature** against the presented
  certificate, through `rustls::crypto::verify_tls13_signature` in
  `security::cert::verify_possession`.
- Both configs pin **TLS 1.3**. The `tls12` features are removed from
  `rustls` and `tokio-rustls`, so 1.2 is not compiled in, and the 1.2
  signature hook refuses outright.
- `tests/attack_cert_replay.rs` plays the attacker in both directions: a
  certificate presented with someone else's key. It failed against the old
  code (both directions were accepted) and passes now.

## Consequences

- Identity is what ADR 0002 meant it to be. The other findings that build on
  identity (H2 live-connection binding, H3 pairing code) can now be fixed on a
  sound base.
- Peers running 0.2.1 or earlier can still connect to fixed peers: they speak
  TLS 1.3 too, and their own keys are genuine. But they remain vulnerable to
  impersonation themselves until upgraded.
