# Contributing to OpenMode

Thanks for helping. Support for more peripherals is the most useful contribution: if you own a mouse, headset or keyboard that OpenMode doesn't know yet, you can add it, and if you own one marked `Untested`, you can confirm it.

## Contents

- [Ways to help](#ways-to-help)
- [Set up a development environment](#set-up-a-development-environment)
- [How the code is organised](#how-the-code-is-organised)
- [Workflow](#workflow)
- [Testing](#testing)
- [Working with real hardware](#working-with-real-hardware)
- [Capturing fixtures](#capturing-fixtures)
- [Code style](#code-style)
- [Documentation](#documentation)
- [Sign your commits (DCO)](#sign-your-commits-dco)
- [Rules for device code](#rules-for-device-code)
- [License](#license)

## Ways to help

- **Test a device.** Devices start as `Untested`. If you own one, follow [docs/TESTING-DEVICES.md](docs/TESTING-DEVICES.md) (about 15 minutes, mostly read-only) and send a Device test report issue. No coding needed.
- **Add a device.** Follow [docs/ADDING-A-DEVICE.md](docs/ADDING-A-DEVICE.md). Many Logitech HID++ mice only need their product ID added.
- **Report a bug.** Open an issue with:
  - your device, its connection (receiver, dongle, cable) and Windows version
  - what you did, what you expected, and what happened
  - the output of `om probe` and `OP_TRACE=1 om read`
  - `%APPDATA%\OpenMode\crash.log`, if the app crashed
- **Fix or improve something.** For a bigger change (a new kind of control, a new screen, a new dependency), open an issue first so we can agree on the approach before you spend time on it.
- **Security problems** go through [SECURITY.md](SECURITY.md), never a public issue.

## Set up a development environment

1. **Windows 10 or 11.** OpenMode is Windows-only for now.
2. **Rust, stable, MSVC target.** Install with [rustup](https://rustup.rs/) and accept its offer to install the Visual Studio C++ build tools. No other C toolchain is needed: HID goes through `hidapi`'s pure-Rust `windows-native` backend.
3. Clone and build:

   ```powershell
   git clone https://github.com/<you>/OpenMode.git
   cd OpenMode
   cargo build
   cargo test --workspace
   ```

4. Run the app with `cargo run -p om-app`, or the CLI with `cargo run -q -p om-cli -- read`.

Optional:
- [`cargo-deny`](https://github.com/EmbarkStudios/cargo-deny) (`cargo install cargo-deny`) to run the dependency check locally: `cargo deny check`.
- [Inno Setup 6](https://jrsoftware.org/isinfo.php) only if you change the installer ([docs/RELEASING.md](docs/RELEASING.md)).

## How the code is organised

The workspace is split so that device logic can be tested without devices. Read [docs/ARCHITECTURE.md](docs/ARCHITECTURE.md) for the full picture; in short:

| Crate | Owns | Rules |
|---|---|---|
| `om-core` | Device model, capability traits (`Battery`, `Dpi`, `Buttons`, `Lighting`, …), the `SettingDesc` schema, errors | No I/O |
| `om-hid` | The `Transport` trait, the hidapi backend, `MockTransport` | The only crate that opens HID devices |
| `om-protocols` | Codecs: build requests, parse replies | **Pure**: no I/O, no OS calls, tested on captured bytes |
| `om-devices` | Drivers: map protocol features to capabilities; the driver registry | Talks to devices only through `Transport` |
| `om-engine` | The worker thread that owns all device I/O; config, profiles, bindings, app rules | `core.rs` has no threads and an explicit clock, so it's testable |
| `om-cli` | `om`, the developer CLI | |
| `om-app` | `OpenMode.exe`: tray, flyout, taskbar indicator, and the GPUI control window (`--window`, its own process) | Never touches devices directly; everything goes through the engine |

Where a change usually goes:
- **New device on a known protocol:** `om-devices` (a product ID, or a new `HyperxSpec`).
- **New protocol feature:** codec in `om-protocols`, capability in `om-core` if it's a new kind of control, driver code in `om-devices`, then UI in `om-app/src/window/`.
- **New simple setting** (a toggle, a number, a choice): describe it as a `SettingDesc` in the driver. The window draws it automatically; no UI code needed.
- **Anything in the window:** read [docs/UI-DESIGN.md §4](docs/UI-DESIGN.md#4-how-each-device-gets-its-page) first. It shows how a device's page is built from its capabilities, and what to touch to add a panel.

## Workflow

1. Fork the repo and create a branch from `main` with a short descriptive name (`g502x-lightspeed`, `fix-asleep-backoff`).
2. Make your change. Keep each PR to **one device or one feature**.
3. Run the checks (the same ones CI runs):

   ```powershell
   cargo fmt --all -- --check
   cargo clippy --workspace --all-targets -- -D warnings
   cargo test --workspace
   ```

4. Commit with a sign-off (see below) and open a pull request against `main`. Fill in the template: what changed, and **how it was tested, on which hardware**.
5. A maintainer reviews it. Push follow-up commits to the same branch; a PR is usually squashed on merge, so the history inside it doesn't need to be tidy.

`main` is protected: every change lands through a pull request and is merged by squash or rebase, so keep the PR title readable as one commit message (e.g. "Logitech: add G502 X Lightspeed"). CI must pass before a PR can merge:
- **Check:** fmt, clippy and tests on Windows.
- **Dependencies:** `cargo deny check` (licenses compatible with GPL-3.0, security advisories, banned crates; see `deny.toml`).
- **Release build:** with a size budget: `OpenMode.exe` must stay under 15 MB.

Maintainers: releases are published from version tags; see [docs/RELEASING.md](docs/RELEASING.md). Nobody bumps the version in a PR.

## Testing

Every layer is tested without hardware, so CI can run everything:

- **Codecs (`om-protocols`):** unit tests on real frames from `tests/fixtures/<vendor>/`. Test every branch of a parser: valid replies, error replies, short or malformed input.
- **Drivers (`om-devices`):** `MockTransport` replays a request → reply script, so discovery, sleeping devices, error replies and read-back after a write are all tested.
- **Engine (`om-engine`):** `core.rs` takes an explicit clock and mock devices, so timing (backoff, debounce, re-apply on connect) is tested without sleeping.
- **UI (`om-app`):** `model.rs` (what to show) is pure and tested. For drawing, build with `--features ui-snapshot` and render the icons and flyout to PNG.

Add tests with your change. A protocol change without a test on captured bytes won't be merged.

## Working with real hardware

- **Close G HUB and NGENUITY** before testing writes. They hold the same settings and re-apply their own values. Check Task Manager for `lghub_agent.exe`.
- **Quit the tray app** before using `om` commands that write; its engine re-applies the saved setup and will undo your test.
- Read first: `om get` shows the current values. Note them so you can put them back.
- Every `om set` prints `old -> new (read back from the device)`. If the read-back doesn't match, the write didn't work, even if the device didn't complain.
- Logitech mice need **host mode** for DPI and rate writes (`om set DEVICE host_mode on`). Turning it off brings back the onboard values.

### Confirming a device

Testing an untested device has its own guide: **[docs/TESTING-DEVICES.md](docs/TESTING-DEVICES.md)**. In short:

1. Download the release zip, close the vendor app, and quit OpenMode.
2. Run the read-only steps (`om probe`, `om read`, `om get`) and compare with the vendor app.
3. Change each setting with `om set`, check the device really changed, and put it back.
4. Check the device in the app window, and record a trace with `OP_TRACE=1`.
5. Open a **Device test report** issue (the form asks for everything above).

A maintainer then reviews it, adds the trace as a test fixture, marks the device verified in code (`VERIFIED_PIDS` for Logitech, `confirmed: true` for HyperX), and updates the README table and the hardware matrix in [docs/ROADMAP.md](docs/ROADMAP.md). The guide's last section has the full checklist.

## Capturing fixtures

Fixtures are real bytes from real devices, used by the tests.

- **Our own traffic:** `OP_TRACE=1 om read > trace.txt` (or `om get`, `om lighting`, …) records every frame sent and received.
- **The vendor app's traffic:** `om probe --all` to find the interface, `om desc "#N"` to see its reports, then `om sniff "#N"` while you change one setting at a time in the vendor app.
- Save them as `tests/fixtures/<vendor>/<device>-<pid>-<what>.txt`, e.g. `superlight2-c54d-read.txt`.
- **Remove personal data:** replace serial numbers and any unique ids with zeros.

## Code style

- `rustfmt` (config in `rustfmt.toml`, width 100) and `clippy -D warnings` are enforced by CI.
- Rust 2024 edition, stable toolchain.
- No async runtime: the engine is one worker thread with channels.
- Keep the idle cost at zero: no timers or polling where an event exists. Battery polling is once a minute per device.
- New dependencies need a reason in the PR and must pass `cargo deny`. Prefer small crates; the release exe has a 15 MB budget.
- Comments explain *why* and cite the protocol doc a fact came from (e.g. `docs/protocols/logitech-hidpp.md`).

## Documentation

Update the docs in the same PR as the code:
- New or changed protocol bytes → `docs/protocols/<vendor>.md`, with where the facts came from.
- A device confirmed on hardware → the hardware matrix in `docs/ROADMAP.md`.
- An architecture choice → a new entry in `docs/DECISIONS.md` (add, don't edit old entries).
- A new command or user-facing feature → `README.md`.

## Sign your commits (DCO)

OpenMode uses the [Developer Certificate of Origin](https://developercertificate.org/) instead of a CLA. Adding a `Signed-off-by` line certifies that you wrote the change, or otherwise have the right to submit it under the project's license:

```powershell
git commit -s -m "Add Logitech G502 X Lightspeed"
```

This adds `Signed-off-by: Your Name <you@example.com>` using your git name and email. Forgot it? `git commit --amend -s` for the last commit, or `git rebase --signoff main` for all of them, then force-push your branch.

## Rules for device code

These keep users' hardware safe:

- **Never implement firmware update or DFU.**
- **Read back every write.** If a setting is write-only, mark it so, and the UI says so.
- **Don't write a device's onboard memory** (profiles, stages) without a verified capture and a read → CRC → write → verify path.
- **Put back what you change.** Temporary changes (diverted buttons, host mode, button mappings) are undone on exit and repaired after a crash.
- **Never hook input** (`WH_MOUSE_LL`, `WH_KEYBOARD_LL`): it adds latency to every click and every game. Use the device's own reports.
- **New devices start as `Untested`** until someone with the hardware confirms each feature.
- **Keep `om-protocols` pure:** encode and decode only, with no I/O or OS calls, and tests on real captured frames in `tests/fixtures/`.
- **Copy protocol facts, not code.** You may read other projects for byte layouts and IDs, but write your own code and credit the source in `docs/protocols/` and [docs/ARCHITECTURE.md](docs/ARCHITECTURE.md) §9 ([DECISIONS #5](docs/DECISIONS.md)).
- Don't include serial numbers or other personal data in fixtures. Replace them with zeros.

## License

By contributing, you agree that your contributions are licensed under the [GNU General Public License v3.0 or later](LICENSE), the same as the rest of OpenMode.
