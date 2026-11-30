# Logitech HID++ 2.0

Status: everything marked "confirmed" or "captured" was seen on the PRO X SUPERLIGHT 2. Items marked "not seen on our own hardware" come from public sources only.

## Transport
- VID `0x046D`.
- USB receiver or wired: usage page `0xFF00`. Usage `1` = short reports (`0x10`, 7 bytes), usage `2` = long reports (`0x11`, 20 bytes).
- Bluetooth and some headsets: usage page `0xFF43`, usage `0x0202`, long reports only.
- Frame: `[report_id, device_index, feature_index, (function << 4) | sw_id, args…]`
- `sw_id`: we use `0x0A`. `0x00` is reserved for notifications the device sends on its own. G HUB, OpenMouse and the other tools each use their own id, which is how we tell our replies apart.
- Device index: `0x01..=0x06` = receiver slots, `0xFF` = direct connection.
  - Probe order on a receiver: 1, 2–6, 0xFF.
  - Probe order on a direct device: 0xFF, 1.
- Errors:
  - HID++ 2.0: feature index `0xFF`, then `[feat_idx, fn|sw, code]`.
  - HID++ 1.0: sub-id `0x8F`.
  - Error code `0x09` / "unreachable" = the device is asleep or off. That is a connection state, not a failure.
- **Shared access (confirmed):** hidapi opens the receiver's `FF00:0002` collection while G HUB holds it, and our replies come back on our own `sw_id`. Round trip over Lightspeed: ~3 ms for a ping, ~8 ms for getFeature.

## Receivers seen so far
| PID | Kind | Slots |
|---|---|---|
| C52B | Unifying | 6 |
| C532 | Unifying | 6 |
| C548 | Bolt | 6 |
| C52E C52F C531 C537 C539 C53A C53D C53F C541 C545 C547 C54D | Lightspeed / Nano | 1 |

## Features we use
| ID | Name | Use | Capability |
|---|---|---|---|
| 0x0000 | IRoot | `getFeature(id)` → index (fn 0) | discovery |
| 0x0001 | IFeatureSet | enumerate all features | discovery, `om probe` |
| 0x0003 | DeviceInfo | firmware, serial (cache key) | info |
| 0x0005 | DeviceNameType | name (fn0 len, fn1 chunk), type (fn2) | info |
| 0x1000 | BatteryStatus | fn0 → `[level, next, status]` | Battery |
| 0x1001 | BatteryVoltage | fn0 → `[mv_hi, mv_lo, flags]` | Battery (approx.) |
| 0x1004 | UnifiedBattery | fn1 → `[percent, level_flags, charging, ext_power]` | Battery |
| 0x1B04 | ReprogControlsV4 | fn0 count, fn1 info, fn2 get, fn3 set | Buttons |
| 0x2201 | AdjustableDpi (legacy) | older DPI interface | Dpi |
| 0x2202 | ExtendedAdjustableDpi | newer DPI interface | Dpi |
| 0x2110 | SmartShift | ratchet/free-spin threshold | Settings |
| 0x2121 | HiResWheel | hi-res/invert | Settings |
| 0x8060 | ReportRate | bitmap: bit i = (i+1) ms | Settings `report_rate` |
| 0x8061 | ExtendedReportRate | higher rates (up to 8 kHz) | Settings `report_rate` |
| 0x8070 / 0x8071 | ColorLedEffects / RgbEffects | lighting zones and effects | Lighting |
| 0x8100 | OnboardProfiles | host/onboard mode, profile sectors | OnboardProfiles |

**Important:** many G-series mice ignore host-side DPI and report-rate writes while they're in **onboard mode** (0x8100). To apply host settings, the driver must switch the device to host mode first, and tell the user what that means.

## First target: PRO X SUPERLIGHT 2

**Status:** confirmed on the user's mouse (2026-11-28 to 2026-11-30).

| Item | Value |
|---|---|
| Receiver | Lightspeed, single slot, PID `C54D` |
| Wired (USB-C) | direct, device index `0xFF`, PID `C09B` (a different device key; profiles match it by name) |
| Device index on receiver | `0x01`, HID++ 4.2 |
| Battery | 0x1004 UnifiedBattery |
| DPI | 0x2202 ExtendedAdjustableDpi, 100–44 000 in 9 segments, separate X/Y and LOD |
| Report rate | 0x8061 ExtendedReportRate, bitmap `0x007F`: 125 Hz–8 kHz |
| Onboard profiles | 0x8100; **onboard mode at power-on** (G HUB switches it to host mode while it runs) |
| Buttons | 5 (1 left, 2 right, 3 wheel, 4 back, 5 forward); **no 0x1B04**, so remapping uses 0x8110 |
| Lighting | none (no 0x8070/0x8071) |
| Wheel | no SmartShift or hi-res wheel |

