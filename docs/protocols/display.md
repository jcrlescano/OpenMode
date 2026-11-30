# Monitors (Windows display APIs)

Status: **Phase A (read-only) works on both monitors** (2026-11-30, `om displays`). Nothing writes to a display yet. Plan: [MONITORS-PLAN.md](../MONITORS-PLAN.md).

## How monitors are found

All read-only, in `om-display` (`win.rs`):

| What | API | Notes |
|---|---|---|
| Active monitors | `QueryDisplayConfig(QDC_ONLY_ACTIVE_PATHS)` | one path per active monitor; retried if the layout changes between the size query and the query |
| Exact current refresh | the path's `targetInfo.refreshRate` (a rational) | stored in millihertz |
| Current resolution | the path's source mode (`sourceInfo.modeInfoIdx`) | |
| Monitor identity | `DisplayConfigGetDeviceInfo(GET_TARGET_NAME)` | friendly name and the device path `\\?\DISPLAY#<pnp id>#<instance>#{guid}` |
| GDI name | `DisplayConfigGetDeviceInfo(GET_SOURCE_NAME)` | `\\.\DISPLAY1` |
| GPU | `EnumDisplayDevicesW` (adapters) | the adapter whose name is the GDI name |
| Mode list | `EnumDisplaySettingsExW` on the GDI name | whole hertz only; 32-bit modes, deduplicated |
| EDID | registry `HKLM\SYSTEM\CurrentControlSet\Enum\DISPLAY\<pnp id>\<instance>\Device Parameters\EDID` | parsed in `om-protocols::edid` (VESA base block) |
| Gamma ramp | `CreateDCW(\\.\DISPLAYn)` + `GetDeviceGammaRamp` | 3 × 256 16-bit levels; compared with the identity ramp (`i × 257`) |

**Keys:** `display:<pnp id>/<EDID serial text>`, else the EDID's numeric serial in hex, else the connector (`UID4353`), else the whole instance. The serial text comes first because both monitors have one and it's what is printed on the label.

**Refresh rates:** GDI lists whole hertz (180) while CCD reports the exact rate (179.998). `Mode::same_as` matches them within ±0.5 Hz.

## Your monitors (read 2026-11-30)

| | LG ULTRAGEAR | MSI MAG342CQR |
|---|---|---|
| Key | `display:GSM5C8C/405NTFA14219` | `display:MSI3DB6/DB6H262301799` |
| GPU | NVIDIA GeForce RTX 4070 Ti (`\\.\DISPLAY1`) | **NVIDIA GeForce RTX 4070 Ti** (`\\.\DISPLAY2`) |
| Connector | `UID4353` | `UID4355` |
| EDID | 256 bytes (base + 1 extension), made 2024 week 5, numeric serial `0x954B` | 384 bytes (base + 2 extensions), made 2022 week 13, no numeric serial |
| Current mode | 1920 × 1080 @ **179.998 Hz** | 3440 × 1440 @ 144 Hz |
| Listed | 144 modes, 20 resolutions (1920 × 1080: 180, 144, 120, 100, 75, 60, 59, 48 Hz) | 109 modes, 25 resolutions (3440 × 1440: 144, 100, 60, 50 Hz) |
| Gamma ramp | neutral | neutral |

Fixtures: `tests/fixtures/display/*.edid.hex`.

**Correction to the plan (§2, "Your setup"):** both monitors are on the RTX 4070 Ti, not the MSI on the Intel UHD 770 as first read. If that holds, vibrance and hue for both go through NVAPI, and the Intel layer (spike S7, phase C3) isn't needed.

## Not checked yet
- Keys stay the same across a reboot and a replug (Phase A's "done when").
- The mode list matches Windows Settings (the counts above include resolutions Windows Settings hides, such as 720 × 480).
