# 24. The arrival cue is drawn at the pointer, not across the screen

Date: 2026-10-01

## Status

Accepted — **Implemented 2026-10-01**. Supersedes the arrival flash of
ADR 0020: the app still draws every cue itself, but no longer flashes whole
displays on arrival.

## Context

Since ADR 0022, every arrival drew a ring closing in on the pointer, *plus* a
soft white flash of every display. The owner, 2026-10-01: the ring is
"attentive enough but not too annoying" — and asked for the screen flash to be
more like it.

The difference is locality. The ring is drawn where the cursor is, so it answers
the one question an arrival raises (*where is it?*). The flash lit every display
at once, so it answered nothing the ring had not, and it was the part that read
as a blast.

framework (GNOME, Wayland) only ever got the flash: Electron cannot read the
pointer position on Wayland. But the daemon placed the pointer itself a moment
earlier, so it knows exactly where it is.

## Decision

1. **Arrival is a glow and a ring at the pointer, on its display only.** The
   glow is a soft radial light, 360 px across, that closes in from 1.8× with the
   ring and fades as it settles (480 ms). It is white with a faint dark rim, so
   it is a spotlight on a dark screen and a halo on a light one. Other displays
   are untouched.
2. **The daemon says where it placed the cursor.** `DaemonEvent::Flash` carries
   `at: Option<(x, y)>` when the daemon placed it (a `FocusEnter` arrival, or a
   driven machine's exit back home). The app uses it only where it cannot read
   the pointer itself, which is Wayland.
3. **The whole-screen flash remains only as a last resort**, when neither the
   app nor the daemon knows where the pointer is (for example, a peer
   disconnecting while being driven, on Wayland).

## Consequences

- An arrival no longer lights the displays the user is not looking at.
- On a white page, the glow is subtle by design: there, the ring carries the
  cue, as it always did.
- Wayland now gets the same cue as the Macs on every crossing. `at` is in this
  machine's desktop coordinates, which on GNOME are the logical layout with its
  origin at (0, 0) (ADR 0023), the same space Electron's displays use there.
- Checked by rendering the overlay's own page, taken from its source, frozen at
  the glow's peak over dark and light backgrounds. This session could not
  capture the real screen (no Screen Recording permission).
