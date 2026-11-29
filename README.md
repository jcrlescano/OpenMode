# OpenMode

<img src="docs/design/brand/openmode-256.png" width="96" alt="OpenMode icon">

A native Rust app for Windows that **monitors** wireless peripherals (battery, connection) and **controls** them (DPI, polling rate, buttons, lighting, profiles, headset settings) without vendor software.

Status: **early development**. The tray app, control window and profiles work; see [docs/ROADMAP.md](docs/ROADMAP.md). Formerly called open-peripherals ([DECISIONS #11](docs/DECISIONS.md)).

First devices: Logitech PRO X SUPERLIGHT 2 (HID++ 2.0 over Lightspeed) and HyperX wireless headsets.

## Build

Requires a stable Rust toolchain (MSVC target on Windows). No C toolchain is needed: HID goes through `hidapi`'s pure-Rust `windows-native` backend.

```powershell
cargo build
cargo test
cargo clippy --all-targets -- -D warnings
```

## The app (tray)

```powershell
cargo build --release -p om-app
.\target\release\OpenMode.exe
```

- **The tray icon** shows the lowest battery. Hover for a tooltip with every device.
- **Left-click** opens the flyout (Esc or click away to close).
- **Right-click** opens the menu: Refresh now, Start with Windows, Exit.
- **Notifications** appear for low and critical battery (thresholds in `%APPDATA%\OpenMode\config.toml`).
- **The control window:** "Open OpenMode" in the menu, a double-click on the tray icon, or the flyout's button opens it. It runs as its own process (`OpenMode.exe --window`) and exits when closed.
- Only one copy runs; starting it again opens the flyout.
- Dev flags:
  - `--crash-test` panics after 3 s, to check `crash.log` and icon cleanup.
  - Built with `--features ui-snapshot`, `--ui-snapshot <dir>` renders the icons and the flyout to PNG.

## The `om` CLI

```powershell
cargo run -p om-cli -- probe          # Logitech/HyperX HID interfaces
cargo run -p om-cli -- probe --all    # every HID interface, with row numbers
cargo run -p om-cli -- sniff "#15"    # hex-dump input reports from row 15 until Ctrl+C
cargo run -p om-cli -- desc "#15"     # report ids, directions and lengths of row 15
cargo run -p om-cli -- read           # every supported device: battery, charging, link
cargo run -p om-cli -- get            # DPI (with the sensor range) and every setting, read-only
cargo run -p om-cli -- set "PRO X" dpi 800        # change a setting (read back); see `om help`
cargo run -p om-cli -- watch          # run the engine: hotplug, pushes, polling; prints every change
cargo run -p om-cli -- features       # HID++ feature table of each Logitech device
```

Set `OP_TRACE=1` to print every frame the drivers send and receive. That's useful for debugging and for capturing test fixtures. `OP_TRACE=engine` prints only the engine's decisions: opens, retries and rescans.

`om probe` shows VID, PID, usage page:usage, input/output report lengths (including the report id), USB interface, product, serial and path. Use it together with `om sniff` to capture bytes while a vendor app changes a setting.

## Layout

| Path | What |
|---|---|
| `crates/om-core` | Device model, capability traits, setting schema, errors |
| `crates/om-hid` | `Transport` trait, hidapi backend, `MockTransport` |
| `crates/om-protocols` | Pure codecs (HID++, HyperX); no I/O |
| `crates/om-devices` | Drivers mapping protocol features to capabilities |
| `crates/om-engine` | Worker thread owning all device I/O |
| `crates/om-cli` | `om` developer CLI |
| `crates/om-app` | Tray, flyout, taskbar indicator, control window (`--window`) |
| `spikes/` | Throwaway milestone-0 experiments, outside the workspace |
| `docs/` | Plan, architecture, roadmap, decisions, protocol notes, designs |

Start with [docs/PLAN.md](docs/PLAN.md).

## Contributing

Support for more mice, headsets and keyboards is welcome. Read [CONTRIBUTING.md](CONTRIBUTING.md), then [docs/ADDING-A-DEVICE.md](docs/ADDING-A-DEVICE.md). Sign off your commits (`git commit -s`); no CLA is needed.

## License

OpenMode is free software under the [GNU General Public License v3.0 or later](LICENSE) (`GPL-3.0-or-later`, [DECISIONS #6](docs/DECISIONS.md)). Anyone who ships a modified version must share its source under the same license.

Protocol facts are re-implemented from public references; no code is copied from the projects listed in [docs/ARCHITECTURE.md](docs/ARCHITECTURE.md) §8.

The control window embeds Space Grotesk, IBM Plex Sans and IBM Plex Mono, all under the SIL Open Font License 1.1; see [crates/om-app/assets/fonts](crates/om-app/assets/fonts/README.md).
