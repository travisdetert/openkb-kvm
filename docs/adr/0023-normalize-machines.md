# 23. Normalize the machines: logical points, per-machine speed, physical size, cursor size

Date: 2026-10-01

## Status

Accepted — **Implemented 2026-10-01**.

## Context

The owner asked to "normalize some of the details of the connected OS —
mouse size, screen size, mouse movement speed".

Measured on 2026-10-01:

| Machine | Display | Reported to peers | Logical size | Points per mm |
|---|---|---|---|---|
| studio | 27" 2560×1440 (main) | 4480×1440 (both displays) | same | 4.25 |
| studio | 32" 1920×1080 | — | same | 2.72 |
| macbook2019 | 15" Retina | 1680×1050 | same | 5.08 |
| framework | 12.2" 1920×1200 at 133 % | **2880×1800** | **1440×900** | 5.47 (EDID: 263×164 mm) |

The Macs report their desktop in points, the unit windows are laid out in.
framework reported XWayland's root window, which under GNOME's fractional
scaling is the logical desktop doubled. So framework was drawn at twice its
size in the arrangement. The controller's virtual cursor ran over 2880 units
while the absolute pointer mapped them onto 1440 points, so the cursor moved
at **half speed** there, and entry points landed in the wrong place.

Beyond that bug, the machines differ by design: the same hand movement
crosses 4.25 points per mm on studio's main display but 5.47 on framework. So
the cursor covers less physical distance on the denser screen, and the cursor
is a different physical size on each machine.

## Decision

```mermaid
flowchart LR
    M[captured motion dx,dy<br/>controller points] --> S[x speed for this peer<br/>0.5–2.0, default 1]
    S --> P{match physical size?}
    P -- off --> C
    P -- on --> R[x peer pt/mm ÷ controller pt/mm<br/>clamped 0.25–4]
    R --> C[carry the fraction]
    C --> V[virtual cursor<br/>peer's logical points]
    C --> F[forwarded MouseMove]
```

1. **Every machine reports its desktop in logical points.** On GNOME under
   Wayland, the size comes from Mutter's `DisplayConfig` logical monitors, and
   the absolute pointer's axis range is that size. An axis value is then a
   logical coordinate. Elsewhere (X11, KDE, any failure) the X11 root size
   stands, as before.
2. **Pointer speed per machine.** A multiplier (0.5×–2×, default 1×) for
   each peer, set on the controller in the device panel and stored in its
   config (`pointer_speed`, keyed by machine id). The controller scales
   motion before updating the virtual cursor, so the cursor and the forwarded
   event always agree. The fraction is carried to the next event, so slow
   motion is not lost to rounding.
3. **Physical-size matching, opt-in** (`match_physical_size`, off by
   default). After the handshake, each machine sends
   `WireMessage::DisplayInfo { points_per_mm, cursor_points }` for its
   **main display**. With matching on, the controller also multiplies motion
   by *peer pt/mm ÷ own pt/mm*, so a hand movement covers the same distance
   on every screen. The ratio is clamped to 0.25–4. When either side is
   unknown, the ratio is 1.
4. **Cursor-size matching, opt-in** (`match_cursor_size`, off by default).
   While a machine is driven, it scales its cursor to the controller's
   physical cursor size (`cursor_points ÷ points_per_mm`). It restores its
   own size when control ends. Because the change can outlive a crash, the
   original is saved to a file and restored at the next start.
   - macOS: SkyLight `CGSSetCursorScale` (session-only, no preference
     written).
   - GNOME: `org.gnome.desktop.interface cursor-size`.
   - Windows: not supported yet. There is no Windows machine to verify a
     cursor-scheme change on, so it is left out rather than shipped blind.
     Windows does not report its display density either, so physical
     matching to or from it is a ratio of 1.

## Consequences

- framework's rectangle shrinks to 1440×900 in every peer's arrangement. A
  saved user position (epoch > 0) keeps its x/y and takes the new size.
- **Main display only.** studio's two displays differ (4.25 vs 2.72 pt/mm),
  and physical matching uses the main one. Per-display matching would need
  each machine's display layout on the wire; not worth it until someone feels
  the difference.
- Physical sizes come from EDID / `CGDisplayScreenSize`, which some displays
  misreport (TVs, projectors). That is why matching is opt-in and clamped, and
  why the speed slider exists independently.
- `DisplayInfo` is a new wire message, appended. All peers update together, as
  for any wire change.
- The cursor scale uses one more private macOS call, against the general rule
  of leaning on macOS APIs as little as possible. It is opt-in, session-only,
  and nothing else depends on it.
