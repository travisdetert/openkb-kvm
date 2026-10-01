# 21. No groups: pairing defines the desk

Date: 2026-09-30

## Status

Accepted — **Implemented 2026-09-30**.

## Context

A "groups" feature was started early: a `GroupManager`, wire messages
(`GroupJoin`, `GroupLeave`, `GroupMemberList`), IPC requests (`CreateGroup`,
`JoinGroup`, `LeaveGroup`), a `group_id` in the handshake, mDNS properties and
config, and a Groups section in the device panel. It was never finished: the
coordinator handled none of the wire messages, join and leave only echoed back
to the UI, and nothing was persisted or synced. The charter's definition of
done required it to be completed or explicitly cut.

Meanwhile pairing (TOFU, ADR 0002) already decides which machines share a desk:
the machines you have accepted are the ones that exchange input and clipboard.
Groups would have been a second, overlapping way to say the same thing, and
the stub put controls in the UI that did nothing.

## Decision

Cut groups from v1 and remove them: the daemon module, the wire and IPC
messages, the handshake, discovery and config fields, the UI section, its hook
and styles, and the tests and docs that described them.

## Consequences

- **Positive:** less code; no controls in the UI that do nothing; one concept
  (pairing) for "these machines belong together".
- **Wire change:** the `Hello` handshake lost a field and three messages are
  gone, so all machines update together.
- **Compatibility:** a config file that still has `group_id` loads; the key is
  ignored (tested).
- **If several separate desks ever share one network,** that is a new decision
  with its own design — not a revival of this stub.
