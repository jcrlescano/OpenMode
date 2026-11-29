## What this changes

<!-- One or two sentences. For a new device: its name, vendor, VID:PID and connection (receiver, Bluetooth, cable). -->

## How it was tested

<!-- Commands you ran and on which hardware. For a device: `om probe`, `om read`, `om get`, and any `om set` you tried. -->

## Checklist

- [ ] `cargo fmt --all -- --check`, `cargo clippy --all-targets -- -D warnings` and `cargo test` pass
- [ ] Commits are signed off (`git commit -s`)
- [ ] New or changed protocol bytes are documented in `docs/protocols/` and have tests on captured frames in `tests/fixtures/`
- [ ] Every write is read back (or marked write-only)
- [ ] Fixtures contain no serial numbers or other personal data
- [ ] For a device: the hardware matrix in `docs/ROADMAP.md` is updated, and the device is `Untested` unless it was checked on real hardware
