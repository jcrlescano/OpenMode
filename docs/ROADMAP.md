# OpenMode — Roadmap

Each milestone ends with something you can run, plus a short list of **done when** checks.
- **Estimates** are for one developer working part-time (about 10 h/week), so treat them as relative sizes.
- **Status:** ☐ not started · ◐ in progress · ☑ done.

| # | Milestone | Size | Status |
|---|---|---|---|
| 0 | Spikes | 1 week | ☑ |
| 1 | Foundations + `om probe` | 1 week | ☑ |
| 2 | Monitoring: Logitech + HyperX | 2 weeks | ☑ |
| 3 | Engine | 2 weeks | ☑ |
| 4 | Tray app (**first usable build, v0.1**) | 2 weeks | ☑ |
| 5 | Control: Logitech DPI and polling rate | 2 weeks | ☑ |
| 6 | Control: HyperX headset settings | 1–2 weeks | ☑ |
| 7 | GPUI control window, own process (**v0.2**) | 3 weeks | ☑ |
| 8 | Profiles + app rules (**v0.3**) | 2 weeks | ◐ |
| 9 | Buttons, lighting, onboard profiles | 4+ weeks | ◐ |
| 10 | Packaging, CI, releases (runs alongside from M4) | ongoing | ◐ |
<<<<<<< HEAD
| 11 | Monitors in profiles (on hold, branch `m11-monitors`) | 9–11 weeks | ◐ |
| 12 | Razer keyboard (**v0.5**) | 2–3 weeks | ☑ |
=======
| 11 | Monitors in profiles: resolution, refresh, colour enhancement ([plan](MONITORS-PLAN.md)) | 9–11 weeks | ☐ |
| 12 | Keyboard: Razer Ornata V3 TKL (lighting, game mode; [plan §9](MONITORS-PLAN.md#9-the-keyboard)) | 2–3 weeks | ☐ |
>>>>>>> 7d55689 (Plan: monitors in profiles (M11) and the Razer keyboard (M12))

---

## M0: Spikes (prove the risky parts first)

Throwaway experiments that answered the risky questions before the real code was written. **Closed 2026-11-30:** the spike code and write-ups were removed from the repo (they stay in git history), and their findings live in the docs below.

- [x] **S1 HID access:** hidapi shares the receiver with G HUB and NGENUITY running. The headset turned out to be a Cloud III S Wireless (DECISIONS #9). Facts: [protocols/logitech-hidpp.md](protocols/logitech-hidpp.md), [protocols/hyperx.md](protocols/hyperx.md).
- [x] **S2 GPUI + tray:** GPUI quits with its last window and holds ~58 MB idle, so the window runs in its own short-lived process (DECISIONS #8, ARCHITECTURE §4).
- [x] **S3 Onboard mode:** host mode is needed for DPI and rate writes, and switching back restores the stored values ([protocols/logitech-hidpp.md](protocols/logitech-hidpp.md#control-features-m5)).
- [x] **S4 Hotplug:** `RegisterDeviceNotification` fires once per HID collection, so the engine debounces (ARCHITECTURE §4). Replug confirmed in M3.
- [x] **S5 DPI button:** 0x8110 MouseButtonSpy plus its mapping, with no OS input hook ([protocols/logitech-hidpp.md](protocols/logitech-hidpp.md#0x8110-mousebuttonspy)).

## M1: Foundations

- [x] Cargo workspace with `om-core`, `om-hid`, `om-protocols`, `om-devices`, `om-engine`, `om-cli`, `om-app` (empty).
- [x] `om-core`: `DeviceKey`, `DeviceInfo`, `Reading`, `ChargeState`, the `Device` accessor trait, the capability traits (Battery, Dpi), `SettingDesc`/`SettingKind`/`Value`, `Error`.
- [x] `om-hid`: `Transport` trait (`write`, `read_timeout`, `info`), the hidapi implementation, enumeration that returns `HidInfo { vid, pid, usage_page, usage, in_len, out_len, path, serial }`, and `MockTransport` (a scripted request → reply list).
- [x] `om-cli`: `om probe` (table of every HID interface) and `om sniff <path>` (hex dump of input reports, Ctrl+C to stop).
- [x] Repo hygiene: `rustfmt.toml`, `clippy.toml`, `deny.toml` (cargo-deny for licenses), `.gitignore`, README. GPL-3.0-or-later `LICENSE` (DECISIONS #6, 2026-11-29).

**Done when:**
- `om probe` lists your receiver and the HyperX dongle with the right usage pages.
- `cargo clippy --all-targets -- -D warnings` is clean.

**Status (2026-11-28):** done. `om probe` shows the receiver `046D:C54D` with `FF00:0001` (7/7) and `FF00:0002` (20/20). The headset plugged in was a **Cloud III S Wireless `03F0:06BE`** (`FF13:0001`, 62/62), not the Cloud Alpha Wireless.

## M2: Monitoring for your two devices

- [x] `om-protocols::hidpp`:
  - frame encode/decode and error decode
  - IRoot getFeature, IFeatureSet, DeviceName
  - battery parsers for 0x1000, 0x1001 and 0x1004
- [x] `om-devices::logitech`:
  - receiver endpoint with a slot scan
  - a feature-index cache
  - a battery capability that tries 0x1004 → 0x1000 → 0x1001
  - asleep (error 0x09) mapped to a connection state, not an error
  - push events through `on_input`
- [x] `om-protocols::hyperx` + `om-devices::hyperx`: a `HyperxSpec` for the **Cloud III S Wireless** (`03F0:06BE`, control on `01C0:0001`) with battery, charging and link (DECISIONS #9). Confirmed on hardware.
- [x] `om read` prints every device with its battery, state and source.
- [x] Fixtures: real captured frames in `tests/fixtures/logitech/` and `tests/fixtures/hyperx/` (SUPERLIGHT 2 discovery + battery; Cloud III S descriptors + link/battery/charging read).

**Done when:**
- `om read` shows both devices with the right percentage (compare against G HUB / NGENUITY).
- Turning the mouse off shows "asleep", not an error.
- The parsers have 100% branch coverage on the fixtures.

**Status (2026-11-28):** done.
- `om read` shows both devices, each found in ~60–75 ms and each replayed from a captured fixture:
  - `PRO X 2 · mouse · connected · 49% · discharging · hidpp 0x1004`
  - `HyperX Cloud III S Wireless · headset · connected · 31% · discharging · 3765 mV`
- The HID++ endpoint also listens on the receiver's short collection (`FF00:0001`). On Windows, that's where the "device unreachable" errors and the `0x41` connection notices arrive.
- **Mouse off, checked on hardware:** the receiver answered "unreachable" on the short collection in 20 ms, and `om read` lists the mouse as asleep instead of failing.
- **The percentages match G HUB and NGENUITY**, as you confirmed.
- **Deferred:** branch coverage isn't measured. It moves to M10 (`cargo llvm-cov` in CI).

## M3: Engine

- [x] A worker thread with `select!` over: commands, hotplug, input reports, and the poll timer.
- [x] Per-device backoff when asleep (60 s → 2 m → 5 m, reset on any event).
- [x] State store + `Arc<Snapshot>` publication with a generation number.
- [x] `Command::{Refresh, Get, Set}` with replies, and read-back verification.
- [x] Config file (`config.toml`) with load/save and defaults. Device names are cached on disk (`cache.toml`), so a device that is asleep at startup still shows its real name. *(Caching feature indexes is deferred: discovery already takes only ~60–75 ms.)*
- [x] `om watch`: a CLI that subscribes to snapshots and prints changes. This is the engine's test harness.

**Done when:**
- Unplugging and replugging the receiver is picked up within 1 s with no polling.
- A battery change arrives through a push event.
- Idle CPU is 0.0% in Task Manager over 5 minutes.

**Status (2026-11-28):** done. Built and tested (10 engine tests with mock devices and a fake clock), and run on the hardware with `om watch`:
- **Push event: confirmed.** The headset pushed 31% → 30% without being polled.
- **Idle CPU:** 0.03 s in 85 s (~0.04%) quiet. With G HUB running, each mouse click arrives as a MouseButtonSpy (`0x8110`) report that G HUB turned on. That costs ~0.15 ms per report, ~0.1% while clicking.
- **RAM:** 8.9–9.7 MB working set (release build).
- **Replug: works for both, and devices reappear instantly** (confirmed by you).
  - **Receiver:** the mouse is removed on unplug, and on replug it is re-discovered and connected (47%).
  - **Headset dongle:** on replug it first shows *asleep*, because the dongle enumerates before the headset re-pairs. About 4 s later the dongle pushes "headset connected" (type 12), and the engine reads it at once instead of waiting out the backoff.
- **Still open:** the 5-minute Task Manager check (optional; measured at ~0.04%).

## M4: Tray app (v0.1, the first usable build)

- [x] `om-app` with no window: the tray icon is on the UI thread and the engine on its own. The icon is rendered with tiny-skia (battery outline and fill, the number from 24 px, a bolt while charging, dashed when unknown), follows the taskbar theme, and is cached.
- [x] Tooltip, right-click menu (Open is disabled until M7, Refresh, Start with Windows, Exit).
- [x] Native tray flyout (DECISIONS #8): a Win32 popup drawn with tiny-skia from the design tokens, showing batteries and connection state. Quick switches are added in M5/M8.
- [x] Low/critical notifications, once per discharge cycle (re-armed by charging or +5 points). They use shell balloon notifications, which Windows 10/11 shows as toasts, so no WinRT or Start-menu shortcut is needed.
- [x] Autostart through an `HKCU\…\Run` value.
- [x] A single-instance guard (named mutex). Starting a second copy brings the first one forward.
- [x] Crash safety: a panic hook writes a crash log, and the tray icon is removed on exit.
- [x] **Taskbar indicator** (DECISIONS #10): every connected wireless device shown on the taskbar, left of the tray, as a small device glyph and its battery percentage, like wireless-battery. It follows the taskbar theme and DPI, never takes focus, hides for full-screen apps and with an auto-hiding taskbar, opens the flyout on click, and can be turned off with "Show on taskbar" in the menu.

**Done when:**
- It runs for a full day with the right numbers.
- Idle RAM is under the target.
- No icon is left behind after it's killed.
- Every connected device's battery is readable on the taskbar at a glance, and nothing from OpenMode is drawn over a full-screen game.

**Status (2026-11-28):** built (101 tests; colours generated from `tokens.json` by `build.rs`), and run on this machine:
- **Memory:** 2.3 MB private working set (the "Memory" column in Task Manager), 18 MB total working set including shared system DLLs.
- A second launch exits in 27 ms and opens the first instance's flyout. A close message shuts the app down cleanly in 12 ms, removing the icon.
- `--crash-test` writes `%APPDATA%\OpenMode\crash.log`, removes the icon, and exits.
- The tray icon has a fixed GUID, so a new instance removes the dead icon a killed one left behind.
- The flyout and icons were checked as rendered images in both themes (`--features ui-snapshot`).
- **Taskbar indicator:** placed left of the tray (126×48 px for two devices), headset 30% in warn amber, mouse 47%, transparent over the taskbar (checked with a screen capture). An unreliable `ABN_FULLSCREENAPP` notice had it hidden; full-screen is now judged from `SHQueryUserNotificationState` and from whether the foreground window covers its monitor.
- **Confirmed by you (2026-11-30):** a full day of running, the low-battery notification, the kill test, no indicator over a full-screen game, and the light/dark switch.
## M5: Control for Logitech

- [x] `Dpi` capability over 0x2202 (SUPERLIGHT 2): the sensor's segmented ranges are read at runtime (`om_core::DpiRange`, 100–44 000 in 9 segments), plus the current DPI. Writes keep the LOD and are read back. 0x2202 holds only the current DPI; the stages live in the onboard profile (M9).
- [x] Generic settings: `report_rate` over 0x8061, with the choices taken from the device's supported-rate list (up to 8 kHz on newer firmware).
- [ ] Legacy 0x2201/0x8060 paths only once a second mouse needs them.
- [x] 0x8100 host/onboard mode switch, with a clear warning (`om set DEVICE host_mode on|off`).
- [x] `om get [device]` and `om set DEVICE SETTING VALUE` (`dpi`, `report_rate`, `host_mode`, or any listed id). Every write is read back. DPI and rate are refused in onboard mode, with an explanation.

**Done when:**
- Changing DPI from the CLI is confirmed by the mouse's behavior and by G HUB showing the same value.
- The value survives a reconnect, or we document that it doesn't, for host mode.

**Status (2026-11-28):** done.
- **DPI changed from the CLI and confirmed** by feel and by the mouse's read-back. Whether G HUB shows the same value was not checked (optional; G HUB runs its own host-mode values anyway).
- **Survives a reconnect? Documented: no.** Host mode and its values reset when the mouse is powered off. Re-applying on connect is M8.
- The legacy 0x2201/0x8060 paths stay unbuilt until a second mouse needs them.
- **Writes confirmed on the mouse** (S3, and `om set`): DPI 1600 → 800 and polling rate 1000 → 500 Hz, both read back, then restored. The rate write is also confirmed by the mouse's own rate-change event.
- **0x8061 reads take the link** (1 = Lightspeed, 0 = cable), a fact from OpenMouse. Without it the cable rate reads back.
- **With G HUB running, G HUB keeps the mouse in host mode** and may re-apply its own values. Close G HUB when changing settings here.
- Receiver replug and G HUB display (optional): both passed, confirmed by you on 2026-11-30.
- **Checked with you (G HUB closed):**
  - The onboard-mode refusal works: `om set dpi 800` was refused and nothing changed.
  - `host_mode on` then `dpi 800` works (1600 → 800, read back).
  - **Host mode does not survive a power-off.** Off and on again, the mouse is back on its stored profile: 1600 DPI, 1000 Hz, which you had saved to onboard memory with G HUB.
  - So host-mode settings must be re-applied every time the mouse connects. That is M8 (profiles applied on connect); the engine already reports connections.
- Codecs for 0x2202, 0x8061 and 0x8100, tested on the S3 bytes.
- The driver exposes `Dpi` plus the `report_rate` and `host_mode` settings.
- `om get` on the mouse: 1600 DPI, range 100–44 000, 1000 Hz of 125 Hz–8 kHz, host mode on.
- The fixture was re-recorded with the full discovery.

## M6: Control for HyperX

- [x] The bytes come from HyperHeadset (MIT) instead of an NGENUITY capture: sidetone, mic mute, voice prompts and auto power-off (GET and SET). They are in `docs/protocols/hyperx.md`. Sidetone level and mic monitoring are not in the Cloud III S command set.
- [x] Added as `HyperxSetting` entries (get + set + encoding). All four can be read back, so none is write-only.

**Done when:** each setting changes the headset's behavior and is confirmed by ear or by NGENUITY.

**Status (2026-11-28):** built. Reading all four is confirmed on the headset (sidetone off, mic not muted, voice prompts on, auto-off 20 min). **Writes confirmed on hardware (2026-11-30):** sidetone, mic mute, voice prompts and auto power-off all passed.
- **Headset EQ (added 2026-11-30, PR #9):** ten write-only bands with an Equalizer page, confirmed on the Cloud III S. At your request (2026-11-28) the SUPERLIGHT 2 (receiver C54D) and the Cloud III S are marked `Verified` anyway, so the app no longer labels them untested or asks before the first write.

## M7: GPUI control window (v0.2, separate process)

- [x] Named-pipe server in the main process carrying `Command`/`Event` as serde JSON. There are two pipes per client: `\\.\pipe\OpenMode-<user>-events` and `…-commands`, because synchronous I/O on one pipe handle is serialised. `OpenMode.exe --window` connects as a client (DECISIONS #8). One window at a time: a second Open focuses it. The test client is `om ipc`.
- [x] Theme: `build.rs` generates it from `tokens.json` (done in M4). Fonts: Space Grotesk, IBM Plex Sans and IBM Plex Mono (SIL OFL 1.1) are embedded and registered by the window process only; Segoe UI Variable and Cascadia Mono are the fallback. Sources and licences: `crates/om-app/assets/fonts/README.md`. Window 960 × 640 by default, sidebar 264 px, as in the design.
- [x] Components: BatteryGauge, StatusPill, Banner, Button, Switch, SegmentedControl, Slider, SettingRow and DeviceListItem. The Slider sends one write on release (or on arrow-key release), and DPI uses a log scale that snaps to the sensor's real steps, next to presets and ± buttons. **DpiStages moves to M8:** the SUPERLIGHT 2 has no stage feature (0x2201), and stages kept in onboard memory are off limits, so stages become host-side profile data that follows the DPI button.
- [x] Screens: the Sidebar, the device page (mouse: battery, DPI, polling rate, host mode with an onboard-mode banner; headset: battery, Audio, Power), the Empty and "app not running" states, and Settings (theme, battery alert thresholds, taskbar indicator, start with Windows, about). Settings saves config.toml and tells the tray app to reload it (`WM_APP_CONFIG`). (The tray flyout is native, see M4.)
- [x] Theme: follows Windows live (the window and its title bar), or a fixed Light/Dark from Settings, which the tray flyout also uses.
- [x] Keyboard: Tab and Shift+Tab move through buttons, switches, segments, sliders and the sidebar; Enter or Space activates; arrows move a focused slider; Esc closes a confirmation or cancels a drag. The focus ring (2px `accent`, 2px gap) shows only after keyboard use.

**Done when:**
- The screens match the canvas in both themes.
- The window opens in under 1 s (S2 measured ~0.6 s for process + GPUI start).
- Closing it ends the window process; the main process stays under the idle target.

**Status (2026-11-28):** done.
- Opened from the tray menu, a double-click on the tray icon, or the flyout's button.
- It appears in **0.66 s** (debug build) and uses **77 MB** while open. **Closing it ends the process.**
- Every change goes through the engine, is read back, and updates the page.
- **Untested devices ask once per session** before the first write. Switching to host mode explains itself first.
- Checked on this machine with screen captures of the mouse, headset and Settings pages in both themes, at 960 × 640 and 1300 × 760 (two columns), plus the keyboard focus ring. Compared with the canvas markup and `bundle.css` (the `.dc.html` files need the design tool's runtime, which isn't in the repo).
- Known differences from the canvas, left for later: no device glyph icons (sidebar and header); the native title bar instead of the drawn one; no "Read 1 min ago" caption in panel heads; no per-setting descriptions (`SettingDesc` has none yet); Settings has no "Tray icon shows", "Notify me", "Check every", debug log or device report yet; choices with more than 6 options (polling rate) wrap instead of using a dropdown, which the design still has to draw.

## M8: Profiles and app rules (v0.3)

- [x] Profile files (`profiles/*.toml`, one per profile: DPI and `id = value` settings per device key): create from the current settings, rename, save current settings, duplicate, delete, import/export (Profiles page).
- [x] Apply: only values that differ are written, host mode first, DPI last; re-applied when a device connects or wakes (a mouse loses host mode when switched off). Quick switch in the tray menu (Profile ▸). The flyout quick switch is still open.
- [x] DPI stages (moved from M7): kept in the profile (`dpi_stages`, `dpi_button`), never in onboard memory. The SUPERLIGHT 2 has no DPI button, so a side button (back or forward) steps through them: 0x8110 MouseButtonSpy reports it and its own click is off while the profile is in use (S5). The button is given back when stages stop, on exit, and repaired on connect after a crash. Stage tiles on the mouse page; an editor per mouse in Profiles.
- [x] App rules with `SetWinEventHook(EVENT_SYSTEM_FOREGROUND)`: switch on focus, and switch back when the app closes (a thread-pool wait on the process). Leaving the app keeps its profile. Added from the Profiles page by picking an open app; stored in config.toml.

**Done when:** alt-tabbing into a game switches DPI within 100 ms, and back on exit.

**Status (2026-11-29):** built, unit-tested, and checked on the SUPERLIGHT 2 (every profile, app-rule and DPI-stage check passed). Still open: the flyout quick switch.

## M9: Advanced control

Protocol facts: [protocols/logitech-hidpp.md](protocols/logitech-hidpp.md). Design: ARCHITECTURE §4, "Buttons and DPI stages".

- [x] Button remapping (remap, divert, reset), with the remap editor UI. 0x1B04 ReprogControlsV4 where the mouse has it; otherwise the 0x8110 mapping (the PRO X SUPERLIGHT 2 has no 0x1B04).
  - **Set on the mouse page** (PRO X 2 → Edit buttons; designed first on the canvas, "Mouse: buttons"). Each button can be:
    - another mouse button, or off (done by the mouse itself)
    - a key or shortcut (recorded, or common picks)
    - a media key
    - DPI stages, up, down, or shift (a lower DPI while held)
  - Keys, media and DPI actions divert the button to OpenMode, which sends them with `SendInput` while it runs. Keys are held as long as the button is.
  - The setup (bindings and DPI stages) is kept per mouse in `cache.toml`, applied on connect in host mode, given back on exit, and repaired after a crash. Only buttons OpenMode changed are touched.
  - **Profiles save it** (Save current settings) and restore it (Use this profile). They no longer have editors; round-1 files (`buttons = { "4" = 5 }`, `dpi_button`) are still read.
  - `om-core::Buttons`, `om-engine::bindings`, and `om buttons` in the CLI. A set that leaves no left click is refused.
- [x] Lighting over 0x8070/0x8071 for devices that have it.
  - Codec and driver (`om-core::Lighting`: zones, off / static / breathe / cycle), plus `om lighting`.
  - Tested on documented frames only, since neither test device has lighting. Untested on hardware.
  - No window panel or profile data yet, until there's a device to check them on.
- [ ] Onboard profile read/edit/write over 0x8100, using read → CRC → write → verify, and only for devices with a verified capture.
  - **Read: built.** `om onboard` reads the description, the directory and each profile (DPI stages, report rate, buttons, name), with a CRC check. `--save` records the raw sectors.
  - **Edit/write: not built, on purpose.** No verified capture of this mouse's memory is committed yet; [protocols/logitech-hidpp.md](protocols/logitech-hidpp.md#0x8100-onboard-memory-read-only-m9) says how to make one.

**Status (2026-11-30):**
- Built and unit-tested on documented frames: buttons, lighting, and the onboard read.
- On your SUPERLIGHT 2, confirmed by you on 2026-11-30: every button check (mouse buttons, keys, media, DPI shift and stages, off, reset, kept after restart, profiles, crash repair, a game, and `om buttons`), plus the onboard read compared with G HUB.
- Still open:
  - committing the onboard capture file, then onboard writes
  - lighting and 0x1B04 (wait for a device that has them)

## M10: Packaging, CI and releases (starts with M4)

- [x] GitHub Actions: fmt, clippy, test, cargo-deny, and a release build on tags. `ci.yml` runs on every pull request and push to `main` (required to merge); `release.yml` runs on a `v*` tag. See [RELEASING.md](RELEASING.md).
- [ ] Coverage report (`cargo llvm-cov`), with branch coverage for the `om-protocols` parsers (deferred from M2).
- [x] Artifacts: a portable zip (`OpenMode-vX.Y.Z-windows-x64.zip`) and a per-user Inno Setup installer (`OpenMode-vX.Y.Z-setup.exe`) on each release, with `SHA256SUMS.txt`. MSIX waits for code signing.
- [ ] Code signing once there's a certificate (for example SignPath Foundation, free for open source), so SmartScreen stops warning.
- [ ] An update check against GitHub Releases, which can be turned off.
- [x] A size budget enforced in CI: the release exe should be under 15 MB (`OpenMode.exe` is 7.9 MB on 2026-11-29).

## M11: Monitors in profiles (on hold)

Resolution, refresh rate and colour enhancement (brightness, contrast, gamma, digital vibrance, hue) per monitor, switched by profiles. **Put on hold on 2026-12-01.** Everything built so far is on the `m11-monitors` branch, not on `main`: the plan (`docs/MONITORS-PLAN.md`), phase A (read-only monitors in the engine and `om displays`) and spike S6 (NVIDIA vibrance and hue through NVAPI: reads work; writes were accepted but showed no visible change, which is unresolved).

## M12: Razer keyboard (v0.5)

Protocol facts: [protocols/razer.md](protocols/razer.md).

- [x] Read-only spike on the Razer Ornata V3 Tenkeyless (`1532:02A3`, wired). The 90-byte control report is the feature report of interface 2's "mouse" collection; hidapi reaches it with a zero-access open. There's no Razer filter driver, and Synapse doesn't need to run.
- [x] New vendor protocol: `om-protocols::razer` (codec, tests on captured frames), `om-devices::razer` (driver), one line in `DRIVERS`. `om-hid` gained feature reports.
- [x] Settings, so profiles switch them and the engine applies them again when the keyboard connects:
  - lighting effect: off, static, breathing, spectrum
  - colour: any colour (`SettingKind::Color`, a colour picker in the window, `#RRGGBB` or a name in `om set`)
  - brightness
  - game mode (Windows key off)
- [x] Keyboard page in the window. Colour is greyed out under effects that don't use it (`SettingDesc::depends_on`).
- [x] The tray, flyout and taskbar indicator only show devices with a battery; the keyboard has its window page.
- The keyboard has no polling-rate command.

**Status (2026-12-01):**
- Every setting was written on your keyboard with your OK, read back and restored.
- You confirmed the Windows key stops opening Start in game mode, and you checked the keyboard page and the colour picker in the running app.
- Not checked: whether the keyboard keeps its lighting across a replug. The engine re-applies the profile on connect either way.

---

## Later
- Bluetooth/WinRT battery for any BLE device, and XInput controllers.
- More vendors: SteelSeries, more Razer keyboards (one `KeyboardSpec` each once their PID, control collection and transaction id are confirmed), and the other HyperX models (one spec each).
- A typed `#RRGGBB` field in the colour picker.
- A background service + named-pipe IPC so other tools can share devices.
- Linux support (hidapi + hidraw, a tray via StatusNotifierItem).
- Lighting (0x8070/0x8071) and 0x1B04 ReprogControlsV4 on real hardware: both are built and tested on documented frames only, and wait for someone with a device that has them (`OP_TRACE=1 om lighting`, compared with the vendor app and saved as a fixture).
- (The taskbar-embedded indicator moved into M4, DECISIONS #10.)

## Test hardware matrix

| Device | Transport | Owner | Verified features |
|---|---|---|---|
| Logitech PRO X SUPERLIGHT 2 | Lightspeed receiver `C54D` (confirmed), USB-C wired (`C09B` expected) | you | battery (0x1004) matches G HUB; asleep detected; DPI (0x2202) and polling rate (0x8061) read and written in host mode; host/onboard switch (0x8100); profiles and DPI stages (M8); buttons, keys, media and DPI actions (0x8110, M9); onboard read (0x8100) |
| HyperX Cloud Alpha Wireless | USB dongle 03F0:098D | later sibling (DECISIONS #9) | none yet |
| HyperX Cloud III S Wireless | USB dongle 03F0:06BE, control on `01C0:0001` (64 bytes) | you (first headset target) | battery, voltage, charging, link; battery matches NGENUITY; sidetone, mic mute, voice prompts and auto-off written (M6); EQ |
| Razer Ornata V3 Tenkeyless | USB wired 1532:02A3, control on the MI_02 `0001:0002` collection (90-byte feature report) | you | serial, firmware; lighting effect (off, static, breathing, spectrum), any colour and brightness; game mode (Windows key off), read and written (M12); keyboard page and colour picker checked in the app |
