---
name: musiton-check
description: The checks Musiton requires before every commit, and how to see the real app (headless screenshots, remote control) to verify UI changes. Use before every commit and whenever a change is visible in the window.
---

# Checks before a commit

```bash
cargo fmt --all
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
```
All three must pass. The full test run takes several minutes: run it in the background. Commit straight to `main` with Conventional Commits (`feat:`, `fix:`, `refactor:`, `test:`, `docs:`), push, and keep `docs/GUIDE.md` / ARCHITECTURE / NOTES current in the same change.

# Seeing the app (Linux container)

1. `Xvfb :91 -screen 0 1600x1000x24 &` then run `DISPLAY=:91 MUSITON_RENDERER=opengl ./target/debug/musiton --remote-control &`.
2. Drive it with `./target/debug/musiton --remote '{"cmd":"demo"}'`, `{"cmd":"click","x":…,"y":…}`, `{"cmd":"key",…}`, `{"cmd":"screenshot","path":"…png"}` (commands in `crates/musiton-app/src/remote.rs`). `xdotool` works too.
3. Look at the screenshot (Read the PNG) before telling the owner a UI change works. The start window does not open with `--remote-control`.

# Hearing it
Render offline in a temporary test (copy into `crates/*/tests/`, run, delete) and analyse the WAV with numpy (peak, RMS, spectrum). Never leave temporary tests in the repo.

# Reading a song
`cargo run -q -p musiton-app -- --print-song "<template>|demo|file.musiton"` prints tracks, devices and notes with chord names.
