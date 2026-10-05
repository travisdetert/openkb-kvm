# 50. Control is allowed at the lock screen

Date: 2026-10-04

## Status

Accepted. Closes the open half of security plan item 1.4.

## Context

The pre-production plan proposed refusing control while the driven machine's
screen is locked, so a compromised paired machine could not type into a lock
screen (for example, guess passwords while the owner is away). That would
also stop a person unlocking a machine through the KVM by typing their
username and password, the way they would on its own keyboard. The owner: "i
want to be able to unlock the machine via the kvm by entering a user/pass as
usual. i've seen other apps enabling this as well".

## Decision

Control is allowed at the lock screen. The risk is bounded by what already
stands:
- only a paired peer can drive a machine, with pairing verified by the
  commit-then-reveal code (ADR 0041) and keys proven in TLS (ADR 0038);
- the local user takes control back by touching the machine, and that peer
  is then refused for 2 s (ADR 0042);
- the driven machine shows who is driving it (plan 1.4 indicator);
- every OS rate-limits failed unlock attempts on its own.

## Consequences

- A paired machine that is compromised can type into a locked screen. That is
  an accepted risk, listed in the pre-production plan.
- Whether each OS *accepts* injected input at its lock screen is a separate,
  per-platform question (see the plan), and is verified on real machines.
