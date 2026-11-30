# M9 plan: buttons, lighting, onboard profiles

Status: plan, 2026-11-29. Protocol facts come from Solaar (GPL-2.0) and libratbag (MIT): facts only, no code (DECISIONS #5).

## What the test hardware allows
| Feature | PRO X SUPERLIGHT 2 | Consequence |
|---|---|---|
| 0x1B04 ReprogControlsV4 | **absent** (feature table, M5) | codec and driver tested on documented frames only; any mouse that has it shows as `Untested` |
| 0x8110 MouseButtonSpy | present (index `0x0E`), mapping confirmed in S5 | **remapping on this mouse goes through 0x8110**: each physical button sends HID button 1–16, or 0 (off) |
| 0x8070 / 0x8071 lighting | absent | codec and driver only, tested on documented frames, `Untested` |
| 0x8100 OnboardProfiles | present; only the mode switch has been used | memory **read-only**: no sector was ever captured, so there is no verified capture to allow writes |

## 1. Buttons (one capability, two features)
- **`om-core::Buttons`**: `controls()` lists each button with its id, name, and what it may do (remap targets, can be turned off, can be diverted). `get(id)` / `set(id, action)` write one control and read it back. `reset()` puts every control back to default. `ButtonAction` = `Default | Remap(target) | Off | Divert`.
- **0x1B04** (codec `om-protocols/src/hidpp/reprog.rs`):
  - fn 0 count, fn 1 `getCidInfo(index)`, fn 2 `getCidReporting(cid)`, fn 3 `setCidReporting(cid, flags, remap)`.
  - Each flag has a "valid" bit one above it (divert 0x01/0x02, persist 0x04/0x08, raw XY 0x10/0x20).
  - remap 0 = keep, remap = own CID = default.
  - Targets: CIDs whose `group` is in this control's `gmask`.
  - Divert = temporary only (never the persistent flag). Diverted presses arrive as event 0: up to four held CIDs, big-endian u16.
- **0x8110**: id = physical button 1..n, target = HID button 1–16, `Off` = 0, `Divert` = 0 with the spy on (what DPI stages already do).
- **The DPI-stage button.** On a 0x8110 mouse, remaps and the DPI button share one mapping, so the engine composes them: the profile's remaps first, then the DPI button set to 0 (it wins). On a 0x1B04 mouse the DPI button is a diverted control. Either way, button events reach the stage logic as "held ids".
- **Profile data** (host-side, like `dpi_stages`), in `profiles/*.toml`:
  ```toml
  [devices."046d:c54d/…"]
  buttons = { "4" = 5, "5" = 4 }   # id = target; 0 = off. Swap back and forward.
  ```
  - Applied on connect and in host mode only: 0x8110 ignores the mapping in onboard mode.
  - Given back when the profile stops, on exit, and repaired on connect after a crash.
  - Repair: with no profile buttons, a 0x8110 mapping that isn't `1 2 3 …` is written back to normal (S5 only repaired 0s). On 0x1B04, temporary diverts and remaps are reset.
- **CLI:** `om buttons [DEVICE]` (read-only list), `om buttons DEVICE set ID TARGET|off|default`, and `om buttons DEVICE reset`. Each write prints old → new, read back.
- **Window:**
  - A read-only Buttons panel on the mouse page.
  - A remap editor per mouse in the Profiles page: one row per control with a choice of what it sends, next to the DPI stages editor.
  - The DPI-stage button shows there as "DPI stages".

## 2. Lighting (0x8070 / 0x8071)
- `om-core::Lighting`: zones (location, effects offered), `get(zone)`, `set(zone, effect)`. An `Effect` is Off | Static(rgb) | Breathe(rgb, period ms, intensity) | Cycle(period, intensity) | Other(raw).
- 0x8070 codec:
  - fn 0 info (zone count)
  - fn 1 `zoneInfo(zone)` → location and effect count
  - fn 2 `effectInfo(zone, i)` → effect id, caps, period
  - fn 3 `setZoneEffect(zone, effect index, 10 param bytes)`
  - fn 14 `getZoneEffect(zone)`
- Parameter offsets within the 10 bytes: Static color@0; Breathe color@0, period@3 (BE u16), form@5, intensity@6; Cycle period@5, intensity@7.
- 0x8071: the same zone/effect records; info, zone info and effect info all on fn 0 with `0xFF` arguments, and set on fn 1. No reads of the current effect.
- Driver + `om lighting` CLI. Exposed only when the device reports the feature. No window panel yet (no device to check it on).

## 3. Onboard profiles (0x8100), read-only
- Codec `om-protocols/src/hidpp/onboard.rs`:
  - `getDescription` (fn 0): memory model, profile format, count, button count, sector count, sector size.
  - Sector read: fn 5 `(sector, offset)`, 16 bytes at a time; the last chunk is read at `size-16`.
  - Directory in sector 0: 4-byte entries `[sector BE, enabled, 0]`, ending with `FF FF`.
- Profile decode:
  - report rate, default and shift DPI index, five DPI values (LE u16)
  - DPI LED colour, power mode, angle snap
  - 16 buttons × 4 bytes (HID button / key / consumer / function / macro)
  - name (UTF-16LE, 24 chars), lighting records
- CRC-16/CCITT (poly 0x1021, init 0xFFFF) over all but the last 2 bytes, stored big-endian. A sector whose CRC doesn't match is shown as such and never used.
- `encode` and CRC are built for round-trip tests, but **no write function is wired to a device**. Writes need a capture from your mouse first. `om onboard --save FILE` records one into `tests/fixtures/logitech/`; once it has been checked, a later change can enable read → modify → CRC → write → verify.
- CLI `om onboard` (read-only). No window panel in this milestone.

## Pull requests
1. Buttons (core trait, 0x1B04 + 0x8110, engine, profiles, CLI, window).
2. Lighting (codec, driver, CLI).
3. Onboard profiles read-only (codec, driver, CLI).

Each one runs fmt, clippy and tests, and updates ROADMAP M9 and HARDWARE-CHECKS with the hands-on steps for you.

## Buttons, round 2 (2026-11-30, after your review)
- **The device page is where buttons are set; profiles only save them.** Each mouse's setup (button bindings and DPI stages) lives in the engine, is kept in `cache.toml` and comes back on every connect. Save current settings copies it into a profile, and Use this profile restores it. The profile page lists it read-only.
- **More actions.** One `Binding` per button (`om-engine::bindings`):
  - Default, another mouse button, or off: done by the mouse (0x8110 / 0x1B04).
  - A key or shortcut (`Ctrl+C`, `F13`, …), a media key, or a DPI action (stages, up, down, shift). The button is diverted, and OpenMode sends the action:
    - keys with `SendInput` (virtual key + scan code), pressed while the button is held
    - DPI through 0x2202
- **Gaming:** nothing hooks input. Only a diverted button's own HID++ report reaches OpenMode, about 1–5 ms after the press. A few anti-cheats ignore injected keys; the page says so.
- **Files:** `buttons = { "4" = { keys = "Ctrl+C" }, "5" = { dpi = "stages" }, "3" = "off" }`. A bare number (round 1) still means "acts as button N", and `dpi_button` becomes `{ dpi = "stages" }`.
- Design: canvas boards "Mouse: buttons" (+ dark), and the updated mouse page and Profiles boards.