- **DPI and report rate go through 0x2202 and 0x8061**, not the legacy 0x2201 and 0x8060 (absent).
- **The mouse page drops the Lighting panel** because the capability is `None`.
- **Version-dependent values** (max DPI, 8 kHz) come from the device's own range queries at runtime. Nothing is hard-coded.

## Windows: two collections per receiver
- On Windows a receiver's short (`0x10`) and long (`0x11`) reports are **separate HID collections**: `FF00:0001` (7 bytes) and `FF00:0002` (20 bytes). A report only arrives on the collection that declares its id.
- We send every request as a long report on `FF00:0002`. HID++ 2.0 replies and errors (`0xFF`) come back there too.
- The receiver's own HID++ 1.0 traffic is short, so it arrives only on `FF00:0001`:
  - the "device unreachable" error for a sleeping mouse (`10 01 8F …`),
  - the `0x41` connection notices.
- So the driver opens **both** collections (`Driver::open` gets a sibling opener) and listens on both while it waits for a reply.

## Captured on the SUPERLIGHT 2 (2026-11-28)
Fixture: `tests/fixtures/logitech/superlight2-c54d-read.txt`. Capture it again with `OP_TRACE=1 om read`.

| Item | Value |
|---|---|
| Ping | HID++ 4.2 on device index `0x01` |
| 0x0005 DeviceName | index `0x03`, name length 7, `PRO X 2`, type `3` (mouse) |
| 0x1004 UnifiedBattery | index `0x06`, version 5. Status `31 04 00 00` = 49%, "good", discharging |
| 0x2202 / 0x8061 / 0x8100 | index `0x09` / `0x0C` / `0x0D` (S3) |

