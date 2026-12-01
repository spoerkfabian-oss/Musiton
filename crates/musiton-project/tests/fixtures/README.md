# Song file fixtures

Song files saved by earlier builds, kept unchanged. `tests/project.rs` (`songs_saved_by_older_builds_still_load`) loads each one, so a renamed field or a missing `serde(default)` breaks the build instead of users' songs.

- `format-1-2026-12-01.musiton`: format version 1 as of 2026-12-01 (tracks, MIDI and audio clips with controller changes, warp and envelope, automation, tempo ramp, meter change, markers, chord lane, MIDI controller link, loop). Written by the ignored test `write_fixture`.

When the format grows, add a new file (run `write_fixture` with a new name) next to the old ones; never rewrite an old fixture.
