# 57. Keypad keys cross, and a Mac keypad digit means a digit

Date: 2026-11-26

## Status

Accepted — **Implemented 2026-11-26**. Applies ADR 0046 (translate once and by
meaning) to the keypad.

## Context

The owner, 2026-11-26, driving the framework (Linux) from studio's keyboard:
"it looks like the number pad on this keyboard doesn't send keys".

The macOS ↔ evdev table had no keypad entries at all, and neither did the
Windows table. A keypad key from a Mac was dropped at the Linux injector
(logged only at debug). Insert (a Mac keyboard's Help key) was missing too.

Adding the entries is not enough on its own. A Mac keypad has no NumLock: its
digits are always digits. On Linux a keypad digit is a digit only while
NumLock is on, and the framework had NumLock off (its keyboard LED read 0;
GNOME's remembered `numlock-state` was `false`). Keypad 1 would have arrived
as End.

## Decision

1. **Map the keypad** both ways: digits, decimal point, + − × ÷ =, Enter, and
   Clear ↔ NumLock (the key in that place; macOS itself reports a PC's
   NumLock as Clear). Help ↔ Insert likewise.
2. **Linux receiver:** inject the keypad key while NumLock is on. With NumLock
   off, or unknown, inject the top-row key with the same meaning
   (`keypad_digit_as_top_row`). Operators do not depend on NumLock and always
   go as keypad keys.
3. **Linux sender:** with NumLock off, a keypad digit is sent as the navigation
   key printed under it (`keypad_without_numlock`), since a Mac receiver
   would otherwise type a digit.
4. **NumLock state** is read from the keyboard LEDs the compositor sets,
   `/sys/class/leds/*::numlock`, on each keypad press. No rights beyond reading
   sysfs; no compositor API.
5. A key's release always goes out as the same key as its press, even if
   NumLock changed while it was held.
6. **Windows** needs no NumLock logic: its hook sees keys after NumLock is
   applied, and an injected numpad virtual key types its digit.

## Consequences

- Typing numbers on a Mac keypad works on any receiver, whatever its NumLock.
- With NumLock off, a Linux app sees top-row digits, not keypad digits. Apps
  that bind keypad keys specifically (Blender's views, for example) need
  NumLock on to get them. Turning it on is the user's choice and is honoured.
- Shift with a keypad digit on a NumLock-off Linux receiver gives the top-row
  symbol (Shift+1 = !), unlike a real keypad.
- A machine with no keyboard LED at all counts as NumLock off, which still
  types the right digit.
