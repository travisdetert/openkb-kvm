# Pre-production security plan

Date: 2026-10-03 · Status: **Phase 0 done (v0.2.2); Phase 1 mostly done; Phase 2 open; Phase 3 started (3.1, 3.6 bumps)** · Reviewed v0.2.1 / `main` at `3fab49d`

| Phase 0 item | Finding | Status | How we know |
|---|---|---|---|
| 0.1 | C1 | **fixed** (ADR 0038) | tested: `tests/attack_cert_replay.rs` — both directions failed before, pass now |
| 0.2 | H1 | **fixed** (ADR 0039) | tested: `ui/src/main/page-trust.test.ts` |
| 0.3 | M1 | **fixed** | tested: `config::tests::write_private_*`, `secure_dir_repairs_world_readable_files` |
| 0.4 | H4 | **fixed** (ADR 0040) | tested: `clipboard::tests::concealed_*`, `emptied_*`; live on a macOS pasteboard (`live_marker`); Windows/X11 compile-checked only |
| 0.5 | M13, L (logs) | **fixed** | tested: `tests/no_keystroke_logs.rs` (shown to fail when a keystroke log is reintroduced) |
| 0.6 | docs | **done** | docs/security.md, SECURITY.md corrected; reporting channel pending a public repo |

| Phase 1 item | Finding | Status | How we know |
|---|---|---|---|
| 1.1 | H2 | **fixed** (ADR 0041) | tested: `security::pairing::tests::untrusted_cannot_*`, `accept_does_not_transfer_*` (decision functions; the coordinator wiring is reviewed, not end-to-end tested) |
| 1.2 | H3 | **fixed** (ADR 0041, commit-then-reveal) | tested: `nothing_is_revealed_before_the_peer_commits`, `a_reveal_that_does_not_open_the_commitment_is_refused`, `the_code_depends_on_both_nonces`, `a_changed_key_is_*`, `abandoned_runs_cannot_be_retried_indefinitely`; attack against the real binary: `tests/attack_pairing_retry.rs` (8/8 reveals without the budget, 3 with it); live: two daemons show the same code, and a new one on reconnect. A first fingerprint-only design was grindable and was caught by review before commit. **Not yet** checked by a person comparing codes across two real machines |
| 1.3 | M7 | **fixed** (ADR 0041) | live: two local daemons — accept → trusted → Forget → removed from the trust store |
| 1.4 | M2 | **partly**: cooldown (ADR 0042) and the persistent indicator done | tested: `a_peer_cannot_reseize_control_*`, `control-indicator.test.ts`. While a peer drives this machine: "◀ name" in the macOS menu bar, the tray tooltip and a top menu line (`ControlledBy`). Lock screen: **control allowed** (ADR 0050) — unlocking through the KVM is wanted; listed under accepted risks |
| 1.5 | M3 | **fixed** (ADR 0042) | tested: `input::held::tests::*`. Per-OS release of a held modifier not exercised on hardware |
| 1.6 | M5, M6 | **fixed** (ADR 0042) | tested: `attack_slowloris`, `a_giant_length_prefix_*`, `handshake_slots_*`, `a_spoofed_advert_cannot_redirect_*` |
| 1.7 | M4 | **partly** (ADR 0042) | tested: `offers_are_bounded_*`, `invisible_format_characters_are_refused`, `received_files_are_quarantined_on_macos`. **Open:** accept prompt |
| 1.9 | review | **fixed** | each connection has an id (`PeerConnectionHandle::conn_id`) stamped on every `Message`/`Disconnected`; the coordinator drops events from a connection that is not the peer's current one. tested: `focus_state::test_focus_enter_from_peer` asserts the id |
| 1.8 | L | **partly** | done: duplicate `ConnectPeer` skipped. **Open:** no `DisplayInfo`/`Layout` to unpaired peers, pairing-prompt rate limit, `RestartRequest` confirmation, escape-hotkey order |

