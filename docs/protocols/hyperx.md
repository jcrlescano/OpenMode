# HyperX headsets

Status:
- **Cloud III S Wireless:** battery, charging and link are **confirmed on hardware** (2026-11-28).
- **Settings (M6):** the commands are known from HyperHeadset but **not confirmed yet**.
- **Other models:** design notes only.

## Driver model
Every HyperX headset is one data-driven `HyperxSpec` in `om-protocols/src/hyperx.rs`. The driver in `om-devices/src/hyperx.rs` never changes per model.

```rust
pub struct HyperxSpec {
    pub name: &'static str,
    pub vid: u16, pub pids: &'static [u16],
    pub usage_page: u16, pub usage: u16, pub report_len: u16,
    pub battery: Option<Query>,           // request + reply shapes (answer and push)
    pub battery_max: Option<u8>,          // values above this = headset off
    pub battery_mv_at: Option<usize>,     // big-endian millivolts in the battery reply
    pub charging: Option<Query>, pub charge_map: ChargeMap,
    pub link: Option<Query>,     pub link_rule: LinkRule,
    pub confirmed: bool,
}
pub struct Query { pub request: &'static [u8], pub replies: &'static [Reply] }
pub struct Reply { pub at: &'static [(usize, u8)], pub value_at: usize }  // bytes that must match + value offset
```

Settings (`HyperxSetting`) get added in M6.

## Cloud III S Wireless (first target, DECISIONS #9) — monitoring works
**Sources:** [HyperHeadset](https://github.com/LennardKittner/HyperHeadset) (`src/devices/cloud_iii_s_wireless.rs`) and [HyperX-Battery-Tray](https://github.com/GuacamoleGH/HyperX-Battery-Tray), both MIT. HyperX-Battery-Tray says it took the bytes from a HeadsetControl issue comment. We used the protocol facts only, then confirmed them on our own headset (fixture `tests/fixtures/hyperx/cloud-iii-s-06be-read.txt`).

- VID `0x03F0`, PID `0x06BE` (also `0x02CC`). One USB interface (MI_03) with six collections:

| Page:Usage | In/Out | Report ids (from `om desc`) | Use |
|---|---|---|---|
| **`01C0:0001`** | 64/64 | `0x0C` request/reply, `0x0D` push | **control: battery, charging, link, settings** |
| `FF13:0001` | 62/62 | out `0x06`, in `0x07` | unknown (not the Cloud III protocol: `66 89` fails with error 87) |
| `FFC0:0202` | 32/32 | `0x09` | unknown |
| `170F:0202` | 8/8 | `0x1F` | unknown |
| `000B:0005`, `000C:0001` | 2/2, 2/0 | | telephony / consumer (mute, volume) |

- **Request:** `0C 02 03 01 00 <cmd>`, zero-padded to 64 bytes.
- **Reply:** report `0x0C`, with the command echoed at byte 5 and the value at byte 6. `0xFF` means no answer, for example when the headset is off.
- **Push:** report `0x0D`, with the type at byte 4 and the value at byte 5. The dongle sends these only when something changes, which is why a minute of `om sniff` with nothing changing showed nothing.

| cmd (GET) | Value | Push type | Status here |
|---|---|---|---|
| `0x02` link | `2` = headset connected | `12` (value 1 = connected) | ✅ confirmed (`02`) |
| `0x06` battery | percent; bytes 7–8 = mV (BE) | `1` | ✅ confirmed: 31%, `0E B5` = 3765 mV |
| `0x48` charging | 0 not charging, 1 charging, 2 full, other = error | `10` | ✅ confirmed (`00`) |
| `0x04` mic mute | 1 = muted | `3` | read ✅ (`00`), write built (SET `0x01`) |
| `0x16` sidetone | 1 = on | `5` | read ✅ (`00`), write built (SET `0x0D`) |
| `0x14` voice prompts | 1 = on | | read ✅ (`01`), write built (SET `0x0B`) |
| `0x4B` auto power-off | seconds, BE (bytes 6–7) | | read ✅ (`04 B0` = 20 min), write built (SET `0x4A`, seconds BE) |
| `0x4D` product colour | probably 0 black, 1 white, 2 red (HyperHeadset; not checked) | | — |
| `0x5F` equalizer (SET only) | see below | | ✅ write confirmed by ear (2026-11-30) |

- **Equalizer:** `0C 02 03 00 00 5F <band> <gain hi, lo>`, one band per report (HyperHeadset says the firmware ignores more). Bands 0–9 are 32, 64, 125, 250, 500 Hz, 1, 2, 4, 8, 16 kHz. The gain is dB × 100 as a signed 16-bit big-endian number, −12 to +12 dB (+6.0 dB = `02 58`, −3.5 dB = `FE A2`).
  - There is no GET, so the bands are write-only settings (`eq.32` … `eq.16k`, in tenths of a dB, 0.5 dB steps). The engine keeps what it last sent in the cache (`sent`), shows that as the value, and sends it again each time the headset connects. It's not known whether the headset keeps the EQ when switched off.
  - Confirmed on the user's headset (2026-11-30): the bands change the sound as set. `SettingDesc.untested` stays available for the next unconfirmed feature.

- **SET commands for M6** (from HyperHeadset, unconfirmed): sidetone `0x0D`, voice prompts `0x0B`, mic mute `0x01` (with byte 3 = `0x00`), auto shutdown `0C 02 03 00 00 4A <seconds hi, lo>`.
- Check each one by ear and read it back before enabling it (ADDING-A-DEVICE rules).
- Mic-state reports also arrive with report id `0x05` (bit 1 of byte 1 = muted), and button presses with `0x0F`.

## Cloud Alpha Wireless (later sibling)
- VID `0x03F0`, PID `0x098D`, usage page `0xFF43`, usage `0x0202`, reports ≥ 31 bytes.
- Request `[0x21, 0xBB, cmd]` (zero-padded). Reply `[0x21, 0xBB, cmd, value, …]`.
- Commands:

| cmd | Meaning | Value |
|---|---|---|
| 0x03 | link / headset connected | 0 = off, so skip the other queries |
| 0x0B | battery percent | 0..=100 |
| 0x0C | charging | 1 = charging |

- Settings to capture and confirm: sidetone on/off, sidetone level, auto-off timer, voice prompts, mic monitoring.
- Push: check whether the dongle sends unsolicited `21 BB 0B xx` reports when the battery changes. If it does, polling becomes only a fallback.

## Siblings (later, one spec each)
- **Cloud Alpha 2 Wireless:** PID `08BE`, page `0xFF13`, usage `0xFF00`, 64-byte reports.
  - Send `[0x50, 0x02]`. The reply is `[0x51, 0x02, pct, …]`, and charging is bit `0x80` of byte 6.
- **Cloud III Wireless:** PIDs `05B7` (dongle) and `06B7` (cable), page `0xFF13`, usage 1, 62-byte reports.
  - Battery: send `[0x66, 0x89]`. The reply is `66 89|0D`, with pct at byte 4.
  - Charging: send `[0x66, 0x8A]`. The reply is `66 8A|0C`, with the state at byte 2.