Full feature table (`om features`, 2026-11-28): `0x0000` IRoot · `0x0001` IFeatureSet (v2) · `0x0003` DeviceInfo (v7) · `0x0005` DeviceNameType (v5) · `0x1D4B` WirelessDeviceStatus · `0x0020` ConfigChange · `0x1004` UnifiedBattery (v5) · `0x2250` AnalysisMode · `0x2251` · `0x2202` ExtendedAdjustableDpi · `0x8090` ModeStatus (v3) · `0x80E0` · `0x8061` ExtendedReportRate · `0x8100` OnboardProfiles · `0x8110` MouseButtonSpy · `0x1500`, plus hidden/engineering features `0x1801`–`0x18B1`, `0x1E00`, `0x1E02`, `0x1E22`, `0x1602`, `0x1EB0`.
- There is **no 0x1B04 ReprogControlsV4** on this mouse, so M9 button remapping uses the **0x8110 mapping** instead: each physical button sends HID button 1–16, or 0 for off ([0x8110 below](#0x8110-mousebuttonspy)).
- **G HUB turns on `0x8110` MouseButtonSpy:** every click then arrives as a notification (`11 01 0E 00 00 02` = button 2 down, `… 00` = released). The engine ignores them unless it turned the spy on itself.

## Control features (M5)
Codec: `om-protocols/src/hidpp/control.rs`. Driver: `om-devices/src/logitech/control.rs`.

| Feature | Function | Meaning |
|---|---|---|
| 0x8100 OnboardProfiles | fn 1 `setOnboardMode(mode)` / fn 2 `getOnboardMode` | 1 = onboard, 2 = host |
| 0x2202 ExtendedAdjustableDpi | fn 1 `getSensorCapabilities(sensor)` | byte 2: bit 0 = Y axis, bit 1 = LOD |
| | fn 2 `getSensorDpiRanges(sensor, dir, page)` | 3-byte header `[sensor, dir, page]`, then 16-bit BE entries; `0b111x` = step, then upper bound; `0000` ends |
| | fn 5 `getSensorDpiParameters(sensor)` | `[s, x(2), defX(2), y(2), defY(2), lod]` |
| | fn 6 `setSensorDpiParameters` | `[s, x(2), y(2), lod]` |
| 0x8061 ExtendedReportRate | fn 1 list → 16-bit BE bitmap, fn 2 get → index, fn 3 set(index) | index 0..6 = 125, 250, 500, 1000, 2000, 4000, 8000 Hz |

- **Host mode is required for writes.** In onboard mode the mouse uses its stored profile and ignores host DPI and rate writes, so `om set` and the app refuse them there and explain how to switch.
  - Switching back to onboard brings the stored values back exactly; host-mode changes never touch onboard memory.
  - **Host mode does not survive a power-off**, so the engine re-applies the profile every time the mouse connects. It does survive a receiver replug.
  - G HUB keeps the mouse in host mode and re-applies its own values while it runs. Close it when changing settings here.
- **0x8061 reads take the link as an argument:** `1` = Lightspeed, `0` = USB cable. Without it the mouse reports the cable rate even over Lightspeed (a fact from OpenMouse). A rate change also arrives as an event: fn 0, `[link, rate index]`.
- **DPI steps are segmented:** 1-DPI steps from 100, rising to 200-DPI steps at the top (100 → 200 → 500 → 1000 → 2000 → 5000 → 10 000 → 20 000 → 32 000 → 44 000), so `om_core::DpiRange` is a list of `(from, to, step)` segments.
- **DPI ranges come in pages of 13 entry bytes**, so a 16-bit entry, and the `00 00` terminator, can straddle two pages. Join the entries from every page before decoding, and stop once an aligned `00 00` appears (page 3 on the SUPERLIGHT 2).
- `report_rate` choices are the device's own 0x8061 bitmap, and `host_mode` reads 0x8100.

## Battery parsing
- 0x1004, charging byte: 0 = discharging, 1 = charging, 2 = charging slowly, 3 = full.
  - If percent is 0, fall back to `level_flags`: 1/2/4/8 → ~5/15/60/100% (approximate).
- 0x1000, status byte: 0 = discharging, 1 = recharging, 2 = almost full, 3 = full, 4 = slow recharge. Anything above 4 is invalid.
- Push: battery-change events come as unsolicited reports carrying the cached feature index, fn 0 and sw_id 0.

## 0x1B04 ReprogControlsV4 (M9)
Codec: `om-protocols/src/hidpp/reprog.rs`. Driver: `om-devices/src/logitech/buttons.rs`. Facts from OpenMouse notes and Solaar; **not seen on our own hardware**.
- Functions:
  - fn 0 count
  - fn 1 `getCidInfo(index)` → `[cid(2), tid(2), flags, pos, group, gmask, flags2]`
  - fn 2 `getCidReporting(cid)` → `[cid(2), flags, remap(2), flags2?]`
  - fn 3 `setCidReporting(cid(2), flags, remap(2))`
- Info flags (`flags | flags2 << 8`): mouse 0x01, fn 0x02, nonstandard 0x04, fn-sensitive 0x08, reprogrammable 0x10, divertable 0x20, persistently divertable 0x40, virtual 0x80, raw XY 0x100.
- Reporting flags: diverted 0x01, persistently diverted 0x04, raw XY 0x10. When writing, each flag has a valid bit one place above it (0x02, 0x08, 0x20). A flag whose valid bit is clear is left alone.
- Remap: 0 keeps the current one. The control's own CID is the default. A read of 0 also means itself.
- Targets: every control whose `group` (1–8) is set in this control's `gmask`.
- Diverted presses: event 0 with up to four held CIDs (BE u16, 0-padded).
- We only use the **temporary** divert. The persistent flag is the vendor app's and is never written.
- CIDs: 0x50 left, 0x51 right, 0x52 middle, 0x53 back, 0x56 forward, 0x5B/0x5D tilt left/right, 0xC3 gesture, 0xC4 Smart Shift, 0xED DPI change, 0xFD DPI switch.

## 0x8110 MouseButtonSpy
Codec: `om-protocols/src/hidpp/spy.rs`. CLI: `om spy`. Facts from cvuchener/hidpp (GPL-3.0, facts only) and opengcontrol (MIT); confirmed on the SUPERLIGHT 2 (index `0x0E`).

| Fn | Name | Params → reply |
|---|---|---|
| 0 | GetMouseButtonCount | → `[count]` |
| 1 | StartMouseButtonSpy | starts the events |
| 2 | StopMouseButtonSpy | stops them |
| 3 | GetMouseButtonMapping | → one byte per physical button: the HID button it reports as (1–16), 0 = disabled |
| 4 | SetMouseButtonMapping | same layout; 0 **disables** the button's normal HID report |

- **Event 0** (sw_id 0): a big-endian u16, one bit per *physical* button, sent on every press and release (`11 01 0E 00 <mask>`). It doesn't depend on the mapping, so a disabled button is still reported. That is how DPI stages and diverted buttons work without any OS input hook.
- **Host mode first:** the mapping is ignored in onboard mode.
- **The mapping lives in the mouse's RAM.** A real power-off (on battery) resets it to `1 2 3 4 5`, but on the charging cable the power switch doesn't cut power and nothing resets. So OpenMode always puts the mapping back itself (stop, exit), and on start or connect repairs a mapping it left changed after a crash.
- G HUB drives the same feature, so the two fight. Close G HUB.

## 0x8110 mapping as a remap (M9)
`GetMouseButtonMapping`/`SetMouseButtonMapping` are used as a remap on mice without 0x1B04:
- Each byte is the HID button that physical button sends (1–16), or 0 for off.
- One mapping holds both the profile's remaps and the DPI-stage button (0, with the spy on). The stage button wins over a remap of the same button.
- A set that leaves no button sending a left click is refused.
- Confirmed on the SUPERLIGHT 2 (2026-11-30): remaps, off, and diverted buttons (keys, media, DPI actions).

## 0x8070 ColorLedEffects / 0x8071 RgbEffects (M9)
Codec: `om-protocols/src/hidpp/lighting.rs`. Driver: `om-devices/src/logitech/lighting.rs`. CLI: `om lighting`. Facts from Solaar; **not seen on our own hardware** (the SUPERLIGHT 2 has no lighting).

| | 0x8070 | 0x8071 |
|---|---|---|
| info (zone count) | fn 0 `[]` → byte 0 | fn 0 `[FF FF 00]` → byte 2 |
| zone info | fn 1 `[zone FF 00]` → location (BE u16) @1, effect count @3 | fn 0, same params → location @2, count @4 |
| effect info | fn 2 `[zone i 00]` → `[zone, i, id(2), caps(2), period(2)]` | fn 0, same |
| set effect | fn 3 `[zone, i, params(10)]` | fn 1 `[zone, i, params(10), 01]` |
| current effect | fn 14 `[zone]` → `[zone, i, params(10)]` | none (write-only) |

- `i` is the effect's index in the zone's own list.
- Effect ids: 0 off, 1 static, 2 pulse, 3 cycle, 0x0A breathe; other ids are listed by number.
- Parameter offsets in the 10 bytes:
  - static: color @0
  - pulse: color @0, speed @3
  - cycle: period @5 (BE u16), intensity @7
  - breathe: color @0, period @3, form @5, intensity @6
- Locations: 1 primary, 2 logo, 3 left side, 4 right side, 5 combined.
- **Still unconfirmed:**
  - 0x8071 using fn 0 for all three info calls
  - whether its trailing `01` is a wire byte
  - the 0x8070 fn 14 reply layout

  Check these first on a real device (`OP_TRACE=1 om lighting`).

## 0x8100 onboard memory, read-only (M9)
Codec: `om-protocols/src/hidpp/onboard.rs`. Driver: `HidppDevice::read_onboard` (`om-devices/src/logitech/onboard.rs`). CLI: `om onboard [--save FILE]`. Facts from Solaar and libratbag. The read was checked against G HUB on the SUPERLIGHT 2 (2026-11-30), but **no capture is committed yet**.
- fn 0 `getDescription` → `[memory model, profile format, macro format, profiles, profiles OOB, buttons, sectors, sector size (BE u16), mechanical layout]`. We decode memory model 1 with profile formats 1–5.
- fn 4 `getCurrentProfile` → sector (BE u16). fn 5 `memoryRead(sector(2), offset(2))` → 16 bytes.
  - Reads may not run past the end of a sector, so the last chunk is read at `size-16` and only its tail is kept.
- Sector 0 is the directory: entries `[sector(2), enabled, 00]`, ending with `FF FF`. Read-only (ROM) profiles start at sector 0x0100.
- Profile sector layout:

  | Offset | Field |
  |---|---|
  | 0 | report-rate byte (period in ms on most mice) |
  | 1, 2 | default and shift DPI index |
  | 3–12 | five DPI values (LE u16; 0/FFFF = unused) |
  | 13–15 | DPI LED RGB |
  | 16 | power mode |
  | 17 | angle snap |
  | 18 | write counter (LE u16) |
  | 0x20 | 16 buttons × 4 bytes |
  | 0x60 | G-shift buttons |
  | 0xA0 | name: 24 UTF-16LE units |
  | 0xD0 | lighting, 4 × 11 bytes |

- Button encoding (high nibble of byte 0):
  - 0x0 macro `(sector, address)`
  - 0x8 send: byte 1 = 1 mouse-button mask, 2 key `(modifiers, code)`, 3 consumer code
  - 0x9 function: byte 1 = 3 next DPI, 5 cycle DPI, 7 DPI shift, 8 next profile, …
  - `FF FF FF FF` = unused
- CRC-16/CCITT-FALSE (poly 0x1021, init 0xFFFF) over all but the last 2 bytes, stored big-endian. A profile whose CRC fails is reported, not used.
- **Writes (fn 6 start, fn 7 data, fn 8 end) are not implemented.** They will be built as read → modify → CRC → write → read back and compare, once a capture from this mouse is in `tests/fixtures/logitech/`. To make one: close G HUB, then `om onboard "PRO X" --save tests\fixtures\logitech\superlight2-c54d-onboard.txt`; every directory CRC should read "ok", and the profile in use should match G HUB's onboard DPI stages, report rate and buttons.
