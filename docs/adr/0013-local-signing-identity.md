# 13. Sign the installed Mac app with a local identity

Date: 2026-09-29

## Status

Accepted — **Implemented 2026-09-29**. Resolves the "permissions on every
rebuild" cost of [ADR 0012](0012-installed-tray-app-with-login-item.md).

## Context

The installed app was signed ad hoc. macOS ties Accessibility and Input
Monitoring grants to an app's *designated requirement*, and for an ad-hoc
signature that is the code hash — different on every build. So every update
silently revoked both grants: the app started, logged "Failed to create
CGEventTap", and the machine dropped out of the desk until someone found the
right System Settings pane again. With three machines updated from git, that is
a re-grant per Mac per change.

A Developer ID certificate would fix it, but costs an Apple Developer
membership and buys distribution, which this private fleet does not need.

## Decision

Each Mac gets a **self-signed code-signing identity** in its login keychain,
created once by `scripts/setup-signing.sh`, and `scripts/install-app.sh` signs
with it when present (ad hoc otherwise). The signed app's designated
requirement becomes

```
identifier "com.openkb.kvm" and certificate leaf = H"<this Mac's cert hash>"
```

which no rebuild changes, so macOS keeps the grants across updates.

The certificate is never added to a trust store — macOS reports it as not
trusted, and that is correct: it vouches for nothing to anyone, it only names
the app to this Mac. It never leaves the machine.

## Alternatives considered

- **Developer ID signing.** Rejected for now: paid membership, notarisation,
  and a secret to manage — for a benefit (Gatekeeper-clean distribution) this
  fleet does not use. The release workflow would need it; this does not block it.
- **One shared certificate copied to both Macs.** Rejected: copying a private
  key between machines is a secret to move and protect, and a per-machine
  identity is just as stable.
- **Keep ad hoc and re-grant.** Rejected: that is the problem.

## Consequences

- **Positive:** permissions are granted once per Mac, after the first signed
  install, and survive every update after.
- **Accepted cost:** one more grant on each Mac, when moving from the ad-hoc
  build to the first signed one (a different identity to macOS).
- **Gotcha — clear the ad-hoc records first.** Re-adding the app in System
  Settings did not replace every stored record: tccd kept the ad-hoc build's
  code-hash requirement for `kTCCServicePostEvent` and logged *"Failed to match
  existing code requirement"*, so the tap still failed. Run
  `tccutil reset All com.openkb.kvm` once, then grant — the new records bind to
  the certificate and survive updates. `setup-signing.sh` now does the reset.
- **Note:** the certificate expires in ten years; `setup-signing.sh` would need
  re-running, followed by one re-grant.
