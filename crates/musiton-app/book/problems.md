# When something is wrong
## I hear nothing
1. Does the meter in the `Mixer` move? If so, the sound goes to the wrong device: `Options` → `Audio settings…`, `Output device`.
2. Is the track muted, or another one on solo?
3. Is there a clip under the playhead, and an instrument on the track?
4. `Options` → `Test tone` plays a quiet tone. If you hear it, the computer is fine.

## It crackles
- Choose a larger `Buffer size` (512 or 1024). You only need a small one while recording.
- Freeze tracks with heavy instruments.
- Close other programs, plug in the laptop.
- The number of dropouts in the bottom line counts how often it happened.

## It sounds distorted
A meter is red: something is too loud. Lower that track, or all of them. Look at the effects, too: `Saturation` and `Bit crusher` distort on purpose.

## A note sounds wrong
Look at the shaded keys in the piano roll: is it in the scale? If a whole sample is out of tune, set its `Root key`.

## Files are missing
A window lists them. `Search folder…` looks for all of them in a folder and the folders inside it, `Locate…` lets you choose one file.

## A plugin does not appear
Only 64-bit VST3 and CLAP plugins work. Press `Scan for new plugins` in `Options` → `Plugins…`; `Rescan all` tries those again that failed before.

## Notes from my keyboard are too soft or too loud
`Options` → `Settings…` → `Sound`: `Light` gives loud notes without much force, `Firm` leaves more room for soft ones, `Always the same` ignores how hard you play.

## Everything is tiny, or too big
Interface size in the settings, or Ctrl + Plus and Ctrl + Minus.

=> Audio and MIDI settings…
=> Settings…