| Phase 3 item | Finding | Status | How we know |
|---|---|---|---|
| 3.1 | M11 | **partly** (2026-11-26) | `cargo build --locked` in `install-app.sh`, `release-local.sh`, `build-daemon.sh`, CI and the release workflow; `npm ci` in `install-app.sh` (release already used it). electron-builder failures now stop the script: progress lines go through `only()`, and `pipefail` keeps electron-builder's exit status (checked: a failing producer exits 1, a filter with no matches does not). **Open:** the Linux release still builds in a predictable remote `/tmp` path |
| 3.6 | M8 | **partly** (2026-11-26) | bumped: Electron 44.5.1 → 44.9.1 (GHSA-jr5w-w6x2-84p9, ships in the app), rustls 0.23.46, rustls-webpki 0.103.17, tokio 1.51.6, rustix 1.1.6, vitest 3 → 4 (clears the two critical `tinypool` advisories), vite 6.4.6, undici. `npm audit`: 6 moderate left, all `minimatch` inside electron-builder (build tool only; the fix needs a major electron-builder). Unmaintained, no fixed version: `bincode` (M9), `rustls-pemfile`, `pin-utils`, `zvariant`/`zbus_names` (via the Linux portal stack). **Open:** CI gate, Dependabot, replacing `rustls-pemfile` |

> People treat tools like this as vulnerability vectors, and they are not wrong.
> A software KVM is, by construction, a **keylogger plus remote control**. It sees
> every keystroke, holds the OS permission to drive any app, listens on the
> network, and copies the clipboard between machines.
>
> The precedent is real. Barrier shipped unauthenticated crashes and an auth
> bypass (CVE-2021-42072…42076). Synergy sent traffic in plaintext by default
> for years.
>
> This plan treats **OpenKB-KVM itself as the asset an attacker wants**, not
> only the data passing through it.

This review found that **v0.2.1 is not safe on an untrusted network**. Two
holes need nothing more than access to the network or the user account (C1, H1
below). Each has a small fix.

## How this was reviewed

| Method | Scope | Result |
|---|---|---|
| Three independent code reviews (read-only) | peer trust & network · data & local surfaces · supply chain & release | 30+ findings. The ones marked *verified* below were re-read in the code before inclusion |
| `gitleaks dir` + `gitleaks git` | working tree (1.1 GB) + all 207 commits | no secrets |
| `osv-scanner scan source -r .` | Cargo + npm lockfiles | 5 advisories (below); 0 in shipped npm deps |
| `npm audit --omit=dev` | shipped JS deps | 0 |
| `semgrep --config auto` | daemon/src, ui/src, scripts, ui/build | 0 |

