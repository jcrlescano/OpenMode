# HyperX headsets

Status: **design notes.**
- The battery bytes are known from cngksy/wireless-battery.
- The control commands (sidetone, auto-off, voice prompts, mic) are **not confirmed yet.** Take them from HeadsetControl's source, or capture them with `op sniff` while NGENUITY changes each setting.

## Driver model
Every HyperX headset is one data-driven `HyperxSpec`:

```rust
pub struct HyperxSpec {
    pub name: &'static str,
    pub vid: u16, pub pids: &'static [u16],
    pub usage_page: u16, pub usage: u16, pub report_len: u16,
    pub prefix: &'static [u8],            // e.g. [0x21, 0xBB]
    pub battery: Query,                   // cmd + parser
    pub charging: Option<Query>,
    pub link: Option<Query>,
    pub settings: &'static [HyperxSetting],  // SettingDesc + write cmd + optional read cmd
}
```

## Cloud III S Wireless (first target, DECISIONS #9)
- VID `0x03F0`, PID `0x06BE` (dongle), seen with `op probe` on 2026-11-28. One USB interface (MI_03) with six collections:

| Page:Usage | In/Out | Use |
|---|---|---|
| `FF13:0001` | 62/62 | **vendor control page** (Cloud III family) |
| `FFC0:0202` | 32/32 | second vendor page, purpose unknown |
| `170F:0202` | 8/8 | unknown |
| `01C0:0001` | 64/64 | unknown |
| `000B:0005`, `000C:0001` | 2/2, 2/0 | telephony / consumer (mute, volume) |

- **Expected** bytes, from the Cloud III Wireless (`05B7`/`06B7`). Not confirmed on `06BE` yet:
  - Battery: send `[0x66, 0x89]`. The reply is `66 89|0D …`, with the percent at byte 4.
  - Charging: send `[0x66, 0x8A]`. The reply is `66 8A|0C …`, with the state at byte 2.
- Confirm with `cargo run -p s1-hid-access -- --cloud3` (spike S1). Then capture the settings with `op sniff "#<row of FF13:0001>"` while NGENUITY changes each one: sidetone, mic monitoring, auto-off, voice prompts.
- Push: check whether the dongle sends battery updates unprompted. Run `op sniff` on `FF13:0001` for a few minutes.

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
