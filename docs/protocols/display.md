# Monitors (Windows display APIs)

Status: **Phase A (read-only) is built**: `om displays`, and monitors in the engine snapshot and IPC (2026-11-30 and 12-01). Nothing writes to a display yet. Plan: [MONITORS-PLAN.md](../MONITORS-PLAN.md).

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

## In the engine

- `Core` holds an optional `DisplayBackend` and the active monitors, by key, apart from the HID devices (no endpoint, no polling). The snapshot merges both, sorted by key. A monitor's `DeviceState` has `kind: Monitor`, `support: ReadOnly`, no battery, no settings, and a `display` block: current mode, the mode list, the GPU, the output name and how far the gamma ramp is from neutral. IPC carries it as `DeviceDto.display` (`#[serde(default)]`, so older clients still parse).
- **When monitors are read:** at start, on Refresh, and 300 ms after the last display event. The engine's hidden window registers for monitor arrival and removal (`GUID_DEVINTERFACE_MONITOR`) and gets `WM_DISPLAYCHANGE`. To receive that broadcast the window is now top-level instead of message-only. It is never shown and is a tool window, so it takes no focus and stays out of Alt+Tab.
- **On the engine thread for now:** one read takes about 40 ms (measured: 38 ms) and happens only on display events. The separate display thread (MONITORS-PLAN §3d) comes with phase B, when a mode switch can block for seconds.
- **Only active monitors are listed.** On 2026-12-01 the MSI was present in Device Manager but not an active display (off or in standby), and the engine listed only the LG. When it's active again, the next display event brings it back.
- **The tray and the window hide monitors** (`Snapshot::without_monitors`, and a filter on the window's snapshot event) until they get a monitor page in phase D. `om ipc` shows them.
- A live, read-only check: `cargo test -p om-engine -- --ignored live_monitors --nocapture`.

## Not checked yet
- Keys stay the same across a reboot and a replug (Phase A's "done when"). Device Manager also lists older entries for the MSI (`UID0`, probably from when it was plugged into the Intel graphics). The key comes from the EDID serial, not the port, so it should stay the same across ports.
- The mode list matches Windows Settings (the counts above include resolutions Windows Settings hides, such as 720 × 480).
- Display events in the running app: plugging a monitor in or out, or changing the resolution in Windows Settings, should update the snapshot within about 300 ms. This is covered by unit tests, not yet watched live.

## Spike S6: NVIDIA vibrance and hue (NVAPI)

`om-display::nvapi` loads `nvapi64.dll` (shipped with the driver) from System32 only, calls `NvAPI_Initialize`, and looks every function up by id through `nvapi_QueryInterface`. Nothing is linked and no SDK code is copied.

| Function | Id | Source |
|---|---|---|
| `NvAPI_Initialize` / `NvAPI_Unload` | `0x0150E828` / `0xD22BDD7E` | NVIDIA's public `nvapi_interface.h` (MIT) |
| `NvAPI_GetAssociatedNvidiaDisplayHandle` | `0x35C29134` | public header; takes the GDI name (`\.\DISPLAY1`) |
| `NvAPI_GetDVCInfo` / `NvAPI_GetDVCInfoEx` | `0x4085DE45` / `0x0E45002D` | **private**: not in NVIDIA's public table; from NvAPIWrapper's id table (MIT), and vibranceGUI uses the same ids |
| `NvAPI_SetDVCLevel` / `NvAPI_SetDVCLevelEx` | `0x172409B4` / `0x4A82C2B1` | private, same sources |
| `NvAPI_GetHUEInfo` / `NvAPI_SetHUEAngle` | `0x95B64341` / `0xF5A0F22C` | private, same sources |

Structs: version word = size | (1 << 16).
- `DVC_INFO`: `{version, current, min, max}` as u32 (16 bytes).
- `DVC_INFO_EX`: `{version, current, min, max, default}` as i32 (20 bytes).
- `HUE_INFO`: `{version, current, default}` as u32 (12 bytes).

The setters take `(handle, output 0, value)`, and `SetDVCLevelEx` takes the `EX` struct.

**Read on the LG ULTRAGEAR (RTX 4070 Ti, 2026-12-01):**
- vibrance level **50**, range **0..=100**, default **50** (the `Ex` getter answers)
- hue **0°** (default 0°)

So the driver's own scale **is the NVIDIA Control Panel's percent** (50 % = neutral), and no mapping is needed. Not compared with the panel by eye yet.

**Writes:** `om displays MONITOR vibrance N` / `hue N` reads first, writes, and reads back. **Not run yet**: it needs the user's OK at a time they aren't gaming.

The MSI wasn't an active display during this read.
