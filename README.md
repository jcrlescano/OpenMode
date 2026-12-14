# OpenMode

<img src="docs/design/brand/openmode-256.png" width="96" alt="OpenMode icon">

OpenMode is a small Windows app that lets you keep settings per profile for your monitor, mouse, keyboard and headset, and switch between them in one click or automatically when an app or game starts. It replaces the vendor apps (G HUB, NGENUITY, Razer Synapse) for the devices it supports.

What it does:

- Profiles that cover every device at once: DPI, polling rate and buttons on the mouse (plus Windows' own pointer speed and "Enhance pointer precision"), lighting and game mode on the keyboard, sidetone and equalizer on the headset, and resolution and scaling on the monitor.
- App rules: pick an app and a profile, and the profile is used while that app is in front.
- Battery levels for your wireless mouse and headset in the tray, with low-battery alerts.
- It stays light: one small tray process while you play (about 2 MB of memory, ~0% CPU), and no input hooks, so mouse movement and clicks go straight to Windows.

**[Download the latest version](https://github.com/jcrlescano/OpenMode/releases/latest)** (Windows 10 and 11, free). See [Install](#install) for which file to pick.

Status: **v0.5**, early but in daily use. See [docs/ROADMAP.md](docs/ROADMAP.md) for what's done and what's next. Formerly called open-peripherals ([DECISIONS #11](docs/DECISIONS.md)).

## Contents

- [Supported devices](#supported-devices)
- [Install](#install)
- [Using OpenMode](#using-openmode)
- [Settings and files](#settings-and-files)
- [Troubleshooting](#troubleshooting)
- [FAQ](#faq)
- [Building from source](#building-from-source)
- [The `om` developer CLI](#the-om-developer-cli)
- [Project layout](#project-layout)
- [Documentation](#documentation)
- [Contributing](#contributing)
- [License](#license)

## Supported devices

✅ verified on real hardware · 🟡 partly verified · ⚪ untested (built from public protocol facts) · ➖ the device doesn't have it

### Overview

| Peripheral | Type | Connection (VID:PID) | Status |
|---|---|---|---|
| Logitech PRO X SUPERLIGHT 2 | Mouse | Lightspeed receiver `046D:C54D`, USB-C cable `046D:C09B` | ✅ Verified |
| HyperX Cloud III S Wireless | Headset | USB dongle `03F0:06BE` | ✅ Verified |
| Razer Ornata V3 Tenkeyless | Keyboard | USB cable `1532:02A3` | ✅ Verified |
| LG ULTRAGEAR on an NVIDIA RTX 4070 Ti | Monitor | Any (through Windows' display settings) | ✅ Verified |
| Other monitors and graphics cards | Monitor | Any (through Windows' display settings) | 🟡 Expected to work (the same Windows calls), not tried |
| HyperX Cloud III S Wireless (other dongle) | Headset | USB dongle `03F0:02CC` | ⚪ Untested |
| HyperX Cloud III Wireless | Headset | USB dongle `03F0:05B7`, `03F0:06B7` | ⚪ Untested |
| HyperX Cloud Alpha Wireless | Headset | USB dongle `03F0:098D` | ⚪ Untested |
| Other Logitech HID++ 2.0 mice | Mouse | Lightspeed receivers `046D:C539`, `C53A`, `C53F`, `C541`, `C545`, `C547` and others; Unifying `C52B`, `C532`; Bolt `C548`; USB cable | ⚪ Untested |

### Features

**Mice**

| Feature | PRO X SUPERLIGHT 2 | Other Logitech HID++ 2.0 mice |
|---|---|---|
| Battery, charging, asleep | ✅ | ⚪ (0x1004 / 0x1000 / 0x1001) |
| DPI | ✅ | ⚪ (0x2202; older 0x2201 not built yet) |
| Polling rate | ✅ up to 8 kHz | ⚪ (0x8061; older 0x8060 not built yet) |
| Host / onboard mode | ✅ | ⚪ |
| Profiles, app rules, re-apply on connect | ✅ | ⚪ |
| DPI stages on a button | ✅ | ⚪ |
| Button remap, off, keys, media, DPI actions | ✅ (0x8110) | ⚪ (0x8110 or 0x1B04) |
| Lighting | ➖ | ⚪ (0x8070 / 0x8071, CLI only) |
| Onboard memory, read-only | ✅ read compared with G HUB | ⚪ |

Logitech features are discovered from each mouse at runtime, so a mouse only shows what it actually has.

**Headsets**

| Feature | Cloud III S Wireless | Cloud III Wireless | Cloud Alpha Wireless |
|---|---|---|---|
| Battery, charging, connection | ✅ | ⚪ | ⚪ |
| Sidetone, mic mute, voice prompts, auto power-off | ✅ | not built yet | not built yet |
| 10-band equalizer | ✅ (write-only) | not built yet | not built yet |

**Keyboards**

| Feature | Ornata V3 Tenkeyless |
|---|---|
| Lighting effect: off, static, breathing, spectrum | ✅ |
| Lighting colour: any colour, with a colour picker | ✅ |
| Lighting brightness | ✅ |
| Game mode (Windows key off) | ✅ |
| Profiles, re-apply on connect | ✅ |
| Polling rate | ➖ (the keyboard has no command for it) |
| Battery | ➖ (wired) |

**Monitors**

| Feature | LG ULTRAGEAR (RTX 4070 Ti) | Other monitors and graphics cards |
|---|---|---|
| Resolution per profile (sizes the monitor lists; the refresh rate is kept) | ✅ | 🟡 |
| Scaling: full-screen (stretched), aspect ratio (black bars) | ✅ | 🟡 (done by the graphics driver) |
| Scaling: no scaling | ⚪ | ⚪ |
| Scaling: integer | not built yet (needs NVIDIA's own API) | not built yet |
| App rules switch the resolution, `om run` for Steam launch options | ✅ | 🟡 |

**Own one of the ⚪ devices, or a similar one that isn't listed?** You can make it ✅ in about 15 minutes, mostly read-only: follow [docs/TESTING-DEVICES.md](docs/TESTING-DEVICES.md) and send a **Device test report** issue. The app doesn't tag or question untested devices: this list is where their status is kept. The one exception is the equalizer on a headset it isn't confirmed on, which asks once per session because a wrong value could be loud.

## Install

[![Latest version](https://img.shields.io/github/v/release/jcrlescano/OpenMode?label=latest%20version)](https://github.com/jcrlescano/OpenMode/releases/latest)

These links always download the newest version. Older versions and the release notes are on the [Releases page](https://github.com/jcrlescano/OpenMode/releases).

| File | Pick it if |
|---|---|
| [OpenMode-setup.exe](https://github.com/jcrlescano/OpenMode/releases/latest/download/OpenMode-setup.exe) | You want it installed normally. Most people want this one. |
| [OpenMode-windows-x64.zip](https://github.com/jcrlescano/OpenMode/releases/latest/download/OpenMode-windows-x64.zip) | You want a portable copy: unzip anywhere and run `OpenMode.exe`. It also has `om.exe`, the command-line tool. |
| [SHA256SUMS.txt](https://github.com/jcrlescano/OpenMode/releases/latest/download/SHA256SUMS.txt) | You want to check the download wasn't changed. |

Requirements: Windows 10 or 11, 64-bit. No admin rights needed.

**Installing**

1. Download `OpenMode-setup.exe` and run it.
2. Windows SmartScreen may say it "protected your PC", because the builds aren't code-signed yet. Click **More info**, then **Run anyway**.
3. The installer puts OpenMode in `%LOCALAPPDATA%\Programs\OpenMode` for your user only, adds a Start menu shortcut, and can start it with Windows.
4. OpenMode starts in the tray (bottom right, next to the clock; it may be under the **^** arrow). Double-click the icon to open the settings window.

To update, run the newer setup over the old one; your profiles and settings are kept. To uninstall, use **Settings → Apps → Installed apps → OpenMode**.

**Checking the download (optional)**

```powershell
Get-FileHash .\OpenMode-setup.exe
```

The hash should match the line for that file in `SHA256SUMS.txt`.

**Before changing settings, close G HUB, NGENUITY and Razer Synapse.** OpenMode can read batteries while they run, but they re-apply their own values and fight over the same settings. Monitoring alone works fine side by side.

## Using OpenMode

### Tray icon and taskbar
The tray side is for batteries: devices without one, such as a wired keyboard, only appear in the control window.

- **The tray icon** shows the lowest battery. Hover it for every device's battery.
- **The taskbar indicator** shows each connected device's battery next to the tray. It hides over full-screen games and with an auto-hiding taskbar. Turn it off with **Show on taskbar** in the menu.
- **Left-click** the icon (or the indicator) for the flyout: batteries and connection state. Esc or a click elsewhere closes it.
- **Right-click** for the menu: Open, Profile ▸, Refresh, Show on taskbar, Start with Windows, Exit.
- **Notifications** appear once per discharge for low (30%) and critical (15%) battery.
- Only one copy runs; starting it again opens the flyout.

### The control window
Open it from the menu, by double-clicking the tray icon, or with the flyout's button.

- **Mouse page:** battery, DPI (slider snapped to the sensor's real steps, presets and ± buttons), polling rate, host mode, DPI stages, and **Edit buttons**.
  - **Host mode** is needed to change DPI and rate: the mouse otherwise uses the profile stored in its own memory. Host mode resets when the mouse is switched off, so OpenMode re-applies your settings every time it connects.
  - **Buttons:** each button can act as another mouse button, be turned off, send a key or shortcut (recorded, or common picks), send a media key, or do a DPI action (cycle stages, up, down, or a lower DPI while held).
  - **Windows pointer (applies to all mice):** Windows' own **Pointer speed** (1–20, default 10) and **Enhance pointer precision**, the same two controls as in Windows' Mouse Properties. Windows has one value for every mouse, so they're kept once in the profile in use (not per mouse), every mouse page shows the same panel, and with two mice the last profile applied decides it for both. A profile that doesn't set them leaves Windows' own values; switching to one, or exiting, puts Windows' own values back. The change isn't saved to Windows' settings.
- **Headset page:** battery, sidetone, mic mute, voice prompts, auto power-off, and the **Equalizer** (ten bands, write-only: the headset can't report them back).
- **Monitor page:** each monitor is listed under Devices. Pick a **Resolution** (Windows default, or any size the monitor lists) and a **Scaling** (Aspect ratio, Full-screen, No scaling) from the dropdowns. They're kept in the profile in use and applied at once; the refresh rate doesn't change. Switching to a profile without a resolution, or exiting, puts Windows' own layout back.
- **Keyboard page:** lighting **Effect** (off, static, breathing, spectrum), **Colour**, **Brightness**, and **Game mode** (turns the Windows key off).
  - **Colour:** pick one of nine swatches, or click the colour box next to the `#RRGGBB` value to open a colour field and click or drag to any colour. The keyboard changes when you let go.
  - Colour only applies to Static and Breathing, so it's greyed out under the other effects.
- **Profiles:** save the current settings of every device as a profile, switch with one click (or from the tray's Profile ▸ menu, or the sidebar's profile list), rename, duplicate, import and export. A profile's keyboard lighting and game mode come back whenever the keyboard is plugged in.
  - **App rules:** pick an open app and a profile. When that app comes to the front the profile is applied at once; when it closes, the previous one comes back. A rule changes the monitor's resolution only when its **Resolution** button says "switches".
  - **Steam launch options:** `om run PROFILE -- %command%` uses a profile while the game runs and switches back when it exits (works from a terminal; not yet tried inside Steam itself).
- **Settings:** theme (follow Windows, light, dark), battery alert thresholds, taskbar indicator, start with Windows.

Closing the window ends its process; the tray keeps running.

## Settings and files

Everything lives in `%APPDATA%\OpenMode`:

| File | What |
|---|---|
| `config.toml` | App settings, the profile in use, and app rules |
| `profiles\*.toml` | One file per profile |
| `cache.toml` | Device names and each mouse's button and DPI-stage setup, so they come back on connect |
| `crash.log` | Written only if the app crashes |

`config.toml` keys (all optional; defaults shown):

```toml
poll_interval_secs = 60          # battery poll per connected device, 5–3600
low_battery_percent = 30
critical_battery_percent = 15
show_taskbar = true
theme = "system"                 # "system", "light" or "dark"
# profile = "game"               # set by the app
# [[rules]]                      # set by the app's Profiles page
# exe = "VALORANT-Win64-Shipping.exe"
# profile = "game"
```

The Settings page writes this file and tells the running app to reload it. Uninstalling keeps this folder; delete it by hand to remove your profiles and settings.

## Troubleshooting

| Problem | What to do |
|---|---|
| "Switch to host mode" / DPI can't be changed | The mouse is in onboard mode. Turn on **Host mode** on its page (or `om set "PRO X" host_mode on`). |
| Settings change back by themselves | G HUB, NGENUITY or Razer Synapse is running. Quit it from its tray icon and check Task Manager (`lghub_agent.exe`, `RazerAppEngine.exe`). |
| The keyboard isn't in the tray or the taskbar indicator | That's by design: they show batteries, and a wired keyboard has none. Open the control window. |
| The mouse shows "asleep" | It's off or sleeping. Move it; OpenMode notices within seconds. |
| A side button does nothing after a crash | Start OpenMode again: it repairs the buttons it changed. Switching the mouse off and on (on battery, not the cable) also resets them. |
| A game ignores a key sent by a mouse button | Some anti-cheats block injected keys. Use the game's own binding for that button instead. |
| A device isn't listed | Run `om probe` and open an issue with the output (see [Contributing](CONTRIBUTING.md)). |

For a bug report, the output of `om probe` and `OP_TRACE=1 om read` helps the most.

## FAQ

**Can I use different settings for each game?**
Yes. Make a profile for the game and add an app rule for its `.exe`. The profile is used while the game is in front, and your previous one comes back when you close it.

**Can it change my monitor's resolution per profile, like 1280×960 stretched?**
Yes. On the monitor's page, pick the resolution and set Scaling to Full-screen. The refresh rate stays the same, and Windows' own resolution comes back when you switch to a profile without one or exit OpenMode.

**Do I still need G HUB, NGENUITY or Razer Synapse?**
Not for the settings OpenMode supports. It doesn't do firmware updates or macros. Close those apps while OpenMode changes settings, or they'll put their own values back.

**My device isn't listed.**
Run `om probe` and open an issue with the output, or add it yourself with [docs/ADDING-A-DEVICE.md](docs/ADDING-A-DEVICE.md).

**Does it run on macOS or Linux?**
No, Windows 10 and 11 only.

## Building from source

You need Windows and a stable Rust toolchain with the MSVC target ([rustup](https://rustup.rs/), plus the Visual Studio C++ build tools that rustup offers to install). No other C toolchain is needed: HID goes through `hidapi`'s pure-Rust `windows-native` backend.

```powershell
git clone https://github.com/jcrlescano/OpenMode.git
cd OpenMode
cargo build --release
.\target\release\OpenMode.exe
```

Run the same checks CI runs before opening a pull request:

```powershell
cargo fmt --all -- --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
```

Developer flags for `OpenMode.exe`:
- `--window` opens the control window process directly (the tray normally starts it). It connects to the running tray app, and shows "app not running" without one.
- `--crash-test` panics after 3 s, to check `crash.log` and the icon cleanup.
- Built with `--features ui-snapshot`, `--ui-snapshot <dir>` renders the tray icons and the flyout to PNG.

The theme colours are generated at build time from [docs/design/system/tokens.json](docs/design/system/tokens.json).

## The `om` developer CLI

`om` talks to devices directly, without the app. Run it as `cargo run -q -p om-cli -- <command>`, or use `om.exe` from the release zip. **Quit the tray app first** when using commands that write: its engine re-applies your saved setup.

| Command | What it does |
|---|---|
| `om probe [--all]` | List HID interfaces (Logitech and HyperX first; `--all` shows every one, with row numbers, e.g. a Razer keyboard's collections) |
| `om desc "#N"` | The report ids, directions and lengths of interface row N |
| `om sniff "#N"` or `om sniff VVVV:PPPP` | Hex-dump input reports until Ctrl+C |
| `om read` | Every supported device: battery, charging, connection |
| `om features` | The HID++ feature table of each Logitech device |
| `om get [DEVICE]` | DPI (with the sensor range) and every setting, read-only |
| `om set DEVICE SETTING VALUE` | Change a setting and read it back, e.g. `om set "PRO X" dpi 800`, `om set Ornata lighting.effect static`, `om set Ornata lighting.color #1F2AFF` (or a name like `red`) |
| `om buttons [DEVICE]` | List mouse buttons; `set ID TARGET\|off\|default` or `reset` to change them |
| `om spy [listen \| disable N \| restore]` | Check HID++ 0x8110 MouseButtonSpy |
| `om lighting [DEVICE] …` | List or set lighting zones (Logitech 0x8070/0x8071, Razer keyboards) |
| `om onboard [DEVICE] [--save FILE]` | Read the profiles in a Logitech mouse's own memory, read-only |
| `om watch` | Run the engine and print every change until Ctrl+C |
| `om ipc [refresh]` | Talk to the running app through its named pipes |
| `om help` | Full usage |

`DEVICE` matches any part of a device's name or key, so `"PRO X"` or `Cloud` is enough.

Environment variables:
- `OP_TRACE=1` prints every frame sent and received. Use it for bug reports and to record test fixtures.
- `OP_TRACE=engine` prints only the engine's decisions: opens, retries, rescans.

## Project layout

| Path | What |
|---|---|
| `crates/om-core` | Device model, capability traits, setting schema, errors |
| `crates/om-hid` | `Transport` trait, hidapi backend, `MockTransport` for tests |
| `crates/om-protocols` | Pure codecs (HID++, HyperX, Razer), with no I/O |
| `crates/om-devices` | Drivers that map protocol features to capabilities |
| `crates/om-engine` | The worker thread that owns all device I/O; config, profiles, bindings |
| `crates/om-cli` | The `om` developer CLI |
| `crates/om-app` | `OpenMode.exe`: tray, flyout, taskbar indicator, control window (`--window`) |
| `tests/fixtures/` | Frames captured from real devices, replayed by the tests |
| `installer/` | The Inno Setup script |
| `docs/` | Architecture, roadmap, decisions, protocol notes, designs |

## Documentation

| Doc | What's in it |
|---|---|
| [ARCHITECTURE.md](docs/ARCHITECTURE.md) | Start here: layers, the capability model, the engine, processes, performance, safety, testing |
| [ROADMAP.md](docs/ROADMAP.md) | Milestones, what's done, and the test hardware matrix |
| [DECISIONS.md](docs/DECISIONS.md) | Architecture decision log |
| [UI-DESIGN.md](docs/UI-DESIGN.md) | Surfaces, navigation, **how each device gets its page from its capabilities**, states, the window's code map, the theme |
| [TESTING-DEVICES.md](docs/TESTING-DEVICES.md) | How to test an untested device and report the result |
| [ADDING-A-DEVICE.md](docs/ADDING-A-DEVICE.md) | Step-by-step guide for new products, protocols and controls |
| [protocols/](docs/protocols/) | Byte-level notes for Logitech HID++ 2.0 and HyperX |
| [RELEASING.md](docs/RELEASING.md) | How releases are built and published |

## Contributing

Support for more mice, headsets and keyboards is welcome, and so are test reports for untested devices ([docs/TESTING-DEVICES.md](docs/TESTING-DEVICES.md)). Read [CONTRIBUTING.md](CONTRIBUTING.md), then [docs/ADDING-A-DEVICE.md](docs/ADDING-A-DEVICE.md). Sign off your commits (`git commit -s`); no CLA is needed. Security issues: see [SECURITY.md](SECURITY.md).

## License

OpenMode is free software under the [GNU General Public License v3.0 or later](LICENSE) (`GPL-3.0-or-later`, [DECISIONS #6](docs/DECISIONS.md)). Anyone who ships a modified version must share its source under the same license.

Protocol facts are re-implemented from public references; no code is copied from the projects listed in [docs/ARCHITECTURE.md](docs/ARCHITECTURE.md) §9.

The control window embeds Space Grotesk, IBM Plex Sans and IBM Plex Mono, all under the SIL Open Font License 1.1; see [crates/om-app/assets/fonts](crates/om-app/assets/fonts/README.md).

OpenMode is not affiliated with Logitech, HyperX/HP, Razer, LG, NVIDIA or Valve. Product and game names are used only to say what it works with.
