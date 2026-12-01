# Decision log

These are short architecture decision records. Add a new entry instead of editing an old one. Mark a replaced entry as **Superseded by #N**.

---

### #1 Rust + GPUI, Windows first — *accepted, 2026-11-28*
- **Context:** We need a native, fast app with low memory use and a modern UI.
- **Decision:** Rust for everything. GPUI for the window. A plain Win32 tray on its own thread.
- **Consequences:** GPUI on Windows is still young, so the S2 spike has to confirm idle RAM and tray coexistence. If it fails, the fallback is to keep the engine and tray and swap the window toolkit (Slint or egui). The engine doesn't depend on the UI, so nothing else changes.

### #2 One engine worker thread, no async runtime — *accepted*
- **Context:** HID devices need serialized request/reply traffic. Polling and control must never interleave.
- **Decision:** A single thread owns all endpoints. `crossbeam-channel` carries commands, events and input reports.
- **Consequences:** No locks, and a small binary. A slow device can't block another device for long, because each read has a 250 ms timeout. If that ever becomes a problem, we move to one thread per endpoint with the same API.

### #3 Capability model with generic settings — *accepted*
- **Decision:** Devices expose typed capabilities through accessors that default to `None`, plus a `SettingDesc` list for scalar knobs.
- **Consequences:** New devices and settings need no UI code. Complex controls (DPI, buttons, lighting) still get hand-made panels.

### #4 Pure codec crate — *accepted*
- **Decision:** `om-protocols` does no I/O and has no OS dependencies.
- **Consequences:** Codecs are tested on captured bytes and can be fuzzed, and they could be reused (WASM, Linux) later.

### #5 Re-implement protocol facts, copy no code — *accepted*
- **Context:** The reference projects are GPL-3.0 (wireless-battery, HeadsetControl), GPL-2.0 (Solaar) and AGPL-3.0 (OpenMouse).
- **Decision:** We read them for byte layouts and IDs only, write our own code, and credit them in `docs/ARCHITECTURE.md` §9.

### #6 License — *accepted, 2026-11-29: GPL-3.0-or-later*
- **Context:** OpenMode is open source, and most of its value will be device support that contributors add. The options were MIT OR Apache-2.0 (the most permissive, and the Rust convention) or GPL-3.0 (keeps forks open, and matches Solaar, OpenRGB and HeadsetControl).
- **Decision:** GPL-3.0-or-later for the whole workspace (`LICENSE`, and `license` in `Cargo.toml`). Contributions are accepted under the same license, with a DCO sign-off (`git commit -s`) and no CLA; see `CONTRIBUTING.md`.
- **Consequences:**
  - Anyone can fork and send pull requests. Anyone who ships a modified OpenMode must publish their source under GPL-3.0, so device support stays open.
  - Dependencies must be GPL-3.0 compatible. The permissive set in `deny.toml` (MIT, Apache-2.0, BSD, ISC, Zlib, Unicode) is. GPL-2.0-only code can't be added.
  - The embedded fonts stay under the SIL OFL 1.1, which allows bundling them in a GPL program.
  - DECISIONS #5 still holds: we write our own code from protocol facts, so the licenses of the reference projects don't carry over.

### #7 Design tokens are the theme source — *accepted*
- **Decision:** `docs/design/system/tokens.json` (mirrored from the design-system artifact) generates the Rust `Theme` at build time.
- **Consequences:** Design changes flow into the app by updating one file.

### #8 Native tray flyout, GPUI window in a short-lived child process — *accepted, 2026-11-28*
- **Context:** Spike S2 (removed 2026-11-30; findings in ARCHITECTURE §4, "Process model") found three things about gpui 0.2.2 on Windows:
  - It quits when its last window closes.
  - With no window open it already holds ~58 MB working set.
  - It neither frees that memory nor starts cleanly a second time in the same process.

  The tray alone is ~10–12 MB. The app should never get in the way of gaming or daily use. Settings are changed only now and then.
- **Decision:**
  - **Main process (always running):** the engine, the tray icon, and the **tray flyout**, which shows battery and quick switches. The flyout is drawn natively (a Win32 popup rendered with `tiny-skia`, using the same tokens as the design system), so it opens instantly and costs almost nothing.
  - **Control window (only while open):** "Open OpenMode" starts `OpenMode.exe --window`, a child process running GPUI. It talks to the engine over the `Command`/`Event` API through a named pipe (`\\.\pipe\OpenMode`). Closing the window ends the child, and all its memory and its GPU surface go with it.
- **Consequences:**
  - While you play or work, OpenMode is one small process with no GPU surface, no window and ~0% CPU.
  - The full window takes ~0.5–0.7 s to appear, measured in S2. That's acceptable for an occasional settings window.
  - The named-pipe IPC has to exist by M7. Only one window child runs at a time; a second "Open" focuses it.
  - The < 15 MB idle target holds for the main process. The window has its own budget while it's open (~60–75 MB).
  - Amends #1: GPUI is used only for the control window.