This was a review **by us**: the same team and the same assumptions. It is not
assurance. See [How we will know](#how-we-will-know) and
[Exit criteria](#exit-criteria-for-production).

## Threat model

```mermaid
flowchart LR
    subgraph LAN["Network (LAN, café Wi-Fi, hotel)"]
        ATK["Unpaired host<br/>(anyone on the network)"]
        MITM["Interceptor at first pairing"]
        SPOOF["Spoofed mDNS adverts"]
    end
    subgraph PEER["A paired peer"]
        CP["Compromised or malicious<br/>paired machine"]
    end
    subgraph HOST["This machine"]
        LOCAL["Other program running as the user"]
        OTHER["Other local user account"]
        APP["OpenKB-KVM app<br/>holds Accessibility grant"]
        D["Daemon<br/>TLS :29800 · mDNS · inject/capture"]
        KEY[("key.pem · known_peers.toml<br/>logs")]
    end
    subgraph SUPPLY["Build & release"]
        DEP["Dependencies"]
        CI["CI / signing secrets"]
        DL["Downloads"]
    end
    ATK -->|"C1 replayed cert → impersonate peer"| D
    ATK -->|"M5 slowloris / 16 MB frames"| D
    MITM -->|"H3 rubber-stamp pairing"| D
    SPOOF -->|"M6 drop / redirect reconnects"| D
    CP -->|"H4 password clipboard · M2 seize control · M3 stuck keys · M4 files"| D
    LOCAL -->|"H1 load own page into app → borrow grant + daemon"| APP
    OTHER -->|"M1 copy key.pem · L logs in /tmp"| KEY
    APP --- D
    DEP -->|"M9 unmaintained bincode at the front door"| D
    CI -->|"M10 broad token, tag-pinned actions"| DL
    DL -->|"M11 unsigned checksums / Linux packages"| HOST
```

**Assets, in order:**
1. The ability to inject input into this machine. That means everything the user can do, including with admin prompts typed for them.
2. Keystrokes typed while driving a peer, including passwords.
3. The clipboard, including passwords from password managers.
4. The machine's private key, which is its identity to every peer.
5. The file system, through file transfer.
6. The release pipeline, which is every user at once.

**Out of scope:**
- An attacker with admin/root, or one who can rewrite the installed app bundle.
- Physical access to an unlocked machine.
- A peer the user deliberately paired that then behaves *as a keyboard*: typing on the driven machine while driving it is the feature. Behaving as *more* than a keyboard is in scope.

## Findings

**Severity.** *Critical*: remote, unauthenticated, full control. *High*:
full control or secret theft with one modest precondition. *Medium*: a
precondition, or partial impact. *Low*: defence in depth.

**"How we know"** has four values:
- **verified**: re-read in the code.
- **on disk**: observed on a real machine.
- **scanner**: reported by a tool.
- **suspected**: inferred, not traced end to end.

### Critical

| # | Finding | Evidence | How we know |
|---|---|---|---|
| **C1** | **TLS never checks that a peer holds the private key for its certificate.** `verify_tls12_signature` and `verify_tls13_signature` return "valid" unconditionally, on both client and server. A certificate is public: every daemon hands it to anyone who connects. So any LAN host can replay a trusted peer's certificate plus its `machine_id` and **be treated as that trusted peer**. It can then inject input, read and write the clipboard, and send files. Posing as a server, it **receives the user's live keystrokes** when the cursor crosses to it. | `net/server.rs:43-59`, `net/client.rs:41-57` | verified |

### High

| # | Finding | Evidence | How we know |
|---|---|---|---|
| **H1** | **The packaged app loads any URL in `VITE_DEV_SERVER_URL`** and opens DevTools. Nothing checks `app.isPackaged`, nothing blocks navigation, and IPC requests aren't checked for which page sent them. Any program running as the user can launch the app on its own page. That page inherits the **Accessibility grant** and an authenticated daemon bridge, so it can pair peers and send files. This gets around ADR 0025. | `ui/src/main/index.ts:67-69`, `:154`; preload `daemon-request` | verified |
| **H2** | **Accepting a pairing trusts the fingerprint the UI sends back, not the live connection's.** An untrusted handshake can also replace an existing connection without a new prompt. An attacker can swap in behind a pending dialog, or kick off a trusted peer. | `main.rs:1066-1084`, `:1149-1192` | reported, not yet re-read |
| **H3** | **First pairing is unverifiable TOFU.** The dialog shows a 95-character hex fingerprint and a hostname the peer chose. The machine never shows its own fingerprint, so there's nothing to compare against. A changed key looks the same as a new device. An interceptor at first pairing goes unnoticed even after C1 is fixed. | `AuthDialog.tsx:42-46` | reported |
| **H4** | **Password-manager clipboard entries go to every paired peer and stay there.** The concealed/transient markers are ignored: `org.nspasteboard.ConcealedType`/`TransientType`, KDE's password hint, and Windows' exclusion format. Every copy goes to all trusted peers whatever the focus. When the password manager clears the clipboard, the clear isn't propagated, so peers keep the password indefinitely. | `clipboard/mod.rs:515-549`, `main.rs:2137-2152` | verified (no marker handling anywhere) |

### Medium

| # | Finding | Evidence | How we know |
|---|---|---|---|
| M1 | Private key, `known_peers.toml` and config are **world-readable** (0644, config dir 0755). Another local account can copy the key and impersonate this machine. | `security/cert.rs:47-48`, `auth.rs:40`, `config.rs:145` | **on disk** (studio: `-rw-r--r-- key.pem`) |
| M2 | **Any paired peer can take control at any time**, and take it back right after the user reclaims it. There's no cooldown, no lock-state check, and no persistent "being driven by X" indicator. Local input does reclaim control. | `main.rs:1404-1437`, `:2124` | verified (no cooldown) |
| M3 | **Keys and buttons can stay held** on the driven machine after a disconnect or reclaim (Cmd, mouse-down). Only the driving side releases them. | `main.rs:2300` vs `:1309`, `:1460`, `:2130` | reported; per-OS effect suspected |
| M4 | **File offers are auto-accepted** with no prompt, no concurrency cap and no free-space check (4 GB each). Files aren't quarantined on macOS, so they skip Gatekeeper. Bidirectional-override characters pass the name filter. A `transfer_id` reused across peers orphans a partial file. Path traversal, overwrite and hashing are handled. | `main.rs:1641-1654`, `transfer/receiver.rs:19` | verified (auto-accept) |
| M5 | **No handshake timeout or connection cap** on inbound connections. The codec reserves up to 16 MB from the length prefix before the data arrives. Slowloris or memory exhaustion is possible from any LAN host. | `net/server.rs:117-133,201`, `net/codec.rs:27-35` | verified (reserve) |
| M6 | **Spoofed mDNS adverts drop live trusted connections and redirect reconnects** to an IP the attacker chooses. Combined with C1, that means interception. | `main.rs:1838-1860`, `:1321` | reported |
| M7 | **No way to forget a paired device.** Disconnecting keeps the trust and it reconnects. `known_peers` is read only at startup. | `main.rs:752`, `:651` | reported |
| M8 | **No update channel or notice.** Last week's Critical and High fixes (9390d66, 9f25083) reach installed users only if they check GitHub. Old and new peers on different versions are normal. | no updater in `ui/src` | verified |
| M9 | **The wire protocol is unversioned, and its decoder is unmaintained.** No version in `Hello` or mDNS. bincode 1 numbers message types by their position in the list, so a reorder means old peers misread messages. `bincode` 1.3.3 is **unmaintained** (RUSTSEC-2025-0141), at the front door. | `net/protocol.rs:85-102`, `net/codec.rs:42` | verified + scanner |
| M10 | **Release CI:** `contents: write` for every job, checkout credentials kept, signing secrets usable from any branch via `workflow_dispatch`, actions pinned by tag rather than SHA. | `.github/workflows/release.yml:18-21`, … | reported |
| M11 | **Signed builds don't enforce the lockfiles.** No `npm ci` or `cargo --locked` in `release-local.sh` or `install-app.sh`. **Downloads can't be verified**: `SHA256SUMS` is unsigned, the Linux packages are unsigned, and there are no verify instructions. | `scripts/release-local.sh:55-72,121` | reported |
| M12 | **Four Electron fuses still off:** asar integrity, only-load-from-asar, file-protocol privileges, cookie encryption. The user-owned Linux installs and AppImage can be patched in place. | `ui/build/after-pack.cjs:33-38` | reported |
| M13 | **A hand-run daemon logs every keystroke**, because the default filter is `debug`. The app passes `info`, so packaged use is safe, but `scripts/loopback.sh` and manual runs write a keylog. | `main.rs:423`, `input/macos.rs:868` | verified |

### Low (defence in depth)

- **Linux app log is 0644 in shared `/tmp`.** It holds hostnames, IDs, fingerprints and raw peer-supplied filenames, which allows log-line injection (`logger.ts:12`, `rotating-log.ts:83`).
- **Flash-helper profile directory is predictable in `/tmp`** (`flash-helper.ts:62`).
- **Any paired peer can restart the daemon in a loop** (`RestartRequest`, `main.rs:1476`).
- **An untrusted host can grow `known_peers` and stack dialogs** by connecting with random IDs.
- **Untrusted peers get our `DisplayInfo` and `Layout`** and appear in the arrangement before approval.
- **The escape hotkey is checked before the injected-event filter** (`input/macos.rs:707` vs `:727`).
- **Mac entitlement `allow-unsigned-executable-memory` is unneeded** (only `allow-jit`).
- **Signing scripts put passwords on command lines** and use a `-nodes` temp export.
- **`release-local.sh` hides electron-builder failures** behind `grep || true`, and builds in a predictable remote `/tmp` path.
- **The `.deb` ships a setuid `chrome-sandbox`** but always launches with `--no-sandbox` (ADR 0012).
- **`.gitignore` misses key and env patterns.** gitleaks is clean today.
- **SECURITY.md has no way to report a vulnerability.**
- **Dev-only advisories:** vitest/@vitest/mocker 3.2.7 (GHSA-82fw, fix 4.1.11) and http-cache-semantics (GHSA-ch52). `rustls-pemfile` is unmaintained (RUSTSEC-2025-0134). *(2026-11-26: vitest is on 4; see 3.6.)*

### Already sound (verified)

- **Electron:** 44.9.1 (current; 44.5.1 when reviewed), `contextIsolation`, no `nodeIntegration`, default sandbox, CSP `default-src 'none'`, no `innerHTML`, no `shell.openExternal`. Peer strings render as text.
- **Every subprocess has fixed arguments**, with no hostname or filename interpolation.
- **Keystrokes never reach the UI's event stream.** Clipboard logs record sizes only.
- **The deny-by-default gate drops everything but Ping/Pong from unpaired peers.**
- **IPC lockdown (ADR 0025)** apart from H1.
- **File transfer:** path traversal, overwrite and hash all handled.
- **Clipboard:** 32 MB cap both ways.
- **macOS Secure Input:** password fields aren't captured.
- **No telemetry, crash reporter or non-LAN network calls.** Lockfiles committed, no git dependencies.
- **Release:** hardened runtime, notarization, stapling.

## The plan

Each phase ends with the attack tests for its findings passing, a deploy to all
three machines, and a release. Items are ordered by **exposure × cheapness**.

### Phase 0: stop the bleeding (days; ship as v0.2.2)

| Item | Fixes | Change | Proof (test that must fail before the fix) |
|---|---|---|---|
| 0.1 | C1 | Verify handshake signatures with `rustls::crypto::verify_tls1{2,3}_signature` against the provider's algorithms. Restrict to **TLS 1.3 only**. Bind identity to the *presented and proven* certificate. | `attack::replayed_cert_rejected`: a client presenting peer B's cert without B's key **must** fail the handshake. Also the server-side mirror. |
| 0.2 | H1 | Honour `VITE_DEV_SERVER_URL` only when `!app.isPackaged`. Refuse IPC whose `senderFrame.url` isn't the bundled page. Deny `will-navigate` and new windows. | Launch the packaged app with the variable set: it loads the bundled page. A unit test on the sender check. |
| 0.3 | M1 | Config dir 0700. Key, known_peers and config 0600, created that way (`OpenOptions::mode`) and tightened on startup. | Test: files created and existing files repaired to 0600. |
| 0.4 | H4 | Skip concealed/transient clipboard content on macOS, KDE and Windows. Propagate clipboard clears. | Test: content with `org.nspasteboard.ConcealedType` is not sent. A clear reaches peers. |
| 0.5 | M13, L | Daemon default log level `info`. Never log keycodes outside an explicit `--log-keys`. Linux log moves to `$XDG_STATE_HOME` at 0600. | `grep` gate in the test suite: no `keycode` in default-level log output. |
| 0.6 | — | Rewrite the parts of `docs/security.md`, `SECURITY.md` and ADR 0002 that describe security the code didn't have. Add a vulnerability-reporting contact. | Doc review. |

### Phase 1: make pairing and control trustworthy (weeks; v0.3)

| Item | Fixes | Change | Proof |
|---|---|---|---|
| 1.1 | H2 | Store the proven fingerprint on the connection handle. `AcceptPeer` must match the **live** connection. An untrusted handshake never replaces a trusted connection. | `attack::swap_behind_pending_dialog`, `attack::untrusted_kicks_trusted`. |
| 1.2 | H3 | **Pairing code:** a 6-digit code derived from both fingerprints, shown on both screens, confirmed on both. The machine's own fingerprint is shown in Settings. A distinct red **key changed** dialog. ADR. | A test of the code derivation. A manual pairing check with an interceptor on framework. |
| 1.3 | M7 | **Forget device:** removes trust, drops the live connection, stops reconnects. Reloads `known_peers` live. | `attack::forgotten_peer_cannot_reconnect`. |
| 1.4 | M2 | After a local reclaim, refuse `FocusEnter` from that peer for N seconds. Refuse while the screen is locked. A persistent, unhideable "being controlled by X" indicator. The local escape always wins. | `attack::reclaim_then_reseize`. |
| 1.5 | M3 | The receiving side tracks the keys and buttons it injected that are still down, and releases them whenever control ends. | Test: a disconnect mid-drag releases the button. |
| 1.6 | M5, M6 | 10-second handshake timeout. Per-IP and total connection caps. Memory grows only as bytes arrive. Discovery never drops connections, and addresses update only after a trusted handshake. | `attack::slowloris`, `attack::giant_length_prefix`, `attack::mdns_spoof_does_not_drop`. |
| 1.7 | M4 | Prompt before accepting a file, or accept only from the peer the user is currently driving from. Per-peer concurrency and byte caps, plus a free-space check. Quarantine xattr on macOS. Reject bidi/Cf characters in names. Reject duplicate IDs. | Tests for each. |
| 1.8 | L | Pre-trust exposure: send no `DisplayInfo`/`Layout` to unpaired peers. Rate-limit pairing prompts. Gate `RestartRequest` behind confirmation. Reorder the escape-hotkey check. | Tests. |

### Phase 2: protocol and network posture (v0.4)

| Item | Fixes | Change |
|---|---|---|
| 2.1 | M9 | Add a **protocol version** and minimum-compatible version to `Hello` and mDNS TXT. Reject mismatches with a clear message. Number message types explicitly. **Replace bincode 1** with a maintained format that has explicit length limits (e.g. `postcard`, or bincode 2 configured with limits). ADR. |
| 2.2 | M9 | **Fuzz** the frame decoder and every message handler reachable before trust (`cargo-fuzz`), run overnight before each release. Crashes become regression tests. |
| 2.3 | — | **Network posture on untrusted networks:** listen and advertise only on networks the user has approved, or while sharing is on. Quiet by default on a new Wi-Fi network. Bind to the LAN interface, not every interface. ADR. |
| 2.4 | — | **Idle footprint:** when sharing is paused, close the listener and stop advertising. |

### Phase 3: supply chain and distribution (before any public release)

| Item | Fixes | Change |
|---|---|---|
| 3.1 | M11 | `npm ci` + `cargo build --locked` in every build that gets signed. Fail loudly instead of `grep \|\| true`. Build in `mktemp -d`. |
| 3.2 | M11 | **Sign `SHA256SUMS`** (minisign or Sigstore). Sign the `.deb`. Document verification in `docs/releasing.md` and the release notes. |
| 3.3 | M12, L | Turn on the remaining Electron fuses. Drop `allow-unsigned-executable-memory`. |
| 3.4 | M8 | **Update notice**: check GitHub releases, notify only. Later, electron-updater with signature verification. Peers warn each other about outdated, insecure versions (needs 2.1). |
| 3.5 | M10 | Release CI: per-job permissions, `persist-credentials: false`, actions pinned by SHA, signing secrets in a protected Environment, dispatch only from tags. |
| 3.6 | M8 | `cargo deny check advisories` + `npm audit --omit=dev` in CI. Dependabot for cargo, npm and actions. Bump vitest. Replace `rustls-pemfile`. |
| 3.7 | L | Signing scripts: secrets via `-passin env:`/fd, never argv. Extract only the Developer ID key. Add key and env patterns to `.gitignore`. |
| 3.8 | — | **Clean uninstall:** remove keys, known peers and the login item, and tell the user how to revoke the Accessibility grant. Document it. |

## How we will know

A plan says what *should* be true. Confidence comes from evidence that anyone
can re-run, without having to trust whoever wrote the plan:

1. **Attack tests, in the repo.** Every finding above gets a test that performs
   the attack and fails if the attack works. A **rogue peer** test harness
   (`daemon/tests/attack/`) speaks the wire protocol as an unpaired host, an
   impersonator and a flooder. They run with `cargo test` and on every change.
2. **Live adversarial runs on real hardware.** framework (or a spare box) plays
   the attacker against the installed app over the real network: port scan,
   first-pairing interception, malformed and oversized frames, reconnect floods,
   mDNS spoofing. Results are recorded here with dates.
3. **Fuzzing** (2.2): overnight, before every release.
4. **Deterministic scanners** on every change: gitleaks, osv-scanner, npm audit,
   cargo deny, semgrep.
5. **External review.** Before a public release, an independent security
   researcher or a paid penetration test, handed this threat model and the
   attack harness. It is the only step that gets past the blind spots shared by
   everything above.
6. **Published evidence.** This plan, the attack tests and the accepted risks
   live in the repo, so anyone deciding whether to trust OpenKB-KVM can check
   them.

A finding is **closed** only when it is marked *tested*, with the test's name,
and the test runs in CI.

## Accepted risks (current, to revisit)

- **Linux runs Chromium without its sandbox** (ADR 0012). The renderer loads only the bundled page under a strict CSP. Revisit for the `.deb`, where the setuid helper exists.
- **The `uaccess` uinput rule** (ADR 0014) lets any process in the seat user's session synthesize kernel-level input on Linux. That is inherent to input injection on Wayland. Document it prominently.
- **The macOS cursor-hiding private API** (`SetsCursorInBackground`): no data exposure.
- **A paired peer can type into a locked screen** (ADR 0050): unlocking through the KVM is a feature; bounded by pairing, reclaim-and-cooldown and the indicator.
- **A paired peer acts as a keyboard while driving.** That is the product. Phases 1.4/1.5 bound *when* it can.

## Exit criteria for production

OpenKB-KVM is production-ready, security-wise, when:

- [ ] Every Critical, High and Medium finding is **closed** (has an attack test that runs in CI) or is listed under accepted risks with an ADR.
- [ ] Pairing uses a code confirmed on both screens (1.2).
- [ ] The protocol is versioned and its decoder has been fuzzed overnight with no open crashes (2.1, 2.2).
- [ ] The app is quiet on unapproved networks (2.3).
- [ ] Downloads are verifiable, with signed checksums and documented steps (3.2), and users hear about security updates (3.4).
- [ ] The live adversarial run has passed on real hardware, with its date recorded here.
- [ ] An external review has been completed, and its findings triaged into this document.
