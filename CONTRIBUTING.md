# Contributing to OpenMode

Thanks for helping. Support for more peripherals is the most useful contribution: if you own a mouse, headset or keyboard that OpenMode doesn't know yet, you can add it.

## Ways to help

- **Add a device.** Follow [docs/ADDING-A-DEVICE.md](docs/ADDING-A-DEVICE.md). Many Logitech HID++ mice only need their product ID added.
- **Confirm a device.** New devices start as `Untested`. Run the checks in [docs/HARDWARE-CHECKS.md](docs/HARDWARE-CHECKS.md) on your hardware and report the results in an issue or a PR.
- **Report a bug.** Open an issue with your device, Windows version, what you did and what happened. Output from `om probe` and `OP_TRACE=1 om read` helps a lot.
- **Fix or improve something.** For a bigger change (a new kind of control, a new screen), open an issue first so we can agree on the approach.

## Workflow

1. Fork the repo and create a branch from `main`.
2. Make your change. Keep each PR to one device or one feature.
3. Check that it builds and passes:

   ```powershell
   cargo fmt --all -- --check
   cargo clippy --all-targets -- -D warnings
   cargo test
   ```

4. Commit with a sign-off (see below) and open a pull request against `main`.

`main` is protected: every change lands through a pull request and is merged by squash or rebase, so keep the PR title readable as one commit message. CI runs the same checks on Windows, plus `cargo deny check` (dependency licenses and advisories) and a release build with a size budget; all of them must pass before a PR can merge.

Maintainers: releases are published from version tags; see [docs/RELEASING.md](docs/RELEASING.md).

## Sign your commits (DCO)

OpenMode uses the [Developer Certificate of Origin](https://developercertificate.org/) instead of a CLA. Adding a `Signed-off-by` line certifies that you wrote the change, or otherwise have the right to submit it under the project's license:

```powershell
git commit -s -m "Add Logitech G502 X Lightspeed"
```

This adds `Signed-off-by: Your Name <you@example.com>` using your git name and email.

## Rules for device code

These keep users' hardware safe:

- **Never implement firmware update or DFU.**
- **Read back every write.** If a setting is write-only, mark it so.
- **Don't write a device's onboard memory** (profiles, stages) without a verified capture and a read → CRC → write → verify path.
- **Keep `om-protocols` pure:** encode and decode only, with no I/O or OS calls, and tests on real captured frames in `tests/fixtures/`.
- **Copy protocol facts, not code.** You may read other projects for byte layouts and IDs, but write your own code and credit the source in `docs/protocols/` and [docs/ARCHITECTURE.md](docs/ARCHITECTURE.md) §8 ([DECISIONS #5](docs/DECISIONS.md)).
- Don't include serial numbers or other personal data in fixtures. Replace them with zeros.

## License

By contributing, you agree that your contributions are licensed under the [GNU General Public License v3.0 or later](LICENSE), the same as the rest of OpenMode.
