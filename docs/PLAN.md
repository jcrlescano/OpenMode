# open-peripherals — Plan

A native Rust app for Windows that **monitors** wireless peripherals (battery, connection) and **controls** them (DPI, polling rate, buttons, lighting, profiles, and headset settings) without vendor software.
- The monitoring side matches [cngksy/wireless-battery](https://github.com/cngksy/wireless-battery).
- The control side covers the same ground as [OpenMouse](https://github.com/OpenMouse-Project).
- Both are built on one lightweight architecture where devices are easy to extend.

**First devices:** the Logitech PRO X SUPERLIGHT 2 (HID++ 2.0, Lightspeed) and the HyperX Cloud III S Wireless (DECISIONS #9).

## Documents
| Doc | What's in it |
|---|---|
| [ARCHITECTURE.md](ARCHITECTURE.md) | Layers, the capability model, the extension points, the engine, performance and safety |
| [ROADMAP.md](ROADMAP.md) | Milestones with tasks, "done when" checks, sizes, and the test hardware matrix |
| [UI-DESIGN.md](UI-DESIGN.md) | Surfaces, navigation, the device page, how capabilities map to UI components, states, the theme in Rust |
| [DECISIONS.md](DECISIONS.md) | Architecture decision log (the license decision is still open) |
| [HARDWARE-CHECKS.md](HARDWARE-CHECKS.md) | Hardware checks still to run on your devices (M4–M6) |
| [ADDING-A-DEVICE.md](ADDING-A-DEVICE.md) | Step-by-step guide for new products, protocols and controls |
| [protocols/logitech-hidpp.md](protocols/logitech-hidpp.md) | HID++ 2.0 transport, receivers and features |
| [protocols/hyperx.md](protocols/hyperx.md) | HyperX spec model, Cloud III S Wireless and sibling bytes |
| [design/system/](design/system/) | Design system copy: `tokens.json` (light + dark), README, components |
| [design/screens/](design/screens/) | Screen mockups (light + dark) |

**Live design files:**
- Design system: https://claude.ai/artifact/Efj6Dkt6dsyJMMi34GEehm
- Screens canvas: https://claude.ai/artifact/WjmqYaqPi9R8TfxwcaWaAv

## Key decisions
| Decision | Choice | Why |
|---|---|---|
| Language/UI | Rust + GPUI control window in its own process (on demand) + native Win32 tray and flyout | native, fast; while idle only a ~10 MB process with no window and no GPU surface (DECISIONS #8) |
| HID | `hidapi`, pure-Rust `windows-native` backend | no C toolchain; shared HID access |
| Concurrency | one engine worker thread + channels, no async runtime | no locks; I/O to each device is serialised |
| Device model | capability accessors + a generic `SettingDesc` schema | new devices and knobs need little or no new code |
| Codecs | the separate `op-protocols` crate has no I/O | tests run on captured bytes |
| Process | main process (engine + tray + flyout) + short-lived GPUI window process over a named pipe | GPUI cannot idle without a window and keeps ~60 MB once started (S2) |
| License | our choice (e.g. MIT OR Apache-2.0); we copy protocol facts, not code | the references are GPL/AGPL |

## Milestones

**0. Spikes (risk first)**
- Can `hidapi` open the Logitech `FF00` and HyperX `FF43` interfaces while G HUB or NGENUITY is running?
- Does GPUI work with a tray on another thread? Measure GPUI's idle RAM with the window open and closed.
- Check that the SUPERLIGHT 2 (onboard mode by default) accepts a host DPI change after switching to host mode.

**1. Foundations**
- Workspace, `op-core` (types, capability traits, setting schema), `op-hid` (+ `MockTransport`).
- `op probe` lists HID interfaces, and `op sniff` dumps reports.

**2. Monitoring for your two devices**
- HID++: discovery, caching, battery (0x1004/0x1000/0x1001), name, push events.
- HyperX Cloud III S Wireless: battery, charging and link.
- `op read` prints battery for both.

**3. Engine**
- Worker thread, hotplug, polling and backoff, commands, read-back verification, state snapshots.

**4. Tray app (first usable build)**
- Dynamic battery icon, tooltip, menu, low-battery toasts, autostart.
- A taskbar indicator showing every connected device's battery (DECISIONS #10).

**5. Control: Logitech**
- DPI (0x2202), report rate (0x8061), and host/onboard mode (0x8100 mode switch only). The legacy 0x2201/0x8060 paths come later, for other mice.
- `op get` / `op set` from the CLI.

**6. Control: HyperX**
- Capture the sidetone, auto-off and voice-prompt commands, then expose them as generic settings.

**7. GPUI control window (own process, over the named pipe)**
- Device sidebar, battery and DPI panels, and the auto-generated settings panels.

**8. Profiles**
- Host profiles in TOML, applied on connect, plus a tray quick-switch.
- Then foreground-app rules (`SetWinEventHook`).

**9. Advanced control**
- Button remapping (0x1B04), lighting (0x8070/0x8071), and onboard profile editing (0x8100, read → verify → write).

**10. Packaging and CI**
- Single exe + portable zip, and later an installer.
- GitHub Actions running clippy, test and release.

**Later**
- Bluetooth/WinRT battery, XInput controllers, more vendors (Razer, SteelSeries, HyperX siblings), keyboards.
- A background service + IPC split and Linux (hidapi + hidraw).

## Testing
- **Codecs:** pure functions, tested with captured frames in `tests/fixtures/<device>/`. Parsers are fuzzed with `cargo fuzz`.
- **Drivers:** `MockTransport` replays request → reply scripts. That covers discovery, sleeping devices, error replies and write verification.
- **End-to-end:** `op-cli` against the real hardware.

## Risks
| Risk | Likelihood | Impact | Mitigation |
|---|---|---|---|
| G HUB / NGENUITY take exclusive access or fight over settings | Medium | High | Spike S1. Use our own HID++ sw_id. Show a conflict banner. Tell users to close vendor apps for control (monitoring still works). |
| GPUI on Windows: idle RAM or tray integration falls short | **Happened (S2)** | Medium | GPUI runs only in the short-lived window process, and the tray and flyout are native (DECISIONS #8). |
| Logitech onboard mode ignores host writes | High | Medium | Spike S3. Use an explicit host/onboard switch with a warning. |
| HyperX control bytes are unknown or differ by firmware | Medium | Medium | Capture with `op sniff` and mark settings write-only where they can't be read back. |
| Writing bad data to device memory | Low | High | No firmware writes. Read back after every write. Onboard writes only behind verified captures. |
| Scope creep from "support everything" | High | Medium | Two devices until v0.3. New vendors only through ADDING-A-DEVICE. |

## Open questions
- Which license do we want?

**Answered:** the mouse is a PRO X SUPERLIGHT 2. That means DPI over 0x2202, report rate over 0x8061, onboard mode by default, and no lighting. See [protocols/logitech-hidpp.md](protocols/logitech-hidpp.md#first-target-pro-x-superlight-2).
