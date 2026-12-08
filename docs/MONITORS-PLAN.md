# OpenMode — Monitors in profiles (plan)

**Status:** draft for review, 2026-11-30. Branch `monitor-profiles`. Nothing is built yet.

## 1. Goal

One switch changes everything at once. Picking a profile (by hand, from the tray, or through an app rule) sets:
- the mouse (DPI, polling rate, buttons, stages): built in M5, M8 and M9
- the headset (sidetone, mic, auto-off, EQ): built in M6
- the keyboard: not built yet (see §9)
- **every monitor: resolution, refresh rate, and colour enhancement:** this plan

"Colour enhancement" means what the NVIDIA Control Panel shows under *Adjust desktop colour settings → Apply colour enhancements*:
- brightness, contrast and gamma, for all channels or for red, green or blue alone
- digital vibrance
- hue

Monitors should fit the existing model and need no special cases in profiles, the IPC or the window: a monitor is just another `Device` with capabilities.

## 2. Where each setting lives

| Setting | How it's set | Works on | Plan |
|---|---|---|---|
| **Resolution, refresh rate** | Windows CCD: `QueryDisplayConfig` / `SetDisplayConfig` | every monitor and GPU | **Phase B** |
| **Brightness, contrast, gamma** (per channel) | a 256-entry gamma ramp per monitor: GDI `SetDeviceGammaRamp` on the monitor's DC | every GPU (both of yours) | **Phase C1** |
| **Digital vibrance, hue: NVIDIA** | NVAPI (`nvapi64.dll`, part of the driver). The public SDK only has getters; the setters are undocumented functions found through `nvapi_QueryInterface`, the way vibranceGUI does it. ([forum](https://forums.developer.nvidia.com/t/can-nvapi-expose-desktop-hue-setting/262040)) | NVIDIA GPUs | **Spike S6, then C2** |
| **Saturation, hue: Intel** | Intel Graphics Control Library (IGCL, `ControlLib.dll`, ships with the driver, MIT): a colour-transform matrix through its pixel-transformation calls. The exact call and whether the UHD 770 supports it are unconfirmed. | Intel GPUs | **Spike S7, then C3** |
| Saturation, hue: AMD | ADLX | AMD GPUs | Later (no AMD GPU to test on) |
| The monitor's own menu (OSD) | DDC/CI (MCCS VCP codes) through `dxva2.dll` | most monitors | Later |
| HDR on/off | `DisplayConfigSetDeviceInfo` | HDR monitors | Later |

Notes:
- **A gamma ramp can't do vibrance or hue.** It maps each channel on its own; saturation and hue mix the channels, so they need the GPU's colour matrix, which is vendor-specific.
- **The old `ChangeDisplaySettingsEx` / `DEVMODE` API is not used.** It only knows whole-number refresh rates (179 instead of ~179.96 Hz), and it changes one monitor at a time, so every monitor would flicker separately.
- **Colour enhancement is SDR only.** In HDR the GPU ignores gamma ramps and vibrance; NVIDIA greys these out too. The page says so.

### Your setup (read on 2026-11-30, read-only)

| Monitor | EDID id | GPU | Now | Vibrance and hue through |
|---|---|---|---|---|
| LG ULTRAGEAR | `GSM5C8C` | RTX 4070 Ti | 1920 × 1080 @ 179 Hz (WMI rounds; likely ~179.96, the fractional case CCD handles) | NVAPI |
| MSI MAG342CQR | `MSI3DB6` | Intel UHD 770 | 3440 × 1440 @ 144 Hz | IGCL |

So one profile will drive two GPU vendors at once. That's why colour is per monitor, with a small vendor layer under it.

## 3. Design

### 3a. A monitor is a `Device`

- `DeviceKind::Monitor` (the enum is already `#[non_exhaustive]`).
- **Key:** `display:<EDID maker+product>/<discriminator>`, for example `display:GSM5C8C/1A2B3C` with the EDID serial, or the connector instance (`UID4353`) when the EDID has no serial. Two identical monitors are still told apart.
  - The key must survive reboots, driver updates and replugging into the same port.
  - Swapping ports may give a new key; the profile then matches by name, as it already does for away devices (`profile_entry`).
- `Support` applies as usual:
  - modes are `Verified`, because Windows lists them
  - the gamma ramp is `Verified` once checked on each GPU
  - vibrance and hue start `Untested` per GPU vendor

### 3b. Capabilities

- **A new typed capability, `DisplayMode`,** in `om-core` (like `Dpi`; ARCHITECTURE §2a: one trait and one default-`None` accessor, no driver changes):
  ```rust
  pub struct Mode { pub width: u32, pub height: u32, pub refresh_mhz: u32 /* 179_960 */ }
  pub trait DisplayMode {
      fn modes(&mut self) -> Result<Vec<Mode>>;   // only what the driver lists
      fn current(&mut self) -> Result<Mode>;
  }
  ```
  - It is typed, not a generic setting, because the list is only known at runtime, and resolution and refresh depend on each other (not every rate exists at every resolution).
  - The engine sets the mode for **all monitors in one `SetDisplayConfig` call** (§4), so `set` lives on the backend, not on each device.
- **Colour is generic settings** (ARCHITECTURE §2b), using the same scales as the NVIDIA panel so values mean what you're used to. New ids in `om-core::ids`:

  | Id | Kind | Range | Neutral |
  |---|---|---|---|
  | `color.red.brightness`, `color.green.brightness`, `color.blue.brightness` | Range, % | 0–100 | 50 |
  | `color.red.contrast`, `…green…`, `…blue…` | Range, % | 0–100 | 50 |
  | `color.red.gamma`, `…green…`, `…blue…` | Range, hundredths | 30–280 (0.30–2.80) | 100 |
  | `color.vibrance` | Range, % | 0–100 | 50 |
  | `color.hue` | Range, degrees | 0–359 | 0 |

  - The ids are stored per channel. The page's "All channels" picker (as in the NVIDIA panel) writes the three together.
  - Vibrance and hue appear only where the GPU layer has them.
  - They need two new `Unit`s (degrees and hundredths) and nothing else in `om-core`.
  - The ramp math is our own (`om-protocols`), so it won't match NVIDIA's panel pixel for pixel. Neutral values give an identity ramp, which is a test.

### 3c. Where the code goes

| Crate | Adds |
|---|---|
| `om-core` | `DeviceKind::Monitor`, `DisplayMode`, `Mode`, the `color.*` ids, two units |
| `om-protocols` | pure code, no I/O: `edid` (maker, product, serial, name); `color::ramp` (brightness, contrast and gamma → 256 values per channel, clamped to what Windows accepts); vibrance and hue → colour matrix (for IGCL); NVIDIA level ↔ percent; refresh as a rational, matched within ±0.5 Hz |
| **`om-display`** (new) | the Windows side, behind a `DisplayBackend` trait so the engine is tested with a mock, like `Backend` for HID:<br>• CCD query, validate and apply<br>• the gamma ramp per monitor DC<br>• a `GpuColor` layer: `nvapi` and `igcl`, each loaded at runtime from the driver's DLL, absent if it isn't there<br>• mapping CCD targets ↔ GDI device names (`\\.\DISPLAY1`) ↔ the NVAPI display handle and the IGCL display<br>• EDID from the registry |
| `om-engine` | monitors in the state store and snapshot; profile apply (§4); re-applying colour when Windows resets it (§5); crash repair; hotplug |
| `om-app` | a Monitor page, a monitor glyph in the sidebar, the confirm-or-revert prompt |
| `om-cli` | `om displays` (monitors, modes, colour layers), and `om get/set` working on monitor keys |

Monitors are not HID, so they don't go through `Driver` / `Transport` / `om-devices`. Another non-HID device later (Bluetooth battery, for example) would follow the same pattern: its own backend crate feeding `Device`s into the engine.

**Licensing (DECISIONS #5, #6):**
- No vendor SDK code is copied or linked.
- `nvapi64.dll` and `ControlLib.dll` come with the user's driver and are loaded at runtime, like any system library.
- The NVAPI function ids we use are facts. We note where they come from, and we write our own code.

### 3d. Threading and cost

- **A mode change blocks.** `SetDisplayConfig` takes ~0.5–2 s while the GPU switches modes. The engine worker (DECISIONS #2) serialises all HID I/O with 250 ms timeouts, so this would delay mouse and headset events.
- So **display work runs on its own `display` thread**, owned by the engine. The worker sends it jobs and merges the replies into the snapshot. The UI and IPC see no difference: it's the same `Command` / `Event` API. This is the "one thread per endpoint, same API" escape hatch DECISIONS #2 already names, recorded as a new DECISIONS entry.
- **Idle cost stays zero:**
  - no polling: monitors have no battery
  - modes and colour are read at start, on `WM_DISPLAYCHANGE`, on monitor hotplug (`GUID_DEVINTERFACE_MONITOR`, debounced like HID), and on resume and session unlock
  - NVAPI and IGCL are loaded only if a monitor sits on that GPU, and only when a colour value is read or set

## 4. Profiles

The file format grows by one optional table per monitor. Old profiles stay valid.

```toml
name = "CS2"

[devices."046d:c54d/315236653432.1"]
name = "PRO X 2"
dpi = 800

[devices."display:GSM5C8C/UID4353"]
name = "LG ULTRAGEAR"
mode = { width = 1920, height = 1080, refresh_mhz = 179960 }
settings = { "color.vibrance" = 80, "color.red.gamma" = 110, "color.green.gamma" = 110, "color.blue.gamma" = 110 }
```

A profile can hold colour without a mode (the usual game profile: more vibrance, same resolution), a mode without colour, or both.

**Applying** extends `Core::apply_profile`, and still writes only what differs:
1. Mice and headsets first. They're fast and never flicker.
2. **Every monitor's mode in one `SetDisplayConfig` call,** validated first (`SDC_VALIDATE`). One flicker for the whole desk instead of one per screen.
3. Colour last, because a mode change resets the gamma ramp. Then everything is read back.

**Edge cases:**
- **A mode the monitor no longer offers** (another cable, GPU or port) is skipped and reported. OpenMode never silently picks the "closest" mode.
- **A colour value the GPU layer doesn't have** (vibrance after moving the monitor to another GPU) is skipped and reported.
- **A monitor that is away** is skipped, then applied when it connects, like the mouse today.
- **"Save current settings"** takes each connected monitor's mode and colour values.

## 5. Safety and side effects

The rule from the rest of OpenMode holds here too: it must never get in the way of gaming or daily use.

**Resolution and refresh:**
- **Confirm or revert.** A mode change from the window shows "Keep this display mode? Reverting in 15 s", like Windows Settings. If you don't confirm, the old mode comes back.
  - A profile only switches to a mode that was confirmed once on that monitor (`confirmed_modes` in `cache.toml`). An unconfirmed mode in a hand-written or imported profile gets the countdown the first time.
- **Only listed modes:** no custom resolutions, no overclocked refresh rates, nothing the driver doesn't offer.
- **Temporary vs saved:**
  - A hand-picked profile saves the mode to Windows (`SDC_SAVE_TO_DATABASE`), as Windows Settings would.
  - An app rule's mode is applied without saving. It's put back when the rule ends and on exit, and repaired on the next start after a crash (`display_changed` in `cache.toml`, like `buttons_changed`). A reboot also undoes it.
- **Full-screen games.** App rules fire after the game already has focus, and changing the mode under an exclusive full-screen game can minimise it or crash older games. So:
  - The mode part of a profile is **off for app rules by default.** Each rule gets an "Also switch resolution" option.
  - The mode never changes while a full-screen app is in front unless that rule asked for it. The full-screen check already exists for the taskbar indicator.

**Colour:**
- **Colour follows app rules by default.** It's per-app vibrance, the main reason to want this, and it doesn't touch the display mode, so the game isn't disturbed.
- **Windows resets the gamma ramp on its own:**
  - after a mode change, sleep and resume, a monitor hotplug, the UAC secure desktop, or the Windows calibration loader
  - and a game can set its own ramp

  OpenMode re-applies on those events. It checks with `GetDeviceGammaRamp` first, so nothing is written if the ramp is still ours. Spike S8 lists which events really need it. There's no polling.
- **The NVIDIA panel fights over the same settings.** With "Use NVIDIA settings" chosen, the driver re-applies its own colour at login and on driver events. The Monitor page explains that colour works best with NVIDIA's "Other applications control colour settings" chosen. OpenMode never changes that for you.
- **Windows limits how far a ramp may go.** Extreme brightness, contrast or gamma values are clamped and the page shows the real value. Raising the limit (`GdiIcmGammaRange` in the registry) is a system setting, so OpenMode never changes it; the docs say how, if you want it.
- **Undocumented NVAPI calls:**
  - the functions are looked up by id at runtime, and if one isn't there, vibrance and hue are hidden for that GPU
  - the range comes from the driver's own getter, and the current value is read before the first write
  - a driver update that breaks them shows up as `Untested` again in the hardware matrix
- **Nothing is left behind.** On exit and "Reset colour", every monitor goes back to neutral (identity ramp, vibrance 50%, hue 0°), or to the values it had before OpenMode first changed them, if those weren't neutral.

**Hardware checks** on your two monitors are done by you, one at a time. OpenMode reads and shows the current state, you OK the change, it reads back, and it offers to restore.

## 6. UI

Designed on the canvas first, as with the buttons editor.
- **Sidebar:** each monitor with a monitor glyph and no battery gauge.
- **Monitor page:**
  - **Display panel:** a resolution dropdown, the refresh rate for that resolution, and the confirm-or-revert banner.
  - **Colour panel,** laid out like the NVIDIA panel you know: a channel picker (All / Red / Green / Blue), brightness, contrast and gamma sliders, then digital vibrance and hue. Sliders send one write on release, as today, and there's a "Reset colour" button. In HDR the panel says colour enhancement is SDR only.
  - A live preview isn't needed: the monitor itself is the preview.
- **A dropdown component** is needed for the long resolution lists. It's already a known gap: polling-rate choices with more than 6 options wrap today.
- **Profiles page:** monitors are listed with the other devices.
- **The flyout's profile quick switch** (still open from M8) is worth finishing here: "one switch" should be one click from the tray.

## 7. Phases

Each phase ends with something you can run and a **done when** check, like ROADMAP.

| Phase | What | Size | Done when |
|---|---|---|---|
| **A. Read-only** | `om-display` and the `om-protocols` code; monitors in the snapshot (identity, modes, current ramp); `om displays`. **No writes at all.** | 1–2 weeks | both monitors listed with stable keys across a reboot and a replug; the mode list matches Windows Settings |
| **Spikes** (alongside A, read first, then one write each with your OK) | **S6** NVAPI on the RTX 4070 Ti: find the vibrance and hue getters and setters, read the LG's values and compare them with the NVIDIA panel, then one write and restore.<br>**S7** IGCL on the UHD 770: does it support the colour matrix? Read, compare with Intel Graphics Command Center, then one write and restore.<br>**S8** The gamma ramp on both GPUs: Windows' limits, and which events reset it. | 1 week | each answers "works / doesn't" with captured values in `docs/protocols/display.md` |
| **B. Display mode** | `DisplayMode` writes: one `SetDisplayConfig` for all monitors, validated first, confirm-or-revert, crash repair, hotplug. Profiles store and apply `mode`. `om set <monitor> mode 1920x1080@180`. | 2 weeks | a profile switches both monitors in one flicker; the revert brings back the old mode on timeout; killing OpenMode mid-rule is repaired on the next start |
| **C. Colour** | **C1** brightness, contrast and gamma per channel through the ramp, on both monitors, re-applied after resets.<br>**C2** vibrance and hue on NVIDIA (if S6 works).<br>**C3** saturation and hue on Intel (if S7 works).<br>Plus "Reset colour" and the exit restore. | 2–3 weeks | each value looks the same as the same value in the NVIDIA panel (by eye); it survives sleep, a mode change and a game; exit leaves both monitors as they were |
| **D. Window** | the Monitor page, the dropdown, the sidebar glyph, monitors on the Profiles page, the flyout quick switch | 2 weeks | the pages match the canvas in both themes; one click in the flyout switches mouse, headset and monitors |
| **E. App rules** | colour follows rules; "Also switch resolution" per rule; the full-screen guard; temporary modes put back when the rule ends | 1 week | alt-tabbing into a game switches DPI and the LG's vibrance at once, and back on exit; the mode never switches under a full-screen app unless the rule asks |

**Total:** about 9–11 weeks at your pace. If S6 or S7 fails, that GPU gets brightness, contrast and gamma only, and the plan says so instead of guessing.

**Later:** AMD saturation and hue (ADLX); the monitor's own menu over DDC/CI (OSD brightness, presets); an HDR switch; an ICC colour profile per monitor; the primary monitor and monitor arrangement.

## 8. Testing

- **Pure code:**
  - EDID blobs from your two monitors, in `tests/fixtures/display/`
  - the ramp math: neutral gives identity, clamping, and per-channel values
  - the vibrance/hue → matrix maths
  - NVIDIA level ↔ percent
- **Engine:** a `MockDisplayBackend` with scripted modes, ramps, GPU colour layers present or missing, resets and failures, on the same explicit clock as the HID tests. It covers diffing, the one-call apply, confirm-or-revert, re-applying after a reset, crash repair and the full-screen guard.
- **Hardware:** a new section in [TESTING-DEVICES.md](TESTING-DEVICES.md), done by you step by step. The matrix in ROADMAP gets both monitors, with each colour layer per GPU.

## 9. The keyboard

Profiles already work for any device, so a keyboard needs only a driver, no profile work.

**Your keyboard is a Razer Ornata V3 TKL** (wired, so no battery), and Razer is a new vendor for OpenMode. Supporting it means:
- **A new protocol:** `om-protocols/razer` (the codec) plus `om-devices/razer` (the driver), plus one line in `DRIVERS` (ARCHITECTURE §3).
- **What's known about the protocol:** Razer devices are controlled with fixed-size (90-byte) HID feature reports, each carrying a command class, a command id, arguments and a checksum. OpenRazer (GPL-2.0) documents the layouts. As with the other vendors, we take facts only and write our own code (DECISIONS #5).
- **What a profile could switch:**
  - lighting: the effect, its colour and the brightness
  - game mode: Windows key off
  - the polling rate, if the keyboard offers it

  The Ornata's exact feature set and its PID are to be confirmed with `om probe` and captures.
- **Risks to check first, in a spike:**
  - Razer Synapse may hold the keyboard or keep re-applying its own lighting, like G HUB does with the mouse.
  - Razer's Windows filter driver may change how feature reports reach the device through hidapi.
  - Lighting is volatile on many Razer keyboards, so it has to be re-applied on connect, like the mouse's host mode.

It's its own milestone (**M12, the Razer Ornata V3 TKL**), about 2–3 weeks: a read-only spike, then lighting and game mode. It can run before or after this one; neither depends on the other.

## 10. Open questions

1. ~~What does "colour" mean?~~ **Answered 2026-11-30:** the NVIDIA panel's colour enhancements (brightness, contrast, gamma per channel, digital vibrance, hue), on both monitors.
2. ~~Which keyboard?~~ **Answered 2026-11-30:** a Razer Ornata V3 TKL (§9, its own milestone).
3. Is **"resolution off for app rules by default, colour on"** right?
4. Should the Intel-connected MSI get vibrance and hue too (S7), or is brightness, contrast and gamma enough there?

## 11. Decisions to record once agreed

- Monitors are `Device`s with a new `DisplayMode` capability; a separate `om-display` crate behind a `DisplayBackend` trait.
- Display work on its own thread (amends #2).
- CCD (`SetDisplayConfig`), not `ChangeDisplaySettingsEx`.
- Colour as per-channel generic settings on the NVIDIA panel's scales; gamma ramp for every GPU, vendor libraries (loaded at runtime) for vibrance and hue, including undocumented NVAPI setters.
- Colour follows app rules by default; resolution is opt-in per rule.