### #9 First headset: HyperX Cloud III S Wireless — *accepted, 2026-11-28*
- **Context:** the headset on the dev machine is a Cloud III S Wireless (`03F0:06BE`), not the Cloud Alpha Wireless the plan started with.
- **Decision:** the Cloud III S Wireless is the first HyperX target (M2, M6). The Cloud Alpha Wireless becomes a later sibling spec.
- **Consequences:**
  - The Cloud III S uses vendor page `FF13:0001` with 62-byte reports.
  - The Cloud III-family bytes (`66 89` battery, `66 8A` charging) come from the Cloud III Wireless (`05B7`/`06B7`) and still have to be confirmed on `06BE` (S1 `--cloud3`).
- **Update (2026-11-28):** both points above turned out wrong. The Cloud III S is controlled on `01C0:0001` with 64-byte reports (`0C 02 03 01 00 <cmd>`), not with the Cloud III bytes. Battery, charging and link are now confirmed on the hardware; see protocols/hyperx.md.

### #10 Taskbar indicator in M4 — *accepted, 2026-11-28*
- **Context:** you want every connected wireless device's battery visible on the taskbar at all times, like cngksy/wireless-battery, not only the lowest one in the tray icon. The roadmap had this under "Later".
- **Decision:** build it in M4. The indicator is a small top-most window placed over the taskbar, just left of the system tray (`Shell_TrayWnd` → `TrayNotifyWnd`). It holds one device glyph and one percentage per device.
  - It uses a layered window with per-pixel alpha, so the taskbar's own material shows through. The text is antialiased GDI text, turned into an alpha mask.
  - It is `WS_EX_NOACTIVATE` and never takes focus. Clicking it opens the flyout, and right-clicking opens the tray menu.
  - It stays above the taskbar by re-asserting its z-order on foreground changes (`SetWinEventHook`, event-driven, with no timer).
  - It hides for full-screen apps, using an app-bar registration and `ABN_FULLSCREENAPP`, so it is never drawn over a game.
  - It hides with an auto-hiding taskbar, and on left or right taskbars (v1).
  - It re-places itself when the tray area moves or resizes (a location-change hook on `TrayNotifyWnd`), on display, DPI or theme changes, and when Explorer restarts.
  - "Show on taskbar" in the tray menu turns it off. The setting is saved in `config.toml`.
- **Consequences:** this depends on Explorer's window classes, so a future Windows update could move them. If `TrayNotifyWnd` is not found, the indicator hides itself and the tray icon still works. Embedding the window inside the taskbar process (`SetParent`) was rejected: it is fragile on Windows 11 and couples us to Explorer's lifetime.

### #11 Rename to OpenMode — *accepted, 2026-11-29*
- **Context:** you chose a product name. The working name was open-peripherals.
- **Decision:** the app is **OpenMode** everywhere people see it: the exe (`OpenMode.exe`), window and tray titles, menus, docs and the design canvas. The crates are `om-*` (`om-core`, `om-hid`, `om-protocols`, `om-devices`, `om-engine`, `om-app`, `om-cli`), the developer CLI is `om`, and the design system's CSS prefix is `om-`. The project folder moves to `E:\GitHub\OpenMode`. App icon: [docs/design/brand](design/brand/README.md).
- **Consequences:**
  - Windows names change: mutexes `Local\OpenMode.*`, pipes `\.\pipe\OpenMode-<user>-*`, window classes `openmode_*`. A running open-peripherals.exe and OpenMode.exe don't see each other, so close the old one first.
  - On first start, OpenMode moves `%APPDATA%\open-peripherals` (config, profiles, cache) to `%APPDATA%\OpenMode` if the new folder doesn't exist yet, and swaps the old "Start with Windows" entry for the new exe.
  - The spikes kept their historical notes; their text was updated where it named the app. (They were removed on 2026-11-30, and their findings moved into the protocol docs and ARCHITECTURE.)

### #12 The tray side is for batteries; keyboard lighting is settings — *accepted, 2026-12-01*
- **Context:** the Razer Ornata V3 Tenkeyless is the first device without a battery. In the tray tooltip, flyout and taskbar indicator it showed as a row with "--", which says nothing: those surfaces exist to watch batteries. Its lighting also had to be part of profiles.
- **Decision:**
  - The tray icon, tooltip, flyout and taskbar indicator show only devices with a battery (`has_battery`, or a reading). Devices without one keep their page in the control window, where the sidebar shows just their vendor.
  - Keyboard lighting (effect, colour, brightness) and game mode are generic settings, not a new UI panel: profiles store and re-apply them with no lighting-specific code. Colour is a new setting kind, `SettingKind::Color` (any `0xRRGGBB`, with preset swatches), drawn as a colour picker. A setting can say it only matters for some values of another (`SettingDesc::depends_on`); the window greys it out otherwise.
- **Consequences:** a wired device never appears in the tray, even when it's the only device connected. The tray icon then shows "no reading", and the control window is where to look. The `Lighting` capability stays for `om lighting` and for Logitech mice, which have no window panel yet.
