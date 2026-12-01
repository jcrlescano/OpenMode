# Razer keyboards

Status:
- **Ornata V3 Tenkeyless (1532:02A3), wired:** **confirmed on hardware** (2026-11-30): serial, firmware and device mode read; lighting effect, colour, brightness and game mode read and written ([details](#writes-checked-on-hardware)). Whether lighting survives a replug isn't checked yet.
- **Other Razer keyboards:** not supported yet. A sibling is one `KeyboardSpec` (below) once its PID, control collection and transaction id are confirmed.

**Source:** the byte layout and command ids are public protocol facts documented by [OpenRazer](https://github.com/openrazer/openrazer) (GPL-2.0). As with every vendor (DECISIONS #5), we took facts only, wrote our own code, and checked each command on our own keyboard. Credited in ARCHITECTURE §9.

## How the reports reach the keyboard on Windows

`om probe --all` lists seven collections on three USB interfaces:

| IF | Page:Usage | In/Out/Feature | Use |
|---|---|---|---|
| MI_00 | `0001:0006` | 9/2/0 | boot keyboard |
| MI_01 Col01 | `0001:0006` | 22/2/0 | N-key rollover keyboard (report `0x01`) |
| MI_01 Col02 | `000C:0001` | 22/0/0 | consumer keys (report `0x02`) |
| MI_01 Col03 | `0001:0080` | 22/0/0 | system control (report `0x03`) |
| MI_01 Col04/05 | `0001:0000` | 22/0/0 | vendor inputs (reports `0x04`, `0x05`) |
| **MI_02** | **`0001:0002`** | 9/0/**91** | a "mouse" collection that carries the **control feature report** |

- **The control channel is the feature report of the MI_02 "mouse" collection**: report id `0x00` plus 90 bytes (`HidP_GetCaps` gives `FeatureReportByteLength = 91`). No other collection declares a feature report. Note that `om desc` (hidapi's reconstructed descriptor) doesn't show this feature item; `HidP_GetCaps` does.
- **hidapi works as is.** Windows holds keyboard and mouse collections exclusively, so a read/write open fails; hidapi then opens the collection with no access rights, which is enough for `HidD_SetFeature` / `HidD_GetFeature`. Input reads on that handle fail, so the engine's reader for this endpoint stops at once (one extra rescan, harmless).
- **No Razer filter driver.** Windows binds MI_02 to Razer's `oem144.inf` (`rz02a3dev.cat`), but it only includes the stock `input.inf` (`HidUsb`) plus a co-installer that offers to install Synapse. There are no upper or lower filters on any of the keyboard's devices.
- **Synapse** was not installed or running during these tests (only `Razer Services` and the installer stub are on disk). If Synapse runs, it may re-apply its own lighting, as G HUB does with the mouse. Not tested.

## Report layout

90 bytes, sent with SET_REPORT and answered with GET_REPORT on the same report id:

| Offset | Field | Notes |
|---|---|---|
| 0 | status | request: `00`. Answer: `01` busy (read again), `02` OK, `03` failed, `04` timeout, `05` not supported |
| 1 | transaction id | **`0x1F`** on the Ornata V3 TKL (older keyboards use `0xFF`) |
| 2–3 | remaining packets | `00 00` |
| 4 | protocol type | `00` |
| 5 | data size | argument bytes used |
| 6 | command class | |
| 7 | command id | bit 7 set = GET |
| 8–87 | arguments | 80 bytes |
| 88 | checksum | XOR of bytes 2–87 |
| 89 | reserved | `00` |

The answer echoes class and id and fills in the status and, for a GET, the arguments. The device sets the data size to its own value (firmware answers with size 4 to a size-2 request). Our driver waits 2 ms before each GET_REPORT and reads again while the status is busy.

## Commands

`store` is `0x01` (VARSTORE) everywhere below. The Ornata answers LED `0x00` and the backlight LED `0x05` alike; the driver uses `0x00`.

| What | Class:Id (GET / SET) | Arguments | Ornata V3 TKL |
|---|---|---|---|
| Serial | `00:82` | 22 ASCII bytes | `SI2313F92201691` |
| Firmware | `00:81` | `[major, minor]` | `v1.0` |
| Device mode | `00:84` / `00:04` | `[mode, 0]`, 0 = normal, 3 = driver | 0 (normal) |
| Polling rate | `00:85` / `00:05` | `[01 = 1000, 02 = 500, 08 = 125 Hz]` | **not supported** (status 05) |
| LED state | `03:80` / `03:00` | `[store, led, on]` | game LED `0x08`: off |
| Brightness (old) | `03:83` / `03:03` | `[store, led, level]` | **not supported** |
| Effect (extended) | `0F:82` / `0F:02` | `[store, led, effect, p1, p2, colours, r, g, b, …]` | spectrum |
| Brightness (extended) | `0F:84` / `0F:04` | `[store, led, 0..=255]` | `0x33` (20%) |

Extended effects (`0F:02`, `[store, led, …]` then):

| Effect | Bytes after `store, led` | Size |
|---|---|---|
| off | `00 00 00 00` | 6 |
| static | `01 00 00 01 r g b` | 9 |
| breathing, one colour | `02 01 00 01 r g b` | 9 |
| spectrum | `03 00 00 00` | 6 |
| wave | `04 dir speed 00` | 6 (read back as "other") |

**Game mode** is the game LED (`0x08`) set on with `03:00`. On Razer keyboards, game mode turns the Windows key off.

## In OpenMode

- Codec: `om-protocols/src/razer.rs` (`KeyboardSpec`, `request`, `Reply::parse`, effect encode/decode). Tests replay `tests/fixtures/razer/ornata-v3-tkl-02a3-spike.txt`.
- Driver: `om-devices/src/razer/` (`DeviceKind::Keyboard`). Key: `1532:02a3/<serial>`.
- Settings (so profiles switch them and the engine applies them again on connect):
  - `lighting.effect`: Off, Static, Breathing, Spectrum (window label "Effect")
  - `lighting.color`: any colour (`SettingKind::Color`; nine named swatches as presets), set from the window's colour picker, `om set Ornata lighting.color #1F2AFF` or `red`. It only matters for Static and Breathing (`depends_on`), so the window greys it out under the other effects.
  - `lighting.brightness`: 0–100 %
  - `game_mode`: on/off
- The backlight is also a `Lighting` zone, so `om lighting Ornata 0 static 3366FF` works.
- No battery: the keyboard has its window page but stays out of the tray and the taskbar indicator (DECISIONS #12).
- 2026-12-01: the user checked the keyboard page and the colour picker in the running app (custom colours from the colour field, written on release).

## Writes checked on hardware

2026-11-30, with `om set` and the user's OK. Each write was read back, then everything was restored to the starting state (Spectrum, 20 %, game mode off) and read back again. Frames:

| Write | Request (class id, args) | Result |
|---|---|---|
| Brightness 20 → 50 % | `0F 04` `01 00 80` | read back `0x80` |
| Static green | `0F 02` `01 00 01 00 00 01 00 FF 00` | read back, keyboard green |
| Colour red (static) | `0F 02` `01 00 01 00 00 01 FF 00 00` | read back, keyboard red |
| Breathing red | `0F 02` `01 00 02 01 00 01 FF 00 00` | read back, keyboard breathing |
| Off | `0F 02` `01 00 00 00 00 00` | read back, keyboard dark |
| Spectrum (restore) | `0F 02` `01 00 03 00 00 00` | read back |
| Game mode on | `03 00` `01 08 01` | read back on; **the user confirmed the Windows key stopped opening Start** |
| Game mode off (restore) | `03 00` `01 08 00` | read back off |

Every answer had status `02` on the first read (no busy replies).

**Volatility: not checked yet.** The replug test was skipped. The driver writes with VARSTORE, which other Razer keyboards keep across replugs. Either way, the engine applies the active profile again whenever the keyboard connects, so a profile's lighting and game mode come back after a replug. To check it: set the lighting Off, replug, and run `om get Ornata`.

**Not checked live:** `om watch` and the app's engine with this keyboard (`om watch` applies the user's real profile to every device). Input reads on the zero-access handle fail at once, so the engine's reader for this endpoint stops and asks for one rescan, which keeps the endpoint because its path still exists.
