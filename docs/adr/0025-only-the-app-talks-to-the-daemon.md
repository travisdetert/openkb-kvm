# 25. Only the app talks to the daemon

Date: 2026-10-01

## Status

Accepted — **Implemented 2026-10-01**.

## Context

The daemon's control socket (`$TMPDIR/openkb-kvm.sock`, a named pipe on
Windows) accepted any client that could reach it. The path keeps out other user
accounts on the usual layouts: `$TMPDIR` on macOS and `$XDG_RUNTIME_DIR` on
Linux are private to the user. But that is an accident of where the file
lives, and `ipc_socket_path` in the config can put it anywhere.

The sharper problem is a program running as the same user. On macOS that is a
real boundary: Input Monitoring and Accessibility are granted to *this app*,
not to whatever runs under the user's name. Through the socket, a program with
neither permission could:

1. `ConnectPeer` to a machine it controls, then `AcceptPeer` its fingerprint.
   The deny-by-default gate (ADR 0019) then trusts that machine, which can
   drive this Mac's keyboard and mouse and receive its clipboard.
2. `SendFile` any file the user can read to a paired machine.
3. `SimulatePeer`, a test hook compiled into release builds.

Captured input is never sent over the socket (checked), so it is not a
keylogger. Pairing is the hole.

Some things a same-user program can read: another process's environment
(`ps eww`, `/proc/<pid>/environ`), and any file in the user's home. Some it
cannot: a pipe between two processes it does not own, and the memory of a
process it is not allowed to debug (macOS without `get-task-allow`; Ubuntu's
default `ptrace_scope=1`).

## Decision

```mermaid
sequenceDiagram
    participant App as Electron main
    participant D as Daemon
    App->>App: token = 32 random bytes
    App->>D: spawn --ipc-token-stdin, write token to its stdin
    App->>D: connect to the socket
    D->>D: peer uid == our uid? (else close)
    App->>D: {"type":"Authenticate","payload":{"token":…}} (first line, within 5 s)
    D->>D: constant-time compare (else close)
    D-->>App: events start; requests accepted
```

1. **A per-launch secret, passed over a pipe.** The app generates 32 random
   bytes and writes them to the daemon's stdin (`--ipc-token-stdin`). It is
   never put in an environment variable, an argument or a file. A daemon that
   re-execs itself (`BroadcastRestart`) hands the token to its successor the
   same way.
2. **Every connection authenticates first.** The first line must be
   `Authenticate { token }`, within 5 s. It is compared in constant time. Until
   then the client receives no events, and anything else closes it.
3. **Same user only, explicitly.** The socket is created 0600, and a client
   whose peer uid differs from the daemon's is dropped before it says anything.
4. **No test hooks in release builds.** `SimulatePeer` and
   `SimulatePeerDisconnect` exist only in debug builds.
5. **Bounded input.** A request line longer than 1 MiB closes the client.
6. **The app cannot be turned into a script runner.** Electron fuses
   `RunAsNode`, `EnableNodeOptionsEnvironmentVariable` and
   `EnableNodeCliInspectArguments` are off in packaged builds. Without that,
   `ELECTRON_RUN_AS_NODE=1 /Applications/OpenKB-KVM.app/…` would run any script
   as our signed binary. The fuses are flipped in our `afterPack` hook, before
   the ad-hoc signature, because electron-builder flips its own after that hook
   and would invalidate the signature.
7. **A daemon started by hand** (development, `scripts/simulate-peer.js`) has no
   app to receive a token from. It generates its own and writes it to
   `<config dir>/ipc-token` (0600) for tools to read. The installed app never
   creates that file.
8. **The app no longer adopts a daemon it did not start.** It could not
   authenticate to one. It always spawns its own, and the new daemon stops the
   previous instance itself, as it already did.

## Consequences

- A same-user program can no longer pair a machine, send files or steer the
  daemon without code execution inside the app. The fuses and the absence of
  `get-task-allow` are what deny it that.
- Testing against the *installed* app over the socket is no longer possible by
  design. Tests use their own daemon (isolated mode, or a hand-started one with
  its token file).
- A same-user attacker who can modify `/Applications/OpenKB-KVM.app` itself is
  out of scope. That is an admin write, and Gatekeeper and signing are its
  defense.
- Windows: the named pipe gets the token check, and tokio already rejects
  remote clients by default. A DACL limiting it to the current user is not set
  yet, and there is no Windows machine to verify one on.
