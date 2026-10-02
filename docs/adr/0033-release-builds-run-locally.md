# 33. Release builds run locally; GitHub Actions is optional

Date: 2026-10-02

## Status

Accepted.

## Context

The first tagged release (`v0.2.0`, 2026-10-02) never started on GitHub
Actions: "The job was not started because recent account payments have failed
or your spending limit needs to be increased." The repo is private, so Actions
minutes are metered, and macOS minutes count ten times. A day of release
iterations used the allowance. The owner: "make this work locally until it's
good enough to test in that environment since they only like money."

Everything a release needs exists on the desk already:
- studio is a Mac with the Developer ID identity in its keychain, and Apple's
  notarisation service costs nothing;
- framework is native Linux.

## Decision

`scripts/release-local.sh [version]` builds the release on the desk:

- **macOS arm64 and x64 on the Mac it runs on.** The daemon is
  cross-compiled per target. Each build is signed with the keychain's
  Developer ID identity (`CSC_NAME`), notarised via a `notarytool` keychain
  profile (`okb-notary`), and verified as `release.yml` verifies it:
  architectures, `codesign --verify --strict`, Gatekeeper `source=`, stapled
  ticket.
- **Linux .deb and .AppImage natively on a Linux machine over SSH**
  (`RELEASE_LINUX_HOST`, framework by default), in a throwaway git worktree at
  the same commit. That machine's running checkout is never touched, and the
  build reuses its compile cache. The artifacts are copied back.
- **Windows is not built.** It is backlogged, with no machine to test on.
- **Output:** `release/<version>/` (git-ignored) with `SHA256SUMS`. The script
  publishes nothing. Attaching the files to a GitHub Release is a separate,
  deliberate step.

`release.yml` stays as it is, for when Actions minutes are available, and the
two produce the same artifacts.

## Consequences

- Releases no longer depend on a GitHub billing limit.
- A release needs studio and framework, both on the desk anyway.
- Windows ships only from CI, or not at all, until it has a machine.
