# 44. Normalize the machines by default

Date: 2026-10-03

## Status

Accepted. Supersedes ADR 0023's choice to make physical-size and cursor-size
matching opt-in. 0023's mechanism stands.

## Context

ADR 0023 built the normalizations:
- logical sizes;
- per-peer pointer speed;
- physical-size motion matching;
- cursor-size matching.

The last two were opt-in, so no machine on the desk had them on. The owner
asked "can we also make the cursor sizes match somehow?", unaware the switch
existed, and then: "normalizing the differences between the platforms is the
point, key commands for copy/paste, etc and this kind of thing."

Shortcut translation (⌘C ⇄ Ctrl+C, ⌘Tab ⇄ Alt+Tab, `input::translate`) is
already automatic between platform families.

## Decision

`match_physical_size` and `match_cursor_size` are **on by default**, both for
new installs and for any config without an explicit value. An explicit
`false`, which is what the Normalize switches write, stays off.

The cursor switch belongs to the *driving* machine: the machines it drives
show their cursor at its physical size. So it has to be on everywhere for
every direction to match.

## Consequences

- Crossing between studio, macbook2019 and framework keeps the cursor the same
  physical size, and the same hand movement covers the same physical distance.
- Configs saved before this change hold an explicit `false` (every key is
  written on save). The three machines on the desk were switched on by hand
  on 2026-10-03.
- Turning either off is one switch in the Normalize panel, as before.
